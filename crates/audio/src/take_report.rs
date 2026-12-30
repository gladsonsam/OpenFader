//! Goes through a whole finished take and says how each track did: how loud it
//! was, where it was too loud or cut out, and where it was lost in the mix that
//! was recorded with it. The result is kept beside the take.
use crate::{
    invalid, read_manifest,
    take_check::{check_take, db, ear, read_place, tenth, Fft, Finding},
    TakeManifest,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

const FILE: &str = "report.json";
/// Raised when the numbers change their meaning, so that they are made again.
const VERSION: u32 = 1;
const MOST_BYTES: u64 = 16 * 1024 * 1024;

/// Levels are kept for each tenth of a second.
const TENTHS: usize = 10;
/// How many spectra one look at the mix takes, about 20 seconds.
const LOOK: usize = 240;
/// And how many make up about one second of it.
const PART: usize = 12;
/// The spectra are kept at about this many frequencies.
const TONES: usize = 120;
/// Between these a voice or instrument is told from the others.
const BANDS: [f64; 11] = [
    70.0, 140.0, 250.0, 400.0, 630.0, 1_000.0, 1_600.0, 2_500.0, 4_000.0, 6_300.0, 9_400.0,
];
/// This far under the rest in every band, the ear loses it.
const BURIED_DB: f32 = -16.0;
/// No more places than this are kept of one thing.
const MOST_PLACES: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Stretch {
    pub start_frame: u64,
    pub end_frame: u64,
}

/// Something that happened now and then: how often, and where.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Times {
    pub count: usize,
    pub frames: Vec<u64>,
}
impl Times {
    fn add(&mut self, frame: u64) {
        self.count += 1;
        if self.frames.len() < MOST_PLACES {
            self.frames.push(frame);
        }
    }
}

