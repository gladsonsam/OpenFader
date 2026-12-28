//! Parameter table of the Yamaha mixers.
//!
//! Every read, write and incoming state message goes through [`rows`].
//! Adding a control means adding one row; capabilities, scopes, families and
//! state updates follow from the rows.
use crate::link::{Live, StateKey};
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family};
use crate::wire::{self, WireValue};
use crate::YamahaDriver;
use anyhow::{anyhow, bail, ensure};
pub use openfader_core::params::{ParamChoice, ParamDef, ParamKindRange, ParamPresentation};
use openfader_core::{ParamValue, StripId, StripKind};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

pub(crate) type Update = (StripId, &'static str, ParamValue);

/// Off on the level scale of the app's Yamaha fader law.
pub(crate) const LEVEL_OFF_DB: f32 = -139.0;
/// Pre and post numbers the app uses for send taps, as on the Qu.
pub(crate) const TAP_PRE: f32 = 3.0;
pub(crate) const TAP_POST: f32 = 4.0;

/// How a row travels on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    /// Tail below `MIXER:Current/<family path>/`.
    Tail(&'static str),
    /// Tail below `MIXER:Current/Cue/<family path>/`.
    Cue(&'static str),
    /// Full wire address.
    Fixed(&'static str),
    /// Tail below `MIXER:Current/<mute group path>/`.
    MuteGroup(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncPart {
    /// Names, levels, switches, colours, pan, main and mute groups.
    Ready,
    /// Everything announced after the connection is ready.
    Later,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Fader position 0..1 on the mixer level scale.
    Fader,
    /// Send level in dB on the mixer level scale.
    Level,
    /// Wire 0 post / 1 pre as the app's two tap numbers.
    Tap,
    /// Wire 0/1 as a bool.
    Switch,
    /// The inverse of Fader/On: true when the channel is muted.
    Mute,
    /// Wire -63..63 as percent -100..100.
    Pan,
    /// Head amp gain in dB, raw 0..64.
    Gain,
    /// Head amp gain in dB, wire value a hundred times the dB.
    Gain100,
    /// Head amp gain in whole dB, wire value the same whole dB.
    GainDb,
    /// Output EQ frequency in Hz, wire value ten times the Hz.
    Freq,
    /// High-pass frequency in Hz, wire value ten times the Hz.
    HpfFreq,
    /// Output EQ gain in dB, wire value a hundred times the dB.
    EqGain,
    /// Output EQ Q, wire value a thousand times the Q.
    EqQ,
    /// Output EQ type word, read only.
    EqType,
    /// Low shelving switch as the low-shelf or bell type.
    LowShelfType,
    /// High shelving switch as the bell or high-shelf type.
    HighShelfType,
    /// One word of the model's palette, kept as its index.
    Color,
    /// Printable ASCII name within the model's limit.
    Name,
}

impl Codec {
    pub(crate) fn decode(
        &self,
        raw: &WireValue,
        facts: &ModelFacts,
    ) -> anyhow::Result<ParamValue> {
        match self {
            Codec::Fader => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: level requires a number");
                };
                Ok(ParamValue::Float(crate::law::raw_to_position(*number)?))
            }
            Codec::Level => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: level requires a number");
                };
                if *number == crate::law::SILENT_RAW {
                    return Ok(ParamValue::Float(LEVEL_OFF_DB));
                }
                if !(-13800..=1000).contains(number) {
                    bail!("yamaha: level {number} out of range -13800..1000");
                }
                Ok(ParamValue::Float(*number as f32 / 100.0))
            }
            Codec::Tap => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: tap requires a number");
                };
                match *number {
                    0 => Ok(ParamValue::Float(TAP_POST)),
                    1 => Ok(ParamValue::Float(TAP_PRE)),
                    _ => bail!("yamaha: tap value {number} out of range 0..1"),
                }
            }
            Codec::Switch => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: switch requires a number");
                };
                match *number {
                    0 => Ok(ParamValue::Bool(false)),
                    1 => Ok(ParamValue::Bool(true)),
                    _ => bail!("yamaha: switch value {number} out of range 0..1"),
                }
            }
            Codec::Mute => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: switch requires a number");
                };
                match *number {
                    0 => Ok(ParamValue::Bool(true)),
                    1 => Ok(ParamValue::Bool(false)),
                    _ => bail!("yamaha: switch value {number} out of range 0..1"),
                }
            }
            Codec::Pan => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: pan requires a number");
                };
                Ok(ParamValue::Float(crate::law::pan_from_raw(*number)?))
            }
            Codec::Gain => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: gain requires a number");
                };
                Ok(ParamValue::Float(crate::law::gain_from_raw(*number)?))
            }
            Codec::Gain100 => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: gain requires a number");
                };
                if !(-600..=6600).contains(number) {
                    bail!("yamaha: gain {number} out of range -600..6600");
                }
                Ok(ParamValue::Float(*number as f32 / 100.0))
            }
            Codec::GainDb => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: gain requires a number");
                };
                if !(-6..=66).contains(number) {
                    bail!("yamaha: gain {number} out of range -6..66");
                }
                Ok(ParamValue::Float(*number as f32))
            }
            Codec::Freq => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: frequency requires a number");
                };
                if !(200..=200000).contains(number) {
                    bail!("yamaha: frequency {number} out of range 200..200000");
                }
                Ok(ParamValue::Float(*number as f32 / 10.0))
            }
            Codec::EqGain => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: output EQ gain requires a number");
                };
                if !(-1800..=1800).contains(number) {
                    bail!("yamaha: output EQ gain {number} out of range -1800..1800");
                }
                Ok(ParamValue::Float(*number as f32 / 100.0))
            }
            Codec::EqQ => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: output EQ Q requires a number");
                };
                if !(100..=16000).contains(number) {
                    bail!("yamaha: output EQ Q {number} out of range 100..16000");
                }
                Ok(ParamValue::Float(*number as f32 / 1000.0))
            }
            Codec::HpfFreq => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: frequency requires a number");
                };
                if !(200..=20000).contains(number) {
                    bail!("yamaha: high-pass frequency {number} out of range 200..20000");
                }
                Ok(ParamValue::Float(*number as f32 / 10.0))
            }
            Codec::EqType => {
                let WireValue::Text(word) = raw else {
                    bail!("yamaha: output EQ type requires a word");
                };
                Ok(ParamValue::Text(word.clone()))
            }
            Codec::LowShelfType => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: EQ type requires a number");
                };
                match *number {
                    0 => Ok(ParamValue::Float(2.0)),
                    1 => Ok(ParamValue::Float(1.0)),
                    _ => bail!("yamaha: EQ type value {number} out of range 0..1"),
                }
            }
            Codec::HighShelfType => {
                let WireValue::Number(number) = raw else {
                    bail!("yamaha: EQ type requires a number");
                };
                match *number {
                    0 => Ok(ParamValue::Float(2.0)),
                    1 => Ok(ParamValue::Float(4.0)),
                    _ => bail!("yamaha: EQ type value {number} out of range 0..1"),
                }
            }
            Codec::Color => {
                let WireValue::Text(word) = raw else {
                    bail!("yamaha: colour requires a word");
                };
                let index = facts
                    .color_index(word)
                    .unwrap_or_else(|| facts.off_index());
                Ok(ParamValue::Float(index as f32))
            }
            Codec::Name => {
                let WireValue::Text(name) = raw else {
                    bail!("yamaha: name requires text");
                };
                Ok(ParamValue::Text(name.clone()))
            }
        }
    }

    pub(crate) fn encode(
        &self,
        value: &ParamValue,
        facts: &ModelFacts,
    ) -> anyhow::Result<WireValue> {
        match self {
            Codec::Fader => {
                let ParamValue::Float(position) = value else {
                    bail!("yamaha: fader requires a number");
                };
                Ok(WireValue::Number(crate::law::position_to_raw(*position)?))
            }
            Codec::Level => {
                let ParamValue::Float(db) = value else {
                    bail!("yamaha: level requires a number");
                };
                ensure!(db.is_finite(), "yamaha: level is not a number");
                if *db < crate::law::MIN_LEVEL_DB {
                    return Ok(WireValue::Number(crate::law::SILENT_RAW));
                }
                let raw = (*db * 100.0).round() as i64;
                Ok(WireValue::Number(raw.clamp(-13800, 1000)))
            }
            Codec::Tap => {
                let ParamValue::Float(tap) = value else {
                    bail!("yamaha: tap requires a number");
                };
                ensure!(
                    tap.is_finite() && tap.fract().abs() < 1e-4,
                    "yamaha: tap {tap} is not a whole choice"
                );
                if (*tap - TAP_PRE).abs() < 1e-4 {
                    Ok(WireValue::Number(1))
                } else if (*tap - TAP_POST).abs() < 1e-4 {
                    Ok(WireValue::Number(0))
                } else {
                    bail!("yamaha: tap {tap} is not pre or post")
                }
            }
            Codec::Switch => {
                let ParamValue::Bool(on) = value else {
                    bail!("yamaha: switch requires a boolean");
                };
                Ok(WireValue::Number(if *on { 1 } else { 0 }))
            }
            Codec::Mute => {
                let ParamValue::Bool(muted) = value else {
                    bail!("yamaha: mute requires a boolean");
                };
                Ok(WireValue::Number(if *muted { 0 } else { 1 }))
            }
            Codec::Pan => {
                let ParamValue::Float(pan) = value else {
                    bail!("yamaha: pan requires a number");
                };
                Ok(WireValue::Number(crate::law::pan_to_raw(*pan)?))
            }
            Codec::Gain => {
                let ParamValue::Float(db) = value else {
                    bail!("yamaha: gain requires a number");
                };
                Ok(WireValue::Number(crate::law::gain_to_raw(*db)?))
            }
            Codec::Gain100 => {
                let ParamValue::Float(db) = value else {
                    bail!("yamaha: gain requires a number");
                };
                ensure!(db.is_finite(), "yamaha: gain is not a number");
                ensure!(
                    (-6.0..=66.0).contains(db),
                    "yamaha: gain {db} out of range -6..66 dB"
                );
                Ok(WireValue::Number((*db * 100.0).round() as i64))
            }
            Codec::GainDb => {
                let ParamValue::Float(db) = value else {
                    bail!("yamaha: gain requires a number");
                };
                ensure!(db.is_finite(), "yamaha: gain is not a number");
                ensure!(
                    (-6.0..=66.0).contains(db),
                    "yamaha: gain {db} out of range -6..66 dB"
                );
                Ok(WireValue::Number(db.round() as i64))
            }
            Codec::Freq => {
                let ParamValue::Float(hz) = value else {
                    bail!("yamaha: frequency requires a number");
                };
                ensure!(hz.is_finite(), "yamaha: frequency is not a number");
                ensure!(
                    (20.0..=20000.0).contains(hz),
                    "yamaha: frequency {hz} out of range 20..20000 Hz"
                );
                let raw = (*hz * 10.0).round() as i64;
                ensure!(
                    (200..=200000).contains(&raw),
                    "yamaha: frequency {hz} out of range 20..20000 Hz"
                );
                Ok(WireValue::Number(raw))
            }
            Codec::EqGain => {
                let ParamValue::Float(db) = value else {
                    bail!("yamaha: output EQ gain requires a number");
                };
                ensure!(db.is_finite(), "yamaha: output EQ gain is not a number");
                ensure!(
                    (-18.0..=18.0).contains(db),
                    "yamaha: output EQ gain {db} out of range -18..18 dB"
                );
                let raw = (*db * 100.0).round() as i64;
                ensure!(
                    (-1800..=1800).contains(&raw),
                    "yamaha: output EQ gain {db} out of range -18..18 dB"
                );
                Ok(WireValue::Number(raw))
            }
            Codec::EqQ => {
                let ParamValue::Float(q) = value else {
                    bail!("yamaha: output EQ Q requires a number");
                };
                ensure!(q.is_finite(), "yamaha: output EQ Q is not a number");
                ensure!(
                    (0.1..=16.0).contains(q),
                    "yamaha: output EQ Q {q} out of range 0.1..16"
                );
                let raw = (*q * 1000.0).round() as i64;
                ensure!(
                    (100..=16000).contains(&raw),
                    "yamaha: output EQ Q {q} out of range 0.1..16"
                );
                Ok(WireValue::Number(raw))
            }
            Codec::HpfFreq => {
                let ParamValue::Float(hz) = value else {
                    bail!("yamaha: frequency requires a number");
                };
                ensure!(hz.is_finite(), "yamaha: frequency is not a number");
                ensure!(
                    (20.0..=2000.0).contains(hz),
                    "yamaha: high-pass frequency {hz} out of range 20..2000 Hz"
                );
                let raw = (*hz * 10.0).round() as i64;
                ensure!(
                    (200..=20000).contains(&raw),
                    "yamaha: high-pass frequency {hz} out of range 20..2000 Hz"
                );
                Ok(WireValue::Number(raw))
            }
            Codec::EqType => bail!("yamaha: output EQ type is read only"),
            Codec::LowShelfType => {
                let ParamValue::Float(kind) = value else {
                    bail!("yamaha: EQ type requires a number");
                };
                ensure!(
                    kind.is_finite(),
                    "yamaha: EQ type is not a number"
                );
                if (*kind - 1.0).abs() < 1e-4 {
                    Ok(WireValue::Number(1))
                } else if (*kind - 2.0).abs() < 1e-4 {
                    Ok(WireValue::Number(0))
                } else {
                    bail!("yamaha: low shelf type {kind} is not low shelf or bell")
                }
            }
            Codec::HighShelfType => {
                let ParamValue::Float(kind) = value else {
                    bail!("yamaha: EQ type requires a number");
                };
                ensure!(
                    kind.is_finite(),
                    "yamaha: EQ type is not a number"
                );
                if (*kind - 4.0).abs() < 1e-4 {
                    Ok(WireValue::Number(1))
                } else if (*kind - 2.0).abs() < 1e-4 {
                    Ok(WireValue::Number(0))
                } else {
                    bail!("yamaha: high shelf type {kind} is not high shelf or bell")
                }
            }
            Codec::Color => {
                let ParamValue::Float(index) = value else {
                    bail!("yamaha: colour requires a number");
                };
                ensure!(
                    index.is_finite() && index.fract().abs() < 1e-4,
                    "yamaha: colour {index} is not a whole swatch"
                );
                let index = *index as i64;
                let Some(swatch) = usize::try_from(index)
                    .ok()
                    .and_then(|index| facts.colors.get(index))
                else {
                    bail!("yamaha: colour {index} is not on this model");
                };
                Ok(WireValue::Text(swatch.word.to_string()))
            }
            Codec::Name => {
                let ParamValue::Text(name) = value else {
                    bail!("yamaha: name requires text");
                };
                ensure!(
                    wire::valid_name(name, usize::from(facts.name_chars)),
                    "yamaha: name may have at most {} printable ASCII characters",
                    facts.name_chars
                );
                Ok(WireValue::Text(name.clone()))
            }
        }
    }
}

