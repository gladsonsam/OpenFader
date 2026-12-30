//! Input equaliser and filters of the DM7.

use crate::models::{self, ModelFacts};
use crate::params::{row, Address, Codec, Row, YPositions};
use crate::strips::Family;
use openfader_core::params::{
    ParamChoice, ParamDef, ParamDefault, ParamKind, ParamPresentation, ParamScope,
};
use openfader_core::StripKind;

const CH: &[Family] = &[Family::Ch];
const LPF_SCOPES: &[StripKind] = &[StripKind::In];

const fn band_freq(id: &'static str, band: u16) -> Row {
    row(id, Address::Tail("PEQ/Band/Freq"), Codec::Freq, CH)
        .models(models::DM7_MODELS)
        .y(YPositions::One(band))
        .range(20.0, 20000.0)
        .later()
}

const fn band_gain(id: &'static str, band: u16) -> Row {
    row(id, Address::Tail("PEQ/Band/Gain"), Codec::EqGain, CH)
        .models(models::DM7_MODELS)
        .y(YPositions::One(band))
        .range(-18.0, 18.0)
        .later()
}

const fn band_q(id: &'static str, band: u16) -> Row {
    row(id, Address::Tail("PEQ/Band/Q"), Codec::EqQ, CH)
        .models(models::DM7_MODELS)
        .y(YPositions::One(band))
        .range(0.1, 16.0)
        .later()
}

pub static ROWS: &[Row] = &[
    row("eq_on", Address::Tail("PEQ/On"), Codec::Switch, CH)
        .models(models::DM7_MODELS)
        .later(),
    band_freq("eq1_freq", 0),
    band_gain("eq1_gain", 0),
    band_q("eq1_q", 0),
    row(
        "eq1_type",
        Address::Tail("PEQ/LowShelving/On"),
        Codec::LowShelfType,
        CH,
    )
    .models(models::DM7_MODELS)
    .later(),
    band_freq("eq2_freq", 1),
    band_gain("eq2_gain", 1),
    band_q("eq2_q", 1),
    band_freq("eq3_freq", 2),
    band_gain("eq3_gain", 2),
    band_q("eq3_q", 2),
    band_freq("eq4_freq", 3),
    band_gain("eq4_gain", 3),
    band_q("eq4_q", 3),
    row(
        "eq4_type",
        Address::Tail("PEQ/HighShelving/On"),
        Codec::HighShelfType,
        CH,
    )
    .models(models::DM7_MODELS)
    .later(),
    row("hpf_on", Address::Tail("HPF/On"), Codec::Switch, CH)
        .models(models::DM7_MODELS)
        .later(),
    row("hpf_freq", Address::Tail("HPF/Freq"), Codec::HpfFreq, CH)
        .models(models::DM7_MODELS)
        .range(20.0, 2000.0)
        .later(),
    row("yamaha:lpf_on", Address::Tail("LPF/On"), Codec::Switch, CH)
        .models(models::DM7_MODELS)
        .later(),
    row(
        "yamaha:lpf_freq",
        Address::Tail("LPF/Freq"),
        Codec::Freq,
        CH,
    )
    .models(models::DM7_MODELS)
    .range(20.0, 20000.0)
    .later(),
];

static DM7_DEFS: &[ParamDef] = &[
    ParamDef {
        id: crate::params::SUB_ASSIGN,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: &[StripKind::In, StripKind::Bus],
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "Stereo B assign",
    },
    ParamDef {
        id: "yamaha:lpf_on",
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: LPF_SCOPES,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "low-pass on",
    },
    ParamDef {
        id: "yamaha:lpf_freq",
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes: LPF_SCOPES,
        min: 20.0,
        max: 20000.0,
        unit: "Hz",
        default: ParamDefault::Float(16000.0),
        label: "low-pass",
    },
];

static CLQL_DEFS: &[ParamDef] = &[
    ParamDef {
        id: "yamaha:lpf_on",
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: &[],
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label: "low-pass on",
    },
    ParamDef {
        id: "yamaha:lpf_freq",
        kind: ParamKind::Float,
        scope: ParamScope::Channel,
        scopes: &[],
        min: 20.0,
        max: 20480.0,
        unit: "Hz",
        default: ParamDefault::Float(16000.0),
        label: "low-pass",
    },
];

pub fn defs(facts: &ModelFacts) -> &'static [ParamDef] {
    if facts.model.bit() & models::DM7_MODELS != 0 {
        DM7_DEFS
    } else if facts.sysex_connection {
        CLQL_DEFS
    } else {
        &[]
    }
}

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

pub fn presentations(facts: &ModelFacts) -> &'static [ParamPresentation] {
    if facts.model.bit() & models::DM7_MODELS != 0 {
        PRESENTATIONS
    } else {
        &[]
    }
}
