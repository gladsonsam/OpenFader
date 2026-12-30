//! How loud each track is in the mix. Every track is measured only while it
//! plays, tracks of a kind share a place, and the lead stands over all of them.
use super::{
    half, is_low, is_vocal, loudness,
    role::Role,
    tone::{power, Bands, CENTRES, WHOLE},
    voices::Voices,
    Low, Part, TrackMix, LUFS,
};
use crate::{take_check::db, take_eq::Section};
use std::collections::BTreeMap;

/// The lead against everything else together while it sings, in LU. In mixes of
/// engineers a voice is about as loud as the rest (De Man 2017), and listeners
/// like it a little louder (Knoll and Siedenburg 2022).
const LEAD_OVER_REST: f64 = 1.0;
/// The same where the words are.
const WORDS_OVER_REST: f64 = 3.0;
const WORDS: std::ops::Range<f64> = 500.0..5_500.0;
/// What it costs that a kind of track leaves its place, against a lead that is
/// covered by as much.
const MOVE: f64 = 0.03;
/// How far bass and drums leave their place for the low end of the whole mix.
const LOW_ROOM: f64 = 5.0;
/// How much of the distance to the other singers a faint one keeps.
const FAINT: f64 = 0.6;
/// How far an acoustic guitar goes back where keys or electric guitars carry
/// the song. One of them all the time is enough: it adds only its strokes then.
const BEHIND: f64 = 10.0;
/// From here on a covered lead costs in proportion only, so that one place
/// where the lead is far away does not set the levels of all songs.
const ODD: f64 = 3.0;
/// Moments that say enough about a track.
const ENOUGH: usize = 5;

/// Tracks that share a place in the mix.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Lead,
    Backing,
    Drums,
    Bass,
    Harmony,
}
impl Kind {
    /// The kind of a role, and how far under its loudest kind of track it is.
    fn of(role: Role) -> (Self, f64) {
        match role {
            Role::LeadVocal | Role::Speech => (Self::Lead, 0.0),
            Role::BackingVocal => (Self::Backing, 0.0),
            Role::Drums | Role::Kick => (Self::Drums, 0.0),
            Role::Snare => (Self::Drums, -1.0),
            Role::Cymbals => (Self::Drums, -8.0),
            Role::Bass => (Self::Bass, 0.0),
            Role::Keys | Role::ElectricGuitar => (Self::Harmony, 0.0),
            Role::AcousticGuitar => (Self::Harmony, 0.0),
            Role::Other | Role::MainMix => (Self::Harmony, -4.0),
        }
    }
    /// The loudness of all its tracks together under the lead. Drums and bass
    /// from the medians of De Man 2017.
    fn under_lead(self) -> f64 {
        match self {
            Self::Lead => 0.0,
            // Close enough to blend, so that the lead is the first of them.
            Self::Backing => -5.0,
            Self::Drums => -4.0,
            Self::Bass => -4.5,
            Self::Harmony => -2.0,
        }
    }
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0.0), |(s, c), v| (s + v, c + 1.0));
    sum / f64::max(count, 1.0)
}

