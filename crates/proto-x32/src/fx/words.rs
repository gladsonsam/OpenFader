//! The full words for what the parameter tables shorten.
use super::catalogue::{effect_by_code, param_info, EffectParams};
use openfader_core::fx::words::{self, Words};

/// The bands of a graphic equalizer, which the tables only count.
const BANDS: [&str; 31] = [
    "20", "25", "31.5", "40", "50", "63", "80", "100", "125", "160", "200", "250", "315", "400",
    "500", "630", "800", "1k", "1k25", "1k6", "2k", "2k5", "3k15", "4k", "5k", "6k3", "8k", "10k",
    "12k5", "16k", "20k",
];

/// Name of a parameter in full words.
///
/// ```
/// # use openfader_proto_x32::fx::words::param_words;
/// assert_eq!(param_words("VRM", 1).as_deref(), Some("Reverb delay"));
/// assert_eq!(param_words("DRV2", 5).as_deref(), Some("Low cut A"));
/// assert_eq!(param_words("GEQ", 18).as_deref(), Some("1 kHz"));
/// ```
pub fn param_words(code: &str, par: u8) -> Option<String> {
    if let EffectParams::GraphicEq { dual } = effect_by_code(code)?.params {
        return graphic_eq(dual, par);
    }
    let name = param_info(code, par)?.label;
    let name = match (code, par, name.as_str()) {
        // The document names both sides of these alike. The second is the right one.
        (_, 16, "Echo Feed L") => "Echo Feed R".to_string(),
        (_, 16, "Reflection Gain L") => "Reflection Gain R".to_string(),
        // The feedback of the delay stands beside that of the flanger.
        ("D/FL", _, "Feed") => "Flanger Feedback".to_string(),
        // The frequency the reduction of the highs begins at, not that of the boost.
        ("P1A", 10, _) => "Reduction From".to_string(),
        ("P1A2", 10, _) => "Reduction From A".to_string(),
        ("P1A2", 21, _) => "Reduction From B".to_string(),
        _ => name,
    };
    let (stem, side) = [" A", " B"]
        .iter()
        .find_map(|side| Some((name.strip_suffix(side)?, *side)))
        .unwrap_or((name.as_str(), ""));
    Some(words::words(stem, PARAMETERS) + side)
}

fn graphic_eq(dual: bool, par: u8) -> Option<String> {
    let (row, side) = match par {
        1..=32 if dual => (par, " A"),
        33..=64 if dual => (par - 32, " B"),
        1..=32 => (par, ""),
        _ => return None,
    };
    let name = match BANDS.get(usize::from(row) - 1) {
        Some(band) => words::words(band, &[]),
        None => "Level".to_string(),
    };
    Some(name + side)
}

/// The choices of a parameter in full words.
pub fn choice_words(names: &[&str]) -> Vec<String> {
    words::choices(names, CHOICES)
}

