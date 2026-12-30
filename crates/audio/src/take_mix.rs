//! Makes a mix of a finished take with nothing but what a mixer has: low cut,
//! equaliser, gate, compressor, fader, pan, a reverb and a delay. Every value
//! comes from the sound of the track and its place among the others.
mod role;
mod tone;

use crate::{
    mix_player::{Limited, Meter, MixPlayer, Strip, COMP_MS},
    take_check::{
        db, listen_to, read_place, stopped, tenth, without_ring, Bins, Fft, Listened, SILENT_DB,
    },
    take_eq::{Filter, Section},
};
use role::{from_name, from_sound, side_of, Named, Sound};
pub use role::Role;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tone::{bands, fit, power, smooth, wanted, Bands, Limits, BANDS, CENTRES, WHOLE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skipped {
    Silent,
    /// Left alone on request, or never part of a mix, such as a click.
    Left,
    MainMix,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub threshold_db: f64,
    pub range_db: f64,
    pub attack_ms: f64,
    pub hold_ms: f64,
    pub release_ms: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comp {
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackMix {
    pub track: usize,
    pub role: Role,
    /// False when the role is a guess.
    pub sure: bool,
    pub skipped: Option<Skipped>,
    /// One low cut and four bands at most.
    pub filters: Vec<Filter>,
    pub gate: Option<Gate>,
    pub comp: Option<Comp>,
    pub level_db: f64,
    /// -1 left to 1 right.
    pub pan: f64,
    pub reverb_db: Option<f64>,
    pub delay_db: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reverb {
    pub seconds: f64,
    pub predelay_ms: f64,
    pub low_cut_hz: f64,
    pub high_cut_hz: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Delay {
    pub ms: f64,
    pub feedback_db: f64,
    pub low_cut_hz: f64,
    pub high_cut_hz: f64,
}
/// Thresholds are in dBFS of the recorded signal, levels relative to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixPlan {
    pub version: u32,
    pub tracks: Vec<TrackMix>,
    pub reverb: Reverb,
    pub delay: Delay,
    /// What makes the mix as loud as the sound before it, and that sound as
    /// loud as the mix. Both leave room for peaks.
    pub lift_db: f64,
    #[serde(default)]
    pub before_db: f64,
    /// A good place to hear it.
    pub place_frame: u64,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct MixRequest {
    pub take_id: String,
    /// Tracks to leave alone.
    #[serde(default)]
    pub skip: BTreeSet<usize>,
    /// What tracks are, where the guess is wrong.
    #[serde(default)]
    pub roles: BTreeMap<usize, Role>,
}

/// Places with music that are listened to closely.
const PLACES: usize = 12;
/// Spectra that are not measured at the start of a place, about 1.4 seconds:
/// filters and effects settle.
const SETTLE: usize = 4;
/// Blocks of loudness, as long as those of the standard.
const BLOCK_SECONDS: f64 = 0.4;
/// The loudness of the comparison when peaks allow it, in LUFS.
const LOUDNESS: f64 = -18.0;
/// Where the loudest measured peak goes at most.
const PEAK_DB: f64 = -3.0;
/// The lead against all others together while it sings, in dB. Bass and drums do
/// not count: they cover no words and follow the low end.
const LEAD_OVER_REST: f64 = 3.0;
/// The reverb below the mix.
const REVERB_BELOW: f64 = 9.0;
/// Ranges in which a mix is taken apart, and those where a voice is strongest.
const RANGES: [(f64, f64); 5] = [
    (80.0, 200.0),
    (200.0, 500.0),
    (500.0, 1_200.0),
    (1_200.0, 3_000.0),
    (3_000.0, 8_000.0),
];
const VOICE: std::ops::Range<usize> = 1..3;

/// What a track of a kind gets, before it was listened to.
struct Habit {
    /// Loudness against the lead.
    level: f64,
    /// Where the low cut can be.
    low_cut: (f64, f64),
    limits: Limits,
    /// How far a gate closes at most, its attack, hold and release.
    gate: Option<(f64, f64, f64, f64)>,
    /// How much a loud moment is pressed, the least and the most ratio, attack
    /// and release.
    comp: Option<(f64, f64, f64, f64, f64)>,
    reverb: Option<f64>,
    delay: Option<f64>,
}
fn habit(role: Role) -> Habit {
    let limits = |cut, boost, shelf| Limits {
        cut,
        boost,
        shelf,
        low: if is_low(role) { 4.0 } else { 0.0 },
    };
    let voice = Habit {
        level: 0.0,
        low_cut: (90.0, 150.0),
        limits: limits(7.0, 4.0, 6.0),
        gate: Some((12.0, 4.0, 300.0, 350.0)),
        comp: Some((7.0, 2.5, 4.0, 12.0, 200.0)),
        reverb: Some(-8.0),
        delay: Some(-14.0),
    };
    match role {
        Role::LeadVocal => voice,
        Role::BackingVocal => Habit {
            level: -4.0,
            low_cut: (110.0, 170.0),
            reverb: Some(-6.0),
            delay: None,
            ..voice
        },
        Role::Speech => Habit {
            level: 0.0,
            comp: Some((8.0, 2.5, 4.0, 10.0, 200.0)),
            reverb: None,
            delay: None,
            ..voice
        },
        Role::Drums => Habit {
            level: -4.0,
            low_cut: (28.0, 40.0),
            limits: limits(7.0, 4.0, 5.0),
            gate: None,
            comp: Some((4.0, 2.0, 3.0, 25.0, 140.0)),
            reverb: Some(-14.0),
            delay: None,
        },
        Role::Kick => Habit {
            level: -6.0,
            low_cut: (25.0, 35.0),
            limits: limits(8.0, 4.0, 5.0),
            gate: Some((18.0, 1.0, 100.0, 150.0)),
            comp: Some((4.0, 2.5, 4.0, 25.0, 120.0)),
            reverb: None,
            delay: None,
        },
        Role::Snare => Habit {
            level: -6.0,
            low_cut: (80.0, 130.0),
            limits: limits(7.0, 4.0, 5.0),
            gate: Some((12.0, 1.0, 120.0, 180.0)),
            comp: Some((5.0, 2.5, 4.0, 15.0, 120.0)),
            reverb: Some(-10.0),
            delay: None,
        },
        Role::Cymbals => Habit {
            level: -14.0,
            low_cut: (200.0, 350.0),
            limits: limits(6.0, 3.0, 3.0),
            gate: None,
            comp: None,
            reverb: Some(-14.0),
            delay: None,
        },
        Role::Bass => Habit {
            level: -5.0,
            low_cut: (28.0, 38.0),
            limits: limits(6.0, 7.0, 4.0),
            gate: None,
            comp: Some((7.0, 3.0, 4.0, 25.0, 250.0)),
            reverb: None,
            delay: None,
        },
        Role::AcousticGuitar => Habit {
            level: -9.0,
            low_cut: (80.0, 130.0),
            limits: limits(7.0, 4.0, 6.0),
            gate: None,
            comp: Some((5.0, 2.0, 3.0, 20.0, 200.0)),
            reverb: Some(-10.0),
            delay: None,
        },
        Role::ElectricGuitar => Habit {
            level: -6.0,
            low_cut: (80.0, 120.0),
            limits: limits(6.0, 4.0, 4.0),
            gate: None,
            comp: Some((4.0, 2.0, 2.5, 25.0, 250.0)),
            reverb: Some(-7.0),
            delay: Some(-14.0),
        },
        Role::Keys => Habit {
            level: -5.5,
            low_cut: (30.0, 60.0),
            limits: limits(6.0, 4.0, 6.0),
            gate: None,
            comp: Some((4.0, 2.0, 2.5, 30.0, 300.0)),
            reverb: Some(-10.0),
            delay: None,
        },
        Role::Other | Role::MainMix => Habit {
            level: -9.0,
            low_cut: (30.0, 80.0),
            limits: limits(5.0, 3.0, 4.0),
            gate: None,
            comp: Some((3.0, 1.5, 2.5, 25.0, 250.0)),
            reverb: Some(-12.0),
            delay: None,
        },
    }
}
fn is_vocal(role: Role) -> bool {
    matches!(role, Role::LeadVocal | Role::BackingVocal)
}
fn is_low(role: Role) -> bool {
    matches!(role, Role::Bass | Role::Kick | Role::Drums)
}
fn half(value: f64) -> f64 {
    (value * 2.0).round() / 2.0
}

/// How often each level was there, in steps of half a dB.
#[derive(Clone)]
struct Levels(Vec<u32>);
impl Levels {
    const LOWEST: f64 = -110.0;
    fn new() -> Self {
        Self(vec![0; 260])
    }
    fn add(&mut self, db: f64) {
        let last = self.0.len() - 1;
        self.0[(((db - Self::LOWEST) * 2.0).max(0.0) as usize).min(last)] += 1;
    }
    fn join(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a += b;
        }
    }
    fn steps(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let at = |(n, count): (usize, &u32)| (Self::LOWEST + n as f64 / 2.0, f64::from(*count));
        self.0.iter().enumerate().map(at)
    }
    /// The level that `part` of the moments over `from` are below.
    fn part(&self, part: f64, from: f64) -> f64 {
        let over = || self.steps().filter(move |s| s.0 >= from);
        let wanted = over().map(|s| s.1).sum::<f64>() * part;
        let mut sum = 0.0;
        for (db, count) in over() {
            sum += count;
            if sum >= wanted && sum > 0.0 {
                return db;
            }
        }
        Self::LOWEST
    }
    /// Splits the moments into two kinds: the valley between them, and how far
    /// they are apart.
    fn split(&self, from: f64) -> Option<(f64, f64)> {
        let steps: Vec<_> = self.steps().filter(|s| s.0 >= from).collect();
        let total: f64 = steps.iter().map(|s| s.1).sum();
        let all: f64 = steps.iter().map(|s| s.0 * s.1).sum();
        let (mut count, mut sum, mut best) = (0.0, 0.0, None);
        let mut most = 0.0;
        for (db, n) in &steps {
            count += n;
            sum += db * n;
            if count < total * 0.05 || count > total * 0.95 {
                continue;
            }
            let apart = (all - sum) / (total - count) - sum / count;
            let between = count * (total - count) * apart * apart;
            if between > most {
                most = between;
                best = Some((*db, apart));
            }
        }
        best
    }
}

/// What was measured of one track in one place.
struct Part {
    levels: Levels,
    /// Level and power per band of each moment.
    moments: Vec<(f64, Bands)>,
    /// Power as the ear hears it, per block.
    blocks: Vec<f64>,
}

struct Studio<'a> {
    take: &'a Listened,
    places: Vec<usize>,
    keep_on: &'a (dyn Fn() -> bool + Sync),
}
impl Studio<'_> {
    fn rate(&self) -> u32 {
        self.take.manifest.sample_rate
    }
    /// Does `work` for each place, a few at once.
    fn each<R: Send>(
        &self,
        work: impl Fn(&mut Place) -> io::Result<R> + Sync,
    ) -> io::Result<Vec<R>> {
        // Leaves most of the computer to whatever else runs.
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get() / 2)
            .clamp(1, 4);
        let next = AtomicUsize::new(0);
        let done = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(place) = self.places.get(n) else {
                        break;
                    };
                    let result = if (self.keep_on)() {
                        let left = self.take.length as usize / self.take.fft.size;
                        let mut place = Place {
                            take: self.take,
                            at: self.take.starts[*place],
                            left,
                            // In a very short take there is not that much time.
                            settles: SETTLE.min(left / 3) + 1,
                        };
                        work(&mut place)
                    } else {
                        Err(stopped())
                    };
                    done.lock().expect("a listener panicked").push((n, result));
                });
            }
        });
        let mut done = done.into_inner().expect("a listener panicked");
        done.sort_by_key(|d| d.0);
        done.into_iter().map(|d| d.1).collect()
    }
    /// The tracks after what `plan` does to each, before their faders.
    fn parts(&self, plan: &[TrackMix], ms: f64) -> io::Result<Vec<Vec<Part>>> {
        let tracks = plan.iter().filter(|t| t.skipped.is_none());
        let tracks: Vec<&TrackMix> = tracks.collect();
        let (rate, fft, bins) = (self.rate(), &self.take.fft, &self.take.bins);
        let found = self.each(|place| {
            let strips = tracks
                .iter()
                .map(|t| Strip::new(&t.filters, t.gate, t.comp, rate));
            let mut strips = strips.collect::<io::Result<Vec<_>>>()?;
            let new = || Ears {
                meter: Meter::new(ms, f64::from(rate)),
                levels: Levels::new(),
                moments: Vec::new(),
                loudness: Loudness::new(rate),
            };
            let mut ears: Vec<Ears> = tracks.iter().map(|_| new()).collect();
            let mut work = Vec::new();
            while let Some(mut audio) = place.next()? {
                let settled = place.settles == 0;
                for ((strip, ears), track) in strips.iter_mut().zip(&mut ears).zip(&tracks) {
                    let samples = &mut audio[track.track];
                    for (n, sample) in samples.iter_mut().enumerate() {
                        let y = strip.next(f64::from(*sample));
                        *sample = y as f32;
                        ears.meter.hear(y);
                        ears.loudness.hear([y; 2], settled);
                        if settled && n % 48 == 0 {
                            ears.levels.add(ears.meter.db());
                        }
                    }
                    if settled {
                        ears.moments.push(moment(samples, fft, bins, &mut work));
                    }
                }
            }
            Ok(ears
                .into_iter()
                .map(|e| Part {
                    levels: e.levels,
                    moments: e.moments,
                    blocks: e.loudness.blocks,
                })
                .collect::<Vec<Part>>())
        })?;
        let mut out: Vec<Vec<Part>> = (0..plan.len()).map(|_| Vec::new()).collect();
        for place in found {
            for (track, part) in tracks.iter().zip(place) {
                out[track.track].push(part);
            }
        }
        Ok(out)
    }
}
/// Reads a place, as much at once as one spectrum needs: many tracks at a high
/// rate are big.
struct Place<'a> {
    take: &'a Listened,
    at: u64,
    left: usize,
    settles: usize,
}
impl Place<'_> {
    fn next(&mut self) -> io::Result<Option<Vec<Vec<f32>>>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        self.settles = self.settles.saturating_sub(1);
        let frames = self.take.fft.size as u64;
        let part = (self.at, frames);
        self.at += frames;
        read_place(&self.take.dir, &self.take.manifest, part).map(Some)
    }
}
/// A [`Part`] while it is measured.
struct Ears {
    meter: Meter,
    levels: Levels,
    moments: Vec<(f64, Bands)>,
    loudness: Loudness,
}
fn moment(samples: &[f32], fft: &Fft, bins: &Bins, work: &mut Vec<(f64, f64)>) -> (f64, Bands) {
    let power = fft.power(samples, work);
    (db(power.iter().skip(1).sum()), bands(&power, bins.step))
}
/// Power as the ear hears it. Both sides count, as in ITU-R BS.1770.
struct Loudness {
    ears: [[Section; 2]; 2],
    size: usize,
    count: usize,
    sum: f64,
    blocks: Vec<f64>,
}
impl Loudness {
    fn new(rate: u32) -> Self {
        Self {
            ears: [Section::loudness(rate); 2],
            size: (f64::from(rate) * BLOCK_SECONDS) as usize,
            count: 0,
            sum: 0.0,
            blocks: Vec::new(),
        }
    }
    fn hear(&mut self, frame: [f64; 2], counts: bool) {
        for ([a, b], v) in self.ears.iter_mut().zip(frame) {
            let y = b.next(a.next(v));
            if counts {
                self.sum += y * y;
            }
        }
        if counts {
            self.count += 1;
            if self.count == self.size {
                self.blocks.push(self.sum / self.size as f64);
                self.sum = 0.0;
                self.count = 0;
            }
        }
    }
}
const LUFS: f64 = -0.691;
/// The mean of the blocks that count, as a power.
fn loudness(blocks: &[f64]) -> f64 {
    let mean = |over: f64| {
        let loud: Vec<f64> = blocks.iter().copied().filter(|v| *v > over).collect();
        loud.iter().sum::<f64>() / loud.len().max(1) as f64
    };
    let least = power(-70.0 - LUFS);
    mean(least.max(mean(least) * 0.1))
}
fn lufs(blocks: &[f64]) -> f64 {
    LUFS + db(loudness(blocks))
}
fn mean_bands<'a>(moments: impl Iterator<Item = &'a (f64, Bands)>, over: f64) -> Bands {
    let (mut sum, mut count) = ([0.0; BANDS], 0.0);
    for (_, bands) in moments.filter(|m| m.0 >= over) {
        count += 1.0;
        for (sum, v) in sum.iter_mut().zip(bands) {
            *sum += v;
        }
    }
    sum.map(|v| v / f64::max(count, 1.0))
}
fn loud_level(moments: &[(f64, Bands)], part: f64) -> f64 {
    let mut levels: Vec<f64> = moments.iter().map(|m| m.0).collect();
    levels.sort_by(f64::total_cmp);
    let at = (levels.len() as f64 * part) as usize;
    levels
        .get(at.min(levels.len().saturating_sub(1)))
        .copied()
        .unwrap_or(-120.0)
}

