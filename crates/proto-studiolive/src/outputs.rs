//! Processing of the aux, subgroup, FX and main outputs.
use crate::models::Facts;
use crate::params::{Codec, State};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::StudioLiveDriver;
use anyhow::{anyhow, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch, DestinationValue,
};
use openfader_core::{strip_key, ParamValue, StripId};
use std::hash::{DefaultHasher, Hash, Hasher};

const PEQ: &str = "output_peq";
const COMP: &str = "output_comp";
const DELAY: &str = "output_delay";

const OFF_ON: &[(f32, &str)] = &[(0.0, "Off"), (1.0, "On")];
const HARD_SOFT: &[(f32, &str)] = &[(0.0, "Hard"), (1.0, "Soft")];
const LOW_SHELF_BELL: &[(f32, &str)] = &[(1.0, "Low shelf"), (2.0, "Bell")];
const BELL_ONLY: &[(f32, &str)] = &[(2.0, "Bell")];
const BELL_HIGH_SHELF: &[(f32, &str)] = &[(2.0, "Bell"), (4.0, "High shelf")];

#[derive(Clone, Copy)]
enum Shape {
    Range {
        min: f32,
        max: f32,
        unit: &'static str,
        decimals: u8,
    },
    Choices(&'static [(f32, &'static str)]),
}

const fn range(min: f32, max: f32, unit: &'static str, decimals: u8) -> Shape {
    Shape::Range {
        min,
        max,
        unit,
        decimals,
    }
}

struct Control {
    id: String,
    label: String,
    surface: &'static str,
    codec: Codec,
    shape: Shape,
    key: String,
    switch: Option<DestinationSwitch>,
}

struct Output {
    target: String,
    label: String,
    name: Option<String>,
}

impl Control {
    fn value(&self, state: &State) -> Option<f32> {
        let value = self.codec.decode(state.get(&self.key)?).ok()?;
        let value = match value {
            ParamValue::Bool(on) => f32::from(u8::from(on)),
            ParamValue::Float(value) if value.is_finite() => value,
            _ => return None,
        };
        match self.shape {
            Shape::Range { min, max, .. } => Some(value.clamp(min, max)),
            Shape::Choices(choices) => {
                if choices
                    .iter()
                    .any(|(choice, _)| (*choice - value).abs() < 0.01)
                {
                    Some(value)
                } else {
                    None
                }
            }
        }
    }

    fn encode(&self, value: f32) -> anyhow::Result<Value> {
        match self.shape {
            Shape::Range { min, max, .. } => {
                ensure!(
                    value.is_finite() && (min..=max).contains(&value),
                    "studiolive: {value} is out of range for {}",
                    self.id
                );
            }
            Shape::Choices(choices) => {
                ensure!(
                    choices
                        .iter()
                        .any(|(choice, _)| (*choice - value).abs() < 0.01),
                    "studiolive: {value} is not a choice for {}",
                    self.id
                );
            }
        }
        let param = if matches!(self.codec, Codec::Switch) {
            ensure!(
                value == 0.0 || value == 1.0,
                "studiolive: {} expects 0 or 1",
                self.id
            );
            ParamValue::Bool(value == 1.0)
        } else {
            ParamValue::Float(value)
        };
        self.codec.encode(&param)
    }

    fn revision(&self, state: &State) -> u64 {
        let mut hasher = DefaultHasher::new();
        match state.get(&self.key) {
            Some(Value::Number(number)) => {
                0_u8.hash(&mut hasher);
                number.to_bits().hash(&mut hasher);
            }
            Some(Value::Text(text)) => {
                1_u8.hash(&mut hasher);
                text.hash(&mut hasher);
            }
            Some(Value::Color(color)) => {
                2_u8.hash(&mut hasher);
                color.hash(&mut hasher);
            }
            None => 3_u8.hash(&mut hasher),
        }
        hasher.finish() >> 11
    }

    fn row(&self, output: &Output, state: &State, generation: u64) -> DestinationControl {
        let (range, choices) = match self.shape {
            Shape::Range {
                min,
                max,
                unit,
                decimals,
            } => (
                Some(DestinationRange {
                    min,
                    max,
                    unit: unit.to_string(),
                    decimals,
                    step: None,
                }),
                Vec::new(),
            ),
            Shape::Choices(choices) => (
                None,
                choices
                    .iter()
                    .map(|(value, label)| DestinationChoice {
                        value: *value,
                        label: (*label).to_string(),
                    })
                    .collect(),
            ),
        };
        DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(self.revision(state)),
            generation: Some(generation),
            preset: !self.id.ends_with("_on"),
            members: Vec::new(),
            target: output.target.clone(),
            target_label: output.label.clone(),
            target_name: output.name.clone(),
            send_slot: None,
            surface: self.surface.to_string(),
            description: format!("Changes the processing of {}.", output.label),
            id: self.id.clone(),
            label: self.label.clone(),
            tap_tempo: false,
            switch: self.switch,
            gesture: None,
            choices,
            range,
            current: self.value(state).map(|value| DestinationValue {
                value,
                verified: true,
            }),
        }
    }
}

