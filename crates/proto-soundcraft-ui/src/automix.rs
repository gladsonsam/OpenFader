//! Automix groups, weights and the shared transition time.
use crate::link::Live;
use crate::models::{ModelFacts, LARGE};
use crate::params::{row, Codec, ParamDef, Row, State};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::{law, SoundcraftUiDriver};
use anyhow::{anyhow, bail, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch, DestinationValue,
};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_INPUT};
use openfader_core::{ParamValue, StripId};
use std::hash::{DefaultHasher, Hash, Hasher};

const INPUTS: &[Family] = &[Family::Ch];

const GROUP: Codec = Codec::Funcs {
    decode: |value| match value {
        Value::Number(n) if *n == -1.0 || *n == 0.0 || *n == 1.0 => {
            Ok(ParamValue::Float(*n as f32))
        }
        Value::Number(_) => bail!("soundcraft-ui: automix group out of range"),
        Value::Text(_) => bail!("soundcraft-ui: expected number"),
    },
    encode: |value| match value {
        ParamValue::Float(group)
            if *group == -1.0 || *group == 0.0 || *group == 1.0 =>
        {
            Ok(Value::Number(f64::from(*group)))
        }
        ParamValue::Float(_) => bail!("soundcraft-ui: automix group is -1, 0 or 1"),
        _ => bail!("soundcraft-ui: expected number"),
    },
};

const WEIGHT: Codec = Codec::Funcs {
    decode: |value| match Codec::Position.decode(value)? {
        ParamValue::Float(position) => {
            Ok(ParamValue::Float(law::automix_weight_db(f64::from(position)) as f32))
        }
        _ => bail!("soundcraft-ui: expected number"),
    },
    encode: |value| match value {
        ParamValue::Float(db) => Ok(Value::Number(law::automix_weight_position(*db)?)),
        _ => bail!("soundcraft-ui: expected number"),
    },
};

pub(crate) static ROWS: &[Row] = &[
    row("automix_group", "amixgroup", GROUP, INPUTS)
        .models(LARGE)
        .reported()
        .reach(crate::stereo::Reach::Own)
        .range(-1.0, 1.0)
        .def(ParamDef {
            id: "automix_group",
            label: "Automix group",
            kind: ParamKind::Enum,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: -1.0,
            max: 1.0,
            unit: "",
            default: ParamDefault::Float(-1.0),
        }),
    row("automix_weight", "amix", WEIGHT, INPUTS)
        .models(LARGE)
        .reported()
        .reach(crate::stereo::Reach::Own)
        .range(-12.0, 12.0)
        .def(ParamDef {
            id: "automix_weight",
            label: "Automix weight",
            kind: ParamKind::Float,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: -12.0,
            max: 12.0,
            unit: "dB",
            default: ParamDefault::Float(0.0),
        }),
    row("soundcraft-ui:automix_gain", "amixgain", Codec::Position, INPUTS)
        .models(LARGE)
        .def(ParamDef {
            id: "soundcraft-ui:automix_gain",
            label: "Automix gain",
            kind: ParamKind::Float,
            scope: ParamScope::Channel,
            scopes: SCOPES_INPUT,
            min: 0.0,
            max: 1.0,
            unit: "",
            default: ParamDefault::Float(0.0),
        }),
];

/// Refuse adding a ninth channel to one of the two groups.
pub(crate) fn check_group_limit(
    strip: StripId,
    group: f32,
    facts: &ModelFacts,
    state: &State,
) -> anyhow::Result<()> {
    if group != 0.0 && group != 1.0 {
        return Ok(());
    }
    let Some((Family::Ch, index)) = strips::resolve(strip, facts) else {
        return Ok(());
    };
    let mut count = 0;
    for other in 0..usize::from(facts.inputs) {
        if other == index {
            continue;
        }
        if let Some(Value::Number(value)) = state.get(&format!("i.{other}.amixgroup")) {
            if *value == f64::from(group) {
                count += 1;
            }
        }
    }
    ensure!(
        count < 8,
        "soundcraft-ui: an automix group holds at most 8 channels"
    );
    Ok(())
}

fn revision(state: &State) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in ["automix.a.on", "automix.b.on", "automix.time"] {
        match state.get(key) {
            Some(Value::Number(number)) => Some(number.to_bits()),
            _ => None,
        }
        .hash(&mut hasher);
    }
    hasher.finish() >> 11
}

