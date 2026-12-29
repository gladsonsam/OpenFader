//! Gate, compressor and limiter of the strips and buses.
use crate::law;
use crate::params::{row, Codec, Model, ParamDef, ParamPresentation, Row, Tail};
use crate::strips::Family;
use openfader_core::params::{ParamChoice, ParamDefault, ParamKind, ParamScope, SCOPES_DYN};

const GATE_FAMILIES: &[Family] = &[Family::Ch];
const DYN_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Main,
];

pub const LIMITER_ON: &str = "studiolive:limiter_on";
pub const LIMITER_THR: &str = "studiolive:limiter_thr";

const fn limiter_def(
    id: &'static str,
    label: &'static str,
    kind: ParamKind,
    min: f32,
    max: f32,
) -> ParamDef {
    let unit = match kind {
        ParamKind::Bool => "",
        _ => "dB",
    };
    let default = match kind {
        ParamKind::Bool => ParamDefault::Bool(false),
        _ => ParamDefault::Float(-28.0),
    };
    ParamDef {
        id,
        kind,
        scope: ParamScope::Channel,
        scopes: SCOPES_DYN,
        min,
        max,
        unit,
        default,
        label,
    }
}

const LIMITER_ON_DEF: ParamDef = limiter_def(LIMITER_ON, "Limiter on", ParamKind::Bool, 0.0, 0.0);
const LIMITER_THR_DEF: ParamDef = limiter_def(
    LIMITER_THR,
    "Limiter threshold",
    ParamKind::Float,
    -28.0,
    0.0,
);

pub static ROWS: &[Row] = &[
    row(
        "gate_on",
        Tail::Strip("gate/on"),
        Codec::Switch,
        GATE_FAMILIES,
    ),
    row(
        "gate_thr",
        Tail::Strip("gate/threshold"),
        Codec::GateThreshold,
        GATE_FAMILIES,
    )
    .range(-84.0, 0.0),
    row(
        "gate_range",
        Tail::Strip("gate/range"),
        Codec::GateRange,
        GATE_FAMILIES,
    )
    .range(0.0, 84.0),
    row(
        "gate_att",
        Tail::Strip("gate/attack"),
        Codec::GateAttack,
        GATE_FAMILIES,
    )
    .range(0.02, 500.0),
    row(
        "gate_rel",
        Tail::Strip("gate/release"),
        Codec::GateRelease,
        GATE_FAMILIES,
    )
    .range(50.0, 2000.0),
    row(
        "gate_filter_freq",
        Tail::Strip("gate/keyfilter"),
        Codec::KeyFilter,
        GATE_FAMILIES,
    )
    .range(0.0, 16_000.0),
    row(
        "comp_on",
        Tail::Strip("comp/on"),
        Codec::Switch,
        DYN_FAMILIES,
    ),
    row(
        "comp_thr",
        Tail::Strip("comp/threshold"),
        Codec::CompThreshold,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(-56.0, 0.0),
    row(
        "comp_makeup",
        Tail::Strip("comp/gain"),
        Codec::CompMakeup,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(0.0, 28.0),
    row(
        "comp_ratio",
        Tail::Strip("comp/ratio"),
        Codec::CompRatio,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(1.0, law::LIMIT_RATIO),
    row(
        "comp_att",
        Tail::Strip("comp/attack"),
        Codec::CompAttack,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(0.2, 150.0),
    row(
        "comp_rel",
        Tail::Strip("comp/release"),
        Codec::CompRelease,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(2.5, 900.0),
    row(
        "comp_knee",
        Tail::Strip("comp/softknee"),
        Codec::SoftKnee,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(0.0, 1.0),
    row(
        "comp_auto",
        Tail::Strip("comp/automode"),
        Codec::Switch,
        DYN_FAMILIES,
    )
    .model(Model::Comp),
    row(
        "comp_filter_freq",
        Tail::Strip("comp/keyfilter"),
        Codec::KeyFilter,
        DYN_FAMILIES,
    )
    .model(Model::Comp)
    .range(0.0, 16_000.0),
    row(
        LIMITER_ON,
        Tail::Strip("limit/limiteron"),
        Codec::Switch,
        DYN_FAMILIES,
    )
    .def(LIMITER_ON_DEF),
    row(
        LIMITER_THR,
        Tail::Strip("limit/threshold"),
        Codec::LimiterThreshold,
        DYN_FAMILIES,
    )
    .range(-28.0, 0.0)
    .def(LIMITER_THR_DEF),
];

const RATIO_LABELS: &[ParamChoice] = &[ParamChoice {
    value: law::LIMIT_RATIO,
    label: "\u{221e}:1",
}];

const KNEE_CHOICES: &[ParamChoice] = &[
    ParamChoice {
        value: 0.0,
        label: "Hard",
    },
    ParamChoice {
        value: 1.0,
        label: "Soft",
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

pub static PRESENTATIONS: &[ParamPresentation] = &[
    ParamPresentation {
        value_labels: RATIO_LABELS,
        limiter_value: Some(law::LIMIT_RATIO),
        ..choices("comp_ratio", &[])
    },
    choices("comp_knee", KNEE_CHOICES),
];
