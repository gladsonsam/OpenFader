//! Provider capabilities, engineering ranges and presentation catalogue.
use crate::Dl32sDriver;
use openfader_core::params::{
    ParamChoice, ParamCondition, ParamPresentation, ParamSwatch, ParamSymbol,
};

const fn symbol(value: f32, label: &'static str, symbol: &'static str) -> ParamSymbol {
    ParamSymbol {
        value,
        label,
        symbol,
    }
}

const fn swatch(value: f32, label: &'static str, rgb: Option<u32>) -> ParamSwatch {
    ParamSwatch { value, label, rgb }
}

const fn choice(value: f32, label: &'static str) -> ParamChoice {
    ParamChoice { value, label }
}

const fn when_equals(id: &'static str, value: f32) -> Option<ParamCondition> {
    Some(ParamCondition::Equals { id, value })
}

const PLAIN: ParamPresentation = ParamPresentation {
    id: "",
    when: None,
    choices: &[],
    value_labels: &[],
    limiter_value: None,
    hidden: false,
    curve: None,
};

/// Wave-1+2 canonical surface: every id below names a DL32S leaf whose
/// position was confirmed on hardware AND whose value domain was confirmed
/// live — by the read-only push-cache survey (varied values prove the desk
/// stores the domain) or by write+relay with net-zero restore 2026-10-20.
/// See DL32S protocol notes and the `verified` flags in [`crate::addrs`].
///
/// Deliberately absent (reachable only by raw table key for experts):
/// - `gate_mode`: native CH7 Modern=0/Vintage=1 verified with independent
///   readback and exact restore on 2026-10-25. Vintage uses discrete
///   attack/release controls; modern timing units must not be assumed.
/// - `eq_mode` labels remain unverified. Compressor model/knee enums,
///   Modern ranges and Vintage selections verified on CH7, 2026-10-25;
///   native inf:1 is wire value 101 (see provider presentations).
/// - `eqN_type` — all four bands carry a leading type word (offsets
///   34/38/42/46). Raw 2 = Bell, 3 = LowShelf, 4 = HighShelf verified live
///   on B1/B4 (CH7 write+relay, net-zero restored 2026-10-24); native 0/1/5
///   meanings unverified, values relay exact, no Rust canonical remap
///   (frontend translates presentation LowShelf canonical 1 <-> native 3).
/// - Mute/subgroup membership uses engine group commands rather than strip
///   caps; VCA/View membership uses the advertised assignment bool leaves.
/// - `source_a`/`source_b` — opaque native routing IDs (1000+/2000+).
///   Provider-labelled physical/USB routing IDs; unknown IDs remain opaque.
/// - `source_select` — native A/B selector, 0/1, exposed as a provider row.
/// - `sendN_tap`/`sendN_grpon`/`sendN_on` — no confirmed leaf (the desk is
///   silent; the UI collapses them, never faked). The send switch is
///   `sendN_mute`.
/// - `hpf_slope` — reads constant 2, meaning inferred.
///
/// Return/FX-return/VCA applicability is resolved separately by `strips::scopes`
/// from the native compiled schemas. Those additions are statically confirmed;
/// input hardware evidence below does not certify the new families live.
///
/// Per-provider caps ranges ride `param_range_overrides` (documented
/// modern-DL32S bounds, see `DL32S_RANGE_OVERRIDES`); the canonical
/// catalogue is untouched.
pub const DL32S_CAPABILITIES: &[&str] = &[
    "fader",
    "mute",
    "name",
    "pan",
    "gain",
    "phantom",
    "trim",
    "source_a",
    "source_b",
    "source_select",
    "polarity",
    "hpf_on",
    "hpf_freq",
    "lr_assign",
    "dca1_assign",
    "dca2_assign",
    "dca3_assign",
    "dca4_assign",
    "dca5_assign",
    "dca6_assign",
    "view1_assign",
    "view2_assign",
    "view3_assign",
    "view4_assign",
    "view5_assign",
    "view6_assign",
    "link",
    "color",
    "icon",
    "gate_on",
    "gate_thr",
    "gate_att",
    "gate_mode",
    "gate_rel",
    "gate_range",
    "gate_hold",
    "comp_on",
    "comp_mode",
    "comp_thr",
    "comp_ratio",
    "comp_knee",
    "comp_att",
    "comp_rel",
    "comp_makeup",
    "eq_on",
    "eq_mode",
    "eq1_gain",
    "eq1_freq",
    "eq1_q",
    "eq1_type",
    "eq2_gain",
    "eq2_freq",
    "eq2_q",
    "eq2_type",
    "eq3_gain",
    "eq3_freq",
    "eq3_q",
    "eq3_type",
    "eq4_gain",
    "eq4_freq",
    "eq4_q",
    "eq4_type",
    "aux1_level",
    "aux1_mute",
    "aux2_level",
    "aux2_mute",
    "aux3_level",
    "aux3_mute",
    "aux4_level",
    "aux4_mute",
    "aux5_level",
    "aux5_mute",
    "aux6_level",
    "aux6_mute",
    "aux7_level",
    "aux7_mute",
    "aux8_level",
    "aux8_mute",
    "fx1_level",
    "fx1_mute",
    "fx2_level",
    "fx2_mute",
    "fx3_level",
    "fx3_mute",
    "fx4_level",
    "fx4_mute",
    "send1_level",
    "send1_mute",
    "send1_pan",
    "send2_level",
    "send2_mute",
    "send2_pan",
    "send3_level",
    "send3_mute",
    "send3_pan",
    "send4_level",
    "send4_mute",
    "send4_pan",
    "send5_level",
    "send5_mute",
    "send5_pan",
    "send6_level",
    "send6_mute",
    "send6_pan",
    "send7_level",
    "send7_mute",
    "send7_pan",
    "send8_level",
    "send8_mute",
    "send8_pan",
    "send9_level",
    "send9_mute",
    "send10_level",
    "send10_mute",
    "send11_level",
    "send11_mute",
    "send12_level",
    "send12_mute",
];