/// Loudness per moment of each track that is heard, and when it plays.
struct Heard {
    blocks: BTreeMap<usize, Vec<f64>>,
    /// The power where words are.
    words: BTreeMap<usize, Vec<f64>>,
    plays: BTreeMap<usize, Vec<bool>>,
    /// Who leads in each moment.
    leads: Vec<Option<usize>>,
    /// Moments in a place.
    count: usize,
}
impl Heard {
    fn new(
        tracks: &[TrackMix],
        parts: &[Vec<Part>],
        voices: &Voices,
        (places, seconds, rate): (&[usize], f64, u32),
    ) -> Self {
        let used = || tracks.iter().filter(|t| t.skipped.is_none()).map(|t| t.track);
        let count = used().filter_map(|n| parts[n].first()).map(|p| p.moments.len()).max();
        let count = count.unwrap_or(0);
        let ear = Section::loudness(rate);
        let ear = CENTRES.map(|hz| ear.iter().map(|s| s.power(hz, rate)).product::<f64>());
        let sum = |n: usize, weight: &dyn Fn(usize) -> f64| -> Vec<f64> {
            let all = parts[n].iter().flat_map(|p| &p.moments);
            all.map(|(_, bands)| bands.iter().enumerate().map(|(b, v)| v * weight(b)).sum())
                .collect()
        };
        let blocks: BTreeMap<usize, Vec<f64>> = used().map(|n| (n, sum(n, &|b| ear[b]))).collect();
        let is_word = |b: usize| if WORDS.contains(&CENTRES[b]) { 1.0 } else { 0.0 };
        let words = used().map(|n| (n, sum(n, &is_word))).collect();
        let plays = blocks.iter().map(|(n, blocks)| {
            let sung = voices.sung(*n, places, (count, seconds));
            let sung = sung.filter(|s| s.iter().filter(|s| **s).count() >= ENOUGH);
            let loud = loudness(blocks) * 0.1;
            (*n, sung.unwrap_or_else(|| blocks.iter().map(|b| *b > loud).collect()))
        });
        let plays: BTreeMap<usize, Vec<bool>> = plays.collect();
        // Without a known leader, the loudest one.
        let level = |n: &usize| loudness(&blocks[n]);
        let is = |role: Role| used().filter(move |n| tracks[*n].role == role);
        let usual = is(Role::LeadVocal)
            .max_by(|a, b| level(a).total_cmp(&level(b)))
            .or_else(|| is(Role::Speech).max_by(|a, b| level(a).total_cmp(&level(b))));
        let leads = places.iter().flat_map(|place| {
            let lead = voices.leads.get(*place).copied().flatten();
            let lead = lead.filter(|n| {
                tracks[*n].role == Role::LeadVocal && tracks[*n].skipped.is_none()
            });
            std::iter::repeat_n(lead.or(usual), count)
        });
        Self {
            leads: leads.collect(),
            blocks,
            words,
            plays,
            count,
        }
    }
    /// The loudness of a track while it plays, of a lead while it leads.
    fn own(&self, n: usize) -> f64 {
        let plays = |at: &usize| self.plays[&n][*at];
        let of = |at: Vec<usize>| db(mean(at.iter().map(|at| self.blocks[&n][*at]))).max(-90.0);
        let all: Vec<usize> = (0..self.blocks[&n].len()).filter(plays).collect();
        let led = all.iter().copied().filter(|at| self.leads[*at] == Some(n));
        let led: Vec<usize> = led.collect();
        of(if led.len() < ENOUGH { all } else { led })
    }
    /// How much keys and electric guitars play while a track does: 0 when it is
    /// alone, 1 for one of them all the time or both for half of it, 2 at most.
    fn carried(&self, tracks: &[TrackMix], n: usize) -> f64 {
        let plays: Vec<usize> = (0..self.leads.len()).filter(|at| self.plays[&n][*at]).collect();
        let with = |role: Role| {
            let same = self.plays.iter().filter(|(m, _)| tracks[**m].role == role);
            let part = same.map(|(_, other)| {
                plays.iter().filter(|at| other[**at]).count() as f64 / plays.len().max(1) as f64
            });
            part.fold(0.0, f64::max)
        };
        with(Role::Keys) + with(Role::ElectricGuitar)
    }
    /// The part of its singing in which a track leads.
    fn led(&self, n: usize) -> f64 {
        let sung = || (0..self.leads.len()).filter(|at| self.plays[&n][*at]);
        sung().filter(|at| self.leads[*at] == Some(n)).count() as f64 / sung().count().max(1) as f64
    }
    /// Moves the kinds of track, and the leads among each other, until the lead
    /// is in front in as many songs as it can be with one setting for all.
    fn settle(&self, tracks: &[TrackMix], gains: &mut BTreeMap<usize, f64>) {
        // Everything that moves together, and how far it can.
        let mut sets: Vec<Vec<usize>> = Vec::new();
        for of in [Kind::Backing, Kind::Harmony, Kind::Drums, Kind::Bass] {
            let same = gains.keys().copied().filter(|n| Kind::of(tracks[*n].role).0 == of);
            sets.push(same.collect());
        }
        let leads: Vec<usize> =
            gains.keys().copied().filter(|n| tracks[*n].role == Role::LeadVocal).collect();
        if leads.len() > 1 {
            sets.extend(leads.iter().map(|n| vec![*n]));
        }
        // The low end has its own measure, and no words are lost under a bass.
        let is_low = |set: &[usize]| set.iter().any(|n| is_low(tracks[*n].role));
        sets.retain(|s| !s.is_empty() && !s.iter().any(|n| tracks[*n].role == Role::Bass));
        // The sums of each set and place while its lead sings: power and words.
        struct Song {
            lead: usize,
            own: [f64; 2],
            sets: Vec<[f64; 2]>,
        }
        let places = (0..self.leads.len()).step_by(self.count.max(1));
        let songs: Vec<Song> = places
            .filter_map(|place| {
                let lead = self.leads[place]?;
                let sung = (place..place + self.count).filter(|at| self.plays[&lead][*at]);
                let sung: Vec<usize> = sung.collect();
                if sung.len() * 4 < self.count {
                    return None;
                }
                let sum = |n: usize| {
                    [&self.blocks, &self.words].map(|of| {
                        sung.iter().map(|at| of[&n][*at]).sum::<f64>() * power(gains[&n])
                    })
                };
                let of_set = |set: &Vec<usize>| {
                    let all = set.iter().filter(|n| **n != lead).map(|n| {
                        // Who sings along has the same words.
                        let covers = if is_vocal(tracks[*n].role) { 0.5 } else { 1.0 };
                        sum(*n).map(|v| v * covers)
                    });
                    all.fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
                };
                Some(Song {
                    lead: sets.iter().position(|s| s[..] == [lead]).unwrap_or(usize::MAX),
                    own: sum(lead),
                    sets: sets.iter().map(of_set).collect(),
                })
            })
            .collect();
        if songs.is_empty() {
            return;
        }
        let wanted = [LEAD_OVER_REST, WORDS_OVER_REST];
        // Other singers keep their distance rather than the band.
        let sings = |set: &Vec<usize>| tracks[set[0]].role == Role::BackingVocal;
        let stays: Vec<f64> =
            sets.iter().map(|s| if sings(s) { 5.0 * MOVE } else { MOVE }).collect();
        let cost = |moves: &[f64]| -> f64 {
            let of_song = |song: &Song| -> f64 {
                let lead = moves.get(song.lead).copied().unwrap_or(0.0);
                let of = (0..2).map(|k| {
                    let rest = song.sets.iter().zip(moves).map(|(s, m)| s[k] * power(*m));
                    let over = db(song.own[k] * power(lead) / rest.sum::<f64>().max(1e-20));
                    let miss = wanted[k] - over;
                    // More than enough is a small fault too.
                    if miss > ODD {
                        ODD * (2.0 * miss - ODD)
                    } else if miss > 0.0 {
                        miss * miss
                    } else {
                        0.1 * miss * miss
                    }
                });
                of.sum::<f64>() / 2.0
            };
            mean(songs.iter().map(of_song)) + stays.iter().zip(moves).map(|(s, m)| s * m * m).sum::<f64>()
        };
        let mut moves = vec![0.0; sets.len()];
        for step in [2.0, 1.0, 0.5, 0.25] {
            for _ in 0..12 {
                let before = cost(&moves);
                for n in (0..moves.len()).filter(|n| !is_low(&sets[*n])) {
                    for to in [-step, step] {
                        let mut other = moves.clone();
                        other[n] = f64::clamp(other[n] + to, -9.0, 3.0);
                        if cost(&other) < cost(&moves) {
                            moves = other;
                        }
                    }
                }
                if cost(&moves) >= before {
                    break;
                }
            }
        }
        for (set, by) in sets.iter().zip(moves) {
            for n in set {
                *gains.get_mut(n).expect("it is there") += by;
            }
        }
    }
}

