//! Compact extrema of the recorded PCM, in steps of 20 ms and of 320 ms. The
//! capture disk worker writes them, never CPAL. They stay beside a finished
//! take, so a long one is drawn without reading its audio again. For a take
//! without them they are made from its audio once.
use crate::{invalid, TakeManifest, WaveformPreview, HEADER_BYTES, MAX_CHANNELS};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const FILE: &str = "live-waveform.bin";
const COARSE: &str = "live-waveform-16.bin";
/// How many fine steps one coarse step holds.
const FOLD: u64 = 16;
const LEVELS: [(&str, u64); 2] = [(FILE, 1), (COARSE, FOLD)];
const MAGIC: &[u8; 8] = b"OFPEAK01";
const HEADER: u64 = 16;
const EMPTY: [i32; 2] = [i32::MAX, i32::MIN];

/// Whether `name` is one of the files kept here.
pub(crate) fn owns(name: &std::ffi::OsStr) -> bool {
    LEVELS.iter().any(|(level, _)| name == *level)
}
pub(crate) fn discard(dir: &Path) {
    for (name, _) in LEVELS {
        let _ = std::fs::remove_file(dir.join(name));
    }
}
fn bin_frames(rate: u32) -> u64 {
    u64::from(rate.div_ceil(50).max(1))
}

struct Level {
    file: BufWriter<File>,
    /// How much of the next step is in `extrema`.
    pending: u64,
    extrema: [[i32; 2]; MAX_CHANNELS],
}
impl Level {
    fn create(path: &Path, rate: u32, channels: usize) -> io::Result<Self> {
        let mut file = BufWriter::new(OpenOptions::new().write(true).create_new(true).open(path)?);
        file.write_all(MAGIC)?;
        file.write_all(&rate.to_le_bytes())?;
        file.write_all(&(channels as u16).to_le_bytes())?;
        file.write_all(&[0, 0])?;
        file.flush()?;
        Ok(Self {
            file,
            pending: 0,
            extrema: [EMPTY; MAX_CHANNELS],
        })
    }
    fn write(&mut self, channels: usize) -> io::Result<()> {
        for pair in &self.extrema[..channels] {
            for &v in pair {
                self.file
                    .write_all(&(v as f32 / 8_388_608.0).to_le_bytes())?;
            }
        }
        self.pending = 0;
        self.extrema.fill(EMPTY);
        Ok(())
    }
}

pub(crate) struct Writer {
    fine: Level,
    coarse: Level,
    channels: usize,
    bin_frames: u64,
    flushed: Instant,
}
impl Writer {
    pub(crate) fn create(dir: &Path, rate: u32, channels: usize) -> io::Result<Self> {
        Ok(Self {
            fine: Level::create(&dir.join(FILE), rate, channels)?,
            coarse: Level::create(&dir.join(COARSE), rate, channels)?,
            channels,
            bin_frames: bin_frames(rate),
            flushed: Instant::now(),
        })
    }
    pub(crate) fn append(&mut self, samples: &[i32]) -> io::Result<()> {
        for frame in samples.chunks_exact(self.channels) {
            for (pair, &v) in self.fine.extrema.iter_mut().zip(frame) {
                pair[0] = pair[0].min(v);
                pair[1] = pair[1].max(v);
            }
            self.fine.pending += 1;
            if self.fine.pending == self.bin_frames {
                for (sum, pair) in self.coarse.extrema[..self.channels]
                    .iter_mut()
                    .zip(&self.fine.extrema)
                {
                    sum[0] = sum[0].min(pair[0]);
                    sum[1] = sum[1].max(pair[1]);
                }
                self.fine.write(self.channels)?;
                self.coarse.pending += 1;
                if self.coarse.pending == FOLD {
                    self.coarse.write(self.channels)?;
                }
            }
        }
        if self.flushed.elapsed() >= Duration::from_millis(200) {
            self.flush()?;
        }
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.fine.file.flush()?;
        self.coarse.file.flush()?;
        self.flushed = Instant::now();
        Ok(())
    }
}

