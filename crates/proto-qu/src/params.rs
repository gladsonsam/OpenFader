//! Parameter table of the Qu.
//!
//! Every read, write and incoming state message goes through [`rows`].
//! Adding a control means adding one row; capabilities, scopes, family
//! extras and state updates follow from the rows.
use crate::link::{Live, WriteKey};
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family};
use anyhow::{anyhow, bail, ensure};
pub use openfader_core::params::{ParamChoice, ParamDef, ParamKindRange, ParamPresentation};
use openfader_core::{ParamUpdate, ParamValue, StripId, StripKind};
use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::sync::broadcast;

pub(crate) type Update = (StripId, &'static str, ParamValue);

/// How the VX byte of an NRPN message is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vx {
    /// Sent as given and not part of the state key.
    Fixed(u8),
    /// Sent as given and part of the state key.
    Keyed(u8),
    /// A group number carried in VA; the key holds the group.
    Group(u8),
}

/// How a row travels on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    Nrpn {
        id: u8,
        vx: Vx,
    },
    /// Note On for mute.
    Note,
    /// SysEx name messages.
    Name,
    /// Input preamp setting: local NRPN ID and remote ID with socket VX.
    Preamp {
        local: Option<u8>,
        remote: Option<u8>,
    },
    /// Text derived from the input source controls.
    Source,
    /// Stereo link read and written over the extra connection.
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    /// Normalized position 0..1 in raw value 0..127.
    Position,
    /// Raw 0/1 as a bool.
    Switch,
    /// Pan percent -100..100 in raw value 00..4A.
    Pan,
    /// Send level in dB on the fader scale. The lowest value is off.
    Level,
    /// Straight lines between points of raw number and value, both rising.
    Points(&'static [(f32, f32)]),
    /// Equal ratios per step from raw 0 to 127.
    Log { min: f32, max: f32 },
    /// Compression ratio.
    Ratio,
    /// EQ width expressed as Q; `edge` is true for bands 1 and 4.
    Q { edge: bool },
    /// Raw numbers with the value that each one stands for.
    Choice(&'static [(u8, f32)]),
    /// Text, handled by the name messages.
    Text,
}

/// Send level that stands for off.
pub const SILENT_DB: f32 = -90.0;
const LOUDEST_DB: f32 = 10.0;
/// Room for a value that was rounded on its way through the engine.
const ROUNDING: f32 = 1e-3;

fn float_in(value: &ParamValue, min: f32, max: f32) -> anyhow::Result<f32> {
    let ParamValue::Float(number) = value else {
        bail!("qu: expected a number");
    };
    let room = ROUNDING * (max - min).abs().min(1.0);
    ensure!(
        (min - room..=max + room).contains(number),
        "qu: {number} out of range {min}..{max}"
    );
    Ok(number.clamp(min, max))
}

impl Codec {
    pub(crate) fn decode(&self, raw: u8) -> anyhow::Result<ParamValue> {
        match self {
            Codec::Position => Ok(ParamValue::Float(f32::from(raw) / 127.0)),
            Codec::Switch => match raw {
                0 => Ok(ParamValue::Bool(false)),
                1 => Ok(ParamValue::Bool(true)),
                _ => bail!("qu: switch value {raw} out of range 0..1"),
            },
            Codec::Pan => {
                ensure!(raw <= 0x4A, "qu: pan value {raw} out of range 00..4A");
                Ok(ParamValue::Float(crate::law::pan_from_va(raw)))
            }
            Codec::Level => Ok(ParamValue::Float(
                crate::law::fader_db(f32::from(raw) / 127.0).max(SILENT_DB),
            )),
            Codec::Points(points) => {
                let top = points.last().map_or(0.0, |point| point.0);
                ensure!(
                    f32::from(raw) <= top,
                    "qu: value {raw} out of range 0..{top}"
                );
                Ok(ParamValue::Float(crate::law::from_points(points, raw)))
            }
            Codec::Log { min, max } => Ok(ParamValue::Float(crate::law::from_log(*min, *max, raw))),
            Codec::Ratio => Ok(ParamValue::Float(crate::law::ratio(raw))),
            Codec::Q { edge } => Ok(ParamValue::Float(crate::law::eq_q(raw, *edge))),
            Codec::Choice(choices) => choices
                .iter()
                .find(|choice| choice.0 == raw)
                .map(|choice| ParamValue::Float(choice.1))
                .ok_or_else(|| anyhow!("qu: {raw} is not one of the choices")),
            Codec::Text => bail!("qu: text value is not in the state store"),
        }
    }

    pub(crate) fn encode(&self, value: &ParamValue) -> anyhow::Result<u8> {
        match self {
            Codec::Position => {
                let ParamValue::Float(number) = value else {
                    bail!("qu: fader requires a number");
                };
                ensure!(
                    number.is_finite() && (0.0..=1.0).contains(number),
                    "qu: fader position {number} out of range 0..1"
                );
                Ok((number * 127.0).round().clamp(0.0, 127.0) as u8)
            }
            Codec::Switch => {
                let ParamValue::Bool(on) = value else {
                    bail!("qu: switch requires a boolean");
                };
                Ok(u8::from(*on))
            }
            Codec::Pan => {
                let ParamValue::Float(pan) = value else {
                    bail!("qu: pan requires a number");
                };
                crate::law::pan_to_va(*pan)
            }
            Codec::Level => {
                let db = float_in(value, SILENT_DB, LOUDEST_DB)?;
                if db == SILENT_DB {
                    return Ok(0);
                }
                Ok((crate::law::db_to_position(db)? * 127.0).round() as u8)
            }
            Codec::Points(points) => {
                let ends = points.first().zip(points.last());
                let (first, last) = ends.ok_or_else(|| anyhow!("qu: empty scale"))?;
                Ok(crate::law::to_points(
                    points,
                    float_in(value, first.1, last.1)?,
                ))
            }
            Codec::Log { min, max } => {
                Ok(crate::law::to_log(*min, *max, float_in(value, *min, *max)?))
            }
            Codec::Ratio => {
                let ratio = float_in(value, 1.0, crate::law::LIMIT_RATIO)?;
                Ok(crate::law::ratio_raw(ratio))
            }
            Codec::Q { edge } => {
                let ParamValue::Float(q) = value else {
                    bail!("qu: Q requires a number");
                };
                crate::law::eq_q_raw(*q, *edge)
            }
            Codec::Choice(choices) => {
                let ParamValue::Float(number) = value else {
                    bail!("qu: expected a choice");
                };
                let choice = choices.iter().find(|choice| choice.1 == *number);
                choice
                    .map(|choice| choice.0)
                    .ok_or_else(|| anyhow!("qu: {number} is not one of the choices"))
            }
            Codec::Text => bail!("qu: text values use the name messages"),
        }
    }
}

pub struct Row {
    pub id: &'static str,
    pub wire: Wire,
    pub codec: Codec,
    pub families: &'static [Family],
    /// Bit mask of models from [`crate::models`].
    pub models: u8,
    /// Whether the row is advertised as a parameter of its own.
    pub public: bool,
    /// Real range, where it differs from the shared catalogue.
    pub range: Option<(f32, f32)>,
    /// Definition for a provider-owned id not in the canonical catalogue.
    pub def: Option<ParamDef>,
}

pub const fn row(id: &'static str, wire: Wire, codec: Codec, families: &'static [Family]) -> Row {
    Row {
        id,
        wire,
        codec,
        families,
        models: models::ALL_MODELS,
        public: true,
        range: None,
        def: None,
    }
}

impl Row {
    pub const fn models(mut self, models: u8) -> Self {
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

    pub const fn def(mut self, def: ParamDef) -> Self {
        self.def = Some(def);
        self
    }

    pub(crate) fn applies(&self, family: Family, facts: &ModelFacts) -> bool {
        self.families.contains(&family) && self.models & facts.model.bit() != 0
    }

    pub(crate) fn key(&self, ch: u8) -> Option<Key> {
        let Wire::Nrpn { id, vx } = self.wire else {
            return None;
        };
        let vx = match vx {
            Vx::Fixed(_) => 0,
            Vx::Keyed(vx) => vx,
            Vx::Group(group) => group,
        };
        Some(Key { ch, id, vx })
    }
}

const ALL_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Grp,
    Family::Bus,
    Family::FxSnd,
    Family::Mtx,
    Family::Dca,
    Family::Main,
];
const PAN_FAMILIES: &[Family] = &[Family::Ch, Family::St, Family::FxRet];
const BALANCE_FAMILIES: &[Family] = &[Family::Bus, Family::Grp, Family::Mtx, Family::Main];
const LR_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Grp,
    Family::Mtx,
];
const POLARITY_FAMILIES: &[Family] = &[Family::Ch, Family::St];
const LINK_FAMILIES: &[Family] = &[Family::Ch];

