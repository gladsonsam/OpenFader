//! Static capabilities, engineering ranges and native color identities.
use crate::{filters, inserts, sends, sidechain, source, WingDriver};
use openfader_core::{StripId, StripKind};
const CAPABILITIES: &[&str] = &[
    "_mg1",
    "_mg2",
    "_mg3",
    "_mg4",
    "_mg5",
    "_mg6",
    "_mg7",
    "_mg8",
    "wing:send_tap",
    "delay_on",
    "wing:delay_unit",
    "wing:delay_value",
    "wing:delay_state",
    "fader",
    "mute",
    "name",
    "color",
    "solo",
    "pan",
    "trim",
    "polarity",
    inserts::PRE_ON,
    inserts::PRE_SLOT,
    inserts::WEIGHT,
    "source",
    "source_select",
    "dca1_assign",
    "dca2_assign",
    "dca3_assign",
    "dca4_assign",
    "dca5_assign",
    "dca6_assign",
    "dca7_assign",
    "dca8_assign",
    "dca9_assign",
    "dca10_assign",
    "dca11_assign",
    "dca12_assign",
    "dca13_assign",
    "dca14_assign",
    "dca15_assign",
    "dca16_assign",
    "source_a",
    "source_b",
    "gain",
    "phantom",
    "lr_assign",
    "hpf_on",
    "hpf_freq",
    "eq_on",
    "gate_on",
    "gate_mode",
    "comp_mode",
    "eq_mode",
    "comp_ratio",
    "comp_det",
    "comp_env",
    "comp_on",
    "comp_mix",
    "comp_makeup",
    "gate_thr",
    "gate_range",
    "gate_att",
    "gate_hold",
    "gate_rel",
    "comp_thr",
    "comp_att",
    "comp_hold",
    "comp_rel",
    "comp_knee",
    "comp_auto",
    "gate_key_src",
    "gate_filter_type",
    "gate_filter_freq",
    "comp_key_src",
    "comp_filter_type",
    "comp_filter_freq",
    "wing:eq_bands",
    "wing:eq_types",
    "eq1_gain",
    "eq7_gain",
    "eq7_freq",
    "eq7_q",
    "eq7_type",
    "eq8_gain",
    "eq8_freq",
    "eq8_q",
    "eq8_type",
    "eq1_type",
    "eq2_type",
    "eq3_type",
    "eq4_type",
    "eq5_type",
    "eq6_type",
    "eq1_freq",
    "eq1_q",
    "eq2_gain",
    "eq2_freq",
    "eq2_q",
    "eq3_gain",
    "eq3_freq",
    "eq3_q",
    "eq4_gain",
    "eq4_freq",
    "eq4_q",
    "eq5_gain",
    "eq5_freq",
    "eq5_q",
    "eq6_gain",
    "eq6_freq",
    "eq6_q",
    "send1_level",
    "send1_tap",
    "send2_tap",
    "send3_tap",
    "send4_tap",
    "send5_tap",
    "send6_tap",
    "send7_tap",
    "send8_tap",
    "send9_tap",
    "send10_tap",
    "send11_tap",
    "send12_tap",
    "send13_tap",
    "send14_tap",
    "send15_tap",
    "send16_tap",
    "send1_on",
    "send1_pan",
    "send2_level",
    "send2_on",
    "send2_pan",
    "send3_level",
    "send3_on",
    "send3_pan",
    "send4_level",
    "send4_on",
    "send4_pan",
    "send5_level",
    "send5_on",
    "send5_pan",
    "send6_level",
    "send6_on",
    "send6_pan",
    "send7_level",
    "send7_on",
    "send7_pan",
    "send8_level",
    "send8_on",
    "send8_pan",
    "send9_level",
    "send9_on",
    "send9_pan",
    "send10_level",
    "send10_on",
    "send10_pan",
    "send11_level",
    "send11_on",
    "send11_pan",
    "send12_level",
    "send12_on",
    "send12_pan",
    "send13_level",
    "send13_on",
    "send13_pan",
    "send14_level",
    "send14_on",
    "send14_pan",
    "send15_level",
    "send15_on",
    "send15_pan",
    "send16_level",
    "send16_on",
    "send16_pan",
];

