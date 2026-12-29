//! Input and output parametric equaliser.
use crate::law;
use crate::params::{row, Codec, Model, ParamPresentation, Row, Tail};
use crate::strips::Family;
use openfader_core::params::ParamChoice;

const SIX_BANDS: &[Family] = &[Family::Sub, Family::Bus, Family::FxSnd, Family::Main];
const EQ_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Main,
];

macro_rules! band {
    ($b:literal, $families:expr, $type_codec:expr) => {
        &[
            row(
                concat!("eq", stringify!($b), "_gain"),
                Tail::Strip(concat!("eq/eqgain", stringify!($b))),
                Codec::EqGain,
                $families,
            )
            .model(Model::Eq)
            .range(-law::EQ_GAIN_MAX_DB, law::EQ_GAIN_MAX_DB),
            row(
                concat!("eq", stringify!($b), "_freq"),
                Tail::Strip(concat!("eq/eqfreq", stringify!($b))),
                Codec::EqFreq,
                $families,
            )
            .model(Model::Eq)
            .range(law::EQ_FREQ_MIN_HZ, law::EQ_FREQ_MAX_HZ),
            row(
                concat!("eq", stringify!($b), "_q"),
                Tail::Strip(concat!("eq/eqq", stringify!($b))),
                Codec::EqQ,
                $families,
            )
            .model(Model::Eq)
            .range(law::EQ_Q_MIN, law::EQ_Q_MAX),
            row(
                concat!("eq", stringify!($b), "_type"),
                Tail::Strip(concat!("eq/eqtype", stringify!($b))),
                $type_codec,
                $families,
            )
            .model(Model::Eq),
        ]
    };
}

pub static EQ_ON: &[Row] = &[row(
    "eq_on",
    Tail::Strip("eq/eqallon"),
    Codec::Switch,
    EQ_FAMILIES,
)];
pub static BAND1: &[Row] = band!(1, EQ_FAMILIES, Codec::EqType);
pub static BAND2: &[Row] = band!(2, EQ_FAMILIES, Codec::EqTypeBell);
pub static BAND3: &[Row] = band!(3, EQ_FAMILIES, Codec::EqTypeBell);
pub static BAND4: &[Row] = band!(4, EQ_FAMILIES, Codec::EqType);
pub static BAND5: &[Row] = band!(5, SIX_BANDS, Codec::EqTypeBell);
pub static BAND6: &[Row] = band!(6, SIX_BANDS, Codec::EqType);

const LOW_CHOICES: &[ParamChoice] = &[
    ParamChoice {
        value: 1.0,
        label: "Low shelf",
    },
    ParamChoice {
        value: 2.0,
        label: "Bell",
    },
];

const HIGH_CHOICES: &[ParamChoice] = &[
    ParamChoice {
        value: 2.0,
        label: "Bell",
    },
    ParamChoice {
        value: 4.0,
        label: "High shelf",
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
    choices("eq1_type", LOW_CHOICES),
    choices("eq4_type", HIGH_CHOICES),
    choices("eq6_type", HIGH_CHOICES),
];
