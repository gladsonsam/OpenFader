//! Parameter table for the Soundcraft Ui.
//!
//! Every read, write and incoming state key goes through [`TABLE`]. Adding a
//! control means adding one row; capabilities, scopes, extra families and
//! provider definitions follow from the table.
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family, Root};
use crate::wire::Value;
pub use openfader_core::params::ParamDef;
use openfader_core::{ParamValue, StripId, StripKind};
use std::sync::OnceLock;

pub type DecodeFn = fn(&Value) -> anyhow::Result<ParamValue>;
pub type EncodeFn = fn(&ParamValue) -> anyhow::Result<Value>;

#[derive(Clone, Copy, Debug)]
pub enum Codec {
    /// Raw normalized position 0..1.
    Position,
    /// Wire number 0/1 as a bool.
    Switch,
    /// Wire number 1/0 as the inverse of a bool.
    InvertedSwitch,
    /// Normalized wire 0..1 mapped linearly to `min..=max`.
    LinearRange { min: f32, max: f32 },
    /// Normalized wire 0..1 mapped logarithmically to `min..=max`.
    LogRange { min: f32, max: f32 },
    /// Text value as stored.
    Text,
    /// Arbitrary wire conversion pair.
    Funcs { decode: DecodeFn, encode: EncodeFn },
}

impl Codec {
    pub fn decode(&self, value: &Value) -> anyhow::Result<ParamValue> {
        match self {
            Codec::Position => {
                let number = number(value)?;
                anyhow::ensure!(
                    (0.0..=1.0).contains(&number),
                    "soundcraft-ui: position {number} out of range 0..1"
                );
                Ok(ParamValue::Float(number as f32))
            }
            Codec::Switch => Ok(ParamValue::Bool(switch(value)?)),
            Codec::InvertedSwitch => Ok(ParamValue::Bool(!switch(value)?)),
            Codec::LinearRange { min, max } => {
                let number = number(value)?;
                anyhow::ensure!(
                    (0.0..=1.0).contains(&number),
                    "soundcraft-ui: wire value {number} out of range 0..1"
                );
                Ok(ParamValue::Float(min + number as f32 * (max - min)))
            }
            Codec::LogRange { min, max } => {
                let number = number(value)?;
                anyhow::ensure!(
                    (0.0..=1.0).contains(&number),
                    "soundcraft-ui: wire value {number} out of range 0..1"
                );
                let value = f64::from(*min) * (f64::from(*max) / f64::from(*min)).powf(number);
                Ok(ParamValue::Float(value as f32))
            }
            Codec::Text => match value {
                Value::Text(text) => Ok(ParamValue::Text(text.clone())),
                Value::Number(_) => anyhow::bail!("soundcraft-ui: expected text"),
            },
            Codec::Funcs { decode, .. } => decode(value),
        }
    }

    pub fn encode(&self, value: &ParamValue) -> anyhow::Result<Value> {
        match self {
            Codec::Position => {
                let ParamValue::Float(number) = value else {
                    anyhow::bail!("soundcraft-ui: expected number");
                };
                anyhow::ensure!(
                    number.is_finite() && (0.0..=1.0).contains(number),
                    "soundcraft-ui: position {number} out of range 0..1"
                );
                Ok(Value::Number(f64::from(*number)))
            }
            Codec::Switch => {
                let ParamValue::Bool(value) = value else {
                    anyhow::bail!("soundcraft-ui: expected bool");
                };
                Ok(Value::Number(if *value { 1.0 } else { 0.0 }))
            }
            Codec::InvertedSwitch => {
                let ParamValue::Bool(value) = value else {
                    anyhow::bail!("soundcraft-ui: expected bool");
                };
                Ok(Value::Number(if *value { 0.0 } else { 1.0 }))
            }
            Codec::LinearRange { min, max } => {
                let ParamValue::Float(number) = value else {
                    anyhow::bail!("soundcraft-ui: expected number");
                };
                anyhow::ensure!(
                    number.is_finite() && number >= min && number <= max,
                    "soundcraft-ui: {number} out of range {min}..{max}"
                );
                Ok(Value::Number(f64::from((number - min) / (max - min))))
            }
            Codec::LogRange { min, max } => {
                let ParamValue::Float(number) = value else {
                    anyhow::bail!("soundcraft-ui: expected number");
                };
                anyhow::ensure!(
                    number.is_finite()
                        && *number >= (*min).min(*max)
                        && *number <= (*min).max(*max)
                        && *min > 0.0
                        && *max > 0.0,
                    "soundcraft-ui: {number} out of range {min}..{max}"
                );
                let wire = (f64::from(*number) / f64::from(*min)).ln()
                    / (f64::from(*max) / f64::from(*min)).ln();
                Ok(Value::Number(wire))
            }
            Codec::Text => {
                let ParamValue::Text(text) = value else {
                    anyhow::bail!("soundcraft-ui: expected text");
                };
                Ok(Value::Text(text.clone()))
            }
            Codec::Funcs { encode, .. } => encode(value),
        }
    }
}

