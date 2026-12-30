//! Parameter table and engineering-unit state store of the SQ.
//!
//! Every read, write and incoming change goes through [`rows`]. A row names
//! whether the MIDI connection, the app connection or both serve it.

use crate::law::{self, LawProof, WireLaw};
use crate::link::{Live, WriteKey};
use crate::midi;
use crate::pad;
use crate::models::{self, ModelFacts};
use crate::numbers::{
    self, Field as NumberField, Mute as NumberMute, Number, Output as NumberOutput, Sink, Source,
    Target,
};
use crate::strips::{self, Family};
use crate::SqDriver;
use anyhow::{anyhow, bail};
pub use openfader_core::params::{ParamDef, ParamKindRange, ParamPresentation};
use openfader_core::{ParamUpdate, ParamValue, StripId, StripKind};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use tokio::sync::broadcast;

pub(crate) type Update = (StripId, &'static str, ParamValue);

/// Off on the send level scale.
pub const SILENT_DB: f32 = -90.0;
const LOUDEST_DB: f32 = 10.0;
const ROOM: f32 = 1e-3;

/// Which connection serves a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Midi,
    App,
    /// The app connection while it works: it tells dB, while the meaning of a
    /// MIDI level hangs on a setting that the mixer does not tell.
    Both,
}

/// How a MIDI row finds its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiField {
    Mute,
    LevelToLr,
    PanToLr,
    LrAssign,
    OutputLevel,
    OutputBalance,
    SendLevel(u8),
    SendOn(u8),
    SendPan(u8),
    GroupAssign(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    Midi(MidiField),
    App(AppField),
}

/// A field of the app side's state block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppField {
    Name,
    Gain,
    Phantom,
    Trim,
    HpfOn,
    HpfFreq,
    GateOn,
    GateThr,
    CompOn,
    CompRatio,
    EqOn,
    Eq1Gain,
    Eq1Freq,
    Eq2Gain,
    Eq2Freq,
    Eq3Gain,
    Eq3Freq,
    Eq4Gain,
    Eq4Freq,
    DelayOn,
    DelayMs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Fader position 0..1 in the app law, stored as dB.
    Fader,
    /// Level in dB.
    Level,
    /// On or off.
    Switch,
    /// Pan in the app range -100..100, stored as -1..1.
    Pan,
    /// A fixed dB value.
    Db,
    /// A plain number in engineering units.
    Number,
    /// Text.
    Text,
}

pub struct Row {
    pub id: &'static str,
    pub wire: Wire,
    pub way: Way,
    pub codec: Codec,
    pub families: &'static [Family],
    /// Mixer families that have this row.
    pub made_for: u8,
    pub public: bool,
}

pub const fn row(
    id: &'static str,
    wire: Wire,
    codec: Codec,
    families: &'static [Family],
) -> Row {
    Row {
        id,
        wire,
        way: Way::Midi,
        codec,
        families,
        made_for: models::ALL_FAMILIES,
        public: true,
    }
}

impl Row {
    pub const fn way(mut self, way: Way) -> Self {
        self.way = way;
        self
    }

    pub const fn internal(mut self) -> Self {
        self.public = false;
        self
    }

    pub const fn made_for(mut self, families: u8) -> Self {
        self.made_for = families;
        self
    }

    /// Whether this model has the row on any strip.
    pub(crate) fn exists(&self, facts: &ModelFacts) -> bool {
        let there = match self.wire {
            Wire::Midi(MidiField::SendLevel(slot) | MidiField::SendOn(slot)) => {
                send_sink(slot, facts).is_some()
            }
            Wire::Midi(MidiField::SendPan(slot)) => match send_sink(slot, facts) {
                Some(Sink::Mix(mix)) => mix % 2 == 0 || !facts.pans_in_pairs,
                sink => matches!(sink, Some(Sink::Matrix(_))),
            },
            _ => true,
        };
        there && self.made_for & facts.family as u8 != 0
    }

    pub(crate) fn applies(&self, family: Family, facts: &ModelFacts) -> bool {
        self.families.contains(&family) && self.exists(facts)
    }
}

const MUTE_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::Bus,
    Family::FxSnd,
    Family::Mtx,
    Family::Dca,
    Family::Main,
];
const GROUP_FAMILIES: &[Family] = &[Family::Grp];
const RETURN_FAMILIES: &[Family] = &[Family::FxRet];
const SOURCE_FAMILIES: &[Family] =
    &[Family::Ch, Family::St, Family::FxRet, Family::Grp];
const OUTPUT_FAMILIES: &[Family] =
    &[Family::Bus, Family::FxSnd, Family::Mtx, Family::Dca, Family::Main];
const BALANCE_FAMILIES: &[Family] = &[Family::Bus, Family::Mtx, Family::Main];