/// One Y, the two sides of a stereo destination, or a range of bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YPositions {
    One(u16),
    Pair(u16, u16),
    Range(u16, u16),
}

impl YPositions {
    pub const fn first(self) -> u16 {
        match self {
            Self::One(one) | Self::Pair(one, _) | Self::Range(one, _) => one,
        }
    }

    pub fn contains(self, y: u16) -> bool {
        match self {
            Self::One(one) => y == one,
            Self::Pair(first, second) => y == first || y == second,
            Self::Range(first, last) => (first..=last).contains(&y),
        }
    }

    pub fn each(self) -> Vec<u16> {
        match self {
            Self::One(one) => vec![one],
            Self::Pair(first, second) => vec![first, second],
            Self::Range(first, last) => (first..=last).collect(),
        }
    }
}

#[derive(Debug)]
pub struct Row {
    pub id: &'static str,
    pub address: Address,
    pub codec: Codec,
    pub families: &'static [Family],
    /// Bit mask of models from [`crate::models`].
    pub models: u16,
    /// Whether the row is advertised as a parameter of its own.
    pub public: bool,
    /// Real range, where it differs from the shared catalogue.
    pub range: Option<(f32, f32)>,
    /// Wire Y positions; zero for settings without Y.
    pub y: YPositions,
    pub sync: SyncPart,
}