/// Where a track sounded and could hardly be heard in the recorded mix.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Buried {
    pub seconds: f64,
    /// Of this long that it sounded during the songs.
    pub of_seconds: f64,
    /// The longest places, in the order of the take.
    pub places: Vec<Stretch>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TrackReport {
    pub track: usize,
    pub silent: bool,
    pub peak_db: Option<f64>,
    /// The level in the loud phrases, and in the middle of all.
    pub loud_db: Option<f64>,
    pub typical_db: Option<f64>,
    /// From the quiet to the loud phrases.
    pub varies_db: Option<f64>,
    pub active: Vec<Stretch>,
    /// Steady noise that is left when nothing is played. Null when the track
    /// never comes to rest, as nobody can tell then.
    pub noise_db: Option<f64>,
    pub clipped: Times,
    /// The sound was gone at once and came back at once.
    pub cut_out: Times,
    /// Null for a track of the mix and for a take without one.
    pub buried: Option<Buried>,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TakeReport {
    pub version: u32,
    pub frames: u64,
    pub sample_rate: u32,
    /// Where the band plays for longer.
    pub songs: Vec<Stretch>,
    /// The tracks that are a mix of the others, and the one the others are
    /// measured in, with one or two sides.
    pub mixes: Vec<usize>,
    pub main_mix: Vec<usize>,
    pub tracks: Vec<TrackReport>,
}

type Tone = (f32, f32);
fn power((re, im): Tone) -> f64 {
    f64::from(re) * f64::from(re) + f64::from(im) * f64::from(im)
}

/// The spectra of a take at a few frequencies.
struct Tones {
    fft: Fft,
    /// The bin, its band, and what it counts for the ear.
    bins: Vec<(usize, usize, f64)>,
}
impl Tones {
    fn new(rate: u32) -> Self {
        let size = (rate as usize / 24).next_power_of_two();
        let step = f64::from(rate) / size as f64;
        let (low, high) = (BANDS[0], BANDS[10].min(f64::from(rate) * 0.45));
        let mut at: Vec<usize> = (0..TONES)
            .map(|n| low * (high / low).powf(n as f64 / (TONES - 1) as f64))
            .map(|hz| (hz / step).round() as usize)
            .collect();
        at.dedup();
        let bins = at
            .iter()
            .map(|bin| {
                let hz = *bin as f64 * step;
                let band = BANDS[1..10].iter().filter(|edge| hz >= **edge).count();
                (*bin, band, ear(hz))
            })
            .collect();
        Self {
            fft: Fft::new(size),
            bins,
        }
    }
    fn of(&self, samples: &[f32], work: &mut Vec<(f64, f64)>, out: &mut Vec<Tone>) {
        self.fft.transform(samples, work);
        let scale = (2.0 / 0.375_f64).sqrt() / self.fft.size as f64;
        out.extend(self.bins.iter().map(|(bin, ..)| {
            let (re, im) = work[*bin];
            ((re * scale) as f32, (im * scale) as f32)
        }));
    }
}

/// How the spectra of tracks go together, for each frequency.
struct Together {
    tracks: usize,
    /// By frequency, then track and track.
    sums: Vec<(f64, f64)>,
}
impl Together {
    /// `heard` has the spectra of each track, one after the other. Only one of
    /// `every` few frequencies is used.
    fn new(heard: &[&[Tone]], tones: usize, every: usize) -> Self {
        let tracks = heard.len();
        let mut sums = vec![(0.0, 0.0); tones.div_ceil(every) * tracks * tracks];
        for (tone, sums) in sums.chunks_exact_mut(tracks * tracks).enumerate() {
            let tone = tone * every;
            for a in 0..tracks {
                for b in a..tracks {
                    let (mut re, mut im) = (0.0, 0.0);
                    let of = |track: usize| heard[track][tone..].iter().step_by(tones);
                    for (x, y) in of(a).zip(of(b)) {
                        re += f64::from(x.0 * y.0 + x.1 * y.1);
                        im += f64::from(x.0 * y.1 - x.1 * y.0);
                    }
                    sums[a * tracks + b] = (re, im);
                    sums[b * tracks + a] = (re, -im);
                }
            }
        }
        Self { tracks, sums }
    }
    fn at(&self, tone: usize, a: usize, b: usize) -> (f64, f64) {
        self.sums[(tone * self.tracks + a) * self.tracks + b]
    }
    fn tones(&self) -> usize {
        self.sums.len() / (self.tracks * self.tracks).max(1)
    }
    fn power(&self, track: usize) -> f64 {
        (0..self.tones()).map(|t| self.at(t, track, track).0).sum()
    }
    /// How each of `from` has to be turned up or down, at one frequency, for
    /// their sum to be `to`. Nothing where one of them has no sound.
    fn gains(&self, tone: usize, from: &[usize], to: usize) -> Vec<(f64, f64)> {
        let n = from.len();
        let size: Vec<f64> = from
            .iter()
            .map(|a| self.at(tone, *a, *a).0.max(1e-24).sqrt())
            .collect();
        // Cholesky, with each track brought to the same size first.
        let mut low = vec![(0.0, 0.0); n * n];
        for i in 0..n {
            for j in 0..=i {
                let (mut re, mut im) = self.at(tone, from[i], from[j]);
                re /= size[i] * size[j];
                im /= size[i] * size[j];
                if i == j {
                    re += 1e-3;
                }
                for k in 0..j {
                    let ((a, b), (c, d)) = (low[i * n + k], low[j * n + k]);
                    re -= a * c + b * d;
                    im -= b * c - a * d;
                }
                low[i * n + j] = if i == j {
                    (re.max(1e-9).sqrt(), 0.0)
                } else {
                    let by: (f64, f64) = low[j * n + j];
                    (re / by.0, im / by.0)
                };
            }
        }
        let mut out: Vec<(f64, f64)> = Vec::with_capacity(n);
        for i in 0..n {
            let (mut re, mut im) = self.at(tone, from[i], to);
            re /= size[i];
            im /= size[i];
            for (k, (c, d)) in out.iter().enumerate() {
                let (a, b) = low[i * n + k];
                re -= a * c - b * d;
                im -= a * d + b * c;
            }
            let by = low[i * n + i].0;
            out.push((re / by, im / by));
        }
        for i in (0..n).rev() {
            let (mut re, mut im) = out[i];
            for k in i + 1..n {
                // The other half is mirrored.
                let ((a, b), (c, d)) = (low[k * n + i], out[k]);
                re -= a * c + b * d;
                im -= a * d - b * c;
            }
            let by = low[i * n + i].0;
            out[i] = (re / by, im / by);
        }
        for (gain, size) in out.iter_mut().zip(size) {
            *gain = (gain.0 / size, gain.1 / size);
        }
        out
    }
}

/// The places of a take that show whether a track is a mix.
const MIX_PLACES: u64 = 24;
/// A track is a mix when the others make up this much of it.
const MIX_MADE_UP: f64 = 0.9;

/// The tracks that are nothing but the others together. Names do not tell: they
/// can be anything, and a microphone hears the others too, but never exactly.
fn mixes(looks: &[Together], tracks: &[usize]) -> Vec<usize> {
    let mut left = tracks.to_vec();
    let mut found = Vec::new();
    let total = |track: usize| looks.iter().map(|l| l.power(track)).sum::<f64>();
    // How much of `b` goes along with `a`.
    let along = |a: usize, b: usize| {
        let mut sum = 0.0;
        for look in looks {
            for tone in 0..look.tones() {
                let (re, im) = look.at(tone, a, b);
                sum += (re * re + im * im) / look.at(tone, a, a).0.max(1e-24);
            }
        }
        sum / total(b).max(1e-24)
    };
    while left.len() > 3 {
        let Some((track, _)) = left
            .iter()
            .map(|b| {
                let others = left.iter().filter(|a| *a != b);
                (*b, others.map(|a| along(*a, *b)).sum::<f64>())
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            break;
        };
        // The other side of a mix is no part of it.
        let twins: Vec<usize> = left
            .iter()
            .copied()
            .filter(|a| *a != track && along(*a, track) > 0.9)
            .collect();
        let from: Vec<usize> = left
            .iter()
            .copied()
            .filter(|a| *a != track && !twins.contains(a))
            .collect();
        let mut parts = vec![0.0; from.len()];
        let mut made_up = 0.0;
        for look in looks {
            for tone in 0..look.tones() {
                let gains = look.gains(tone, &from, track);
                for (n, (re, im)) in gains.iter().enumerate() {
                    let (a, b) = look.at(tone, from[n], track);
                    made_up += re * a + im * b;
                    parts[n] += (re * re + im * im) * look.at(tone, from[n], from[n]).0;
                }
            }
        }
        let whole = total(track).max(1e-24);
        let several = parts.iter().filter(|part| **part > whole * 0.03).count() >= 3;
        if made_up < whole * MIX_MADE_UP || !several {
            break;
        }
        left.retain(|a| *a != track && !twins.contains(a));
        found.push(track);
        found.extend(twins);
    }
    found.sort_unstable();
    found
}

/// The one mix that the others are measured in: two tracks beside each other,
/// or one. Of several nobody knows which one was heard, unless a name says so.
fn main_mix(found: &[usize], names: &[String]) -> Vec<usize> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for track in found {
        match groups.last_mut() {
            Some(group) if group.len() == 1 && group[0] + 1 == *track => group.push(*track),
            _ => groups.push(vec![*track]),
        }
    }
    let named = |group: &Vec<usize>| {
        let name = names.get(group[0]).map(|name| name.to_lowercase());
        name.is_some_and(|name| {
            let mut words = name.split(|c: char| !c.is_alphanumeric());
            words.any(|word| matches!(word, "main" | "master" | "lr" | "foh" | "stereo"))
        })
    };
    if groups.len() > 1 {
        groups.retain(named);
    }
    if groups.len() == 1 {
        groups.remove(0)
    } else {
        Vec::new()
    }
}

/// How much the level of single tones moves, for each step of loudness.
#[derive(Default)]
struct Rest {
    frames: usize,
    level: f64,
    tones: Vec<(f64, f64)>,
}

/// What is heard of one track on the way through the take.
struct Heard {
    peak: f32,
    flat: u32,
    clipped: Times,
    last_clipped: Option<u64>,
    /// The power of each tenth of a second.
    levels: Vec<f32>,
    sum: f64,
    cuts: Cuts,
    rests: BTreeMap<i32, Rest>,
    /// The spectra of the look that is being made.
    look: Vec<Tone>,
    /// How far it stands out of the mix in its best band, by part.
    stands_out: Vec<f32>,
}

/// Finds where the sound is gone from one moment to the next and comes back the
/// same way. A room always rings on, and so does a string.
#[derive(Default)]
struct Cuts {
    peak: f32,
    /// The two steps before, the older one first.
    before: [f32; 2],
    gone: Option<u64>,
    back: u8,
    times: Times,
}
impl Cuts {
    const SOUND: f32 = 0.003;
    const NOTHING: f32 = 0.000_04;
    /// One step of five thousandths of a second ends at `frame`.
    fn step(&mut self, frame: u64, step: u64) {
        let peak = std::mem::take(&mut self.peak);
        if let Some(gone) = self.gone {
            if self.back > 0 || peak > Self::NOTHING {
                self.back += 1;
                if peak >= Self::SOUND {
                    let steps = (frame - gone) / step;
                    if (4..=1_000).contains(&steps) {
                        self.times.add(gone);
                    }
                    self.gone = None;
                } else if self.back > 3 {
                    self.gone = None;
                }
            }
        } else if peak < Self::NOTHING && self.before[0] >= Self::SOUND {
            self.gone = Some(frame);
            self.back = 0;
        }
        self.before = [self.before[1], peak];
    }
}

impl Heard {
    fn new() -> Self {
        Self {
            peak: 0.0,
            flat: 0,
            clipped: Times::default(),
            last_clipped: None,
            levels: Vec::new(),
            sum: 0.0,
            cuts: Cuts::default(),
            rests: BTreeMap::new(),
            look: Vec::new(),
            stands_out: Vec::new(),
        }
    }
    fn listen(&mut self, samples: &[f32], start: u64, rate: u64, tones: &Tones, work: &mut Work) {
        let (tenth, step) = (rate / TENTHS as u64, (rate / 200).max(1));
        for (frame, sample) in (start..).zip(samples) {
            let value = sample.abs();
            self.peak = self.peak.max(value);
            self.cuts.peak = self.cuts.peak.max(value);
            self.flat = if value >= 0.9999 { self.flat + 1 } else { 0 };
            if self.flat == 3 {
                if self.last_clipped.is_none_or(|last| frame > last + rate) {
                    self.clipped.add(frame);
                }
                self.last_clipped = Some(frame);
            }
            self.sum += f64::from(value) * f64::from(value);
            if (frame + 1) % step == 0 {
                self.cuts.step(frame, step);
            }
            if (frame + 1) % tenth == 0 {
                self.levels.push((self.sum / tenth as f64) as f32);
                self.sum = 0.0;
            }
        }
        // Every other spectrum is enough.
        for samples in samples.chunks_exact(2 * tones.fft.size) {
            let from = self.look.len();
            let samples = &samples[..tones.fft.size];
            tones.of(samples, work, &mut self.look);
            let sum: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
            let level = db(sum / samples.len() as f64);
            note_rest(&mut self.rests, level, &self.look[from..]);
        }
    }
}
fn note_rest(rests: &mut BTreeMap<i32, Rest>, level: f64, tones: &[Tone]) {
    let rest = rests.entry((level / 3.0).floor() as i32).or_default();
    rest.frames += 1;
    rest.level += level;
    rest.tones.resize(tones.len(), (0.0, 0.0));
    for (sum, tone) in rest.tones.iter_mut().zip(tones) {
        let level = db(power(*tone));
        sum.0 += level;
        sum.1 += level * level;
    }
}
type Work = Vec<(f64, f64)>;

/// Turns the spectra of one look into how far each track stands out.
fn look_at_mix(heard: &mut [Heard], from: &[usize], mix: &[usize], tones: &Tones) {
    let count = tones.bins.len();
    let frames = heard.first().map_or(0, |h| h.look.len() / count);
    let parts = frames.div_ceil(PART);
    let mut out = vec![Vec::with_capacity(parts); heard.len()];
    if !mix.is_empty() && !from.is_empty() && frames >= (from.len() * 3).max(4 * PART) {
        let used: Vec<usize> = from.iter().chain(mix).copied().collect();
        let spectra: Vec<&[Tone]> = used.iter().map(|t| heard[*t].look.as_slice()).collect();
        let together = Together::new(&spectra, count, 1);
        let inputs: Vec<usize> = (0..from.len()).collect();
        // How strongly each track is in the mix, both sides together.
        let gains: Vec<Vec<f64>> = (0..count)
            .map(|tone| {
                let mut sum = vec![0.0; from.len()];
                for side in from.len()..used.len() {
                    let gains = together.gains(tone, &inputs, side);
                    for (sum, (re, im)) in sum.iter_mut().zip(gains) {
                        *sum += re * re + im * im;
                    }
                }
                sum
            })
            .collect();
        for part in 0..parts {
            let frames = part * PART..((part + 1) * PART).min(frames);
            let mut whole = [0.0; 10];
            let mut own = vec![[0.0; 10]; from.len()];
            for frame in frames {
                for (tone, (_, band, ear)) in tones.bins.iter().enumerate() {
                    let at = frame * count + tone;
                    for side in &spectra[from.len()..] {
                        whole[*band] += ear * power(side[at]);
                    }
                    for (input, own) in own.iter_mut().enumerate() {
                        own[*band] += ear * gains[tone][input] * power(spectra[input][at]);
                    }
                }
            }
            for (own, track) in own.iter().zip(from) {
                let bands = own.iter().zip(&whole).filter(|(_, whole)| **whole > 0.0);
                out[*track].push(
                    bands
                        .map(|(own, whole)| db(own / whole) as f32)
                        .fold(f32::NEG_INFINITY, f32::max),
                );
            }
        }
    }
    for (heard, mut out) in heard.iter_mut().zip(out) {
        // Not looked at, so nothing is said about it.
        out.resize(parts, f32::INFINITY);
        heard.stands_out.extend(out);
        heard.look.clear();
    }
}

fn portion(sorted: &[f64], part: f64) -> Option<f64> {
    let at = (sorted.len().checked_sub(1)? as f64 * part).round() as usize;
    Some(sorted[at])
}

/// Joins what is no more than `gap` apart and leaves out what is short.
fn runs(on: impl Iterator<Item = bool>, gap: usize, least: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, on) in on.enumerate() {
        if !on {
            continue;
        }
        match out.last_mut() {
            Some(run) if at - run.1 <= gap => run.1 = at + 1,
            _ => out.push((at, at + 1)),
        }
    }
    out.retain(|run| run.1 - run.0 >= least);
    out
}