fn number(value: &Value) -> anyhow::Result<f64> {
    match value {
        Value::Number(number) if number.is_finite() => Ok(*number),
        Value::Number(_) => anyhow::bail!("soundcraft-ui: value is not finite"),
        Value::Text(_) => anyhow::bail!("soundcraft-ui: expected number"),
    }
}

fn switch(value: &Value) -> anyhow::Result<bool> {
    match number(value)? {
        0.0 => Ok(false),
        1.0 => Ok(true),
        other => anyhow::bail!("soundcraft-ui: switch value {other} out of range 0..1"),
    }
}

fn pan_decode(value: &Value) -> anyhow::Result<ParamValue> {
    let position = number(value)?;
    anyhow::ensure!(
        (0.0..=1.0).contains(&position),
        "soundcraft-ui: pan position {position} out of range 0..1"
    );
    Ok(ParamValue::Float(crate::law::pan_from_position(position)))
}

fn pan_encode(value: &ParamValue) -> anyhow::Result<Value> {
    let ParamValue::Float(pan) = value else {
        anyhow::bail!("soundcraft-ui: expected number");
    };
    Ok(Value::Number(crate::law::pan_to_position(*pan)?))
}

pub struct Row {
    pub id: &'static str,
    /// Key suffix after the strip root, such as `mix` or `mute`.
    pub suffix: &'static str,
    pub codec: Codec,
    pub families: &'static [Family],
    /// Bit mask of models from [`crate::models`].
    pub models: u8,
    /// Definition for a provider-owned id not in the canonical catalogue.
    pub def: Option<ParamDef>,
}

const ALL_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::Dca,
];
const PAN_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
];

/// The one parameter table of this driver.
pub static TABLE: &[Row] = &[
    Row {
        id: "fader",
        suffix: "mix",
        codec: Codec::Position,
        families: ALL_FAMILIES,
        models: models::ALL_MODELS,
        def: None,
    },
    Row {
        id: "mute",
        suffix: "mute",
        codec: Codec::Switch,
        families: ALL_FAMILIES,
        models: models::ALL_MODELS,
        def: None,
    },
    Row {
        id: "name",
        suffix: "name",
        codec: Codec::Text,
        families: ALL_FAMILIES,
        models: models::ALL_MODELS,
        def: None,
    },
    Row {
        id: "pan",
        suffix: "pan",
        codec: Codec::Funcs {
            decode: pan_decode,
            encode: pan_encode,
        },
        families: PAN_FAMILIES,
        models: models::ALL_MODELS,
        def: None,
    },
];

pub fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    TABLE.iter().find(|row| {
        row.id == id
            && row.families.contains(&family)
            && row.models & facts.model.bit() != 0
    })
}

