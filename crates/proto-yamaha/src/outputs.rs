//! Processing of the DM3 mixes and matrices.

use crate::link::{Live, StateKey};
use crate::models::{self, ModelFacts};
use crate::params::{self, row, Address, Codec, Row, State, YPositions};
use crate::wire::{self, WireValue};
use crate::YamahaDriver;
use anyhow::{anyhow, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch, DestinationValue,
};
use openfader_core::{strip_key, ParamValue};
use std::hash::{DefaultHasher, Hash, Hasher};

const BANDS: YPositions = YPositions::Range(0, 3);
const DM7_BANDS: YPositions = YPositions::Range(0, 7);
const PEQ_SURFACE: &str = "output_peq";

pub static ROWS: &[Row] = &[
    row(
        "_mix_eq_on",
        Address::Fixed("MIXER:Current/Mix/PEQ/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_hpf_on",
        Address::Fixed("MIXER:Current/Mix/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_lpf_on",
        Address::Fixed("MIXER:Current/Mix/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mix_eq_freq",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_gain",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Gain"),
        Codec::EqGain,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_q",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Q"),
        Codec::EqQ,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_type",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Type"),
        Codec::EqType,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_on",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_hpf_on",
        Address::Fixed("MIXER:Current/Mtrx/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_lpf_on",
        Address::Fixed("MIXER:Current/Mtrx/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal()
    .later(),
    row(
        "_mtx_eq_freq",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_gain",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Gain"),
        Codec::EqGain,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_q",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Q"),
        Codec::EqQ,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mtx_eq_type",
        Address::Fixed("MIXER:Current/Mtrx/PEQ/Band/Type"),
        Codec::EqType,
        &[],
    )
    .models(models::DM3)
    .internal()
    .y(BANDS)
    .later(),
    row(
        "_mix_eq_on",
        Address::Fixed("MIXER:Current/Mix/PEQ/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mix_hpf_on",
        Address::Fixed("MIXER:Current/Mix/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mix_lpf_on",
        Address::Fixed("MIXER:Current/Mix/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mix_hpf_freq",
        Address::Fixed("MIXER:Current/Mix/HPF/Freq"),
        Codec::HpfFreq,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mix_lpf_freq",
        Address::Fixed("MIXER:Current/Mix/LPF/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mix_eq_freq",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .y(DM7_BANDS)
    .later(),
    row(
        "_mix_eq_gain",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Gain"),
        Codec::EqGain,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .y(DM7_BANDS)
    .later(),
    row(
        "_mix_eq_q",
        Address::Fixed("MIXER:Current/Mix/PEQ/Band/Q"),
        Codec::EqQ,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .y(DM7_BANDS)
    .later(),
    row(
        "_mtx_hpf_on",
        Address::Fixed("MIXER:Current/Mtrx/HPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mtx_lpf_on",
        Address::Fixed("MIXER:Current/Mtrx/LPF/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mtx_hpf_freq",
        Address::Fixed("MIXER:Current/Mtrx/HPF/Freq"),
        Codec::HpfFreq,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
    row(
        "_mtx_lpf_freq",
        Address::Fixed("MIXER:Current/Mtrx/LPF/Freq"),
        Codec::Freq,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal()
    .later(),
];

fn x_count(facts: &ModelFacts, row: &Row) -> Option<u16> {
    let Address::Fixed(address) = row.address else {
        return None;
    };
    if address.starts_with("MIXER:Current/Mix/") {
        Some(facts.mono_mixes + facts.stereo_mixes)
    } else if address.starts_with("MIXER:Current/Mtrx/") {
        Some(facts.matrices)
    } else {
        None
    }
}

pub(crate) fn positions(facts: &ModelFacts, row: &Row) -> Option<Vec<u16>> {
    x_count(facts, row).map(|count| (0..count).collect())
}

pub(crate) fn valid_position(facts: &ModelFacts, row: &Row, x: u16, y: u16) -> bool {
    row.y.contains(y) && x_count(facts, row).is_some_and(|count| x < count)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mix,
    Mtrx,
}

struct Target {
    kind: Kind,
    x: u16,
    key: String,
    label: String,
}

struct RowIds {
    eq_on: &'static str,
    hpf_on: &'static str,
    lpf_on: &'static str,
    hpf_freq: &'static str,
    lpf_freq: &'static str,
    freq: &'static str,
    gain: &'static str,
    q: &'static str,
    eq_type: &'static str,
    name: &'static str,
}

static MIX_ROWS: RowIds = RowIds {
    eq_on: "_mix_eq_on",
    hpf_on: "_mix_hpf_on",
    lpf_on: "_mix_lpf_on",
    hpf_freq: "_mix_hpf_freq",
    lpf_freq: "_mix_lpf_freq",
    freq: "_mix_eq_freq",
    gain: "_mix_eq_gain",
    q: "_mix_eq_q",
    eq_type: "_mix_eq_type",
    name: "MIXER:Current/Mix/Label/Name",
};

static MTX_ROWS: RowIds = RowIds {
    eq_on: "_mtx_eq_on",
    hpf_on: "_mtx_hpf_on",
    lpf_on: "_mtx_lpf_on",
    hpf_freq: "_mtx_hpf_freq",
    lpf_freq: "_mtx_lpf_freq",
    freq: "_mtx_eq_freq",
    gain: "_mtx_eq_gain",
    q: "_mtx_eq_q",
    eq_type: "_mtx_eq_type",
    name: "MIXER:Current/Mtrx/Label/Name",
};

impl Kind {
    fn rows(self) -> &'static RowIds {
        match self {
            Self::Mix => &MIX_ROWS,
            Self::Mtrx => &MTX_ROWS,
        }
    }
}

fn targets(facts: &ModelFacts) -> Vec<Target> {
    let mut targets = Vec::new();
    let mixes = facts.mono_mixes + facts.stereo_mixes;
    for mix in 1..=mixes {
        let label = if mix <= facts.mono_mixes {
            format!("{} {mix}", facts.mix_prefix)
        } else {
            let last = 2 * mix - facts.mono_mixes;
            format!("{} {}-{last}", facts.mix_prefix, last - 1)
        };
        targets.push(Target {
            kind: Kind::Mix,
            x: mix - 1,
            key: strip_key("bus", mix),
            label,
        });
    }
    for matrix in 1..=facts.matrices {
        targets.push(Target {
            kind: Kind::Mtrx,
            x: matrix - 1,
            key: strip_key("mtx", matrix),
            label: format!("Matrix {matrix}"),
        });
    }
    targets
}

struct Reading {
    raw: WireValue,
    value: f32,
}

fn reading(
    state: &State,
    facts: &ModelFacts,
    resolved: params::ResolvedRow,
    x: u16,
    y: u16,
) -> Option<Reading> {
    let key = StateKey {
        address: resolved.address,
        x,
        y,
    };
    if state.refused.contains(&key) {
        return None;
    }
    let raw = state.values.get(&key)?.clone();
    let value = match resolved.row.codec.decode(&raw, facts).ok()? {
        ParamValue::Bool(on) => f32::from(u8::from(on)),
        ParamValue::Float(value) => value,
        ParamValue::Text(_) => return None,
    };
    Some(Reading { raw, value })
}

fn type_reading(
    state: &State,
    facts: &ModelFacts,
    resolved: params::ResolvedRow,
    x: u16,
    y: u16,
) -> Option<(WireValue, String)> {
    let key = StateKey {
        address: resolved.address,
        x,
        y,
    };
    if state.refused.contains(&key) {
        return None;
    }
    let raw = state.values.get(&key)?.clone();
    match resolved.row.codec.decode(&raw, facts).ok()? {
        ParamValue::Text(word) => Some((raw, word)),
        _ => None,
    }
}

fn target_name(state: &State, facts: &ModelFacts, kind: Kind, x: u16) -> Option<String> {
    let address = kind.rows().name;
    let resolved = params::resolved_by_address(facts, address)?;
    let key = StateKey { address, x, y: 0 };
    match params::read_raw(state, resolved.row, facts, key).ok()? {
        ParamValue::Text(name) if !name.is_empty() => Some(name),
        _ => None,
    }
}

/// Has 53 bits, as much as a browser reads exactly.
fn revision(raw: Option<&WireValue>, value: Option<f32>) -> u64 {
    let mut hasher = DefaultHasher::new();
    match raw {
        Some(WireValue::Number(number)) => {
            0_u8.hash(&mut hasher);
            number.hash(&mut hasher);
        }
        Some(WireValue::Text(text)) => {
            1_u8.hash(&mut hasher);
            text.hash(&mut hasher);
        }
        None => 2_u8.hash(&mut hasher),
    }
    value.map(f32::to_bits).hash(&mut hasher);
    hasher.finish() >> 11
}

struct RangeShape {
    min: f32,
    max: f32,
    unit: &'static str,
    decimals: u8,
}

struct Output<'a> {
    facts: &'a ModelFacts,
    state: &'a State,
    target: Target,
    name: Option<String>,
    generation: u64,
}

impl Output<'_> {
    fn base(&self, id: String, label: String, description: String) -> DestinationControl {
        let preset = !id.ends_with("_on");
        DestinationControl {
            active_when: None,
            read_only: false,
            revision: None,
            generation: Some(self.generation),
            preset,
            members: Vec::new(),
            target: self.target.key.clone(),
            target_label: self.target.label.clone(),
            target_name: self.name.clone(),
            send_slot: None,
            surface: PEQ_SURFACE.to_string(),
            description,
            id,
            label,
            tap_tempo: false,
            switch: None,
            gesture: None,
            choices: Vec::new(),
            range: None,
            current: None,
        }
    }

    fn switch(
        &self,
        resolved: params::ResolvedRow,
        id: &str,
        label: &str,
    ) -> Option<DestinationControl> {
        let read = reading(self.state, self.facts, resolved, self.target.x, 0)?;
        let description = format!(
            "Switches {} for everything feeding {}.",
            label.to_lowercase(),
            self.target.label
        );
        let mut row = self.base(id.to_string(), label.to_string(), description);
        row.revision = Some(revision(Some(&read.raw), Some(read.value)));
        row.switch = Some(DestinationSwitch::On);
        row.choices = vec![
            DestinationChoice {
                value: 0.0,
                label: "Off".to_string(),
            },
            DestinationChoice {
                value: 1.0,
                label: "On".to_string(),
            },
        ];
        row.current = Some(DestinationValue {
            value: read.value,
            verified: true,
        });
        Some(row)
    }

    fn numeric(
        &self,
        resolved: params::ResolvedRow,
        id: String,
        label: String,
        y: u16,
        shape: RangeShape,
    ) -> Option<DestinationControl> {
        let read = reading(self.state, self.facts, resolved, self.target.x, y)?;
        let description = format!(
            "Sets {} for everything feeding {}.",
            label.to_lowercase(),
            self.target.label
        );
        let mut row = self.base(id, label, description);
        row.revision = Some(revision(Some(&read.raw), Some(read.value)));
        row.range = Some(DestinationRange {
            min: shape.min,
            max: shape.max,
            unit: shape.unit.to_string(),
            decimals: shape.decimals,
            step: None,
        });
        row.current = Some(DestinationValue {
            value: read.value,
            verified: true,
        });
        Some(row)
    }

    fn eq_type(
        &self,
        resolved: params::ResolvedRow,
        id: String,
        label: String,
        y: u16,
    ) -> Option<DestinationControl> {
        let (raw, word) = type_reading(self.state, self.facts, resolved, self.target.x, y)?;
        let bell = word == "Bell";
        let value = if bell { 1.0 } else { 0.0 };
        let text = if bell { "Bell" } else { "Unknown" };
        let description = format!("Shows the filter type of {}.", label.to_lowercase());
        let mut row = self.base(id, label, description);
        row.read_only = true;
        row.preset = false;
        row.revision = Some(revision(Some(&raw), None));
        row.choices = vec![DestinationChoice {
            value,
            label: text.to_string(),
        }];
        row.current = Some(DestinationValue {
            value,
            verified: true,
        });
        Some(row)
    }
}

fn controls(facts: &ModelFacts, state: &State, generation: u64) -> Vec<DestinationControl> {
    if params::fixed_row("_mix_eq_on", facts).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for target in targets(facts) {
        let ids = target.kind.rows();
        let name = target_name(state, facts, target.kind, target.x);
        let output = Output {
            facts,
            state,
            target,
            name,
            generation,
        };
        if let Some(row) = params::fixed_row(ids.eq_on, facts)
            .and_then(|resolved| output.switch(resolved, "eq_on", "Parametric EQ"))
        {
            out.push(row);
        }
        let band_count = params::fixed_row(ids.freq, facts)
            .map_or(0, |resolved| resolved.row.y.each().len() as u16);
        for band in 1..=band_count {
            let y = band - 1;
            let freq = RangeShape {
                min: 20.0,
                max: 20000.0,
                unit: "Hz",
                decimals: 1,
            };
            if let Some(row) = params::fixed_row(ids.freq, facts).and_then(|resolved| {
                output.numeric(
                    resolved,
                    format!("eq{band}_freq"),
                    format!("Band {band} frequency"),
                    y,
                    freq,
                )
            }) {
                out.push(row);
            }
            let gain = RangeShape {
                min: -18.0,
                max: 18.0,
                unit: "dB",
                decimals: 2,
            };
            if let Some(row) = params::fixed_row(ids.gain, facts).and_then(|resolved| {
                output.numeric(
                    resolved,
                    format!("eq{band}_gain"),
                    format!("Band {band} gain"),
                    y,
                    gain,
                )
            }) {
                out.push(row);
            }
            let q = RangeShape {
                min: 0.1,
                max: 16.0,
                unit: "",
                decimals: 3,
            };
            if let Some(row) = params::fixed_row(ids.q, facts).and_then(|resolved| {
                output.numeric(
                    resolved,
                    format!("eq{band}_q"),
                    format!("Band {band} Q"),
                    y,
                    q,
                )
            }) {
                out.push(row);
            }
            if let Some(row) = params::fixed_row(ids.eq_type, facts).and_then(|resolved| {
                output.eq_type(
                    resolved,
                    format!("eq{band}_type"),
                    format!("Band {band} type"),
                    y,
                )
            }) {
                out.push(row);
            }
        }
        if let Some(row) = params::fixed_row(ids.hpf_on, facts)
            .and_then(|resolved| output.switch(resolved, "hpf_on", "High-pass filter"))
        {
            out.push(row);
        }
        let hpf_freq = RangeShape {
            min: 20.0,
            max: 2000.0,
            unit: "Hz",
            decimals: 1,
        };
        if let Some(row) = params::fixed_row(ids.hpf_freq, facts).and_then(|resolved| {
            output.numeric(
                resolved,
                "hpf_freq".to_string(),
                "High-pass frequency".to_string(),
                0,
                hpf_freq,
            )
        }) {
            out.push(row);
        }
        if let Some(row) = params::fixed_row(ids.lpf_on, facts)
            .and_then(|resolved| output.switch(resolved, "lpf_on", "Low-pass filter"))
        {
            out.push(row);
        }
        let lpf_freq = RangeShape {
            min: 20.0,
            max: 20000.0,
            unit: "Hz",
            decimals: 1,
        };
        if let Some(row) = params::fixed_row(ids.lpf_freq, facts).and_then(|resolved| {
            output.numeric(
                resolved,
                "lpf_freq".to_string(),
                "Low-pass frequency".to_string(),
                0,
                lpf_freq,
            )
        }) {
            out.push(row);
        }
    }
    out
}

fn locate(
    target: &Target,
    facts: &ModelFacts,
    control: &str,
) -> anyhow::Result<(params::ResolvedRow, u16)> {
    let ids = target.kind.rows();
    let (row_id, y) = match control {
        "eq_on" => (ids.eq_on, 0),
        "hpf_on" => (ids.hpf_on, 0),
        "lpf_on" => (ids.lpf_on, 0),
        "hpf_freq" => (ids.hpf_freq, 0),
        "lpf_freq" => (ids.lpf_freq, 0),
        _ => {
            let rest = control
                .strip_prefix("eq")
                .ok_or_else(|| anyhow!("yamaha: no output control {control}"))?;
            let (band, field) = rest
                .split_once('_')
                .ok_or_else(|| anyhow!("yamaha: no output control {control}"))?;
            let band: u16 = band
                .parse()
                .map_err(|_| anyhow!("yamaha: no output control {control}"))?;
            ensure!(band >= 1, "yamaha: no output control {control}");
            let y = band - 1;
            let row_id = match field {
                "freq" => ids.freq,
                "gain" => ids.gain,
                "q" => ids.q,
                "type" => ids.eq_type,
                _ => return Err(anyhow!("yamaha: no output control {control}")),
            };
            (row_id, y)
        }
    };
    let resolved = params::fixed_row(row_id, facts)
        .ok_or_else(|| anyhow!("yamaha: {control} is not available on this mixer"))?;
    ensure!(
        resolved.row.y.contains(y),
        "yamaha: no output control {control}"
    );
    Ok((resolved, y))
}

fn write(
    live: &Live,
    target_key: &str,
    control_id: &str,
    value: f32,
    expected: f32,
    snapshot: Option<&[DestinationControl]>,
) -> anyhow::Result<()> {
    let facts = live.facts;
    let mut state = live.state();
    let current_rows = controls(&facts, &state, state.generation);
    let target = targets(&facts)
        .into_iter()
        .find(|target| target.key == target_key)
        .ok_or_else(|| anyhow!("yamaha: no output target {target_key}"))?;
    let current = current_rows
        .iter()
        .find(|row| row.target == target_key && row.id == control_id)
        .ok_or_else(|| anyhow!("yamaha: no output control {control_id} on {target_key}"))?;
    ensure!(!current.read_only, "yamaha: {control_id} is read only");
    let (resolved, y) = locate(&target, &facts, control_id)?;
    let raw = match resolved.row.codec {
        Codec::Switch => {
            ensure!(
                value == 0.0 || value == 1.0,
                "yamaha: {control_id} expects 0 or 1"
            );
            resolved
                .row
                .codec
                .encode(&ParamValue::Bool(value == 1.0), &facts)?
        }
        _ => resolved
            .row
            .codec
            .encode(&ParamValue::Float(value), &facts)?,
    };
    if let Some(snapshot) = snapshot {
        let block: Vec<_> = current_rows
            .iter()
            .filter(|row| row.target == target_key && row.surface == current.surface)
            .cloned()
            .collect();
        ensure!(
            snapshot.len() == block.len() && snapshot.iter().all(|row| block.contains(row)),
            "Output processor changed; reopen the control"
        );
    }
    ensure!(
        current
            .current
            .as_ref()
            .is_some_and(|row| row.value == expected),
        "Destination changed; reopen the control"
    );
    live.admit_write()?;
    let key = StateKey {
        address: resolved.address,
        x: target.x,
        y,
    };
    let bytes = wire::set_value(resolved.address, target.x, y, &raw).into_bytes();
    live.queue_set(key, bytes)?;
    state.values.insert(key, raw);
    state.refused.remove(&key);
    Ok(())
}

impl YamahaDriver {
    pub(crate) fn output_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let state = live.state();
        controls(&live.facts, &state, state.generation)
    }

    pub(crate) fn write_output_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        write(live, target, control, value, expected, snapshot)
    }
}
