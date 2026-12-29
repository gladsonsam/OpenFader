//! Sends from every source strip to the aux mixes and FX buses.
use crate::models::Facts;
use crate::params::{self, Codec, ParamDef, Row, State, Tail};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::{law, StudioLiveDriver};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_SEND};
use openfader_core::{strip_key, StripId};

/// Aux mixes counted in the send slots.
pub const MAX_AUX: u16 = 32;
/// FX sends are fixed by the path layout, independent of the FX bus strips.
pub const FX_SENDS: u16 = 8;
pub const MAX_SENDS: u16 = MAX_AUX + FX_SENDS;

const SEND_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Main,
];

const fn level_def(id: &'static str, label: &'static str) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes: SCOPES_SEND,
        min: law::SEND_FLOOR_DB,
        max: law::TOP_DB,
        unit: "dB",
        default: ParamDefault::Float(law::SEND_FLOOR_DB),
        label,
    }
}

const fn on_def(id: &'static str, label: &'static str) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: SCOPES_SEND,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(true),
        label,
    }
}

const fn pan_def(id: &'static str, label: &'static str) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes: SCOPES_SEND,
        min: -100.0,
        max: 100.0,
        unit: "L/R",
        default: ParamDefault::Float(0.0),
        label,
    }
}

macro_rules! plain_level {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_level"),
            Tail::SendLevel { slot: $n },
            Codec::SendLevel,
            SEND_FAMILIES,
        ).range(law::SEND_FLOOR_DB, law::TOP_DB), )* ]
    };
}

macro_rules! defined_level {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_level"),
            Tail::SendLevel { slot: $n },
            Codec::SendLevel,
            SEND_FAMILIES,
        )
        .range(law::SEND_FLOOR_DB, law::TOP_DB)
        .def(level_def(
            concat!("send", stringify!($n), "_level"),
            concat!("Send ", stringify!($n), " level"),
        )), )* ]
    };
}

macro_rules! plain_on {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_on"),
            Tail::SendOn { slot: $n },
            Codec::Switch,
            SEND_FAMILIES,
        ), )* ]
    };
}

macro_rules! defined_on {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_on"),
            Tail::SendOn { slot: $n },
            Codec::Switch,
            SEND_FAMILIES,
        )
        .def(on_def(
            concat!("send", stringify!($n), "_on"),
            concat!("Send ", stringify!($n), " on"),
        )), )* ]
    };
}

macro_rules! plain_pan {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_pan"),
            Tail::SendPan { slot: $n },
            Codec::Pan,
            SEND_FAMILIES,
        ), )* ]
    };
}

macro_rules! defined_pan {
    ($($n:literal),* $(,)?) => {
        &[ $( row(
            concat!("send", stringify!($n), "_pan"),
            Tail::SendPan { slot: $n },
            Codec::Pan,
            SEND_FAMILIES,
        )
        .def(pan_def(
            concat!("send", stringify!($n), "_pan"),
            concat!("Send ", stringify!($n), " pan"),
        )), )* ]
    };
}

pub static LEVEL_PLAIN: &[Row] = plain_level!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);
pub static LEVEL_DEFINED: &[Row] = defined_level!(
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39,
    40
);
pub static ON_PLAIN: &[Row] = plain_on!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);
pub static ON_DEFINED: &[Row] = defined_on!(
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39,
    40
);
pub static PAN_PLAIN: &[Row] = plain_pan!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);
pub static PAN_DEFINED: &[Row] = defined_pan!(
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendField {
    Level,
    On,
    Pan,
}

pub(crate) fn aux_count(facts: &Facts) -> u16 {
    u16::try_from(facts.counts.aux).unwrap_or(0).min(MAX_AUX)
}

pub(crate) fn send_count(facts: &Facts) -> u16 {
    aux_count(facts) + FX_SENDS
}

pub(crate) fn row_id(field: SendField, slot: u16) -> Option<&'static str> {
    params::rows().find_map(|row| {
        let matches = match (field, row.tail) {
            (SendField::Level, Tail::SendLevel { slot: s })
            | (SendField::On, Tail::SendOn { slot: s })
            | (SendField::Pan, Tail::SendPan { slot: s }) => s == slot,
            _ => false,
        };
        matches.then_some(row.id)
    })
}

fn fx_letter(index: u16) -> Option<char> {
    (1..=FX_SENDS)
        .contains(&index)
        .then(|| char::from(b'A' + (index - 1) as u8))
}

/// Path under a source strip for a send row.
pub(crate) fn path_for(tail: Tail, strip: StripId, facts: &Facts) -> Option<String> {
    let aux = aux_count(facts);
    let suffix = match tail {
        Tail::SendLevel { slot } if slot > 0 && slot <= aux => format!("aux{slot}"),
        Tail::SendLevel { slot } if slot > aux && slot <= aux + FX_SENDS => {
            let letter = fx_letter(slot - aux)?;
            format!("FX{letter}")
        }
        Tail::SendOn { slot } if slot > 0 && slot <= aux => format!("assign_aux{slot}"),
        Tail::SendOn { slot } if slot > aux && slot <= aux + FX_SENDS => {
            format!("assign_fx{}", slot - aux)
        }
        Tail::SendPan { slot } if slot > 0 && slot <= aux => {
            let odd = if slot % 2 == 1 { slot } else { slot - 1 };
            let even = odd + 1;
            if even > aux {
                return None;
            }
            format!("aux{odd}{even}_pan")
        }
        _ => return None,
    };
    strips::key(strip, &suffix, facts)
}

