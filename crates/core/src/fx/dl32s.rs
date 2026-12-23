//! DL32S FX engineering schemas, desk-verified.
//! Anchors: control reference guide 5.1 pp165–172.
//! Defaults seed simulation only; production never fabricates values.
use crate::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch, DestinationValue,
};

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub word: usize,
    pub id: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub unit: &'static str,
    pub integer: bool,
    pub default: f32,
    pub tap: bool,
}
#[derive(Debug)]
pub struct Algorithm {
    pub id: u32,
    pub label: &'static str,
    pub fields: &'static [Field],
}

#[rustfmt::skip]
const fn f(word: usize, id: &'static str, label: &'static str, min: f32, max: f32, unit: &'static str, default: f32) -> Field {
    Field { word, id, label, min, max, unit, integer: false, default, tap: false }
}
#[rustfmt::skip]
const fn int(word: usize, id: &'static str, label: &'static str, min: f32, max: f32, default: f32) -> Field {
    Field { integer: true, ..f(word, id, label, min, max, "", default) }
}
const fn tapped(field: Field) -> Field {
    Field { tap: true, ..field }
}
#[rustfmt::skip]
const fn hf_damping(word: usize, default: f32) -> Field {
    f(word, "hf_damping", "HF Damping", 500.0, 20000.0, "Hz", default)
}
const fn waveform(word: usize, max: f32) -> Field {
    int(word, "waveform", "Waveform", 0.0, max, 0.0)
}
const fn width(word: usize, default: f32) -> Field {
    f(word, "width", "Width", -1.0, 1.0, "", default)
}
const fn rate(min: f32, max: f32, default: f32) -> Field {
    f(1, "rate", "Rate", min, max, "Hz", default)
}
const fn depth(default: f32) -> Field {
    f(2, "depth", "Depth", 0.0, 1.0, "", default)
}
const fn delay_time(word: usize, id: &'static str, label: &'static str) -> Field {
    tapped(f(word, id, label, 10.0, 1600.0, "ms", 250.0))
}
const ATTACK: Field = f(14, "attack", "Attack", 0.0, 1.0, "", 1.0);

/// Reverb rows shared by A2..A10; only the decay range differs.
macro_rules! reverb {
    ($min:expr, $max:expr, $default:expr $(, $extra:expr)?) => {
        &[
            f(2, "predelay", "Predelay", 0.0, 300.0, "ms", 0.0),
            f(3, "decay", "Decay", $min, $max, "s", $default),
            f(4, "diffusion", "Diffusion", 0.0, 10.0, "", 5.0),
            hf_damping(5, 20000.0),
            f(6, "lr_rolloff", "LR Rolloff", 500.0, 20000.0, "Hz", 20000.0),
            f(7, "lr_bass_boost", "LR Bass Boost", -15.0, 15.0, "dB", 0.0),
            f(8, "er_level", "ER Level", -12.0, 12.0, "dB", 0.0),
            f(9, "lr_level", "LR Level", -12.0, 12.0, "dB", 0.0),
            f(10, "mod_depth", "Mod Depth", 0.0, 1.0, "", 0.5),
            f(11, "er_rolloff", "ER Rolloff", 500.0, 20000.0, "Hz", 20000.0),
            f(12, "mod_rate", "Mod Rate", 0.0, 20.0, "Hz", 1.0),
            f(13, "lf_damping", "LF Damping", 20.0, 20000.0, "Hz", 20.0),
            $($extra,)?
        ]
    };
}
/// Delay rows shared by A11..A15 after their tap-tempo time rows.
macro_rules! delay {
    ($($time:expr),+) => {
        &[
            $($time,)+
            f(4, "feedback", "Feedback", 0.0, 100.0, "", 20.0),
            hf_damping(5, 20000.0),
        ]
    };
}
/// Filter rows shared by A23..A25 before their mode-specific rows.
macro_rules! sweep {
    ($($extra:expr),+) => {
        &[
            int(1, "enable", "Enable", 0.0, 1.0, 1.0),
            int(3, "sweep_type", "Sweep type", 0.0, 12.0, 8.0),
            f(4, "upper_frequency", "Upper frequency", 20.0, 20000.0, "Hz", 2700.0),
            f(5, "lower_frequency", "Lower frequency", 20.0, 20000.0, "Hz", 200.0),
            f(6, "upper_q", "Upper Q", 0.1, 16.0, "", 4.0),
            f(7, "lower_q", "Lower Q", 0.1, 16.0, "", 1.0),
            f(8, "upper_gain", "Upper gain", -15.0, 15.0, "dB", 15.0),
            f(9, "lower_gain", "Lower gain", -15.0, 15.0, "dB", 8.0),
            $($extra,)+
        ]
    };
}
/// Chorus rows for A19/A20; only the default voice count differs.
macro_rules! chorus {
    ($voices:expr) => {
        &[
            rate(0.05, 5.0, 0.5),
            depth(0.5),
            f(3, "delay_time", "Delay time", 0.0, 50.0, "ms", 10.0),
            waveform(4, 5.0),
            int(5, "voices", "Voices", 0.0, 3.0, $voices),
            hf_damping(6, 20000.0),
        ]
    };
}