/// Where the band plays, in seconds. Short lulls belong to a song, and a few
/// notes between two songs are none.
fn songs(seconds: &[f64]) -> Vec<(usize, usize)> {
    let smooth: Vec<f64> = (0..seconds.len())
        .map(|at| {
            let around = &seconds[at.saturating_sub(2)..(at + 3).min(seconds.len())];
            db(around.iter().sum::<f64>() / around.len() as f64)
        })
        .collect();
    let mut sorted = smooth.clone();
    sorted.sort_by(f64::total_cmp);
    let Some(loud) = portion(&sorted, 0.9).filter(|loud| *loud > -70.0) else {
        return Vec::new();
    };
    let long = runs(smooth.iter().map(|level| *level > loud - 10.0), 8, 45);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for run in long {
        match out.last_mut() {
            Some(last) if run.0 - last.1 < 20 => last.1 = run.1,
            _ => out.push(run),
        }
    }
    out.retain(|run| run.1 - run.0 >= 75);
    out
}

/// The level of steady noise, if the track ever comes to rest. In noise every
/// tone moves in the same way, by 5.6 dB. What is held moves less and what is
/// played moves more.
fn noise(rests: &BTreeMap<i32, Rest>) -> Option<f64> {
    let (mut frames, mut level) = (0, 0.0);
    let (mut like_noise, mut all) = (0, 0);
    for rest in rests.values() {
        let n = rest.frames as f64;
        frames += rest.frames;
        level += rest.level;
        // Too few to see how they move.
        if rest.frames >= 20 {
            all += rest.tones.len();
            like_noise += rest
                .tones
                .iter()
                .map(|(sum, squares)| (squares / n - (sum / n).powi(2)).max(0.0).sqrt())
                .filter(|moves| (3.8..7.4).contains(moves))
                .count();
        }
        if frames >= 40 && all > 0 {
            break;
        }
    }
    (all > 0 && like_noise * 10 >= all * 9).then(|| tenth(level / frames as f64))
}