pub const fn row(
    id: &'static str,
    address: Address,
    codec: Codec,
    families: &'static [Family],
) -> Row {
    Row {
        id,
        address,
        codec,
        families,
        models: models::ALL_MODELS,
        public: true,
        range: None,
        y: YPositions::One(0),
        sync: SyncPart::Ready,
    }
}

impl Row {
    pub const fn models(mut self, models: u16) -> Self {
        self.models = models;
        self
    }

    pub const fn internal(mut self) -> Self {
        self.public = false;
        self
    }

    pub const fn range(mut self, min: f32, max: f32) -> Self {
        self.range = Some((min, max));
        self
    }

    pub const fn y(mut self, y: YPositions) -> Self {
        self.y = y;
        self
    }

    pub const fn later(mut self) -> Self {
        self.sync = SyncPart::Later;
        self
    }
}

/// Puts a strip in the second stereo output.
pub const SUB_ASSIGN: &str = "yamaha:sub_assign";

const ALL_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Bus,
    Family::Sub,
    Family::FxSnd,
    Family::Mtx,
    Family::Dca,
    Family::Main,
];
const PAN_FAMILIES: &[Family] = &[Family::Ch];
const ST_FAMILIES: &[Family] = &[Family::St];
const GAIN_FAMILIES: &[Family] = &[Family::Ch, Family::St];
const BUS_FAMILIES: &[Family] = &[Family::Bus];
const MAIN_FAMILIES: &[Family] = &[Family::Main];
const DM7_LR_FAMILIES: &[Family] = &[Family::Ch, Family::Bus];
const LR_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Bus,
];
const CHANNEL_FAMILIES: &[Family] = &[Family::Ch];