/// All rows of this piece.
static BASICS: &[Row] = &[
    row(
        "fader",
        Wire::Nrpn {
            id: 0x17,
            vx: Vx::Fixed(0x07),
        },
        Codec::Position,
        ALL_FAMILIES,
    ),
    row("mute", Wire::Note, Codec::Switch, ALL_FAMILIES),
    row("name", Wire::Name, Codec::Text, ALL_FAMILIES),
    row(
        "pan",
        Wire::Nrpn {
            id: 0x16,
            vx: Vx::Keyed(0x07),
        },
        Codec::Pan,
        PAN_FAMILIES,
    ),
    row(
        "pan",
        Wire::Nrpn {
            id: 0x56,
            vx: Vx::Fixed(0x07),
        },
        Codec::Pan,
        BALANCE_FAMILIES,
    ),
    row(
        "lr_assign",
        Wire::Nrpn {
            id: 0x18,
            vx: Vx::Fixed(0x07),
        },
        Codec::Switch,
        LR_FAMILIES,
    ),
    row(
        "polarity",
        Wire::Nrpn {
            id: 0x6A,
            vx: Vx::Fixed(0x07),
        },
        Codec::Switch,
        POLARITY_FAMILIES,
    ),
    row("link", Wire::Link, Codec::Switch, LINK_FAMILIES),
];