fn judge(
    track: usize,
    heard: &Heard,
    songs: &[(usize, usize)],
    in_mix: bool,
    part_seconds: f64,
    manifest: &TakeManifest,
) -> TrackReport {
    let rate = f64::from(manifest.sample_rate);
    let stretch = |from: f64, to: f64| Stretch {
        start_frame: ((from * rate) as u64).min(manifest.frames),
        end_frame: ((to * rate) as u64).min(manifest.frames),
    };
    let peak_db = db(f64::from(heard.peak).powi(2));
    let mut out = TrackReport {
        track,
        silent: peak_db < -60.0,
        peak_db: (heard.peak > 0.0).then(|| tenth(peak_db)),
        loud_db: None,
        typical_db: None,
        varies_db: None,
        active: Vec::new(),
        noise_db: None,
        clipped: heard.clipped.clone(),
        cut_out: heard.cuts.times.clone(),
        buried: None,
        findings: Vec::new(),
    };
    if out.silent {
        return out;
    }
    let levels: Vec<f64> = heard
        .levels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|four| db(four.iter().map(|p| f64::from(*p)).sum::<f64>() / 4.0))
        .collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f64::total_cmp);
    let Some(loud) = portion(&sorted, 0.95) else {
        return out;
    };
    let sounding = &sorted[sorted.partition_point(|level| *level < loud - 15.0)..];
    out.loud_db = Some(tenth(loud));
    out.typical_db = portion(sounding, 0.5).map(tenth);
    out.varies_db = portion(sounding, 0.9)
        .zip(portion(sounding, 0.1))
        .map(|(high, low)| tenth(high - low));
    out.active = runs(levels.iter().map(|level| *level >= loud - 15.0), 8, 3)
        .iter()
        .map(|run| stretch(run.0 as f64 * 0.4, run.1 as f64 * 0.4))
        .collect();
    out.noise_db = noise(&heard.rests);
    if in_mix {
        let level_at = |part: usize| {
            let from = (part as f64 * part_seconds * TENTHS as f64) as usize;
            let to = ((part + 1) as f64 * part_seconds * TENTHS as f64) as usize;
            let levels = heard.levels.get(from..to.min(heard.levels.len()));
            let levels = levels.unwrap_or_default();
            db(levels.iter().map(|p| f64::from(*p)).sum::<f64>() / levels.len().max(1) as f64)
        };
        // It may be off on purpose between the songs.
        let sounds: Vec<bool> = (0..heard.stands_out.len())
            .map(|part| {
                let second = (part as f64 * part_seconds) as usize;
                songs.iter().any(|song| (song.0..song.1).contains(&second))
                    && level_at(part) >= loud - 10.0
            })
            .collect();
        let lost = |part: usize| sounds[part] && heard.stands_out[part] < BURIED_DB;
        let mut places = runs((0..sounds.len()).map(lost), 4, 8);
        let seconds = |run: &(usize, usize)| {
            (run.0..run.1).filter(|part| lost(*part)).count() as f64 * part_seconds
        };
        let total: f64 = places.iter().map(seconds).sum();
        places.sort_by(|a, b| seconds(b).total_cmp(&seconds(a)));
        places.truncate(MOST_PLACES);
        places.sort_unstable();
        out.buried = Some(Buried {
            seconds: total.round() + 0.0,
            of_seconds: (sounds.iter().filter(|on| **on).count() as f64 * part_seconds).round(),
            places: places
                .iter()
                .map(|run| stretch(run.0 as f64 * part_seconds, run.1 as f64 * part_seconds))
                .collect(),
        });
    }
    out
}