/// One of the files, open for reading.
struct Steps {
    file: BufReader<File>,
    channels: usize,
    /// Frames in one step.
    step: u64,
    /// Complete steps in the file.
    available: u64,
}
impl Steps {
    fn open(dir: &Path, manifest: &TakeManifest, level: usize) -> io::Result<Self> {
        let (name, fold) = LEVELS[level];
        let mut file = BufReader::with_capacity(64 * 1024, File::open(dir.join(name))?);
        let mut header = [0; HEADER as usize];
        file.read_exact(&mut header)?;
        if &header[..8] != MAGIC
            || u32::from_le_bytes(header[8..12].try_into().unwrap()) != manifest.sample_rate
            || u16::from_le_bytes(header[12..14].try_into().unwrap()) != manifest.channels
        {
            return Err(invalid("live waveform layout does not match take"));
        }
        let channels = usize::from(manifest.channels);
        // Ignore an in-flight partial record. Only complete extrema bins are visible.
        let available =
            file.get_ref().metadata()?.len().saturating_sub(HEADER) / (channels as u64 * 8);
        Ok(Self {
            file,
            channels,
            step: bin_frames(manifest.sample_rate) * fold,
            available,
        })
    }
    /// Add the steps from `first` to before `last` to the buckets they are in.
    fn fold(
        &mut self,
        first: u64,
        last: u64,
        bucket_of: impl Fn(u64) -> usize,
        result: &mut [Vec<[f32; 2]>],
    ) -> io::Result<()> {
        let stride = self.channels as u64 * 8;
        self.file.seek(SeekFrom::Start(HEADER + first * stride))?;
        let mut record = vec![0; stride as usize];
        for n in first..last {
            self.file.read_exact(&mut record)?;
            let bucket = bucket_of(n);
            for (channel, pair) in result.iter_mut().zip(record.as_chunks::<8>().0) {
                let lo = f32::from_le_bytes(pair[..4].try_into().unwrap());
                let hi = f32::from_le_bytes(pair[4..].try_into().unwrap());
                if !lo.is_finite() || !hi.is_finite() || lo < -1.0 || hi > 1.0 || lo > hi {
                    return Err(invalid("invalid live waveform extrema"));
                }
                channel[bucket][0] = channel[bucket][0].min(lo);
                channel[bucket][1] = channel[bucket][1].max(hi);
            }
        }
        Ok(())
    }
}

/// The coarsest level with at least one step in each bucket.
fn level_for(rate: u32, length: u64, buckets: usize) -> Option<usize> {
    LEVELS
        .iter()
        .rposition(|(_, fold)| length / buckets as u64 >= bin_frames(rate) * fold)
}

/// What is there of a take that is still written, or whose extrema are.
pub(crate) fn read(
    dir: &Path,
    manifest: &TakeManifest,
    start: u64,
    end: u64,
    buckets: usize,
) -> io::Result<WaveformPreview> {
    let level = level_for(manifest.sample_rate, end - start, buckets).unwrap_or(0);
    let mut steps = Steps::open(dir, manifest, level).or_else(|_| Steps::open(dir, manifest, 0))?;
    let step = steps.step;
    let first = (start / step).min(steps.available);
    let last = (end / step).min(steps.available).max(first);
    // Buckets that are not there yet are left out: the others keep their size.
    let count = ((u128::from(last - first) * u128::from(step) * buckets as u128)
        .div_ceil(u128::from(end - start)) as usize)
        .min(buckets)
        .min((last - first) as usize);
    let mut result = vec![vec![[1.0f32, -1.0f32]; count]; usize::from(manifest.channels)];
    steps.fold(
        first,
        last,
        |n| ((n - first) * count as u64 / (last - first)) as usize,
        &mut result,
    )?;
    Ok(WaveformPreview {
        start_frame: first * step,
        end_frame: last * step,
        buckets: count,
        complete: false,
        channels: result,
    })
}

/// A wide range of a finished take, or `None` when only its audio can tell.
/// `pcm` adds the audio between two frames, for the ends inside a step.
pub(crate) fn finished(
    dir: &Path,
    manifest: &TakeManifest,
    (start, end): (u64, u64),
    buckets: usize,
    pcm: impl Fn(u64, u64, &mut [Vec<[f32; 2]>]) -> io::Result<()>,
) -> io::Result<Option<WaveformPreview>> {
    let length = end - start;
    let Some(level) = level_for(manifest.sample_rate, length, buckets) else {
        return Ok(None);
    };
    let whole = Steps::open(dir, manifest, level)
        .ok()
        .filter(|steps| steps.available >= manifest.frames / steps.step);
    let Some(mut steps) = whole else {
        // Short ones are read at once.
        if length <= crate::MAX_PCM_FRAMES {
            return Ok(None);
        }
        make(dir, manifest)?;
        return Ok(Some(match read(dir, manifest, start, end, buckets) {
            Ok(preview) => preview,
            // Nothing is written yet.
            Err(_) => WaveformPreview {
                start_frame: start,
                end_frame: start,
                buckets: 0,
                complete: false,
                channels: vec![Vec::new(); usize::from(manifest.channels)],
            },
        }));
    };
    let step = steps.step;
    let first = start.div_ceil(step);
    let last = (end / step).min(steps.available);
    if first >= last {
        return Ok(None);
    }
    let mut result = vec![vec![[1.0f32, -1.0f32]; buckets]; usize::from(manifest.channels)];
    steps.fold(
        first,
        last,
        |n| {
            // The bucket that has the middle of the step.
            let middle = u128::from(n * step + step / 2 - start);
            (middle * buckets as u128 / u128::from(length)) as usize
        },
        &mut result,
    )?;
    pcm(start, first * step, &mut result)?;
    pcm(last * step, end, &mut result)?;
    Ok(Some(WaveformPreview {
        start_frame: start,
        end_frame: end,
        buckets,
        complete: true,
        channels: result,
    }))
}