static BASICS: &[Row] = &[
    row(
        "fader",
        Wire::Midi(MidiField::LevelToLr),
        Codec::Fader,
        SOURCE_FAMILIES,
    )
    .way(Way::Both),
    row(
        "fader",
        Wire::Midi(MidiField::OutputLevel),
        Codec::Fader,
        OUTPUT_FAMILIES,
    )
    .way(Way::Both),
    row(
        "mute",
        Wire::Midi(MidiField::Mute),
        Codec::Switch,
        MUTE_FAMILIES,
    ),
    row(
        "mute",
        Wire::Midi(MidiField::Mute),
        Codec::Switch,
        RETURN_FAMILIES,
    )
    .made_for(models::SQ | models::QU),
    row(
        "mute",
        Wire::Midi(MidiField::Mute),
        Codec::Switch,
        GROUP_FAMILIES,
    )
    .made_for(models::SQ),
    row(
        "pan",
        Wire::Midi(MidiField::PanToLr),
        Codec::Pan,
        SOURCE_FAMILIES,
    ),
    row(
        "pan",
        Wire::Midi(MidiField::OutputBalance),
        Codec::Pan,
        BALANCE_FAMILIES,
    )
    .made_for(models::SQ),
    row(
        "lr_assign",
        Wire::Midi(MidiField::LrAssign),
        Codec::Switch,
        SOURCE_FAMILIES,
    )
    .made_for(models::SQ | models::QU),
];

const APP_FAMILIES: &[Family] = &[Family::Ch, Family::FxRet, Family::Bus, Family::Main];
const CH_FAMILIES: &[Family] = &[Family::Ch];

static APP_ROWS: &[Row] = &[
    row(
        "name",
        Wire::App(AppField::Name),
        Codec::Text,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row("gain", Wire::App(AppField::Gain), Codec::Db, CH_FAMILIES)
        .way(Way::App)
        .made_for(models::SQ),
    row(
        "phantom",
        Wire::App(AppField::Phantom),
        Codec::Switch,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row("trim", Wire::App(AppField::Trim), Codec::Db, CH_FAMILIES)
        .way(Way::App)
        .made_for(models::SQ),
    row(
        "hpf_on",
        Wire::App(AppField::HpfOn),
        Codec::Switch,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "hpf_freq",
        Wire::App(AppField::HpfFreq),
        Codec::Number,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "gate_on",
        Wire::App(AppField::GateOn),
        Codec::Switch,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "gate_thr",
        Wire::App(AppField::GateThr),
        Codec::Db,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "comp_on",
        Wire::App(AppField::CompOn),
        Codec::Switch,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "comp_ratio",
        Wire::App(AppField::CompRatio),
        Codec::Number,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq_on",
        Wire::App(AppField::EqOn),
        Codec::Switch,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq1_gain",
        Wire::App(AppField::Eq1Gain),
        Codec::Db,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq1_freq",
        Wire::App(AppField::Eq1Freq),
        Codec::Number,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq2_gain",
        Wire::App(AppField::Eq2Gain),
        Codec::Db,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq2_freq",
        Wire::App(AppField::Eq2Freq),
        Codec::Number,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq3_gain",
        Wire::App(AppField::Eq3Gain),
        Codec::Db,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq3_freq",
        Wire::App(AppField::Eq3Freq),
        Codec::Number,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq4_gain",
        Wire::App(AppField::Eq4Gain),
        Codec::Db,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "eq4_freq",
        Wire::App(AppField::Eq4Freq),
        Codec::Number,
        APP_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "delay_on",
        Wire::App(AppField::DelayOn),
        Codec::Switch,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
    row(
        "delay_ms",
        Wire::App(AppField::DelayMs),
        Codec::Number,
        CH_FAMILIES,
    )
    .way(Way::App)
    .made_for(models::SQ),
];

static PARTS: &[&[Row]] = &[
    BASICS,
    APP_ROWS,
    crate::groups::ROWS,
    crate::sends::ROWS,
    crate::sends::PAN_ROWS,
];

/// All rows of this piece.
pub(crate) fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

pub fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    rows().find(|row| row.id == id && row.applies(family, facts))
}

pub(crate) fn lookup(
    id: &str,
    strip: StripId,
    facts: &ModelFacts,
) -> anyhow::Result<(&'static Row, Family, usize)> {
    let (family, index) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("sq: strip {} does not exist on this model", strip.0))?;
    let row = row_for(id, family, facts)
        .ok_or_else(|| anyhow!("sq: {id} is not available on this strip"))?;
    if row.way == Way::App && pad::handles(family, index).is_none() {
        bail!("sq: {id} is not available on this strip");
    }
    Ok((row, family, index))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub(crate) strip: u16,
    pub(crate) field: &'static str,
}

/// One value in engineering units.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Db(f32),
    Switch(bool),
    /// Pan or balance in -1..1.
    Pan(f32),
    /// A number in engineering units that is not a level.
    Number(f32),
    Text(String),
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) values: HashMap<Key, Value>,
    pub(crate) raw: HashMap<Key, u16>,
    pub(crate) failed: HashSet<Key>,
    pub(crate) proof: LawProof,
    pub(crate) app_healthy: bool,
    pub(crate) revision: u64,
}