static BASICS: &[Row] = &[
    row(
        "fader",
        Address::Tail("Fader/Level"),
        Codec::Fader,
        ALL_FAMILIES,
    ),
    row(
        "mute",
        Address::Tail("Fader/On"),
        Codec::Mute,
        ALL_FAMILIES,
    ),
    row(
        "name",
        Address::Tail("Label/Name"),
        Codec::Name,
        ALL_FAMILIES,
    ),
    row(
        "color",
        Address::Tail("Label/Color"),
        Codec::Color,
        ALL_FAMILIES,
    ),
    row("pan", Address::Tail("ToSt/Pan"), Codec::Pan, PAN_FAMILIES),
    row("pan", Address::Tail("Out/Balance"), Codec::Pan, MAIN_FAMILIES),
    row(
        "pan",
        Address::Tail("ToSt/Pan"),
        Codec::Pan,
        ST_FAMILIES,
    )
    .models(models::CLQL_MODELS),
    row(
        "pan",
        Address::Tail("ToSt/Pan"),
        Codec::Pan,
        BUS_FAMILIES,
    )
    .models(models::DM3),
    row(
        "pan",
        Address::Tail("ToSt/Pan"),
        Codec::Pan,
        BUS_FAMILIES,
    )
    .models(models::CLQL_MODELS),
    row(
        "pan",
        Address::Tail("ToSt/Pan"),
        Codec::Pan,
        BUS_FAMILIES,
    )
    .models(models::DM7_MODELS),
    row(
        "lr_assign",
        Address::Tail("ToSt/On"),
        Codec::Switch,
        LR_FAMILIES,
    )
    .models(models::DM3)
    .later(),
    row(
        "lr_assign",
        Address::Tail("ToSt/On"),
        Codec::Switch,
        DM7_LR_FAMILIES,
    )
    .models(models::DM7_MODELS)
    .later(),
    row(
        SUB_ASSIGN,
        Address::Tail("ToSt/On"),
        Codec::Switch,
        DM7_LR_FAMILIES,
    )
    .models(models::DM7_MODELS)
    .y(YPositions::One(1))
    .later(),
    row(
        "gain",
        Address::Fixed("IO:Current/InCh/HAGain"),
        Codec::Gain,
        CHANNEL_FAMILIES,
    )
    .models(models::DM3)
    .range(0.0, 64.0)
    .later(),
    row(
        "gain",
        Address::Tail("Port/HA/Gain"),
        Codec::Gain100,
        GAIN_FAMILIES,
    )
    .models(models::CLQL_MODELS)
    .range(-6.0, 66.0)
    .later(),
    row(
        "gain",
        Address::Tail("Port/HA/Gain"),
        Codec::GainDb,
        CHANNEL_FAMILIES,
    )
    .models(models::DM7_MODELS)
    .range(-6.0, 66.0)
    .later(),
    row(
        "phantom",
        Address::Fixed("IO:Current/InCh/48VOn"),
        Codec::Switch,
        CHANNEL_FAMILIES,
    )
    .models(models::DM3)
    .later(),
];

