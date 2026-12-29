//! Processing of the main, mix and matrix outputs and the graphic EQ of groups.
use crate::link::{Live, WriteKey};
use crate::models::ModelFacts;
use crate::params::{Asked, Codec, Key, State};
use crate::{dynamics, eq, law, strips, QuDriver};
use anyhow::{anyhow, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationValue,
};
use openfader_core::{strip_key, ParamValue};
use std::hash::{DefaultHasher, Hash, Hasher};

const BANDS: [&str; 28] = [
    "31.5 Hz", "40 Hz", "50 Hz", "63 Hz", "80 Hz", "100 Hz", "125 Hz", "160 Hz", "200 Hz",
    "250 Hz", "315 Hz", "400 Hz", "500 Hz", "630 Hz", "800 Hz", "1 kHz", "1.25 kHz", "1.6 kHz",
    "2 kHz", "2.5 kHz", "3.15 kHz", "4 kHz", "5 kHz", "6.3 kHz", "8 kHz", "10 kHz", "12.5 kHz",
    "16 kHz",
];
const PEQ: &str = "output_peq";
const GEQ: &str = "output_geq";
const COMP: &str = "output_comp";
const DELAY: &str = "output_delay";

#[derive(Clone, Copy)]
enum Shape {
    Range(f32, f32, &'static str, u8),
    Choices(&'static [&'static str]),
}

const OFF_ON: Shape = Shape::Choices(&["Off", "On"]);

struct Control {
    id: String,
    label: String,
    surface: &'static str,
    nrpn: u8,
    /// Sent as VX, and part of the state key where `band` says so.
    vx: u8,
    band: bool,
    codec: Codec,
    shape: Shape,
    /// Values of the choices, in the order of their labels.
    values: &'static [f32],
}

fn control(
    surface: &'static str,
    (id, label): (impl Into<String>, impl Into<String>),
    nrpn: u8,
    (codec, shape): (Codec, Shape),
) -> Control {
    Control {
        id: id.into(),
        label: label.into(),
        surface,
        nrpn,
        vx: 0x07,
        band: false,
        codec,
        shape,
        values: &[0.0, 1.0, 2.0, 3.0],
    }
}

fn switch(surface: &'static str, names: (&str, &str), nrpn: u8, vx: u8) -> Control {
    Control {
        vx,
        ..control(surface, names, nrpn, (Codec::Switch, OFF_ON))
    }
}

const fn log(min: f32, max: f32, unit: &'static str, decimals: u8) -> (Codec, Shape) {
    (
        Codec::Log { min, max },
        Shape::Range(min, max, unit, decimals),
    )
}

const PEQ_GAIN: (Codec, Shape) = (
    Codec::Points(eq::GAIN_POINTS),
    Shape::Range(-15.0, 15.0, "dB", 1),
);
const GEQ_GAIN: (Codec, Shape) = (
    Codec::Points(eq::GEQ_GAIN_POINTS),
    Shape::Range(-12.0, 12.0, "dB", 1),
);

fn parametric_eq() -> Vec<Control> {
    let mut controls = vec![switch(PEQ, ("eq_on", "Parametric EQ"), 0x11, 0x00)];
    for band in 1..=4_u8 {
        let first = (band - 1) * 4 + 1;
        let id = |field: &str| format!("eq{band}_{field}");
        let edge = band == 1 || band == 4;
        let q = (
            Codec::Q { edge },
            Shape::Range(law::EQ_Q_MIN, law::EQ_Q_MAX, "", 2),
        );
        controls.extend([
            control(
                PEQ,
                (id("gain"), format!("Band {band} gain")),
                first,
                PEQ_GAIN,
            ),
            control(
                PEQ,
                (id("freq"), format!("Band {band} frequency")),
                first + 1,
                log(20.0, 20_000.0, "Hz", 0),
            ),
            control(PEQ, (id("q"), format!("Band {band} Q")), first + 2, q),
        ]);
        let shapes: Option<(_, &[_], &[_])> = match band {
            1 => Some((eq::BAND1_TYPES, &["Low shelf", "Bell"], &[1.0, 2.0])),
            4 => Some((eq::BAND4_TYPES, &["Bell", "High shelf"], &[2.0, 4.0])),
            _ => None,
        };
        if let Some((types, labels, values)) = shapes {
            let scale = (Codec::Choice(types), Shape::Choices(labels));
            let names = (id("type"), format!("Band {band} shape"));
            controls.push(Control {
                values,
                ..control(PEQ, names, first + 3, scale)
            });
        }
    }
    controls
}