const MAX_VALUES: usize = 32_768;

#[derive(Clone, Copy)]
struct Binding {
    key: Key,
    row: &'static Row,
}

struct Table {
    by_key: HashMap<Key, &'static Row>,
    by_number: HashMap<Number, Binding>,
}

static TABLES: [OnceLock<Table>; models::ALL.len()] = [const { OnceLock::new() }; models::ALL.len()];

fn table(facts: &ModelFacts) -> &'static Table {
    TABLES[facts.index()].get_or_init(|| build_table(facts))
}

fn build_table(facts: &ModelFacts) -> Table {
    let mut by_key = HashMap::new();
    let mut by_number = HashMap::new();
    for family in strips::ALL_FAMILIES {
        let count = family.count(facts);
        for index in 0..count {
            let Some(strip) = strips::strip_of(family, index, facts) else {
                continue;
            };
            for row in rows() {
                if !row.applies(family, facts) {
                    continue;
                }
                if row.way == Way::App && pad::handles(family, index).is_none() {
                    continue;
                }
                let key = Key {
                    strip: strip.0,
                    field: row.id,
                };
                if by_key.contains_key(&key) {
                    continue;
                }
                by_key.insert(key, row);
                if !matches!(row.wire, Wire::Midi(_)) || row.way == Way::App {
                    continue;
                }
                let Some(target) = row_target(facts, row, family, index) else {
                    continue;
                };
                let Some(number) = numbers::target_number_for(facts.family, target) else {
                    continue;
                };
                by_number.entry(number).or_insert(Binding { key, row });
            }
        }
    }
    Table { by_key, by_number }
}

/// Input number of a stereo input.
fn stereo_input(index: usize, facts: &ModelFacts) -> Option<usize> {
    facts.stereo.get(index).map(|(_, input)| usize::from(*input))
}

fn source_of(family: Family, index: usize, facts: &ModelFacts) -> Option<Source> {
    match family {
        Family::Ch => Some(Source::Input(index)),
        Family::St => stereo_input(index, facts).map(Source::Input),
        Family::FxRet => Some(Source::FxReturn(index)),
        Family::Grp => Some(Source::Group(index)),
        Family::Bus => Some(Source::Bus(index)),
        Family::Main if index == 0 => Some(Source::Main),
        _ => None,
    }
}

fn mute_of(family: Family, index: usize, facts: &ModelFacts) -> Option<NumberMute> {
    match family {
        Family::Ch => Some(NumberMute::Input(index)),
        Family::St => stereo_input(index, facts).map(NumberMute::Input),
        Family::FxRet => Some(NumberMute::FxReturn(index)),
        Family::Grp => Some(NumberMute::Group(index)),
        Family::Bus => Some(NumberMute::Mix(index)),
        Family::FxSnd => Some(NumberMute::FxSend(index)),
        Family::Mtx => Some(NumberMute::Matrix(index)),
        Family::Dca => Some(NumberMute::Dca(index)),
        Family::Main if index == 0 => Some(NumberMute::Main),
        _ => None,
    }
}

fn output_of(family: Family, index: usize) -> Option<NumberOutput> {
    match family {
        Family::Bus => Some(NumberOutput::Mix(index)),
        Family::FxSnd => Some(NumberOutput::FxSend(index)),
        Family::Mtx => Some(NumberOutput::Matrix(index)),
        Family::Dca => Some(NumberOutput::Dca(index)),
        Family::Main if index == 0 => Some(NumberOutput::Main),
        _ => None,
    }
}

fn balance_of(family: Family, index: usize) -> Option<NumberOutput> {
    match family {
        Family::Bus => Some(NumberOutput::Mix(index)),
        Family::Mtx => Some(NumberOutput::Matrix(index)),
        Family::Main if index == 0 => Some(NumberOutput::Main),
        _ => None,
    }
}

/// Where a send goes: the auxes first, then the FX sends, then the matrices.
pub(crate) fn send_sink(slot: u8, facts: &ModelFacts) -> Option<Sink> {
    let index = usize::from(slot).checked_sub(1)?;
    let fx = usize::from(facts.mixes);
    let matrix = fx + usize::from(facts.fx_sends);
    if index < fx {
        Some(Sink::Mix(index))
    } else if index < matrix {
        Some(Sink::FxSend(index - fx))
    } else {
        (index < matrix + usize::from(facts.matrices)).then(|| Sink::Matrix(index - matrix))
    }
}