pub(crate) const RANGES: &[(&str, f32, f32)] = &[
    ("gate_mode", 0., 13.),
    ("comp_mode", 0., 18.),
    (inserts::PRE_SLOT, 0., 16.),
    (inserts::WEIGHT, inserts::WEIGHT_DB.0, inserts::WEIGHT_DB.1),
    ("gate_key_src", 0., sidechain::MAX_CHANNEL_SOURCE),
    ("comp_key_src", 0., sidechain::MAX_SOURCE),
    ("gate_filter_type", 0., 4.),
    ("comp_filter_type", 0., 4.),
    ("color", 1.0, 18.0),
    ("hpf_freq", 20.0, 2000.0),
    ("hpf_slope", 0., 3.),
    ("gain", -3., 45.5),
    ("gate_range", 3.0, 60.0),
    ("gate_att", 0.0, 120.0),
    ("gate_hold", 1.0, 1000.0),
    ("gate_rel", 4.0, 4000.0),
    ("comp_att", 0.0, 120.0),
    ("comp_hold", 1.0, 200.0),
    ("comp_rel", 4.0, 4000.0),
    ("comp_makeup", -6.0, 12.0),
    ("comp_knee", 0.0, 5.0),
    ("eq1_type", 0.0, 15.0),
    ("eq1_freq", 20.0, 20000.0),
    ("eq6_freq", 20.0, 20000.0),
    ("eq1_q", 0.442, 10.0),
    ("eq2_q", 0.442, 10.0),
    ("eq3_q", 0.442, 10.0),
    ("eq4_q", 0.442, 10.0),
    ("eq5_q", 0.442, 10.0),
    ("eq6_q", 0.442, 10.0),
    ("send1_level", -144.0, 10.0),
    ("send2_level", -144.0, 10.0),
    ("send3_level", -144.0, 10.0),
    ("send4_level", -144.0, 10.0),
    ("send5_level", -144.0, 10.0),
    ("send6_level", -144.0, 10.0),
    ("send7_level", -144.0, 10.0),
    ("send8_level", -144.0, 10.0),
    ("send9_level", -144.0, 10.0),
    ("send10_level", -144.0, 10.0),
    ("send11_level", -144.0, 10.0),
    ("send12_level", -144.0, 10.0),
    ("send13_level", -144.0, 10.0),
    ("send14_level", -144.0, 10.0),
    ("send15_level", -144.0, 10.0),
    ("send16_level", -144.0, 10.0),
];

// Approximate display RGB sampled from manual 3.0.5-1, p.190. IDs/names are native.
pub(crate) const SWATCHES: [openfader_core::params::ParamSwatch; 12] = [
    openfader_core::params::ParamSwatch {
        value: 1.,
        label: "Gray blue",
        rgb: Some(0xa5e1ec),
    },
    openfader_core::params::ParamSwatch {
        value: 2.,
        label: "Medium blue",
        rgb: Some(0x41f2fc),
    },
    openfader_core::params::ParamSwatch {
        value: 3.,
        label: "Dark blue",
        rgb: Some(0x40b5eb),
    },
    openfader_core::params::ParamSwatch {
        value: 4.,
        label: "Turquoise",
        rgb: Some(0x25fdf0),
    },
    openfader_core::params::ParamSwatch {
        value: 5.,
        label: "Green",
        rgb: Some(0x00f130),
    },
    openfader_core::params::ParamSwatch {
        value: 6.,
        label: "Olive green",
        rgb: Some(0xc3dd3b),
    },
    openfader_core::params::ParamSwatch {
        value: 7.,
        label: "Yellow",
        rgb: Some(0xfdf001),
    },
    openfader_core::params::ParamSwatch {
        value: 8.,
        label: "Orange",
        rgb: Some(0xfc8d31),
    },
    openfader_core::params::ParamSwatch {
        value: 9.,
        label: "Red",
        rgb: Some(0xfd3134),
    },
    openfader_core::params::ParamSwatch {
        value: 10.,
        label: "Coral",
        rgb: Some(0xff926b),
    },
    openfader_core::params::ParamSwatch {
        value: 11.,
        label: "Pink",
        rgb: Some(0xfc9ffa),
    },
    openfader_core::params::ParamSwatch {
        value: 12.,
        label: "Mauve",
        rgb: Some(0xa48dff),
    },
];