fn stopped() -> io::Error {
    io::Error::other("The report was stopped.")
}

/// Reads all of a finished take. `go_on` is told how much is done. It can hold
/// the work up while the disk is needed for something else, or end it.
pub fn make_report(root: &Path, id: &str, go_on: impl Fn(f64) -> bool) -> io::Result<TakeReport> {
    crate::check_take_id(id)?;
    let dir = root.join(id);
    let manifest = read_manifest(&dir)?;
    if !manifest.complete || manifest.frames == 0 {
        return Err(invalid("take incomplete or empty"));
    }
    let rate = u64::from(manifest.sample_rate);
    let channels = usize::from(manifest.channels);
    let check = check_take(root, id, || go_on(0.0))?;
    let tones = Tones::new(manifest.sample_rate);
    let count = tones.bins.len();
    let sounding: Vec<usize> = check
        .channels
        .iter()
        .filter(|channel| !channel.silent)
        .map(|channel| channel.channel)
        .collect();
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 4);

    // Which of the tracks are a mix.
    let mut looks = Vec::new();
    let size = tones.fft.size as u64;
    let place = (size * 120).min(manifest.frames);
    let places = MIX_PLACES.min(manifest.frames / place);
    for n in 0..places {
        if !go_on(0.05) {
            return Err(stopped());
        }
        let start = (manifest.frames - place) * n / (places - 1).max(1);
        let mut spectra: Vec<Vec<Tone>> = vec![Vec::new(); channels];
        let mut work = Work::new();
        for from in (0..place / size).step_by(8) {
            let part = (start + from * size, (8 * size).min(place - from * size));
            for (out, samples) in spectra.iter_mut().zip(read_place(&dir, &manifest, part)?) {
                for samples in samples.chunks_exact(size as usize) {
                    tones.of(samples, &mut work, out);
                }
            }
        }
        let all: Vec<&[Tone]> = spectra.iter().map(Vec::as_slice).collect();
        looks.push(Together::new(&all, count, 3));
    }
    let found = mixes(&looks, &sounding);
    drop(looks);
    let mix = main_mix(&found, &manifest.channel_names);
    let inputs: Vec<usize> = sounding
        .iter()
        .copied()
        .filter(|track| !found.contains(track))
        .collect();

    // Then all of it, a small piece at a time.
    let mut heard: Vec<Heard> = (0..channels).map(|_| Heard::new()).collect();
    let length = 16 * size;
    let share = channels.div_ceil(workers);
    let mut start = 0;
    while start < manifest.frames {
        if !go_on(0.1 + 0.9 * start as f64 / manifest.frames as f64) {
            return Err(stopped());
        }
        let part = (start, length.min(manifest.frames - start));
        let audio = read_place(&dir, &manifest, part)?;
        std::thread::scope(|scope| {
            for (heard, audio) in heard.chunks_mut(share).zip(audio.chunks(share)) {
                let tones = &tones;
                scope.spawn(move || {
                    let mut work = Work::new();
                    for (heard, samples) in heard.iter_mut().zip(audio) {
                        heard.listen(samples, start, rate, tones, &mut work);
                    }
                });
            }
        });
        start += length;
        if heard[0].look.len() >= LOOK * count || start >= manifest.frames {
            look_at_mix(&mut heard, &inputs, &mix, &tones);
        }
    }

    let whole: Vec<&Heard> = if mix.is_empty() { &inputs } else { &mix }
        .iter()
        .map(|track| &heard[*track])
        .collect();
    let seconds: Vec<f64> = (0..heard[0].levels.len() / TENTHS)
        .map(|second| {
            let at = second * TENTHS..(second + 1) * TENTHS;
            whole
                .iter()
                .map(|heard| heard.levels[at.clone()].iter().sum::<f32>())
                .map(f64::from)
                .sum::<f64>()
                / TENTHS as f64
        })
        .collect();
    let songs = songs(&seconds);
    let part_seconds = (PART * 2 * tones.fft.size) as f64 / rate as f64;
    let mut tracks: Vec<TrackReport> = heard
        .iter()
        .enumerate()
        .map(|(track, heard)| {
            let in_mix = !mix.is_empty() && inputs.contains(&track);
            judge(track, heard, &songs, in_mix, part_seconds, &manifest)
        })
        .collect();
    for (track, check) in tracks.iter_mut().zip(check.channels) {
        track.findings = check.findings;
    }
    Ok(TakeReport {
        version: VERSION,
        frames: manifest.frames,
        sample_rate: manifest.sample_rate,
        songs: songs
            .iter()
            .map(|song| Stretch {
                start_frame: song.0 as u64 * rate,
                end_frame: song.1 as u64 * rate,
            })
            .collect(),
        mixes: found,
        main_mix: mix,
        tracks,
    })
}

