//! Model selectors and conditional standard-plugin controls. Reference manual
//! pp. 42–56. Alternative plugins retain their identity; standard parameters
//! are hidden unless that model is positively selected.
use crate::mapping::{
    COMP_LOADED, COMP_MODELS, EQ_MODELS, GATE_LOADED, GATE_MODELS, HIGH_TYPES, LOW_TYPES,
};
use openfader_core::{params::*, StripKind};
use std::sync::OnceLock;

pub const INPUTS: &[StripKind] = &[StripKind::In, StripKind::Ret];
pub const DSP: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::Main,
    StripKind::Mtx,
];
const ICON: &[StripKind] = &[
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::Main,
    StripKind::Mtx,
    StripKind::Dca,
];
pub const COMP: &[StripKind] = &[
    StripKind::In,
    StripKind::Bus,
    StripKind::Main,
    StripKind::Mtx,
];
pub const SENDS: &[StripKind] = &[StripKind::In, StripKind::Ret, StripKind::Bus];

pub(crate) const fn choice(value: f32, label: &'static str) -> ParamChoice {
    ParamChoice { value, label }
}

/// Channel-scoped switch defaulting to off.
pub(crate) const fn bool_def(
    id: &'static str,
    label: &'static str,
    scopes: &'static [StripKind],
) -> ParamDef {
    ParamDef {
        id,
        label,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes,
        min: 0.,
        max: 1.,
        unit: "",
        default: ParamDefault::Bool(false),
    }
}

/// Channel-scoped native selector `0..=max`, defaulting to 0.
const fn enum_def(
    id: &'static str,
    label: &'static str,
    scopes: &'static [StripKind],
    max: f32,
) -> ParamDef {
    ParamDef {
        id,
        label,
        kind: ParamKind::Enum,
        scope: ParamScope::Channel,
        scopes,
        min: 0.,
        max,
        unit: "",
        default: ParamDefault::Float(0.),
    }
}

