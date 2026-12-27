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
const CL_SEND_SOURCES: &[Family] = &[Family::Ch, Family::St];
const CLQL_MTRX_SOURCES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::Bus,
    Family::Sub,
    Family::Main,
];
const FX_TF_SOURCES: &[Family] = &[Family::Ch, Family::St];
const MTRX_TF_SOURCES: &[Family] = &[Family::Bus, Family::Sub, Family::Main];
const MTRX_DM3_SOURCES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Bus,
    Family::Main,
];
const DM7_MIX_SOURCES: &[Family] = &[Family::Ch];
const DM7_MTRX_SOURCES: &[Family] = &[Family::Ch, Family::Bus, Family::Sub, Family::Main];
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

/// DM7 sends 1-48 to the mixes.
pub static DM7_MIX: &[Row] = level_on_tap!(
    "ToMix",
    DM7_MIX_SOURCES,
    models::DM7_MODELS,
    1 => YPositions::One(0),
    2 => YPositions::One(1),
    3 => YPositions::One(2),
    4 => YPositions::One(3),
    5 => YPositions::One(4),
    6 => YPositions::One(5),
    7 => YPositions::One(6),
    8 => YPositions::One(7),
    9 => YPositions::One(8),
    10 => YPositions::One(9),
    11 => YPositions::One(10),
    12 => YPositions::One(11),
    13 => YPositions::One(12),
    14 => YPositions::One(13),
    15 => YPositions::One(14),
    16 => YPositions::One(15),
    17 => YPositions::One(16),
    18 => YPositions::One(17),
    19 => YPositions::One(18),
    20 => YPositions::One(19),
    21 => YPositions::One(20),
    22 => YPositions::One(21),
    23 => YPositions::One(22),
    24 => YPositions::One(23),
    25 => YPositions::One(24),
    26 => YPositions::One(25),
    27 => YPositions::One(26),
    28 => YPositions::One(27),
    29 => YPositions::One(28),
    30 => YPositions::One(29),
    31 => YPositions::One(30),
    32 => YPositions::One(31),
    33 => YPositions::One(32),
    34 => YPositions::One(33),
    35 => YPositions::One(34),
    36 => YPositions::One(35),
    37 => YPositions::One(36),
    38 => YPositions::One(37),
    39 => YPositions::One(38),
    40 => YPositions::One(39),
    41 => YPositions::One(40),
    42 => YPositions::One(41),
    43 => YPositions::One(42),
    44 => YPositions::One(43),
    45 => YPositions::One(44),
    46 => YPositions::One(45),
    47 => YPositions::One(46),
    48 => YPositions::One(47),
);

/// DM7 sends 49-60 from the inputs, mixes and Stereo B to the matrices.
pub static DM7_MTRX: &[Row] = level_on_tap!(
    "ToMtrx",
    DM7_MTRX_SOURCES,
    models::DM7_MODELS,
    49 => YPositions::One(0),
    50 => YPositions::One(1),
    51 => YPositions::One(2),
    52 => YPositions::One(3),
    53 => YPositions::One(4),
    54 => YPositions::One(5),
    55 => YPositions::One(6),
    56 => YPositions::One(7),
    57 => YPositions::One(8),
    58 => YPositions::One(9),
    59 => YPositions::One(10),
    60 => YPositions::One(11),
);

/// CL and QL sends 1-16 to the mixes.
pub static CLQL_MIX: &[Row] = level_on_tap!(
    "ToMix",
    CL_SEND_SOURCES,
    models::CLQL_MODELS,
    1 => YPositions::One(0),
    2 => YPositions::One(1),
    3 => YPositions::One(2),
    4 => YPositions::One(3),
    5 => YPositions::One(4),
    6 => YPositions::One(5),
    7 => YPositions::One(6),
    8 => YPositions::One(7),
    9 => YPositions::One(8),
    10 => YPositions::One(9),
    11 => YPositions::One(10),
    12 => YPositions::One(11),
    13 => YPositions::One(12),
    14 => YPositions::One(13),
    15 => YPositions::One(14),
    16 => YPositions::One(15),
);

/// CL sends 17-24 to the mixes.
pub static CL_MIX: &[Row] = level_on_tap!(
    "ToMix",
    CL_SEND_SOURCES,
    models::CL_MODELS,
    17 => YPositions::One(16),
    18 => YPositions::One(17),
    19 => YPositions::One(18),
    20 => YPositions::One(19),
    21 => YPositions::One(20),
    22 => YPositions::One(21),
    23 => YPositions::One(22),
    24 => YPositions::One(23),
);

/// CL sends 25-32 and QL sends 17-24 from the inputs, mixes and Mono to the
/// matrices.
pub static CL_MTRX: &[Row] = level_on_tap!(
    "ToMtrx",
    CLQL_MTRX_SOURCES,
    models::CL_MODELS,
    25 => YPositions::One(0),
    26 => YPositions::One(1),
    27 => YPositions::One(2),
    28 => YPositions::One(3),
    29 => YPositions::One(4),
    30 => YPositions::One(5),
    31 => YPositions::One(6),
    32 => YPositions::One(7),
);

