//! Gate and compressor rows.

use crate::law;
use crate::params::{row, Codec, ParamDef, Row, Vx, Wire};
use crate::strips::Family;
use openfader_core::params::{
    ParamChoice, ParamDefault, ParamKind, ParamPresentation, ParamScope, SCOPES_DYN,
};

const GATE_FAMILIES: &[Family] = &[Family::Ch, Family::St];
const COMP_FAMILIES: &[Family] = &[Family::Ch, Family::St, Family::Grp];

pub const COMP_TYPE: &str = "qu:comp_type";
pub const COMP_SOFT_KNEE: &str = "qu:comp_soft_knee";

const GATE_THR_POINTS: &[(f32, f32)] = &[(0.0, -72.0), (127.0, 18.0)];
const GATE_DEPTH_POINTS: &[(f32, f32)] = &[(0.0, 0.0), (127.0, 60.0)];
pub(crate) const COMP_THR_POINTS: &[(f32, f32)] = &[(0.0, -46.0), (127.0, 18.0)];
pub(crate) const COMP_GAIN_POINTS: &[(f32, f32)] = &[(0.0, 0.0), (127.0, 18.0)];
pub(crate) const COMP_TYPES: &[(u8, f32)] = &[
    (0, 0.0),
    (1, 1.0),
    (2, 2.0),
    (3, 3.0),
];

const COMP_RATIO_LABELS: &[ParamChoice] = &[ParamChoice {
    value: law::LIMIT_RATIO,
    label: "\u{221e}:1",
}];

pub(crate) const COMP_TYPE_NAMES: [&str; 4] = [
    "Manual Peak",
    "Manual RMS",
    "Auto Slow Opto",
    "Auto Punchbag",
];

const fn type_label(index: usize) -> ParamChoice {
    ParamChoice {
        value: index as f32,
        label: COMP_TYPE_NAMES[index],
    }
}

const COMP_TYPE_LABELS: &[ParamChoice] =
    &[type_label(0), type_label(1), type_label(2), type_label(3)];

pub static PRESENTATIONS: &[ParamPresentation] = &[
    ParamPresentation {
        id: COMP_TYPE,
        when: None,
        choices: COMP_TYPE_LABELS,
        value_labels: &[],
        limiter_value: None,
        hidden: false,
        curve: None,
    },
    ParamPresentation {
        id: "comp_ratio",
        when: None,
        choices: &[],
        value_labels: COMP_RATIO_LABELS,
        limiter_value: Some(law::LIMIT_RATIO),
        hidden: false,
        curve: None,
    },
];

const fn gate_time(id: &'static str, nrpn: u8, min: f32, max: f32) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: nrpn,
            vx: Vx::Fixed(0x07),
        },
        Codec::Log { min, max },
        GATE_FAMILIES,
    )
    .range(min, max)
}

const fn comp_time(id: &'static str, nrpn: u8, min: f32, max: f32) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: nrpn,
            vx: Vx::Fixed(0x07),
        },
        Codec::Log { min, max },
        COMP_FAMILIES,
    )
    .range(min, max)
}

pub static ROWS: &[Row] = &[
    row(
        "gate_on",
        Wire::Nrpn {
            id: 0x46,
            vx: Vx::Fixed(0x00),
        },
        Codec::Switch,
        GATE_FAMILIES,
    ),
    row(
        "gate_thr",
        Wire::Nrpn {
            id: 0x44,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(GATE_THR_POINTS),
        GATE_FAMILIES,
    )
    .range(-72.0, 18.0),
    row(
        "gate_range",
        Wire::Nrpn {
            id: 0x45,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(GATE_DEPTH_POINTS),
        GATE_FAMILIES,
    )
    .range(0.0, 60.0),
    gate_time("gate_att", 0x41, 0.05, 300.0),
    gate_time("gate_rel", 0x42, 10.0, 1000.0),
    gate_time("gate_hold", 0x43, 10.0, 5000.0),
    row(
        "comp_on",
        Wire::Nrpn {
            id: 0x68,
            vx: Vx::Fixed(0x00),
        },
        Codec::Switch,
        COMP_FAMILIES,
    ),
    row(
        COMP_TYPE,
        Wire::Nrpn {
            id: 0x61,
            vx: Vx::Fixed(0x07),
        },
        Codec::Choice(COMP_TYPES),
        COMP_FAMILIES,
    )
    .range(0.0, 3.0)
    .def(ParamDef {
        id: COMP_TYPE,
        kind: ParamKind::Enum,
        scope: ParamScope::Channel,
        scopes: SCOPES_DYN,
        min: 0.0,
        max: 3.0,
        unit: "",
        default: ParamDefault::Float(0.0),
        label: "comp type",
    }),
    comp_time("comp_att", 0x62, 0.3, 300.0),
    comp_time("comp_rel", 0x63, 100.0, 2000.0),
    row(
        COMP_SOFT_KNEE,
        Wire::Nrpn {
            id: 0x64,
            vx: Vx::Fixed(0x07),
        },
        Codec::Switch,
        COMP_FAMILIES,
    )
    .def(ParamDef {
        id: COMP_SOFT_KNEE,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: SCOPES_DYN,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "soft knee",
    }),
    row(
        "comp_ratio",
        Wire::Nrpn {
            id: 0x65,
            vx: Vx::Fixed(0x07),
        },
        Codec::Ratio,
        COMP_FAMILIES,
    )
    .range(1.0, law::LIMIT_RATIO),
    row(
        "comp_thr",
        Wire::Nrpn {
            id: 0x66,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(COMP_THR_POINTS),
        COMP_FAMILIES,
    )
    .range(-46.0, 18.0),
    row(
        "comp_makeup",
        Wire::Nrpn {
            id: 0x67,
            vx: Vx::Fixed(0x07),
        },
        Codec::Points(COMP_GAIN_POINTS),
        COMP_FAMILIES,
    )
    .range(0.0, 18.0),
];
