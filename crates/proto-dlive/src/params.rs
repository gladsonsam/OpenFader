//! The parameters of a strip and the settings they stand for.

use crate::law::{self, EQ_TOP, HPF_TOP};
use crate::midi::{Key, Raw, EQ, FADER, HPF_FREQ, HPF_ON, TO_MAIN};
use crate::strips::{Layout, Strip};
use anyhow::{bail, ensure};
use openfader_core::params::{
    ParamChoice, ParamDef, ParamDefault, ParamKind, ParamPresentation, ParamScope,
};
use openfader_core::{ParamValue, StripId};
use std::sync::LazyLock;

const EVERY: &[&str] = &[
    "ch", "grp", "bus", "fxsnd", "mtx", "main", "mains", "fxret", "dca", "mgroup", "ufxsnd", "ufxret",
];
const FADERS: &[&str] = &[
    "ch", "grp", "bus", "fxsnd", "mtx", "main", "mains", "fxret", "dca", "ufxsnd", "ufxret",
];
const EQS: &[&str] = &["ch", "grp", "bus", "mtx", "main", "mains", "fxret"];
const SOURCES: &[&str] = &["ch", "grp", "fxret", "ufxret"];
/// Matrices also take the auxes and the mains.
const SENDERS: &[&str] = &["ch", "grp", "bus", "main", "mains", "fxret", "ufxret"];

/// The families that can have this parameter.
pub fn families(param: &str) -> &'static [&'static str] {
    match param {
        "fader" => FADERS,
        "mute" | "name" | "color" => EVERY,
        "hpf_freq" | "hpf_on" => &["ch"],
        "lr_assign" => SOURCES,
        _ if param.starts_with("eq") => EQS,
        _ if param.starts_with("send") => SENDERS,
        _ if param.starts_with("_sg") => &["ch", "fxret", "ufxret"],
        _ => &[],
    }
}

/// How a value stands on the wire.
#[derive(Clone, Copy)]
pub(crate) enum Codec {
    Fader,
    Level,
    Switch,
    Colour,
    Text,
    /// Frequency, with the end of its scale.
    Freq(f32),
    Gain,
    Width,
    Shape(&'static [ParamChoice]),
}

const fn choice(value: f32, label: &'static str) -> ParamChoice {
    ParamChoice { value, label }
}
const FIRST_BAND: &[ParamChoice] = &[choice(0.0, "High pass"), choice(1.0, "Low shelf"), choice(2.0, "Bell")];
const LAST_BAND: &[ParamChoice] = &[choice(2.0, "Bell"), choice(4.0, "High shelf"), choice(5.0, "Low pass")];
/// The shape for every number on the wire.
const SHAPES: [f32; 5] = [2.0, 1.0, 4.0, 5.0, 0.0];

impl Codec {
    pub fn decode(self, raw: &Raw) -> Option<ParamValue> {
        let raw = match raw {
            Raw::Text(text) => return Some(ParamValue::Text(text.clone())),
            Raw::Byte(raw) => *raw,
        };
        Some(ParamValue::Float(match self {
            Self::Switch => return Some(ParamValue::Bool(raw >= 0x40)),
            Self::Text => return None,
            Self::Fader => f32::from(raw) / 127.0,
            Self::Level => law::raw_to_level(raw),
            Self::Colour => f32::from(raw),
            Self::Freq(top) => law::raw_to_freq(raw, top),
            Self::Gain => law::raw_to_eq_gain(raw),
            Self::Width => law::raw_to_q(raw)?,
            Self::Shape(_) => *SHAPES.get(usize::from(raw))?,
        }))
    }