pub fn defs() -> &'static [ParamDef] {
    static DEFS: OnceLock<Vec<ParamDef>> = OnceLock::new();
    DEFS.get_or_init(|| {
        let mut defs = vec![
            enum_def("wing:send_tap", "Pre tap source", SCOPES_INPUT, 7.),
            bool_def("solo", "Solo", SCOPES_ALL),
            enum_def("source_select", "Main/alternate input", INPUTS, 1.),
            enum_def("source_a", "Main input source", INPUTS, 16064.),
            enum_def("source_b", "Alternate input source", INPUTS, 16064.),
            enum_def("eq_mode", "EQ model", DSP, 7.),
        ];
        for (id, label, kind, max) in [
            ("delay_on", "Delay", ParamKind::Bool, 1.),
            ("wing:delay_unit", "Delay unit", ParamKind::Enum, 3.),
            ("wing:delay_value", "Unit-tagged delay", ParamKind::Text, 0.),
            ("wing:delay_state", "Live delay state", ParamKind::Text, 0.),
        ] {
            defs.push(ParamDef {
                id,
                label,
                kind,
                scope: ParamScope::Channel,
                scopes: DSP,
                min: 0.,
                max,
                unit: "",
                default: if kind == ParamKind::Bool {
                    ParamDefault::Bool(false)
                } else if kind == ParamKind::Text {
                    ParamDefault::Text("")
                } else {
                    ParamDefault::Float(0.)
                },
            });
        }
        for (id, label) in [
            ("_mg1", "Mute group 1"),
            ("_mg2", "Mute group 2"),
            ("_mg3", "Mute group 3"),
            ("_mg4", "Mute group 4"),
            ("_mg5", "Mute group 5"),
            ("_mg6", "Mute group 6"),
            ("_mg7", "Mute group 7"),
            ("_mg8", "Mute group 8"),
        ] {
            defs.push(bool_def(id, label, DSP));
        }
        defs.push(ParamDef {
            id: "wing:eq_bands",
            label: "EQ band count",
            kind: ParamKind::Enum,
            scope: ParamScope::Channel,
            scopes: DSP,
            min: 6.,
            max: 8.,
            unit: "",
            default: ParamDefault::Float(6.),
        });
        defs.push(ParamDef {
            id: "wing:eq_types",
            label: "EQ type count",
            kind: ParamKind::Enum,
            scope: ParamScope::Channel,
            scopes: DSP,
            min: 2.,
            max: 13.,
            unit: "",
            default: ParamDefault::Float(2.),
        });
        for (id, label, scopes) in [
            (GATE_LOADED, "Gate model", SCOPES_INPUT),
            (COMP_LOADED, "Compressor model", COMP),
        ] {
            defs.push(ParamDef {
                id,
                label,
                kind: ParamKind::Enum,
                scope: ParamScope::Channel,
                scopes,
                min: 0.,
                max: 2.,
                unit: "",
                default: ParamDefault::Float(0.),
            });
        }
        for (id, label) in [
            ("dca5_assign", "DCA 5"),
            ("dca6_assign", "DCA 6"),
            ("dca7_assign", "DCA 7"),
            ("dca8_assign", "DCA 8"),
            ("dca9_assign", "DCA 9"),
            ("dca10_assign", "DCA 10"),
            ("dca11_assign", "DCA 11"),
            ("dca12_assign", "DCA 12"),
            ("dca13_assign", "DCA 13"),
            ("dca14_assign", "DCA 14"),
            ("dca15_assign", "DCA 15"),
            ("dca16_assign", "DCA 16"),
        ] {
            defs.push(bool_def(id, label, DSP));
        }
        for (id, label, min, max, unit) in [
            ("eq7_gain", "EQ 7 gain", -15., 15., "dB"),
            ("eq7_freq", "EQ 7 frequency", 20., 20000., "Hz"),
            ("eq7_q", "EQ 7 Q", 0.442, 10., ""),
            ("eq7_type", "EQ 7 type", 0., 5., ""),
            ("eq8_gain", "EQ 8 gain", -15., 15., "dB"),
            ("eq8_freq", "EQ 8 frequency", 20., 20000., "Hz"),
            ("eq8_q", "EQ 8 Q", 0.442, 10., ""),
            ("eq8_type", "EQ 8 type", 0., 15., ""),
        ] {
            defs.push(ParamDef {
                id,
                label,
                kind: ParamKind::Float,
                scope: ParamScope::Bus,
                scopes: crate::mapping::OUTPUTS,
                min,
                max,
                unit,
                default: ParamDefault::Float(min),
            });
        }
        defs.extend_from_slice(crate::sends::definitions());
        defs.extend_from_slice(crate::filters::DEFS);
        defs.extend_from_slice(crate::source::DEFS);
        defs.extend_from_slice(crate::inserts::DEFS);
        defs.extend_from_slice(crate::sidechain::DEFS);
        defs
    })
}
fn row(id: &'static str) -> ParamPresentation {
    ParamPresentation {
        id,
        when: None,
        choices: &[],
        value_labels: &[],
        limiter_value: None,
        hidden: false,
        curve: None,
    }
}
fn choices(models: &'static [&'static str]) -> Vec<ParamChoice> {
    models
        .iter()
        .enumerate()
        .map(|(i, label)| choice(i as f32, model_words(label)))
        .collect()
}
/// Full words for a model that the mixer shows in short. Names of devices stay
/// as the mixer writes them.
fn model_words(model: &'static str) -> &'static str {
    match model {
        "GATE" => "Gate",
        "DUCK" => "Ducker",
        "COMP" => "Compressor",
        "EXP" => "Expander",
        "WAVE" => "Wave designer",
        "DEQ" => "Dynamic EQ",
        "RIDE" => "Auto rider",
        "STD" => "Standard",
        "SOUL" => "Soul Analogue",
        "E88" => "Even 88",
        "E84" => "Even 84",
        "F110" => "Fortissimo 110",
        "PULSAR" => "Pulsar",
        "MACH4" => "Mach EQ4",
        "PIA" => "PIA 560",
        other => other,
    }
}
/// Firmware 3.0 offers the selector, later firmware only the loaded model.
const STANDARD_GATE: ParamCondition = ParamCondition::Any {
    any: &[
        ParamCondition::Equals {
            id: "gate_mode",
            value: 0.,
        },
        ParamCondition::Equals {
            id: GATE_LOADED,
            value: 0.,
        },
    ],
};
const STANDARD_COMP: ParamCondition = ParamCondition::Any {
    any: &[
        ParamCondition::Equals {
            id: "comp_mode",
            value: 0.,
        },
        ParamCondition::Equals {
            id: COMP_LOADED,
            value: 0.,
        },
    ],
};
const STANDARD_EQ: ParamCondition = ParamCondition::Equals {
    id: "eq_mode",
    value: 0.,
};
const OUTPUT_EQ: ParamCondition = ParamCondition::Equals {
    id: "wing:eq_bands",
    value: 8.,
};
/// Aux strips have a cut too, without a choice of slopes.
const AUX_EQ: ParamCondition = ParamCondition::Equals {
    id: "wing:eq_types",
    value: 3.,
};
/// In the order of the types in the mapping.
const CUT_SLOPES: [&str; 10] = [
    "Butterworth 6 dB/oct",
    "Butterworth 12 dB/oct",
    "Bessel 12 dB/oct",
    "Linkwitz-Riley 12 dB/oct",
    "Butterworth 18 dB/oct",
    "Butterworth 24 dB/oct",
    "Bessel 24 dB/oct",
    "Linkwitz-Riley 24 dB/oct",
    "Butterworth 48 dB/oct",
    "Linkwitz-Riley 48 dB/oct",
];
/// The presentation table is built once and kept.
fn all(conditions: &[ParamCondition]) -> ParamCondition {
    ParamCondition::All {
        all: conditions.to_vec().leak(),
    }
}
pub fn presentations() -> &'static [ParamPresentation] {
    static GATE: OnceLock<Vec<ParamChoice>> = OnceLock::new();
    static COMP: OnceLock<Vec<ParamChoice>> = OnceLock::new();
    static EQ: OnceLock<Vec<ParamChoice>> = OnceLock::new();
    static ROWS: OnceLock<Vec<ParamPresentation>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let mut rows = vec![
            ParamPresentation {
                choices: const {
                    &[
                        choice(0., "Metres"),
                        choice(1., "Feet"),
                        choice(2., "Milliseconds"),
                        choice(3., "Samples"),
                    ]
                },
                ..row("wing:delay_unit")
            },
            ParamPresentation {
                choices: const {
                    &[
                        choice(0., "Input"),
                        choice(1., "After filter"),
                        choice(2., "Processing tap 3"),
                        choice(3., "Processing tap 4"),
                        choice(4., "Processing tap 5"),
                        choice(5., "Pre-fader"),
                        choice(6., "Post-fader"),
                        choice(7., "After processing"),
                    ]
                },
                ..row("wing:send_tap")
            },
            ParamPresentation {
                choices: GATE.get_or_init(|| choices(GATE_MODELS)),
                ..row("gate_mode")
            },
            ParamPresentation {
                choices: COMP.get_or_init(|| choices(COMP_MODELS)),
                ..row("comp_mode")
            },
            ParamPresentation {
                choices: EQ.get_or_init(|| choices(EQ_MODELS)),
                ..row("eq_mode")
            },
            ParamPresentation {
                choices: const { &[choice(0., "Main"), choice(1., "Alternate")] },
                ..row("source_select")
            },
            ParamPresentation {
                choices: const {
                    &[
                        choice(1.1, "1.1:1"),
                        choice(1.2, "1.2:1"),
                        choice(1.3, "1.3:1"),
                        choice(1.5, "1.5:1"),
                        choice(1.7, "1.7:1"),
                        choice(2., "2:1"),
                        choice(2.5, "2.5:1"),
                        choice(3., "3:1"),
                        choice(3.5, "3.5:1"),
                        choice(4., "4:1"),
                        choice(5., "5:1"),
                        choice(6., "6:1"),
                        choice(8., "8:1"),
                        choice(10., "10:1"),
                        choice(20., "20:1"),
                        choice(50., "50:1"),
                        choice(100., "100:1"),
                    ]
                },
                ..row("comp_ratio")
            },
        ];
        rows.extend_from_slice(crate::filters::PRESENTATIONS);
        rows.extend_from_slice(crate::source::PRESENTATIONS);
        rows.extend_from_slice(crate::inserts::PRESENTATIONS);
        rows.extend(crate::sidechain::presentations());
        for n in 1..=24 {
            let id = crate::capabilities()
                .iter()
                .copied()
                .find(|id| *id == format!("send{n}_tap"))
                .unwrap();
            rows.push(ParamPresentation {
                choices: const {
                    &[
                        choice(3., "Pre tap"),
                        choice(4., "Post-fader"),
                        choice(5., "Subgroup"),
                    ]
                },
                ..row(id)
            });
        }
        for id in ["gain", "phantom"] {
            rows.push(ParamPresentation {
                hidden: true,
                ..row(id)
            });
            rows.push(ParamPresentation {
                when: Some(ParamCondition::Any {
                    any: &[
                        ParamCondition::All {
                            all: &[
                                ParamCondition::Equals {
                                    id: "source_select",
                                    value: 0.,
                                },
                                ParamCondition::Any {
                                    any: &[
                                        ParamCondition::Range {
                                            id: "source_a",
                                            min: 1001.,
                                            max: 1024.,
                                        },
                                        ParamCondition::Range {
                                            id: "source_a",
                                            min: 3001.,
                                            max: 5048.,
                                        },
                                    ],
                                },
                            ],
                        },
                        ParamCondition::All {
                            all: &[
                                ParamCondition::Equals {
                                    id: "source_select",
                                    value: 1.,
                                },
                                ParamCondition::Any {
                                    any: &[
                                        ParamCondition::Range {
                                            id: "source_b",
                                            min: 1001.,
                                            max: 1024.,
                                        },
                                        ParamCondition::Range {
                                            id: "source_b",
                                            min: 3001.,
                                            max: 5048.,
                                        },
                                    ],
                                },
                            ],
                        },
                    ],
                }),
                ..row(id)
            });
        }
        for (standard, ids) in [
            (
                STANDARD_GATE,
                &[
                    "gate_thr",
                    "gate_range",
                    "gate_att",
                    "gate_hold",
                    "gate_rel",
                ][..],
            ),
            (
                STANDARD_COMP,
                &[
                    "comp_thr",
                    "comp_att",
                    "comp_hold",
                    "comp_rel",
                    "comp_knee",
                    "comp_auto",
                    "comp_ratio",
                    "comp_det",
                    "comp_env",
                ][..],
            ),
            (
                STANDARD_EQ,
                &[
                    "eq1_gain", "eq1_freq", "eq1_q", "eq2_gain", "eq2_freq", "eq2_q", "eq3_gain",
                    "eq3_freq", "eq3_q", "eq4_gain", "eq4_freq", "eq4_q", "eq5_gain", "eq5_freq",
                    "eq5_q", "eq6_gain", "eq6_freq", "eq6_q", "eq7_gain", "eq7_freq", "eq7_q",
                    "eq8_gain", "eq8_freq", "eq8_q",
                ][..],
            ),
        ] {
            for &id in ids {
                rows.push(ParamPresentation {
                    hidden: true,
                    ..row(id)
                });
                let choices = if id == "comp_ratio" {
                    rows.iter()
                        .find(|r| r.id == id && !r.choices.is_empty())
                        .unwrap()
                        .choices
                } else {
                    &[]
                };
                rows.push(ParamPresentation {
                    when: Some(standard),
                    choices,
                    ..row(id)
                });
            }
        }
        for id in ["eq1_type", "eq6_type", "eq8_type"] {
            rows.push(ParamPresentation {
                hidden: true,
                ..row(id)
            });
            rows.push(ParamPresentation {
                when: Some(ParamCondition::Equals {
                    id: "eq_mode",
                    value: 0.,
                }),
                ..row(id)
            });
        }
        for (id, shelf, cut, types) in [
            ("eq1_type", "Low shelf", "Low cut", LOW_TYPES),
            ("eq6_type", "High shelf", "High cut", HIGH_TYPES),
        ] {
            rows.push(ParamPresentation {
                when: Some(all(&[STANDARD_EQ, AUX_EQ])),
                choices: vec![
                    choice(types[1].1, shelf),
                    choice(types[0].1, "Bell"),
                    choice(types[2].1, cut),
                ]
                .leak(),
                ..row(id)
            });
        }
        // Only outputs have eight bands.
        for (id, shelf, cut, types) in [
            ("eq1_type", "Low shelf", "Low cut", LOW_TYPES),
            ("eq8_type", "High shelf", "High cut", HIGH_TYPES),
        ] {
            let shapes = [
                choice(types[1].1, shelf),
                choice(types[0].1, "Bell"),
                choice(types[2].1, cut),
            ];
            rows.push(ParamPresentation {
                when: Some(all(&[STANDARD_EQ, OUTPUT_EQ])),
                choices: shapes.to_vec().leak(),
                ..row(id)
            });
            // The slope in use gets a key. The app does not offer the others.
            for (&(_, value), label) in types[3..].iter().zip(CUT_SLOPES) {
                let in_use = ParamCondition::Equals { id, value };
                let mut shapes = shapes.to_vec();
                shapes.push(choice(value, label));
                rows.push(ParamPresentation {
                    when: Some(all(&[STANDARD_EQ, OUTPUT_EQ, in_use])),
                    choices: shapes.leak(),
                    ..row(id)
                });
            }
        }
        for id in ["eq2_type", "eq3_type", "eq4_type", "eq5_type", "eq7_type"] {
            rows.push(ParamPresentation {
                hidden: true,
                ..row(id)
            });
        }
        rows
    })
}