fn key(strip: StripId, suffix: &str, facts: &Facts) -> Option<String> {
    strips::key(strip, suffix, facts)
}

fn model_is_standard(
    state: &State,
    strip: StripId,
    facts: &Facts,
    suffix: &str,
    scale: f64,
) -> bool {
    let Some(key) = key(strip, suffix, facts) else {
        return false;
    };
    let Some(Value::Number(raw)) = state.get(&key) else {
        return false;
    };
    if !raw.is_finite() || !(0.0..=1.0).contains(raw) {
        return false;
    }
    let index = raw * scale;
    (index - index.round()).abs() <= 0.25 && index.round() == 0.0
}

fn push_control(controls: &mut Vec<Control>, state: &State, control: Control) {
    if state.contains_key(&control.key) && control.value(state).is_some() {
        controls.push(control);
    }
}

fn output_controls_for(
    facts: &Facts,
    state: &State,
    family: Family,
    index: usize,
) -> Option<(Output, Vec<Control>)> {
    let strip = strips::strip_of(family, index, facts)?;
    let root = |suffix: &str| key(strip, suffix, facts);
    if root("eq/eqgain1").is_none()
        && root("comp/threshold").is_none()
        && root("busdelay").is_none()
    {
        return None;
    }
    let target = match family {
        Family::Main => strip_key("main", 1),
        _ => strip_key(family.key(), index as u16 + 1),
    };
    let label = match family {
        Family::Main => "Main".to_string(),
        Family::Bus => format!("Aux {}", index + 1),
        Family::Sub => format!("Sub {}", index + 1),
        Family::FxSnd => format!("FX {}", index + 1),
        _ => return None,
    };
    let key_name = root("username")
        .and_then(|key| match state.get(&key) {
            Some(Value::Text(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
            _ => None,
        })
        .or_else(|| {
            root("name").and_then(|key| match state.get(&key) {
                Some(Value::Text(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
                _ => None,
            })
        });
    let output = Output {
        target,
        label,
        name: key_name,
    };
    let mut controls = Vec::new();
    let eq_standard = model_is_standard(state, strip, facts, "opt/eqmodel", 9.0);
    let comp_standard = model_is_standard(state, strip, facts, "opt/compmodel", 10.0);

    push_control(
        &mut controls,
        state,
        Control {
            id: "eq_on".to_string(),
            label: "Equalizer".to_string(),
            surface: PEQ,
            codec: Codec::Switch,
            shape: Shape::Choices(OFF_ON),
            key: root("eq/eqallon").unwrap_or_default(),
            switch: Some(DestinationSwitch::On),
        },
    );
    if eq_standard {
        for band in 1..=6_usize {
            if root(&format!("eq/eqgain{band}")).is_none()
                && root(&format!("eq/eqfreq{band}")).is_none()
            {
                continue;
            }
            push_control(
                &mut controls,
                state,
                Control {
                    id: format!("eq{band}_gain"),
                    label: format!("Band {band} gain"),
                    surface: PEQ,
                    codec: Codec::EqGain,
                    shape: range(-15.0, 15.0, "dB", 1),
                    key: root(&format!("eq/eqgain{band}")).unwrap_or_default(),
                    switch: None,
                },
            );
            push_control(
                &mut controls,
                state,
                Control {
                    id: format!("eq{band}_freq"),
                    label: format!("Band {band} freq"),
                    surface: PEQ,
                    codec: Codec::EqFreq,
                    shape: range(36.0, 18_000.0, "Hz", 0),
                    key: root(&format!("eq/eqfreq{band}")).unwrap_or_default(),
                    switch: None,
                },
            );
            push_control(
                &mut controls,
                state,
                Control {
                    id: format!("eq{band}_q"),
                    label: format!("Band {band} Q"),
                    surface: PEQ,
                    codec: Codec::EqQ,
                    shape: range(0.10, 10.0, "", 2),
                    key: root(&format!("eq/eqq{band}")).unwrap_or_default(),
                    switch: None,
                },
            );
            let shapes = match band {
                1 => LOW_SHELF_BELL,
                6 => BELL_HIGH_SHELF,
                _ => BELL_ONLY,
            };
            push_control(
                &mut controls,
                state,
                Control {
                    id: format!("eq{band}_type"),
                    label: format!("Band {band} type"),
                    surface: PEQ,
                    codec: Codec::EqType,
                    shape: Shape::Choices(shapes),
                    key: root(&format!("eq/eqtype{band}")).unwrap_or_default(),
                    switch: None,
                },
            );
        }
    }

    push_control(
        &mut controls,
        state,
        Control {
            id: "comp_on".to_string(),
            label: "Compressor".to_string(),
            surface: COMP,
            codec: Codec::Switch,
            shape: Shape::Choices(OFF_ON),
            key: root("comp/on").unwrap_or_default(),
            switch: Some(DestinationSwitch::On),
        },
    );
    if comp_standard {
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_thr".to_string(),
                label: "Threshold".to_string(),
                surface: COMP,
                codec: Codec::CompThreshold,
                shape: range(-56.0, 0.0, "dB", 1),
                key: root("comp/threshold").unwrap_or_default(),
                switch: None,
            },
        );
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_makeup".to_string(),
                label: "Makeup".to_string(),
                surface: COMP,
                codec: Codec::CompMakeup,
                shape: range(0.0, 28.0, "dB", 1),
                key: root("comp/gain").unwrap_or_default(),
                switch: None,
            },
        );
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_ratio".to_string(),
                label: "Ratio".to_string(),
                surface: COMP,
                codec: Codec::CompRatio,
                shape: range(1.0, crate::law::LIMIT_RATIO, ":1", 2),
                key: root("comp/ratio").unwrap_or_default(),
                switch: None,
            },
        );
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_att".to_string(),
                label: "Attack".to_string(),
                surface: COMP,
                codec: Codec::CompAttack,
                shape: range(0.2, 150.0, "ms", 1),
                key: root("comp/attack").unwrap_or_default(),
                switch: None,
            },
        );
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_rel".to_string(),
                label: "Release".to_string(),
                surface: COMP,
                codec: Codec::CompRelease,
                shape: range(2.5, 900.0, "ms", 0),
                key: root("comp/release").unwrap_or_default(),
                switch: None,
            },
        );
        push_control(
            &mut controls,
            state,
            Control {
                id: "comp_knee".to_string(),
                label: "Knee".to_string(),
                surface: COMP,
                codec: Codec::SoftKnee,
                shape: Shape::Choices(HARD_SOFT),
                key: root("comp/softknee").unwrap_or_default(),
                switch: None,
            },
        );
    }
    push_control(
        &mut controls,
        state,
        Control {
            id: crate::dynamics::LIMITER_ON.to_string(),
            label: "Limiter".to_string(),
            surface: COMP,
            codec: Codec::Switch,
            shape: Shape::Choices(OFF_ON),
            key: root("limit/limiteron").unwrap_or_default(),
            switch: Some(DestinationSwitch::On),
        },
    );
    push_control(
        &mut controls,
        state,
        Control {
            id: crate::dynamics::LIMITER_THR.to_string(),
            label: "Limiter threshold".to_string(),
            surface: COMP,
            codec: Codec::LimiterThreshold,
            shape: range(-28.0, 0.0, "dB", 1),
            key: root("limit/threshold").unwrap_or_default(),
            switch: None,
        },
    );
    push_control(
        &mut controls,
        state,
        Control {
            id: "delay_time".to_string(),
            label: "Delay".to_string(),
            surface: DELAY,
            codec: Codec::Delay,
            shape: range(0.0, crate::law::DELAY_MAX_MS, "ms", 1),
            key: root("busdelay").unwrap_or_default(),
            switch: None,
        },
    );
    if controls.is_empty() {
        return None;
    }
    Some((output, controls))
}