fn graphic_eq() -> Vec<Control> {
    let on = switch(GEQ, ("geq_on", "Graphic EQ"), 0x71, 0x00);
    let bands = (0_u8..).zip(BANDS).map(|(band, label)| Control {
        vx: band,
        band: true,
        ..control(
            GEQ,
            (format!("geq{}_gain", band + 1), label),
            0x70,
            GEQ_GAIN,
        )
    });
    std::iter::once(on).chain(bands).collect()
}

fn compressor_and_delay() -> Vec<Control> {
    let db = |points: &'static [(f32, f32)], min, max| {
        (Codec::Points(points), Shape::Range(min, max, "dB", 1))
    };
    let types = Shape::Choices(&dynamics::COMP_TYPE_NAMES);
    let knee = (Codec::Switch, Shape::Choices(&["Hard", "Soft"]));
    let ratio = (Codec::Ratio, Shape::Range(1.0, law::LIMIT_RATIO, ":1", 2));
    let delay = (
        Codec::Points(crate::input::OUTPUT_DELAY_POINTS),
        Shape::Range(0.0, 170.0, "ms", 1),
    );
    let comp = |id, label, nrpn, scale| control(COMP, (id, label), nrpn, scale);
    vec![
        switch(COMP, ("comp_on", "Compressor"), 0x68, 0x00),
        comp(
            "comp_type",
            "Type",
            0x61,
            (Codec::Choice(dynamics::COMP_TYPES), types),
        ),
        comp(
            "comp_thr",
            "Threshold",
            0x66,
            db(dynamics::COMP_THR_POINTS, -46.0, 18.0),
        ),
        comp("comp_ratio", "Ratio", 0x65, ratio),
        comp("comp_att", "Attack", 0x62, log(0.3, 300.0, "ms", 1)),
        comp("comp_rel", "Release", 0x63, log(100.0, 2000.0, "ms", 0)),
        comp("comp_knee", "Knee", 0x64, knee),
        comp(
            "comp_makeup",
            "Makeup",
            0x67,
            db(dynamics::COMP_GAIN_POINTS, 0.0, 18.0),
        ),
        switch(DELAY, ("delay_on", "Delay"), 0x6D, 0x00),
        control(DELAY, ("delay_time", "Delay time"), 0x6C, delay),
        switch("output_controls", ("insert_on", "Insert"), 0x6B, 0x07),
    ]
}

struct Output {
    ch: u8,
    target: String,
    label: String,
    controls: Vec<Control>,
}

/// Only what this mixer reports.
fn outputs(facts: &ModelFacts, state: &State) -> Vec<Output> {
    let whole = || {
        let mut controls = parametric_eq();
        controls.extend(graphic_eq());
        controls.extend(compressor_and_delay());
        controls
    };
    let output = |ch, target, label, controls| Output {
        ch,
        target,
        label,
        controls,
    };
    let mut outputs = vec![output(
        strips::MAIN_CH,
        "main".into(),
        "Main".into(),
        whole(),
    )];
    for (ch, mix) in (0x60..).zip(1..=facts.mono_mixes + facts.stereo_mixes) {
        let label = crate::sends::mix_label(mix, facts);
        outputs.push(output(ch, strip_key("bus", mix), label, whole()));
    }
    for (ch, matrix) in (0x6C..).zip(1..=facts.matrices) {
        let label = format!("Matrix {}", strips::pair(matrix));
        outputs.push(output(ch, strip_key("mtx", matrix), label, whole()));
    }
    // Everything else of a group is on its own strip.
    for (ch, group) in (0x68..).zip(1..=facts.groups) {
        let label = format!("Group {}", strips::pair(group));
        outputs.push(output(ch, strip_key("grp", group), label, graphic_eq()));
    }
    for output in &mut outputs {
        let ch = output.ch;
        let reported = |control: &Control| state.values.contains_key(&control.key(ch));
        output.controls.retain(reported);
    }
    outputs
}

impl Control {
    fn key(&self, ch: u8) -> Key {
        Key {
            ch,
            id: self.nrpn,
            vx: if self.band { self.vx } else { 0 },
        }
    }

    fn decode(&self, raw: u8) -> Option<f32> {
        match self.codec.decode(raw).ok()? {
            ParamValue::Bool(on) => Some(f32::from(u8::from(on))),
            ParamValue::Float(value) => Some(value),
            ParamValue::Text(_) => None,
        }
    }

