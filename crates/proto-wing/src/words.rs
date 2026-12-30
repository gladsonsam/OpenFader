//! Words for the texts with which the console names the choices of a setting.
//! Only the label changes. What is written stays the text of the console.

/// The label of a choice. A text that is not known here shows as it is.
pub(crate) fn choice(value: &str, label: &str) -> String {
    let text = if label.is_empty() { value } else { label };
    if let Some((_, words)) = CHOICES.iter().find(|(name, _)| *name == text) {
        return (*words).to_string();
    }
    numbered(text).unwrap_or_else(|| text.to_string())
}

/// `BUS.3`, `BUS 3` and `CH39` name a strip. `32 CH` and `4-CH` count channels.
fn numbered(text: &str) -> Option<String> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if let Some(count) = text.strip_suffix(" CH").or_else(|| text.strip_suffix("-CH")) {
        if digits(count) {
            let plural = if count == "1" { "" } else { "s" };
            return Some(format!("{count} channel{plural}"));
        }
        if let Some((a, b)) = count.split_once('/').filter(|(a, b)| digits(a) && digits(b)) {
            return Some(format!("{a}/{b} channels"));
        }
    }
    if let Some((out, input)) = text.strip_suffix(" IN").and_then(|t| t.split_once(" OUT / ")) {
        if digits(out) && digits(input) {
            return Some(format!("{out} out, {input} in"));
        }
    }
    let at = text.find(|c: char| c.is_ascii_digit())?;
    let (name, number) = text.split_at(at);
    let name = name.strip_suffix(['.', ' ']).unwrap_or(name);
    let (_, words) = STRIPS.iter().find(|(known, _)| *known == name)?;
    digits(number).then(|| format!("{words} {number}"))
}

const STRIPS: [(&str, &str); 7] = [
    ("CH", "Ch"),
    ("AUX", "Aux"),
    ("BUS", "Bus"),
    ("MAIN", "Main"),
    ("MTX", "Matrix"),
    ("DCA", "DCA"),
    ("MGRP", "Mute group"),
];

#[rustfmt::skip]
const CHOICES: &[(&str, &str)] = &[
    ("OFF", "Off"),
    ("ON", "On"),
    ("ALL", "All"),
    ("AUTO", "Auto"),
    ("NONE", "None"),
    ("CUSTOM", "Custom"),
    // Where a signal is taken.
    ("IN", "Input"),
    ("INPUT", "Input"),
    ("FILT", "After filter"),
    ("FILTER", "After filter"),
    ("PRE", "Pre fader"),
    ("PRE FDR", "Pre fader"),
    ("PREFDR", "Pre fader"),
    ("PRE FADER", "Pre fader"),
    ("POST", "Post fader"),
    ("POST FDR", "Post fader"),
    ("PREEQ", "Pre EQ"),
    ("PRE EQ", "Pre EQ"),
    ("POSTEQ", "Post EQ"),
    ("POST EQ", "Post EQ"),
    ("PRE FLT", "Pre filter"),
    ("POST FLT", "Post filter"),
    ("POST PROC", "After processing"),
    ("POST PROCESSING", "After processing"),
    ("POST INS2", "Post insert"),
    ("DYNAMICS", "Dynamics"),
    ("GATEK", "Gate key"),
    ("DYNK", "Dynamics key"),
    ("DYNXO", "Dynamics crossover"),
    ("PRETAP", "Pre tap"),
    ("TAP 3", "Tap 3"),
    ("TAP 4", "Tap 4"),
    ("TAP 5", "Tap 5"),
    ("SOLO", "Solo"),
    ("SEL_CH", "Selected channel"),
    ("FXIN", "Effect input"),
    ("FXOUT", "Effect output"),
    // Monitor and talkback.
    ("LIVE", "Live"),
    ("STUDIO", "Studio"),
    ("IN-PLACE", "In place"),
    ("PH", "Phones"),
    ("SPK", "Speakers"),
    ("PH+SPK", "Phones + speakers"),
    ("MON.PH", "Monitor phones"),
    ("MON.SPK", "Monitor speakers"),
    ("PUSH", "Push"),
    ("LATCH", "Latch"),
    // Oscillator.
    ("SINE", "Sine"),
    ("PINK", "Pink noise"),
    ("WHITE", "White noise"),
    // Sources.
    ("LOCAL IN", "Local in"),
    ("AUX IN", "Aux in"),
    ("ST CONNECT", "StageConnect"),
    ("USB AUDIO", "USB audio"),
    ("EXP CARD", "Expansion card"),
    ("WLIVE PLAY", "WING LIVE playback"),
    ("WING LIVE", "WING LIVE"),
    ("MODULE", "Module"),
    ("DANTE", "Dante"),
    ("USB PLAYER", "USB player"),
    ("AES/EBU IN", "AES/EBU in"),
    ("USER SIGNAL", "User signal"),
    ("OSCILLATOR", "Oscillator"),
    ("CHANNEL", "Channel"),
    ("AUX CH", "Aux channel"),
    ("BUS", "Bus"),
    ("MAIN", "Main"),
    ("MATRIX", "Matrix"),
    ("FX SEND", "Effect send"),
    ("MONITOR", "Monitor"),
    ("ALT", "Alternate"),
    ("KEEP", "Keep"),
    ("MONO", "Mono"),
    ("STEREO", "Stereo"),
    ("MID/SIDE", "Mid/side"),
    ("L+R MONO", "Left + right, mono"),
    ("LEFT", "Left"),
    ("RIGHT", "Right"),
    ("AES A", "AES50 A"),
    ("AES B", "AES50 B"),
    ("AES C", "AES50 C"),
    // Clock and network.
    ("INTERNAL", "Internal"),
    ("48K", "48 kHz"),
    ("44K1", "44.1 kHz"),
    ("44.1", "44.1 kHz"),
    ("48", "48 kHz"),
    ("STATIC", "Static"),
    ("SEPARATED", "Separated"),
    ("SWITCHED", "Switched"),
    // Units, meters and displays.
    ("METERS", "Meters"),
    ("FEET", "Feet"),
    ("MS", "Milliseconds"),
    ("SAMPLES", "Samples"),
    ("SLOW", "Slow"),
    ("MED", "Medium"),
    ("FAST", "Fast"),
    ("PEAK", "Peak"),
    ("AVG", "Average"),
    ("NORM", "Normal"),
    ("FINE", "Fine"),
    ("FULL", "Full"),
    ("24H MODE", "24 hours"),
    ("12H MODE", "12 hours"),
    ("NAME", "Name"),
    ("TYPE", "Type"),
    // Recorder and cards.
    ("INDIVIDUAL", "Individual"),
    ("PARALLEL", "Parallel"),
    ("GOOD", "Good"),
    ("LOW", "Low"),
    ("SD-CARD 1", "SD card 1"),
    ("SD-CARD 2", "SD card 2"),
    ("STOP", "Stop"),
    ("PLAY", "Play"),
    ("PAUSE", "Pause"),
    ("PPAUSE", "Playback paused"),
    ("REC", "Record"),
    ("NEWFILE", "New file"),
    ("LOOP", "Loop"),
    ("READY", "Ready"),
    ("PROTECT", "Write protected"),
    ("ERASE", "Erase"),
    ("ERROR", "Error"),
    ("IDLE", "Idle"),
    ("GO", "Go"),
    ("GONEXT", "Next scene"),
    ("GOPREV", "Previous scene"),
    ("GOTAG", "Go to tag"),
    ("NEXT", "Next"),
    ("PREV", "Previous"),
];
