//! Labels for parameter values that are numeric on the wire.
use openfader_core::params::{ParamChoice, ParamCondition, ParamPresentation};
use std::sync::LazyLock;

use crate::comp::COMP_RATIO_TABLE;

const fn c(value: f32, label: &'static str) -> ParamChoice {
    ParamChoice { value, label }
}
// The first /ch/NN/automix argument selects a group, not a boolean.
const AUTOMIX_GROUPS: &[ParamChoice] = &[c(0., "Off"), c(1., "X"), c(2., "Y")];
const GATE_MODES: [ParamChoice; crate::gate::MODES.len()] = {
    let mut choices = [c(0., ""); crate::gate::MODES.len()];
    let mut i = 0;
    while i < choices.len() {
        choices[i] = c(i as f32, crate::gate::MODES[i].1);
        i += 1;
    }
    choices
};

const fn gate_mode(index: usize) -> ParamPresentation {
    ParamPresentation {
        when: Some(ParamCondition::Equals {
            id: "gate_mode",
            value: index as f32,
        }),
        curve: Some(crate::gate::MODES[index].2),
        ..presentation("gate_mode", &GATE_MODES)
    }
}
const COMP_MODES: &[ParamChoice] = &[c(0., "Compressor"), c(1., "Expander")];
// Values are engineering ratios in wire-index order. Keep the codec and
// the editor on the same steps, including the nonuniform upper end.
const COMP_RATIOS: [ParamChoice; COMP_RATIO_TABLE.len()] = [
    c(COMP_RATIO_TABLE[0], "1.1:1"),
    c(COMP_RATIO_TABLE[1], "1.3:1"),
    c(COMP_RATIO_TABLE[2], "1.5:1"),
    c(COMP_RATIO_TABLE[3], "2:1"),
    c(COMP_RATIO_TABLE[4], "2.5:1"),
    c(COMP_RATIO_TABLE[5], "3:1"),
    c(COMP_RATIO_TABLE[6], "4:1"),
    c(COMP_RATIO_TABLE[7], "5:1"),
    c(COMP_RATIO_TABLE[8], "7:1"),
    c(COMP_RATIO_TABLE[9], "10:1"),
    c(COMP_RATIO_TABLE[10], "20:1"),
    c(COMP_RATIO_TABLE[11], "100:1"),
];
const COMP_KNEES: &[ParamChoice] = &[
    c(0., "0"),
    c(1., "1"),
    c(2., "2"),
    c(3., "3"),
    c(4., "4"),
    c(5., "5"),
];
const DETECTORS: &[ParamChoice] = &[c(0., "Peak"), c(1., "RMS")];
const ENVELOPES: &[ParamChoice] = &[c(0., "Linear"), c(1., "Logarithmic")];
const FILTERS: &[ParamChoice] = &[
    c(0., "Low cut 6 dB/oct"),
    c(1., "Low cut 12 dB/oct"),
    c(2., "High cut 6 dB/oct"),
    c(3., "High cut 12 dB/oct"),
    c(4., "Band 1.0"),
    c(5., "Band 2.0"),
    c(6., "Band 3.0"),
    c(7., "Band 5.0"),
    c(8., "Band 10.0"),
];
const KEYS: &[ParamChoice] = &[
    c(0., "Self"),
    c(1., "Channel 1"),
    c(2., "Channel 2"),
    c(3., "Channel 3"),
    c(4., "Channel 4"),
    c(5., "Channel 5"),
    c(6., "Channel 6"),
    c(7., "Channel 7"),
    c(8., "Channel 8"),
    c(9., "Channel 9"),
    c(10., "Channel 10"),
    c(11., "Channel 11"),
    c(12., "Channel 12"),
    c(13., "Channel 13"),
    c(14., "Channel 14"),
    c(15., "Channel 15"),
    c(16., "Channel 16"),
    c(17., "Bus 1"),
    c(18., "Bus 2"),
    c(19., "Bus 3"),
    c(20., "Bus 4"),
    c(21., "Bus 5"),
    c(22., "Bus 6"),
];
const fn presentation(id: &'static str, choices: &'static [ParamChoice]) -> ParamPresentation {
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

const EQ_TYPES: &[ParamChoice] = &[
    c(0., "Low Cut"),
    c(1., "Low Shelf"),
    c(2., "PEQ"),
    c(3., "VEQ"),
    c(4., "High Shelf"),
    c(5., "High Cut"),
];

const fn eq_presentation(id: &'static str) -> ParamPresentation {
    ParamPresentation {
        // mixer control software 1.8.1 / XR18 FW 1.20, 2026-10-28: shelf
        // response is unchanged across Q .3, 3.1 and 10. Bell Q is retained.
        curve: Some("fixed_shelf"),
        ..presentation(id, EQ_TYPES)
    }
}
// X AIR Edit offers Sub Group only on the six monitor buses.
pub(super) const BUS_TAPS: &[ParamChoice] = &[
    c(0., "Input"),
    c(1., "Pre EQ"),
    c(2., "Post EQ"),
    c(3., "Pre Fader"),
    c(4., "Post Fader"),
    c(5., "Sub Group"),
];
const FX_TAPS: &[ParamChoice] = &[
    BUS_TAPS[0],
    BUS_TAPS[1],
    BUS_TAPS[2],
    BUS_TAPS[3],
    BUS_TAPS[4],
];

const fn membership(id: &'static str, tap: &'static str) -> ParamPresentation {
    ParamPresentation {
        when: Some(ParamCondition::Range {
            id: tap,
            min: 0.,
            max: 4.,
        }),
        hidden: true,
        ..presentation(id, &[])
    }
}

// A subgroup contribution is controlled by its assignment. Its stored
// level becomes audible again only after changing to a regular send tap.
const fn send_level(id: &'static str, tap: &'static str) -> ParamPresentation {
    ParamPresentation {
        when: Some(ParamCondition::Equals {
            id: tap,
            value: crate::mix::TAP_MAX as f32,
        }),
        hidden: true,
        ..presentation(id, &[])
    }
}

pub(super) const PRESENTATIONS: &[ParamPresentation] = &[
    send_level("send1_level", "send1_tap"),
    send_level("send2_level", "send2_tap"),
    send_level("send3_level", "send3_tap"),
    send_level("send4_level", "send4_tap"),
    send_level("send5_level", "send5_tap"),
    send_level("send6_level", "send6_tap"),
    presentation("send1_tap", BUS_TAPS),
    presentation("send2_tap", BUS_TAPS),
    presentation("send3_tap", BUS_TAPS),
    presentation("send4_tap", BUS_TAPS),
    presentation("send5_tap", BUS_TAPS),
    presentation("send6_tap", BUS_TAPS),
    presentation("send7_tap", FX_TAPS),
    presentation("send8_tap", FX_TAPS),
    presentation("send9_tap", FX_TAPS),
    presentation("send10_tap", FX_TAPS),
    membership("send1_grpon", "send1_tap"),
    membership("send2_grpon", "send2_tap"),
    membership("send3_grpon", "send3_tap"),
    membership("send4_grpon", "send4_tap"),
    membership("send5_grpon", "send5_tap"),
    membership("send6_grpon", "send6_tap"),
    ParamPresentation {
        hidden: true,
        ..presentation("send7_grpon", &[])
    },
    ParamPresentation {
        hidden: true,
        ..presentation("send8_grpon", &[])
    },
    ParamPresentation {
        hidden: true,
        ..presentation("send9_grpon", &[])
    },
    ParamPresentation {
        hidden: true,
        ..presentation("send10_grpon", &[])
    },
    eq_presentation("eq1_type"),
    eq_presentation("eq2_type"),
    eq_presentation("eq3_type"),
    eq_presentation("eq4_type"),
    eq_presentation("eq5_type"),
    eq_presentation("eq6_type"),
    presentation("automix_group", AUTOMIX_GROUPS),
    presentation("gate_mode", &GATE_MODES),
    gate_mode(0),
    gate_mode(1),
    gate_mode(2),
    gate_mode(3),
    gate_mode(4),
    presentation("gate_key_src", KEYS),
    presentation("gate_filter_type", FILTERS),
    presentation("comp_mode", COMP_MODES),
    presentation("comp_ratio", &COMP_RATIOS),
    presentation("comp_knee", COMP_KNEES),
    presentation("comp_det", DETECTORS),
    presentation("comp_env", ENVELOPES),
    presentation("comp_key_src", KEYS),
    presentation("comp_filter_type", FILTERS),
];

/// Key sources keep their wire values on every model. A model offers only the
/// channels it has.
pub(super) fn for_inputs(inputs: u16) -> &'static [ParamPresentation] {
    static FITTED: LazyLock<Vec<(u16, Vec<ParamPresentation>)>> = LazyLock::new(|| {
        crate::models::ALL
            .iter()
            .map(|model| (model.inputs, fitted(model.inputs)))
            .collect()
    });
    FITTED
        .iter()
        .find(|(count, _)| *count == inputs)
        .map_or(PRESENTATIONS, |(_, fitted)| fitted)
}

fn fitted(inputs: u16) -> Vec<ParamPresentation> {
    let missing = f32::from(inputs) + 1.0..=f32::from(crate::addrs::INPUT_CHANNELS);
    let keys: &'static [ParamChoice] = KEYS
        .iter()
        .filter(|key| !missing.contains(&key.value))
        .copied()
        .collect::<Vec<_>>()
        .leak();
    PRESENTATIONS
        .iter()
        .map(|p| ParamPresentation {
            choices: if matches!(p.id, "gate_key_src" | "comp_key_src") {
                keys
            } else {
                p.choices
            },
            ..*p
        })
        .collect()
}