const A2: &[Field] = reverb!(1.0, 3.0, 2.0);
const A3: &[Field] = reverb!(0.1, 1.3, 0.7);
const A4: &[Field] = reverb!(0.5, 2.0, 1.25);
const A5: &[Field] = reverb!(1.0, 3.0, 2.0);
const A6: &[Field] = reverb!(2.0, 6.0, 4.0);
const A7: &[Field] = reverb!(2.0, 6.0, 4.0);
const A8: &[Field] = reverb!(4.0, 10.0, 7.0);
#[rustfmt::skip]
const A9: &[Field] = reverb!(
    2.0,
    6.0,
    4.0,
    f(14, "gate_release", "Gate release", 50.0, 3000.0, "ms", 250.0)
);
const A10: &[Field] = reverb!(0.1, 10.0, 5.05);
const A11: &[Field] = delay!(delay_time(2, "time", "Delay time"));
const A12: &[Field] = delay!(delay_time(2, "time", "Delay time"));
#[rustfmt::skip]
const A13: &[Field] = delay!(delay_time(2, "time_l", "Delay L"), delay_time(3, "time_r", "Delay R"));
#[rustfmt::skip]
const A14: &[Field] = delay!(delay_time(2, "time_l", "Delay L"), delay_time(3, "time_r", "Delay R"));
#[rustfmt::skip]
const A15: &[Field] = delay!(delay_time(2, "time_1", "Delay 1"), delay_time(3, "time_2", "Delay 2"));
#[rustfmt::skip]
const A16: &[Field] = &[
    rate(0.02, 10.0, 1.0),
    depth(1.0),
    waveform(3, 4.0),
    f(4, "notch_frequency", "Notch frequency", 500.0, 2000.0, "Hz", 500.0),
    int(5, "filter_number", "Filter number", 2.0, 12.0, 12.0),
    f(6, "feedback", "Feedback", -1.0, 1.0, "", 0.0),
    width(7, 0.0),
];
#[rustfmt::skip]
const A17: &[Field] = &[rate(0.02, 10.0, 5.0), depth(0.7), waveform(3, 4.0), width(4, 0.0)];
const A18: &[Field] = &[
    f(1, "mod_depth", "Mod Depth", 0.0, 1.0, "ms", 0.25),
    f(2, "tremolo_depth", "Tremolo depth", 0.0, 1.0, "", 0.7),
    f(3, "acceleration", "Acceleration", 0.0, 1.0, "", 0.25),
    f(4, "rate_high", "Rate high", 0.1, 10.0, "Hz", 6.7),
    f(5, "rate_low", "Rate low", 0.1, 10.0, "Hz", 1.0),
    hf_damping(6, 20000.0),
    f(7, "speed", "Speed", 0.0, 1.0, "", 0.0),
    width(8, 0.7),
];
const A19: &[Field] = chorus!(2.0);
const A20: &[Field] = chorus!(3.0);
const A21: &[Field] = &[
    rate(0.05, 5.0, 0.2),
    depth(0.2),
    f(3, "delay_time", "Delay time", 0.0, 10.0, "ms", 0.0),
    waveform(4, 4.0),
    f(5, "feedback", "Feedback", -1.0, 1.0, "", 0.69),
    hf_damping(6, 20000.0),
    width(7, 0.0),
];
const A22: &[Field] = &[
    rate(0.05, 5.0, 0.5),
    depth(0.1),
    tapped(f(3, "delay_time", "Delay time", 60.0, 1600.0, "ms", 500.0)),
    waveform(4, 4.0),
    f(5, "feedback", "Feedback", 0.0, 1.0, "", 0.2),
    hf_damping(6, 4000.0),
    width(7, 0.0),
];
const A23: &[Field] = sweep!(ATTACK, f(15, "position", "Position", 0.0, 1.0, "", 0.0));
#[rustfmt::skip]
const A24: &[Field] = sweep!(
    f(10, "auto_upper_level", "Auto upper level", -80.0, 0.0, "dB", -21.0),
    f(11, "auto_lower_level", "Auto lower level", -80.0, 0.0, "dB", -40.0),
    ATTACK
);
const A25: &[Field] = sweep!(
    f(12, "rate", "Rate", 0.02, 10.0, "Hz", 1.0),
    waveform(13, 5.0),
    ATTACK
);
#[rustfmt::skip]
pub const ALGORITHMS: &[Algorithm] = &[
    Algorithm { id: 2, label: "Plate Reverb", fields: A2 },
    Algorithm { id: 3, label: "Ambience Reverb", fields: A3 },
    Algorithm { id: 4, label: "Small Room Reverb", fields: A4 },
    Algorithm { id: 5, label: "Medium Room Reverb", fields: A5 },
    Algorithm { id: 6, label: "Large Room Reverb", fields: A6 },
    Algorithm { id: 7, label: "Hall Reverb", fields: A7 },
    Algorithm { id: 8, label: "Cathedral Reverb", fields: A8 },
    Algorithm { id: 9, label: "Gated Reverb", fields: A9 },
    Algorithm { id: 10, label: "Spring Reverb", fields: A10 },
    Algorithm { id: 11, label: "Mono Delay", fields: A11 },
    Algorithm { id: 12, label: "Tape Echo Delay", fields: A12 },
    Algorithm { id: 13, label: "Stereo Delay", fields: A13 },
    Algorithm { id: 14, label: "Ping Pong Delay", fields: A14 },
    Algorithm { id: 15, label: "Multi Tap Delay", fields: A15 },
    Algorithm { id: 16, label: "Phaser", fields: A16 },
    Algorithm { id: 17, label: "Tremolo", fields: A17 },
    Algorithm { id: 18, label: "Rotary", fields: A18 },
    Algorithm { id: 19, label: "Mono Chorus", fields: A19 },
    Algorithm { id: 20, label: "Stereo Chorus", fields: A20 },
    Algorithm { id: 21, label: "Flanger", fields: A21 },
    Algorithm { id: 22, label: "Mod Delay", fields: A22 },
    Algorithm { id: 23, label: "Sweep Filter Manual", fields: A23 },
    Algorithm { id: 24, label: "Sweep Filter Auto", fields: A24 },
    Algorithm { id: 25, label: "Sweep Filter LFO", fields: A25 },
];