// Firmware 3.1 has eighteen colours in this order.
pub(crate) const SWATCHES_18: [openfader_core::params::ParamSwatch; 18] = [
    openfader_core::params::ParamSwatch {
        value: 1.,
        label: "Grey blue",
        rgb: Some(0xa5e1ec),
    },
    openfader_core::params::ParamSwatch {
        value: 2.,
        label: "Medium blue",
        rgb: Some(0x41f2fc),
    },
    openfader_core::params::ParamSwatch {
        value: 3.,
        label: "Dark blue",
        rgb: Some(0x40b5eb),
    },
    openfader_core::params::ParamSwatch {
        value: 4.,
        label: "Turquoise",
        rgb: Some(0x25fdf0),
    },
    openfader_core::params::ParamSwatch {
        value: 5.,
        label: "Green",
        rgb: Some(0x00f130),
    },
    openfader_core::params::ParamSwatch {
        value: 6.,
        label: "Olive green",
        rgb: Some(0xc3dd3b),
    },
    openfader_core::params::ParamSwatch {
        value: 7.,
        label: "Yellow",
        rgb: Some(0xfdf001),
    },
    openfader_core::params::ParamSwatch {
        value: 8.,
        label: "Brown",
        rgb: Some(0x9b5a32),
    },
    openfader_core::params::ParamSwatch {
        value: 9.,
        label: "Red",
        rgb: Some(0xfd3134),
    },
    openfader_core::params::ParamSwatch {
        value: 10.,
        label: "Coral",
        rgb: Some(0xff926b),
    },
    openfader_core::params::ParamSwatch {
        value: 11.,
        label: "Magenta",
        rgb: Some(0xff4fd8),
    },
    openfader_core::params::ParamSwatch {
        value: 12.,
        label: "Purple",
        rgb: Some(0xa48dff),
    },
    openfader_core::params::ParamSwatch {
        value: 13.,
        label: "Orange",
        rgb: Some(0xfc8d31),
    },
    openfader_core::params::ParamSwatch {
        value: 14.,
        label: "Light blue",
        rgb: Some(0x7fd4ff),
    },
    openfader_core::params::ParamSwatch {
        value: 15.,
        label: "Salmon",
        rgb: Some(0xff9b82),
    },
    openfader_core::params::ParamSwatch {
        value: 16.,
        label: "Teal",
        rgb: Some(0x00b3a0),
    },
    openfader_core::params::ParamSwatch {
        value: 17.,
        label: "Dark grey",
        rgb: Some(0x535b63),
    },
    openfader_core::params::ParamSwatch {
        value: 18.,
        label: "Light grey",
        rgb: Some(0xc7ccd1),
    },
];

pub(crate) async fn color_count(session: &std::sync::Arc<openfader_transport::OscSession>) -> u8 {
    let Ok(defs) = crate::native::read_definitions(session, "/ch/1").await else {
        return 12;
    };
    let Some(def) = crate::native::child(&defs, "col") else {
        return 12;
    };
    match def.kind {
        crate::native::Kind::Integer { max: 18, .. } => 18,
        _ => 12,
    }
}

pub(crate) fn capabilities() -> &'static [&'static str] {
    static CAPS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    CAPS.get_or_init(|| {
        let mut ids = CAPABILITIES.to_vec();
        for def in sends::definitions()
            .iter()
            .chain(filters::DEFS)
            .chain(source::DEFS)
            .chain(inserts::DEFS)
            .chain(sidechain::DEFS)
        {
            if !ids.contains(&def.id) {
                ids.push(def.id);
            }
        }
        ids
    })
}

/// The legacy selector table comes from a 3.0 schema; later or
/// unrecognized firmware must use the live native descriptor instead.
pub(crate) fn has_legacy_dynamics_selectors(firmware: &str) -> bool {
    firmware
        .strip_prefix("3.0")
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(['.', '-', '+', ' ']))
}

/// What a mixer with this firmware offers.
pub(crate) fn capabilities_for(firmware: &str) -> &'static [&'static str] {
    if has_legacy_dynamics_selectors(firmware) {
        capabilities()
    } else {
        capabilities_without_legacy_dynamics_selectors()
    }
}

impl WingDriver {
    /// Firmware 3.0 has a fixed compressor on the aux strips, with settings of
    /// its own. Later firmware lets them load the same models as a channel.
    pub fn extra_param_strips(&self, param: &str) -> Vec<StripId> {
        let compressor = matches!(param, crate::mapping::COMP_LOADED | sidechain::COMP_LISTEN)
            || param.starts_with("comp_") && !matches!(param, "comp_on" | "comp_mode");
        let link = self.link.read().unwrap();
        if !compressor
            || !link
                .as_ref()
                .is_some_and(|link| !has_legacy_dynamics_selectors(&link.info.firmware))
        {
            return Vec::new();
        }
        crate::mapping::TOPOLOGY
            .iter()
            .filter(|family| family.kind == StripKind::Ret)
            .flat_map(|family| family.first..family.first + family.count)
            .map(|strip| StripId(strip as u16))
            .filter(|strip| crate::mapping::mapping(*strip, param).is_ok())
            .collect()
    }
}

/// Version 3.1 changes dynamics model option identities and ordering.
/// Until the curated selector has a live-DD descriptor, use the native browser.
pub(crate) fn capabilities_without_legacy_dynamics_selectors() -> &'static [&'static str] {
    static CAPS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    CAPS.get_or_init(|| {
        capabilities()
            .iter()
            .copied()
            .filter(|id| !matches!(*id, "gate_mode" | "comp_mode"))
            .chain([crate::mapping::GATE_LOADED, crate::mapping::COMP_LOADED])
            .collect()
    })
}
