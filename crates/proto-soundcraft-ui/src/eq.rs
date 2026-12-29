//! Input equaliser, filters and de-esser.
use crate::models::LARGE;
use crate::params::{row, Codec, ParamDef, Row};
use crate::strips::Family;
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_INPUT};

const EQ: &[Family] = &[
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Sub,
];
const INPUTS: &[Family] = &[Family::Ch];

const GAIN: Codec = Codec::LinearRange {
    min: -20.0,
    max: 20.0,
};
const Q: Codec = Codec::LogRange {
    min: 0.05,
    max: 15.0,
};
const FREQUENCY: Codec = Codec::Frequency {
    min: 20.0,
    max: 22050.0,
};

const fn gain(id: &'static str, suffix: &'static str) -> Row {
    row(id, suffix, GAIN, EQ).range(-20.0, 20.0)
}

const fn frequency(id: &'static str, suffix: &'static str) -> Row {
    row(id, suffix, FREQUENCY, EQ).range(20.0, 22050.0)
}

const fn q(id: &'static str, suffix: &'static str) -> Row {
    row(id, suffix, Q, EQ).range(0.05, 15.0)
}

const fn number(
    id: &'static str,
    label: &'static str,
    (min, max): (f32, f32),
    unit: &'static str,
    default: f32,
) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes: SCOPES_INPUT,
        min,
        max,
        unit,
        default: ParamDefault::Float(default),
        label,
    }
}

const LPF_FREQ: &str = "soundcraft-ui:lpf_freq";
pub(crate) const LPF_SLOPE: &str = "soundcraft-ui:lpf_slope";
const DEESSER_ON: &str = "soundcraft-ui:deesser_on";
const DEESSER_FREQ: &str = "soundcraft-ui:deesser_freq";
const DEESSER_THR: &str = "soundcraft-ui:deesser_thr";
pub(crate) const DEESSER_RATIO: &str = "soundcraft-ui:deesser_ratio";

pub static ROWS: &[Row] = &[
    row("eq_on", "eq.bypass", Codec::InvertedSwitch, EQ),
    gain("eq1_gain", "eq.b1.gain"),
    frequency("eq1_freq", "eq.b1.freq"),
    q("eq1_q", "eq.b1.q"),
    gain("eq2_gain", "eq.b2.gain"),
    frequency("eq2_freq", "eq.b2.freq"),
    q("eq2_q", "eq.b2.q"),
    gain("eq3_gain", "eq.b3.gain"),
    frequency("eq3_freq", "eq.b3.freq"),
    q("eq3_q", "eq.b3.q"),
    gain("eq4_gain", "eq.b4.gain"),
    frequency("eq4_freq", "eq.b4.freq"),
    q("eq4_q", "eq.b4.q"),
    // 20 Hz is off.
    row(
        "hpf_freq",
        "eq.hpf.freq",
        Codec::Frequency {
            min: 20.0,
            max: 1000.0,
        },
        EQ,
    )
    .range(20.0, 1000.0),
    row("hpf_slope", "eq.hpf.slope", Codec::Step { max: 2 }, EQ).models(LARGE),
    // 22050 Hz is off.
    row(
        LPF_FREQ,
        "eq.lpf.freq",
        Codec::Frequency {
            min: 1000.0,
            max: 22050.0,
        },
        INPUTS,
    )
    .models(LARGE)
    .def(number(
        LPF_FREQ,
        "low-pass",
        (1000.0, 22050.0),
        "Hz",
        22050.0,
    )),
    row(LPF_SLOPE, "eq.lpf.slope", Codec::Step { max: 2 }, INPUTS)
        .models(LARGE)
        .def(ParamDef {
            kind: ParamKind::Enum,
            ..number(LPF_SLOPE, "low-pass slope", (0.0, 2.0), "", 0.0)
        }),
    row(DEESSER_ON, "deesser.enabled", Codec::Switch, INPUTS).def(ParamDef {
        kind: ParamKind::Bool,
        default: ParamDefault::Bool(false),
        ..number(DEESSER_ON, "de-esser", (0.0, 0.0), "", 0.0)
    }),
    row(
        DEESSER_FREQ,
        "deesser.freq",
        Codec::LogRange {
            min: 2000.0,
            max: 15000.0,
        },
        INPUTS,
    )
    .def(number(
        DEESSER_FREQ,
        "de-esser freq",
        (2000.0, 15000.0),
        "Hz",
        9500.0,
    )),
    row(
        DEESSER_THR,
        "deesser.threshold",
        Codec::LinearRange {
            min: -90.0,
            max: 6.0,
        },
        INPUTS,
    )
    .def(number(
        DEESSER_THR,
        "de-esser threshold",
        (-90.0, 6.0),
        "dB",
        -45.0,
    )),
    row(DEESSER_RATIO, "deesser.ratio", Codec::Ratio, INPUTS).def(number(
        DEESSER_RATIO,
        "de-esser ratio",
        (1.0, crate::law::LIMIT_RATIO),
        "",
        2.5,
    )),
];