pub static QL_MTRX: &[Row] = level_on_tap!(
    "ToMtrx",
    CLQL_MTRX_SOURCES,
    models::QL_MODELS,
    17 => YPositions::One(0),
    18 => YPositions::One(1),
    19 => YPositions::One(2),
    20 => YPositions::One(3),
    21 => YPositions::One(4),
    22 => YPositions::One(5),
    23 => YPositions::One(6),
    24 => YPositions::One(7),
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

static CL_EXTRA_PRESENTATIONS: &[ParamPresentation] = &[
    tap("send17_tap"),
    tap("send18_tap"),
    tap("send19_tap"),
    tap("send20_tap"),
    tap("send21_tap"),
    tap("send22_tap"),
    tap("send23_tap"),
    tap("send24_tap"),
    tap("send25_tap"),
    tap("send26_tap"),
    tap("send27_tap"),
    tap("send28_tap"),
    tap("send29_tap"),
    tap("send30_tap"),
    tap("send31_tap"),
    tap("send32_tap"),
];

static QL_EXTRA_PRESENTATIONS: &[ParamPresentation] = &[
    tap("send17_tap"),
    tap("send18_tap"),
    tap("send19_tap"),
    tap("send20_tap"),
    tap("send21_tap"),
    tap("send22_tap"),
    tap("send23_tap"),
    tap("send24_tap"),
];

macro_rules! taps {
    ($($send:literal),+ $(,)?) => {
        &[$(tap(concat!("send", $send, "_tap"))),+]
    };
}

static DM7_EXTRA_PRESENTATIONS: &[ParamPresentation] = taps!(
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34,
    35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52,
    53, 54, 55, 56, 57, 58, 59, 60,
);

pub fn extra_presentations(facts: &ModelFacts) -> &'static [ParamPresentation] {
    let bit = facts.model.bit();
    if bit & models::CL_MODELS != 0 {
        CL_EXTRA_PRESENTATIONS
    } else if bit & models::QL_MODELS != 0 {
        QL_EXTRA_PRESENTATIONS
    } else if bit & models::DM7_MODELS != 0 {
        DM7_EXTRA_PRESENTATIONS
    } else {
        &[]
    }
}

const SUB_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Custom("st"),
    StripKind::Custom("fxret"),
];
const MTRX_SCOPES: &[StripKind] = &[
    StripKind::Bus,
    StripKind::Custom("sub"),
    StripKind::Main,
];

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

const CL_MIX_SCOPES: &[StripKind] = &[StripKind::In, StripKind::Custom("st")];
const CL_MTRX_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Custom("st"),
    StripKind::Bus,
    StripKind::Custom("sub"),
    StripKind::Main,
];

macro_rules! defs_tap {
    ($scopes:expr; $($send:literal),+ $(,)?) => {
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
                ParamDef {
                    id: concat!("send", $send, "_tap"),
                    kind: ParamKind::Enum,
                    scope: ParamScope::Channel,
                    scopes: $scopes,
                    min: 0.0,
                    max: 5.0,
                    unit: "",
                    default: ParamDefault::Float(1.0),
                    label: concat!("send", $send, " tap"),
                },
            )+
        ]
    };
}

static CL_MIX_DEFS: &[ParamDef] = defs_tap!(
    CL_MIX_SCOPES;
    17, 18, 19, 20, 21, 22, 23, 24,
);

static CL_MTRX_DEFS: &[ParamDef] = defs_tap!(
    CL_MTRX_SCOPES;
    25, 26, 27, 28, 29, 30, 31, 32,
);

static QL_MTRX_DEFS: &[ParamDef] = defs_tap!(
    CL_MTRX_SCOPES;
    17, 18, 19, 20, 21, 22, 23, 24,
);

const DM7_MIX_SCOPES: &[StripKind] = &[StripKind::In];
const DM7_MTRX_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Bus,
    StripKind::Custom("sub"),
    StripKind::Main,
];

static DM7_MIX_DEFS: &[ParamDef] = defs_tap!(
    DM7_MIX_SCOPES;
    17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34,
    35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48,
);

static DM7_MTRX_DEFS: &[ParamDef] = defs_tap!(
    DM7_MTRX_SCOPES;
    49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60,
);

/// Definitions the shared catalogue does not carry.
pub fn defs(facts: &ModelFacts) -> &'static [ParamDef] {
    use std::sync::OnceLock;
    static CL_DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
    static QL_DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
    static DM7_DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
    let bit = facts.model.bit();
    if bit & models::TF_MODELS != 0 {
        DEFS
    } else if bit & models::CL_MODELS != 0 {
        CL_DEFS
            .get_or_init(|| {
                let mut defs = CL_MIX_DEFS.to_vec();
                defs.extend_from_slice(CL_MTRX_DEFS);
                defs
            })
            .as_slice()
    } else if bit & models::QL_MODELS != 0 {
        QL_DEFS
            .get_or_init(|| QL_MTRX_DEFS.to_vec())
            .as_slice()
    } else if bit & models::DM7_MODELS != 0 {
        DM7_DEFS
            .get_or_init(|| {
                let mut defs = DM7_MIX_DEFS.to_vec();
                defs.extend_from_slice(DM7_MTRX_DEFS);
                defs
            })
            .as_slice()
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
        let after_mono = if facts.mono_send {
            if after_fx <= facts.mono {
                return Some(Destination {
                    key: strip_key("sub", after_fx),
                    label: facts.mono_label.to_string(),
                    master_key: None,
                    stereo: false,
                });
            }
            after_fx - facts.mono
        } else {
            after_fx
        };
        (after_mono <= facts.matrices).then(|| Destination {
            key: strip_key("mtx", after_mono),
            label: format!("Matrix {after_mono}"),
            master_key: None,
            stereo: false,
        })
    }
}
