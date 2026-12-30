//! Listens to a finished take and says what is wrong with a channel. Only plain
//! measurements: nothing is guessed from names, and no mixer is involved.
use crate::{
    invalid, pcm24_sample, read_manifest,
    take_eq::{Filter, Section},
    TakeManifest, HEADER_BYTES,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Places in the take that are listened to, and how long each is. A service of
/// hours has far too much audio to read all of it.
const PLACES: u64 = 48;
const PLACE_SECONDS: u64 = 5;

/// Nothing louder than this is no sound at all.
pub(crate) const SILENT_DB: f64 = -60.0;
const WEAK_DB: f64 = -30.0;
const HOT_DB: f64 = -3.0;
/// Where a loud signal should peak, with room for a louder day.
const WANTED_DB: f64 = -15.0;
/// Quieter than this next to the rest, it does not matter.
const RUMBLE_DB: f64 = -34.0;
/// This many samples in a row at full scale are a flat top.
const FLAT_TOP: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// It hit full scale in this many of the places.
    Clipping {
        places: usize,
    },
    /// Close to full scale.
    Hot {
        peak_db: f64,
        lower_db: f64,
    },
    Weak {
        peak_db: f64,
        raise_db: f64,
    },
    /// Mains hum.
    Hum {
        hz: f64,
    },
    /// One tone stands out whatever is played.
    Ring {
        hz: f64,
        stands_out_db: f64,
    },
    /// Sound below everything that is played or sung.
    Rumble {
        below_hz: f64,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub problem: Problem,
    /// What to set on the channel, where a filter helps.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    /// What makes the filtered sound as loud as before.
    pub gain_db: f64,
    /// A good place in the take to hear it.
    pub frame: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChannelCheck {
    pub channel: usize,
    /// The highest peak in dBFS, or null for digital silence.
    pub peak_db: Option<f64>,
    pub silent: bool,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TakeCheck {
    pub channels: Vec<ChannelCheck>,
    /// How much of the take was listened to.
    pub checked_seconds: f64,
    pub take_seconds: f64,
}

pub(crate) fn db(power: f64) -> f64 {
    10.0 * power.max(1e-20).log10()
}
pub(crate) fn tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// A radix-2 transform with its tables.
pub(crate) struct Fft {
    pub(crate) size: usize,
    window: Vec<f64>,
    turns: Vec<(f64, f64)>,
}
impl Fft {
    pub(crate) fn new(size: usize) -> Self {
        let at = |i: usize| TAU * i as f64 / size as f64;
        Self {
            size,
            window: (0..size).map(|i| 0.5 - 0.5 * at(i).cos()).collect(),
            turns: (0..size / 2).map(|i| (at(i).cos(), -at(i).sin())).collect(),
        }
    }
    /// Leaves the windowed transform of `samples` in `work`.
    pub(crate) fn transform(&self, samples: &[f32], work: &mut Vec<(f64, f64)>) {
        let n = self.size;
        let shift = usize::BITS - n.trailing_zeros();
        work.clear();
        work.resize(n, (0.0, 0.0));
        for (i, (sample, window)) in samples.iter().zip(&self.window).enumerate() {
            work[i.reverse_bits() >> shift] = (f64::from(*sample) * window, 0.0);
        }
        let mut half = 1;
        while half < n {
            let step = n / (2 * half);
            for start in (0..n).step_by(2 * half) {
                for k in 0..half {
                    let (c, s) = self.turns[k * step];
                    let (re, im) = work[start + k + half];
                    let (re, im) = (re * c - im * s, re * s + im * c);
                    let (r, i) = work[start + k];
                    work[start + k] = (r + re, i + im);
                    work[start + k + half] = (r - re, i - im);
                }
            }
            half *= 2;
        }
    }
    /// The power in each bin. Their sum is the mean square of `samples`.
    pub(crate) fn power(&self, samples: &[f32], work: &mut Vec<(f64, f64)>) -> Vec<f64> {
        let n = self.size;
        self.transform(samples, work);
        // Two sides, and three eighths of the power behind the window.
        let scale = 2.0 / (n as f64 * n as f64 * 0.375);
        work[..n / 2]
            .iter()
            .map(|(re, im)| (re * re + im * im) * scale)
            .collect()
    }
}

/// One stretch of sound of one channel, about a third of a second.
pub(crate) struct Moment {
    pub(crate) level: f64,
    /// The highest sample, as a power.
    peak: f64,
    pub(crate) place: usize,
    /// The lowest tone that is really played.
    pub(crate) lowest: Option<f64>,
    /// The strongest high tone, and how far it stands out.
    high: Option<(f64, f64)>,
}

/// Everything heard of one channel. The spectra are kept as sums for each
/// [`STEP_DB`] of level: all of them would take over a gigabyte.
#[derive(Default)]
pub(crate) struct Heard {
    pub(crate) peak: f64,
    clipped: Vec<usize>,
    pub(crate) moments: Vec<Moment>,
    spectra: BTreeMap<i32, (usize, Vec<f64>)>,
}
const STEP_DB: f64 = 3.0;
impl Heard {
    pub(crate) fn loud(&self, over: f64, count: usize) -> Vec<f64> {
        self.mean(count, |step| step >= step_of(over))
    }
    /// How far the peaks of the moments over `over` stand above their level.
    pub(crate) fn crest(&self, over: f64) -> f64 {
        let loud = self.moments.iter().filter(|m| m.level >= over);
        let (sum, count) = loud.fold((0.0, 0.0), |(sum, count), m| {
            (sum + db(m.peak) - m.level, count + 1.0)
        });
        sum / f64::max(count, 1.0)
    }
    /// The mean spectrum of the steps that `takes` accepts.
    fn mean(&self, count: usize, takes: impl Fn(i32) -> bool) -> Vec<f64> {
        let mut sum = vec![0.0; count];
        let mut number = 0;
        for (_, (of, spectrum)) in self.spectra.iter().filter(|(step, _)| takes(**step)) {
            number += of;
            for (sum, power) in sum.iter_mut().zip(spectrum) {
                *sum += power;
            }
        }
        sum.iter_mut().for_each(|v| *v /= number.max(1) as f64);
        sum
    }
}
fn step_of(level: f64) -> i32 {
    (level / STEP_DB).floor() as i32
}

pub(crate) struct Bins {
    pub(crate) step: f64,
    pub(crate) count: usize,
    pub(crate) rate: u32,
}
impl Bins {
    fn at(&self, hz: f64) -> usize {
        ((hz / self.step).round() as usize).clamp(1, self.count - 2)
    }
    fn range(&self, from: f64, to: f64) -> std::ops::Range<usize> {
        self.at(from)..self.at(to)
    }
    pub(crate) fn sum(&self, power: &[f64], from: f64, to: f64) -> f64 {
        power[self.range(from, to)].iter().sum()
    }
    /// How far `bin` stands over the middle of what is around it.
    fn stands_out(&self, power: &[f64], bin: usize) -> f64 {
        let reach = (bin / 12).max(12);
        let mut around =
            power[bin.saturating_sub(reach).max(1)..(bin + reach).min(self.count)].to_vec();
        let middle = around.len() / 2;
        around.select_nth_unstable_by(middle, f64::total_cmp);
        db(power[bin - 1..=bin + 1]
            .iter()
            .fold(0.0, |a: f64, b| a.max(*b)))
            - db(around[middle])
    }
}

/// About how loud a tone of equal power is to the ear.
pub(crate) fn ear(hz: f64) -> f64 {
    let f = hz * hz;
    let a = 148_693_636.0 * f * f
        / ((f + 424.36) * ((f + 11_599.29) * (f + 544_496.41)).sqrt() * (f + 148_693_636.0));
    a * a
}

/// The gain that makes up for what `filters` take away.
fn made_up(filters: &[Filter], power: &[f64], bins: &Bins) -> f64 {
    let sections: Vec<Section> = filters
        .iter()
        .filter_map(|filter| Section::new(*filter, bins.rate).ok())
        .collect();
    let (mut before, mut after) = (0.0, 0.0);
    for (bin, power) in power.iter().enumerate().skip(1) {
        let hz = bin as f64 * bins.step;
        let heard = power * ear(hz);
        before += heard;
        after += heard
            * sections
                .iter()
                .map(|s| s.power(hz, bins.rate))
                .product::<f64>();
    }
    if after <= 0.0 {
        return 0.0;
    }
    tenth(db(before / after).clamp(0.0, 12.0))
}

/// Mains hum: the same row of tones in the quietest moments.
fn hum(quiet: &[f64], bins: &Bins) -> Option<f64> {
    [50.0, 60.0].into_iter().find(|base| {
        let tones: Vec<usize> = (1..=6)
            .map(|n| bins.at(base * f64::from(n)))
            .filter(|bin| bins.stands_out(quiet, *bin) >= 15.0)
            .collect();
        let low = [1.0, 2.0]
            .iter()
            .any(|n| tones.contains(&bins.at(base * n)));
        let level: f64 = tones
            .iter()
            .map(|b| quiet[b - 1..=b + 1].iter().sum::<f64>())
            .sum();
        low && tones.len() >= 3 && db(level) > -80.0
    })
}

/// Where a tone that rings is looked for.
const RING_FROM: f64 = 1_500.0;
const RING_TO: f64 = 9_000.0;

/// The strongest high tone, unless nobody hears what is up there.
fn high_tone(power: &[f64], bins: &Bins) -> Option<(f64, f64)> {
    let range = bins.range(RING_FROM, RING_TO.min(f64::from(bins.rate) * 0.4));
    if db(power[range.clone()].iter().sum()) < -75.0 {
        return None;
    }
    let bin = range.max_by(|a, b| power[*a].total_cmp(&power[*b]))?;
    let hz = bin as f64 * bins.step;
    // Part of a note: the tones it belongs to are there too.
    let note = [2.0, 3.0, 4.0].iter().any(|part| {
        let below = bins.at(hz / part);
        (below - 1..=below + 1).any(|bin| bins.stands_out(power, bin) >= 12.0)
    });
    Some((
        hz,
        if note {
            0.0
        } else {
            bins.stands_out(power, bin)
        },
    ))
}

fn lowest_tone(power: &[f64], bins: &Bins) -> Option<f64> {
    let range = bins.range(60.0, 1_500.0);
    let most = power[range.clone()].iter().fold(0.0, |a: f64, b| a.max(*b));
    range
        .filter(|bin| {
            power[*bin] > most * 0.01
                && power[*bin] >= power[bin - 1]
                && power[*bin] >= power[bin + 1]
        })
        .find(|bin| bins.stands_out(power, *bin) >= 10.0)
        .map(|bin| bin as f64 * bins.step)
}

/// A tone that stays where it is while everything else changes, such as a
/// cymbal sample or a mic that rings: its frequency, how far it stands out and
/// the place where it does most.
fn ring(moments: &[&Moment]) -> Option<(f64, f64, usize)> {
    // An eighth of a tone. Wider would join two notes.
    let slot = |hz: f64| (48.0 * (hz / RING_FROM).log2()).round() as i32;
    let found: Vec<(i32, f64, f64, usize)> = moments
        .iter()
        .filter_map(|m| m.high.map(|(hz, out)| (slot(hz), hz, out, m.place)))
        .collect();
    if found.len() < 20 {
        return None;
    }
    let near = |slot: i32| {
        found
            .iter()
            .filter(move |f| (f.0 - slot).abs() <= 1 && f.2 >= 12.0)
    };
    let best = found
        .iter()
        .map(|f| f.0)
        .max_by_key(|slot| near(*slot).count())?;
    let same: Vec<_> = near(best).collect();
    let places: BTreeSet<_> = same.iter().map(|f| f.3).collect();
    // A held note fills one place, a fault is in many of them.
    if same.len() * 3 < found.len() || places.len() < 5 {
        return None;
    }
    let number = same.len() as f64;
    let mut tones: Vec<f64> = same.iter().map(|f| f.1).collect();
    tones.sort_by(f64::total_cmp);
    let hz = tones[tones.len() / 2];
    let out = same.iter().map(|f| f.2).sum::<f64>() / number;
    let place = same.iter().max_by(|a, b| a.2.total_cmp(&b.2))?.3;
    Some((hz, out, place))
}

fn ring_filter(hz: f64, out: f64) -> Filter {
    Filter::Bell {
        hz: (hz / 10.0).round() * 10.0,
        db: -(out / 3.0).clamp(4.0, 8.0).round(),
        q: 3.0,
    }
}
/// What takes a tone out that rings, if there is one.
pub(crate) fn without_ring(heard: &Heard) -> Option<Filter> {
    let sounding: Vec<&Moment> = heard.moments.iter().collect();
    ring(&sounding).map(|(hz, out, _)| ring_filter(hz, out))
}

fn judge(channel: usize, heard: &Heard, starts: &[u64], bins: &Bins) -> ChannelCheck {
    let peak_db = db(heard.peak * heard.peak);
    let mut check = ChannelCheck {
        channel,
        peak_db: (heard.peak > 0.0).then(|| tenth(peak_db)),
        silent: peak_db < SILENT_DB,
        findings: Vec::new(),
    };
    if check.silent || heard.moments.is_empty() {
        return check;
    }
    let mut levels: Vec<f64> = heard.moments.iter().map(|m| m.level).collect();
    levels.sort_by(f64::total_cmp);
    let loud_level = levels[levels.len() * 19 / 20];
    let quiet_level = levels[levels.len() / 10];
    let above = |level: f64| heard.moments.iter().filter(move |m| m.level >= level);
    let loud: Vec<&Moment> = above(loud_level - 15.0).collect();
    let spectrum = heard.mean(bins.count, |step| step >= step_of(loud_level - 15.0));
    let loudest = loud
        .iter()
        .max_by(|a, b| a.level.total_cmp(&b.level))
        .map_or(0, |f| f.place);
    let mut add = |problem, filters: Vec<Filter>, place: usize| {
        let gain_db = made_up(&filters, &spectrum, bins);
        check.findings.push(Finding {
            problem,
            filters,
            gain_db,
            frame: starts[place],
        });
    };

    if let Some(place) = heard.clipped.first() {
        let places = heard.clipped.len();
        add(Problem::Clipping { places }, vec![], *place);
    } else if peak_db > HOT_DB {
        let problem = Problem::Hot {
            peak_db: tenth(peak_db),
            lower_db: (peak_db - WANTED_DB).round(),
        };
        add(problem, vec![], loudest);
    } else if peak_db < WEAK_DB {
        let problem = Problem::Weak {
            peak_db: tenth(peak_db),
            raise_db: (WANTED_DB - peak_db).round(),
        };
        add(problem, vec![], loudest);
    }

    let quiet = heard.mean(bins.count, |step| step <= step_of(quiet_level));
    if let Some(hz) = hum(&quiet, bins) {
        add(Problem::Hum { hz }, vec![], loudest);
    }

    let sounding: Vec<&Moment> = above(loud_level - 35.0).collect();
    if let Some((hz, out, place)) = ring(&sounding) {
        let filter = ring_filter(hz, out);
        let problem = Problem::Ring {
            hz: (hz / 10.0).round() * 10.0,
            stands_out_db: out.round(),
        };
        add(problem, vec![filter], place);
    }

    let total: f64 = bins.sum(&spectrum, 20.0, 16_000.0);
    // The lowest thing that is played.
    let mut tones: Vec<f64> = loud.iter().filter_map(|m| m.lowest).collect();
    tones.sort_by(f64::total_cmp);
    if let Some(low) = tones.get(tones.len() / 20) {
        // Under the lowest note with room to spare, and never into it.
        let cut = ((low * 0.7) / 5.0).floor() * 5.0;
        let cut = cut.min(100.0);
        if cut >= 60.0
            && db(bins.sum(&spectrum, 20.0, 120.0) / total) < -15.0
            && db(bins.sum(&spectrum, 20.0, cut) / total) > RUMBLE_DB
        {
            let filters = vec![Filter::LowCut { hz: cut }];
            add(Problem::Rumble { below_hz: cut }, filters, loudest);
        }
    }
    check
}

pub(crate) fn read_place(
    dir: &Path,
    manifest: &TakeManifest,
    (start, frames): (u64, u64),
) -> io::Result<Vec<Vec<f32>>> {
    let channels = usize::from(manifest.channels);
    let frame_bytes = channels as u64 * 3;
    let mut out = vec![Vec::with_capacity(frames as usize); channels];
    for segment in &manifest.segments {
        let from = start.max(segment.start_frame);
        let to = (start + frames).min(segment.start_frame + segment.frames);
        if from >= to {
            continue;
        }
        let mut file = File::open(dir.join(&segment.file))?;
        file.seek(SeekFrom::Start(
            HEADER_BYTES + (from - segment.start_frame) * frame_bytes,
        ))?;
        let mut bytes = vec![0u8; ((to - from) * frame_bytes) as usize];
        file.read_exact(&mut bytes)?;
        for frame in bytes.chunks_exact(channels * 3) {
            for (out, sample) in out.iter_mut().zip(frame.as_chunks::<3>().0) {
                out.push(pcm24_sample(sample) as f32 / 8_388_608.0);
            }
        }
    }
    Ok(out)
}

/// A finished take, what was heard of each track and where.
pub(crate) struct Listened {
    pub(crate) dir: PathBuf,
    pub(crate) manifest: TakeManifest,
    pub(crate) heard: Vec<Heard>,
    /// Where each place begins, and the frames of one.
    pub(crate) starts: Vec<u64>,
    pub(crate) length: u64,
    pub(crate) bins: Bins,
    pub(crate) fft: Fft,
}

pub(crate) fn stopped() -> io::Error {
    io::Error::other("The recorder needs the disk. Try again after.")
}

/// Listens to places all over a finished take. `keep_on` is asked between them
/// and ends it when the disk is needed for something else.
pub(crate) fn listen_to(
    root: &Path,
    id: &str,
    keep_on: impl Fn() -> bool,
) -> io::Result<Listened> {
    crate::check_take_id(id)?;
    let dir = root.join(id);
    let manifest = read_manifest(&dir)?;
    if !manifest.complete || manifest.frames == 0 {
        return Err(invalid("take incomplete or empty"));
    }
    let rate = u64::from(manifest.sample_rate);
    // About a third of a second, which tells 50 from 60 Hz.
    let size = (manifest.sample_rate as usize / 4).next_power_of_two();
    let length = (PLACE_SECONDS * rate).min(manifest.frames);
    let places = PLACES.min(manifest.frames.div_ceil(length));
    if length < size as u64 {
        return Err(invalid("take too short"));
    }
    let starts: Vec<u64> = (0..places)
        .map(|n| (manifest.frames - length) * n / (places - 1).max(1))
        .collect();
    let bins = Bins {
        step: f64::from(manifest.sample_rate) / size as f64,
        count: size / 2,
        rate: manifest.sample_rate,
    };
    let fft = Fft::new(size);
    let channels = usize::from(manifest.channels);
    let mut heard: Vec<Heard> = (0..channels).map(|_| Heard::default()).collect();
    // Leaves most of the computer to whatever else runs.
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 4);
    for (place, start) in starts.iter().enumerate() {
        if !keep_on() {
            return Err(stopped());
        }
        let share = channels.div_ceil(workers);
        // One spectrum at a time, as many channels at a high rate are big.
        for from in (0..length).step_by(size) {
            let part = (start + from, (size as u64).min(length - from));
            let audio = read_place(&dir, &manifest, part)?;
            std::thread::scope(|scope| {
                for (heard, audio) in heard.chunks_mut(share).zip(audio.chunks(share)) {
                    let (fft, bins) = (&fft, &bins);
                    scope.spawn(move || {
                        let mut work = Vec::new();
                        for (heard, samples) in heard.iter_mut().zip(audio) {
                            listen(heard, samples, place, (fft, bins), &mut work);
                        }
                    });
                }
            });
        }
    }
    Ok(Listened {
        dir,
        manifest,
        heard,
        starts,
        length,
        bins,
        fft,
    })
}

/// Says what is wrong with the channels of a finished take.
pub fn check_take(root: &Path, id: &str, keep_on: impl Fn() -> bool) -> io::Result<TakeCheck> {
    let take = listen_to(root, id, keep_on)?;
    let rate = f64::from(take.manifest.sample_rate);
    Ok(TakeCheck {
        channels: take
            .heard
            .iter()
            .enumerate()
            .map(|(channel, heard)| judge(channel, heard, &take.starts, &take.bins))
            .collect(),
        checked_seconds: tenth((take.starts.len() as u64 * take.length) as f64 / rate),
        take_seconds: tenth(take.manifest.frames as f64 / rate),
    })
}

fn listen(
    heard: &mut Heard,
    samples: &[f32],
    place: usize,
    (fft, bins): (&Fft, &Bins),
    work: &mut Vec<(f64, f64)>,
) {
    let (mut flat, mut clipped) = (0, false);
    for sample in samples {
        let value = f64::from(sample.abs());
        heard.peak = heard.peak.max(value);
        flat = if value >= 0.9999 { flat + 1 } else { 0 };
        clipped |= flat >= FLAT_TOP;
    }
    if clipped && heard.clipped.last() != Some(&place) {
        heard.clipped.push(place);
    }
    for samples in samples.windows(fft.size).step_by(fft.size) {
        let power = fft.power(samples, work);
        let level = db(power.iter().skip(1).sum());
        let peak = samples.iter().fold(0f32, |a, v| a.max(v.abs()));
        heard.moments.push(Moment {
            level,
            peak: f64::from(peak).powi(2),
            place,
            lowest: lowest_tone(&power, bins),
            high: high_tone(&power, bins),
        });
        let (of, sum) = heard
            .spectra
            .entry(step_of(level))
            .or_insert_with(|| (0, vec![0.0; bins.count]));
        *of += 1;
        for (sum, power) in sum.iter_mut().zip(&power) {
            *sum += power;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, TakeWriter};

    const RATE: u32 = 48_000;

    /// A melody of half second notes that fade in and out.
    fn melody(n: usize) -> f64 {
        const NOTES: [f64; 5] = [220.0, 262.0, 330.0, 294.0, 247.0];
        let hz = NOTES[n / 24_000 % NOTES.len()];
        let t = n as f64 / f64::from(RATE);
        (1..=4)
            .map(|k| (TAU * hz * f64::from(k) * t).sin() / f64::from(k * k))
            .sum::<f64>()
            * 0.1
            * (TAU * t).sin().powi(2)
    }
    /// The same noise in every run.
    fn noise(state: &mut u32) -> f64 {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(*state) / f64::from(u32::MAX) * 2.0 - 1.0
    }

    #[test]
    fn faults_are_told_apart_and_clean_sound_has_none() {
        let root = std::env::temp_dir().join(format!("openfader-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        let layout = ChannelLayout::new(8).unwrap();
        let mut take =
            TakeWriter::create_with_layout(root.join("take"), RATE, 480_000, layout).unwrap();
        let mut state = 7;
        let mut block = Vec::new();
        for n in 0..RATE as usize * 45 {
            let t = n as f64 / f64::from(RATE);
            let clean = melody(n) + noise(&mut state) * 0.0003;
            let beat = (-((n % 24_000) as f64) / 6_000.0).exp();
            let loud = if n / 48_000 % 3 == 0 { 1.0 } else { 0.0005 };
            let mains: f64 = [50.0, 100.0, 150.0, 250.0]
                .iter()
                .map(|hz| (TAU * hz * t).sin() * 0.002)
                .sum();
            let samples = [
                clean,
                0.0,
                (melody(n) * 14.0).clamp(-1.0, 1.0),
                clean * 0.02,
                melody(n) * loud + mains,
                clean + (TAU * 3_350.0 * t).sin() * 0.03 * beat,
                clean + (TAU * 35.0 * t).sin() * 0.008,
                clean * 5.0,
            ];
            block.extend(samples.map(|s| (s * 8_388_607.0) as i32));
            if block.len() >= 80_000 {
                take.append_interleaved(&block).unwrap();
                block.clear();
            }
        }
        take.append_interleaved(&block).unwrap();
        take.finish().unwrap();
        let check = check_take(&root, "take", || true).unwrap();
        let problems = |channel: usize| -> Vec<Problem> {
            check.channels[channel]
                .findings
                .iter()
                .map(|f| f.problem.clone())
                .collect()
        };
        assert_eq!(problems(0), []);
        assert!(check.channels[1].silent && check.channels[1].peak_db.is_none());
        assert!(matches!(problems(2)[0], Problem::Clipping { .. }));
        assert!(matches!(problems(3)[..], [Problem::Weak { .. }]));
        assert_eq!(problems(4)[0], Problem::Hum { hz: 50.0 });
        assert!(matches!(
            problems(5)[..],
            [Problem::Ring { hz: 3_350.0, .. }]
        ));
        assert!(matches!(
            check.channels[5].findings[0].filters[..],
            [Filter::Bell { hz: 3_350.0, db, .. }] if db <= -4.0
        ));
        assert!(matches!(problems(6)[..], [Problem::Rumble { .. }]));
        assert_eq!(problems(7), []);
        assert!(check_take(&root, "take", || false).is_err());
        assert!(check_take(&root, "../take", || true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