    /// The number that was asked for, as long as the mixer holds its step.
    fn value(&self, ch: u8, state: &State) -> Option<f32> {
        let key = self.key(ch);
        let raw = *state.values.get(&key)?;
        match state.asked.get(&key) {
            Some(asked) if asked.raw == raw => Some(asked.value),
            _ => self.decode(raw),
        }
    }

    fn encode(&self, value: f32) -> anyhow::Result<u8> {
        let on_off = matches!(self.codec, Codec::Switch);
        if on_off {
            ensure!(
                value == 0.0 || value == 1.0,
                "qu: {} expects 0 or 1",
                self.id
            );
            return self.codec.encode(&ParamValue::Bool(value == 1.0));
        }
        self.codec.encode(&ParamValue::Float(value))
    }

    fn row(&self, output: &Output, state: &State, generation: u64) -> DestinationControl {
        let value = self.value(output.ch, state);
        let (range, choices) = match self.shape {
            Shape::Range(min, max, unit, decimals) => {
                let range = DestinationRange {
                    min,
                    max,
                    unit: unit.to_string(),
                    decimals,
                    step: None,
                };
                (Some(range), Vec::new())
            }
            Shape::Choices(labels) => {
                let choices = self.values.iter().zip(labels);
                let choices = choices.map(|(value, label)| DestinationChoice {
                    value: *value,
                    label: (*label).to_string(),
                });
                (None, choices.collect())
            }
        };
        let name = state.names.get(&output.ch);
        DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(revision(state.values.get(&self.key(output.ch)), value)),
            generation: Some(generation),
            preset: !self.id.ends_with("_on"),
            members: Vec::new(),
            target: output.target.clone(),
            target_label: output.label.clone(),
            target_name: name.filter(|name| !name.is_empty()).cloned(),
            send_slot: None,
            surface: self.surface.to_string(),
            description: format!("Changes everything that feeds {}.", output.label),
            id: self.id.clone(),
            label: self.label.clone(),
            tap_tempo: false,
            switch: None,
            gesture: None,
            choices,
            range,
            current: value.map(|value| DestinationValue {
                value,
                verified: true,
            }),
        }
    }
}

/// Has 53 bits, as much as a browser reads exactly.
fn revision(raw: Option<&u8>, value: Option<f32>) -> u64 {
    let mut hasher = DefaultHasher::new();
    (raw, value.map(f32::to_bits)).hash(&mut hasher);
    hasher.finish() >> 11
}

fn write(
    live: &Live,
    target: &str,
    id: &str,
    value: f32,
    expected: f32,
    snapshot: Option<&[DestinationControl]>,
) -> anyhow::Result<()> {
    let mut state = live.state();
    let outputs = outputs(live.facts, &state);
    let output = outputs.iter().find(|output| output.target == target);
    let found = output.and_then(|output| {
        let control = output.controls.iter().find(|control| control.id == id)?;
        Some((output, control))
    });
    let (output, control) =
        found.ok_or_else(|| anyhow!("qu: no output control {id} on {target}"))?;
    let raw = control.encode(value)?;
    if let Some(snapshot) = snapshot {
        let block = output
            .controls
            .iter()
            .filter(|c| c.surface == control.surface);
        let block: Vec<_> = block
            .map(|c| c.row(output, &state, live.meters.generation))
            .collect();
        ensure!(
            snapshot.len() == block.len() && snapshot.iter().all(|row| block.contains(row)),
            "Output processor changed; reopen the control"
        );
    }
    ensure!(
        control.value(output.ch, &state) == Some(expected),
        "Destination changed; reopen the control"
    );
    live.admit_write()?;
    let key = control.key(output.ch);
    let bytes = crate::midi::nrpn(live.channel(), output.ch, control.nrpn, raw, control.vx);
    live.queue_write(WriteKey::State(key), bytes)?;
    state.values.insert(key, raw);
    state.asked.insert(key, Asked { raw, value });
    Ok(())
}

impl QuDriver {
    pub(crate) fn output_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let state = live.state();
        let mut rows = Vec::new();
        for output in outputs(live.facts, &state) {
            rows.extend(
                output
                    .controls
                    .iter()
                    .map(|c| c.row(&output, &state, live.meters.generation)),
            );
        }
        rows
    }

    /// `snapshot` is the block of controls that the change was decided on.
    pub(crate) fn write_output_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        write(live, target, control, value, expected, snapshot)
    }
}