static PARTS: &[&[Row]] = &[
    BASICS,
    crate::groups::ROWS,
    crate::solo::ROWS,
    crate::sends::TF_MIX,
    crate::sends::TF_MIX_PAN,
    crate::sends::TF_FX,
    crate::sends::TF_SUB,
    crate::sends::TF_MTRX,
    crate::sends::DM3_MIX,
    crate::sends::DM3_FX,
    crate::sends::DM3_MTRX,
    crate::sends::DM7_MIX,
    crate::sends::DM7_MTRX,
    crate::sends::CLQL_MIX,
    crate::sends::CL_MIX,
    crate::sends::CL_MTRX,
    crate::sends::QL_MTRX,
    crate::eq::ROWS,
    crate::outputs::ROWS,
];

pub fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedRow {
    pub row: &'static Row,
    pub family: Option<Family>,
    pub address: &'static str,
}

struct Table {
    resolved: Vec<ResolvedRow>,
    by_address: HashMap<&'static str, Vec<ResolvedRow>>,
    /// The first row of each name and family.
    by_name: HashMap<(&'static str, Option<Family>), ResolvedRow>,
}

fn base_facts(index: usize) -> &'static ModelFacts {
    models::ALL[index]
}

fn table(facts: &ModelFacts) -> &'static Table {
    static TABLES: [OnceLock<Table>; models::COUNT] = [const { OnceLock::new() }; models::COUNT];
    TABLES[facts.model.index()].get_or_init(|| {
        let base = base_facts(facts.model.index());
        let mut resolved = Vec::new();
        let mut by_address: HashMap<&'static str, Vec<ResolvedRow>> = HashMap::new();
        for row in rows() {
            if row.models & base.model.bit() == 0 {
                continue;
            }
            if row.families.is_empty() {
                let address: &'static str = match row.address {
                    Address::Fixed(address) => address,
                    Address::MuteGroup(tail) => Box::leak(
                        format!("MIXER:Current/{}/{}", base.mute_group_path, tail)
                            .into_boxed_str(),
                    ),
                    _ => continue,
                };
                let item = ResolvedRow {
                    row,
                    family: None,
                    address,
                };
                resolved.push(item);
                by_address.entry(address).or_default().push(item);
                continue;
            }
            for family in row.families.iter().copied() {
                if family.count(base) == 0 {
                    continue;
                }
                let address: &'static str = match row.address {
                    Address::Tail(tail) => {
                        let text = format!(
                            "MIXER:Current/{}/{}",
                            family.address_path(base),
                            tail
                        );
                        Box::leak(text.into_boxed_str())
                    }
                    Address::Cue(tail) => {
                        let text = format!(
                            "MIXER:Current/Cue/{}/{}",
                            family.address_path(base),
                            tail
                        );
                        Box::leak(text.into_boxed_str())
                    }
                    Address::Fixed(address) => address,
                    Address::MuteGroup(tail) => {
                        let text = format!(
                            "MIXER:Current/{}/{}",
                            base.mute_group_path,
                            tail
                        );
                        Box::leak(text.into_boxed_str())
                    }
                };
                let item = ResolvedRow {
                    row,
                    family: Some(family),
                    address,
                };
                resolved.push(item);
                by_address.entry(address).or_default().push(item);
            }
        }
        let mut by_name = HashMap::new();
        for item in &resolved {
            by_name.entry((item.row.id, item.family)).or_insert(*item);
        }
        Table { resolved, by_address, by_name }
    })
}

fn resolved_rows(facts: &ModelFacts) -> &'static [ResolvedRow] {
    &table(facts).resolved
}

pub(crate) fn resolved_by_address(
    facts: &ModelFacts,
    address: &str,
) -> Option<ResolvedRow> {
    table(facts)
        .by_address
        .get(address)?
        .first()
        .copied()
}

fn resolved_at(
    facts: &ModelFacts,
    address: &str,
    x: u16,
    y: u16,
) -> Option<ResolvedRow> {
    table(facts)
        .by_address
        .get(address)?
        .iter()
        .copied()
        .find(|row| valid_position(facts, *row, x, y))
}

pub(crate) fn fixed_row(id: &str, facts: &ModelFacts) -> Option<ResolvedRow> {
    table(facts).by_name.get(&(id, None)).copied()
}

pub(crate) fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<ResolvedRow> {
    let row = table(facts).by_name.get(&(id, Some(family))).copied()?;
    row.leads_somewhere(facts).then_some(row)
}

