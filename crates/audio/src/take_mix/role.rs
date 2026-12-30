//! What a track is: from its name when that says it, else from its sound.
use super::{
    habit, is_vocal,
    tone::{bands, power, Bands, CENTRES},
    MixRequest, Skipped, Studio, TrackMix,
};
use crate::{
    take_check::{db, SILENT_DB},
    take_eq::{Filter, Section},
};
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

/// Ranges in which a mix is taken apart, and those where a voice is strongest.
const RANGES: [(f64, f64); 5] = [
    (80.0, 200.0),
    (200.0, 500.0),
    (500.0, 1_200.0),
    (1_200.0, 3_000.0),
    (3_000.0, 8_000.0),
];
const VOICE: std::ops::Range<usize> = 1..3;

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
    pub(super) fn name_tracks(&self, request: &MixRequest) -> io::Result<Vec<TrackMix>> {
        let names = &self.take.manifest.channel_names;
        let mut singers = Vec::new();
        let mut unnamed = Vec::new();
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
                    match db(heard_high(&self.sound(track))) {
                        high if high > -14.0 => Role::AcousticGuitar,
                        _ => Role::ElectricGuitar,
                    },
                    false,
                ),
                Named::Helper => {
                    skipped = Some(Skipped::Left);
                    (Role::Other, true)
                }
                // Most often the name or the colour of a microphone.
                Named::Unknown => match guess() {
                    role @ (Role::Bass | Role::Kick | Role::Drums | Role::Cymbals) => (role, false),
                    _ => (Role::BackingVocal, false),
                },
                Named::Nothing => {
                    unnamed.push(track);
                    (guess(), false)
                }
            };
            if let Some(told) = request.roles.get(&track) {
                (role, sure) = (*told, true);
                singers.retain(|t| *t != track);
                unnamed.retain(|t| *t != track);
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
            let usual = habit(role);
            tracks.push(TrackMix {
                track,
                role,
                sure,
                skipped,
                filters: Vec::new(),
                gate: None,
                comp: None,
                level_db: 0.0,
                pan: 0.0,
                reverb_db: usual.reverb,
                delay_db: usual.delay,
            });
        }
        // Without a name, a track that is nothing but the others is the mix.
        let before = self.look_into_mix(&mut tracks, &unnamed, &singers)?;
        let before = before.filter(|t| tracks[*t].skipped.is_none());
        singers.retain(|t| tracks[*t].skipped.is_none());
        let led = |t: &TrackMix| t.role == Role::LeadVocal && t.skipped.is_none();
        if !tracks.iter().any(led) {
            if let Some(track) = before.or_else(|| self.leader(&tracks, &singers)) {
                let usual = habit(Role::LeadVocal);
                let lead = &mut tracks[track];
                lead.role = Role::LeadVocal;
                lead.sure = false;
                lead.reverb_db = usual.reverb;
                lead.delay_db = usual.delay;
            }
        }
        Ok(tracks)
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
    /// The singer who is heard most while there is music.
    fn leader(&self, tracks: &[TrackMix], singers: &[usize]) -> Option<usize> {
        let music = self.music(tracks);
        let most = music.iter().copied().fold(0.0, f64::max);
        let level = |track: usize| -> f64 {
            let moments = &self.take.heard[track].moments;
            let sung = moments.iter().filter(|m| music[m.place] >= most * 0.6);
            // The mean of the levels, so that a few loud words do not win.
            let (sum, count) = sung.fold((0.0, 0.0), |(sum, count), m| {
                (sum + m.level.max(-70.0), count + 1.0)
            });
            sum / f64::max(count, 1.0)
        };
        singers
            .iter()
            .copied()
            .max_by(|a, b| level(*a).total_cmp(&level(*b)))
    }
    /// The power of each of `live` in a few ranges, ten times a second. Unlike the waves themselves it can be compared after a
    /// mixer has delayed and turned them.
    fn powers(&self, live: &[usize], places: Vec<usize>) -> io::Result<Vec<Vec<Vec<f64>>>> {
        let some = Studio {
            take: self.take,
            places,
            keep_on: self.keep_on,
        };
        let rate = self.rate();
        let every = rate as usize / 10;
        let found = some.each(|place| {
            let mut out = Vec::new();
            for _ in live {
                let mut ranges = Vec::new();
                for (low, high) in RANGES {
                    let cut = Section::new(Filter::LowCut { hz: low }, rate)?;
                    ranges.push(([cut, Section::high_cut(high, rate)?], Vec::new()));
                }
                out.push(ranges);
            }
            let mut from = 0;
            while let Some(audio) = place.next()? {
                for (track, ranges) in live.iter().zip(&mut out) {
                    for ([low, high], powers) in ranges {
                        for (n, sample) in audio[*track].iter().enumerate() {
                            if (from + n) % every == 0 {
                                powers.push(0.0);
                            }
                            let y = low.next(f64::from(*sample));
                            let y = high.next(y);
                            if let Some(sum) = powers.last_mut() {
                                *sum += y * y;
                            }
                        }
                    }
                }
                from += self.take.fft.size;
            }
            Ok(out)
        })?;
        let mut all = vec![vec![Vec::new(); RANGES.len()]; live.len()];
        for place in found {
            for (all, ranges) in all.iter_mut().zip(place) {
                for (all, (_, powers)) in all.iter_mut().zip(ranges) {
                    all.extend(powers);
                }
            }
        }
        Ok(all)
    }
    /// Finds the unnamed tracks that are a sum of others, and the singer who is
    /// loudest in the mix that was recorded with the take.
    fn look_into_mix(
        &self,
        tracks: &mut [TrackMix],
        unnamed: &[usize],
        singers: &[usize],
    ) -> io::Result<Option<usize>> {
        let sounds = |t: &&TrackMix| {
            let peak = self.take.heard[t.track].peak;
            db(peak * peak) >= SILENT_DB
        };
        let live: Vec<usize> = tracks.iter().filter(sounds).map(|t| t.track).collect();
        let named = tracks.iter().filter(sounds);
        let mut mains: Vec<usize> = named
            .filter(|t| t.role == Role::MainMix)
            .map(|t| t.track)
            .collect();
        let unnamed: Vec<usize> = unnamed.iter().copied().filter(|t| live.contains(t)).collect();
        if live.len() < 4 || mains.is_empty() && unnamed.is_empty() {
            return Ok(None);
        }
        // Where there is most music, not where somebody speaks.
        let music = self.music(tracks);
        let most = music.iter().copied().fold(0.0, f64::max);
        let places: Vec<usize> = (0..music.len()).filter(|p| music[*p] >= most * 0.4).collect();
        let every = places.len().div_ceil(16).max(1);
        let places = places.into_iter().step_by(every).collect();
        let powers = self.powers(&live, places)?;
        let at = |track: usize| live.iter().position(|t| *t == track);
        // The other side of the same mix explains nothing.
        let others = |n: usize| -> Vec<usize> {
            let same = |m: usize| {
                let ranges = powers[n].iter().zip(&powers[m]);
                ranges.map(|(a, b)| alike(a, b)).sum::<f64>() > 0.985 * RANGES.len() as f64
            };
            (0..live.len()).filter(|m| *m != n && !same(*m)).collect()
        };
        if mains.is_empty() {
            let sums = unnamed.iter().copied().filter(|track| {
                let n = at(*track).expect("it is live");
                let others = others(n);
                let mut brings = BTreeSet::new();
                let mut good = 0;
                for (range, sum) in powers[n].iter().enumerate() {
                    let parts: Vec<&[f64]> =
                        others.iter().map(|m| &powers[*m][range][..]).collect();
                    let (shares, fits) = explained(sum, &parts);
                    if fits > 0.8 {
                        good += 1;
                        let some = others.iter().zip(shares).filter(|(_, s)| *s > 0.05);
                        brings.extend(some.map(|(m, _)| *m));
                    }
                }
                good >= 4 && brings.len() >= 3
            });
            mains = sums.collect();
            let level = |track: &usize| {
                let n = at(*track).expect("it is live");
                db(powers[n].iter().flatten().sum())
            };
            // A mic that nobody used is a sum of the others too, but a faint one.
            let most = mains.iter().map(level).fold(-300.0, f64::max);
            mains.retain(|track| level(track) > most - 6.0);
            mains.truncate(2);
            for track in &mains {
                tracks[*track].role = Role::MainMix;
                tracks[*track].skipped = Some(Skipped::MainMix);
            }
        }
        let (Some(main), true) = (mains.first().and_then(|t| at(*t)), singers.len() > 1) else {
            return Ok(None);
        };
        let others = others(main);
        let mut sung: BTreeMap<usize, f64> = BTreeMap::new();
        for range in VOICE {
            let parts: Vec<&[f64]> = others.iter().map(|m| &powers[*m][range][..]).collect();
            let (shares, fits) = explained(&powers[main][range], &parts);
            // Something else was played there.
            if fits < 0.6 {
                return Ok(None);
            }
            for (n, share) in others.iter().zip(shares) {
                if singers.contains(&live[*n]) {
                    *sung.entry(live[*n]).or_default() += share;
                }
            }
        }
        let most = sung.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        Ok(most.filter(|m| m.1 > 0.1).map(|m| m.0))
    }
}