/// Row and wire key for one strip parameter on the current model.
pub fn lookup(
    id: &str,
    strip: StripId,
    facts: &ModelFacts,
) -> anyhow::Result<(&'static Row, String)> {
    let (family, _) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: strip {} does not exist", strip.0))?;
    let row = row_for(id, family, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: {id} is not available on this strip"))?;
    let key = strips::key(strip, row.suffix, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: strip {} has no key", strip.0))?;
    Ok((row, key))
}

/// The engine follows the masters of the outputs under names of their own.
fn master_param(family: Family, id: &str) -> Option<&'static str> {
    match (family, id) {
        (Family::Bus, "fader") => Some("_bus_fader"),
        (Family::Bus, "mute") => Some("_bus_mute"),
        (Family::Sub, "fader") => Some("_subgroup_fader"),
        (Family::Sub, "mute") => Some("_subgroup_mute"),
        _ => None,
    }
}

/// Decode one incoming state key into the updates it stands for.
pub fn updates_for_key(
    key: &str,
    value: &Value,
    facts: &ModelFacts,
) -> anyhow::Result<Vec<(StripId, &'static str, ParamValue)>> {
    let Some((root, suffix)) = strips::parse(key, facts) else {
        return Ok(Vec::new());
    };
    let Root::Strip {
        strip,
        family,
        index,
    } = root
    else {
        return Ok(match suffix {
            "mix" => vec![(StripId(0), "_main_fader", Codec::Position.decode(value)?)],
            _ => Vec::new(),
        });
    };
    let Some(row) = TABLE.iter().find(|row| {
        row.suffix == suffix
            && row.families.contains(&family)
            && row.models & facts.model.bit() != 0
    }) else {
        return Ok(Vec::new());
    };
    let value = row.codec.decode(value)?;
    let mut updates = vec![(strip, row.id, value.clone())];
    if let Some(id) = master_param(family, row.id) {
        updates.push((StripId(index as u16), id, value));
    }
    Ok(updates)
}

struct Derived {
    capabilities: Vec<&'static str>,
    defs: Vec<ParamDef>,
    scopes: Vec<(&'static str, &'static [StripKind])>,
    extras: Vec<(&'static str, &'static [&'static str])>,
}

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

fn derived() -> &'static Derived {
    static DERIVED: OnceLock<Derived> = OnceLock::new();
    DERIVED.get_or_init(|| {
        let mut ids: Vec<&'static str> = Vec::new();
        for row in TABLE {
            if !ids.contains(&row.id) {
                ids.push(row.id);
            }
        }
        let mut defs = Vec::new();
        let mut seen_defs: Vec<&'static str> = Vec::new();
        for row in TABLE {
            if let Some(def) = row.def {
                if !seen_defs.contains(&def.id) {
                    seen_defs.push(def.id);
                    defs.push(def);
                }
            }
        }
        let mut scopes = Vec::new();
        let mut extras = Vec::new();
        for id in &ids {
            let mut kinds: Vec<StripKind> = Vec::new();
            let mut canonical: Vec<StripKind> = Vec::new();
            let mut families: Vec<&'static str> = Vec::new();
            for row in TABLE.iter().filter(|row| row.id == *id) {
                for family in row.families {
                    let kind = family.kind();
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                    if !matches!(kind, StripKind::Custom(_)) && !canonical.contains(&kind) {
                        canonical.push(kind);
                    }
                    if matches!(kind, StripKind::Custom(_)) && !families.contains(&family.key()) {
                        families.push(family.key());
                    }
                }
            }
            let restricted = if canonical.is_empty() {
                kinds
            } else {
                canonical
            };
            if !restricted.is_empty() {
                scopes.push((*id, leak(restricted)));
            }
            if !families.is_empty() {
                extras.push((*id, leak(families)));
            }
        }
        Derived {
            capabilities: ids,
            defs,
            scopes,
            extras,
        }
    })
}

pub fn capabilities() -> &'static [&'static str] {
    &derived().capabilities
}

pub fn param_defs() -> &'static [ParamDef] {
    &derived().defs
}

pub fn scope_restrictions() -> Vec<(&'static str, &'static [StripKind])> {
    derived().scopes.clone()
}

pub fn extra_param_families(id: &str) -> &'static [&'static str] {
    derived()
        .extras
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(&[], |(_, families)| *families)
}