impl ResolvedRow {
    /// Not every firmware has matrices.
    fn leads_somewhere(&self, facts: &ModelFacts) -> bool {
        facts.matrices > 0 || !matches!(self.row.address, Address::Tail(tail) if tail.starts_with("ToMtrx/"))
    }
}

pub(crate) fn parse_wire_value(
    codec: Codec,
    token: &str,
) -> Option<WireValue> {
    match codec {
        Codec::Name | Codec::EqType | Codec::Color => Some(WireValue::Text(token.to_string())),
        _ => token.trim().parse::<i64>().ok().map(WireValue::Number),
    }
}

fn valid_position(facts: &ModelFacts, resolved: ResolvedRow, x: u16, y: u16) -> bool {
    if !resolved.row.y.contains(y) {
        return false;
    }
    if let Some(family) = resolved.family {
        return strips::owns_x(family, x, facts);
    }
    match resolved.row.id {
        "_mute_group" | "_mute_group_name" => x < facts.mute_groups,
        _ => crate::outputs::valid_position(facts, resolved.row, x, y),
    }
}

pub(crate) fn state_key(address: &'static str, x: u16, y: u16) -> StateKey {
    StateKey { address, x, y }
}

/// The mixer state: wire values keyed by address and position.
pub(crate) struct State {
    pub values: HashMap<StateKey, WireValue>,
    pub refused: HashSet<StateKey>,
    /// Identifies this connection, so revisions cannot be reused after it.
    pub generation: u64,
}

