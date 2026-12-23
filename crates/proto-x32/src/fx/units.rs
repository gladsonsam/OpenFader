//! Units of the effect parameters.
//!
//! The protocol tables name a range but no unit. A unit stands here where the
//! manual of the mixer states it or the quantity leaves no other choice. The other
//! parameters show their number alone.

use super::catalogue::FxParamKind;

/// The unit of a parameter, or nothing where it is not known.
pub(super) fn unit(code: &str, label: &str, kind: FxParamKind, min: f32, max: f32) -> &'static str {
    if kind == FxParamKind::Enum {
        let frequency = matches!(quantity(label), "Lo Freq" | "Mid Freq" | "Hi Freq");
        return if frequency { "Hz" } else { "" };
    }
    let log = kind == FxParamKind::Log;
    let percent = max == 100.0 || max == 90.0;
    match quantity(label) {
        "Pre Delay" | "Reverb Delay" | "ER Left" | "ER Right" | "Echo" | "Reflection" | "Delay"
        | "Hold" => "ms",
        "Attack" | "Release" if log => "ms",
        "Time" if max > 100.0 => "ms",
        "Decay" if max > 100.0 => "ms",
        // The decay of the delay with a chamber goes from 1 to 10 without a unit.
        "Decay" if code != "MODD" => "s",
        "Speed" | "Lo Speed" | "Hi Speed" | "Rate" if log => "Hz",
        "Lo Cut" | "Hi Cut" | "Feed Lo Cut" | "Feed Hi Cut" | "Damping" | "Tune" | "Base"
        | "Xover" | "Lo Freq" | "Hi Freq" | "Shv Freq" | "Hi Shv Freq"
            if log =>
        {
            "Hz"
        }
        // The limiting amplifier starts at -20 here, which may be a dial position.
        "Input Gain" if min != -20.0 => "dB",
        "Level" | "Gain" | "Out Gain" | "Lo Gain" | "Hi Gain" | "Hi Shv Gain" | "Threshold"
        | "Band Gain" | "Band Threshold"
            if min < 0.0 =>
        {
            "dB"
        }
        "Shv Gain" | "Knee" => "dB",
        "Phase" => "°",
        "Size" if matches!(code, "RPLT" | "ROOM" | "CHAM") => "m",
        "Resonance" if code == "PHAS" => "%",
        "Mix" | "Depth" | "Feed" | "Feedback" | "Drive" | "ER Level" | "Env. Speed"
        | "Env. Depth" | "Env. Modulation" | "Bass Gain" | "Mid Gain" | "Hi Gain" | "Harmonics"
        | "Zero Fill" | "Octave -1" | "Octave -2" | "Mono Pan" | "Stereo Pan"
            if percent =>
        {
            "%"
        }
        _ => "",
    }
}

/// The label without the side, the voice or the band it belongs to.
fn quantity(label: &str) -> &str {
    let label = [" A", " B", " L", " R", " 1", " 2"]
        .iter()
        .find_map(|end| label.strip_suffix(end))
        .unwrap_or(label);
    match label.strip_prefix("Band ").and_then(|rest| rest.get(2..)) {
        Some("Gain") => "Band Gain",
        Some("Threshold") => "Band Threshold",
        _ => label,
    }
}