/// The report that is kept beside a take, or nothing when there is none that
/// fits the audio.
pub fn read_report(root: &Path, id: &str) -> io::Result<Option<serde_json::Value>> {
    crate::check_take_id(id)?;
    let dir = root.join(id);
    crate::transfer::reject_existing_link(&dir.join(FILE))?;
    let file = match File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MOST_BYTES).read_to_end(&mut bytes)?;
    let frames = read_manifest(&dir)?.frames;
    Ok(serde_json::from_slice(&bytes)
        .ok()
        .filter(|report: &serde_json::Value| {
            report["version"] == VERSION && report["frames"] == frames
        }))
}

/// Keeps a report beside its take.
pub fn save_report(root: &Path, id: &str, report: &TakeReport) -> io::Result<()> {
    crate::check_take_id(id)?;
    let dir = root.join(id);
    let path = dir.join(FILE);
    crate::transfer::reject_existing_link(&path)?;
    let temp = dir.join(format!("{FILE}.tmp"));
    crate::transfer::reject_existing_link(&temp)?;
    let result = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(&serde_json::to_vec(report)?)?;
        file.sync_all()?;
        drop(file);
        crate::replace_file(&temp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, TakeWriter};

    const RATE: u32 = 8_000;

    /// Notes of one player, who has a scale and a rhythm of their own.
    fn player(who: usize, n: usize) -> f64 {
        let length = 2_100 + 370 * who;
        let step = (n / length * (7 + 2 * who) + who * 3) % 11;
        let hz = 150.0 * (1.0 + 0.31 * who as f64) * 2f64.powf(step as f64 / 12.0);
        let t = n as f64 / f64::from(RATE);
        let fade = (std::f64::consts::PI * (n % length) as f64 / length as f64).sin();
        (1..=5)
            .map(|k| (std::f64::consts::TAU * hz * f64::from(k) * t).sin() / f64::from(k))
            .sum::<f64>()
            * fade
            * 0.12
    }

    #[test]
    fn a_whole_take_is_told_apart() {
        let root = std::env::temp_dir().join(format!("openfader-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let layout = ChannelLayout::new(7).unwrap();
        let mut take =
            TakeWriter::create_with_layout(root.join("take"), RATE, 8_000_000, layout).unwrap();
        let mut state = 7u32;
        let second = RATE as usize;
        let mut block = Vec::new();
        for n in 0..second * 230 {
            // Two songs with half a minute between them.
            let plays = !(100 * second..130 * second).contains(&n);
            let on = if plays { 1.0 } else { 0.0 };
            let mut own: [f64; 5] = std::array::from_fn(|who| player(who, n) * on);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(state) / f64::from(u32::MAX) * 2.0 - 1.0;
            own[3] += hiss * 0.012;
            // The third is lost in the second song.
            let third = if n >= 130 * second { 0.01 } else { 0.8 };
            let mix = own[0] + own[1] * 0.8 + own[2] * third + own[3] * 0.7 + own[4] * 0.6;
            if (40 * second..40 * second + 200).contains(&n) {
                own[1] = own[1].signum();
            }
            // Gone for a fifth of a second, twice.
            if [60, 150]
                .iter()
                .any(|at| (at * second..at * second + 1_600).contains(&n))
            {
                own[0] = 0.0;
            }
            let samples = [own[0], own[1], own[2], own[3], own[4], mix, mix * 0.7];
            block.extend(samples.map(|s| (s * 8_388_607.0) as i32));
            if block.len() >= 70_000 {
                take.append_interleaved(&block).unwrap();
                block.clear();
            }
        }
        take.append_interleaved(&block).unwrap();
        take.finish().unwrap();
        let report = make_report(&root, "take", |_| true).unwrap();
        assert_eq!(
            (report.mixes.as_slice(), report.main_mix.as_slice()),
            (&[5, 6][..], &[5, 6][..])
        );
        assert_eq!(report.songs.len(), 2, "{:?}", report.songs);
        let of = |track: usize| &report.tracks[track];
        assert_eq!(of(1).clipped.count, 1);
        assert_eq!(of(0).cut_out.count, 2);
        for track in 0..5 {
            let buried = of(track).buried.as_ref().unwrap();
            let lost = buried.seconds / buried.of_seconds;
            assert!(
                if track == 2 {
                    (0.4..0.6).contains(&lost)
                } else {
                    lost == 0.0
                },
                "{track} {buried:?}"
            );
            assert!(track == 1 || of(track).clipped.count == 0);
            assert!(track == 0 || of(track).cut_out.count == 0);
        }
        let first = of(2).buried.as_ref().unwrap().places[0];
        assert!(first.start_frame / u64::from(RATE) >= 128);
        let noise = of(3).noise_db.unwrap();
        assert!((noise - -43.2).abs() < 1.0, "{noise}");

        assert!(read_report(&root, "take").unwrap().is_none());
        save_report(&root, "take", &report).unwrap();
        let kept = read_report(&root, "take").unwrap().unwrap();
        assert_eq!(kept["tracks"][1]["clipped"]["count"], 1);
        assert!(make_report(&root, "take", |_| false).is_err());
        assert!(read_report(&root, "../take").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