pub fn scopes() -> Vec<(&'static str, &'static [StripKind])> {
    crate::capabilities()
        .iter()
        .chain(&[GATE_LOADED, COMP_LOADED])
        .filter_map(|&id| {
            let kinds = if let Some(kinds) = crate::inserts::scope(id) {
                kinds
            } else if let Some(kinds) = crate::sidechain::scope(id) {
                kinds
            } else if id == GATE_LOADED
                || id.starts_with("hpf_")
                || id.starts_with("wing:hcf_")
                || id.starts_with("wing:filter_")
            {
                SCOPES_INPUT
            } else if (id.starts_with("dca") && id.ends_with("_assign"))
                || id == "delay_on"
                || id.starts_with("wing:delay_")
            {
                DSP
            } else if id == "icon" {
                ICON
            } else if id.starts_with("eq7") || id.starts_with("eq8") {
                crate::mapping::OUTPUTS
            } else if id.starts_with("eq") || matches!(id, "comp_on" | "pan" | "trim" | "polarity")
            {
                DSP
            } else if id.starts_with("comp_") || id == COMP_LOADED {
                COMP
            } else if id.starts_with("send") {
                if crate::sends::definitions().iter().any(|def| def.id == id) {
                    return None;
                }
                if id.ends_with("_pan") || id.ends_with("_tap") {
                    INPUTS
                } else {
                    SENDS
                }
            } else if matches!(
                id,
                "source"
                    | "source_select"
                    | "source_a"
                    | "source_b"
                    | "gain"
                    | "phantom"
                    | "hpf_on"
                    | "hpf_freq"
            ) {
                INPUTS
            } else {
                return None;
            };
            Some((id, kinds))
        })
        .collect()
}
