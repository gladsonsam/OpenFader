//! Sends to the mixes, effects, the Sub and the matrices.

use crate::models::{self, ModelFacts};
use crate::params::{
    row, Address, Codec, ParamChoice, ParamDef, ParamPresentation, Row, YPositions,
    LEVEL_OFF_DB, TAP_POST, TAP_PRE,
};
use crate::strips::Family;
use crate::YamahaDriver;
use openfader_core::params::{ParamDefault, ParamKind, ParamScope};
use openfader_core::{strip_key, StripKind};

const SEND_SOURCES: &[Family] = &[Family::Ch, Family::St, Family::FxRet];
const FX_TF_SOURCES: &[Family] = &[Family::Ch, Family::St];
const MTRX_TF_SOURCES: &[Family] = &[Family::Bus, Family::Sub];
const MTRX_DM3_SOURCES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Bus,
];
const PAN_TF_FAMILY: &[Family] = &[Family::Ch];

macro_rules! level_on_tap {
    ($tail:literal, $families:expr, $models:expr, $($send:literal => $y:expr),+ $(,)?) => {
        &[
            $(
                row(
                    concat!("send", $send, "_level"),
                    Address::Tail(concat!($tail, "/Level")),
                    Codec::Level,
                    $families,
                )
                .models($models)
                .range(LEVEL_OFF_DB, crate::law::MAX_LEVEL_DB)
                .y($y)
                .later(),
                row(
                    concat!("send", $send, "_on"),
                    Address::Tail(concat!($tail, "/On")),
                    Codec::Switch,
                    $families,
                )
                .models($models)
                .y($y)
                .later(),
                row(
                    concat!("send", $send, "_tap"),
                    Address::Tail(concat!($tail, "/PrePost")),
                    Codec::Tap,
                    $families,
                )
                .models($models)
                .y($y)
                .later(),
            )+
        ]
    };
}

macro_rules! level_on {
    ($tail:literal, $families:expr, $models:expr, $($send:literal => $y:expr),+ $(,)?) => {
        &[
            $(
                row(
                    concat!("send", $send, "_level"),
                    Address::Tail(concat!($tail, "/Level")),
                    Codec::Level,
                    $families,
                )
                .models($models)
                .range(LEVEL_OFF_DB, crate::law::MAX_LEVEL_DB)
                .y($y)
                .later(),
                row(
                    concat!("send", $send, "_on"),
                    Address::Tail(concat!($tail, "/On")),
                    Codec::Switch,
                    $families,
                )
                .models($models)
                .y($y)
                .later(),
            )+
        ]
    };
}

macro_rules! pan {
    ($($send:literal => $y:expr),+ $(,)?) => {
        &[
            $(
                row(
                    concat!("send", $send, "_pan"),
                    Address::Tail("ToMix/Pan"),
                    Codec::Pan,
                    PAN_TF_FAMILY,
                )
                .models(models::TF_MODELS)
                .y($y)
                .later(),
            )+
        ]
    };
}

/// TF sends 1-14 to the 8 mono and 6 stereo mixes.
pub static TF_MIX: &[Row] = level_on_tap!(
    "ToMix",
    SEND_SOURCES,
    models::TF_MODELS,
    1 => YPositions::One(0),
    2 => YPositions::One(1),
    3 => YPositions::One(2),
    4 => YPositions::One(3),
    5 => YPositions::One(4),
    6 => YPositions::One(5),
    7 => YPositions::One(6),
    8 => YPositions::One(7),
    9 => YPositions::Pair(8, 9),
    10 => YPositions::Pair(10, 11),
    11 => YPositions::Pair(12, 13),
    12 => YPositions::Pair(14, 15),
    13 => YPositions::Pair(16, 17),
    14 => YPositions::Pair(18, 19),
);

/// Pan from a mono strip into a stereo TF mix is on the first Y side only.
pub static TF_MIX_PAN: &[Row] = pan! {
    9 => YPositions::One(8),
    10 => YPositions::One(10),
    11 => YPositions::One(12),
    12 => YPositions::One(14),
    13 => YPositions::One(16),
    14 => YPositions::One(18),
};

/// TF sends 15-16 to the effects.
pub static TF_FX: &[Row] = level_on_tap!(
    "ToFx",
    FX_TF_SOURCES,
    models::TF_MODELS,
    15 => YPositions::One(0),
    16 => YPositions::One(1),
);

/// TF send 17 to the Sub.
pub static TF_SUB: &[Row] = level_on!(
    "ToMono",
    SEND_SOURCES,
    models::TF_MODELS,
    17 => YPositions::One(0),
);

/// TF sends 18-21 from the mixes and the Sub to the matrices.
pub static TF_MTRX: &[Row] = level_on!(
    "ToMtrx",
    MTRX_TF_SOURCES,
    models::TF_MODELS,
    18 => YPositions::One(0),
    19 => YPositions::One(1),
    20 => YPositions::One(2),
    21 => YPositions::One(3),
);