/// The whole mix as it plays.
struct Whole {
    mix: Vec<f64>,
    before: Vec<f64>,
    tone: Bands,
    peak: f64,
    before_peak: f64,
}

/// Makes the mix of a finished take. `keep_on` is asked again and again and
/// ends it when the disk is needed for something else.
pub fn make_mix(
    root: &Path,
    request: &MixRequest,
    keep_on: impl Fn() -> bool + Sync,
) -> io::Result<MixPlan> {
    let take = listen_to(root, &request.take_id, &keep_on)?;
    let channels = usize::from(take.manifest.channels);
    let of_take = |track: &usize| *track < channels;
    if !request.skip.iter().all(of_take) || !request.roles.keys().all(of_take) {
        return Err(crate::invalid("This take has no such track."));
    }
    let mut studio = Studio {
        take: &take,
        places: Vec::new(),
        keep_on: &keep_on,
    };
    let mut tracks = studio.name_tracks(request)?;
    let lead = studio.find_places(&tracks);
    let mut plan = MixPlan {
        version: 1,
        reverb: Reverb {
            // Less of it where drums keep the time.
            seconds: if tracks.iter().any(|t| {
                t.skipped.is_none() && matches!(t.role, Role::Drums | Role::Kick | Role::Snare)
            }) {
                2.8
            } else {
                3.4
            },
            predelay_ms: 40.0,
            low_cut_hz: 250.0,
            high_cut_hz: 7_000.0,
        },
        delay: Delay {
            ms: 420.0,
            feedback_db: -11.0,
            low_cut_hz: 300.0,
            high_cut_hz: 4_000.0,
        },
        lift_db: 0.0,
        before_db: 0.0,
        place_frame: take.starts[lead],
        tracks: Vec::new(),
    };
    if tracks.iter().all(|t| t.skipped.is_some()) {
        plan.tracks = tracks;
        return Ok(plan);
    }
    place_in_room(&mut tracks, &take.manifest.channel_names);
    let raw = studio.clean(&mut tracks)?;
    let mut bias = vec![[0.0; BANDS]; channels];
    plan.tracks = tracks;
    for round in 0..3 {
        studio.equalise(&mut plan.tracks, &raw, &bias);
        studio.press(&mut plan.tracks)?;
        let parts = studio.parts(&plan.tracks, COMP_MS)?;
        balance(&mut plan.tracks, &parts);
        let whole = studio.whole(&plan)?;
        settle_sends(&mut plan, &studio, &whole)?;
        if round < 2 {
            lean(&plan.tracks, &parts, &whole.tone, &mut bias);
        }
    }
    let whole = studio.whole(&plan)?;
    let (mix, before) = (lufs(&whole.mix), lufs(&whole.before));
    let loud = LOUDNESS
        .min(mix + PEAK_DB - whole.peak)
        .min(before + PEAK_DB - whole.before_peak);
    plan.lift_db = tenth((loud - mix).clamp(-60.0, 60.0));
    plan.before_db = tenth((loud - before).clamp(-60.0, 60.0));
    Ok(plan)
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
    fn name_tracks(&self, request: &MixRequest) -> io::Result<Vec<TrackMix>> {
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
    fn active(&self, track: usize, place: usize) -> f64 {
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
    fn music(&self, tracks: &[TrackMix]) -> Vec<f64> {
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
    /// Chooses the places to listen to closely and returns the best of all.
    fn find_places(&mut self, tracks: &[TrackMix]) -> usize {
        let music = self.music(tracks);
        let lead = tracks
            .iter()
            .find(|t| t.role == Role::LeadVocal && t.skipped.is_none());
        let score = |place: usize| {
            let sung = lead.map_or(0.0, |t| {
                ((self.active(t.track, place) + 20.0) / 14.0).clamp(0.0, 1.0)
            });
            music[place] + 2.0 * sung
        };
        let mut order: Vec<usize> = (0..self.take.starts.len()).collect();
        order.sort_by(|a, b| score(*b).total_cmp(&score(*a)));
        let best = order[0];
        order.truncate(PLACES);
        // Nobody is left out because of a song without them.
        for track in tracks.iter().filter(|t| t.skipped.is_none()) {
            if order.iter().any(|p| self.active(track.track, *p) > -10.0) {
                continue;
            }
            let own = (0..self.take.starts.len()).max_by(|a, b| {
                self.active(track.track, *a)
                    .total_cmp(&self.active(track.track, *b))
            });
            order.extend(own.filter(|p| !order.contains(p) && order.len() < PLACES + 6));
        }
        order.sort_unstable();
        self.places = order;
        best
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

    /// Low cut and gate, from the recorded sound. Returns that sound.
    fn clean(&self, tracks: &mut [TrackMix]) -> io::Result<Vec<Vec<Part>>> {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let (from, to) = habit(track.role).low_cut;
            let heard = &self.take.heard[track.track];
            let top = heard.moments.iter().map(|m| m.level).fold(-120.0, f64::max);
            let mut low: Vec<f64> = heard
                .moments
                .iter()
                .filter(|m| m.level > top - 20.0)
                .filter_map(|m| m.lowest)
                .collect();
            low.sort_by(f64::total_cmp);
            // Under the lowest notes. Without a tone, in the middle.
            let hz = match low.get(low.len() / 10) {
                Some(hz) if to > 65.0 => (hz * 0.75).clamp(from, to),
                _ => (from + to) / 2.0,
            };
            track.filters = vec![Filter::LowCut {
                hz: (hz / 5.0).round() * 5.0,
            }];
        }
        let parts = self.parts(tracks, 5.0)?;
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let Some((most, attack_ms, hold_ms, release_ms)) = habit(track.role).gate else {
                continue;
            };
            let levels = joined(&parts[track.track]);
            let loud = levels.part(0.95, levels.part(0.5, -100.0));
            let Some((valley, apart)) = levels.split(-100.0) else {
                continue;
            };
            // It never stops, so there is nothing to close it for.
            if apart < 12.0 {
                continue;
            }
            let (low, high) = if is_vocal(track.role) || track.role == Role::Speech {
                (loud - 28.0, loud - 17.0)
            } else {
                (loud - 24.0, loud - 12.0)
            };
            track.gate = Some(Gate {
                threshold_db: half(valley.clamp(low, high)),
                range_db: (apart * 0.5).clamp(6.0, most).round(),
                attack_ms,
                hold_ms,
                release_ms,
            });
        }
        Ok(parts)
    }

    /// Four bands at most, from what is missing or too much.
    fn equalise(&self, tracks: &mut [TrackMix], raw: &[Vec<Part>], bias: &[Bands]) {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let role = track.role;
            let moments: Vec<(f64, Bands)> = raw[track.track]
                .iter()
                .flat_map(|p| p.moments.iter().copied())
                .collect();
            let loud = loud_level(&moments, 0.9);
            let has = mean_bands(moments.iter(), loud - 12.0).map(db);
            let quiet = loud_level(&moments, 0.1);
            let floor = moments.iter().filter(|m| m.0 <= quiet);
            let floor = mean_bands(floor, -200.0).map(db);
            let has = smooth(&has);
            let goal = wanted(role);
            let most = has.iter().copied().fold(-200.0, f64::max);
            let top = goal.iter().copied().fold(-200.0, f64::max);
            let mut weight: Bands = std::array::from_fn(|n| {
                // What matters is what the ear gets of it, and nothing can be
                // made louder that is not there.
                let wanted = ((goal[n] - top + 30.0) / 30.0).clamp(0.0, 1.0);
                let there = ((has[n] - most + 50.0) / 12.0).clamp(0.0, 1.0);
                let clear = if track.gate.is_some() && goal[n] > has[n] {
                    ((has[n] - floor[n]) / 10.0).clamp(0.2, 1.0)
                } else {
                    1.0
                };
                wanted * there * clear
            });
            if let Some(Filter::LowCut { hz }) = track.filters.first() {
                for (weight, centre) in weight.iter_mut().zip(CENTRES) {
                    if centre < hz * 1.2 {
                        *weight = 0.0;
                    }
                }
            }
            let error: Bands =
                std::array::from_fn(|n| 0.8 * (goal[n] - has[n]) + bias[track.track][n]);
            track.filters.truncate(1);
            let ring = without_ring(&self.take.heard[track.track]);
            let count = 4 - usize::from(ring.is_some());
            track.filters.extend(ring);
            let limits = habit(role).limits;
            track
                .filters
                .extend(fit(&error, &weight, count, &limits, self.rate()));
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].filters = tracks[one].filters.clone();
        }
    }

    /// Compressors, from how much the level of each track moves.
    fn press(&self, tracks: &mut [TrackMix]) -> io::Result<()> {
        for track in tracks.iter_mut() {
            track.comp = None;
        }
        let parts = self.parts(tracks, COMP_MS)?;
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let Some((most, least_ratio, most_ratio, attack_ms, release_ms)) =
                habit(track.role).comp
            else {
                continue;
            };
            let levels = joined(&parts[track.track]);
            let peak = levels.part(0.99, -100.0);
            let from = peak - 24.0;
            let loud = levels.part(0.95, from);
            let spread = loud - levels.part(0.25, from);
            let ratio = half((1.0 + spread / 5.0).clamp(least_ratio, most_ratio));
            // A steady track needs less.
            let most = most * (spread / 10.0).clamp(0.6, 1.2);
            let threshold = half(loud - most / (1.0 - 1.0 / ratio)).clamp(-80.0, -3.0);
            let (mut before, mut after) = (0.0, 0.0);
            for (level, count) in levels.steps().filter(|s| s.0 >= from) {
                let cut = (level - threshold).max(0.0) * (1.0 - 1.0 / ratio);
                before += count * power(level);
                after += count * power(level - cut);
            }
            track.comp = Some(Comp {
                threshold_db: threshold,
                ratio,
                attack_ms,
                release_ms,
                makeup_db: half(db(before / f64::max(after, 1e-20))),
            });
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].comp = tracks[one].comp;
            tracks[other].gate = tracks[one].gate;
        }
        Ok(())
    }

    /// Plays the plan, all of it.
    fn whole(&self, plan: &MixPlan) -> io::Result<Whole> {
        let mut plan = plan.clone();
        plan.lift_db = 0.0;
        plan.before_db = 0.0;
        let channels = usize::from(self.take.manifest.channels);
        // Far under the limiter, to see the peaks themselves.
        plan.lift_db = -40.0;
        let limited = Arc::new(Limited::default());
        let (rate, fft, bins) = (self.rate(), &self.take.fft, &self.take.bins);
        let found = self.each(|place| {
            let player = || MixPlayer::new(&plan, channels, rate, 1.0, limited.clone());
            let mut players = [player()?, player()?];
            let mut loudness = [Loudness::new(rate), Loudness::new(rate)];
            let mut peaks = [0f64; 2];
            let mut tone = [0.0; BANDS];
            let mut work = Vec::new();
            let (mut frame, levels) = (vec![0f32; channels], vec![1f32; channels]);
            while let Some(audio) = place.next()? {
                let settled = place.settles == 0;
                let mut sides = [Vec::with_capacity(fft.size), Vec::with_capacity(fft.size)];
                for n in 0..fft.size {
                    for (value, track) in frame.iter_mut().zip(&audio) {
                        *value = track[n];
                    }
                    for (which, player) in players.iter_mut().enumerate() {
                        let on = which == 0;
                        let back = if on { 100.0 } else { 1.0 };
                        let out = player.next(&frame, &levels, true, on);
                        let out = out.map(|v| f64::from(v) * back);
                        loudness[which].hear(out, settled);
                        if settled {
                            peaks[which] = peaks[which].max(out[0].abs()).max(out[1].abs());
                        }
                        if on {
                            sides[0].push(out[0] as f32);
                            sides[1].push(out[1] as f32);
                        }
                    }
                }
                if settled {
                    for side in &sides {
                        let (_, bands) = moment(side, fft, bins, &mut work);
                        for (sum, v) in tone.iter_mut().zip(bands) {
                            *sum += v;
                        }
                    }
                }
            }
            let [mix, before] = loudness.map(|l| l.blocks);
            Ok((mix, before, tone, peaks[0], peaks[1]))
        })?;
        let mut whole = Whole {
            mix: Vec::new(),
            before: Vec::new(),
            tone: [0.0; BANDS],
            peak: 0.0,
            before_peak: 0.0,
        };
        for (mix, before, tone, peak, before_peak) in found {
            whole.mix.extend(mix);
            whole.before.extend(before);
            for (sum, v) in whole.tone.iter_mut().zip(tone) {
                *sum += v;
            }
            whole.peak = whole.peak.max(peak);
            whole.before_peak = whole.before_peak.max(before_peak);
        }
        whole.peak = db(whole.peak.powi(2));
        whole.before_peak = db(whole.before_peak.powi(2));
        Ok(whole)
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

fn joined(parts: &[Part]) -> Levels {
    let mut all = Levels::new();
    for part in parts {
        all.join(&part.levels);
    }
    all
}

/// The two sides of stereo sources, by their names.
fn pairs(tracks: &[TrackMix], names: &[String]) -> Vec<(usize, usize)> {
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

/// Who stands where. What carries the song and the low end is in the middle.
fn place_in_room(tracks: &mut [TrackMix], names: &[String]) {
    let pairs = pairs(tracks, names);
    for (left, right) in &pairs {
        tracks[*left].pan = -0.8;
        tracks[*right].pan = 0.8;
    }
    let single = |n: usize| !pairs.iter().any(|(a, b)| *a == n || *b == n);
    let count = |role: Role| {
        let same = |t: &&TrackMix| t.role == role && t.skipped.is_none() && single(t.track);
        tracks.iter().filter(same).count()
    };
    let has_guitars = count(Role::AcousticGuitar) + count(Role::ElectricGuitar) > 0;
    let numbers: BTreeMap<usize, usize> = [
        Role::BackingVocal,
        Role::AcousticGuitar,
        Role::ElectricGuitar,
        Role::Keys,
        Role::Other,
        Role::Cymbals,
        Role::Drums,
    ]
    .into_iter()
    .flat_map(|role| {
        let same = tracks
            .iter()
            .filter(move |t| t.role == role && t.skipped.is_none());
        let same: Vec<usize> = same.map(|t| t.track).filter(|t| single(*t)).collect();
        same.into_iter().enumerate().map(|(n, t)| (t, n))
    })
    .collect();
    let of = count(Role::BackingVocal);
    let (keys, drums) = (count(Role::Keys), count(Role::Drums));
    for track in tracks.iter_mut() {
        let Some(n) = numbers.get(&track.track) else {
            continue;
        };
        let side = if n % 2 == 0 { -1.0 } else { 1.0 };
        let out = (n / 2) as f64;
        track.pan = match track.role {
            Role::BackingVocal if of == 1 => 0.2,
            Role::BackingVocal => side * (0.3 + 0.15 * out).min(0.6),
            Role::AcousticGuitar => side * (0.45 + 0.2 * out).min(0.8),
            Role::ElectricGuitar => -side * (0.5 + 0.2 * out).min(0.8),
            // One keyboard gives the guitars the sides and stays near the middle.
            Role::Keys if keys == 1 => {
                if has_guitars {
                    -0.15
                } else {
                    0.0
                }
            }
            Role::Keys => side * 0.45,
            Role::Drums if drums > 1 => side * (0.2 + 0.15 * out).min(0.5),
            Role::Cymbals => side * 0.5,
            Role::Other => side * 0.35,
            _ => 0.0,
        };
    }
}

/// Faders: each track at its usual place under the lead, then the lead over
/// all others together, then the low end as strong as in a finished mix.
fn balance(tracks: &mut [TrackMix], parts: &[Vec<Part>]) {
    let used: Vec<usize> = (0..tracks.len())
        .filter(|n| tracks[*n].skipped.is_none())
        .collect();
    let blocks: BTreeMap<usize, Vec<f64>> = used
        .iter()
        .map(|n| {
            let all = parts[*n].iter().flat_map(|p| p.blocks.iter().copied());
            (*n, all.collect())
        })
        .collect();
    let own = |n: usize| db(loudness(&blocks[&n])).max(-90.0);
    let lead = used
        .iter()
        .copied()
        .filter(|n| tracks[*n].role == Role::LeadVocal)
        .max_by(|a, b| own(*a).total_cmp(&own(*b)));
    let backing = used
        .iter()
        .filter(|n| tracks[**n].role == Role::BackingVocal)
        .count();
    let mut gains: BTreeMap<usize, f64> = BTreeMap::new();
    for n in &used {
        let role = tracks[*n].role;
        let same = used.iter().filter(|m| tracks[**m].role == role).count();
        // Two of a kind share the place of one, but not all of it.
        let shared = 6.0 * (same as f64).log10();
        let crowd = if role == Role::BackingVocal && backing < 2 {
            1.0
        } else {
            0.0
        };
        gains.insert(*n, habit(role).level - shared + crowd - own(*n));
    }
    // Something that hardly sounds is not worth all of its noise.
    let anchor = lead.map_or_else(
        || {
            let sum: f64 = gains.values().sum();
            sum / gains.len().max(1) as f64
        },
        |n| gains[&n],
    );
    let made_up = |n: usize| tracks[n].comp.map_or(0.0, |c| c.makeup_db);
    let most = anchor + lead.map_or(3.0, made_up);
    let recorded = |n: usize| own(n) - made_up(n);
    for (n, gain) in &mut gains {
        // A mic that nobody used has only the sound of the others.
        let unused =
            is_vocal(tracks[*n].role) && lead.is_some_and(|l| recorded(*n) < recorded(l) - 15.0);
        let room = match tracks[*n].role {
            _ if unused => -6.0,
            role if is_low(role) => 14.0,
            _ => 6.0,
        };
        *gain = gain.min(most + room - made_up(*n));
    }
    let sum_of = |gains: &BTreeMap<usize, f64>, at: usize, who: &dyn Fn(usize) -> bool| -> f64 {
        used.iter()
            .filter(|n| who(**n))
            .map(|n| blocks[n].get(at).copied().unwrap_or(0.0) * power(gains[n]))
            .sum()
    };
    if let Some(lead) = lead {
        let over = loudness(&blocks[&lead]) * 0.25;
        let sung: Vec<usize> = (0..blocks[&lead].len())
            .filter(|at| blocks[&lead][*at] > over)
            .collect();
        let band = |n: usize| n != lead && !is_low(tracks[n].role);
        for _ in 0..3 {
            let voice: f64 = sung.iter().map(|at| sum_of(&gains, *at, &|n| n == lead)).sum();
            let rest: f64 = sung.iter().map(|at| sum_of(&gains, *at, &band)).sum();
            if rest > 0.0 {
                let more = (db(voice / rest) - LEAD_OVER_REST).clamp(-6.0, 4.0);
                for (n, gain) in &mut gains {
                    if band(*n) {
                        *gain += more;
                    }
                }
            }
            low_end(tracks, parts, &blocks, &mut gains);
        }
    } else {
        low_end(tracks, parts, &blocks, &mut gains);
    }
    // The lead stays about where it is, and no fader leaves its range.
    let top = gains.values().copied().fold(f64::MIN, f64::max);
    let zero = gains.get(&lead.unwrap_or(usize::MAX)).copied();
    let zero = zero.unwrap_or(anchor).max(top - 8.0);
    for (n, gain) in gains {
        tracks[n].level_db = half((gain - zero).max(-60.0));
    }
}

/// Brings bass and drums to the low end of a finished mix.
fn low_end(
    tracks: &[TrackMix],
    parts: &[Vec<Part>],
    blocks: &BTreeMap<usize, Vec<f64>>,
    gains: &mut BTreeMap<usize, f64>,
) {
    let low = |bands: &Bands| -> f64 { bands[1..6].iter().sum() };
    let count = blocks.values().map(Vec::len).max().unwrap_or(0);
    let of = |n: usize| -> f64 {
        let all: Vec<&(f64, Bands)> = parts[n].iter().flat_map(|p| &p.moments).collect();
        all.iter().map(|m| low(&m.1)).sum::<f64>() / all.len().max(1) as f64
    };
    let whole: Vec<f64> = (0..count)
        .map(|at| {
            gains
                .iter()
                .map(|(n, gain)| blocks[n].get(at).copied().unwrap_or(0.0) * power(*gain))
                .sum()
        })
        .collect();
    // Two sides count twice in the loudness of the finished one, and in ours.
    let want = power(db(low(&WHOLE.map(power))) - 1.0 + db(loudness(&whole)) + LUFS);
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
        let more = db(((want - others) / own).max(0.01)).clamp(-4.0, 4.0);
        for (n, gain) in gains.iter_mut() {
            if is_low(tracks[*n].role) {
                *gain += more;
            }
        }
    }
}

/// Reverb and delay as loud as they should be, whatever is sent there.
fn settle_sends(plan: &mut MixPlan, studio: &Studio, whole: &Whole) -> io::Result<()> {
    let full = lufs(&whole.mix);
    let mut dry = plan.clone();
    for track in &mut dry.tracks {
        track.reverb_db = None;
    }
    let dry = lufs(&studio.whole(&dry)?.mix);
    let wet = db((power(full) - power(dry)).max(power(full) * 1e-3));
    let more = half((full - REVERB_BELOW - wet).clamp(-6.0, 6.0));
    for track in &mut plan.tracks {
        if let Some(send) = &mut track.reverb_db {
            *send = (*send + more).clamp(-40.0, 0.0);
        }
    }
    Ok(())
}

/// Where the mix is still away from a finished one, the tracks that make this
/// part of the sound go there. What covers the words of the lead makes room.
fn lean(tracks: &[TrackMix], parts: &[Vec<Part>], tone: &Bands, bias: &mut [Bands]) {
    let total: f64 = tone.iter().sum();
    let goal = WHOLE.map(power);
    let goal_sum: f64 = goal.iter().sum();
    let missing = smooth(&std::array::from_fn(|n| {
        db(goal[n] / goal_sum) - db(tone[n] / total)
    }));
    let own: Vec<Bands> = tracks
        .iter()
        .map(|t| {
            let all = parts[t.track].iter().flat_map(|p| &p.moments);
            mean_bands(all, -200.0).map(|v| v * power(t.level_db))
        })
        .collect();
    let lead: Bands = std::array::from_fn(|n| {
        let leads = tracks.iter().zip(&own);
        let leads = leads.filter(|(t, _)| t.role == Role::LeadVocal);
        leads.map(|(_, b)| b[n]).sum()
    });
    for (track, bands) in tracks.iter().zip(&own) {
        if track.skipped.is_some() {
            continue;
        }
        for n in 0..BANDS {
            let all: f64 = own.iter().map(|b| b[n]).sum();
            let share = (bands[n] / all.max(1e-30)).sqrt();
            let part = if track.role == Role::LeadVocal { 0.5 } else { 0.8 };
            let mut more = part * share * missing[n].clamp(-8.0, 8.0);
            let covers = !is_vocal(track.role) && !matches!(track.role, Role::Speech | Role::Bass);
            if covers && (1_600.0..3_600.0).contains(&CENTRES[n]) && lead[n] > 0.0 {
                more -= (db(bands[n] / lead[n]) + 7.0).clamp(0.0, 5.0) * 0.7;
            }
            let value = &mut bias[track.track][n];
            *value = (*value + more).clamp(-7.0, 7.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, TakeWriter};
    use std::f64::consts::TAU;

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

    #[test]
    fn a_small_band_gets_a_mix_with_its_singer_in_front() {
        const RATE: u32 = 24_000;
        let root = std::env::temp_dir().join(format!("openfader-mix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        let names = ["Vox 1", "Vox 2", "Bass", "Keys", "Ch 5", "Spare"].map(String::from);
        let layout = ChannelLayout::new(6).unwrap();
        let mut take =
            TakeWriter::create_with_layout_name_and_channels(
                root.join("take"),
                RATE,
                480_000,
                layout,
                None,
                Some(&names),
            )
            .unwrap();
        let mut state = 5u32;
        let mut block = Vec::new();
        for n in 0..RATE as usize * 14 {
            let t = n as f64 / f64::from(RATE);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (f64::from(state) / f64::from(u32::MAX) - 0.5) * 0.0004;
            let chord = |notes: &[f64], tones: i32| -> f64 {
                let all = notes.iter().map(|hz| {
                    let tone = |k: i32| (TAU * hz * f64::from(k) * t).sin() / f64::from(k);
                    (1..=tones).map(tone).sum::<f64>()
                });
                all.sum()
            };
            let step = n / 12_000 % 4;
            let note = [277.0, 311.0, 349.0, 415.0][step];
            let sings = if n / 48_000 % 3 == 2 { 0.0 } else { 1.0 };
            let beat = (TAU * t).sin().powi(2);
            let one = chord(&[note], 12) * 0.03 * beat * sings + noise;
            let two = chord(&[note * 1.26], 12) * 0.01 * beat * sings + noise;
            let bass = chord(&[[52.0, 61.0, 68.0, 47.0][step]], 4) * 0.05;
            let keys = chord(&[131.0, 165.0, 196.0], 8) * (0.03 + 0.015 * (TAU * 0.4 * t).sin());
            let sum = (one + two) * 0.5 + bass * 0.6 + keys * 0.7;
            let samples = [one, two, bass, keys, sum, 0.0];
            block.extend(samples.map(|s| (s * 8_388_607.0) as i32));
            if block.len() >= 96_000 {
                take.append_interleaved(&block).unwrap();
                block.clear();
            }
        }
        take.append_interleaved(&block).unwrap();
        take.finish().unwrap();
        let mut request = MixRequest {
            take_id: "take".into(),
            ..MixRequest::default()
        };
        let plan = make_mix(&root, &request, || true).unwrap();
        let roles: Vec<Role> = plan.tracks.iter().map(|t| t.role).collect();
        assert_eq!(roles[0], Role::LeadVocal);
        assert_eq!(roles[1], Role::BackingVocal);
        assert_eq!(roles[4], Role::MainMix);
        assert_eq!(plan.tracks[5].skipped, Some(Skipped::Silent));
        assert!(!plan.tracks[0].sure && plan.tracks[2].sure);
        for track in plan.tracks.iter().filter(|t| t.skipped.is_none()) {
            assert!(matches!(track.filters[0], Filter::LowCut { .. }));
            assert!(track.filters.len() <= 5 && track.comp.is_some());
        }
        assert!(plan.tracks[0].gate.is_some() && plan.tracks[3].gate.is_none());
        let again = serde_json::to_value(&plan).unwrap();
        assert_eq!(serde_json::from_value::<MixPlan>(again).unwrap(), plan);

        request.skip.insert(3);
        request.roles.insert(1, Role::LeadVocal);
        let plan = make_mix(&root, &request, || true).unwrap();
        assert_eq!(plan.tracks[3].skipped, Some(Skipped::Left));
        assert!(plan.tracks[1].role == Role::LeadVocal && plan.tracks[1].sure);
        assert_eq!(plan.tracks[0].role, Role::BackingVocal);
        assert!(make_mix(&root, &request, || false).is_err());
        request.skip.insert(9);
        assert!(make_mix(&root, &request, || true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
