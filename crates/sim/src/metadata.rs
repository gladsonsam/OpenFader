//! Simulation-owned editor choices, independent of hardware driver schemas.
use openfader_core::params::{ParamChoice, ParamPresentation, ParamSwatch, CATALOGUE};
use std::sync::OnceLock;

const fn choices<const N: usize>(labels: [&'static str; N]) -> [ParamChoice; N] {
    let mut rows = [ParamChoice {
        value: 0.0,
        label: "",
    }; N];
    let mut i = 0;
    while i < N {
        rows[i] = ParamChoice {
            value: i as f32,
            label: labels[i],
        };
        i += 1;
    }
    rows
}

const TAPS: &[ParamChoice] = &choices([
    "Input",
    "Pre EQ",
    "Post EQ",
    "Pre fader",
    "Post fader",
    "Group",
]);
const FILTERS: &[ParamChoice] = &choices([
    "Low cut",
    "Low shelf",
    "Bell",
    "Vintage bell",
    "High shelf",
    "High cut",
]);
const GATE: &[ParamChoice] = &choices([
    "Expander 2:1",
    "Gate",
    "Expander 3:1",
    "Expander 4:1",
    "Ducker",
]);
const COMP: &[ParamChoice] = &choices(["Compressor", "Expander"]);
const DETECTOR: &[ParamChoice] = &choices(["Peak", "RMS"]);
const ENVELOPE: &[ParamChoice] = &choices(["Log", "Linear"]);
const INSERT: &[ParamChoice] = &choices([
    "Off", "FX 1", "FX 2", "FX 3", "FX 4", "FX 5", "FX 6", "FX 7", "FX 8",
]);

pub fn presentations() -> &'static [ParamPresentation] {
    static PRESENTATIONS: OnceLock<Vec<ParamPresentation>> = OnceLock::new();
    PRESENTATIONS.get_or_init(|| {
        CATALOGUE
            .iter()
            .filter_map(|def| {
                let id = def.id;
                let options = match id {
                    "gate_mode" => GATE,
                    "comp_mode" => COMP,
                    "comp_det" => DETECTOR,
                    "comp_env" => ENVELOPE,
                    "insert_sel" => INSERT,
                    _ if id.starts_with("eq") && id.ends_with("_type") => FILTERS,
                    _ if id.starts_with("send") && id.ends_with("_tap") => TAPS,
                    _ => return None,
                };
                Some(ParamPresentation {
                    id,
                    when: None,
                    choices: options,
                    value_labels: &[],
                    limiter_value: None,
                    hidden: false,
                    curve: None,
                })
            })
            .collect()
    })
}

pub fn swatches() -> &'static [ParamSwatch] {
    static SWATCHES: OnceLock<Vec<ParamSwatch>> = OnceLock::new();
    SWATCHES.get_or_init(|| {
        [
            ("Red", 0xe2726c),
            ("Orange", 0xcf8258),
            ("Green", 0x6caf83),
            ("Amber", 0xd1a849),
            ("Blue", 0x50aafa),
            ("Violet", 0x9687bf),
            ("Cyan", 0x64b8c6),
            ("Yellow", 0xd9cf75),
            ("Lime", 0xb1b558),
            ("Teal", 0x60a9a6),
            ("Sky", 0x729fbf),
            ("Magenta", 0xc37fa4),
            ("Pink", 0xe5a5bd),
            ("Silver", 0xb3b9bf),
            ("White", 0xf1f2f2),
            ("Grey", 0x909598),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, rgb))| ParamSwatch {
            value: index as f32,
            label,
            rgb: Some(rgb),
        })
        .collect()
    })
}