#[rustfmt::skip]
const PARAMETERS: &Words = &[
    ("4 Pole", "Filter slope"),
    ("Accelerate", "Acceleration"),
    ("Active", "On"),
    ("Alt Sel", "High reduction"),
    ("Autorelease", "Auto release"),
    ("Band Solo", "Solo band"),
    ("Bass Freq", "Bass frequency"),
    ("Bass Multi", "Bass multiply"),
    ("Cent", "Fine tune"),
    ("Cent 1", "Fine tune 1"),
    ("Cent 2", "Fine tune 2"),
    ("Delay L", "Delay left"),
    ("Delay R", "Delay right"),
    ("Depth L", "Depth left"),
    ("Depth R", "Depth right"),
    ("Diffuse", "Diffusion"),
    ("ER Left", "Early left"),
    ("ER Level", "Early level"),
    ("ER Right", "Early right"),
    ("Echo Feed L", "Echo feedback left"),
    ("Echo Feed R", "Echo feedback right"),
    ("Echo L", "Echo left"),
    ("Echo R", "Echo right"),
    ("Env. Depth", "Envelope depth"),
    ("Env. Modulation", "Envelope amount"),
    ("Env. Speed", "Envelope speed"),
    ("Even Har", "Even harmonics"),
    ("Factor L", "Factor left"),
    ("Factor R", "Factor right"),
    ("Feed", "Feedback"),
    ("Feed Hi Cut", "Feedback high cut"),
    ("Feed Left", "Feedback left"),
    ("Feed Lo Cut", "Feedback low cut"),
    ("Feed Right", "Feedback right"),
    ("Gain Base", "Base gain"),
    ("Hi Band", "High band"),
    ("Hi Band L", "High band left"),
    ("Hi Band R", "High band right"),
    ("Hi Boost", "High boost"),
    ("Hi Cut", "High cut"),
    ("Hi Freq", "High frequency"),
    ("Hi Gain", "High gain"),
    ("Hi Multiply", "High multiply"),
    ("Hi Shv Freq", "Shelf frequency"),
    ("Hi Shv Gain", "Shelf gain"),
    ("Hi Speed", "High speed"),
    ("Hi Width", "High width"),
    ("LMF Spread", "Low mid spread"),
    ("Lo Att", "Low reduction"),
    ("Lo Band", "Low band"),
    ("Lo Band L", "Low band left"),
    ("Lo Band R", "Low band right"),
    ("Lo Boost", "Low boost"),
    ("Lo Contour", "Low contour"),
    ("Lo Cut", "Low cut"),
    ("Lo Freq", "Low frequency"),
    ("Lo Gain", "Low gain"),
    ("Lo Multiply", "Low multiply"),
    ("Lo Speed", "Low speed"),
    ("Meter Mode", "Meter"),
    ("Mid Freq", "Mid frequency"),
    ("Mod Depth", "Modulation depth"),
    ("Mod Speed", "Modulation speed"),
    ("Mode 1", "Switch 1"),
    ("Mode 2", "Switch 2"),
    ("Mode 3", "Switch 3"),
    ("Mode 4", "Switch 4"),
    ("Modulate", "Modulation"),
    ("Octave -1", "1 octave down"),
    ("Octave -2", "2 octaves down"),
    ("Odd Har", "Odd harmonics"),
    ("Offset L/R", "Offset"),
    ("Pan Base", "Base pan"),
    ("Par 08", "Setting 8"),
    ("Pre Delay", "Pre-delay"),
    ("Reflection Gain L", "Early level left"),
    ("Reflection Gain R", "Early level right"),
    ("Reflection L", "Early left"),
    ("Reflection R", "Early right"),
    ("SBC ON", "Auto balance"),
    ("SBC speed", "Balance speed"),
    ("ST Spread", "Stereo spread"),
    ("Semitone", "Semitones"),
    ("Semitone 1", "Semitones 1"),
    ("Semitone 2", "Semitones 2"),
    ("Setup", "Order"),
    ("Shv Freq", "Shelf frequency"),
    ("Shv Gain", "Shelf gain"),
    ("Shv Q", "Shelf Q"),
    ("Slow", "Rotor speed"),
    ("Stop", "Rotor"),
    ("Type", "Reverb type"),
    ("Xover", "Crossover"),
    ("Xover Slope", "Crossover slope"),
];

#[rustfmt::skip]
const CHOICES: &Words = &[
    ("1/2X", "1/2 crossed"),
    ("1/3X", "1/3 crossed"),
    ("1/4X", "1/4 crossed"),
    ("1X", "1 crossed"),
    ("2/3X", "2/3 crossed"),
    ("2POL", "2-pole"),
    ("3/4X", "3/4 crossed"),
    ("3/8X", "3/8 crossed"),
    ("4POL", "4-pole"),
    ("AMB", "Ambience"),
    ("BP", "Band pass"),
    ("Bd1", "Band 1"),
    ("Bd2", "Band 2"),
    ("Bd3", "Band 3"),
    ("Bd4", "Band 4"),
    ("Bd5", "Band 5"),
    ("COMP", "Compressor"),
    ("FEM", "Female"),
    ("GR", "Reduction"),
    ("HI", "High"),
    ("HP", "High pass"),
    ("LIM", "Limiter"),
    ("LO", "Low"),
    ("LP", "Low pass"),
    ("M", "Mono"),
    ("M/S", "Mid/side"),
    ("MS", "Mid/side"),
    ("NO", "Notch"),
    ("PAR", "Parallel"),
    ("RMP", "Ramp"),
    ("RND", "Random"),
    ("SAW", "Saw up"),
    ("SAW-", "Saw down"),
    ("SBC", "Auto balance"),
    ("SER", "Serial"),
    ("SIN", "Sine"),
    ("SQU", "Square"),
    ("ST", "Stereo"),
    ("TRI", "Triangle"),
    ("X", "Crossed"),
];