/// The value that `part` of `values` are below.
fn part(values: &[f64], part: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let last = sorted.len().checked_sub(1)?;
    Some(sorted[(last as f64 * part).round() as usize])
}

/// Sets the faders. `measured` is in which places the moments of `parts` are,
/// how long each is and the sample rate.
pub(super) fn balance(
    tracks: &mut [TrackMix],
    parts: &[Vec<Part>],
    voices: &Voices,
    measured: (&[usize], f64, u32),
) {
    let heard = Heard::new(tracks, parts, voices, measured);
    if heard.blocks.is_empty() {
        return;
    }
    let kind = |n: usize| Kind::of(tracks[n].role);
    let own: BTreeMap<usize, f64> = heard.blocks.keys().map(|n| (*n, heard.own(*n))).collect();
    let sing: Vec<f64> =
        own.iter().filter(|(n, _)| kind(**n).0 == Kind::Backing).map(|(_, own)| *own).collect();
    let usual = part(&sing, 0.5).unwrap_or(0.0);
    let mut gains: BTreeMap<usize, f64> = BTreeMap::new();
    for (n, own) in &own {
        let quiet = if kind(*n).0 == Kind::Backing {
            // A faint mic brings up the others with its singer, and one that is
            // seldom used does so for most of the time.
            let seldom = 1.0 - (voices.sings.get(n).copied().unwrap_or(1.0) / 0.5).min(1.0);
            FAINT * (usual - own).max(0.0) + 6.0 * seldom
        } else {
            0.0
        };
        let carried = if tracks[*n].role == Role::AcousticGuitar {
            BEHIND * ((heard.carried(tracks, *n) - 0.4) / 0.6).clamp(0.0, 1.0)
        } else {
            0.0
        };
        gains.insert(*n, kind(*n).1 - own - quiet - carried);
    }
    for of in [Kind::Backing, Kind::Drums, Kind::Bass, Kind::Harmony] {
        let same: Vec<usize> = gains.keys().copied().filter(|n| kind(*n).0 == of).collect();
        let at = (0..heard.leads.len()).filter(|at| same.iter().any(|n| heard.plays[n][*at]));
        let all = at.map(|at| same.iter().map(|n| heard.blocks[n][at] * power(gains[n])).sum());
        let level = db(mean(all)).max(-90.0);
        for n in same {
            *gains.get_mut(&n).expect("it is there") += of.under_lead() - level;
        }
    }
    let leads: Vec<usize> = gains.keys().copied().filter(|n| kind(*n).0 == Kind::Lead).collect();
    let lead = leads.iter().copied().max_by(|a, b| heard.led(*a).total_cmp(&heard.led(*b)));
    // Something that hardly sounds is not worth all of its noise.
    let anchor = lead.map_or_else(|| mean(gains.values().copied()), |n| gains[&n]);
    let made_up = |n: usize| tracks[n].comp.map_or(0.0, |c| c.makeup_db);
    let most = anchor + lead.map_or(3.0, made_up);
    let recorded = |n: usize| own[&n] - made_up(n);
    let bounded = |gains: &mut BTreeMap<usize, f64>| {
        for (n, gain) in gains {
            // A mic that nobody used has only the sound of the others.
            let faint = lead.is_some_and(|l| recorded(*n) < recorded(l) - 15.0);
            let room = match tracks[*n].role {
                _ if tracks[*n].low == Some(Low::Noise) => -26.0,
                role if is_vocal(role) && faint => voices.room(*n).min(-6.0),
                role if is_low(role) => 14.0,
                _ if Some(*n) == lead => 6.0,
                _ => voices.room(*n),
            };
            *gain = gain.min(most + room - made_up(*n));
        }
    };
    bounded(&mut gains);
    heard.settle(tracks, &mut gains);
    bounded(&mut gains);
    low_end(tracks, parts, &heard, &mut gains);
    // The lead stays about where it is, and no fader leaves its range.
    let top = gains.values().copied().fold(f64::MIN, f64::max);
    let zero = lead.map_or(anchor, |n| gains[&n]).max(top - 8.0);
    for (n, gain) in gains {
        tracks[n].level_db = half((gain - zero).max(-60.0));
    }
}