// Native row-major stock table. Clear is separate from the crossed-circle
// stock icon. Endpoints, keyboard and clear verified on CH7, 2026-10-26.
static DL32S_ICON_SYMBOLS: &[ParamSymbol] = &[
    symbol(0.0, "Clear image", "none"),
    symbol(1000.0, "Kick drum", "kick"),
    symbol(1001.0, "Snare drum", "snare"),
    symbol(1002.0, "Tom drum", "tom"),
    symbol(1003.0, "Hi-hat", "hihat"),
    symbol(1004.0, "Cymbals", "cymbals"),
    symbol(1005.0, "Drum kit", "drumkit"),
    symbol(1006.0, "Cowbell", "cowbell"),
    symbol(1007.0, "Bass guitar 1", "bass1"),
    symbol(1008.0, "Bass guitar 2", "bass2"),
    symbol(1009.0, "Guitar 1", "guitar1"),
    symbol(1010.0, "Guitar 2", "guitar2"),
    symbol(1011.0, "Guitar 3", "guitar3"),
    symbol(1012.0, "Acoustic guitar 1", "acoustic1"),
    symbol(1013.0, "Acoustic guitar 2", "acoustic2"),
    symbol(1014.0, "Bowed strings 1", "strings1"),
    symbol(1015.0, "Bowed strings 2", "strings2"),
    symbol(1016.0, "Trumpet", "trumpet"),
    symbol(1017.0, "Grand piano", "piano"),
    symbol(1018.0, "Keyboards", "keyboards"),
    symbol(1019.0, "Synthesizer", "synth"),
    symbol(1020.0, "Amplifier", "amp"),
    symbol(1021.0, "Vocalist 1", "vocal1"),
    symbol(1022.0, "Vocalist 2", "vocal2"),
    symbol(1023.0, "Vocal group", "group"),
    symbol(1024.0, "Phone", "phone"),
    symbol(1025.0, "Wedge monitor 1", "wedge"),
    symbol(1026.0, "Wedge monitor 2", "wedges"),
    symbol(1027.0, "Mixer", "mixer"),
    symbol(1028.0, "Arches", "arches"),
    symbol(1029.0, "Clock", "clock"),
    symbol(1030.0, "PA speakers", "pa"),
    symbol(1031.0, "Speaker", "speaker"),
    symbol(1032.0, "Crossed circle", "prohibited"),
];