/// Whether the aux pair of this send is linked, so send pan exists.
pub(crate) fn pan_linked(strip: StripId, slot: u16, facts: &Facts, state: &State) -> bool {
    let _ = strip;
    let aux = aux_count(facts);
    if slot == 0 || slot > aux {
        return false;
    }
    let odd = if slot % 2 == 1 { slot } else { slot - 1 };
    let even = odd + 1;
    if even > aux {
        return false;
    }
    let linked = |number: u16| {
        let Some(bus) = strips::strip_of(Family::Bus, usize::from(number - 1), facts) else {
            return false;
        };
        let Some(key) = strips::key(bus, "link", facts) else {
            return false;
        };
        matches!(state.get(&key), Some(Value::Number(value)) if *value > 0.5)
    };
    linked(odd) || linked(even)
}

fn parse_pair(digits: &str) -> Option<u16> {
    let mut odd = 1_u16;
    while odd <= MAX_AUX {
        let pair = format!("{}{}", odd, odd + 1);
        if pair == digits {
            return Some(odd);
        }
        odd += 2;
    }
    None
}

fn digit_suffix(rest: &str) -> Option<u16> {
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u16>().ok()
}

/// Send rows that an incoming source-strip path changes.
pub(crate) fn parse_key(key: &str, facts: &Facts) -> Vec<(StripId, &'static str)> {
    let Some((parsed, suffix)) = strips::parse(key, facts) else {
        return Vec::new();
    };
    let aux = aux_count(facts);
    let mut out = Vec::new();
    let push = |out: &mut Vec<(StripId, &'static str)>, field: SendField, slot: u16| {
        if let Some(id) = row_id(field, slot) {
            out.push((parsed.strip, id));
        }
    };
    if let Some(rest) = suffix.strip_prefix("assign_aux") {
        if let Some(slot) = digit_suffix(rest) {
            if slot > 0 && slot <= aux {
                push(&mut out, SendField::On, slot);
            }
        }
    } else if let Some(rest) = suffix.strip_prefix("assign_fx") {
        if let Some(index) = digit_suffix(rest) {
            if index > 0 && index <= FX_SENDS {
                push(&mut out, SendField::On, aux + index);
            }
        }
    } else if let Some(rest) = suffix.strip_prefix("FX") {
        if rest.len() == 1 {
            if let Some(letter) = rest.chars().next() {
                if ('A'..='H').contains(&letter) {
                    let index = u16::from(letter as u8 - b'A') + 1;
                    push(&mut out, SendField::Level, aux + index);
                }
            }
        }
    } else if let Some(rest) = suffix.strip_prefix("aux") {
        if let Some(pair) = rest.strip_suffix("_pan").and_then(parse_pair) {
            if pair + 1 <= aux {
                push(&mut out, SendField::Pan, pair);
                push(&mut out, SendField::Pan, pair + 1);
            }
        } else if let Some(slot) = digit_suffix(rest) {
            if slot > 0 && slot <= aux {
                push(&mut out, SendField::Level, slot);
            }
        }
    }
    out
}

/// Where a send goes, with the master identity of its destination.
pub struct Destination {
    pub key: String,
    pub label: String,
    pub master_key: Option<String>,
    pub stereo: bool,
}

impl StudioLiveDriver {
    fn aux_pair_is_linked(&self, aux: u16) -> bool {
        let Ok(guard) = self.link.read() else {
            return false;
        };
        let Some(live) = guard.as_ref() else {
            return false;
        };
        let facts = live.facts();
        let count = aux_count(&facts);
        if aux == 0 || aux > count {
            return false;
        }
        let odd = if aux % 2 == 1 { aux } else { aux - 1 };
        let even = odd + 1;
        let state = live.state();
        let linked = |number: u16| {
            if number > count {
                return false;
            }
            let Some(bus) = strips::strip_of(Family::Bus, usize::from(number - 1), &facts) else {
                return false;
            };
            let Some(key) = strips::key(bus, "link", &facts) else {
                return false;
            };
            matches!(state.values.get(&key), Some(Value::Number(value)) if *value > 0.5)
        };
        linked(odd) || (even <= count && linked(even))
    }

    /// Where the send with this number, counted from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        if send == 0 {
            return None;
        }
        let facts = self.model_facts();
        let aux = aux_count(&facts);
        if send <= aux {
            return Some(Destination {
                key: strip_key("bus", send),
                label: format!("Aux {send}"),
                master_key: None,
                stereo: self.aux_pair_is_linked(send),
            });
        }
        let effect = send - aux;
        (1..=FX_SENDS).contains(&effect).then(|| Destination {
            key: strip_key("fx", effect),
            label: format!("FX {effect}"),
            master_key: None,
            stereo: false,
        })
    }
}
