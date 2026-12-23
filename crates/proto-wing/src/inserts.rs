//! Insert points of a strip. Pre and post insert each hold one effect slot and
//! a switch. The post insert of a channel can be its automix instead.
use crate::{
    mapping::{Mapping, WireKind},
    presentation::{choice, COMP, DSP},
};
use openfader_core::{params::*, StripKind};

pub const PRE_ON: &str = "insert_on";
pub const PRE_SLOT: &str = "insert_sel";
pub const POST_ON: &str = "wing:post_insert_on";
pub const POST_SLOT: &str = "wing:post_insert_sel";
pub const POST_MODE: &str = "wing:post_insert_mode";
/// How much of the shared gain the channel gets in its automix group.
pub const WEIGHT: &str = "automix_weight";
pub const WEIGHT_DB: (f32, f32) = (-12., 12.);
pub const WEIGHT_STEP: f32 = 0.1;

pub const SLOTS: &[&str] = &[
    "NONE", "FX1", "FX2", "FX3", "FX4", "FX5", "FX6", "FX7", "FX8", "FX9", "FX10", "FX11", "FX12",
    "FX13", "FX14", "FX15", "FX16",
];
const SLOT_CHOICES: &[ParamChoice] = &[
    choice(0., "None"),
    choice(1., "FX 1"),
    choice(2., "FX 2"),
    choice(3., "FX 3"),
    choice(4., "FX 4"),
    choice(5., "FX 5"),
    choice(6., "FX 6"),
    choice(7., "FX 7"),
    choice(8., "FX 8"),
    choice(9., "FX 9"),
    choice(10., "FX 10"),
    choice(11., "FX 11"),
    choice(12., "FX 12"),
    choice(13., "FX 13"),
    choice(14., "FX 14"),
    choice(15., "FX 15"),
    choice(16., "FX 16"),
];

pub fn scope(param: &str) -> Option<&'static [StripKind]> {
    match param {
        PRE_ON | PRE_SLOT => Some(DSP),
        // An aux strip has no post insert.
        POST_ON | POST_SLOT => Some(COMP),
        POST_MODE | WEIGHT => Some(&[StripKind::In]),
        _ => None,
    }
}

pub fn mapping(root: &str, kind: StripKind, param: &str) -> Option<Mapping> {
    if !scope(param)?.contains(&kind) {
        return None;
    }
    let (leaf, wire) = match param {
        PRE_ON => ("preins/on", WireKind::Bool),
        PRE_SLOT => ("preins/ins", WireKind::Enum(SLOTS)),
        POST_ON => ("postins/on", WireKind::Bool),
        POST_SLOT => ("postins/ins", WireKind::Enum(SLOTS)),
        WEIGHT => ("postins/w", WireKind::Float(WEIGHT_DB.0, WEIGHT_DB.1)),
        _ => ("postins/mode", WireKind::Enum(&["FX", "AUTO_X", "AUTO_Y"])),
    };
    Some(Mapping {
        path: format!("{root}/{leaf}"),
        kind: wire,
        model: None,
    })
}

const fn def(
    id: &'static str,
    label: &'static str,
    max: f32,
    scopes: &'static [StripKind],
) -> ParamDef {
    let switch = max == 1.;
    ParamDef {
        id,
        label,
        kind: if switch {
            ParamKind::Bool
        } else {
            ParamKind::Enum
        },
        scope: ParamScope::Channel,
        scopes,
        min: 0.,
        max,
        unit: "",
        default: if switch {
            ParamDefault::Bool(false)
        } else {
            ParamDefault::Float(0.)
        },
    }
}
/// The pre insert uses the shared parameters.
pub const DEFS: &[ParamDef] = &[
    def(POST_ON, "Post insert", 1., COMP),
    def(POST_SLOT, "Post insert effect", 16., COMP),
    def(POST_MODE, "Post insert use", 2., &[StripKind::In]),
];
const fn row(id: &'static str, choices: &'static [ParamChoice]) -> ParamPresentation {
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
pub const PRESENTATIONS: &[ParamPresentation] = &[
    row(PRE_SLOT, SLOT_CHOICES),
    row(POST_SLOT, SLOT_CHOICES),
    row(
        POST_MODE,
        &[
            choice(0., "Effect"),
            choice(1., "Automix X"),
            choice(2., "Automix Y"),
        ],
    ),
    ParamPresentation {
        hidden: true,
        ..row(WEIGHT, &[])
    },
    ParamPresentation {
        when: Some(ParamCondition::Range {
            id: POST_MODE,
            min: 1.,
            max: 2.,
        }),
        ..row(WEIGHT, &[])
    },
];
