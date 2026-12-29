//! Graphic EQ, compressor and delay of the main and aux outputs.
use crate::models::ModelFacts;
use crate::params::Codec;
use crate::stereo;
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::{law, SoundcraftUiDriver};
use anyhow::{anyhow, bail, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationValue,
};
use openfader_core::{strip_key, ParamValue};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

const BANDS: [&str; 31] = [
    "20 Hz", "25 Hz", "32 Hz", "40 Hz", "50 Hz", "63 Hz", "80 Hz", "100 Hz", "125 Hz", "160 Hz",
    "200 Hz", "250 Hz", "315 Hz", "400 Hz", "500 Hz", "630 Hz", "800 Hz", "1 kHz", "1.25 kHz",
    "1.6 kHz", "2 kHz", "2.5 kHz", "3.15 kHz", "4 kHz", "5 kHz", "6.3 kHz", "8 kHz", "10 kHz",
    "12.5 kHz", "16 kHz", "20 kHz",
];
const LONGEST_DELAY_MS: f32 = 500.0;

#[derive(Clone, Copy)]
enum Shape {
    Range(f32, f32, &'static str, u8),
    Choices(&'static [&'static str]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    AfsMode,
    Pulse,
}

const OFF_ON: Shape = Shape::Choices(&["Off", "On"]);
const AFS_MODES: Shape = Shape::Choices(&["Fixed", "Live", "Lock"]);

type Setting = (&'static str, &'static str, &'static str, Codec, Shape);

const fn time(min: f32, max: f32) -> (Codec, Shape) {
    (Codec::Time { min, max }, Shape::Range(min, max, "ms", 0))
}

const fn linear(min: f32, max: f32) -> (Codec, Shape) {
    (
        Codec::LinearRange { min, max },
        Shape::Range(min, max, "dB", 1),
    )
}

const fn setting(
    id: &'static str,
    label: &'static str,
    field: &'static str,
    (codec, shape): (Codec, Shape),
) -> Setting {
    (id, label, field, codec, shape)
}

/// Kept once for the left and once for the right of main.
const COMPRESSOR: [Setting; 6] = [
    setting("comp_makeup", "Makeup", "outgain", linear(-24.0, 48.0)),
    setting("comp_thr", "Threshold", "threshold", linear(-90.0, 6.0)),
    setting("comp_att", "Attack", "attack", time(1.0, 400.0)),
    setting("comp_rel", "Release", "release", time(10.0, 2000.0)),
    setting(
        "comp_ratio",
        "Ratio",
        "ratio",
        (Codec::Ratio, Shape::Range(1.0, law::LIMIT_RATIO, ":1", 2)),
    ),
    setting(
        "comp_knee",
        "Knee",
        "softknee",
        (Codec::Switch, Shape::Choices(&["Hard", "Soft"])),
    ),
];

const FILTER: Codec = Codec::Funcs {
    decode: |value| match Codec::Position.decode(value)? {
        ParamValue::Float(position) => {
            Ok(ParamValue::Float(law::filter_frequency(f64::from(position)) as f32))
        }
        _ => bail!("soundcraft-ui: expected number"),
    },
    encode: |value| match value {
        ParamValue::Float(hz) => {
            ensure!(
                hz.is_finite() && (20.0..=20000.0).contains(hz),
                "soundcraft-ui: filter frequency {hz} Hz out of range"
            );
            Ok(Value::Number(law::filter_frequency_position(f64::from(*hz))))
        }
        _ => bail!("soundcraft-ui: expected number"),
    },
};

fn filter(
    id: &'static str,
    label: &'static str,
    keys: Vec<String>,
    linked: Option<&'static str>,
) -> Control {
    Control {
        id: id.to_string(),
        label,
        surface: "output_geq",
        codec: FILTER,
        shape: Shape::Range(20.0, 20000.0, "Hz", 0),
        keys,
        also: Vec::new(),
        linked,
        kind: Kind::Plain,
    }
}

type State = HashMap<String, Value>;

struct Output {
    target: String,
    label: String,
    name_key: String,
}

struct Control {
    id: String,
    label: &'static str,
    surface: &'static str,
    codec: Codec,
    shape: Shape,
    /// The first is shown, a change goes to all.
    keys: Vec<String>,
    /// Extra keys of the same setting that are not mirrored sides.
    also: Vec<String>,
    /// Says whether left and right are kept the same.
    linked: Option<&'static str>,
    kind: Kind,
}

fn delay(id: &str, label: &'static str, key: String) -> Control {
    Control {
        id: id.to_string(),
        label,
        surface: "output_delay",
        codec: Codec::Delay {
            max: LONGEST_DELAY_MS,
        },
        shape: Shape::Range(0.0, LONGEST_DELAY_MS, "ms", 1),
        keys: vec![key],
        also: Vec::new(),
        linked: None,
        kind: Kind::Plain,
    }
}

fn switch(id: &str, label: &'static str, surface: &'static str, key: String) -> Control {
    Control {
        id: id.to_string(),
        label,
        surface,
        codec: Codec::InvertedSwitch,
        shape: OFF_ON,
        keys: vec![key],
        also: Vec::new(),
        linked: None,
        kind: Kind::Plain,
    }
}

const GRAPHIC_EQ: &str = "geq";

/// Whether an aux output shares this control with the one it is linked to.
pub(crate) fn is_paired(control: &str) -> bool {
    control.starts_with(GRAPHIC_EQ)
}

/// `roots` are the bands of each side, or of an aux and the one linked to it.
fn graphic_eq(on: Vec<String>, roots: &[String], linked: Option<&'static str>) -> Vec<Control> {
    let on = Control {
        keys: on,
        ..switch("geq_on", "Graphic EQ", "output_geq", String::new())
    };
    let bands = BANDS.iter().enumerate().map(|(band, label)| {
        let (codec, shape) = linear(-15.0, 15.0);
        Control {
            id: format!("{GRAPHIC_EQ}{}_gain", band + 1),
            label,
            surface: "output_geq",
            codec,
            shape,
            keys: roots.iter().map(|root| format!("{root}.{band}")).collect(),
            also: Vec::new(),
            linked,
            kind: Kind::Plain,
        }
    });
    std::iter::once(on).chain(bands).collect()
}

fn feedback_controls(root: &str) -> Vec<Control> {
    let base = format!("{root}.afs");
    let key = |field: &str| format!("{base}.{field}");
    let mut controls = Vec::new();
    controls.push(Control {
        id: "feedback_on".into(),
        label: "Enabled",
        surface: "output_feedback",
        codec: Codec::Switch,
        shape: OFF_ON,
        keys: vec![key("enabled")],
        also: Vec::new(),
        linked: None,
        kind: Kind::Plain,
    });
    controls.push(Control {
        id: "fmode".into(),
        label: "Filter mode",
        surface: "output_feedback",
        codec: Codec::Switch,
        shape: AFS_MODES,
        keys: vec![key("logic")],
        also: vec![key("fmode")],
        linked: None,
        kind: Kind::AfsMode,
    });
    controls.push(Control {
        id: "sensitivity".into(),
        label: "Sensitivity",
        surface: "output_feedback",
        codec: Codec::LinearRange {
            min: -6.0,
            max: 6.0,
        },
        shape: Shape::Range(-6.0, 6.0, "dB", 1),
        keys: vec![key("sensitivity")],
        also: Vec::new(),
        linked: None,
        kind: Kind::Plain,
    });
    for (id, label, field) in [
        ("clear_live", "Clear live", "clearlive"),
        ("clear_fixed", "Clear fixed", "clearfixed"),
        ("clear_all", "Clear all", "clearall"),
    ] {
        controls.push(Control {
            id: id.into(),
            label,
            surface: "output_feedback",
            codec: Codec::Switch,
            shape: OFF_ON,
            keys: vec![key(field)],
            also: Vec::new(),
            linked: None,
            kind: Kind::Pulse,
        });
    }
    controls
}

fn main_controls() -> Vec<Control> {
    let sides = ["m.eq.peak.l".to_string(), "m.eq.peak.r".to_string()];
    let mut controls = graphic_eq(vec!["m.eq.bypass".into()], &sides, Some("m.eq.linked"));
    let bypass = "m.dyn.bypass".to_string();
    controls.push(switch("comp_on", "Compressor", "output_comp", bypass));
    controls.extend(COMPRESSOR.map(|(id, label, field, codec, shape)| Control {
        id: id.to_string(),
        label,
        surface: "output_comp",
        codec,
        shape,
        keys: vec![format!("m.dyn.l.{field}"), format!("m.dyn.r.{field}")],
        also: Vec::new(),
        linked: Some("m.dyn.linked"),
        kind: Kind::Plain,
    }));
    controls.push(delay("delay_time_l", "Delay L", "m.delayL".into()));
    controls.push(delay("delay_time_r", "Delay R", "m.delayR".into()));
    controls.push(filter(
        "hpf_freq",
        "High-pass",
        vec!["m.eq.hpf.l".into(), "m.eq.hpf.r".into()],
        Some("m.eq.linked"),
    ));
    controls.push(filter(
        "lpf_freq",
        "Low-pass",
        vec!["m.eq.lpf.l".into(), "m.eq.lpf.r".into()],
        Some("m.eq.linked"),
    ));
    controls.extend(feedback_controls("m"));
    controls
}

/// Only what this mixer reports. The small ones have no delay.
fn outputs(facts: &ModelFacts, state: &State) -> Vec<(Output, Vec<Control>)> {
    let main = Output {
        target: "main".into(),
        label: "Main".into(),
        name_key: "m.name".into(),
    };
    let auxes = (0..facts.aux).map(|index| {
        let root = format!("a.{index}");
        let strip = strips::strip_of(Family::Bus, index.into(), facts);
        let other = strip.and_then(|strip| stereo::partner(strip, facts, state));
        let other = other.and_then(|strip| strips::root_key(strip, facts));
        let both = || std::iter::once(&root).chain(&other);
        let on = both().map(|root| format!("{root}.eq.bypass")).collect();
        let bands: Vec<_> = both().map(|root| format!("{root}.eq.peak")).collect();
        let mut controls = graphic_eq(on, &bands, None);
        let filters = |field: &str| both().map(|root| format!("{root}.eq.{field}")).collect();
        controls.push(filter("hpf_freq", "High-pass", filters("hpf"), None));
        controls.push(filter("lpf_freq", "Low-pass", filters("lpf"), None));
        controls.push(delay("delay_time", "Delay", format!("{root}.delay")));
        controls.extend(feedback_controls(&root));
        let output = Output {
            target: strip_key("bus", index + 1),
            label: format!("Aux {}", index + 1),
            name_key: format!("{root}.name"),
        };
        (output, controls)
    });
    let mut outputs: Vec<_> = std::iter::once((main, main_controls()))
        .chain(auxes)
        .collect();
    for (_, controls) in &mut outputs {
        controls.retain(|c| c.keys.iter().chain(&c.also).all(|key| state.contains_key(key)));
    }
    outputs
}

impl Control {
    /// Whether one value stands for left and right.
    fn is_shared(&self, state: &State) -> bool {
        let is_linked = |key| matches!(state.get(key), Some(Value::Number(n)) if *n == 1.0);
        let mut sides = self.keys.iter().map(|key| state.get(key));
        let first = sides.next();
        self.linked.is_none_or(is_linked) || sides.all(|side| Some(side) == first)
    }

    fn allowed(&self, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        match self.shape {
            Shape::Range(min, max, ..) => (min..=max).contains(&value),
            Shape::Choices(labels) => {
                let count = labels.len() as f32;
                value.fract() == 0.0 && (0.0..count).contains(&value)
            }
        }
    }

    fn value(&self, state: &State) -> Option<f32> {
        if self.kind == Kind::Pulse {
            // A press goes back by itself, so it never has a state to show.
            return Some(0.0);
        }
        if self.kind == Kind::AfsMode {
            let logic = matches!(
                Codec::Switch.decode(state.get(&self.keys[0])?).ok()?,
                ParamValue::Bool(true)
            );
            let fmode = matches!(
                Codec::Switch.decode(state.get(self.also.first()?)?).ok()?,
                ParamValue::Bool(true)
            );
            return Some(if !logic { 2.0 } else if !fmode { 0.0 } else { 1.0 });
        }
        match (
            self.codec.decode(state.get(&self.keys[0])?).ok()?,
            self.shape,
        ) {
            (ParamValue::Bool(on), _) => Some(if on { 1.0 } else { 0.0 }),
            (ParamValue::Float(value), Shape::Range(min, max, ..)) if value.is_finite() => {
                Some(value.clamp(min, max))
            }
            _ => None,
        }
    }

    fn writes(&self, value: f32) -> anyhow::Result<Vec<(String, Value)>> {
        ensure!(
            self.allowed(value),
            "soundcraft-ui: {value} out of range for {}",
            self.id
        );
        if self.kind == Kind::AfsMode {
            let logic = value == 0.0 || value == 1.0;
            let fmode = value == 1.0;
            let mut writes = vec![(
                self.keys[0].clone(),
                Value::Number(if logic { 1.0 } else { 0.0 }),
            )];
            if value < 2.0 {
                writes.push((
                    self.also[0].clone(),
                    Value::Number(if fmode { 1.0 } else { 0.0 }),
                ));
            }
            return Ok(writes);
        }
        let param = match self.shape {
            Shape::Range(..) => ParamValue::Float(value),
            Shape::Choices(_) => ParamValue::Bool(value != 0.0),
        };
        let raw = self.codec.encode(&param)?;
        Ok(self
            .keys
            .iter()
            .map(|key| (key.clone(), raw.clone()))
            .collect())
    }

    /// Changes with everything that decides what is shown. Has 53 bits, as
    /// much as a browser reads exactly.
    fn revision(&self, state: &State) -> u64 {
        if self.kind == Kind::Pulse {
            return 0;
        }
        let mut hasher = DefaultHasher::new();
        for key in self
            .keys
            .iter()
            .chain(&self.also)
            .map(String::as_str)
            .chain(self.linked)
        {
            let number = match state.get(key) {
                Some(Value::Number(number)) => Some(number.to_bits()),
                _ => None,
            };
            number.hash(&mut hasher);
        }
        hasher.finish() >> 11
    }

    fn row(&self, output: &Output, state: &State, generation: u64) -> DestinationControl {
        let name = match state.get(&output.name_key) {
            Some(Value::Text(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        };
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
            Shape::Choices(labels) => (
                None,
                labels
                    .iter()
                    .enumerate()
                    .map(|(value, label)| DestinationChoice {
                        value: value as f32,
                        label: (*label).to_string(),
                    })
                    .collect(),
            ),
        };
        DestinationControl {
            active_when: None,
            read_only: !self.is_shared(state),
            revision: Some(self.revision(state)),
            generation: Some(generation),
            preset: self.surface != "output_feedback" && !self.id.ends_with("_on"),
            members: Vec::new(),
            target: output.target.clone(),
            target_label: output.label.clone(),
            target_name: name,
            send_slot: None,
            surface: self.surface.to_string(),
            description: format!("Changes everything that feeds {}.", output.label),
            id: self.id.clone(),
            label: self.label.to_string(),
            tap_tempo: false,
            switch: None,
            gesture: (self.kind == Kind::Pulse).then_some("press"),
            choices,
            range,
            current: self.value(state).map(|value| DestinationValue {
                value,
                verified: true,
            }),
        }
    }
}

impl SoundcraftUiDriver {
    pub(crate) fn output_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let state = live.state();
        let mut rows = Vec::new();
        for (output, controls) in outputs(live.facts, &state) {
            let generation = live.meters.generation;
            rows.extend(controls.iter().map(|c| c.row(&output, &state, generation)));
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
        if target == "automix" {
            return self.write_automix_control(control, value, expected, snapshot);
        }
        if target == "rta" {
            return self.write_rta_control(control, value, expected, snapshot);
        }
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let outputs = outputs(live.facts, &live.state());
        let output = outputs.iter().find(|(output, _)| output.target == target);
        let found = output.and_then(|(output, controls)| {
            let found = controls.iter().find(|c| c.id == control)?;
            Some((output, controls, found))
        });
        let (output, controls, control) = found
            .ok_or_else(|| anyhow!("soundcraft-ui: no output control {control} on {target}"))?;
        let writes = {
            let state = live.state();
            if let Some(snapshot) = snapshot {
                let block = controls.iter().filter(|c| c.surface == control.surface);
                let block: Vec<_> = block
                    .map(|c| c.row(output, &state, live.meters.generation))
                    .collect();
                ensure!(
                    snapshot.len() == block.len() && snapshot.iter().all(|r| block.contains(r)),
                    "Output processor changed; reopen the control"
                );
            }
            ensure!(
                control.value(&state) == Some(expected),
                "Destination changed; reopen the control"
            );
            ensure!(
                control.is_shared(&state),
                "Left and right of main differ on the mixer"
            );
            control.writes(value)?
        };
        let pulse = control.kind == Kind::Pulse && value == 1.0;
        let mut last = None;
        for (key, raw) in &writes {
            live.write_value(key, raw)?;
            last = Some(key.clone());
        }
        if pulse {
            if let Some(key) = last {
                live.pulse_reset(&key);
            }
        }
        Ok(())
    }
}