static PARTS: &[&[Row]] = &[
    BASICS,
    crate::groups::ROWS,
    crate::sends::ROWS,
    crate::solo::ROWS,
    crate::eq::ROWS,
    crate::dynamics::ROWS,
    crate::input::ROWS,
];

/// Names of the values that are not plain numbers.
pub fn presentations() -> &'static [ParamPresentation] {
    static ALL: OnceLock<Vec<ParamPresentation>> = OnceLock::new();
    ALL.get_or_init(|| {
        [
            crate::sends::PRESENTATIONS,
            crate::eq::PRESENTATIONS,
            crate::dynamics::PRESENTATIONS,
        ]
        .concat()
    })
}

pub fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

pub(crate) fn row_by_id(id: &str) -> Option<&'static Row> {
    rows().find(|row| row.id == id)
}

pub fn row_for(id: &str, family: Family, facts: &ModelFacts) -> Option<&'static Row> {
    rows().find(|row| row.id == id && row.applies(family, facts))
}

pub(crate) fn lookup(
    id: &str,
    strip: StripId,
    facts: &ModelFacts,
) -> anyhow::Result<(&'static Row, u8)> {
    let (family, _) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("qu: strip {} does not exist on this model", strip.0))?;
    let row = row_for(id, family, facts)
        .ok_or_else(|| anyhow!("qu: {id} is not available on this strip"))?;
    if !crate::input::row_applies(row, strip, facts, None) {
        bail!("qu: {id} is not available on this strip");
    }
    let ch = strips::ch_of(strip, facts)
        .ok_or_else(|| anyhow!("qu: strip {} has no channel", strip.0))?;
    Ok((row, ch))
}

/// One state key: channel, NRPN ID and VX when it belongs to the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub ch: u8,
    pub id: u8,
    pub vx: u8,
}

