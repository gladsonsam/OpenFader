//! What the gate and the compressor listen to: a source, where it is taken,
//! and a filter. Only channels have a gate. Channels listen to channels, all
//! others to buses, mains, matrices and aux strips.
use crate::{
    mapping::{Mapping, WireKind, COMP_LOADED, GATE_LOADED},
    presentation::{bool_def, choice, COMP},
};
use openfader_core::{params::*, StripKind};
use std::sync::OnceLock;

/// Whether the mixer plays what the gate or the compressor listens to.
pub const GATE_LISTEN: &str = "wing:gate_listen";
pub const COMP_LISTEN: &str = "wing:comp_listen";
/// The text of a strip leaves these out, so a change has to be read.
pub const KEY_LISTENS: [&str; 2] = [GATE_LISTEN, COMP_LISTEN];
const TYPES: &[&str] = &["OFF", "LP12", "HP12", "BP", "NOTCH"];
const TYPE_CHOICES: &[ParamChoice] = &[
    choice(0., "Off"),
    choice(1., "Low-pass 12 dB"),
    choice(2., "High-pass 12 dB"),
    choice(3., "Band-pass"),
    choice(4., "Notch"),
];
/// The same number always means the same source. The number of a tap also tells
/// whether it is one of a channel, and with it which sources there are.
const CHANNEL_TAPS: &[(&str, f32)] = &[
    ("IN", 0.),
    ("FILT", 1.),
    ("3", 2.),
    ("4", 3.),
    ("5", 4.),
    ("PFL", 5.),
    ("AFL", 6.),
    ("POST", 7.),
];
const OUTPUT_TAPS: &[(&str, f32)] = &[
    ("BUS", 8.),
    ("DYN", 9.),
    ("PFL", 12.),
    ("AFL", 13.),
    ("EQ", 10.),
    ("INS2", 11.),
];
const CHANNEL_TAP_CHOICES: &[ParamChoice] = &[
    choice(0., "Input"),
    choice(1., "After filter"),
    choice(2., "Processing tap 3"),
    choice(3., "Processing tap 4"),
    choice(4., "Processing tap 5"),
    choice(5., "Pre-fader"),
    choice(6., "Post-fader"),
    choice(7., "After processing"),
];
const OUTPUT_TAP_CHOICES: &[ParamChoice] = &[
    choice(8., "Input"),
    choice(9., "Dynamics"),
    choice(10., "EQ"),
    choice(11., "Post insert"),
    choice(12., "Pre-fader"),
    choice(13., "Post-fader"),
];
pub const MAX_CHANNEL_SOURCE: f32 = 40.;
pub const MAX_SOURCE: f32 = 76.;

struct Sources {
    wire: Vec<(&'static str, f32)>,
    choices: Vec<ParamChoice>,
}
/// Built once and kept.
fn sources(first: f32, groups: &[(&str, &str, usize)]) -> Sources {
    let mut wire = vec![("SELF", 0.)];
    let mut choices = vec![choice(0., "Self")];
    let mut value = first;
    for (key, label, count) in groups {
        for n in 1..=*count {
            wire.push((format!("{key}.{n}").leak(), value));
            choices.push(choice(value, format!("{label} {n}").leak()));
            value += 1.;
        }
    }
    Sources { wire, choices }
}
fn channel_sources() -> &'static Sources {
    static TABLE: OnceLock<Sources> = OnceLock::new();
    TABLE.get_or_init(|| sources(1., &[("CH", "Ch", 40)]))
}
fn output_sources() -> &'static Sources {
    static TABLE: OnceLock<Sources> = OnceLock::new();
    TABLE.get_or_init(|| {
        sources(
            MAX_CHANNEL_SOURCE + 1.,
            &[
                ("BUS", "Bus", 16),
                ("MAIN", "Main", 4),
                ("MTX", "Matrix", 8),
                ("AUX", "Aux", 8),
            ],
        )
    })
}

/// Whether this reads the listen switch of the gate, or of the compressor.
pub fn listen(param: &str) -> Option<bool> {
    match param {
        GATE_LISTEN => Some(true),
        COMP_LISTEN => Some(false),
        _ => None,
    }
}

/// The processor and the setting, for the controls of this module.
fn split(param: &str) -> Option<(bool, &str)> {
    if let Some(gate) = listen(param) {
        return Some((gate, "listen"));
    }
    let (gate, leaf) = match param.strip_prefix("gate_") {
        Some(leaf) => (true, leaf),
        None => (false, param.strip_prefix("comp_")?),
    };
    matches!(
        leaf,
        "key_src" | "key_tap" | "filter_type" | "filter_freq" | "filter_q"
    )
    .then_some((gate, leaf))
}

/// Only the page of the gate or the compressor shows these.
pub fn loads_later(param: &str) -> bool {
    split(param).is_some()
}

pub fn scope(param: &str) -> Option<&'static [StripKind]> {
    split(param).map(|(gate, _)| if gate { SCOPES_INPUT } else { COMP })
}