// Native selection popover includes None=0, skips internal Generic=1.
static NONE: Algorithm = Algorithm {
    id: 0,
    label: "None",
    fields: &[],
};
pub fn algorithm(id: u32) -> Option<&'static Algorithm> {
    if id == 0 {
        Some(&NONE)
    } else {
        ALGORITHMS.iter().find(|a| a.id == id)
    }
}
impl Field {
    pub fn decode(&self, raw: u32) -> Option<f32> {
        let value = if self.integer {
            raw as f32
        } else {
            f32::from_bits(raw)
        };
        (value.is_finite()
            && (self.min..=self.max).contains(&value)
            && (!self.integer || value.fract() == 0.0))
            .then_some(value)
    }
    pub fn encode(&self, value: f32) -> Option<u32> {
        let raw = if self.integer {
            value as u32
        } else {
            value.to_bits()
        };
        (self.decode(raw) == Some(value)).then_some(raw)
    }
    pub fn choices(&self, algorithm: u32) -> Vec<DestinationChoice> {
        let pairs: Vec<(f32, &str)> = match self.id {
            "waveform" => ["Sine", "Square", "Triangle", "Saw", "Reverse Saw", "Random"]
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i as f32 <= self.max)
                .map(|(i, s)| (i as f32, s))
                .collect(),
            // DLEnums::LOUD_eq supplies exact raw identities. The native
            // formatter collapses several of these labels to “Shelf”.
            "sweep_type" => vec![
                (0.0, "Low pass"),
                (1.0, "High pass"),
                (2.0, "Bell"),
                (3.0, "Low shelf"),
                (4.0, "High shelf"),
                (5.0, "Low shelf, first order"),
                (6.0, "High shelf, first order"),
                (7.0, "Notch"),
                (8.0, "Band pass"),
                (9.0, "Low pass, first order"),
                (10.0, "High pass, first order"),
                (11.0, "Low shelf, variable Q"),
                (12.0, "High shelf, variable Q"),
            ],
            "filter_number" => (2..=12).map(|n| (n as f32, "")).collect(),
            "voices" if algorithm == 19 => vec![(0.0, "One"), (2.0, "Two")],
            "voices" => vec![(1.0, "One"), (3.0, "Two")],
            "width" => vec![(0.0, "Narrow"), (0.7, "Wide")],
            "acceleration" => vec![(0.25, "Slow"), (0.75, "Fast")],
            "speed" => vec![(0.0, "Low"), (1.0, "High")],
            "enable" => vec![(0.0, "Off"), (1.0, "On")],
            _ => Vec::new(),
        };
        pairs
            .into_iter()
            .map(|(value, label)| DestinationChoice {
                value,
                label: if label.is_empty() {
                    format!("{value:.0}")
                } else {
                    label.to_string()
                },
            })
            .collect()
    }
    pub fn control(
        &self,
        slot: u16,
        algorithm: &Algorithm,
        value: Option<f32>,
        revision: u64,
        generation: u64,
    ) -> DestinationControl {
        let mut row = selector(slot, Some(algorithm.id), revision, generation);
        row.id = self.id.to_string();
        row.label = full_name(self.label);
        let native = super::words::native(self.label, &row.label)
            .map_or_else(String::new, |name| format!("{name} on the mixer. "));
        row.description = format!("{native}Changes {} for every route through FX {slot}. Mute, returns and routing are separate controls.", row.label.to_lowercase());
        row.choices = self.choices(algorithm.id);
        row.range = row.choices.is_empty().then(|| DestinationRange {
            min: self.min,
            max: self.max,
            unit: if self.id == "feedback" && (11..=15).contains(&algorithm.id) {
                "%"
            } else {
                self.unit
            }
            .to_string(),
            decimals: if self.integer || matches!(self.unit, "ms" | "Hz") {
                0
            } else {
                2
            },
            step: None,
        });
        row.tap_tempo = self.tap;
        row.switch = (self.id == "enable").then_some(DestinationSwitch::On);
        row.current = value.map(|value| DestinationValue {
            value,
            verified: true,
        });
        row
    }
}

