//! Sends to the aux buses and the effects.
use crate::models::{ModelFacts, ALL_MODELS, LARGE, SIX_AUXES, SMALL};
use crate::params::{row, Codec, Row, State, PAN};
use crate::stereo::Reach;
use crate::strips::Family;
use crate::wire::Value;
use crate::{law, SoundcraftUiDriver};
use anyhow::{bail, ensure};
use std::sync::OnceLock;
use openfader_core::params::{ParamChoice, ParamPresentation};
use openfader_core::{strip_key, ParamValue};

const TO_AUX: &[Family] = &[Family::Ch, Family::Line, Family::Player, Family::FxRet];
/// A bus that is a matrix is fed by the other buses, not by the inputs.
const TO_MATRIX: &[Family] = &[Family::Sub, Family::Bus];
const TO_EFFECTS: &[Family] = &[Family::Ch, Family::Line, Family::Player, Family::Sub];
/// Sends from here on go to the effects.
const FIRST_EFFECT: u16 = 11;
const SILENT_DB: f32 = -90.0;
const LOUDEST_DB: f32 = 10.0;

const LEVEL: Codec = Codec::Funcs {
    decode: |value| match Codec::Position.decode(value)? {
        ParamValue::Float(position) => {
            Ok(ParamValue::Float(law::fader_db(position).max(SILENT_DB)))
        }
        _ => bail!("soundcraft-ui: expected number"),
    },
    encode: |value| match value {
        ParamValue::Float(db) if *db == SILENT_DB => Ok(Value::Number(0.0)),
        ParamValue::Float(db) => {
            ensure!(
                (SILENT_DB..=LOUDEST_DB).contains(db),
                "soundcraft-ui: send level {db} dB out of range"
            );
            Ok(Value::Number(f64::from(law::db_to_position(*db)?)))
        }
        _ => bail!("soundcraft-ui: expected number"),
    },
};

const PRE_EQ: f32 = 1.0;
const POST_FADER_PRE_EQ: f32 = 2.0;
const PRE: f32 = 3.0;
const POST: f32 = 4.0;
const TAP: Codec = Codec::Funcs {
    decode: |value| match Codec::Switch.decode(value)? {
        ParamValue::Bool(true) => Ok(ParamValue::Float(POST)),
        _ => Ok(ParamValue::Float(PRE)),
    },
    encode: |value| match value {
        ParamValue::Float(tap) if *tap == PRE => Ok(Value::Number(0.0)),
        ParamValue::Float(tap) if *tap == POST => Ok(Value::Number(1.0)),
        _ => bail!("soundcraft-ui: a send is before or after the fader"),
    },
};

fn tap_pair_decode(post: &Value, postproc: &Value) -> anyhow::Result<ParamValue> {
    let post = matches!(Codec::Switch.decode(post)?, ParamValue::Bool(true));
    let postproc = matches!(Codec::Switch.decode(postproc)?, ParamValue::Bool(true));
    let tap = match (post, postproc) {
        (false, false) => PRE_EQ,
        (false, true) => PRE,
        (true, true) => POST,
        (true, false) => POST_FADER_PRE_EQ,
    };
    Ok(ParamValue::Float(tap))
}

fn tap_pair_encode(value: &ParamValue) -> anyhow::Result<(Value, Value)> {
    let ParamValue::Float(tap) = value else {
        bail!("soundcraft-ui: a send tap is a number");
    };
    let (post, postproc) = match *tap {
        PRE_EQ => (0.0, 0.0),
        PRE => (0.0, 1.0),
        POST => (1.0, 1.0),
        POST_FADER_PRE_EQ => (1.0, 0.0),
        _ => bail!("soundcraft-ui: {tap} is not a send tap"),
    };
    Ok((Value::Number(post), Value::Number(postproc)))
}

const TAP_PAIR: Codec = Codec::Pair {
    decode: tap_pair_decode,
    encode: tap_pair_encode,
};