fn push_switch(
    out: &mut Vec<DestinationControl>,
    state: &State,
    key: &str,
    id: &str,
    label: &str,
    revision: u64,
    generation: u64,
) {
    let value = match state.get(key) {
        Some(Value::Number(number)) if *number == 0.0 || *number == 1.0 => *number as f32,
        _ => return,
    };
    out.push(DestinationControl {
        active_when: None,
        read_only: false,
        revision: Some(revision),
        generation: Some(generation),
        preset: false,
        members: Vec::new(),
        target: "automix".into(),
        target_label: "Automix".into(),
        target_name: None,
        send_slot: None,
        surface: "automix_settings".into(),
        description: "Changes the shared automix settings.".into(),
        id: id.into(),
        label: label.into(),
        tap_tempo: false,
        switch: Some(DestinationSwitch::On),
        gesture: None,
        choices: ["Off", "On"]
            .iter()
            .enumerate()
            .map(|(value, label)| DestinationChoice {
                value: value as f32,
                label: (*label).into(),
            })
            .collect(),
        range: None,
        current: Some(DestinationValue {
            value,
            verified: true,
        }),
    });
}

fn controls_for(live: &Live, state: &State) -> Vec<DestinationControl> {
    let generation = live.meters.generation;
    let revision = revision(state);
    let mut out = Vec::new();
    push_switch(
        &mut out,
        state,
        "automix.a.on",
        "enable_a",
        "Group A",
        revision,
        generation,
    );
    push_switch(
        &mut out,
        state,
        "automix.b.on",
        "enable_b",
        "Group B",
        revision,
        generation,
    );
    if let Some(Value::Number(raw)) = state.get("automix.time") {
        if raw.is_finite() && (0.0..=1.0).contains(raw) {
            out.push(DestinationControl {
                active_when: None,
                read_only: false,
                revision: Some(revision),
                generation: Some(generation),
                preset: false,
                members: Vec::new(),
                target: "automix".into(),
                target_label: "Automix".into(),
                target_name: None,
                send_slot: None,
                surface: "automix_settings".into(),
                description: "Changes the shared automix settings.".into(),
                id: "time".into(),
                label: "Time".into(),
                tap_tempo: false,
                switch: None,
                gesture: None,
                choices: Vec::new(),
                range: Some(DestinationRange {
                    min: 20.0,
                    max: 4000.0,
                    unit: "ms".into(),
                    decimals: 0,
                    step: None,
                }),
                current: Some(DestinationValue {
                    value: law::automix_time_ms(*raw) as f32,
                    verified: true,
                }),
            });
        }
    }
    out
}

impl SoundcraftUiDriver {
    pub(crate) fn automix_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let state = live.state();
        controls_for(live, &state)
    }

    pub(crate) fn write_automix_control(
        &self,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let state = live.state();
        let rows = controls_for(live, &state);
        drop(state);
        let row = rows
            .iter()
            .find(|row| row.id == control)
            .ok_or_else(|| anyhow!("soundcraft-ui: no automix control {control}"))?;
        if let Some(snapshot) = snapshot {
            ensure!(
                snapshot.len() == rows.len() && snapshot.iter().all(|r| rows.contains(r)),
                "Automix changed; reopen the control"
            );
        }
        let current = row
            .current
            .as_ref()
            .map_or(f32::NAN, |current| current.value);
        ensure!(value.is_finite() && row.allows_value(value), "Automix value out of range");
        ensure!(
            (current - expected).abs() <= 1e-4,
            "Automix changed; reopen the control"
        );
        let (key, raw) = match control {
            "enable_a" => ("automix.a.on", Value::Number(if value == 1.0 { 1.0 } else { 0.0 })),
            "enable_b" => ("automix.b.on", Value::Number(if value == 1.0 { 1.0 } else { 0.0 })),
            "time" => (
                "automix.time",
                Value::Number(law::automix_time_position(f64::from(value))?),
            ),
            _ => bail!("soundcraft-ui: unknown automix control {control}"),
        };
        live.write_value(key, &raw)
    }

    pub(crate) fn automix_gain(&self, strip: StripId) -> anyhow::Result<f32> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let Some((Family::Ch, index)) = strips::resolve(strip, live.facts) else {
            bail!("soundcraft-ui: automix gain is only for inputs");
        };
        live.meters
            .automix_gain(index)
            .ok_or_else(|| anyhow!("soundcraft-ui: automix gain not reported"))
    }
}