// Native input palette order; CH7 endpoints and None verified 2026-10-26.
static DL32S_COLOR_SWATCHES: &[ParamSwatch] = &[
    swatch(-1.0, "None", None),
    swatch(0.0, "Pink", Some(0xed1176)),
    swatch(1.0, "Coral", Some(0xf16464)),
    swatch(2.0, "Red", Some(0xee3b25)),
    swatch(3.0, "Orange", Some(0xf56522)),
    swatch(4.0, "Amber", Some(0xffb52d)),
    swatch(5.0, "Gold", Some(0xffd100)),
    swatch(6.0, "Yellow", Some(0xf9ef42)),
    swatch(7.0, "Lime", Some(0xa8d25d)),
    swatch(8.0, "Green", Some(0x54bf79)),
    swatch(9.0, "Mint", Some(0x8fd3b2)),
    swatch(10.0, "Teal", Some(0x22bcb5)),
    swatch(11.0, "Cyan", Some(0x65cee3)),
    swatch(12.0, "Sky blue", Some(0x1baed1)),
    swatch(13.0, "Blue", Some(0x357dbe)),
    swatch(14.0, "Lavender", Some(0xa782ba)),
    swatch(15.0, "Purple", Some(0x9156a5)),
    swatch(16.0, "White", Some(0xffffff)),
];

/// Canonical id -> documented modern-DL32S `(min, max)`, served through
/// [`MixerDriver::param_range_overrides`](openfader_core::MixerDriver::param_range_overrides).
/// Provenance per entry (control reference guide 5.1 unless noted):
/// - `gain 0..60`: p90 mic/balanced slider (CH7 MicPre 0 observed on the desk).
/// - `trim -40..+20`: p91.
/// - `hpf_freq 20..700`: p103 Modern EQ; CH7 endpoints desk-verified with
///   independent readback and restore 2026-10-25.
/// - `gate_att 0.1..300`, `gate_hold 0..5000`, `gate_rel 50..3000` ms,
///   `gate_range 0..60` dB: CH7 endpoints independently read and
///   restored on the desk 2026-10-25. Vintage timing selections share these values.
/// - `gate_mode 0..1`: CH7 Modern/Vintage selector verified on the desk with
///   independent readback and restore 2026-10-25 (canonical has five modes).
/// - `eqN_q 0.5..16`: p103 Modern EQ (all four bands).
/// - `comp_thr -80..0`: p112 Modern compressor.
/// - `comp_makeup 0..20`: p112 Modern compressor gain.
///
/// EQ gains need no entry (canonical already documents ±15 per p103);
/// `gate_thr` needs none (canonical already -80..0 per p112).
static DL32S_RANGE_OVERRIDES: &[(&str, f32, f32)] = &[
    ("icon", 0.0, 1032.0), // 0 clears; stock symbols use 1000..1032
    ("color", -1.0, 16.0), // None plus 17 desk swatches; CH7 verified 2026-10-26
    ("gain", 0.0, 60.0),
    ("trim", -40.0, 20.0),
    ("hpf_freq", 20.0, 700.0),
    ("gate_mode", 0.0, 1.0),
    ("gate_att", 0.1, 300.0),
    ("gate_hold", 0.0, 5000.0),
    ("gate_rel", 50.0, 3000.0),
    ("gate_range", 0.0, 60.0),
    ("eq1_q", 0.5, 16.0),
    ("eq2_q", 0.5, 16.0),
    ("eq3_q", 0.5, 16.0),
    ("eq4_q", 0.5, 16.0),
    ("comp_mode", 0.0, 1.0),
    ("comp_knee", 0.0, 1.0),
    ("comp_att", 0.1, 300.0),
    ("comp_rel", 50.0, 3000.0),
    ("comp_ratio", 1.0, 101.0), // native 101 = inf:1, verified 2026-10-25
    ("comp_thr", -80.0, 0.0),
    ("comp_makeup", 0.0, 20.0),
];