fn all_outputs(facts: &Facts, state: &State) -> Vec<(Output, Vec<Control>)> {
    let mut out = Vec::new();
    for family in [Family::Bus, Family::Sub, Family::FxSnd, Family::Main] {
        let count = family.count(facts);
        for index in 0..count {
            if let Some(found) = output_controls_for(facts, state, family, index) {
                out.push(found);
            }
        }
    }
    out
}

impl StudioLiveDriver {
    pub(crate) fn output_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let facts = live.facts();
        let generation = live.meters.generation;
        let store = live.state();
        let state = &store.values;
        let outputs = all_outputs(&facts, state);
        outputs
            .iter()
            .flat_map(|(output, controls)| {
                controls
                    .iter()
                    .map(|control| control.row(output, state, generation))
            })
            .collect()
    }

    pub(crate) fn write_output_control(
        &self,
        target: &str,
        control_id: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let generation = live.meters.generation;
        let (key, raw) = {
            let store = live.state();
            let state = &store.values;
            let outputs = all_outputs(&facts, state);
            let output = outputs
                .iter()
                .find(|(output, _)| output.target == target)
                .ok_or_else(|| anyhow!("studiolive: no output control {control_id} on {target}"))?;
            let (output, controls) = output;
            let control = controls
                .iter()
                .find(|control| control.id == control_id)
                .ok_or_else(|| anyhow!("studiolive: no output control {control_id} on {target}"))?;
            if let Some(snapshot) = snapshot {
                let block: Vec<_> = controls
                    .iter()
                    .filter(|other| other.surface == control.surface)
                    .map(|other| other.row(output, state, generation))
                    .collect();
                ensure!(
                    snapshot.len() == block.len() && snapshot.iter().all(|row| block.contains(row)),
                    "Output processor changed; reopen the control"
                );
            }
            ensure!(
                control.value(state) == Some(expected),
                "Destination changed; reopen the control"
            );
            let raw = control.encode(value)?;
            (control.key.clone(), raw)
        };
        live.write_value_with(&key, &raw, [0, 0])
    }
}