fn row_target(
    facts: &ModelFacts,
    row: &Row,
    family: Family,
    index: usize,
) -> Option<Target> {
    let Wire::Midi(field) = row.wire else {
        return None;
    };
    let target = match field {
        MidiField::Mute => mute_of(family, index, facts).map(Target::Mute),
        MidiField::LevelToLr => source_of(family, index, facts).map(|source| Target::Relation {
            source,
            sink: Sink::Main,
            field: NumberField::Level,
        }),
        MidiField::PanToLr => source_of(family, index, facts).map(|source| Target::Relation {
            source,
            sink: Sink::Main,
            field: NumberField::Pan,
        }),
        MidiField::LrAssign => source_of(family, index, facts).map(|source| Target::Relation {
            source,
            sink: Sink::Main,
            field: NumberField::Assign,
        }),
        MidiField::OutputLevel => output_of(family, index).map(Target::OutputLevel),
        MidiField::OutputBalance => balance_of(family, index).map(Target::OutputBalance),
        MidiField::SendLevel(slot) => {
            let source = source_of(family, index, facts)?;
            let sink = send_sink(slot, facts)?;
            Some(Target::Relation {
                source,
                sink,
                field: NumberField::Level,
            })
        }
        MidiField::SendOn(slot) => {
            let source = source_of(family, index, facts)?;
            let sink = send_sink(slot, facts)?;
            Some(Target::Relation {
                source,
                sink,
                field: NumberField::Assign,
            })
        }
        MidiField::SendPan(slot) => {
            let source = source_of(family, index, facts)?;
            let sink = send_sink(slot, facts)?;
            Some(Target::Relation {
                source,
                sink,
                field: NumberField::Pan,
            })
        }
        MidiField::GroupAssign(group) => {
            let source = source_of(family, index, facts)?;
            Some(Target::Relation {
                source,
                sink: Sink::Group(usize::from(group)),
                field: NumberField::Assign,
            })
        }
    }?;
    if let Target::Relation { source, sink, .. } = target {
        let own = match (source, sink) {
            (Source::Group(from), Sink::Mix(to)) => from == to && !facts.group_to_own_mix,
            (Source::FxReturn(from), Sink::FxSend(to)) => from == to && !facts.fx_to_own_send,
            _ => false,
        };
        if own {
            return None;
        }
    }
    Some(target)
}

/// Questions for the parts that must be ready before the connection is.
pub(crate) fn ready_questions(facts: &ModelFacts) -> Vec<Number> {
    let mut out = Vec::new();
    for family in strips::ALL_FAMILIES {
        if family == Family::Dca && !facts.tells_group_mutes {
            continue;
        }
        for index in 0..family.count(facts) {
            if let Some(row) = row_for("mute", family, facts) {
                add_number(facts, &mut out, row_target(facts, row, family, index));
            }
        }
    }
    let told = if facts.tells_group_mutes { facts.mute_groups } else { 0 };
    for group in 0..usize::from(told) {
        if let Some(number) =
            numbers::target_number_for(facts.family, Target::Mute(NumberMute::MuteGroup(group)))
        {
            out.push(number);
        }
    }
    for family in [Family::Ch, Family::St, Family::FxRet, Family::Grp] {
        for index in 0..family.count(facts) {
            if let Some(row) = row_for("fader", family, facts) {
                add_number(facts, &mut out, row_target(facts, row, family, index));
            }
        }
    }
    for family in [Family::Bus, Family::FxSnd, Family::Mtx, Family::Dca, Family::Main] {
        for index in 0..family.count(facts) {
            if let Some(row) = row_for("fader", family, facts) {
                add_number(facts, &mut out, row_target(facts, row, family, index));
            }
        }
    }
    out
}

/// Questions that follow in the background.
pub(crate) fn background_questions(facts: &ModelFacts) -> Vec<Number> {
    let mut out = Vec::new();
    for family in strips::ALL_FAMILIES {
        for index in 0..family.count(facts) {
            if let Some(row) = row_for("pan", family, facts) {
                add_number(facts, &mut out, row_target(facts, row, family, index));
            }
        }
    }
    for family in [Family::Ch, Family::St, Family::FxRet, Family::Grp] {
        for index in 0..family.count(facts) {
            if let Some(row) = row_for("lr_assign", family, facts) {
                add_number(facts, &mut out, row_target(facts, row, family, index));
            }
        }
    }
    for row in crate::sends::ROWS
        .iter()
        .chain(crate::sends::PAN_ROWS.iter())
    {
        if !row.public
            || !row.exists(facts)
            || !matches!(row.wire, Wire::Midi(_))
        {
            continue;
        }
        for family in row.families {
            for index in 0..family.count(facts) {
                add_number(facts, &mut out, row_target(facts, row, *family, index));
            }
        }
    }
    for row in crate::groups::ROWS {
        if !row.exists(facts)
            || !matches!(row.wire, Wire::Midi(_))
        {
            continue;
        }
        for family in row.families {
            for index in 0..family.count(facts) {
                add_number(facts, &mut out, row_target(facts, row, *family, index));
            }
        }
    }
    out
}

