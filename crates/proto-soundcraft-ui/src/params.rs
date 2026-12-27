//! Parameter table for the Soundcraft Ui.
//!
//! Every read, write and incoming state key goes through [`rows`]. Adding a
//! control means adding one row to the part it belongs to; capabilities,
//! scopes, extra families and provider definitions follow from the rows.
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family, Root};
use crate::wire::Value;
pub use openfader_core::params::ParamDef;
use openfader_core::{ParamValue, StripId, StripKind};
use std::collections::HashMap;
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
    /// EQ frequency law, of which a filter uses only `min..=max` Hz.
    Frequency { min: f32, max: f32 },
    /// Curved time law in milliseconds.
    Time { min: f32, max: f32 },
    /// Compression ratio, the inverse of the position.
    Ratio,
    /// Whole numbers from 0 to `max`.
    Step { max: u8 },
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
            Codec::Frequency { min, max } => {
                let hz = crate::law::frequency(position(value)?) as f32;
                Ok(ParamValue::Float(hz.clamp(*min, *max)))
            }
            Codec::Time { min, max } => {
                let ms = crate::law::curved_time(position(value)?, (*min).into(), (*max).into());
                Ok(ParamValue::Float(ms as f32))
            }
            Codec::Ratio => Ok(ParamValue::Float(
                crate::law::ratio(position(value)?) as f32
            )),
            Codec::Step { max } => {
                let step = number(value)?;
                anyhow::ensure!(
                    step.fract() == 0.0 && (0.0..=f64::from(*max)).contains(&step),
                    "soundcraft-ui: {step} out of range 0..{max}"
                );
                Ok(ParamValue::Float(step as f32))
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
                    *number >= min.min(*max) && *number <= min.max(*max),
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
            Codec::Frequency { min, max } => {
                let hz = float_in(value, *min, *max)?;
                Ok(Value::Number(crate::law::frequency_position(hz)))
            }
            Codec::Time { min, max } => {
                let ms = float_in(value, *min, *max)?;
                Ok(Value::Number(crate::law::curved_time_position(
                    ms,
                    (*min).into(),
                    (*max).into(),
                )))
            }
            Codec::Ratio => {
                let ratio = float_in(value, 1.0, crate::law::LIMIT_RATIO)?;
                Ok(Value::Number(crate::law::ratio_position(ratio)))
            }
            Codec::Step { max } => {
                let step = float_in(value, 0.0, (*max).into())?;
                anyhow::ensure!(
                    step.fract() == 0.0,
                    "soundcraft-ui: {step} is not a whole number"
                );
                Ok(Value::Number(step))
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

fn position(value: &Value) -> anyhow::Result<f64> {
    let position = number(value)?;
    anyhow::ensure!(
        (0.0..=1.0).contains(&position),
        "soundcraft-ui: position {position} out of range 0..1"
    );
    Ok(position)
}

fn float_in(value: &ParamValue, min: f32, max: f32) -> anyhow::Result<f64> {
    let ParamValue::Float(number) = value else {
        anyhow::bail!("soundcraft-ui: expected number");
    };
    anyhow::ensure!(
        (min..=max).contains(number),
        "soundcraft-ui: {number} out of range {min}..{max}"
    );
    Ok(f64::from(*number))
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
    /// A second switch that must be on as well for this one to be on.
    pub needs: Option<&'static str>,
    /// Real range, where it differs from the shared catalogue.
    pub range: Option<(f32, f32)>,
    /// Definition for a provider-owned id not in the canonical catalogue.
    pub def: Option<ParamDef>,
}

pub const fn row(
    id: &'static str,
    suffix: &'static str,
    codec: Codec,
    families: &'static [Family],
) -> Row {
    Row {
        id,
        suffix,
        codec,
        families,
        models: models::ALL_MODELS,
        needs: None,
        range: None,
        def: None,
    }
}

impl Row {
    pub const fn models(mut self, models: u8) -> Self {
        self.models = models;
        self
    }

    pub const fn needs(mut self, suffix: &'static str) -> Self {
        self.needs = Some(suffix);
        self
    }

    pub const fn range(mut self, min: f32, max: f32) -> Self {
        self.range = Some((min, max));
        self
    }

    pub const fn def(mut self, def: ParamDef) -> Self {
        self.def = Some(def);
        self
    }

    fn applies(&self, family: Family, facts: &ModelFacts) -> bool {
        self.families.contains(&family) && self.models & facts.model.bit() != 0
    }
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

/// All parameters of this driver, one part per area of the mixer.
static PARTS: &[&[Row]] = &[
    BASICS,
    crate::input::ROWS,
    crate::sends::ROWS,
    crate::eq::ROWS,
    crate::dynamics::ROWS,
];

pub fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

static BASICS: &[Row] = &[
    row("fader", "mix", Codec::Position, ALL_FAMILIES),
    row("mute", "mute", Codec::Switch, ALL_FAMILIES),
    row("name", "name", Codec::Text, ALL_FAMILIES),
    row(
        "pan",
        "pan",
        Codec::Funcs {
            decode: pan_decode,
            encode: pan_encode,
        },
        PAN_FAMILIES,
    ),
];

pub fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    rows().find(|row| row.id == id && row.applies(family, facts))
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

/// Value of one row on one strip, from what the mixer reported.
pub fn read(
    row: &Row,
    strip: StripId,
    facts: &ModelFacts,
    store: &HashMap<String, Value>,
) -> anyhow::Result<ParamValue> {
    let raw = |suffix: &str| {
        let key = strips::key(strip, suffix, facts)
            .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: strip {} has no key", strip.0))?;
        store
            .get(&key)
            .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: {key} not reported"))
    };
    let value = row
        .codec
        .decode(raw(row.suffix)?)
        .map_err(|error| error.context(format!("soundcraft-ui: {}", row.suffix)))?;
    match (row.needs, value) {
        (Some(other), ParamValue::Bool(on)) => Ok(ParamValue::Bool(on && switch(raw(other)?)?)),
        (_, value) => Ok(value),
    }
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

/// What a change of this key means, read from the state it is already part of.
pub fn updates_for_key(
    key: &str,
    facts: &ModelFacts,
    store: &HashMap<String, Value>,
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
            "mix" => match store.get(key) {
                Some(value) => vec![(StripId(0), "_main_fader", Codec::Position.decode(value)?)],
                None => Vec::new(),
            },
            _ => Vec::new(),
        });
    };
    // One key can stand for more than one parameter.
    let mut updates = Vec::new();
    let concerned = |row: &&Row| row.suffix == suffix || row.needs == Some(suffix);
    for row in rows().filter(concerned).filter(|row| row.applies(family, facts)) {
        let value = read(row, strip, facts, store)?;
        if let Some(id) = master_param(family, row.id) {
            updates.push((StripId(index as u16), id, value.clone()));
        }
        updates.push((strip, row.id, value));
    }
    Ok(updates)
}

struct Derived {
    capabilities: Vec<&'static str>,
    defs: Vec<ParamDef>,
    ranges: Vec<(&'static str, f32, f32)>,
    scopes: Vec<(&'static str, &'static [StripKind])>,
    extras: Vec<(&'static str, &'static [&'static str])>,
}

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

fn push_new<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

fn derive(facts: &ModelFacts) -> Derived {
    let own = || rows().filter(|row| row.models & facts.model.bit() != 0);
    let mut ids: Vec<&'static str> = Vec::new();
    for row in own() {
        push_new(&mut ids, row.id);
    }
    let mut defs: Vec<ParamDef> = Vec::new();
    let mut ranges = Vec::new();
    let mut scopes = Vec::new();
    let mut extras = Vec::new();
    for id in &ids {
        defs.extend(own().filter(|row| row.id == *id).find_map(|row| row.def));
        if let Some((min, max)) = own().filter(|row| row.id == *id).find_map(|row| row.range) {
            ranges.push((*id, min, max));
        }
        let mut canonical: Vec<StripKind> = Vec::new();
        let mut custom: Vec<StripKind> = Vec::new();
        let mut families: Vec<&'static str> = Vec::new();
        for family in own().filter(|row| row.id == *id).flat_map(|row| row.families) {
            match family.kind() {
                kind @ StripKind::Custom(_) => {
                    push_new(&mut custom, kind);
                    push_new(&mut families, family.key());
                }
                kind => push_new(&mut canonical, kind),
            }
        }
        scopes.push((*id, leak(if canonical.is_empty() { custom } else { canonical })));
        if !families.is_empty() {
            extras.push((*id, leak(families)));
        }
    }
    Derived {
        capabilities: ids,
        defs,
        ranges,
        scopes,
        extras,
    }
}

fn derived(facts: &ModelFacts) -> &'static Derived {
    static DERIVED: [OnceLock<Derived>; models::ALL.len()] =
        [const { OnceLock::new() }; models::ALL.len()];
    DERIVED[facts.model as usize].get_or_init(|| derive(facts))
}

pub fn capabilities(facts: &ModelFacts) -> &'static [&'static str] {
    &derived(facts).capabilities
}

pub fn param_defs(facts: &ModelFacts) -> &'static [ParamDef] {
    &derived(facts).defs
}

pub fn range_overrides(facts: &ModelFacts) -> &'static [(&'static str, f32, f32)] {
    &derived(facts).ranges
}

pub fn scope_restrictions(facts: &ModelFacts) -> Vec<(&'static str, &'static [StripKind])> {
    derived(facts).scopes.clone()
}

pub fn extra_param_families(id: &str, facts: &ModelFacts) -> &'static [&'static str] {
    derived(facts)
        .extras
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(&[], |(_, families)| *families)
}

/// Strips of the current model that have this parameter.
pub fn applicable_strips(id: &str, facts: &ModelFacts) -> Vec<u16> {
    (0..strips::strip_count(facts) as u16)
        .filter(|strip| {
            strips::resolve(StripId(*strip), facts)
                .is_some_and(|(family, _)| row_for(id, family, facts).is_some())
        })
        .collect()
}
