//! Sends to the aux buses and the effects.
use crate::models::{ALL_MODELS, LARGE, SIX_AUXES};
use crate::params::{row, Codec, Row, PAN};
use crate::stereo::Reach;
use crate::strips::Family;
use crate::wire::Value;
use crate::{law, SoundcraftUiDriver};
use anyhow::{bail, ensure};
use openfader_core::params::{ParamChoice, ParamPresentation};
use openfader_core::{strip_key, ParamValue};

const TO_AUX: &[Family] = &[Family::Ch, Family::Line, Family::Player, Family::FxRet];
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

macro_rules! sends {
    ($to:literal, $from:expr, $taps:expr, $($send:literal $index:literal $models:expr;)*) => {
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
                .models($models & $taps)
                .range(PRE, POST),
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

macro_rules! auxes {
    ($make:ident ! ($($first:tt)*)) => {
        $make! { $($first)*
            1 0 ALL_MODELS; 2 1 ALL_MODELS; 3 2 ALL_MODELS; 4 3 ALL_MODELS;
            5 4 SIX_AUXES; 6 5 SIX_AUXES;
            7 6 LARGE; 8 7 LARGE; 9 8 LARGE; 10 9 LARGE;
        }
    };
}

pub static AUX: &[Row] = auxes!(sends!("aux.", TO_AUX, ALL_MODELS,));
pub static AUX_PAN: &[Row] = auxes!(pans!());
// The small models do not report where a send to an effect is taken.
pub static EFFECTS: &[Row] = sends! { "fx.", TO_EFFECTS, LARGE,
    11 0 ALL_MODELS; 12 1 ALL_MODELS; 13 2 ALL_MODELS; 14 3 ALL_MODELS;
};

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

const fn tap(id: &'static str) -> ParamPresentation {
    choices(id, TAPS)
}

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

pub static PRESENTATIONS: &[ParamPresentation] = &[
    ratio("comp_ratio"),
    ratio(crate::eq::DEESSER_RATIO),
    tap("send1_tap"),
    tap("send2_tap"),
    tap("send3_tap"),
    tap("send4_tap"),
    tap("send5_tap"),
    tap("send6_tap"),
    tap("send7_tap"),
    tap("send8_tap"),
    tap("send9_tap"),
    tap("send10_tap"),
    tap("send11_tap"),
    tap("send12_tap"),
    tap("send13_tap"),
    tap("send14_tap"),
    choices("hpf_slope", SLOPES),
    choices(crate::eq::LPF_SLOPE, SLOPES),
];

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
            let link = guard.as_ref();
            let link = link.and_then(|live| live.get(&format!("a.{}.stereoIndex", send - 1)));
            return Some(Destination {
                key: strip_key("bus", send),
                label: format!("Aux {send}"),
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