/// Name of a parameter in full words.
pub fn full_name(name: &str) -> String {
    super::words::words(name, WORDS)
}

#[rustfmt::skip]
const WORDS: &super::words::Words = &[
    ("Delay L", "Delay left"),
    ("Delay R", "Delay right"),
    ("ER Level", "Early level"),
    ("ER Rolloff", "Early high cut"),
    ("HF Damping", "High damping"),
    ("LF Damping", "Low damping"),
    ("LR Bass Boost", "Late bass boost"),
    ("LR Level", "Late level"),
    ("LR Rolloff", "Late high cut"),
    ("Mod Depth", "Modulation depth"),
    ("Mod Rate", "Modulation rate"),
    ("Predelay", "Pre-delay"),
];

pub fn selector(
    slot: u16,
    current: Option<u32>,
    revision: u64,
    generation: u64,
) -> DestinationControl {
    DestinationControl {
        active_when: None,
        read_only: false,
        target: format!("fx/{slot:02}"), target_label: format!("FX {slot}"),
        target_name: current.and_then(algorithm).map(|a| a.label.to_string()),
        id: "algorithm".to_string(), label: "Effect".to_string(), surface: "fx".to_string(),
        description: format!("Changes the effect for every route through FX {slot}. The mixer may reset effect parameters. Fresh readback is required before editing."),
        choices: std::iter::once(&NONE).chain(ALGORITHMS.iter())
            .map(|a| DestinationChoice { value: a.id as f32, label: a.label.to_string() }).collect(),
        range: None, current: current.filter(|id| algorithm(*id).is_some()).map(|id| DestinationValue { value: id as f32, verified: true }),
        revision: Some(revision), generation: Some(generation), members: Vec::new(), send_slot: None,
        preset: false, tap_tempo: false, switch: None, gesture: None,
    }
}