/// Brings bass and drums to the low end of a finished mix.
fn low_end(
    tracks: &[TrackMix],
    parts: &[Vec<Part>],
    heard: &Heard,
    gains: &mut BTreeMap<usize, f64>,
) {
    let low = |bands: &Bands| -> f64 { bands[1..6].iter().sum() };
    let of = |n: usize| mean(parts[n].iter().flat_map(|p| &p.moments).map(|m| low(&m.1)));
    let sum = |at: usize| gains.iter().map(|(n, gain)| heard.blocks[n][at] * power(*gain)).sum();
    let whole: Vec<f64> = (0..heard.leads.len()).map(sum).collect();
    // Two sides count twice in the loudness of the finished one, and in ours.
    let want = power(db(low(&WHOLE.map(power))) + 1.5 + db(loudness(&whole)) + LUFS);
    let (mut own, mut others) = (0.0, 0.0);
    for (n, gain) in gains.iter() {
        let sum = of(*n) * power(*gain);
        if is_low(tracks[*n].role) {
            own += sum;
        } else {
            others += sum;
        }
    }
    if own > 0.0 {
        let more = db(((want - others) / own).max(0.01)).clamp(-LOW_ROOM, LOW_ROOM);
        for (n, gain) in gains.iter_mut() {
            if is_low(tracks[*n].role) {
                *gain += more;
            }
        }
    }
}