impl Default for State {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        Self {
            values: HashMap::new(),
            refused: HashSet::new(),
            generation: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

const MAX_STATE_VALUES: usize = 65_536;

pub(crate) fn apply_raw(
    state: &mut State,
    facts: &ModelFacts,
    resolved: ResolvedRow,
    x: u16,
    y: u16,
    raw: WireValue,
) -> Vec<Update> {
    // The address lookup before parsing only knows the address; rows that
    // share one differ by X or Y.
    let Some(resolved) = resolved_at(facts, resolved.address, x, y) else {
        return Vec::new();
    };
    let key = StateKey {
        address: resolved.address,
        x,
        y,
    };
    let Ok(value) = resolved.row.codec.decode(&raw, facts) else {
        return Vec::new();
    };
    if state.values.get(&key) == Some(&raw) {
        return Vec::new();
    }
    if state.values.len() >= MAX_STATE_VALUES && !state.values.contains_key(&key) {
        return Vec::new();
    }
    state.refused.remove(&key);
    state.values.insert(key, raw);
    updates_for(facts, resolved, x, y, value)
}

fn updates_for(
    facts: &ModelFacts,
    resolved: ResolvedRow,
    x: u16,
    y: u16,
    value: ParamValue,
) -> Vec<Update> {
    // The first Y speaks for the strip, like the first X.
    if y != resolved.row.y.first() {
        return Vec::new();
    }
    if let Some(family) = resolved.family {
        // The first side speaks for a stereo strip.
        let strip = strips::strip_of_x(family, x, facts).filter(|strip| {
            strips::resolve(*strip, facts)
                .is_some_and(|(family, index)| strips::first_x(family, index, facts) == Some(x))
        });
        return strip
            .map(|strip| (strip, resolved.row.id, value))
            .into_iter()
            .collect();
    }
    match resolved.row.id {
        "_mute_group" | "_mute_group_name" if x < facts.mute_groups => {
            vec![(StripId(x), resolved.row.id, value)]
        }
        _ => Vec::new(),
    }
}

/// A value that was there before stays: the mixer may only be busy.
pub(crate) fn refuse_key(state: &mut State, key: StateKey) {
    if !state.values.contains_key(&key) {
        state.refused.insert(key);
    }
}

pub(crate) fn announce(
    updates: &tokio::sync::broadcast::Sender<openfader_core::ParamUpdate>,
    found: Vec<Update>,
) {
    let now = std::time::Instant::now();
    for (strip, param, value) in found {
        let _ = updates.send(openfader_core::ParamUpdate {
            received_at: now,
            strip,
            param: param.to_string(),
            value,
        });
    }
}

pub(crate) fn read_raw(
    state: &State,
    row: &Row,
    facts: &ModelFacts,
    key: StateKey,
) -> anyhow::Result<ParamValue> {
    if state.refused.contains(&key) {
        bail!("yamaha: {} is not on this mixer", row.id);
    }
    let raw = state
        .values
        .get(&key)
        .ok_or_else(|| anyhow!("yamaha: {} not reported", row.id))?;
    row.codec.decode(raw, facts)
}

pub(crate) fn lookup(
    id: &str,
    strip: StripId,
    facts: &ModelFacts,
) -> anyhow::Result<(ResolvedRow, Vec<u16>)> {
    let (family, index) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("yamaha: strip {} does not exist on this model", strip.0))?;
    let resolved = row_for(id, family, facts)
        .ok_or_else(|| anyhow!("yamaha: {id} is not available on this strip"))?;
    let positions = strips::positions_of(family, index, facts)
        .ok_or_else(|| anyhow!("yamaha: strip {} has no channel", strip.0))?;
    Ok((resolved, positions))
}

pub(crate) fn write_resolved(
    resolved: ResolvedRow,
    positions: &[u16],
    value: &ParamValue,
    live: &Live,
) -> anyhow::Result<()> {
    let raw = resolved.row.codec.encode(value, &live.facts)?;
    let mut keys = Vec::new();
    for x in positions {
        for y in resolved.row.y.each() {
            keys.push(StateKey {
                address: resolved.address,
                x: *x,
                y,
            });
        }
    }
    let mut state = live.state();
    if keys.iter().any(|key| state.refused.contains(key)) {
        bail!("yamaha: {} is not on this mixer", resolved.row.id);
    }
    live.admit_write()?;
    for key in &keys {
        let bytes = wire::set_value(resolved.address, key.x, key.y, &raw).into_bytes();
        live.queue_set(*key, bytes)?;
    }
    for key in keys {
        state.values.insert(key, raw.clone());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct SyncRequest {
    pub resolved: ResolvedRow,
    pub key: StateKey,
    pub x: u16,
    pub y: u16,
}

pub(crate) fn sync_requests(facts: &ModelFacts, part: SyncPart) -> Vec<SyncRequest> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for resolved in resolved_rows(facts).iter().copied() {
        if resolved.row.sync != part || !resolved.leads_somewhere(facts) {
            continue;
        }
        let y = resolved.row.y.first();
        let mut push = |x: u16, y: u16| {
            let key = StateKey {
                address: resolved.address,
                x,
                y,
            };
            if seen.insert(key) {
                out.push(SyncRequest {
                    resolved,
                    key,
                    x,
                    y,
                });
            }
        };
        if let Some(positions) = crate::outputs::positions(facts, resolved.row) {
            let ys = resolved.row.y.each();
            for x in positions {
                for y in ys.iter().copied() {
                    push(x, y);
                }
            }
            continue;
        }
        if let Some(family) = resolved.family {
            for index in 0..family.count(facts) {
                if let Some(x) = strips::first_x(family, index, facts) {
                    push(x, y);
                }
            }
            continue;
        }
        match resolved.row.id {
            "_mute_group" | "_mute_group_name" => {
                for group in 0..facts.mute_groups {
                    push(group, y);
                }
            }
            _ => {}
        }
    }
    out
}

struct Derived {
    capabilities: Vec<&'static str>,
    ranges: Vec<(&'static str, f32, f32)>,
    kinds: Vec<ParamKindRange>,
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
    let base = base_facts(facts.model.index());
    let model_rows: Vec<ResolvedRow> = resolved_rows(base)
        .iter()
        .copied()
        .filter(|row| row.row.public)
        .collect();
    let mut ids: Vec<&'static str> = Vec::new();
    for row in &model_rows {
        push_new(&mut ids, row.row.id);
    }
    // The engine asks for ranges and scopes once, before it knows the model.
    let every_row: Vec<ResolvedRow> = models::ALL
        .iter()
        .flat_map(|facts| resolved_rows(facts).iter().copied())
        .filter(|row| row.row.public)
        .collect();
    let mut every_id: Vec<&'static str> = Vec::new();
    for row in &every_row {
        push_new(&mut every_id, row.row.id);
    }
    let mut ranges = Vec::new();
    let mut scopes = Vec::new();
    let mut extras = Vec::new();
    for id in &every_id {
        let mut range: Option<(f32, f32)> = None;
        for row in every_row.iter().filter(|row| row.row.id == *id) {
            if let Some(found) = row.row.range {
                range = Some(match range {
                    Some((min, max)) => (min.min(found.0), max.max(found.1)),
                    None => found,
                });
            }
        }
        if let Some((min, max)) = range {
            ranges.push((*id, min, max));
        }
        let mut canonical: Vec<StripKind> = Vec::new();
        let mut custom: Vec<StripKind> = Vec::new();
        let mut families: Vec<&'static str> = Vec::new();
        let families_here = every_row
            .iter()
            .filter(|row| row.row.id == *id)
            .filter_map(|row| row.family);
        for family in families_here {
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
    // A model whose own range is narrower says so per kind of strip.
    let mut kinds: Vec<ParamKindRange> = Vec::new();
    for row in &model_rows {
        let (Some((min, max)), Some(family)) = (row.row.range, row.family) else {
            continue;
        };
        let (id, kind) = (row.row.id, family.kind());
        let wider = ranges
            .iter()
            .any(|(known, low, high)| *known == id && (*low < min || *high > max));
        if wider && !kinds.iter().any(|known| known.id == id && known.kind == kind) {
            kinds.push(ParamKindRange { id, kind, min, max });
        }
    }
    Derived {
        capabilities: ids,
        ranges,
        kinds,
        scopes,
        extras,
    }
}

fn derived(facts: &ModelFacts) -> &'static Derived {
    static DERIVED: [OnceLock<Derived>; models::COUNT] = [const { OnceLock::new() }; models::COUNT];
    DERIVED[facts.model.index()].get_or_init(|| derive(facts))
}

pub fn capabilities(facts: &ModelFacts) -> &'static [&'static str] {
    &derived(facts).capabilities
}

pub fn param_defs(facts: &ModelFacts) -> &'static [ParamDef] {
    static DEFS: [OnceLock<Vec<ParamDef>>; models::COUNT] =
        [const { OnceLock::new() }; models::COUNT];
    DEFS[facts.model.index()]
        .get_or_init(|| {
            let mut defs = crate::sends::defs(facts).to_vec();
            defs.extend_from_slice(crate::groups::defs(facts));
            defs.extend_from_slice(crate::eq::defs(facts));
            defs
        })
        .as_slice()
}

/// Definitions for every model, for the engine registry built before the
/// connected model is known.
pub fn all_param_defs() -> &'static [ParamDef] {
    static DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
    DEFS.get_or_init(|| {
        let mut defs = Vec::new();
        for facts in models::ALL.iter().copied() {
            for def in param_defs(facts) {
                if !defs.iter().any(|known: &ParamDef| known.id == def.id) {
                    defs.push(*def);
                }
            }
        }
        defs
    })
    .as_slice()
}

pub fn range_overrides(facts: &ModelFacts) -> &'static [(&'static str, f32, f32)] {
    &derived(facts).ranges
}