/// How bright it is: the part of the power over 2 kHz.
fn heard_high(sound: &Sound) -> f64 {
    let sum = |from: f64| -> f64 {
        let bands = CENTRES.iter().zip(sound.bands).filter(|(hz, _)| **hz > from);
        bands.map(|(_, db)| power(db)).sum()
    };
    sum(2_000.0) / sum(0.0).max(1e-30)
}

/// Correlation of two rows of levels.
fn alike(a: &[f64], b: &[f64]) -> f64 {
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

/// How much of the power of `sum` each of `parts` brings, none less than
/// nothing, and how well all of them together follow it, 1 at best.
fn explained(sum: &[f64], parts: &[&[f64]]) -> (Vec<f64>, f64) {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let middle = mean(sum).max(1e-30);
    let weight: Vec<f64> = sum.iter().map(|v| (v + middle * 0.05).powi(-2)).collect();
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
    for _ in 0..300 {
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
    let shares = parts.iter().zip(&gains).map(|(p, g)| g * mean(p) / middle);
    (shares.collect(), 1.0 - off / f64::max(moves, 1e-30))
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
            ("E.GTR", Named::Guitar),
            ("Keyboards", Named::Role(Role::Keys)),
            ("Main 1", Named::Role(Role::MainMix)),
            ("Click", Named::Helper),
            ("Channel 12", Named::Nothing),
            ("", Named::Nothing),
            ("Blue", Named::Unknown),
        ] {
            assert_eq!(from_name(name), named, "{name}");
        }
        assert_eq!(side_of("Keys L"), Some(("keys".into(), -1.0)));
        assert_eq!(side_of("Vocal"), None);
    }
}