/// The mixer state: NRPN values, mutes and names.
#[derive(Default)]
pub(crate) struct State {
    pub values: HashMap<Key, u8>,
    pub mutes: HashMap<u8, bool>,
    pub names: HashMap<u8, String>,
    /// Numbers that were asked for, where a step of the mixer stands for them.
    pub asked: HashMap<Key, Asked>,
}

/// A number and the step that was sent for it.
#[derive(Clone, Copy)]
pub(crate) struct Asked {
    pub raw: u8,
    pub value: f32,
}

const MAX_STATE_VALUES: usize = 32_768;

pub(crate) fn read_row(row: &Row, ch: u8, state: &State) -> anyhow::Result<ParamValue> {
    match row.wire {
        Wire::Name => state
            .names
            .get(&ch)
            .cloned()
            .map(ParamValue::Text)
            .ok_or_else(|| anyhow!("qu: name of channel {ch:02X} not reported")),
        Wire::Note => state
            .mutes
            .get(&ch)
            .copied()
            .map(ParamValue::Bool)
            .ok_or_else(|| anyhow!("qu: mute of channel {ch:02X} not reported")),
        Wire::Nrpn { .. } => {
            let key = row
                .key(ch)
                .ok_or_else(|| anyhow!("qu: {} has no state key", row.id))?;
            let raw = state
                .values
                .get(&key)
                .copied()
                .ok_or_else(|| anyhow!("qu: {} of channel {ch:02X} not reported", row.id))?;
            row.codec.decode(raw)
        }
        Wire::Preamp { .. } => crate::input::read_preamp(row, ch, state),
        Wire::Source => crate::input::read_source(ch, state),
        Wire::Link => bail!("qu: link state is not in the MIDI state"),
    }
}