enum Job {
    /// Set to end it early.
    Active(Arc<AtomicBool>),
    Failed(String),
}
fn jobs() -> &'static Mutex<HashMap<PathBuf, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<PathBuf, Job>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// Make the extrema of a finished take in the background. Asking again while
/// it runs changes nothing. A failure is told once, and then tried again.
fn make(dir: &Path, manifest: &TakeManifest) -> io::Result<()> {
    let mut jobs = jobs().lock().unwrap();
    match jobs.get(dir) {
        Some(Job::Active(_)) => return Ok(()),
        Some(Job::Failed(message)) => {
            let error = io::Error::other(message.clone());
            jobs.remove(dir);
            return Err(error);
        }
        None => {}
    }
    let stop = Arc::new(AtomicBool::new(false));
    jobs.insert(dir.to_owned(), Job::Active(stop.clone()));
    drop(jobs);
    let (dir, manifest) = (dir.to_owned(), manifest.clone());
    std::thread::spawn(move || {
        let made = make_all(&dir, &manifest, &stop);
        if made.is_err() {
            discard(&dir);
        }
        let mut jobs = self::jobs().lock().unwrap();
        jobs.remove(&dir);
        if let Err(error) = made {
            if !stop.load(Ordering::Acquire) {
                jobs.insert(dir, Job::Failed(error.to_string()));
            }
        }
    });
    Ok(())
}

/// End the work on a take that goes away, and wait until its files are closed.
pub(crate) fn cancel(dir: &Path) {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        match jobs().lock().unwrap().get(dir) {
            Some(Job::Active(stop)) => stop.store(true, Ordering::Release),
            _ => return,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn make_all(dir: &Path, manifest: &TakeManifest, stop: &AtomicBool) -> io::Result<()> {
    // One take at a time.
    static TURN: Mutex<()> = Mutex::new(());
    let stopped = || io::Error::other("stopped");
    let _turn = loop {
        if stop.load(Ordering::Acquire) {
            return Err(stopped());
        }
        match TURN.try_lock() {
            Ok(turn) => break turn,
            Err(std::sync::TryLockError::Poisoned(turn)) => break turn.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    discard(dir);
    let channels = usize::from(manifest.channels);
    let mut writer = Writer::create(dir, manifest.sample_rate, channels)?;
    let mut bytes = vec![0; channels * 3 * 16 * 1024];
    let mut samples = Vec::with_capacity(channels * 16 * 1024);
    for segment in &manifest.segments {
        let mut file = File::open(dir.join(&segment.file))?;
        file.seek(SeekFrom::Start(HEADER_BYTES))?;
        let mut left = segment.frames;
        while left > 0 {
            if stop.load(Ordering::Acquire) {
                return Err(stopped());
            }
            let began = Instant::now();
            let frames = left.min(16 * 1024);
            let part = &mut bytes[..frames as usize * channels * 3];
            file.read_exact(part)?;
            samples.clear();
            samples.extend(
                part.as_chunks::<3>()
                    .0
                    .iter()
                    .map(|b| crate::pcm24_sample(b)),
            );
            writer.append(&samples)?;
            left -= frames;
            // Leave half of the time of the disk to a take that plays.
            std::thread::sleep(began.elapsed().min(Duration::from_millis(50)));
        }
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{waveform_peaks, waveform_preview, ChannelLayout, TakeWriter};
    #[test]
    fn live_extrema_match_completed_pcm_for_different_layouts() {
        for channels in [1, 3, 64] {
            let dir = std::env::temp_dir().join(format!(
                "openfader-live-peaks-{}-{channels}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            let take_dir = dir.join("take");
            let mut take =
                TakeWriter::create(&take_dir, 100, 20, ChannelLayout::new(channels).unwrap())
                    .unwrap();
            let mut peaks = Writer::create(&take_dir, 100, channels as usize).unwrap();
            let samples: Vec<_> = (0..8)
                .flat_map(|f| (0..channels).map(move |ch| (f - 4) * 100_000 + i32::from(ch)))
                .collect();
            take.append_interleaved(&samples[..channels as usize * 4])
                .unwrap();
            peaks.append(&samples[..channels as usize * 4]).unwrap();
            peaks.flush().unwrap();
            let first = waveform_preview(&dir, "take", 0, 8, 4).unwrap();
            assert!(!first.complete);
            assert_eq!(first.end_frame, 4);
            assert_eq!(first.channels.len(), channels as usize);
            take.append_interleaved(&samples[channels as usize * 4..])
                .unwrap();
            peaks.append(&samples[channels as usize * 4..]).unwrap();
            peaks.flush().unwrap();
            let live = waveform_preview(&dir, "take", 0, 8, 4).unwrap();
            assert_eq!(live.end_frame, 8);
            drop(peaks);
            // A reader racing a partially flushed next bin must ignore it.
            OpenOptions::new()
                .append(true)
                .open(take_dir.join(FILE))
                .unwrap()
                .write_all(&[0; 4])
                .unwrap();
            assert_eq!(
                waveform_preview(&dir, "take", 0, 8, 4).unwrap().channels,
                live.channels
            );
            take.finish().unwrap();
            assert_eq!(
                live.channels,
                waveform_peaks(&dir, "take", 0, 8, 4).unwrap()
            );
            assert!(waveform_preview(&dir, "../take", 0, 8, 4).is_err());
            assert!(waveform_preview(&dir, "take", 0, 1_000_001, 4).is_err());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