macro_rules! sends {
    ($to:literal, $from:expr, $taps:expr, $pair:literal, $($send:literal $index:literal $models:expr;)*) => {
        &[$(
            row(concat!("send", $send, "_level"), concat!($to, $index, ".value"), LEVEL, $from)
                .models($models),
            row(
                concat!("send", $send, "_on"),
                concat!($to, $index, ".mute"),
                Codec::InvertedSwitch,
                $from,
            )
            .models($models),
            row(concat!("send", $send, "_tap"), concat!($to, $index, ".post"), TAP, $from)
                .models($models & $taps & (if $pair { SMALL } else { ALL_MODELS }))
                .range(PRE, POST),
            row(concat!("send", $send, "_tap"), concat!($to, $index, ".post"), TAP_PAIR, $from)
                .models($models & $taps & (if $pair { LARGE } else { 0 }))
                .second(concat!($to, $index, ".postproc"))
                .range(PRE_EQ, POST),
        )*]
    };
}

macro_rules! pans {
    ($($send:literal $index:literal $models:expr;)*) => {
        &[$(
            row(concat!("send", $send, "_pan"), concat!("aux.", $index, ".pan"), PAN, TO_AUX)
                .models($models)
                .reach(Reach::Buses),
        )*]
    };
}

macro_rules! matrices {
    ($($send:literal $index:literal $models:expr;)*) => {
        &[$(
            row(concat!("send", $send, "_level"), concat!("mtx.", $index, ".value"), LEVEL, TO_MATRIX)
                .models(LARGE),
            row(
                concat!("send", $send, "_on"),
                concat!("mtx.", $index, ".mute"),
                Codec::InvertedSwitch,
                TO_MATRIX,
            )
            .models(LARGE),
            row(concat!("send", $send, "_pan"), concat!("mtx.", $index, ".pan"), PAN, TO_MATRIX)
                .models(LARGE)
                .reach(Reach::Buses),
        )*]
    };
}

macro_rules! auxes {
    ($make:ident ! ($($first:tt)*)) => {
        $make! { $($first)*
            1 0 ALL_MODELS; 2 1 ALL_MODELS; 3 2 ALL_MODELS; 4 3 ALL_MODELS;
            5 4 SIX_AUXES; 6 5 SIX_AUXES;
            7 6 LARGE; 8 7 LARGE; 9 8 LARGE; 10 9 LARGE;
        }
    };
}

pub static AUX: &[Row] = auxes!(sends!("aux.", TO_AUX, ALL_MODELS, true,));
pub static AUX_PAN: &[Row] = auxes!(pans!());
pub static MATRIX: &[Row] = auxes!(matrices!());
// The small models do not report where a send to an effect is taken.
pub static EFFECTS: &[Row] = sends! { "fx.", TO_EFFECTS, LARGE, false,
    11 0 ALL_MODELS; 12 1 ALL_MODELS; 13 2 ALL_MODELS; 14 3 ALL_MODELS;
};

/// Whether the mixer uses this bus, from 0, as a matrix now.
pub(crate) fn is_matrix(bus: usize, state: &State) -> bool {
    matches!(state.get(&format!("a.{bus}.matrix")), Some(Value::Number(on)) if *on != 0.0)
}

/// Whether this strip feeds the bus of this send, as the bus is used now.
pub(crate) fn feeds(id: &str, family: Family, index: usize, state: &State) -> bool {
    let send = id.strip_prefix("send").and_then(|id| id.split_once('_'));
    let Some(send) = send.and_then(|(send, _)| send.parse::<u16>().ok()) else {
        return true;
    };
    if send >= FIRST_EFFECT {
        return true;
    }
    let from_bus = family == Family::Bus && is_matrix(index, state);
    TO_MATRIX.contains(&family) == is_matrix(usize::from(send) - 1, state) && !from_bus
}

const TAPS: &[ParamChoice] = &[
    ParamChoice {
        value: PRE,
        label: "Pre fader",
    },
    ParamChoice {
        value: POST,
        label: "Post fader",
    },
];