fn add_number(facts: &ModelFacts, out: &mut Vec<Number>, target: Option<Target>) {
    if let Some(number) = target.and_then(|target| numbers::target_number_for(facts.family, target)) {
        out.push(number);
    }
}

fn float_in(value: &ParamValue, min: f32, max: f32) -> anyhow::Result<f32> {
    let ParamValue::Float(number) = value else {
        bail!("sq: expected a number");
    };
    let room = ROOM * (max - min).abs().min(1.0);
    if !number.is_finite() {
        if *number == f32::NEG_INFINITY && min <= SILENT_DB {
            return Ok(min);
        }
        bail!("sq: {number} out of range {min}..{max}");
    }
    if !(min - room..=max + room).contains(number) {
        bail!("sq: {number} out of range {min}..{max}");
    }
    Ok(number.clamp(min, max))
}

fn value_from_param(codec: Codec, value: &ParamValue) -> anyhow::Result<Value> {
    match codec {
        Codec::Fader => {
            let position = float_in(value, 0.0, 1.0)?;
            Ok(Value::Db(law::position_to_db(position)?))
        }
        Codec::Level => {
            let db = float_in(value, SILENT_DB, LOUDEST_DB)?;
            if db <= SILENT_DB {
                Ok(Value::Db(f32::NEG_INFINITY))
            } else {
                Ok(Value::Db(db))
            }
        }
        Codec::Switch => match value {
            ParamValue::Bool(on) => Ok(Value::Switch(*on)),
            _ => bail!("sq: expected a switch"),
        },
        Codec::Pan => {
            let pan = float_in(value, -100.0, 100.0)?;
            Ok(Value::Pan(pan / 100.0))
        }
        Codec::Db => match value {
            ParamValue::Float(number) if number.is_finite() => Ok(Value::Db(*number)),
            _ => bail!("sq: expected a finite number"),
        },
        Codec::Number => match value {
            ParamValue::Float(number) if number.is_finite() => Ok(Value::Number(*number)),
            _ => bail!("sq: expected a finite number"),
        },
        Codec::Text => match value {
            ParamValue::Text(text) => Ok(Value::Text(text.clone())),
            _ => bail!("sq: expected text"),
        },
    }
}

fn value_to_param(codec: Codec, value: &Value) -> anyhow::Result<ParamValue> {
    match (codec, value) {
        (Codec::Fader, Value::Db(db)) => {
            Ok(ParamValue::Float(law::db_to_position(*db)?))
        }
        (Codec::Level, Value::Db(db)) => {
            let db = if db.is_finite() {
                db.clamp(SILENT_DB, LOUDEST_DB)
            } else {
                SILENT_DB
            };
            Ok(ParamValue::Float(db))
        }
        (Codec::Switch, Value::Switch(on)) => Ok(ParamValue::Bool(*on)),
        (Codec::Pan, Value::Pan(pan)) => Ok(ParamValue::Float(pan * 100.0)),
        (Codec::Db, Value::Db(db)) => Ok(ParamValue::Float(*db)),
        (Codec::Number, Value::Number(number)) => Ok(ParamValue::Float(*number)),
        (Codec::Text, Value::Text(text)) => Ok(ParamValue::Text(text.clone())),
        _ => bail!("sq: value does not match its parameter"),
    }
}

fn wire_value(codec: Codec, value: &Value, law: WireLaw) -> anyhow::Result<(u8, u8)> {
    let raw = match (codec, value) {
        (Codec::Fader | Codec::Level, Value::Db(db)) => law::level_wire(law, *db),
        (Codec::Switch, Value::Switch(on)) => return Ok((0, u8::from(*on))),
        (Codec::Pan, Value::Pan(pan)) => law::pan_to_wire(*pan),
        _ => bail!("sq: value does not match its parameter"),
    };
    Ok(((raw >> 7) as u8 & 0x7F, (raw & 0x7F) as u8))
}

fn master_update(id: &str, family: Family, index: usize) -> Option<(u16, &'static str)> {
    match (family, id) {
        (Family::Bus, "fader") => Some((index as u16, "_bus_fader")),
        (Family::Bus, "mute") => Some((index as u16, "_bus_mute")),
        (Family::Grp, "fader") => Some((index as u16, "_subgroup_fader")),
        (Family::Grp, "mute") => Some((index as u16, "_subgroup_mute")),
        _ => None,
    }
}

fn updates_for_key(
    facts: &ModelFacts,
    key: Key,
    row: &'static Row,
    value: &Value,
) -> Vec<Update> {
    if usize::from(key.strip) >= strips::strip_count(facts) {
        return Vec::new();
    }
    let Ok(param) = value_to_param(row.codec, value) else {
        return Vec::new();
    };
    let strip = StripId(key.strip);
    let mut out = vec![(strip, row.id, param.clone())];
    if let Some((family, index)) = strips::resolve(strip, facts) {
        if let Some((alias_strip, alias)) = master_update(row.id, family, index) {
            out.push((StripId(alias_strip), alias, param));
        }
    }
    out
}