/// The block whose combined model takes this control away.
pub fn filter_block(param: &str) -> Option<&'static str> {
    let (gate, leaf) = split(param)?;
    leaf.starts_with("filter_")
        .then_some(if gate { "gate" } else { "dyn" })
}

pub fn mapping(root: &str, kind: StripKind, param: &str) -> Option<Mapping> {
    let (gate, leaf) = split(param)?;
    let channel = kind == StripKind::In;
    if kind == StripKind::Dca || !channel && gate {
        return None;
    }
    let (leaf, wire) = match leaf {
        "listen" => ("$solo", WireKind::Bool),
        "key_src" => {
            let table = if channel {
                channel_sources()
            } else {
                output_sources()
            };
            ("src", WireKind::Choices(&table.wire))
        }
        "key_tap" => (
            "tap",
            WireKind::Choices(if channel { CHANNEL_TAPS } else { OUTPUT_TAPS }),
        ),
        "filter_type" => ("type", WireKind::Enum(TYPES)),
        "filter_freq" => ("f", WireKind::Float(20., 20000.)),
        _ => ("q", WireKind::Float(0.44, 10.)),
    };
    let node = if gate { "gatesc" } else { "dynsc" };
    Some(Mapping {
        path: format!("{root}/{node}/{leaf}"),
        kind: wire,
        model: None,
    })
}

const fn def(
    id: &'static str,
    label: &'static str,
    kind: ParamKind,
    scopes: &'static [StripKind],
    (min, max, default): (f32, f32, f32),
) -> ParamDef {
    ParamDef {
        id,
        label,
        kind,
        scope: ParamScope::Channel,
        scopes,
        min,
        max,
        unit: "",
        default: ParamDefault::Float(default),
    }
}
/// The other controls use the shared parameters.
pub const DEFS: &[ParamDef] = &[
    bool_def(GATE_LISTEN, "Gate key listen", SCOPES_INPUT),
    bool_def(COMP_LISTEN, "Compressor key listen", COMP),
    def(
        "gate_key_tap",
        "Gate key tap",
        ParamKind::Enum,
        SCOPES_INPUT,
        (0., 7., 0.),
    ),
    def(
        "gate_filter_q",
        "Gate key Q",
        ParamKind::Float,
        SCOPES_INPUT,
        (0.442, 10., 2.),
    ),
    def(
        "comp_key_tap",
        "Compressor key tap",
        ParamKind::Enum,
        COMP,
        (0., 13., 0.),
    ),
    def(
        "comp_filter_q",
        "Compressor key Q",
        ParamKind::Float,
        COMP,
        (0.442, 10., 2.),
    ),
];

const fn row(
    id: &'static str,
    when: Option<ParamCondition>,
    choices: &'static [ParamChoice],
    hidden: bool,
) -> ParamPresentation {
    ParamPresentation {
        id,
        when,
        choices,
        value_labels: &[],
        limiter_value: None,
        hidden,
        curve: None,
    }
}
const fn taps(min: f32, max: f32) -> Option<ParamCondition> {
    Some(ParamCondition::Range {
        id: "comp_key_tap",
        min,
        max,
    })
}
/// The combined model has no key filter. It is the last of the old selector
/// and has its own value where only the loaded model is known.
const GATE_FILTER: ParamCondition = ParamCondition::Any {
    any: &[
        ParamCondition::Range {
            id: "gate_mode",
            min: 0.,
            max: 12.,
        },
        ParamCondition::Range {
            id: GATE_LOADED,
            min: 0.,
            max: 1.,
        },
    ],
};
const COMP_FILTER: ParamCondition = ParamCondition::Any {
    any: &[
        ParamCondition::Range {
            id: "comp_mode",
            min: 0.,
            max: 17.,
        },
        ParamCondition::Range {
            id: COMP_LOADED,
            min: 0.,
            max: 1.,
        },
    ],
};
pub fn presentations() -> Vec<ParamPresentation> {
    let channels = &channel_sources().choices;
    let mut rows = vec![
        // The pages have a button for these.
        row(GATE_LISTEN, None, &[], true),
        row(COMP_LISTEN, None, &[], true),
        row("gate_key_src", None, channels, false),
        row("gate_key_tap", None, CHANNEL_TAP_CHOICES, false),
        row("comp_key_src", taps(0., 7.), channels, false),
        row(
            "comp_key_src",
            taps(8., 13.),
            &output_sources().choices,
            false,
        ),
        row("comp_key_tap", taps(0., 7.), CHANNEL_TAP_CHOICES, false),
        row("comp_key_tap", taps(8., 13.), OUTPUT_TAP_CHOICES, false),
    ];
    for (ids, when) in [
        (
            ["gate_filter_type", "gate_filter_freq", "gate_filter_q"],
            GATE_FILTER,
        ),
        (
            ["comp_filter_type", "comp_filter_freq", "comp_filter_q"],
            COMP_FILTER,
        ),
    ] {
        for id in ids {
            let choices = if id.ends_with("_type") {
                TYPE_CHOICES
            } else {
                &[]
            };
            rows.push(row(id, None, &[], true));
            rows.push(row(id, Some(when), choices, false));
        }
    }
    rows
}