const TAPS_UTIL: &[ParamChoice] = &[
    ParamChoice {
        value: PRE_EQ,
        label: "Pre EQ",
    },
    ParamChoice {
        value: PRE,
        label: "Pre fader",
    },
    ParamChoice {
        value: POST,
        label: "Post fader",
    },
    ParamChoice {
        value: POST_FADER_PRE_EQ,
        label: "Post fader pre EQ",
    },
];

const SLOPES: &[ParamChoice] = &[
    ParamChoice {
        value: 0.0,
        label: "12 dB/oct",
    },
    ParamChoice {
        value: 1.0,
        label: "24 dB/oct",
    },
    ParamChoice {
        value: 2.0,
        label: "36 dB/oct",
    },
];

const fn choices(id: &'static str, choices: &'static [ParamChoice]) -> ParamPresentation {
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

const fn ratio(id: &'static str) -> ParamPresentation {
    ParamPresentation {
        value_labels: &[ParamChoice {
            value: law::LIMIT_RATIO,
            label: "\u{221e}:1",
        }],
        limiter_value: Some(law::LIMIT_RATIO),
        ..choices(id, &[])
    }
}

const AUTOMIX_GROUPS: &[ParamChoice] = &[
    ParamChoice {
        value: -1.0,
        label: "Off",
    },
    ParamChoice {
        value: 0.0,
        label: "A",
    },
    ParamChoice {
        value: 1.0,
        label: "B",
    },
];

const AUX_TAPS: [&str; 10] = [
    "send1_tap", "send2_tap", "send3_tap", "send4_tap", "send5_tap",
    "send6_tap", "send7_tap", "send8_tap", "send9_tap", "send10_tap",
];
const EFFECT_TAPS: [&str; 4] = ["send11_tap", "send12_tap", "send13_tap", "send14_tap"];

fn presentation_list(taps_util: bool) -> &'static [ParamPresentation] {
    let mut rows = vec![
        ratio("comp_ratio"),
        ratio(crate::eq::DEESSER_RATIO),
    ];
    let taps = if taps_util { TAPS_UTIL } else { TAPS };
    rows.extend(AUX_TAPS.map(|id| choices(id, taps)));
    rows.extend(EFFECT_TAPS.map(|id| choices(id, TAPS)));
    rows.push(choices("hpf_slope", SLOPES));
    rows.push(choices(crate::eq::LPF_SLOPE, SLOPES));
    rows.push(choices("automix_group", AUTOMIX_GROUPS));
    leak_presentations(rows)
}

fn leak_presentations(rows: Vec<ParamPresentation>) -> &'static [ParamPresentation] {
    Box::leak(rows.into_boxed_slice())
}

pub fn presentations(facts: &ModelFacts) -> &'static [ParamPresentation] {
    static SMALL: OnceLock<&'static [ParamPresentation]> = OnceLock::new();
    static LARGE: OnceLock<&'static [ParamPresentation]> = OnceLock::new();
    if facts.postproc {
        LARGE.get_or_init(|| presentation_list(true))
    } else {
        SMALL.get_or_init(|| presentation_list(false))
    }
}

pub struct Destination {
    pub key: String,
    pub label: String,
    pub master_key: Option<String>,
    pub stereo: bool,
}

impl SoundcraftUiDriver {
    /// Where the send with this number, from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        let facts = self.model_facts();
        if (1..=facts.aux).contains(&send) {
            let guard = self.link.read().unwrap();
            let live = guard.as_ref();
            let link = live.and_then(|live| live.get(&format!("a.{}.stereoIndex", send - 1)));
            let matrix = live.is_some_and(|live| is_matrix(usize::from(send) - 1, &live.state()));
            return Some(Destination {
                key: strip_key("bus", send),
                label: format!("{} {send}", if matrix { "Matrix" } else { "Aux" }),
                master_key: None,
                stereo: matches!(link, Some(Value::Number(side)) if side >= 0.0),
            });
        }
        let effect = send.checked_sub(FIRST_EFFECT - 1)?;
        (1..=facts.fx).contains(&effect).then(|| Destination {
            key: strip_key("fx", effect),
            label: format!("FX {effect}"),
            master_key: Some(strip_key("fxret", effect)),
            stereo: false,
        })
    }
}
