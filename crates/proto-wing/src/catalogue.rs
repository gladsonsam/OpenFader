//! Static capabilities, engineering ranges and native color identities.
use crate::{filters, inserts, sends, sidechain, source, WingDriver};
use openfader_core::{params::ParamSymbol, StripId, StripKind};

macro_rules! numbered_ids {
    ($prefix:literal, $suffix:literal; $($n:literal),+ $(,)?) => {
        &[$(concat!($prefix, stringify!($n), $suffix)),+]
    };
}
macro_rules! eq_bands {
    ($($n:literal),+ $(,)?) => {
        &[$(concat!("eq", stringify!($n), "_gain"),
            concat!("eq", stringify!($n), "_freq"),
            concat!("eq", stringify!($n), "_q")),+]
    };
}
macro_rules! eq_bands_with_type {
    ($($n:literal),+ $(,)?) => {
        &[$(concat!("eq", stringify!($n), "_gain"),
            concat!("eq", stringify!($n), "_freq"),
            concat!("eq", stringify!($n), "_q"),
            concat!("eq", stringify!($n), "_type")),+]
    };
}
const MUTE_GROUPS: &[&str] = numbered_ids!("_mg", ""; 1, 2, 3, 4, 5, 6, 7, 8);
const DCA_ASSIGN: &[&str] =
    numbered_ids!("dca", "_assign"; 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);