fn convert_levels(state: &mut State, table: &Table, facts: &ModelFacts) -> Vec<Update> {
    let raws: Vec<(Key, u16)> = state.raw.iter().map(|(key, raw)| (*key, *raw)).collect();
    let mut out = Vec::new();
    for (key, raw) in raws {
        let Some(row) = table.by_key.get(&key).copied() else {
            continue;
        };
        if !matches!(row.codec, Codec::Fader | Codec::Level) {
            continue;
        }
        let value = Value::Db(
            law::level_db(WireLaw::Linear, raw).unwrap_or(f32::NEG_INFINITY),
        );
        if state.values.get(&key) != Some(&value) {
            state.values.insert(key, value.clone());
            out.extend(updates_for_key(facts, key, row, &value));
        }
    }
    out
}

pub(crate) fn apply_nrpn(
    state: &mut State,
    facts: &ModelFacts,
    number: Number,
    vc: u8,
    vf: u8,
) -> Vec<Update> {
    let Some(target) = numbers::decode(number) else {
        return Vec::new();
    };
    if let Target::Mute(NumberMute::MuteGroup(group)) = target {
        if vc != 0 || vf > 1 {
            return Vec::new();
        }
        let key = Key {
            strip: group as u16,
            field: "_mute_group",
        };
        let on = vf != 0;
        let changed = state.values.get(&key) != Some(&Value::Switch(on));
        state.failed.remove(&key);
        if changed {
            state.values.insert(key, Value::Switch(on));
            return vec![(StripId(group as u16), "_mute_group", ParamValue::Bool(on))];
        }
        return Vec::new();
    }
    let table = table(facts);
    let Some(binding) = table.by_number.get(&number).copied() else {
        return Vec::new();
    };
    let app_serves = strips::resolve(StripId(binding.key.strip), facts)
        .is_some_and(|(family, index)| pad::handles(family, index).is_some());
    if binding.row.way == Way::App
        || (binding.row.way == Way::Both && state.app_healthy && app_serves)
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let value = match target {
        Target::Mute(_) | Target::Relation { field: NumberField::Assign, .. } => {
            if vc != 0 || vf > 1 {
                return Vec::new();
            }
            Value::Switch(vf != 0)
        }
        Target::Relation { field: NumberField::Level, .. } | Target::OutputLevel(_) => {
            if let Some(proof) = state.proof.observe(vc, vf) {
                let was = state.proof;
                state.proof = proof;
                if proof == LawProof::Linear && was != LawProof::Linear {
                    out.extend(convert_levels(state, table, facts));
                }
            }
            let raw = u16::from(vc & 0x7F) << 7 | u16::from(vf & 0x7F);
            if state.values.len() < MAX_VALUES || state.values.contains_key(&binding.key) {
                state.raw.insert(binding.key, raw);
            }
            Value::Db(
                law::level_db(state.proof.current(), raw).unwrap_or(f32::NEG_INFINITY),
            )
        }
        Target::Relation { field: NumberField::Pan, .. } | Target::OutputBalance(_) => {
            let raw = u16::from(vc & 0x7F) << 7 | u16::from(vf & 0x7F);
            Value::Pan(law::pan_from_wire(raw))
        }
    };
    state.failed.remove(&binding.key);
    let changed = state.values.get(&binding.key) != Some(&value);
    if changed
        && (state.values.contains_key(&binding.key) || state.values.len() < MAX_VALUES)
    {
        state.values.insert(binding.key, value.clone());
        out.extend(updates_for_key(
            facts,
            binding.key,
            binding.row,
            &value,
        ));
    }
    out
}

pub(crate) fn apply_logical(
    state: &mut State,
    facts: &ModelFacts,
    key: Key,
    value: Value,
) -> Vec<Update> {
    let table = table(facts);
    let Some(&row) = table.by_key.get(&key) else {
        return Vec::new();
    };
    state.failed.remove(&key);
    let changed = state.values.get(&key) != Some(&value);
    if changed && (state.values.contains_key(&key) || state.values.len() < MAX_VALUES) {
        state.values.insert(key, value.clone());
        if matches!(row.codec, Codec::Fader | Codec::Level) {
            state.raw.remove(&key);
        }
        updates_for_key(facts, key, row, &value)
    } else {
        Vec::new()
    }
}

