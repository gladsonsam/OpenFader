//! Makes a mix of a finished take with nothing but what a mixer has: low cut,
//! equaliser, gate, compressor, fader, pan, a reverb and a delay. Every value
//! comes from the sound of the track and its place among the others.
mod balance;
mod dynamics;
mod role;
mod space;
mod tone;
mod voices;

use crate::{
    mix_player::{Limited, Meter, MixPlayer, Strip, COMP_MS},
    take_check::{
        db, listen_to, read_place, stopped, tenth, Bins, Fft, Listened,
    },
    take_eq::{Filter, Section},
};
use balance::balance;
use role::pairs;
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
use space::{place_in_room, settle_sends};
use tone::{audible, bands, lean, make_room, power, Bands, Limits, BANDS, Songs};
use voices::Voices;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skipped {
    Silent,
    /// Left alone on request, or never part of a mix, such as a click.
    Left,
    MainMix,
}
/// A reason not to bring a mic up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Low {
    /// Hardly anything but the others is heard in it.
    HardlyUsed,
    /// Somebody sang into it, but the recorded mix left it out.
    LeftOut,
    /// Static or another noise.
    Noise,
}
/// Who leads in a part of the take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Led {
    pub track: usize,
    pub start_frame: u64,
    pub end_frame: u64,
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
    /// Why it stays low in the mix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<Low>,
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
    /// Who leads when, to within half a minute or so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leads: Vec<Led>,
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
const PLACES: usize = 16;
/// Spectra that are not measured at the start of a place, about 1.4 seconds:
/// filters and effects settle.
const SETTLE: usize = 4;
/// Blocks of loudness, as long as those of the standard.
const BLOCK_SECONDS: f64 = 0.4;
/// The loudness of the comparison when peaks allow it, in LUFS.
const LOUDNESS: f64 = -18.0;
/// Where the loudest measured peak goes at most.
const PEAK_DB: f64 = -3.0;