pub(crate) fn write_row(
    row: &Row,
    ch: u8,
    value: &ParamValue,
    live: &Live,
    updates: &broadcast::Sender<ParamUpdate>,
    written: Option<(StripId, &'static str)>,
) -> anyhow::Result<()> {
    match row.wire {
        Wire::Name => {
            let ParamValue::Text(name) = value else {
                bail!("qu: name requires text");
            };
            crate::names::write_name(live, ch, name)
        }
        Wire::Note => {
            let ParamValue::Bool(on) = value else {
                bail!("qu: mute requires a boolean");
            };
            write_mute(live, updates, ch, *on, written)
        }
        Wire::Nrpn { vx, .. } => {
            let raw = row.codec.encode(value)?;
            let (wire_va, wire_vx) = match vx {
                Vx::Fixed(vx) | Vx::Keyed(vx) => (raw, vx),
                Vx::Group(group) => (if raw != 0 { 0x40 + group } else { group }, 0x07),
            };
            let key = row
                .key(ch)
                .ok_or_else(|| anyhow!("qu: {} has no state key", row.id))?;
            if let Some(group) = crate::sends::group_of(row, key) {
                // The same message puts an input in a group that is no mix.
                anyhow::ensure!(crate::sends::is_mix(&live.state(), group), "qu: group {} is not a mix", group + 1);
            }
            write_nrpn(live, updates, key, (raw, wire_va, wire_vx), written)
        }
        Wire::Preamp { .. } => crate::input::write_preamp(row, ch, value, live, updates, written),
        Wire::Source => bail!("qu: the source of an input is read only"),
        Wire::Link => bail!("qu: link is written over the extra connection"),
    }
}

/// Send a value (state, wire value, wire index) and keep it in the state.
pub(crate) fn write_nrpn(
    live: &Live,
    updates: &broadcast::Sender<ParamUpdate>,
    key: Key,
    (raw, va, vx): (u8, u8, u8),
    written: Option<(StripId, &'static str)>,
) -> anyhow::Result<()> {
    live.admit_write()?;
    let bytes = crate::midi::nrpn(live.channel(), key.ch, key.id, va, vx);
    live.queue_write(WriteKey::State(key), bytes)?;
    let found = {
        let mut state = live.state();
        state.values.insert(key, raw);
        updates_for_nrpn_key(&state, live.facts, key)
    };
    announce(updates, found, written);
    Ok(())
}

pub(crate) fn write_mute(
    live: &Live,
    updates: &broadcast::Sender<ParamUpdate>,
    ch: u8,
    on: bool,
    written: Option<(StripId, &'static str)>,
) -> anyhow::Result<()> {
    live.admit_write()?;
    let bytes = crate::midi::mute_note(live.channel(), ch, on);
    live.queue_write(WriteKey::Mute(ch), bytes)?;
    let found = {
        let mut state = live.state();
        state.mutes.insert(ch, on);
        updates_for_mute(&state, live.facts, ch)
    };
    announce(updates, found, written);
    Ok(())
}

fn vx_in_key(id: u8) -> bool {
    matches!(
        id,
        0x16 | 0x20 | 0x48 | 0x49 | 0x50 | 0x55 | 0x58 | 0x59 | 0x5A | 0x70
    )
}

fn incoming_key(ch: u8, id: u8, va: u8, vx: u8) -> Option<(Key, u8)> {
    match id {
        0x40 | 0x5C => match va {
            0x00..=0x03 => Some((Key { ch, id, vx: va }, 0)),
            0x40..=0x43 => Some((
                Key {
                    ch,
                    id,
                    vx: va - 0x40,
                },
                1,
            )),
            _ => None,
        },
        _ => {
            let key_vx = if vx_in_key(id) { vx } else { 0 };
            Some((Key { ch, id, vx: key_vx }, va))
        }
    }
}

pub(crate) fn apply_nrpn(
    state: &mut State,
    facts: &ModelFacts,
    ch: u8,
    id: u8,
    va: u8,
    vx: u8,
) -> Vec<Update> {
    let Some((key, raw)) = incoming_key(ch, id, va, vx) else {
        return Vec::new();
    };
    if !state.values.contains_key(&key) && state.values.len() >= MAX_STATE_VALUES {
        return Vec::new();
    }
    if state.values.insert(key, raw) == Some(raw) {
        return Vec::new();
    }
    state.asked.remove(&key);
    updates_for_nrpn_key(state, facts, key)
}

pub(crate) fn apply_mute(state: &mut State, facts: &ModelFacts, ch: u8, on: bool) -> Vec<Update> {
    if state.mutes.insert(ch, on) == Some(on) {
        return Vec::new();
    }
    updates_for_mute(state, facts, ch)
}

fn master_update(id: &str, family: Family, index: usize) -> Option<(StripId, &'static str)> {
    match (family, id) {
        (Family::Bus, "fader") => Some((StripId(index as u16), "_bus_fader")),
        (Family::Bus, "mute") => Some((StripId(index as u16), "_bus_mute")),
        (Family::Grp, "fader") => Some((StripId(index as u16), "_subgroup_fader")),
        (Family::Grp, "mute") => Some((StripId(index as u16), "_subgroup_mute")),
        _ => None,
    }
}

pub(crate) fn updates_for_nrpn_key(state: &State, facts: &ModelFacts, key: Key) -> Vec<Update> {
    let Some(&raw) = state.values.get(&key) else {
        return Vec::new();
    };
    let strip = strips::strip_of_ch(key.ch, facts);
    let resolved = strip.and_then(|strip| {
        strips::resolve(strip, facts).map(|(family, index)| (strip, family, index))
    });
    let mut out = Vec::new();
    for row in rows() {
        let Wire::Nrpn { id, .. } = row.wire else {
            continue;
        };
        if id != key.id || row.models & facts.model.bit() == 0 {
            continue;
        }
        if row.key(key.ch) != Some(key) {
            continue;
        }
        let Ok(value) = row.codec.decode(raw) else {
            continue;
        };
        if let Some((strip, family, index)) = resolved {
            if !row.applies(family, facts)
                || !crate::input::row_applies(row, strip, facts, Some(state))
            {
                continue;
            }
            out.push((strip, row.id, value.clone()));
            if let Some((master, alias)) = master_update(row.id, family, index) {
                out.push((master, alias, value));
            }
        }
    }
    out.extend(crate::input::extra_updates(state, facts, key));
    out
}

pub(crate) fn updates_for_mute(state: &State, facts: &ModelFacts, ch: u8) -> Vec<Update> {
    let Some(&on) = state.mutes.get(&ch) else {
        return Vec::new();
    };
    let value = ParamValue::Bool(on);
    if let Some(strip) = strips::strip_of_ch(ch, facts) {
        let Some((family, index)) = strips::resolve(strip, facts) else {
            return Vec::new();
        };
        if row_for("mute", family, facts).is_none() {
            return Vec::new();
        }
        let mut out = vec![(strip, "mute", value.clone())];
        if let Some((master, alias)) = master_update("mute", family, index) {
            out.push((master, alias, value));
        }
        out
    } else if (strips::MUTE_GROUP_CH..=strips::MUTE_GROUP_CH + 3).contains(&ch) {
        vec![(
            StripId(u16::from(ch - strips::MUTE_GROUP_CH)),
            "_mute_group",
            value,
        )]
    } else {
        Vec::new()
    }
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
    let own = || rows().filter(|row| row.models & facts.model.bit() != 0 && row.public);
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
        let def = own().filter(|row| row.id == *id).find_map(|row| row.def);
        defs.extend(def.or_else(|| crate::sends::SEND17.into_iter().find(|def| def.id == *id)));
        if let Some((min, max)) = own().filter(|row| row.id == *id).find_map(|row| row.range) {
            // The engine keeps one range for the family of mixers. Strips with
            // a smaller one say so.
            let widest = widest(id, (min, max));
            ranges.push((*id, widest.0, widest.1));
            for row in own().filter(|row| row.id == *id) {
                let Some((min, max)) = row.range.filter(|range| *range != widest) else {
                    continue;
                };
                let mut kinds = Vec::new();
                for family in row.families {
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
    static DERIVED: [OnceLock<Derived>; 5] = [const { OnceLock::new() }; 5];
    DERIVED[facts.model.index()].get_or_init(|| derive(facts))
}

pub fn capabilities(facts: &ModelFacts) -> &'static [&'static str] {
    &derived(facts).capabilities
}

pub fn capabilities_without_link(facts: &ModelFacts) -> &'static [&'static str] {
    static WITHOUT: [OnceLock<Vec<&'static str>>; 5] = [const { OnceLock::new() }; 5];
    let items = WITHOUT[facts.model.index()].get_or_init(|| {
        capabilities(facts)
            .iter()
            .copied()
            .filter(|id| *id != "link")
            .collect()
    });
    items.as_slice()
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

pub fn applicable_strips(id: &str, facts: &ModelFacts) -> Vec<u16> {
    applicable_strips_with_state(id, facts, None)
}

fn applicable_strips_with_state(id: &str, facts: &ModelFacts, state: Option<&State>) -> Vec<u16> {
    (0..strips::strip_count(facts))
        .filter_map(|index| {
            let strip = StripId(index as u16);
            let (family, _) = strips::resolve(strip, facts)?;
            let row = row_for(id, family, facts)?;
            crate::input::row_applies(row, strip, facts, state).then_some(strip.0)
        })
        .collect()
}

impl crate::QuDriver {
    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        if param == "link" {
            if !self.pad().is_some_and(|pad| pad.ready()) {
                return Vec::new();
            }
            let guard = self.session.read();
            let facts = guard.as_ref().map_or(self.planned, |live| live.facts);
            return (0..facts.inputs).collect();
        }
        let guard = self.session.read();
        let (facts, state) = match guard.as_ref() {
            Some(live) => (live.facts, Some(live.state())),
            None => (self.planned, None),
        };
        applicable_strips_with_state(param, facts, state.as_deref())
    }

    pub(crate) fn param_read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if param == "link" {
            return crate::links::read(self, strip);
        }
        let guard = self.session.read();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        let (row, ch) = lookup(param, strip, facts)?;
        let state = live.state();
        read_row(row, ch, &state)
    }

    pub(crate) fn param_write(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        if param == "link" {
            return crate::links::write(self, strip, &value);
        }
        let guard = self.session.read();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        let (row, ch) = lookup(param, strip, facts)?;
        write_row(row, ch, &value, live, &self.session.updates, Some((strip, row.id)))
    }
}