pub(crate) fn mark_failed(state: &mut State, facts: &ModelFacts, failed: &[Number]) {
    let table = table(facts);
    for &number in failed {
        let Some(target) = numbers::decode(number) else {
            continue;
        };
        let key = match target {
            Target::Mute(NumberMute::MuteGroup(group)) => Key {
                strip: group as u16,
                field: "_mute_group",
            },
            _ => match table.by_number.get(&number) {
                Some(binding) => binding.key,
                None => continue,
            },
        };
        if !state.values.contains_key(&key) {
            state.failed.insert(key);
        }
    }
}

pub(crate) fn read_row(
    state: &State,
    strip: StripId,
    row: &'static Row,
) -> anyhow::Result<ParamValue> {
    if row.way == Way::App && !state.app_healthy {
        bail!("sq: {} is not reported", row.id);
    }
    let key = Key {
        strip: strip.0,
        field: row.id,
    };
    if state.failed.contains(&key) {
        bail!("sq: {} of strip {} not reported", row.id, strip.0);
    }
    let value = state
        .values
        .get(&key)
        .ok_or_else(|| anyhow!("sq: {} of strip {} not reported", row.id, strip.0))?;
    value_to_param(row.codec, value)
}

pub(crate) fn write_row(
    live: &Live,
    updates: &broadcast::Sender<ParamUpdate>,
    strip: StripId,
    row: &'static Row,
    value: ParamValue,
    written: Option<(StripId, &'static str)>,
) -> anyhow::Result<()> {
    let facts = live.facts;
    let (family, index) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("sq: strip {} does not exist on this model", strip.0))?;
    if read_only(row.id) {
        bail!("sq: {} is read-only", row.id);
    }
    let logical = value_from_param(row.codec, &value)?;
    let (app_healthy, current_law) = {
        let state = live.state();
        (state.app_healthy, state.proof.current())
    };
    let b3 = pad::handles(family, index);
    let use_app = match row.way {
        Way::App => true,
        Way::Both => app_healthy && b3.is_some(),
        Way::Midi => false,
    };
    if use_app {
        if row.way == Way::App && !app_healthy {
            bail!("sq: {} needs the app connection", row.id);
        }
        let b3 = b3.ok_or_else(|| anyhow!("sq: {} is not available on the app connection", row.id))?;
        let bytes = pad::set_frame(row.id, b3, &logical)?;
        live.admit_write()?;
        live.pad_send(bytes)?;
        let key = Key {
            strip: strip.0,
            field: row.id,
        };
        let found = {
            let mut state = live.state();
            state.failed.remove(&key);
            state.raw.remove(&key);
            state.values.insert(key, logical.clone());
            updates_for_key(facts, key, row, &logical)
        };
        announce(updates, found, written);
        return Ok(());
    }
    if row.way == Way::App {
        bail!("sq: {} needs the app connection", row.id);
    }
    let target = row_target(facts, row, family, index)
        .ok_or_else(|| anyhow!("sq: {} is not available on this strip", row.id))?;
    let number = numbers::target_number_for(facts.family, target)
        .ok_or_else(|| anyhow!("sq: {} has no mixer number", row.id))?;
    let (vc, vf) = wire_value(row.codec, &logical, current_law)?;
    live.admit_write()?;
    let key = Key {
        strip: strip.0,
        field: row.id,
    };
    let bytes = midi::nrpn_set(0, number.msb, number.lsb, vc, vf);
    live.queue_write(WriteKey::State(key), bytes)?;
    let found = {
        let mut state = live.state();
        state.failed.remove(&key);
        if matches!(row.codec, Codec::Fader | Codec::Level) {
            let raw = u16::from(vc & 0x7F) << 7 | u16::from(vf & 0x7F);
            state.raw.insert(key, raw);
        } else {
            state.raw.remove(&key);
        }
        state.values.insert(key, logical.clone());
        updates_for_key(facts, key, row, &logical)
    };
    announce(updates, found, written);
    Ok(())
}

pub(crate) fn announce(
    updates: &broadcast::Sender<ParamUpdate>,
    found: Vec<Update>,
    written: Option<(StripId, &str)>,
) {
    let now = std::time::Instant::now();
    for (strip, param, value) in found {
        if written.is_some_and(|(s, p)| s == strip && p == param) {
            continue;
        }
        let _ = updates.send(ParamUpdate {
            received_at: now,
            strip,
            param: param.to_string(),
            value,
        });
    }
}

/// Whether a parameter belongs to the background questions.
pub fn loads_later(param: &str) -> bool {
    param == "pan"
        || param == "lr_assign"
        || param.starts_with("send")
        || param.starts_with("_sg")
}

