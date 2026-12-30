//! What a track is: from its name when that says it, else from its sound.
use super::{
    habit, is_vocal,
    tone::{bands, power, Bands, CENTRES},
    voices::{only_bleed, Powers, Voices, RANGES},
    Low, MixRequest, Skipped, Studio, TrackMix,
};
use crate::take_check::{db, SILENT_DB};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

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

/// The words of a name in small letters: "LDVoc58" is "ld" and "voc".
fn words_of(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.replace("iPad", "ipad").chars().collect();
    let mut words = vec![String::new()];
    for (n, letter) in letters.iter().enumerate() {
        let before = n.checked_sub(1).map(|n| letters[n]);
        let small = |c: Option<char>| c.is_some_and(char::is_lowercase);
        let starts = letter.is_uppercase()
            && (small(before) || small(letters.get(n + 1).copied()) && letters.len() > n + 2);
        if starts || !letter.is_alphabetic() {
            words.push(String::new());
        }
        if letter.is_alphabetic() {
            words.last_mut().expect("there is one").extend(letter.to_lowercase());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

pub(super) fn from_name(name: &str) -> Named {
    let words = words_of(name);
    let any = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    // Short forms are many, and nobody is called like these.
    let begins = |list: &[&str]| words.iter().any(|w| list.iter().any(|l| w.starts_with(l)));
    let guitar = any(&["guitar", "guitars", "gtr", "gtrs", "gt", "git"])
        || begins(&["guit", "gtr"]);
    let sings = any(&[
        "vox", "vocal", "vocals", "voc", "vocs", "voice", "voices", "sing", "singer", "singers",
        "bg", "bgs", "bgd", "bgv", "bgvs", "bv", "bvs", "choir", "gang", "soprano", "alto", "tenor",
        "harmony", "lv", "vx", "bk", "back",
    ]) || begins(&["vocal", "voc", "vox", "singer", "backing", "ld"]);
    let lead = any(&["lead", "leader", "wl", "lv", "main"]) || begins(&["ld"]);
    if any(&[
        "click", "metronome", "timecode", "smpte", "ltc", "talkback", "tb", "cue", "cues", "guide",
    ]) {
        return Named::Helper;
    }
    if sings || any(&["lead", "leader", "wl"]) && !guitar && !begins(&["syn", "key"]) {
        return if lead {
            Named::Role(Role::LeadVocal)
        } else if any(&[
            "bg", "bgs", "bgd", "bgv", "bgvs", "bv", "bvs", "choir", "gang", "back", "backing", "bk",
            "harmony", "harm", "alto", "tenor", "soprano",
            // The effects of a voice follow it and never lead.
            "fx", "wet", "verb", "reverb", "delay",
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
    let drum = any(&["drum", "drums", "dr", "drs"]);
    if begins(&["kick"]) || any(&["kik", "kck", "bd", "kin"]) || any(&["k"]) && any(&["in", "out"]) || drum && any(&["bass"]) {
        return Named::Role(Role::Kick);
    }
    if begins(&["snare", "snr"]) || any(&["sn", "sd"]) {
        return Named::Role(Role::Snare);
    }
    if any(&[
        "oh", "ohs", "overhead", "overheads", "hat", "hats", "hh", "hihat", "ride", "crash", "cym",
        "cyms", "crashes", "ohl", "ohr",
    ]) || begins(&["cymb", "overh", "hihat"])
    {
        return Named::Role(Role::Cymbals);
    }
    if drum
        || any(&[
            "kit", "tom", "toms", "perc", "percussion", "cajon", "bongo", "bongos", "conga",
            "congas", "djembe", "tabla", "loop", "loops", "floor", "rack", "shaker", "tamb", "claps",
            "clap", "snaps", "cowbell", "spd", "spds", "beat", "beats",
        ])
        || begins(&["drum", "tambour", "percu"])
    {
        return Named::Role(Role::Drums);
    }
    if any(&["bass", "bas", "bgtr", "sub"]) || begins(&["bass"]) {
        return Named::Role(Role::Bass);
    }
    if any(&[
        "acoustic", "acous", "acou", "ac", "aco", "acgt", "acg", "agtr", "ag", "ukulele", "uke",
        "mandolin", "banjo", "act",
    ]) || begins(&["acoust"])
    {
        return Named::Role(Role::AcousticGuitar);
    }
    // "A.GTR", but not the first of two takes in "EGtr1a".
    let kind = words.windows(2).find(|w| w[1].starts_with('g')).map(|w| w[0].as_str());
    if guitar && kind == Some("a") {
        return Named::Role(Role::AcousticGuitar);
    }
    if guitar && kind == Some("e") || any(&["elec", "el", "eg", "egt", "egtr", "elgtr", "amp"]) || begins(&["electr"]) {
        return Named::Role(Role::ElectricGuitar);
    }
    if guitar {
        return Named::Guitar;
    }
    if any(&[
        "keys", "key", "keyboard", "keyboards", "keyb", "piano", "pno", "pian", "organ", "rhodes",
        "synth", "synths", "syn", "pad", "pads", "nord", "accordion", "harmonium", "keyz", "wurli",
        "wurlitzer", "moog", "hammond", "leslie", "org",
    ]) || begins(&["keyb", "piano", "synth", "organ", "accord"])
    {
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
    if words.iter().all(|w| plain.contains(&w.as_str())) {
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

/// Whether a track cannot be what its name says. Only a bass is that clear.
fn contradicts(role: Role, sound: &Sound) -> bool {
    let low = sound.share(0.0, 180.0);
    match role {
        Role::Bass => low < 0.15,
        Role::MainMix | Role::Other | Role::Kick => false,
        _ => {
            sound.share(0.0, 130.0) > 0.6
                && sound.share(900.0, 20_000.0) < 0.004
                && sound.tones > 0.9
                && sound.crest < 13.0
        }
    }
}
/// Whether a mic has more hiss than any voice.
fn sounds_noisy(sound: &Sound) -> bool {
    sound.share(2_000.0, 20_000.0) > 0.45
}
/// Whether the highs of a guitar go on to the top. The speaker of an amplifier
/// ends at about 5 kHz, however bright it is.
fn sounds_acoustic(sound: &Sound) -> bool {
    db(sound.share(2_000.0, 20_000.0) / sound.share(5_000.0, 20_000.0).max(1e-12)) < 6.0
}
/// Whether there is hardly a doubt that somebody sings.
fn sounds_sung(sound: &Sound) -> bool {
    from_sound(sound) == Role::BackingVocal && sound.tones > 0.9 && sound.crest < 14.0
}
impl Sound {
    /// The part of the power between two frequencies.
    fn share(&self, from: f64, to: f64) -> f64 {
        let sum = |all: bool| -> f64 {
            CENTRES
                .iter()
                .zip(self.bands)
                .filter(|(hz, _)| all || (from..to).contains(*hz))
                .map(|(_, db)| power(db))
                .sum()
        };
        sum(false) / sum(true).max(1e-30)
    }
}
pub(super) fn from_sound(sound: &Sound) -> Role {
    let share = |from: f64, to: f64| sound.share(from, to);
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

impl Studio<'_> {
    fn sound(&self, track: usize) -> Sound {
        let heard = &self.take.heard[track];
        let mut levels: Vec<f64> = heard.moments.iter().map(|m| m.level).collect();
        levels.sort_by(f64::total_cmp);
        let at = |part: usize| levels.get(levels.len() * part / 100).copied();
        let top = at(95).unwrap_or(-120.0);
        let loud: Vec<_> = heard
            .moments
            .iter()
            .filter(|m| m.level > top - 15.0)
            .collect();
        let many = |n: usize, of: usize| n as f64 / of.max(1) as f64;
        Sound {
            bands: bands(&heard.loud(top - 15.0, self.take.bins.count), self.take.bins.step)
                .map(db),
            crest: heard.crest(top - 15.0),
            pauses: many(
                levels.iter().filter(|l| **l < top - 15.0).count(),
                levels.len(),
            ),
            tones: many(
                loud.iter().filter(|m| m.lowest.is_some()).count(),
                loud.len(),
            ),
        }
    }
    /// What each track is, and which are not part of the mix.
    pub(super) fn name_tracks(
        &self,
        request: &MixRequest,
    ) -> io::Result<(Vec<TrackMix>, Voices)> {
        let names = &self.take.manifest.channel_names;
        let mut singers = Vec::new();
        let mut unnamed = Vec::new();
        let mut persons = Vec::new();
        let mut tracks: Vec<TrackMix> = Vec::new();
        for (track, heard) in self.take.heard.iter().enumerate() {
            let named = from_name(names.get(track).map_or("", String::as_str));
            let silent = db(heard.peak * heard.peak) < SILENT_DB;
            let guess = || {
                if silent {
                    Role::Other
                } else {
                    from_sound(&self.sound(track))
                }
            };
            let mut skipped = None;
            let (mut role, mut sure) = match named {
                Named::Role(role) => (role, true),
                Named::Singer => {
                    singers.push(track);
                    (Role::BackingVocal, true)
                }
                Named::Guitar => (
                    if sounds_acoustic(&self.sound(track)) {
                        Role::AcousticGuitar
                    } else {
                        Role::ElectricGuitar
                    },
                    false,
                ),
                Named::Helper => {
                    skipped = Some(Skipped::Left);
                    (Role::Other, true)
                }
                // Most often the name or the colour of a microphone.
                Named::Unknown => match guess() {
                    Role::Other => (Role::BackingVocal, false),
                    role => {
                        if matches!(role, Role::Keys | Role::ElectricGuitar | Role::AcousticGuitar) {
                            persons.push(track);
                        }
                        (role, false)
                    }
                },
                Named::Nothing => {
                    unnamed.push(track);
                    (guess(), false)
                }
            };
            if let (Named::Role(_) | Named::Singer | Named::Guitar, false) = (named, silent) {
                let sound = self.sound(track);
                if contradicts(role, &sound) {
                    singers.retain(|t| *t != track);
                    // Nobody calls a voice a bass.
                    role = match from_sound(&sound) {
                        Role::BackingVocal => Role::Keys,
                        role => role,
                    };
                    sure = false;
                }
            }
            if let Some(told) = request.roles.get(&track) {
                (role, sure) = (*told, true);
                singers.retain(|t| *t != track);
                unnamed.retain(|t| *t != track);
                persons.retain(|t| *t != track);
                skipped = None;
            } else if role == Role::BackingVocal && !sure {
                singers.push(track);
            }
            if request.skip.contains(&track) {
                skipped = Some(Skipped::Left);
            } else if role == Role::MainMix {
                skipped = Some(Skipped::MainMix);
            } else if silent {
                skipped = skipped.or(Some(Skipped::Silent));
            }
            tracks.push(TrackMix {
                track,
                role,
                sure,
                low: None,
                skipped,
                filters: Vec::new(),
                gate: None,
                comp: None,
                level_db: 0.0,
                pan: 0.0,
                reverb_db: None,
                delay_db: None,
            });
        }
        let sounds = |t: &&TrackMix| {
            let peak = self.take.heard[t.track].peak;
            db(peak * peak) >= SILENT_DB
        };
        let live: Vec<usize> = tracks.iter().filter(sounds).map(|t| t.track).collect();
        let powers = self.powers(&live)?;
        // Without a name, a track that is nothing but the others is the mix.
        // A name of a person on something that sounds like keys can be a mic
        // that nobody sang into, with the music of all others in it.
        for track in persons {
            if tracks[track].skipped.is_none() && only_bleed(&powers, track) {
                tracks[track].role = Role::BackingVocal;
                singers.push(track);
            }
        }
        let music = self.music(&tracks);
        let main = self.find_mix(&mut tracks, &unnamed, (&powers, &music));
        singers.retain(|t| tracks[*t].skipped.is_none());
        let music = self.music(&tracks);
        let sings = |t: &TrackMix| is_vocal(t.role) || t.role == Role::Speech;
        let sounds: BTreeMap<usize, Sound> = tracks
            .iter()
            .filter(|t| t.skipped.is_none() && sings(t))
            .map(|t| (t.track, self.sound(t.track)))
            .collect();
        let noisy = |track: &usize| sounds.get(track).is_some_and(sounds_noisy);
        // Whoever has a name for it leads, else one of the singers does.
        let mut able: Vec<usize> = tracks
            .iter()
            .filter(|t| t.role == Role::LeadVocal && t.skipped.is_none())
            .map(|t| t.track)
            .collect();
        if able.is_empty() {
            able = singers.iter().copied().filter(|t| !noisy(t)).collect();
        }
        for (track, sound) in &sounds {
            // The name of a person and a sound like a voice.
            if !tracks[*track].sure && !unnamed.contains(track) {
                tracks[*track].sure = !noisy(track) && sounds_sung(sound);
            }
        }
        // A pad can sound like a voice. It does not lead where somebody sings.
        if able.iter().any(|t| tracks[*t].sure) {
            able.retain(|t| tracks[*t].sure);
        }
        let voices = Voices::hear(&powers, &tracks, &able, &music, main);
        for track in sounds.keys() {
            let low = if noisy(track) { Some(Low::Noise) } else { voices.low(*track) };
            tracks[*track].low = low;
        }
        name_leads(&mut tracks, &able, &voices);
        for track in &mut tracks {
            if track.role == Role::LeadVocal && track.low == Some(Low::HardlyUsed) {
                track.low = None;
            }
        }
        for track in &mut tracks {
            let usual = habit(track.role);
            track.reverb_db = usual.reverb;
            track.delay_db = usual.delay;
        }
        Ok((tracks, voices))
    }
    /// How loud a track is in a place, against its own loud moments.
    pub(super) fn active(&self, track: usize, place: usize) -> f64 {
        let heard = &self.take.heard[track];
        let mut all: Vec<f64> = heard.moments.iter().map(|m| m.level).collect();
        all.sort_by(f64::total_cmp);
        let top = all.get(all.len() * 95 / 100).copied().unwrap_or(-120.0);
        let here: Vec<f64> = heard
            .moments
            .iter()
            .filter(|m| m.place == place)
            .map(|m| power(m.level))
            .collect();
        db(here.iter().sum::<f64>() / here.len().max(1) as f64) - top
    }
    /// How much music there is in each place: instruments that play.
    pub(super) fn music(&self, tracks: &[TrackMix]) -> Vec<f64> {
        let playing = |t: &&TrackMix| {
            t.skipped.is_none() && !is_vocal(t.role) && t.role != Role::Speech
        };
        (0..self.take.starts.len())
            .map(|place| {
                tracks
                    .iter()
                    .filter(playing)
                    .map(|t| ((self.active(t.track, place) + 18.0) / 12.0).clamp(0.0, 1.0))
                    .sum()
            })
            .collect()
    }
    /// Finds the unnamed tracks that are a sum of the others, and gives a track
    /// with the whole mix, if there is one.
    fn find_mix(
        &self,
        tracks: &mut [TrackMix],
        unnamed: &[usize],
        (powers, music): (&Powers, &[f64]),
    ) -> Option<usize> {
        let live = &powers.tracks;
        let named = tracks.iter().filter(|t| t.role == Role::MainMix && live.contains(&t.track));
        if let Some(main) = named.map(|t| t.track).next() {
            return Some(main);
        }
        let unnamed: Vec<usize> = unnamed.iter().copied().filter(|t| live.contains(t)).collect();
        if live.len() < 4 || unnamed.is_empty() {
            return None;
        }
        // Where there is most music, not where somebody speaks.
        let most = music.iter().copied().fold(0.0, f64::max);
        let places: Vec<usize> = (0..music.len()).filter(|p| music[*p] >= most * 0.4).collect();
        let every = places.len().div_ceil(16).max(1);
        let places: Vec<usize> = places.into_iter().step_by(every).collect();
        let cut = |n: usize, range: usize| powers.cut(n, range, &places);
        let sums = unnamed.into_iter().filter(|track| {
            let n = powers.at(*track).expect("it is live");
            // The other side of the same mix explains nothing.
            let others: Vec<usize> = (0..live.len())
                .filter(|m| *m != n && !powers.same(*m, n, &places))
                .collect();
            let mut brings = BTreeSet::new();
            let mut good = 0;
            for range in 0..RANGES.len() {
                let parts: Vec<Vec<f64>> = others.iter().map(|m| cut(*m, range)).collect();
                let parts: Vec<&[f64]> = parts.iter().map(|p| &p[..]).collect();
                let sum = cut(n, range);
                let (gains, fits) = explained(&sum, &parts, None);
                if fits > 0.8 {
                    good += 1;
                    let all: f64 = sum.iter().sum();
                    let shares = parts.iter().zip(gains);
                    let shares = shares.map(|(p, g)| p.iter().sum::<f64>() * g / all);
                    let some = others.iter().zip(shares).filter(|(_, s)| *s > 0.05);
                    brings.extend(some.map(|(m, _)| *m));
                }
            }
            good >= 4 && brings.len() >= 3
        });
        let mut mains: Vec<usize> = sums.collect();
        let level = |track: &usize| {
            let n = powers.at(*track).expect("it is live");
            db((0..RANGES.len()).flat_map(|range| cut(n, range)).sum())
        };
        // A mic that nobody used is a sum of the others too, but a faint one.
        let most = mains.iter().map(level).fold(-300.0, f64::max);
        mains.retain(|track| level(track) > most - 6.0);
        mains.truncate(2);
        for track in &mains {
            tracks[*track].role = Role::MainMix;
            tracks[*track].skipped = Some(Skipped::MainMix);
        }
        mains.first().copied()
    }
}

/// Who leads for a good part of the songs is a lead, more than one if so.
fn name_leads(tracks: &mut [TrackMix], singers: &[usize], voices: &Voices) {
    let led = |t: &TrackMix| t.role == Role::LeadVocal && t.skipped.is_none();
    if tracks.iter().any(led) {
        return;
    }
    let count = |track: usize| voices.leads.iter().filter(|l| **l == Some(track)).count();
    let all: usize = singers.iter().map(|t| count(*t)).sum();
    let mut order: Vec<usize> = singers.to_vec();
    order.sort_by_key(|t| std::cmp::Reverse(count(*t)));
    for (n, track) in order.into_iter().enumerate() {
        if n > 0 && (count(track) < 3 || count(track) * 4 < all) {
            break;
        }
        let lead = &mut tracks[track];
        lead.role = Role::LeadVocal;
        lead.sure &= voices.told;
    }
}

/// Correlation of two rows of levels.
pub(super) fn alike(a: &[f64], b: &[f64]) -> f64 {
    let mean = |v: &[f64]| v.iter().map(|v| v.sqrt()).sum::<f64>() / v.len().max(1) as f64;
    let (ma, mb) = (mean(a), mean(b));
    let (mut both, mut one, mut other) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (a.sqrt() - ma, b.sqrt() - mb);
        both += a * b;
        one += a * a;
        other += b * b;
    }
    both / (one * other).sqrt().max(1e-30)
}

/// With which gains `parts` make up the power of `sum`, none less than
/// nothing, and how well all of them together follow it, 1 at best. `counts` is
/// how much each moment does. Gives the gains of the parts.
pub(super) fn explained(
    sum: &[f64],
    parts: &[&[f64]],
    counts: Option<&[f64]>,
) -> (Vec<f64>, f64) {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let middle = mean(sum).max(1e-30);
    let count = |at: usize| counts.map_or(1.0, |c| c[at]);
    let weight = sum.iter().enumerate();
    let weight: Vec<f64> = weight
        .map(|(at, v)| (v + middle * 0.05).powi(-2) * count(at))
        .collect();
    let product = |a: &[f64], b: &[f64]| -> f64 {
        let pairs = a.iter().zip(b).zip(&weight);
        pairs.map(|((a, b), w)| a * b * w).sum()
    };
    let own: Vec<Vec<f64>> = parts
        .iter()
        .map(|a| parts.iter().map(|b| product(a, b)).collect())
        .collect();
    let with: Vec<f64> = parts.iter().map(|a| product(a, sum)).collect();
    let mut gains = vec![0.0; parts.len()];
    for _ in 0..200 {
        for n in 0..gains.len() {
            if own[n][n] > 0.0 {
                let known: f64 = own[n].iter().zip(&gains).map(|(a, b)| a * b).sum();
                gains[n] = f64::max(0.0, gains[n] + (with[n] - known) / own[n][n]);
            }
        }
    }
    let level = mean(&sum.iter().map(|v| v.sqrt()).collect::<Vec<_>>());
    let (mut off, mut moves) = (0.0, 0.0);
    for (at, v) in sum.iter().enumerate() {
        let found: f64 = parts.iter().zip(&gains).map(|(p, g)| p[at] * g).sum();
        off += (found.sqrt() - v.sqrt()).powi(2);
        moves += (v.sqrt() - level).powi(2);
    }
    (gains, 1.0 - off / f64::max(moves, 1e-30))
}

/// The two sides of stereo sources, by their names.
pub(super) fn pairs(tracks: &[TrackMix], names: &[String]) -> Vec<(usize, usize)> {
    let sides: Vec<_> = names.iter().map(|name| side_of(name)).collect();
    let heard = |n: usize| tracks.get(n).is_some_and(|t| t.skipped.is_none());
    let mut out = Vec::new();
    for (n, side) in sides.iter().enumerate() {
        let Some((name, -1.0)) = side else { continue };
        let other = sides
            .iter()
            .position(|s| s.as_ref().is_some_and(|(o, side)| o == name && *side > 0.0));
        if let Some(other) = other.filter(|o| heard(*o) && heard(n)) {
            if tracks[n].role == tracks[other].role {
                out.push((n, other));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_a_track_is() {
        for (name, named) in [
            ("Lead Vox", Named::Role(Role::LeadVocal)),
            ("Lead GTR", Named::Guitar),
            ("BGV 2", Named::Role(Role::BackingVocal)),
            ("Vox 3", Named::Singer),
            ("Kick In", Named::Role(Role::Kick)),
            ("Bass Drum", Named::Role(Role::Kick)),
            ("bass", Named::Role(Role::Bass)),
            ("P&D kit", Named::Role(Role::Drums)),
            ("OH L", Named::Role(Role::Cymbals)),
            ("E.GTR", Named::Role(Role::ElectricGuitar)),
            ("Keyboards", Named::Role(Role::Keys)),
            ("Main 1", Named::Role(Role::MainMix)),
            ("Click", Named::Helper),
            ("Channel 12", Named::Nothing),
            ("", Named::Nothing),
            ("Blue", Named::Unknown),
            ("LDVoc58", Named::Role(Role::LeadVocal)),
            ("Back1SM58", Named::Role(Role::BackingVocal)),
            ("SnT1", Named::Role(Role::Snare)),
            ("StOH L", Named::Role(Role::Cymbals)),
            ("CymbalODB L", Named::Role(Role::Cymbals)),
            ("Act Guit L", Named::Role(Role::AcousticGuitar)),
            ("Keyz R", Named::Role(Role::Keys)),
            ("GtrSolo201", Named::Guitar),
            ("KOut", Named::Role(Role::Kick)),
            ("eGtr DI", Named::Role(Role::ElectricGuitar)),
            ("iPad", Named::Role(Role::Other)),
            ("Main Vox", Named::Role(Role::LeadVocal)),
            ("BassDI", Named::Role(Role::Bass)),
            ("Vocal FX", Named::Role(Role::BackingVocal)),
            ("LDC2", Named::Role(Role::LeadVocal)),
            ("BGD1", Named::Role(Role::BackingVocal)),
            ("EGtr1a", Named::Role(Role::ElectricGuitar)),
            ("A gtr", Named::Role(Role::AcousticGuitar)),
        ] {
            assert_eq!(from_name(name), named, "{name}");
        }
        assert_eq!(side_of("Keys L"), Some(("keys".into(), -1.0)));
        assert_eq!(side_of("Vocal"), None);
    }
}
