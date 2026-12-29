//! Input equaliser and high-pass filter rows.

use crate::law;
use crate::params::{row, Codec, Row, Vx, Wire};
use crate::strips::Family;
use openfader_core::params::{ParamChoice, ParamPresentation};

const EQ_FAMILIES: &[Family] = &[Family::Ch, Family::St, Family::FxRet, Family::Grp];
const HPF_FAMILIES: &[Family] = &[Family::Ch, Family::St, Family::FxRet];

pub(crate) const GAIN_POINTS: &[(f32, f32)] = &[(0.0, -15.0), (64.0, 0.0), (127.0, 15.0)];
pub(crate) const GEQ_GAIN_POINTS: &[(f32, f32)] = &[(0.0, -12.0), (64.0, 0.0), (127.0, 12.0)];
pub(crate) const BAND1_TYPES: &[(u8, f32)] = &[(0x00, 2.0), (0x06, 1.0)];
pub(crate) const BAND4_TYPES: &[(u8, f32)] = &[(0x00, 2.0), (0x07, 4.0), (0x06, 4.0)];

const EQ1_TYPE_CHOICES: &[ParamChoice] = &[
    ParamChoice {
        value: 1.0,
        label: "Low shelf",
    },
    ParamChoice {
        value: 2.0,
        label: "Bell",
    },
];
const EQ4_TYPE_CHOICES: &[ParamChoice] = &[
    ParamChoice {
        value: 2.0,
        label: "Bell",
    },
    ParamChoice {
        value: 4.0,
        label: "High shelf",
    },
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

pub static PRESENTATIONS: &[ParamPresentation] = &[
    shapes("eq1_type", EQ1_TYPE_CHOICES),
    shapes("eq4_type", EQ4_TYPE_CHOICES),
];

const fn band_gain(id: &'static str, nrpn: u8) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: nrpn,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(GAIN_POINTS),
        EQ_FAMILIES,
    )
    .range(-15.0, 15.0)
}

const fn band_freq(id: &'static str, nrpn: u8) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: nrpn,
            vx: Vx::Fixed(0x07),
        },
        Codec::Log {
            min: 20.0,
            max: 20000.0,
        },
        EQ_FAMILIES,
    )
    .range(20.0, 20000.0)
}

const fn band_q(id: &'static str, nrpn: u8, edge: bool) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: nrpn,
            vx: Vx::Fixed(0x07),
        },
        Codec::Q { edge },
        EQ_FAMILIES,
    )
    .range(law::EQ_Q_MIN, law::EQ_Q_MAX)
}

pub static ROWS: &[Row] = &[
    row(
        "eq_on",
        Wire::Nrpn {
            id: 0x11,
            vx: Vx::Fixed(0x00),
        },
        Codec::Switch,
        EQ_FAMILIES,
    ),
    band_gain("eq1_gain", 0x01),
    band_freq("eq1_freq", 0x02),
    band_q("eq1_q", 0x03, true),
    row(
        "eq1_type",
        Wire::Nrpn {
            id: 0x04,
            vx: Vx::Fixed(0x07),
        },
        Codec::Choice(BAND1_TYPES),
        EQ_FAMILIES,
    ),
    band_gain("eq2_gain", 0x05),
    band_freq("eq2_freq", 0x06),
    band_q("eq2_q", 0x07, false),
    band_gain("eq3_gain", 0x09),
    band_freq("eq3_freq", 0x0A),
    band_q("eq3_q", 0x0B, false),
    band_gain("eq4_gain", 0x0D),
    band_freq("eq4_freq", 0x0E),
    band_q("eq4_q", 0x0F, true),
    row(
        "eq4_type",
        Wire::Nrpn {
            id: 0x10,
            vx: Vx::Fixed(0x07),
        },
        Codec::Choice(BAND4_TYPES),
        EQ_FAMILIES,
    ),
    row(
        "hpf_freq",
        Wire::Nrpn {
            id: 0x13,
            vx: Vx::Fixed(0x07),
        },
        Codec::Log {
            min: 20.0,
            max: 2000.0,
        },
        HPF_FAMILIES,
    )
    .range(20.0, 2000.0),
    row(
        "hpf_on",
        Wire::Nrpn {
            id: 0x14,
            vx: Vx::Fixed(0x00),
        },
        Codec::Switch,
        HPF_FAMILIES,
    ),
];