    pub fn encode(self, value: &ParamValue) -> anyhow::Result<Raw> {
        let number = match (self, value) {
            (Self::Text, ParamValue::Text(text)) => {
                let plain = |letter: &char| (' '..='~').contains(letter);
                return Ok(Raw::Text(text.chars().filter(plain).collect()));
            }
            (Self::Switch, ParamValue::Bool(on)) => {
                return Ok(Raw::Byte(if *on { 0x7F } else { 0x3F }));
            }
            (Self::Switch | Self::Text, _) => bail!("dlive: wrong kind of value"),
            (_, ParamValue::Float(number)) if number.is_finite() => *number,
            _ => bail!("dlive: a number is needed"),
        };
        Ok(Raw::Byte(match self {
            Self::Fader => (number.clamp(0.0, 1.0) * 127.0).round() as u8,
            Self::Level => law::level_to_raw(number.min(law::LOUDEST_DB)),
            Self::Freq(top) => law::freq_to_raw(number, top).min(127),
            Self::Gain => law::eq_gain_to_raw(number).min(126),
            Self::Width => law::q_to_raw(number),
            Self::Shape(shapes) => {
                ensure!(shapes.iter().any(|shape| shape.value == number), "dlive: this band has no such shape");
                SHAPES.iter().position(|shape| *shape == number).unwrap_or(0) as u8
            }
            _ => {
                ensure!((0.0..=7.0).contains(&number), "dlive: no such colour");
                number.round() as u8
            }
        }))
    }
}

/// Number of a parameter such as `send12_level`, from 0, and what follows it.
fn numbered<'a>(param: &'a str, head: &str) -> Option<(usize, &'a str)> {
    let rest = param.strip_prefix(head)?;
    let end = rest.find(|letter: char| !letter.is_ascii_digit()).unwrap_or(rest.len());
    Some((rest[..end].parse::<usize>().ok()?.checked_sub(1)?, &rest[end..]))
}

/// The setting behind a parameter of a strip.
pub(crate) fn key(layout: &Layout, strip: &Strip, param: &str) -> Option<(Key, Codec)> {
    if !strip.is(families(param)) {
        return None;
    }
    let at = strip.addr;
    Some(match param {
        "fader" => (Key::Nrpn(at, FADER), Codec::Fader),
        "mute" => (Key::Mute(at), Codec::Switch),
        "name" => (Key::Name(at), Codec::Text),
        "color" => (Key::Colour(at), Codec::Colour),
        "lr_assign" => (Key::Nrpn(at, TO_MAIN), Codec::Switch),
        "hpf_freq" => (Key::Nrpn(at, HPF_FREQ), Codec::Freq(HPF_TOP)),
        "hpf_on" => (Key::Nrpn(at, HPF_ON), Codec::Switch),
        _ => {
            if let Some((group, "")) = numbered(param, "_sg") {
                let (first, count) = layout.span("grp");
                let to = layout.strips.get(first + group).filter(|_| group < count)?;
                return Some((Key::Assign(at, to.addr), Codec::Switch));
            }
            if let Some((send, field)) = numbered(param, "send") {
                let to = layout.strip(StripId(*layout.sends.get(send)?))?;
                if !to.is(&["mtx"]) && !strip.is(SOURCES) {
                    return None;
                }
                return match field {
                    "_level" => Some((Key::Send(at, to.addr), Codec::Level)),
                    "_on" if send < layout.auxes => Some((Key::Assign(at, to.addr), Codec::Switch)),
                    _ => None,
                };
            }
            let (band, field) = numbered(param, "eq")?;
            let (step, codec) = match (field, band) {
                ("_type", 0) => (0, Codec::Shape(FIRST_BAND)),
                ("_type", 3) => (0, Codec::Shape(LAST_BAND)),
                ("_freq", 0..=3) => (1, Codec::Freq(EQ_TOP)),
                ("_q", 0..=3) => (2, Codec::Width),
                ("_gain", 0..=3) => (3, Codec::Gain),
                _ => return None,
            };
            (Key::Nrpn(at, EQ + band as u8 * 4 + step), codec)
        }
    })
}