// Input labels from native routing captures (physical, USB, oscillator, None).
// Source labels describe the routed ID, never the destination strip number.
macro_rules! input_source_labels {
    ($($index:literal => $number:literal),+ $(,)?) => {
        &[
            choice(0.0, "None"),
            choice(17000.0, "Oscillator"),
            $(choice((1000 + $index) as f32, concat!("Mic Pre ", $number)),
            choice((2000 + $index) as f32, concat!("USB ", $number)),)+
        ]
    };
}

static DL32S_SOURCE_LABELS: &[ParamChoice] = input_source_labels!(
    0 => 1, 1 => 2, 2 => 3, 3 => 4, 4 => 5, 5 => 6, 6 => 7, 7 => 8,
    8 => 9, 9 => 10, 10 => 11, 11 => 12, 12 => 13, 13 => 14, 14 => 15, 15 => 16,
    16 => 17, 17 => 18, 18 => 19, 19 => 20, 20 => 21, 21 => 22, 22 => 23, 23 => 24,
    24 => 25, 25 => 26, 26 => 27, 27 => 28, 28 => 29, 29 => 30, 30 => 31, 31 => 32,
);

// A/B slots can each be patched to a preamp or a digital source. Only
// a selected physical preamp exposes gain/phantom, irrespective of slot.
const DL32S_SELECTED_PREAMP: ParamCondition = {
    use ParamCondition::*;
    Any {
        any: &[
            All {
                all: &[
                    Equals {
                        id: "source_select",
                        value: 1.0,
                    },
                    Range {
                        id: "source_a",
                        min: 1000.0,
                        max: 1031.0,
                    },
                ],
            },
            All {
                all: &[
                    Equals {
                        id: "source_select",
                        value: 0.0,
                    },
                    Range {
                        id: "source_b",
                        min: 1000.0,
                        max: 1031.0,
                    },
                ],
            },
        ],
    }
};

// Native CH7 selections, independently read and restored 2026-10-25.
// Unmatched timings retain their exact value; clients must not snap them
// to a named selection merely by displaying this metadata.
static DL32S_PARAM_PRESENTATIONS: &[ParamPresentation] = &[
    ParamPresentation {
        id: "gain",
        hidden: true,
        ..PLAIN
    },
    ParamPresentation {
        id: "gain",
        when: Some(DL32S_SELECTED_PREAMP),
        ..PLAIN
    },
    ParamPresentation {
        id: "phantom",
        hidden: true,
        ..PLAIN
    },
    ParamPresentation {
        id: "phantom",
        when: Some(DL32S_SELECTED_PREAMP),
        ..PLAIN
    },
    ParamPresentation {
        id: "source_a",
        value_labels: DL32S_SOURCE_LABELS,
        ..PLAIN
    },
    ParamPresentation {
        id: "source_b",
        value_labels: DL32S_SOURCE_LABELS,
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_mode",
        choices: &[choice(0.0, "Modern"), choice(1.0, "Vintage")],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_knee",
        choices: &[choice(0.0, "Soft Knee"), choice(1.0, "Hard Knee")],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_att",
        when: when_equals("comp_mode", 1.0),
        choices: &[
            choice(0.1, "Fast"),
            choice(50.0, "Medium"),
            choice(300.0, "Slow"),
        ],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_rel",
        when: when_equals("comp_mode", 1.0),
        choices: &[
            choice(50.0, "Fast"),
            choice(500.0, "Medium"),
            choice(3000.0, "Slow"),
        ],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_ratio",
        when: when_equals("comp_mode", 1.0),
        choices: &[
            choice(2.0, "2:1"),
            choice(4.0, "4:1"),
            choice(8.0, "8:1"),
            choice(12.0, "12:1"),
            choice(20.0, "20:1"),
        ],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_knee",
        when: when_equals("comp_knee", 1.0),
        curve: Some("hard_knee"),
        choices: &[choice(0.0, "Soft Knee"), choice(1.0, "Hard Knee")],
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_knee",
        when: when_equals("comp_mode", 1.0),
        hidden: true,
        ..PLAIN
    },
    ParamPresentation {
        id: "comp_ratio",
        when: when_equals("comp_mode", 0.0),
        limiter_value: Some(101.0),
        value_labels: &[choice(101.0, "∞:1")],
        ..PLAIN
    },
    ParamPresentation {
        id: "gate_mode",
        choices: &[choice(0.0, "Modern"), choice(1.0, "Vintage")],
        ..PLAIN
    },
    ParamPresentation {
        id: "gate_mode",
        when: when_equals("gate_mode", 0.0),
        curve: Some("gate_attenuation"),
        choices: &[choice(0.0, "Modern"), choice(1.0, "Vintage")],
        ..PLAIN
    },
    ParamPresentation {
        id: "gate_att",
        when: when_equals("gate_mode", 1.0),
        choices: &[
            choice(0.1, "Fast"),
            choice(50.0, "Medium"),
            choice(300.0, "Slow"),
        ],
        ..PLAIN
    },
    ParamPresentation {
        id: "gate_rel",
        when: when_equals("gate_mode", 1.0),
        choices: &[
            choice(50.0, "Fast"),
            choice(500.0, "Medium"),
            choice(3000.0, "Slow"),
        ],
        ..PLAIN
    },
    ParamPresentation {
        id: "gate_range",
        when: when_equals("gate_mode", 1.0),
        hidden: true,
        ..PLAIN
    },
];