pub fn kind_ranges(facts: &ModelFacts) -> &'static [ParamKindRange] {
    &derived(facts).kinds
}

pub fn scope_restrictions(facts: &ModelFacts) -> Vec<(&'static str, &'static [StripKind])> {
    derived(facts).scopes.clone()
}

pub fn extra_param_families(
    id: &str,
    facts: &ModelFacts,
) -> &'static [&'static str] {
    derived(facts)
        .extras
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(&[], |(_, families)| *families)
}

pub fn swatches(facts: &ModelFacts) -> &'static [openfader_core::params::ParamSwatch] {
    static SWATCHES: [OnceLock<Vec<openfader_core::params::ParamSwatch>>; models::COUNT] =
        [const { OnceLock::new() }; models::COUNT];
    SWATCHES[facts.model.index()]
        .get_or_init(|| {
            facts
                .colors
                .iter()
                .enumerate()
                .map(|(index, color)| openfader_core::params::ParamSwatch {
                    value: index as f32,
                    label: color.word,
                    rgb: color.rgb,
                })
                .collect()
        })
        .as_slice()
}

pub fn presentations(facts: &ModelFacts) -> &'static [ParamPresentation] {
    static PRESENTATIONS: [OnceLock<Vec<ParamPresentation>>; models::COUNT] =
        [const { OnceLock::new() }; models::COUNT];
    PRESENTATIONS[facts.model.index()]
        .get_or_init(|| {
            let choices: Vec<ParamChoice> = facts
                .colors
                .iter()
                .enumerate()
                .map(|(index, color)| ParamChoice {
                    value: index as f32,
                    label: color.word,
                })
                .collect();
            let mut rows = vec![ParamPresentation {
                id: "color",
                when: None,
                choices: leak(choices),
                value_labels: &[],
                limiter_value: None,
                hidden: false,
                curve: None,
            }];
            rows.extend_from_slice(crate::sends::PRESENTATIONS);
            rows.extend_from_slice(crate::sends::extra_presentations(facts));
            rows.extend_from_slice(crate::eq::presentations(facts));
            rows
        })
        .as_slice()
}

/// Whether a parameter still arrives when the connection is ready.
pub fn loads_later(param: &str) -> bool {
    rows().any(|row| row.id == param && row.sync == SyncPart::Later)
}

pub fn applicable_strips(param: &str, facts: &ModelFacts) -> Vec<u16> {
    applicable_strips_with_state(param, facts, None)
}

fn applicable_strips_with_state(
    param: &str,
    facts: &ModelFacts,
    state: Option<&State>,
) -> Vec<u16> {
    (0..strips::strip_count(facts))
        .filter_map(|index| {
            let strip = StripId(index as u16);
            let (family, family_index) = strips::resolve(strip, facts)?;
            let resolved = row_for(param, family, facts)?;
            let x = strips::first_x(family, family_index, facts)?;
            let key = StateKey {
                address: resolved.address,
                x,
                y: resolved.row.y.first(),
            };
            if state.is_some_and(|state| state.refused.contains(&key)) {
                return None;
            }
            Some(strip.0)
        })
        .collect()
}

impl YamahaDriver {
    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        let guard = self.link.read().unwrap();
        let (facts, state) = match guard.as_ref() {
            Some(live) => (live.facts, Some(live.state())),
            None => (*self.planned, None),
        };
        let state = state.as_deref();
        applicable_strips_with_state(param, &facts, state)
    }

    pub(crate) fn param_read(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        let facts = live.facts;
        let (resolved, positions) = lookup(param, strip, &facts)?;
        let key = StateKey {
            address: resolved.address,
            x: positions[0],
            y: resolved.row.y.first(),
        };
        let state = live.state();
        read_raw(&state, resolved.row, &facts, key)
    }

    pub(crate) fn param_write(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        let facts = live.facts;
        let (resolved, positions) = lookup(param, strip, &facts)?;
        write_resolved(resolved, &positions, &value, live)
    }
}