/// The strip and the parameter that a setting belongs to.
pub(crate) fn owner(layout: &Layout, key: Key) -> Option<(StripId, String)> {
    let send = |to| {
        let place = layout.place(to)?;
        Some(layout.sends.iter().position(|strip| *strip == place)? + 1)
    };
    let (at, param) = match key {
        Key::Mute(at) => (at, "mute".into()),
        Key::Name(at) => (at, "name".into()),
        Key::Colour(at) => (at, "color".into()),
        Key::Nrpn(at, FADER) => (at, "fader".into()),
        Key::Nrpn(at, TO_MAIN) => (at, "lr_assign".into()),
        Key::Nrpn(at, HPF_FREQ) => (at, "hpf_freq".into()),
        Key::Nrpn(at, HPF_ON) => (at, "hpf_on".into()),
        Key::Nrpn(at, id) => {
            let step = id.checked_sub(EQ).filter(|step| *step < 16)?;
            let field = ["type", "freq", "q", "gain"][usize::from(step % 4)];
            (at, format!("eq{}_{field}", step / 4 + 1))
        }
        Key::Send(at, to) => (at, format!("send{}_level", send(to)?)),
        Key::Assign(at, to) => {
            let (first, count) = layout.span("grp");
            let place = usize::from(layout.place(to)?);
            let group = place.checked_sub(first).filter(|group| *group < count);
            (at, match group {
                Some(group) => format!("_sg{}", group + 1),
                None => format!("send{}_on", send(to)?),
            })
        }
    };
    Some((StripId(layout.place(at)?), param))
}

/// Read before a connection counts as ready.
pub(crate) const BASICS: [&str; 5] = ["fader", "mute", "name", "color", "lr_assign"];
const PROCESSING: [&str; 16] = [
    "hpf_on", "hpf_freq", "eq1_type", "eq1_freq", "eq1_q", "eq1_gain", "eq2_freq", "eq2_q", "eq2_gain",
    "eq3_freq", "eq3_q", "eq3_gain", "eq4_type", "eq4_freq", "eq4_q", "eq4_gain",
];
/// More than the 64 buses of the mixer and its effect sends.
const MOST_SENDS: usize = 96;

/// Every parameter, the sends last.
static PARAMS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let sends = (1..=MOST_SENDS).flat_map(|n| [format!("send{n}_level"), format!("send{n}_on")]);
    let fixed = BASICS.into_iter().chain(PROCESSING);
    fixed.chain(sends.map(|id| &*id.leak())).collect()
});

pub(crate) fn capabilities(layout: &Layout) -> &'static [&'static str] {
    let sends = layout.sends.len().min(MOST_SENDS);
    &PARAMS[..BASICS.len() + PROCESSING.len() + 2 * sends]
}

/// The settings to read after the basics.
pub(crate) fn details(layout: &Layout) -> impl Iterator<Item = String> + '_ {
    let ids = capabilities(layout)[BASICS.len()..].iter().map(ToString::to_string);
    ids.chain((1..=layout.span("grp").1).map(|group| format!("_sg{group}")))
}

pub fn loads_later(param: &str) -> bool {
    !BASICS.contains(&param) && param != "_mute_group"
}

/// The sends that the shared table does not have.
pub(crate) static DEFS: LazyLock<Vec<ParamDef>> = LazyLock::new(|| {
    let missing = PARAMS.iter().filter(|id| openfader_core::params::find(id).is_none());
    missing
        .map(|&id| {
            let level = id.ends_with("_level");
            ParamDef {
                id,
                kind: if level { ParamKind::Float } else { ParamKind::Bool },
                scope: ParamScope::Channel,
                scopes: &[],
                min: if level { law::SILENT_DB } else { 0.0 },
                max: if level { law::LOUDEST_DB } else { 0.0 },
                unit: if level { "dB" } else { "" },
                default: if level { ParamDefault::Float(law::SILENT_DB) } else { ParamDefault::Bool(true) },
                label: id.split('_').next().unwrap_or(id),
            }
        })
        .collect()
});

pub(crate) const RANGES: &[(&str, f32, f32)] = &[
    ("color", 0.0, 7.0),
    ("hpf_freq", 20.0, 2000.0),
    ("eq1_q", law::Q_MIN, law::Q_MAX),
    ("eq2_q", law::Q_MIN, law::Q_MAX),
    ("eq3_q", law::Q_MIN, law::Q_MAX),
    ("eq4_q", law::Q_MIN, law::Q_MAX),
];

const fn shapes(id: &'static str, choices: &'static [ParamChoice]) -> ParamPresentation {
    ParamPresentation {
        id,
        when: None,
        choices,
        value_labels: &[],
        limiter_value: None,
        hidden: false,
        curve: None,
    }
}

pub(crate) const PRESENTATIONS: &[ParamPresentation] = &[
    shapes("eq1_type", FIRST_BAND),
    shapes("eq4_type", LAST_BAND),
];
