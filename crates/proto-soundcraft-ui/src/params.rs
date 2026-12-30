//! Parameter table for the Soundcraft Ui.
//!
//! Every read, write and incoming state key goes through [`rows`]. Adding a
//! control means adding one row to the part it belongs to; capabilities,
//! scopes, extra families and provider definitions follow from the rows.
use crate::models::{self, ModelFacts};
use crate::stereo::{self, Reach};
use crate::strips::{self, Family, Root};
use crate::wire::Value;
pub use openfader_core::params::{ParamDef, ParamKindRange};
use openfader_core::{ParamValue, StripId, StripKind};
use std::collections::HashMap;
use std::sync::OnceLock;

pub(crate) type State = HashMap<String, Value>;

pub type DecodeFn = fn(&Value) -> anyhow::Result<ParamValue>;
pub type EncodeFn = fn(&ParamValue) -> anyhow::Result<Value>;
pub type PairDecodeFn = fn(&Value, &Value) -> anyhow::Result<ParamValue>;
pub type PairEncodeFn = fn(&ParamValue) -> anyhow::Result<(Value, Value)>;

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
    /// Milliseconds, which the mixer keeps in seconds.
    Delay { max: f32 },
    /// Whether the one group of this strip is this one. -1 is no group.
    Member { number: u8 },
    /// One of the switches that share a number.
    Bit { bit: u8 },
    /// Text value as stored.
    Text,
    /// Arbitrary wire conversion pair.
    Funcs { decode: DecodeFn, encode: EncodeFn },
    /// One value held across two wire keys.
    Pair { decode: PairDecodeFn, encode: PairEncodeFn },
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
            Codec::Ratio => Ok(ParamValue::Float(crate::law::ratio(position(value)?) as f32)),
            Codec::Step { max } => {
                let step = number(value)?;
                anyhow::ensure!(
                    step.fract() == 0.0 && (0.0..=f64::from(*max)).contains(&step),
                    "soundcraft-ui: {step} out of range 0..{max}"
                );
                Ok(ParamValue::Float(step as f32))
            }
            Codec::Delay { max } => {
                let ms = number(value)? as f32 * 1000.0;
                anyhow::ensure!(
                    (0.0..=*max).contains(&ms),
                    "soundcraft-ui: delay of {ms} ms out of range 0..{max}"
                );
                Ok(ParamValue::Float(ms))
            }
            Codec::Member { number: own } => {
                Ok(ParamValue::Bool(number(value)? == f64::from(*own)))
            }
            Codec::Bit { bit } => {
                let bits = number(value)?;
                anyhow::ensure!(
                    bits.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&bits),
                    "soundcraft-ui: {bits} out of range"
                );
                Ok(ParamValue::Bool(bits as u32 & (1 << bit) != 0))
            }
            Codec::Text => match value {
                Value::Text(text) => Ok(ParamValue::Text(text.clone())),
                Value::Number(_) => anyhow::bail!("soundcraft-ui: expected text"),
            },
            Codec::Funcs { decode, .. } => decode(value),
            Codec::Pair { .. } => anyhow::bail!("soundcraft-ui: this value needs two keys"),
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
            Codec::Delay { max } => Ok(Value::Number(float_in(value, 0.0, *max)? / 1000.0)),
            Codec::Member { .. } | Codec::Bit { .. } => {
                anyhow::bail!("soundcraft-ui: the value of the other groups is needed")
            }
            Codec::Text => {
                let ParamValue::Text(text) = value else {
                    anyhow::bail!("soundcraft-ui: expected text");
                };
                Ok(Value::Text(text.clone()))
            }
            Codec::Funcs { encode, .. } => encode(value),
            Codec::Pair { .. } => anyhow::bail!("soundcraft-ui: this value needs two keys"),
        }
    }

    pub fn decode_pair(&self, first: &Value, second: Option<&Value>) -> anyhow::Result<ParamValue> {
        match self {
            Codec::Pair { decode, .. } => {
                let second = second.ok_or_else(|| anyhow::anyhow!("soundcraft-ui: the second key is not reported"))?;
                decode(first, second)
            }
            _ => self.decode(first),
        }
    }

    pub fn encode_pair(&self, value: &ParamValue) -> anyhow::Result<(Value, Value)> {
        match self {
            Codec::Pair { encode, .. } => encode(value),
            _ => anyhow::bail!("soundcraft-ui: this value uses one key"),
        }
    }

    /// As [`encode`](Self::encode), for a number that holds more than this.
    pub fn encode_over(&self, value: &ParamValue, current: &Value) -> anyhow::Result<Value> {
        let on = match (self, value) {
            (Codec::Member { .. } | Codec::Bit { .. }, ParamValue::Bool(on)) => *on,
            _ => return self.encode(value),
        };
        if self.decode(current)? == *value {
            return Ok(current.clone());
        }
        Ok(Value::Number(match self {
            Codec::Bit { bit } if on => number(current)? + f64::from(1_u32 << bit),
            Codec::Bit { bit } => number(current)? - f64::from(1_u32 << bit),
            Codec::Member { number } if on => (*number).into(),
            _ => -1.0,
        }))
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

pub(crate) const PAN: Codec = Codec::Funcs {
    decode: pan_decode,
    encode: pan_encode,
};

/// Written for both strips at once, never as a setting of one.
const LINK: Codec = Codec::Funcs {
    decode: |value| match number(value)? {
        -1.0 => Ok(ParamValue::Bool(false)),
        0.0 | 1.0 => Ok(ParamValue::Bool(true)),
        other => anyhow::bail!("soundcraft-ui: {other} is not a side"),
    },
    encode: |_| anyhow::bail!("soundcraft-ui: a link belongs to two strips"),
};

pub struct Row {
    pub id: &'static str,
    /// Key suffix after the strip root, such as `mix` or `mute`.
    pub suffix: &'static str,
    pub codec: Codec,
    /// A second wire key that together with the first is one value.
    pub second: Option<&'static str>,
    pub families: &'static [Family],
    /// Bit mask of models from [`crate::models`].
    pub models: u8,
    /// A second switch, and how it must be for this one to have an effect.
    pub companion: Option<(&'static str, bool)>,
    /// Hidden where the mixer does not report this key.
    pub reported: bool,
    /// Kept with the preamp and not with the strip.
    pub at_socket: bool,
    /// What it changes in a pair of linked strips.
    pub reach: Reach,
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
        second: None,
        families,
        models: models::ALL_MODELS,
        companion: None,
        reported: false,
        at_socket: false,
        reach: Reach::Pair,
        range: None,
        def: None,
    }
}

impl Row {
    pub const fn second(mut self, suffix: &'static str) -> Self {
        self.second = Some(suffix);
        self
    }

    pub const fn models(mut self, models: u8) -> Self {
        self.models = models;
        self
    }

    pub const fn companion(mut self, suffix: &'static str, on: bool) -> Self {
        self.companion = Some((suffix, on));
        self
    }

    pub const fn reported(mut self) -> Self {
        self.reported = true;
        self
    }

    pub const fn at_socket(mut self) -> Self {
        self.at_socket = true;
        self
    }

    pub const fn reach(mut self, reach: Reach) -> Self {
        self.reach = reach;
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

    /// Whether other settings can change with this one.
    pub(crate) fn is_shared(&self) -> bool {
        self.at_socket || matches!(self.codec, Codec::Member { .. } | Codec::Bit { .. })
    }

    pub(crate) fn applies(&self, family: Family, facts: &ModelFacts) -> bool {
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
    crate::sends::AUX,
    crate::sends::AUX_PAN,
    crate::sends::MATRIX,
    crate::sends::EFFECTS,
    crate::groups::ROWS,
    crate::eq::ROWS,
    crate::dynamics::ROWS,
    crate::automix::ROWS,
];

pub fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

static BASICS: &[Row] = &[
    row("fader", "mix", Codec::Position, ALL_FAMILIES),
    // A strip that was opened by hand is heard in spite of every mute.
    row("mute", "mute", Codec::Switch, ALL_FAMILIES).companion("forceunmute", false),
    row("name", "name", Codec::Text, ALL_FAMILIES).reach(Reach::Own),
    row("pan", "pan", PAN, PAN_FAMILIES).reach(Reach::Own),
    row("link", "stereoIndex", LINK, stereo::LINKABLE).reach(Reach::Own),
];

pub fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    rows().find(|row| row.id == id && row.applies(family, facts))
}

/// Row and wire key for one strip parameter on the current model.
pub fn lookup(
    id: &str,
    strip: StripId,
    facts: &ModelFacts,
    state: &State,
) -> anyhow::Result<(&'static Row, String)> {
    let (family, _) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: strip {} does not exist", strip.0))?;
    let row = row_for(id, family, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: {id} is not available on this strip"))?;
    Ok((row, wire_key(row, row.suffix, strip, facts, state)?))
}

/// Row that keeps its value at this place of a strip.
pub(crate) fn row_at(suffix: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    rows().find(|row| row.suffix == suffix && row.applies(family, facts))
}

pub(crate) fn wire_key(
    row: &Row,
    suffix: &str,
    strip: StripId,
    facts: &ModelFacts,
    state: &State,
) -> anyhow::Result<String> {
    if row.at_socket {
        let (root, _) = crate::input::socket(strip, facts, state)?;
        return Ok(format!("{root}.{suffix}"));
    }
    strips::key(strip, suffix, facts)
        .ok_or_else(|| anyhow::anyhow!("soundcraft-ui: strip {} has no key", strip.0))
}

/// Value of one row on one strip, from what the mixer reported.
pub fn read(
    row: &Row,
    strip: StripId,
    facts: &ModelFacts,
    state: &State,
) -> anyhow::Result<ParamValue> {
    let raw = |suffix: &str| {
        let key = wire_key(row, suffix, strip, facts, state)?;
        let value = state.get(&key);
        value.ok_or_else(|| anyhow::anyhow!("soundcraft-ui: {key} not reported"))
    };
    let other = match row.second {
        Some(suffix) => Some(raw(suffix)?),
        None => None,
    };
    let value = row
        .codec
        .decode_pair(raw(row.suffix)?, other)
        .map_err(|error| error.context(format!("soundcraft-ui: {}", row.suffix)))?;
    match (row.companion, value) {
        (Some((other, wanted)), ParamValue::Bool(on)) => {
            Ok(ParamValue::Bool(on && switch(raw(other)?)? == wanted))
        }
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
    state: &State,
) -> anyhow::Result<Vec<(StripId, &'static str, ParamValue)>> {
    let Some((root, suffix)) = strips::parse(key, facts) else {
        let players = match key.rsplit_once('.') {
            Some((_, suffix)) if facts.patched => {
                Some((suffix, crate::input::players(key, facts, state)))
            }
            _ => None,
        };
        let updates = players.into_iter().flat_map(|(suffix, players)| {
            let players = players.into_iter();
            players.flat_map(move |strip| preamp_updates(strip, Some(suffix), facts, state))
        });
        return Ok(updates.collect());
    };
    let Root::Strip {
        strip,
        family,
        index,
    } = root
    else {
        return Ok(match suffix {
            "mix" => match state.get(key) {
                Some(value) => vec![(StripId(0), "_main_fader", Codec::Position.decode(value)?)],
                None => Vec::new(),
            },
            _ => Vec::new(),
        });
    };
    // One key can stand for more than one parameter.
    let mut updates = Vec::new();
    let concerned = |row: &&Row| {
        let suffixes = [
            Some(row.suffix),
            row.companion.map(|(other, _)| other),
            row.second,
        ];
        let moved = row.at_socket && facts.patched;
        row.applies(family, facts) && !moved && suffixes.contains(&Some(suffix))
    };
    for row in rows().filter(concerned) {
        let value = read(row, strip, facts, state)?;
        if let Some(id) = master_param(family, row.id) {
            updates.push((StripId(index as u16), id, value.clone()));
        }
        updates.push((strip, row.id, value));
    }
    if suffix == "src" {
        updates.extend(preamp_updates(strip, None, facts, state));
    }
    Ok(updates)
}

/// Settings of the preamp that this input plays, all or one of them.
fn preamp_updates<'a>(
    strip: StripId,
    suffix: Option<&'a str>,
    facts: &'a ModelFacts,
    state: &'a State,
) -> impl Iterator<Item = (StripId, &'static str, ParamValue)> + 'a {
    let concerned = move |row: &&'static Row| {
        row.at_socket
            && row.applies(Family::Ch, facts)
            && suffix.is_none_or(|suffix| row.suffix == suffix)
            && crate::input::has_socket(row.id, strip, facts, state)
    };
    let value =
        move |row: &'static Row| Some((strip, row.id, read(row, strip, facts, state).ok()?));
    rows().filter(concerned).filter_map(value)
}

struct Derived {
    capabilities: Vec<&'static str>,
    defs: Vec<ParamDef>,
    ranges: Vec<(&'static str, f32, f32)>,
    kind_ranges: Vec<ParamKindRange>,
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
    // Names with a line in front are only between the driver and the engine.
    let own =
        || rows().filter(|row| row.models & facts.model.bit() != 0 && !row.id.starts_with('_'));
    let mut ids: Vec<&'static str> = Vec::new();
    for row in own() {
        push_new(&mut ids, row.id);
    }
    let mut defs: Vec<ParamDef> = Vec::new();
    let mut ranges = Vec::new();
    let mut kind_ranges = Vec::new();
    let mut scopes = Vec::new();
    let mut extras = Vec::new();
    for id in &ids {
        defs.extend(own().filter(|row| row.id == *id).find_map(|row| row.def));
        if let Some((min, max)) = own().filter(|row| row.id == *id).find_map(|row| row.range) {
            // The engine keeps one range for the family of mixers. A model with
            // a smaller one says so for every kind of strip.
            let widest = widest(id, (min, max));
            ranges.push((*id, widest.0, widest.1));
            if widest != (min, max) {
                let mut kinds = Vec::new();
                for family in own()
                    .filter(|row| row.id == *id)
                    .flat_map(|row| row.families)
                {
                    push_new(&mut kinds, family.kind());
                }
                kind_ranges.extend(kinds.into_iter().map(|kind| ParamKindRange {
                    id,
                    kind,
                    min,
                    max,
                }));
            }
        }
        let mut canonical: Vec<StripKind> = Vec::new();
        let mut custom: Vec<StripKind> = Vec::new();
        let mut families: Vec<&'static str> = Vec::new();
        for family in own()
            .filter(|row| row.id == *id)
            .flat_map(|row| row.families)
        {
            match family.kind() {
                kind @ StripKind::Custom(_) => {
                    push_new(&mut custom, kind);
                    push_new(&mut families, family.key());
                }
                kind => push_new(&mut canonical, kind),
            }
        }
        scopes.push((
            *id,
            leak(if canonical.is_empty() {
                custom
            } else {
                canonical
            }),
        ));
        if !families.is_empty() {
            extras.push((*id, leak(families)));
        }
    }
    Derived {
        capabilities: ids,
        defs,
        ranges,
        kind_ranges,
        scopes,
        extras,
    }
}

/// Range that holds a parameter on every model.
fn widest(id: &str, own: (f32, f32)) -> (f32, f32) {
    let ranges = rows()
        .filter(|row| row.id == id)
        .filter_map(|row| row.range);
    ranges.fold(own, |all, range| (all.0.min(range.0), all.1.max(range.1)))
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

pub fn kind_ranges(facts: &ModelFacts) -> &'static [ParamKindRange] {
    &derived(facts).kind_ranges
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

/// Strips of the current model that have this parameter. Without a state,
/// every input counts as one with a preamp.
pub fn applicable_strips(id: &str, facts: &ModelFacts, state: Option<&State>) -> Vec<u16> {
    let has = |strip: &u16| {
        let strip = StripId(*strip);
        let fits = |(family, index): &(Family, usize)| {
            state.is_none_or(|state| crate::sends::feeds(id, *family, *index, state))
        };
        let place = strips::resolve(strip, facts).filter(fits);
        let row = place.and_then(|(family, _)| row_for(id, family, facts));
        row.is_some_and(|row| {
            let reported = state.is_none_or(|state| {
                let own = !row.reported
                    || strips::key(strip, row.suffix, facts)
                        .is_some_and(|key| state.contains_key(&key));
                own && row.second.is_none_or(|suffix| {
                    strips::key(strip, suffix, facts)
                        .is_some_and(|key| state.contains_key(&key))
                })
            });
            let state = state.filter(|_| row.at_socket);
            reported && state.is_none_or(|state| crate::input::has_socket(id, strip, facts, state))
        })
    };
    (0..strips::strip_count(facts) as u16).filter(has).collect()
}