pub(crate) fn ranges() -> &'static [(&'static str, f32, f32)] {
    static RANGES: std::sync::OnceLock<Vec<(&'static str, f32, f32)>> =
        std::sync::OnceLock::new();
    RANGES.get_or_init(|| {
        let mut rows = vec![
            ("gate_mode", 0., 13.),
            ("comp_mode", 0., 18.),
            (inserts::PRE_SLOT, 0., 16.),
            (inserts::WEIGHT, inserts::WEIGHT_DB.0, inserts::WEIGHT_DB.1),
            ("gate_key_src", 0., sidechain::MAX_CHANNEL_SOURCE),
            ("comp_key_src", 0., sidechain::MAX_SOURCE),
            ("gate_filter_type", 0., 4.),
            ("comp_filter_type", 0., 4.),
            ("color", 1.0, 18.0),
            ("icon", 0.0, 999.0),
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
        ];
        rows.extend(
            sends::IDS[..16]
                .iter()
                .map(|id| (id.level, sends::LEVEL_DB[0], sends::LEVEL_DB[1])),
        );
        rows
    })
}

const fn swatch(
    value: f32,
    label: &'static str,
    rgb: u32,
) -> openfader_core::params::ParamSwatch {
    openfader_core::params::ParamSwatch {
        value,
        label,
        rgb: Some(rgb),
    }
}

// Approximate display RGB sampled from manual 3.0.5-1, p.190. IDs/names are native.
pub(crate) const SWATCHES: [openfader_core::params::ParamSwatch; 12] = [
    swatch(1., "Gray blue", 0xa5e1ec),
    swatch(2., "Medium blue", 0x41f2fc),
    swatch(3., "Dark blue", 0x40b5eb),
    swatch(4., "Turquoise", 0x25fdf0),
    swatch(5., "Green", 0x00f130),
    swatch(6., "Olive green", 0xc3dd3b),
    swatch(7., "Yellow", 0xfdf001),
    swatch(8., "Orange", 0xfc8d31),
    swatch(9., "Red", 0xfd3134),
    swatch(10., "Coral", 0xff926b),
    swatch(11., "Pink", 0xfc9ffa),
    swatch(12., "Mauve", 0xa48dff),
];

// Firmware 3.1 has eighteen colours in this order.
pub(crate) const SWATCHES_18: [openfader_core::params::ParamSwatch; 18] = [
    swatch(1., "Grey blue", 0xa5e1ec),
    swatch(2., "Medium blue", 0x41f2fc),
    swatch(3., "Dark blue", 0x40b5eb),
    swatch(4., "Turquoise", 0x25fdf0),
    swatch(5., "Green", 0x00f130),
    swatch(6., "Olive green", 0xc3dd3b),
    swatch(7., "Yellow", 0xfdf001),
    swatch(8., "Brown", 0x9b5a32),
    swatch(9., "Red", 0xfd3134),
    swatch(10., "Coral", 0xff926b),
    swatch(11., "Magenta", 0xff4fd8),
    swatch(12., "Purple", 0xa48dff),
    swatch(13., "Orange", 0xfc8d31),
    swatch(14., "Light blue", 0x7fd4ff),
    swatch(15., "Salmon", 0xff9b82),
    swatch(16., "Teal", 0x00b3a0),
    swatch(17., "Dark grey", 0x535b63),
    swatch(18., "Light grey", 0xc7ccd1),
];

const fn icon(value: f32, label: &'static str, symbol: &'static str) -> ParamSymbol {
    ParamSymbol {
        value,
        label,
        symbol,
    }
}

// Names from the WING icon list (0..999 ranges), checked against the
// WING_Remote-Protocols-3.1-03.pdf icon appendix; only ids with an
// OpenFader symbol are offered.
pub(crate) const ICON_SYMBOLS: &[ParamSymbol] = &[
    icon(0., "Empty", "none"), icon(5., "Faders", "mixer"), icon(6., "FX", "fx"),
    icon(100., "Handheld mic", "vocal1"), icon(102., "Wireless mic", "wireless"),
    icon(107., "Headset mic", "headset"), icon(112., "Choir", "group"),
    icon(114., "Male vocal", "vocal2"),
    icon(200., "Kick in", "kick"), icon(202., "Snare top", "snare"),
    icon(205., "Hi-hat", "hihat"), icon(206., "High tom", "tom"),
    icon(209., "Floor tom", "floor-tom"), icon(210., "Drum kit", "drumkit"),
    icon(211., "Crash cymbal", "crash"), icon(212., "Ride cymbal", "ride"),
    icon(213., "Cowbell", "cowbell"), icon(215., "Congas", "percussion"),
    icon(300., "Electric guitar", "guitar1"), icon(301., "Hollow-body guitar", "guitar2"),
    icon(304., "Acoustic guitar", "acoustic1"), icon(307., "Flying V guitar", "guitar3"),
    icon(308., "Violin", "strings1"), icon(310., "Cello", "cello"),
    icon(312., "Saxophone", "sax"), icon(314., "Trumpet", "trumpet"),
    icon(318., "Flute", "flute"),
    icon(400., "Grand piano", "piano"), icon(402., "Synthesizer", "synth"),
    icon(404., "Keyboard workstation", "keyboards"),
    icon(500., "Guitar amp", "amp"), icon(503., "PA speaker", "pa"),
    icon(506., "Subwoofer", "sub"), icon(507., "Full-range speaker", "speaker"),
    icon(520., "Stage wedge left", "wedge"), icon(521., "Stage wedge right", "wedges"),
    icon(602., "Headphones", "phones"), icon(603., "Talkback", "talkback"),
    icon(605., "Laptop", "laptop"), icon(606., "Media player", "playback"),
    icon(607., "Smartphone", "phone"),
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
        let mut ids: Vec<&'static str> = MUTE_GROUPS.to_vec();
        ids.extend([
            "wing:send_tap",
            "delay_on",
            "wing:delay_unit",
            "wing:delay_value",
            "wing:delay_state",
            "fader",
            "mute",
            "name",
            "color",
            "icon",
            "solo",
            "pan",
            "trim",
            "polarity",
            inserts::PRE_ON,
            inserts::PRE_SLOT,
            inserts::WEIGHT,
            "source",
            "source_select",
        ]);
        ids.extend(DCA_ASSIGN);
        ids.extend([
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
        ]);
        ids.extend(eq_bands_with_type!(7, 8));
        ids.extend(numbered_ids!("eq", "_type"; 1, 2, 3, 4, 5, 6));
        ids.extend(["eq1_freq", "eq1_q"]);
        ids.extend(eq_bands!(2, 3, 4, 5, 6));
        for id in &sends::IDS[..16] {
            ids.extend([id.level, id.on, id.pan, id.tap]);
        }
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
