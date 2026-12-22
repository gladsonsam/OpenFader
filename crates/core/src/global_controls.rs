//! Provider-neutral reference global controls, used by the Rust simulation.
//! Providers opt in to individual descriptors and own their wire mapping.
//! Domains follow the directly compiled DL32S app 5.2 table (2026-10-27
//! resource-protocol evidence), not new hardware validation. No routing envelope
//! is treated as a continuous source domain. No talkback-mode wire leaf exists.
use crate::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationValue,
};

#[rustfmt::skip]
pub fn reference_controls() -> Vec<DestinationControl> {
    let mut rows = Vec::new();
    let mut add = |target: &str, id: &str, label: &str, default: f32, choices: Vec<DestinationChoice>, range: Option<DestinationRange>| {
        let (target_label, description) = match target {
            "oscillator" => ("Oscillator", "Shared signal generator. Enabling can produce audio on existing routes; level and routing are independent."),
            "talkback" => ("Talkback", "Shared talkback configuration. Enable supports local Momentary, Latch and Auto gestures. Mode is a local preference, not a mixer parameter."),
            "solo" => ("Solo", "Shared solo-bus configuration. Solo in place can affect the main mix."),
            _ => ("Monitor", "Shared monitor configuration."),
        };
        rows.push(DestinationControl {
            active_when: None, read_only: false, members: Vec::new(),
            revision: Some(0), generation: Some(0), preset: false,
            target: target.into(), target_label: target_label.into(), target_name: None,
            send_slot: None, surface: "global".into(), id: id.into(), label: label.into(),
            gesture: (target == "talkback" && id == "enable").then_some("talkback"),
            tap_tempo: false, switch: None, description: description.into(),
            choices, range, current: Some(DestinationValue { value: default, verified: true }),
        });
    };
    add("solo", "mode", "Solo mode", 2., choices(&["Single", "Multiple inputs", "Multiple inputs and outputs"]), None);
    add("solo", "location", "Solo location", 2., choices(&["Pre fader", "After fader", "PFL inputs / AFL outputs"]), None);
    add("solo", "in_place", "Solo in place", 0., boolean(), None);
    add("solo", "level", "Solo level", 0., vec![], range(-120., 10., "dB", 2));
    add("oscillator", "enable", "Enable", 0., boolean(), None);
    add("oscillator", "level", "Level", -120., vec![], range(-120., 0., "dB", 2));
    let waveforms = ["Pink noise", "White noise", "Sine 100 Hz", "Sine 1 kHz", "Sine 10 kHz", "Variable sine"];
    add("oscillator", "waveform", "Waveform", 0., choices(&waveforms), None);
    add("oscillator", "frequency", "Variable frequency", 100., vec![], range(20., 20000., "Hz", 2));
    // Confirmed physical/USB families, None and generator only. Do not offer
    // Dante, matrix or every integer in the compiled 0..17000 envelope.
    let mut sources = vec![DestinationChoice { value: 0., label: "None".into() }];
    for (base, label) in [(1000, "Mic Pre"), (2000, "USB")] {
        for index in 0..32 {
            sources.push(DestinationChoice { value: (base + index) as f32, label: format!("{label} {}", index + 1) });
        }
    }
    sources.push(DestinationChoice { value: 17000., label: "Oscillator".into() });
    add("talkback", "source", "Source", 1031., sources, None);
    add("talkback", "enable", "Enable (latch)", 0., boolean(), None);
    add("talkback", "level", "Level", 0., vec![], range(-120., 10., "dB", 2));
    add("talkback", "assign_lr", "Assign Main LR", 0., boolean(), None);
    for (family, label, count) in [("aux", "Aux", 8), ("subgroup", "Subgroup", 6)] {
        for index in 1..=count {
            add("talkback", &format!("assign_{family}_{index}"), &format!("Assign {label} {index}"), 0., boolean(), None);
        }
    }
    add("monitor", "lr_defeat", "LR to Monitors", 0., choices(&["On", "Off"]), None);
    add("monitor", "level", "Monitor level", 0., vec![], range(-120., 10., "dB", 2));
    add("monitor", "delay_enable", "Delay enable", 1., boolean(), None);
    // Native monitor binding and two-way UI conversions establish metres:
    // feet = m * 3.28083992; milliseconds = 1000*m/(331+0.6*temperatureC).
    // Compiled evidence 2026-10-27; live write/readback remains separate proof.
    add("monitor", "distance", "Delay distance", 0., vec![], range(0., 115.85, "m", 3));
    rows
}
fn choices(labels: &[&str]) -> Vec<DestinationChoice> {
    labels
        .iter()
        .enumerate()
        .map(|(value, label)| DestinationChoice {
            value: value as f32,
            label: (*label).into(),
        })
        .collect()
}
fn boolean() -> Vec<DestinationChoice> {
    choices(&["Off", "On"])
}
fn range(min: f32, max: f32, unit: &str, decimals: u8) -> Option<DestinationRange> {
    Some(DestinationRange {
        min,
        max,
        unit: unit.into(),
        decimals,
        step: None,
    })
}