/// What a track of a kind gets, before it was listened to.
struct Habit {
    /// Where the low cut can be.
    low_cut: (f64, f64),
    limits: Limits,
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
        low_cut: (110.0, 200.0),
        limits: limits(7.0, 4.0, 4.0),
        reverb: Some(-14.5),
        delay: Some(-22.0),
    };
    match role {
        Role::LeadVocal => voice,
        Role::BackingVocal => Habit {
            low_cut: (120.0, 200.0),
            reverb: Some(-11.0),
            delay: None,
            ..voice
        },
        Role::Speech => Habit {
            low_cut: (90.0, 150.0),
            reverb: None,
            delay: None,
            ..voice
        },
        Role::Drums => Habit {
            low_cut: (28.0, 40.0),
            limits: limits(7.0, 4.0, 5.0),
            reverb: Some(-20.0),
            delay: None,
        },
        Role::Kick => Habit {
            low_cut: (25.0, 35.0),
            limits: limits(8.0, 4.0, 5.0),
            reverb: None,
            delay: None,
        },
        Role::Snare => Habit {
            low_cut: (80.0, 130.0),
            limits: limits(7.0, 4.0, 5.0),
            reverb: Some(-17.0),
            delay: None,
        },
        Role::Cymbals => Habit {
            low_cut: (200.0, 350.0),
            limits: limits(6.0, 3.0, 3.0),
            reverb: Some(-20.0),
            delay: None,
        },
        Role::Bass => Habit {
            low_cut: (28.0, 38.0),
            limits: limits(6.0, 7.0, 4.0),
            reverb: None,
            delay: None,
        },
        Role::AcousticGuitar => Habit {
            low_cut: (80.0, 130.0),
            limits: limits(7.0, 3.0, 3.0),
            reverb: Some(-17.0),
            delay: None,
        },
        Role::ElectricGuitar => Habit {
            low_cut: (80.0, 120.0),
            limits: limits(6.0, 4.0, 4.0),
            reverb: Some(-13.0),
            delay: Some(-22.0),
        },
        Role::Keys => Habit {
            low_cut: (30.0, 60.0),
            limits: limits(6.0, 4.0, 6.0),
            reverb: Some(-17.0),
            delay: None,
        },
        Role::Other | Role::MainMix => Habit {
            low_cut: (30.0, 80.0),
            limits: limits(5.0, 3.0, 4.0),
            reverb: Some(-18.0),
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
    /// The level, [`dynamics::STEPS`] times a second.
    trace: Vec<f32>,
    /// The level of the sharp sounds of a voice, where that was asked for.
    hiss: Option<Levels>,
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
                trace: Vec::new(),
                hiss: None,
            };
            let step = (f64::from(rate) / dynamics::STEPS).round() as usize;
            let mut ears: Vec<Ears> = tracks.iter().map(|_| new()).collect();
            for (ears, track) in ears.iter_mut().zip(&tracks) {
                if ms < COMP_MS && (is_vocal(track.role) || track.role == Role::Speech) {
                    let low = Section::new(Filter::LowCut { hz: 5_000.0 }, rate)?;
                    let band = [low, Section::high_cut(10_000.0, rate)?];
                    ears.hiss = Some((band, Meter::new(10.0, f64::from(rate)), Levels::new()));
                }
            }
            let mut work = Vec::new();
            while let Some(mut audio) = place.next()? {
                let settled = place.settles == 0;
                for ((strip, ears), track) in strips.iter_mut().zip(&mut ears).zip(&tracks) {
                    let samples = &mut audio[track.track];
                    for (n, sample) in samples.iter_mut().enumerate() {
                        let y = strip.next(f64::from(*sample));
                        *sample = y as f32;
                        ears.meter.hear(y);
                        if let Some(([low, high], meter, _)) = &mut ears.hiss {
                            meter.hear(high.next(low.next(y)));
                        }
                        if settled && n % step == 0 {
                            let level = ears.meter.db();
                            ears.levels.add(level);
                            ears.trace.push(level as f32);
                            if let Some((_, meter, levels)) = &mut ears.hiss {
                                levels.add(meter.db());
                            }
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
                    trace: e.trace,
                    hiss: e.hiss.map(|h| h.2),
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
    trace: Vec<f32>,
    hiss: Option<([Section; 2], Meter, Levels)>,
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
    /// Reverb and delay alone.
    effects: Vec<f64>,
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
    let (mut tracks, voices) = studio.name_tracks(request)?;
    let best = studio.find_places(&tracks, &voices);
    let (reverb, delay) = studio.effects(&tracks)?;
    let mut plan = MixPlan {
        version: 1,
        reverb,
        delay,
        lift_db: 0.0,
        before_db: 0.0,
        place_frame: take.starts[best],
        tracks: Vec::new(),
        leads: voices.led(&take.starts, take.manifest.frames),
    };
    if tracks.iter().all(|t| t.skipped.is_some()) {
        plan.tracks = tracks;
        return Ok(plan);
    }
    let raw = studio.clean(&mut tracks)?;
    studio.close(&mut tracks, &raw);
    let mut bias = vec![[0.0; BANDS]; channels];
    let mut room = bias.clone();
    let mut heard = vec![[1.0; BANDS]; channels];
    plan.tracks = tracks;
    let seconds = take.fft.size as f64 / f64::from(take.manifest.sample_rate);
    let measured = (&studio.places[..], seconds, take.manifest.sample_rate);
    let songs = Songs::new(&plan.tracks, &raw, &voices, (&studio.places, seconds));
    for round in 0..3 {
        studio.equalise(&mut plan.tracks, &raw, &room, &bias, &heard, &songs);
        studio.press(&mut plan.tracks, &songs)?;
        let parts = studio.parts(&plan.tracks, COMP_MS)?;
        balance(&mut plan.tracks, &parts, &voices, measured);
        for (one, other) in pairs(&plan.tracks, &take.manifest.channel_names) {
            let both = (plan.tracks[one].level_db + plan.tracks[other].level_db) / 2.0;
            plan.tracks[one].level_db = half(both);
            plan.tracks[other].level_db = half(both);
        }
        place_in_room(&mut plan.tracks, &parts, &take.manifest.channel_names);
        let whole = studio.whole(&plan)?;
        settle_sends(&mut plan, &whole);
        if round < 2 {
            audible(&plan.tracks, &parts, &mut heard);
            make_room(&plan.tracks, &parts, &songs, &mut room);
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
    /// Chooses the places to listen to closely and returns the best of all.
    fn find_places(&mut self, tracks: &[TrackMix], voices: &Voices) -> usize {
        let music = self.music(tracks);
        let lead = tracks
            .iter()
            .find(|t| t.role == Role::LeadVocal && t.skipped.is_none());
        let score = |place: usize| {
            let lead = voices.leads[place].or(lead.map(|t| t.track));
            music[place] + 2.0 * lead.map_or(0.0, |t| (voices.sings_in(t, place) * 2.0).min(1.0))
        };
        let mut order: Vec<usize> = (0..self.take.starts.len()).collect();
        order.sort_by(|a, b| score(*b).total_cmp(&score(*a)));
        let best = order[0];
        // Each lead is heard for as long as it leads.
        let led = |of: &[usize], lead: usize| {
            of.iter().filter(|p| voices.leads[**p] == Some(lead)).count()
        };
        let mut chosen: Vec<usize> = Vec::new();
        for place in &order {
            let full = voices.leads[*place].is_some_and(|lead| {
                let part = led(&order, lead) * PLACES;
                led(&chosen, lead) >= part.div_ceil(order.len()).max(3)
            });
            if chosen.len() < PLACES && !full {
                chosen.push(*place);
            }
        }
        for place in order {
            if chosen.len() < PLACES && !chosen.contains(&place) {
                chosen.push(place);
            }
        }
        let mut order = chosen;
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
            let mut effects = Loudness::new(rate);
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
                            effects.hear(player.effects().map(|v| f64::from(v) * back), settled);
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
            Ok((mix, before, effects.blocks, tone, peaks))
        })?;
        let mut whole = Whole {
            mix: Vec::new(),
            before: Vec::new(),
            effects: Vec::new(),
            tone: [0.0; BANDS],
            peak: 0.0,
            before_peak: 0.0,
        };
        for (mix, before, effects, tone, [peak, before_peak]) in found {
            whole.mix.extend(mix);
            whole.effects.extend(effects);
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

fn joined(parts: &[Part]) -> Levels {
    let mut all = Levels::new();
    for part in parts {
        all.join(&part.levels);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, TakeWriter};
    use std::f64::consts::TAU;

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
        // The mix that was recorded with them tells who leads.
        assert!(plan.tracks[0].sure && plan.tracks[2].sure);
        assert!(plan.leads.iter().all(|l| l.track == 0) && !plan.leads.is_empty());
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