/// DM3 sends 1-6 to the mixes.
pub static DM3_MIX: &[Row] = level_on_tap!(
    "ToMix",
    SEND_SOURCES,
    models::DM3,
    1 => YPositions::One(0),
    2 => YPositions::One(1),
    3 => YPositions::One(2),
    4 => YPositions::One(3),
    5 => YPositions::One(4),
    6 => YPositions::One(5),
);

/// DM3 sends 7-8 to the effects.
pub static DM3_FX: &[Row] = level_on_tap!(
    "ToFx",
    SEND_SOURCES,
    models::DM3,
    7 => YPositions::One(0),
    8 => YPositions::One(1),
);

/// DM3 sends 9-10 from the inputs, returns and mixes to the matrices.
pub static DM3_MTRX: &[Row] = level_on_tap!(
    "ToMtrx",
    MTRX_DM3_SOURCES,
    models::DM3,
    9 => YPositions::One(0),
    10 => YPositions::One(1),
);

const TAPS: &[ParamChoice] = &[
    ParamChoice {
        value: TAP_PRE,
        label: "Pre fader",
    },
    ParamChoice {
        value: TAP_POST,
        label: "Post fader",
    },
];

const fn tap(id: &'static str) -> ParamPresentation {
    ParamPresentation {
        id,
        when: None,
        choices: TAPS,
        value_labels: &[],
        limiter_value: None,
        hidden: false,
        curve: None,
    }
}

pub static PRESENTATIONS: &[ParamPresentation] = &[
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
    tap("send15_tap"),
    tap("send16_tap"),
];

const SUB_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Custom("st"),
    StripKind::Custom("fxret"),
];
const MTRX_SCOPES: &[StripKind] = &[StripKind::Bus, StripKind::Custom("sub")];

macro_rules! defs {
    ($($send:literal $scopes:expr),+ $(,)?) => {
        &[
            $(
                ParamDef {
                    id: concat!("send", $send, "_level"),
                    kind: ParamKind::Float,
                    scope: ParamScope::Channel,
                    scopes: $scopes,
                    min: LEVEL_OFF_DB,
                    max: crate::law::MAX_LEVEL_DB,
                    unit: "dB",
                    default: ParamDefault::Float(LEVEL_OFF_DB),
                    label: concat!("send", $send),
                },
                ParamDef {
                    id: concat!("send", $send, "_on"),
                    kind: ParamKind::Bool,
                    scope: ParamScope::Channel,
                    scopes: $scopes,
                    min: 0.0,
                    max: 0.0,
                    unit: "",
                    default: ParamDefault::Bool(true),
                    label: concat!("send", $send, " on"),
                },
            )+
        ]
    };
}

static DEFS: &[ParamDef] = defs!(
    17 SUB_SCOPES,
    18 MTRX_SCOPES,
    19 MTRX_SCOPES,
    20 MTRX_SCOPES,
    21 MTRX_SCOPES,
);

/// Definitions the shared catalogue does not carry (slots 17 to 21).
pub fn defs(facts: &ModelFacts) -> &'static [ParamDef] {
    if facts.model.bit() & models::TF_MODELS != 0 {
        DEFS
    } else {
        &[]
    }
}

pub struct Destination {
    pub key: String,
    pub label: String,
    pub master_key: Option<String>,
    pub stereo: bool,
}

impl YamahaDriver {
    /// Where the send with this number, from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        let facts = self.model_facts();
        if send == 0 {
            return None;
        }
        let mixes = facts.mono_mixes + facts.stereo_mixes;
        if send <= mixes {
            let label = if send <= facts.mono_mixes {
                format!("{} {send}", facts.mix_prefix)
            } else {
                let last = 2 * send - facts.mono_mixes;
                format!("{} {}-{last}", facts.mix_prefix, last - 1)
            };
            return Some(Destination {
                key: strip_key("bus", send),
                label,
                master_key: None,
                stereo: send > facts.mono_mixes,
            });
        }
        // A model without FX send master strips still has one effect send
        // for each stereo FX return pair.
        let effects = if facts.fx_sends > 0 {
            facts.fx_sends
        } else {
            facts.fx_returns / 2
        };
        let after_mixes = send - mixes;
        if after_mixes <= effects {
            return Some(Destination {
                key: strip_key("fx", after_mixes),
                label: format!("FX {after_mixes}"),
                master_key: (facts.fx_sends > 0)
                    .then(|| strip_key("fxsnd", after_mixes)),
                stereo: false,
            });
        }
        let after_fx = after_mixes - effects;
        if after_fx <= facts.mono {
            return Some(Destination {
                key: strip_key("sub", after_fx),
                label: "Sub".to_string(),
                master_key: None,
                stereo: false,
            });
        }
        let matrix = after_fx - facts.mono;
        (matrix <= facts.matrices).then(|| Destination {
            key: strip_key("mtx", matrix),
            label: format!("Matrix {matrix}"),
            master_key: None,
            stereo: false,
        })
    }
}