impl Dl32sDriver {
    /// Provider rows extend the canonical catalogue with source IDs,
    /// model selection and additional assignment groups. Canonical IDs
    /// retain precedence when a future catalogue adds an equivalent row.
    pub(super) fn metadata_param_defs(&self) -> &'static [openfader_core::params::ParamDef] {
        static DEFS: std::sync::OnceLock<Vec<openfader_core::params::ParamDef>> =
            std::sync::OnceLock::new();
        DEFS.get_or_init(|| {
            let source = |id, max, label| openfader_core::params::ParamDef {
                id,
                kind: openfader_core::params::ParamKind::Enum,
                scope: openfader_core::params::ParamScope::Channel,
                scopes: openfader_core::params::SCOPES_INPUT,
                min: 0.0,
                max,
                unit: "",
                default: openfader_core::params::ParamDefault::Float(0.0),
                label,
            };
            let switch = |id, label, scopes| openfader_core::params::ParamDef {
                id,
                label,
                kind: openfader_core::params::ParamKind::Bool,
                scope: openfader_core::params::ParamScope::Channel,
                scopes,
                min: 0.0,
                max: 1.0,
                unit: "",
                default: openfader_core::params::ParamDefault::Bool(false),
            };
            let mut defs = vec![
                openfader_core::params::ParamDef {
                    id: "eq_mode",
                    kind: openfader_core::params::ParamKind::Enum,
                    scope: openfader_core::params::ParamScope::Channel,
                    scopes: openfader_core::params::SCOPES_EQ,
                    min: 0.0,
                    max: 1.0,
                    unit: "",
                    default: openfader_core::params::ParamDefault::Float(0.0),
                    label: "EQ modern/vintage",
                },
                // Source IDs remain native integers; routing writes are restricted
                // to verified physical-preamp, USB, oscillator and None values.
                source("source_a", u32::MAX as f32, "Input A source ID"),
                source("source_b", u32::MAX as f32, "Input B source ID"),
                source("source_select", 1.0, "Input A/B"),
            ];
            for (id, label) in [
                ("dca5_assign", "VCA 5"),
                ("dca6_assign", "VCA 6"),
                ("view1_assign", "View A"),
                ("view2_assign", "View B"),
                ("view3_assign", "View C"),
                ("view4_assign", "View D"),
                ("view5_assign", "View E"),
                ("view6_assign", "View F"),
            ] {
                defs.push(switch(id, label, openfader_core::params::SCOPES_INPUT));
            }
            for (id, label) in [
                ("send1_mute", "send1 mute"),
                ("send2_mute", "send2 mute"),
                ("send3_mute", "send3 mute"),
                ("send4_mute", "send4 mute"),
                ("send5_mute", "send5 mute"),
                ("send6_mute", "send6 mute"),
                ("send7_mute", "send7 mute"),
                ("send8_mute", "send8 mute"),
                ("send9_mute", "send9 mute"),
                ("send10_mute", "send10 mute"),
                ("send11_mute", "send11 mute"),
                ("send12_mute", "send12 mute"),
            ] {
                defs.push(switch(id, label, openfader_core::params::SCOPES_SEND));
            }
            defs
        })
    }

    /// Documented modern-DL32S engineering-unit ranges (control reference
    /// guide 5.1; mixer firmware 1.6).
    /// Applied over the canonical (X-Air-shaped) catalogue in this
    /// provider's registry only — sim and xair keep canonical ranges.
    /// Every entry below has known units and a direct wire encoding (dB
    /// leaves ride `Encoding::Db`, Hz/unitless leaves ride
    /// `Encoding::Float`); kinds, scopes, labels and defaults are
    /// untouched. Except for the live-verified HPF endpoints and Gate controls
    /// domain noted in `DL32S_RANGE_OVERRIDES`, bounds are documentation-
    /// based (hardware endpoint writes pending); the desk is believed to
    /// clamp outside its maxima.
    /// Deliberately absent (canonical kept, with reason):
    /// - Line-input `-20..40` effective attenuation (p90): no
    ///   input-socket detection exists, so the single mic/balanced `0..60`
    ///   slider is served (CH7 MicPre 0 observed on the desk, consistent); the
    ///   existing wire bound is retained without assuming how the physical
    ///   offset is represented.
    ///
    /// Compressor endpoints, model/knee enums and Vintage choices are
    /// independently hardware-verified on CH7, 2026-10-25. inf:1 is
    /// the finite wire value 101, labelled through presentation metadata.
    /// EQ mode labels and curve semantics remain unverified.
    pub(super) fn metadata_param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        static RANGES: std::sync::OnceLock<Vec<(&'static str, f32, f32)>> =
            std::sync::OnceLock::new();
        RANGES.get_or_init(|| {
            // Send levels take the bounds that the mixer's own fields have, so
            // that a send can be turned off and not only down to -90 dB.
            let levels = DL32S_CAPABILITIES.iter().filter_map(|&id| {
                id.strip_suffix("_level")?;
                let native = crate::input::send_table_key(id);
                let field = crate::addrs::dl32s_inputs().field(native.as_deref().unwrap_or(id));
                let (min, max) = field.ok()?.limits?;
                Some((id, min, max))
            });
            DL32S_RANGE_OVERRIDES.iter().copied().chain(levels).collect()
        })
    }

    pub(super) fn metadata_param_symbols(&self, param: &str) -> &'static [ParamSymbol] {
        if param == "icon" {
            DL32S_ICON_SYMBOLS
        } else {
            &[]
        }
    }

    pub(super) fn metadata_param_text_rules(
        &self,
        param: &str,
    ) -> Option<openfader_core::params::ParamTextRules> {
        (param == "name").then_some(openfader_core::params::ParamTextRules {
            max_utf8_bytes: Some(63),
            allow_empty: true,
            allow_edge_whitespace: false,
        })
    }

    pub(super) fn metadata_param_swatches(&self, param: &str) -> &'static [ParamSwatch] {
        if param == "color" {
            DL32S_COLOR_SWATCHES
        } else {
            &[]
        }
    }

    pub(super) fn metadata_param_presentations(&self) -> &'static [ParamPresentation] {
        static PRESENTATIONS: std::sync::OnceLock<Vec<ParamPresentation>> =
            std::sync::OnceLock::new();
        PRESENTATIONS.get_or_init(|| {
            let mut rows = DL32S_PARAM_PRESENTATIONS.to_vec();
            // The same explicit source domain used by input routing. A/B values
            // are native source identifiers, never channel-index defaults.
            let mut choices = vec![choice(0.0, "None")];
            for (base, label, count) in [
                (1000, "Mic Pre", crate::addrs::INPUT_COUNT),
                (
                    2000,
                    "USB",
                    u32::from(crate::output_routing::USB_SEND_COUNT),
                ),
            ] {
                choices.extend((0..count).map(|index| ParamChoice {
                    value: (base + index) as f32,
                    label: Box::leak(format!("{label} {}", index + 1).into_boxed_str()),
                }));
            }
            choices.push(choice(17000.0, "Oscillator"));
            let choices = Box::leak(choices.into_boxed_slice());
            for id in ["source_a", "source_b"] {
                rows.push(ParamPresentation {
                    id,
                    choices,
                    ..PLAIN
                });
            }
            rows
        })
    }
}
