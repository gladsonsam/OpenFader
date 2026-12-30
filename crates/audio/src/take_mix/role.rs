//! What a track is: from its name when that says it, else from its sound.
use super::tone::{Bands, CENTRES};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    LeadVocal,
    BackingVocal,
    Speech,
    Drums,
    Kick,
    Snare,
    Cymbals,
    Bass,
    AcousticGuitar,
    ElectricGuitar,
    Keys,
    Other,
    MainMix,
}

/// What a name says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Named {
    Role(Role),
    /// A singer, but not whether it is the lead.
    Singer,
    Guitar,
    /// A click or talkback, which is never part of a mix.
    Helper,
    /// Something that is no instrument, such as the name of a person.
    Unknown,
    /// Nothing, or only a number.
    Nothing,
}

pub(super) fn from_name(name: &str) -> Named {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let guitar = any(&["guitar", "guitars", "gtr", "gtrs", "gt", "git"]);
    let sings = any(&[
        "vox", "vocal", "vocals", "voc", "vocs", "voice", "voices", "sing", "singer", "singers",
        "bgv", "bgvs", "bv", "bvs", "choir", "soprano", "alto", "tenor", "harmony", "lv",
    ]);
    let lead = any(&["lead", "ld", "leader", "wl", "lv"]);
    if any(&[
        "click", "metronome", "timecode", "smpte", "ltc", "talkback", "tb", "cue", "cues", "guide",
    ]) {
        return Named::Helper;
    }
    if sings || lead && !guitar && !any(&["synth", "keys"]) {
        return if lead {
            Named::Role(Role::LeadVocal)
        } else if any(&[
            "bgv", "bgvs", "bv", "bvs", "choir", "backing", "harmony", "alto", "tenor", "soprano",
        ]) {
            Named::Role(Role::BackingVocal)
        } else {
            Named::Singer
        };
    }
    if any(&[
        "pastor", "preacher", "preach", "sermon", "speech", "speaker", "pulpit", "lectern",
        "podium", "host", "mc", "emcee", "headset", "lapel", "lav", "lavalier", "announcer",
        "announcements", "translator", "translation",
    ]) {
        return Named::Role(Role::Speech);
    }
    let drum = any(&["drum", "drums"]);
    if any(&["kick", "kik", "kck", "bd"]) || drum && any(&["bass"]) {
        return Named::Role(Role::Kick);
    }
    if any(&["snare", "snr", "sn", "sd"]) {
        return Named::Role(Role::Snare);
    }
    if any(&[
        "oh", "ohs", "overhead", "overheads", "hat", "hats", "hh", "hihat", "ride", "crash", "cym",
        "cyms", "cymbal", "cymbals",
    ]) {
        return Named::Role(Role::Cymbals);
    }
    if drum
        || any(&[
            "kit", "tom", "toms", "perc", "percussion", "cajon", "bongo", "bongos", "conga",
            "congas", "djembe", "tabla", "loop", "loops",
        ])
    {
        return Named::Role(Role::Drums);
    }
    if any(&["bass", "bas", "bgtr"]) {
        return Named::Role(Role::Bass);
    }
    if any(&[
        "acoustic", "acous", "acou", "ac", "aco", "acgt", "acg", "agtr", "ag", "ukulele", "uke",
        "mandolin", "banjo",
    ]) {
        return Named::Role(Role::AcousticGuitar);
    }
    if any(&["electric", "elec", "el", "eg", "egt", "egtr", "elgtr"]) {
        return Named::Role(Role::ElectricGuitar);
    }
    if guitar {
        return Named::Guitar;
    }
    if any(&[
        "keys", "key", "keyboard", "keyboards", "keyb", "piano", "pno", "pian", "organ", "rhodes",
        "synth", "synths", "syn", "pad", "pads", "nord", "accordion", "harmonium",
    ]) {
        return Named::Role(Role::Keys);
    }
    if any(&[
        "main", "mains", "master", "mixdown", "foh", "lr", "mix", "stereo", "mixbus",
    ]) {
        return Named::Role(Role::MainMix);
    }
    if any(&[
        "strings", "violin", "viola", "cello", "sax", "saxophone", "trumpet", "trombone", "horn",
        "horns", "brass", "flute", "clarinet", "harmonica", "tracks", "playback", "pc", "laptop",
        "computer", "ipad", "video", "media", "music", "fx", "return", "rtn", "crowd", "ambience",
        "ambient", "audience", "room",
    ]) {
        return Named::Role(Role::Other);
    }
    let plain = [
        "ch", "chan", "channel", "input", "in", "track", "mic", "line", "usb", "card", "aux",
        "empty", "spare", "unused", "l", "r", "left", "right",
    ];
    if words.iter().all(|w| plain.contains(w)) {
        Named::Nothing
    } else {
        Named::Unknown
    }
}

/// The side of a stereo pair and the name without it.
pub(super) fn side_of(name: &str) -> Option<(String, f64)> {
    let name = name.trim().to_lowercase();
    for (end, side) in [("left", -1.0), ("right", 1.0), ("l", -1.0), ("r", 1.0)] {
        if let Some(rest) = name.strip_suffix(end) {
            if rest.ends_with([' ', '-', '_', '.', '/']) {
                let rest = rest.trim_end_matches([' ', '-', '_', '.', '/']);
                if !rest.is_empty() {
                    return Some((rest.to_owned(), side));
                }
            }
        }
    }
    None
}

/// What the sound of a track is like in its loud moments.
#[derive(Clone, Debug)]
pub(super) struct Sound {
    /// Power in thirds of an octave, in dB.
    pub(super) bands: Bands,
    /// Peak over level, in dB.
    pub(super) crest: f64,
    /// Part of the time that it is well below its loud moments.
    pub(super) pauses: f64,
    /// Part of the loud moments that have a tone.
    pub(super) tones: f64,
}

pub(super) fn from_sound(sound: &Sound) -> Role {
    let share = |from: f64, to: f64| -> f64 {
        let sum = |all: bool| -> f64 {
            CENTRES
                .iter()
                .zip(sound.bands)
                .filter(|(hz, _)| all || (from..to).contains(*hz))
                .map(|(_, db)| 10f64.powf(db / 10.0))
                .sum()
        };
        sum(false) / sum(true).max(1e-30)
    };
    let low = share(0.0, 180.0);
    let high = share(2_400.0, 20_000.0);
    if low > 0.5 && share(900.0, 20_000.0) < 0.004 {
        return if sound.crest > 17.0 { Role::Kick } else { Role::Bass };
    }
    if sound.crest > 16.0 && low > 0.35 {
        return if high > 0.004 { Role::Drums } else { Role::Kick };
    }
    if high > 0.6 && sound.tones < 0.4 {
        return Role::Cymbals;
    }
    if sound.crest > 19.0 && sound.tones < 0.4 {
        return Role::Drums;
    }
    // Who sings takes breath. Who plays hardly stops.
    if share(0.0, 130.0) < 0.03 && sound.tones > 0.4 && sound.pauses > 0.24 {
        return Role::BackingVocal;
    }
    if share(0.0, 130.0) < 0.01 && sound.tones > 0.4 {
        return Role::ElectricGuitar;
    }
    if sound.tones > 0.4 {
        return Role::Keys;
    }
    Role::Other
}