struct Derived {
    ids_midi: &'static [&'static str],
    ids_all: &'static [&'static str],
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
    let own: Vec<&'static Row> = rows()
        .filter(|row| row.public && row.exists(facts))
        .collect();
    let mut ids_all: Vec<&'static str> = Vec::new();
    for row in &own {
        push_new(&mut ids_all, row.id);
    }
    let ids_midi: Vec<&'static str> = ids_all
        .iter()
        .copied()
        .filter(|id| {
            own.iter()
                .any(|row| row.id == *id && row.way != Way::App)
        })
        .collect();
    let mut scopes = Vec::new();
    let mut extras = Vec::new();
    for &id in &ids_all {
        let mut canonical: Vec<StripKind> = Vec::new();
        let mut custom: Vec<StripKind> = Vec::new();
        let mut families: Vec<&'static str> = Vec::new();
        for row in own.iter().filter(|row| row.id == id) {
            for family in row.families {
                match family.kind() {
                    kind @ StripKind::Custom(_) => {
                        push_new(&mut custom, kind);
                        push_new(&mut families, family.key());
                    }
                    kind => push_new(&mut canonical, kind),
                }
            }
        }
        scopes.push((
            id,
            leak(if canonical.is_empty() {
                custom
            } else {
                canonical
            }),
        ));
        if !families.is_empty() {
            extras.push((id, leak(families)));
        }
    }
    Derived {
        ids_midi: leak(ids_midi),
        ids_all: leak(ids_all),
        scopes,
        extras,
    }
}

static DERIVED: [OnceLock<Derived>; models::ALL.len()] =
    [const { OnceLock::new() }; models::ALL.len()];

fn derived(facts: &ModelFacts) -> &'static Derived {
    DERIVED[facts.index()].get_or_init(|| derive(facts))
}

pub fn capabilities(facts: &ModelFacts, app_healthy: bool) -> &'static [&'static str] {
    let derived = derived(facts);
    if app_healthy && facts.has_app {
        derived.ids_all
    } else {
        derived.ids_midi
    }
}

pub fn param_defs(_facts: &ModelFacts) -> &'static [ParamDef] {
    crate::sends::DEFS
}

const RANGES: [(&str, f32, f32); 4] = [
    ("gain", 0.0, 60.0),
    ("trim", -24.0, 24.0),
    ("hpf_freq", 20.0, 2000.0),
    ("delay_ms", 0.0, 341.0),
];

pub fn range_overrides(_facts: &ModelFacts) -> &'static [(&'static str, f32, f32)] {
    &RANGES
}

/// App-only values that are reported but not written.
pub fn read_only(param: &str) -> bool {
    matches!(
        param,
        "name"
            | "trim"
            | "gate_on"
            | "gate_thr"
            | "comp_on"
            | "comp_ratio"
            | "eq_on"
            | "eq1_gain"
            | "eq1_freq"
            | "eq2_gain"
            | "eq2_freq"
            | "eq3_gain"
            | "eq3_freq"
            | "eq4_gain"
            | "eq4_freq"
            | "delay_on"
            | "delay_ms"
    )
}

pub fn kind_ranges(_facts: &ModelFacts) -> &'static [ParamKindRange] {
    &[]
}

pub fn presentations() -> &'static [ParamPresentation] {
    &[]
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

pub(crate) fn applicable_strips(
    param: &str,
    facts: &ModelFacts,
    state: Option<&State>,
) -> Vec<u16> {
    if param == "_mute_group" {
        let key = |index: usize| Key {
            strip: index as u16,
            field: "_mute_group",
        };
        return (0..usize::from(facts.mute_groups))
            .filter(|index| {
                state.is_none_or(|state| !state.failed.contains(&key(*index)))
            })
            .map(|index| index as u16)
            .collect();
    }
    if !rows().any(|row| row.id == param) {
        return Vec::new();
    }
    (0..strips::strip_count(facts))
        .filter_map(|index| {
            let strip = StripId(index as u16);
            let (family, offset) = strips::resolve(strip, facts)?;
            let row = row_for(param, family, facts)?;
            if row.way == Way::App && pad::handles(family, offset).is_none() {
                return None;
            }
            if row.way != Way::App && matches!(row.wire, Wire::Midi(_)) {
                row_target(facts, row, family, offset)?;
            }
            if let Some(state) = state {
                if row.way == Way::App && (!state.app_healthy || !facts.has_app) {
                    return None;
                }
                let key = Key {
                    strip: strip.0,
                    field: row.id,
                };
                if state.failed.contains(&key) {
                    return None;
                }
            }
            Some(strip.0)
        })
        .collect()
}

impl SqDriver {
    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        let guard = self.link.read().unwrap();
        match guard.as_ref() {
            Some(live) => {
                let state = live.state();
                applicable_strips(param, live.facts, Some(&state))
            }
            None => applicable_strips(param, self.planned, None),
        }
    }

    pub(crate) fn param_read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        let facts = live.facts;
        let (row, _, _) = lookup(param, strip, facts)?;
        let state = live.state();
        read_row(&state, strip, row)
    }

    pub(crate) fn param_write(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        let facts = live.facts;
        let (row, _, _) = lookup(param, strip, facts)?;
        write_row(live, &self.updates, strip, row, value, Some((strip, row.id)))
    }
}
