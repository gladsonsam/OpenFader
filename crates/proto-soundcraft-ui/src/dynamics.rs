//! Gate and compressor.
use crate::models::LARGE;
use crate::params::{row, Codec, ParamDef, Row};
use crate::strips::Family;
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_DYN};

const DYNAMICS: &[Family] = &[
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
];

const THRESHOLD: Codec = Codec::LinearRange {
    min: -90.0,
    max: 6.0,
};

const fn time(id: &'static str, suffix: &'static str, min: f32, max: f32) -> Row {
    row(id, suffix, Codec::Time { min, max }, DYNAMICS).range(min, max)
}

const SOFT_KNEE: &str = "soundcraft-ui:comp_soft_knee";

pub static ROWS: &[Row] = &[
    // The small models have only the threshold of the gate.
    row("gate_thr", "gate.thresh", THRESHOLD, DYNAMICS).range(-90.0, 6.0),
    row("gate_on", "gate.bypass", Codec::InvertedSwitch, DYNAMICS)
        .companion("gate.enabled", true)
        .models(LARGE),
    // The mixer stores the depth, from -60 to 0 dB.
    row(
        "gate_range",
        "gate.depth",
        Codec::LinearRange {
            min: 60.0,
            max: 0.0,
        },
        DYNAMICS,
    )
    .models(LARGE)
    .range(0.0, 60.0),
    time("gate_att", "gate.attack", 1.0, 400.0).models(LARGE),
    time("gate_hold", "gate.hold", 1.0, 2000.0).models(LARGE),
    time("gate_rel", "gate.release", 5.0, 2000.0).models(LARGE),
    row("comp_on", "dyn.bypass", Codec::InvertedSwitch, DYNAMICS),
    row("comp_thr", "dyn.threshold", THRESHOLD, DYNAMICS).range(-90.0, 6.0),
    // The highest ratio is a limiter.
    row("comp_ratio", "dyn.ratio", Codec::Ratio, DYNAMICS).range(1.0, crate::law::LIMIT_RATIO),
    time("comp_att", "dyn.attack", 1.0, 400.0),
    time("comp_rel", "dyn.release", 10.0, 2000.0),
    row(
        "comp_makeup",
        "dyn.outgain",
        Codec::LinearRange {
            min: -24.0,
            max: 48.0,
        },
        DYNAMICS,
    )
    .range(-24.0, 48.0),
    row(SOFT_KNEE, "dyn.softknee", Codec::Switch, DYNAMICS).def(ParamDef {
        id: SOFT_KNEE,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: SCOPES_DYN,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "soft knee",
    }),
];
