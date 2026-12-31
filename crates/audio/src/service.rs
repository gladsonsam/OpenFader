mod capture_signal;
pub use capture_signal::CaptureWarning;
use capture_signal::{InputSignal, LevelHistory};
mod mixdown;
use mixdown::{Mixdown, Mixed};

use crate::{
    live_insert::{InsertRequest, InsertSetup, InsertStatus, InsertSwitch, LiveInserts},
    mix_player::{Limited, MixLimited, MixPlayer},
    monitor::{MonitorConfig, MonitorRuntime, MonitorStatus},
    plugin_links::PLUGIN_LINKS,
    plugin_playback::PluginPlayback,
    read_manifest, recover,
    take_eq::TrackEq,
    take_mix::MixPlan,
    ChannelLayout, DeviceInfo, TakeManifest, TakeWriter, MAX_CHANNELS,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

// Select the device's native PCM representation; ASIO drivers often expose
// integer samples only. The realtime callbacks convert without allocating.
macro_rules! pcm_stream {
    ($format:expr, $build:ident) => {
        match $format {
            cpal::SampleFormat::I8 => $build!(i8),
            cpal::SampleFormat::I16 => $build!(i16),
            cpal::SampleFormat::I24 => $build!(cpal::I24),
            cpal::SampleFormat::I32 => $build!(i32),
            cpal::SampleFormat::I64 => $build!(i64),
            cpal::SampleFormat::U8 => $build!(u8),
            cpal::SampleFormat::U16 => $build!(u16),
            cpal::SampleFormat::U24 => $build!(cpal::U24),
            cpal::SampleFormat::U32 => $build!(u32),
            cpal::SampleFormat::U64 => $build!(u64),
            cpal::SampleFormat::F32 => $build!(f32),
            cpal::SampleFormat::F64 => $build!(f64),
            _ => return Err(error("device uses an unsupported non-PCM sample format")),
        }
    };
}
fn capture_sample<T: cpal::Sample>(sample: T) -> i32
where
    f64: cpal::FromSample<T>,
{
    let value = sample.to_sample::<f64>();
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(-1.0, 1.0) * 8_388_608.0)
        .round()
        .clamp(-8_388_608.0, 8_388_607.0) as i32
}

fn error(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}
fn valid_id(id: &str) -> io::Result<()> {
    // On Windows a colon can name another disk.
    let elsewhere = id.contains(['/', '\\']) || (cfg!(windows) && id.contains(':'));
    if id.is_empty() || id == "." || id == ".." || elsewhere {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid take id",
        ));
    }
    Ok(())
}
#[cfg(any(target_os = "macos", test))]
fn validate_playback_config(channels: u16, rate: u32, take_rate: u32) -> io::Result<()> {
    ChannelLayout::new(channels)?;
    if rate != take_rate {
        return Err(error("device sample rate differs from take"));
    }
    Ok(())
}

/// Largest layout of at most 64 channels that runs at `rate`.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn max_channels_at(
    configs: Option<impl Iterator<Item = cpal::SupportedStreamConfigRange>>,
    rate: u32,
) -> u16 {
    configs
        .into_iter()
        .flatten()
        .filter(|c| {
            c.channels() <= 64 && c.min_sample_rate() <= rate && c.max_sample_rate() >= rate
        })
        .map(|c| c.channels())
        .max()
        .unwrap_or(0)
}

/// How well a format keeps the sound, the best first. Takes are 24-bit, so the
/// formats that hold that much come before those that lose some of it.
fn format_rank(format: cpal::SampleFormat) -> u8 {
    match format {
        cpal::SampleFormat::I32 => 0,
        cpal::SampleFormat::I24 => 1,
        cpal::SampleFormat::F32 => 2,
        cpal::SampleFormat::F64 => 3,
        cpal::SampleFormat::U32 => 4,
        cpal::SampleFormat::U24 => 5,
        cpal::SampleFormat::I64 => 6,
        cpal::SampleFormat::U64 => 7,
        cpal::SampleFormat::I16 => 8,
        cpal::SampleFormat::U16 => 9,
        cpal::SampleFormat::I8 => 10,
        cpal::SampleFormat::U8 => 11,
        _ => u8::MAX,
    }
}

/// The best format an interface offers for this layout and rate. Some list
/// their formats from the smallest up, so the first match can be the worst.
fn best_config(
    configs: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
    channels: u16,
    rate: u32,
) -> Option<cpal::SupportedStreamConfigRange> {
    configs
        .filter(|c| {
            c.channels() == channels && c.min_sample_rate() <= rate && c.max_sample_rate() >= rate
        })
        .min_by_key(|c| format_rank(c.sample_format()))
}

fn capture_segment_frames(rate: u32, layout: ChannelLayout) -> u64 {
    // Ten minutes where possible, always below the RIFF/WAV 32-bit size limit
    // and below the largest file of a FAT32 disk, which is a few bytes less.
    let largest = (u64::from(u32::MAX) - crate::HEADER_BYTES) / layout.frame_bytes();
    (u64::from(rate) * 600)
        .min(layout.max_segment_frames())
        .min(largest)
}

#[path = "capture_session.rs"]
mod capture_session;
#[doc(hidden)]
pub use capture_session::BareCapture;
use capture_session::{
    box_tap, monitor_status, CaptureCallback, CaptureSession, InputPeaks, RecorderSignal,
    StreamSignal,
};

/// Whether a stream is over after an error. A dropout is a short gap: ending a
/// recording or a soundcheck because of one would lose far more.
pub(crate) fn ends_stream(error: &cpal::Error) -> bool {
    !matches!(
        error.kind(),
        cpal::ErrorKind::Xrun
            | cpal::ErrorKind::RealtimeDenied
            | cpal::ErrorKind::DeviceChanged
    )
}

/// How long the disk may keep the recorder waiting before audio is lost.
const QUEUE_SECS: usize = 10;

const DISK_FULL: &str = "capture failed: disk full; recover take";
const DISK_FAILED: &str = "capture failed: disk not writable; recover take";
/// Seconds of audio between two checkpoints.
const CHECKPOINT_SECS: u64 = 5;

/// Below this much free space a recording ends while it can still be saved in
/// full: what comes until the next look, the queue, and some for the system.
fn storage_reserve(rate: u32, channels: usize) -> u64 {
    u64::from(rate) * channels as u64 * 3 * CHECKPOINT_SECS * 3 + 64 * 1024 * 1024
}

/// Whether the disk, or the part of it that the user may fill, is full.
fn out_of_space(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

const NO_ROOM: &str = "There is not enough room in the recordings folder.";

/// Why a take could not be made in its folder, in words for the user.
fn folder_error(error: io::Error) -> io::Error {
    let said = match error.kind() {
        io::ErrorKind::NotFound => crate::FOLDER_GONE,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            crate::FOLDER_READ_ONLY
        }
        _ if out_of_space(&error) => NO_ROOM,
        _ => return error,
    };
    io::Error::new(error.kind(), said)
}

/// Why a take ends when the disk refuses it: full, or failed.
fn disk_reason(error: &io::Error) -> u32 {
    if out_of_space(error) {
        7
    } else {
        8
    }
}

/// A dead input stream must make the monitor read as inactive even while the
/// output worker is alive, and its own error must stay distinct from the
/// monitor's error.
fn overlay_input_failure(mut status: MonitorStatus, input: Option<&StreamSignal>) -> MonitorStatus {
    if let Some(signal) = input {
        if signal.failed.load(Ordering::Acquire) {
            status.active = false;
            let input_error = match signal.reason.load(Ordering::Acquire) {
                1 => "input stream failed: audio callback channel layout changed".to_owned(),
                3 => format!("input device failed: {}", signal.native_error_text()),
                _ => "input stream failed".to_owned(),
            };
            status.error = Some(match status.error.take() {
                Some(output_error) => format!("{output_error}; {input_error}"),
                None => input_error,
            });
        }
    }
    status
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecorderStatus {
    pub selected_device_id: Option<String>,
    pub selected_take_id: Option<String>,
    pub transport: String,
    pub sample_rate: Option<u32>,
    pub recorded_frames: u64,
    pub position_frames: u64,
    pub xruns: u64,
    pub live_peaks: Option<Vec<f32>>,
    pub error: Option<String>,
    pub capture_sample_format: Option<String>,
    #[serde(default)]
    pub recording_clock: Option<crate::annotations::RecordingClock>,
    #[serde(default)]
    pub capture_warning: Option<CaptureWarning>,
    /// How often the limiter behind a mix had to work so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_limited: Option<MixLimited>,
}
/// A recorder queue prepared against the live session but not yet committed.
struct PreparedRecorder {
    producer: rtrb::Producer<i32>,
    consumer: rtrb::Consumer<i32>,
    channels: usize,
    rate: u32,
    sample_format: String,
}
/// One take in progress. The input stream belongs to the session, not here.
struct Recording {
    clock: Arc<crate::annotations::SampleClock>,
    done: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    reason: Arc<AtomicU32>,
    xruns: Arc<AtomicU64>,
    /// Dropouts of the stream, and how many came before this take.
    stream_xruns: (Arc<AtomicU64>, u64),
    frames: Arc<AtomicU64>,
    durable_frames: Arc<AtomicU64>,
    peaks: Arc<[AtomicU32; MAX_CHANNELS]>,
    signal: Arc<InputSignal>,
    channels: usize,
    sample_format: String,
    worker: JoinHandle<io::Result<TakeManifest>>,
}
impl Recording {
    fn dropouts(&self) -> u64 {
        dropouts(&self.xruns, &self.stream_xruns)
    }
}
/// The dropouts of one recording: its own, and those of the stream since it
/// began.
fn dropouts(own: &AtomicU64, (stream, before): &(Arc<AtomicU64>, u64)) -> u64 {
    own.load(Ordering::Relaxed) + stream.load(Ordering::Relaxed).saturating_sub(*before)
}
struct CaptureWriter {
    /// Held until the last file is closed.
    lock: Option<crate::RecordingLock>,
    writer: TakeWriter,
    /// Whole frames, channel after channel.
    consumer: rtrb::Consumer<i32>,
    worker_done: Arc<AtomicBool>,
    worker_failed: Arc<AtomicBool>,
    worker_reason: Arc<AtomicU32>,
    worker_frames: Arc<AtomicU64>,
    durable_frames: Arc<AtomicU64>,
    clock: Arc<crate::annotations::SampleClock>,
    worker_peaks: Arc<[AtomicU32; MAX_CHANNELS]>,
    worker_signal: Arc<InputSignal>,
    input_signal: Arc<StreamSignal>,
    waveform_dir: PathBuf,
    rate: u32,
    channels: usize,
}
impl CaptureWriter {
    fn run(self) -> io::Result<TakeManifest> {
        let Self {
            lock: _lock,
            mut writer,
            clock,
            mut consumer,
            worker_done,
            worker_failed,
            worker_reason,
            worker_frames,
            durable_frames,
            worker_peaks,
            worker_signal,
            input_signal,
            waveform_dir,
            rate,
            channels,
        } = self;
        let mut waveform = crate::live_waveform::Writer::create(&waveform_dir, rate, channels)
            .map_err(|e| {
                eprintln!("live waveform unavailable: {e}");
                crate::live_waveform::discard(&waveform_dir);
            })
            .ok();
        // Mark the take failed and journal the reason with the durable count.
        let record_failure = |reason: String| {
            worker_failed.store(true, Ordering::Release);
            crate::annotations::record_capture_failure(
                &waveform_dir,
                &reason,
                durable_frames.load(Ordering::Acquire),
            )
        };
        let mut batch: Vec<i32> = Vec::with_capacity(channels * 1024);
        let mut since_checkpoint = 0u64;
        let mut clock_saved = false;
        let mut full = false;
        let mut history = LevelHistory::default();
        loop {
            if input_signal.failed.load(Ordering::Acquire) {
                worker_reason.store(3, Ordering::Release);
                worker_failed.store(true, Ordering::Release);
            }
            // Observe shutdown before checking the queue. Otherwise a final
            // callback can enqueue between an empty pop and the stop flag,
            // leaving those frames out of the take.
            let stopping =
                worker_done.load(Ordering::Acquire) || worker_failed.load(Ordering::Acquire);
            let waiting = (consumer.slots() / channels * channels).min(channels * 1024);
            if let Ok(chunk) = consumer.read_chunk(waiting) {
                let (first, second) = chunk.as_slices();
                batch.extend_from_slice(first);
                batch.extend_from_slice(second);
                chunk.commit_all();
            }
            if !batch.is_empty() {
                let n = (batch.len() / channels) as u64;
                if !clock_saved {
                    let snapshot = clock.snapshot(
                        waveform_dir
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default()
                            .to_owned(),
                        rate,
                        0,
                        false,
                    );
                    if let Err(e) =
                        crate::annotations::save_recording_clock(&waveform_dir, &snapshot)
                    {
                        worker_reason.store(5, Ordering::Release);
                        worker_failed.store(true, Ordering::Release);
                        crate::annotations::record_capture_failure(
                            &waveform_dir,
                            &format!("Recording clock persistence failed: {e}"),
                            worker_frames.load(Ordering::Acquire),
                        )?;
                        return Err(e);
                    }
                    clock_saved = true;
                }
                let mut maxima = [0u32; MAX_CHANNELS];
                for frame in batch.chunks_exact(channels) {
                    for (max, &sample) in maxima.iter_mut().zip(frame) {
                        *max = (*max).max(sample.unsigned_abs());
                    }
                }
                let peak = maxima[..channels].iter().copied().max().unwrap_or(0);
                history.publish(&worker_signal, peak, n, rate);
                for (slot, value) in worker_peaks.iter().zip(maxima) {
                    slot.store((value as f32 / 8_388_608.0).to_bits(), Ordering::Relaxed);
                }
                if let Err(e) = writer.append_interleaved(&batch) {
                    worker_reason.store(disk_reason(&e), Ordering::Release);
                    record_failure(format!("Audio writer failed: {e}"))?;
                    return Err(e);
                }
                if let Some(peaks) = &mut waveform {
                    if let Err(e) = peaks.append(&batch) {
                        eprintln!("live waveform stopped; recording continues: {e}");
                        waveform = None;
                        crate::live_waveform::discard(&waveform_dir);
                    }
                }
                worker_frames.fetch_add(n, Ordering::Relaxed);
                since_checkpoint += n;
                batch.clear();
                if since_checkpoint >= u64::from(rate) * CHECKPOINT_SECS {
                    if let Err(e) = writer.checkpoint() {
                        worker_reason.store(disk_reason(&e), Ordering::Release);
                        record_failure(format!("Audio checkpoint failed: {e}"))?;
                        return Err(e);
                    }
                    durable_frames.store(worker_frames.load(Ordering::Acquire), Ordering::Release);
                    since_checkpoint = 0;
                    if !full
                        && crate::available_storage_bytes(&waveform_dir)
                            .is_ok_and(|free| free < storage_reserve(rate, channels))
                        && !worker_failed.swap(true, Ordering::AcqRel)
                    {
                        // Nothing more is taken in. What waits is written.
                        worker_reason.store(6, Ordering::Release);
                        full = true;
                    }
                }
            } else if stopping {
                break;
            } else {
                thread::sleep(Duration::from_millis(2));
            }
        }
        let ended_full = full && worker_reason.load(Ordering::Acquire) == 6;
        if worker_failed.load(Ordering::Acquire) && !ended_full {
            // Recovery cuts a take at its last checkpoint. Nothing comes before
            // this one, so that all that was heard is kept.
            let kept = writer.checkpoint();
            crate::annotations::record_capture_failure(&waveform_dir,"Capture callback, device or recorder failed; audio continuity beyond saved checkpoint is unknown",durable_frames.load(Ordering::Acquire))?;
            kept?;
            return Err(error("capture interrupted; recover take"));
        }
        if worker_frames.load(Ordering::Acquire) == 0 {
            drop(waveform);
            crate::live_waveform::discard(&waveform_dir);
            return Err(error(
                "No input frames recorded. Check the interface and try again.",
            ));
        }
        let result = writer.finish();
        match &result {
            Err(e) => {
                let reason = if ended_full { 7 } else { disk_reason(e) };
                worker_reason.store(reason, Ordering::Release);
                record_failure(format!("Audio finalization failed: {e}"))?;
            }
            Ok(_) => durable_frames.store(worker_frames.load(Ordering::Acquire), Ordering::Release),
        }
        // Its extrema stay beside the take, for the next time it is drawn.
        drop(waveform);
        result
    }
}

struct Playback {
    stream: cpal::Stream,
    done: Arc<AtomicBool>,
    fade: Arc<AtomicBool>,
    faded: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
    xruns: Arc<AtomicU64>,
    worker: JoinHandle<io::Result<()>>,
    epoch: Arc<AtomicU64>,
    ready_epoch: Arc<AtomicU64>,
    commands: mpsc::Sender<PlaybackCommand>,
}
type PlaybackFrame = Option<(u64, [f32; MAX_CHANNELS])>;
pub(crate) type PlaybackPacket = (u64, PlaybackFrame);
pub(crate) struct PlaybackCommand {
    pub(crate) epoch: u64,
    pub(crate) at: u64,
    pub(crate) looping: Option<(u64, u64)>,
}

struct PlaybackOutput {
    consumer: rtrb::Consumer<PlaybackPacket>,
    epoch: Arc<AtomicU64>,
    ready_epoch: Arc<AtomicU64>,
    seen_epoch: u64,
    pending: Option<PlaybackPacket>,
    done: Arc<AtomicBool>,
    fade: Arc<AtomicBool>,
    faded: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
    xruns: Arc<AtomicU64>,
    mask: Vec<bool>,
    take_channels: usize,
    mapping: Option<Vec<Option<usize>>>,
    ramp: f32,
    /// One bit for each take track that is heard.
    audible: Arc<AtomicU64>,
    /// Follows `audible` over a few milliseconds, so that nothing clicks.
    levels: [f32; MAX_CHANNELS],
    /// A suggestion that is tried on one track, and whether it is heard.
    eq: Option<crate::take_eq::Player>,
    eq_on: Arc<AtomicBool>,
    /// A mix of the whole take instead of the plain sum.
    mix: Option<Box<MixPlayer>>,
    mix_on: Arc<AtomicBool>,
    underrun: bool,
}
/// Fills an output stream.
trait OutputSource: Send + 'static {
    fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, output: &mut [T]);
    fn note_delay(&mut self, _info: &cpal::OutputCallbackInfo) {}
    /// Counts what the driver reports as lost.
    fn dropouts(&self) -> Arc<AtomicU64> {
        Arc::default()
    }
}
impl OutputSource for (PlaybackOutput, Option<Mixdown>) {
    fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, output: &mut [T]) {
        match &mut self.1 {
            Some(mix) => self.0.render_mix(mix, output),
            None => self.0.render(output),
        }
    }
    fn dropouts(&self) -> Arc<AtomicU64> {
        self.0.xruns.clone()
    }
}
impl OutputSource for crate::live_insert::Engine {
    fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, output: &mut [T]) {
        self.render(output);
    }
    fn note_delay(&mut self, info: &cpal::OutputCallbackInfo) {
        let time = info.timestamp();
        let delay = time.playback.saturating_duration_since(time.callback);
        crate::live_insert::Engine::note_delay(self, delay);
    }
}
impl PlaybackOutput {
    fn is_audible(tracks: u64, track: usize) -> bool {
        (tracks >> track) & 1 == 1
    }
    /// Takes the next packet that belongs to `epoch`, within `budget`.
    fn fill_pending(&mut self, epoch: u64, budget: &mut usize) {
        if self.pending.is_some() {
            return;
        }
        while *budget > 0 {
            match self.consumer.pop() {
                Ok(packet) if packet.0 == epoch => {
                    self.pending = Some(packet);
                    break;
                }
                Ok(_) => *budget -= 1,
                Err(_) => break,
            }
        }
    }
    /// Moves the level of a track one frame on.
    fn follow(level: &mut f32, audible: bool) -> f32 {
        *level = if audible {
            (*level + 1.0 / 256.0).min(1.0)
        } else {
            (*level - 1.0 / 256.0).max(0.0)
        };
        *level
    }
    /// The sum of the tracks that are heard, one frame on.
    fn mixed_frame(&mut self, epoch: u64, audible: u64, budget: &mut usize) -> Mixed {
        self.fill_pending(epoch, budget);
        match self.pending.take().map(|(_, frame)| frame) {
            None => Mixed::Empty,
            Some(None) => Mixed::End,
            Some(Some((frame, mut samples))) => {
                self.position.store(frame + 1, Ordering::Release);
                if let Some(eq) = &mut self.eq {
                    let on = self.eq_on.load(Ordering::Acquire);
                    if let Some(sample) = samples.get_mut(eq.track) {
                        *sample = eq.next(*sample, on);
                    }
                }
                if let Some(mix) = &mut self.mix {
                    let levels = &mut self.levels[..self.take_channels];
                    for (track, level) in levels.iter_mut().enumerate() {
                        Self::follow(level, Self::is_audible(audible, track));
                    }
                    let whole = audible & mix.heard() == mix.heard();
                    let on = self.mix_on.load(Ordering::Acquire);
                    return Mixed::Frame(mix.next(&samples, &self.levels, whole, on));
                }
                let tracks = self.levels.iter_mut().zip(samples).take(self.take_channels);
                let sum = tracks
                    .enumerate()
                    .map(|(track, (level, sample))| {
                        sample * Self::follow(level, Self::is_audible(audible, track))
                    })
                    .sum();
                Mixed::Frame([sum; 2])
            }
        }
    }
    /// All tracks at equal level on the first two outputs.
    fn render_mix<T: cpal::SizedSample + cpal::FromSample<f32>>(
        &mut self,
        mix: &mut Mixdown,
        output: &mut [T],
    ) {
        output.fill(T::EQUILIBRIUM);
        let epoch = self.epoch.load(Ordering::Acquire);
        if self.seen_epoch != epoch {
            self.seen_epoch = epoch;
            self.pending = None;
            self.ramp = 0.0;
            self.underrun = false;
            mix.reset();
            if let Some(eq) = &mut self.eq {
                eq.reset();
            }
            if let Some(mix) = &mut self.mix {
                mix.reset();
            }
        }
        let audible = self.audible.load(Ordering::Acquire);
        let mut budget = 2048;
        for out in output.chunks_exact_mut(self.mask.len()) {
            if self.done.load(Ordering::Acquire) {
                self.faded.store(true, Ordering::Release);
                continue;
            }
            // Packets of another place are taken out while it is silent, too.
            self.fill_pending(epoch, &mut budget);
            if self.ready_epoch.load(Ordering::Acquire) != epoch
                || self.ended.load(Ordering::Acquire)
                || self.faded.load(Ordering::Acquire)
            {
                continue;
            }
            if self.ramp == 0.0 {
                for (track, level) in self.levels.iter_mut().enumerate() {
                    *level = f32::from(u8::from(Self::is_audible(audible, track)));
                }
            }
            match mix.next(|| self.mixed_frame(epoch, audible, &mut budget)) {
                Mixed::Frame(sample) => {
                    self.underrun = false;
                    if self.fade.load(Ordering::Acquire) {
                        self.ramp = (self.ramp - 1.0 / 256.0).max(0.0);
                        if self.ramp == 0.0 {
                            self.faded.store(true, Ordering::Release);
                        }
                    } else {
                        self.ramp = (self.ramp + 1.0 / 256.0).min(1.0);
                    }
                    if let [only] = out {
                        let value = (sample[0] + sample[1]) * 0.5 * self.ramp;
                        *only = T::from_sample(value.clamp(-1.0, 1.0 - f32::EPSILON));
                        continue;
                    }
                    for (o, sample) in out.iter_mut().zip(sample) {
                        let value = (sample * self.ramp).clamp(-1.0, 1.0 - f32::EPSILON);
                        *o = T::from_sample(value);
                    }
                }
                Mixed::End => {
                    self.ended.store(true, Ordering::Release);
                    self.faded.store(true, Ordering::Release);
                }
                Mixed::Empty => self.starve(),
            }
        }
    }
    /// Nothing came in time.
    fn starve(&mut self) {
        self.ramp = 0.0;
        if !self.underrun {
            self.xruns.fetch_add(1, Ordering::Relaxed);
            self.underrun = true;
        }
        if self.fade.load(Ordering::Acquire) {
            self.faded.store(true, Ordering::Release);
        }
    }
    fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, output: &mut [T]) {
        // Clear any incomplete frame as well as every frame after EOF/failure.
        output.fill(T::EQUILIBRIUM);
        let epoch = self.epoch.load(Ordering::Acquire);
        if self.seen_epoch != epoch {
            self.seen_epoch = epoch;
            self.pending = None;
            self.ramp = 0.0;
            self.underrun = false;
        }
        let audible = self.audible.load(Ordering::Acquire);
        // Discard old epochs even while paused or prebuffering. The queue is
        // bounded and each callback limits this work to avoid a realtime stall.
        let mut discard_budget = 2048;
        for out in output.chunks_exact_mut(self.mask.len()) {
            if self.done.load(Ordering::Acquire) {
                self.faded.store(true, Ordering::Release);
                continue;
            }
            self.fill_pending(epoch, &mut discard_budget);
            if (discard_budget == 0 && self.pending.is_none())
                || self.ready_epoch.load(Ordering::Acquire) != epoch
                || self.ended.load(Ordering::Acquire)
                || self.faded.load(Ordering::Acquire)
            {
                continue;
            }
            match self.pending.take().map(|(_, frame)| frame) {
                Some(None) => {
                    self.ended.store(true, Ordering::Release);
                    self.faded.store(true, Ordering::Release);
                }
                Some(Some((frame, samples))) => {
                    self.underrun = false;
                    if self.ramp == 0.0 {
                        for (track, level) in self.levels.iter_mut().enumerate() {
                            *level = f32::from(u8::from(Self::is_audible(audible, track)));
                        }
                    }
                    if self.fade.load(Ordering::Acquire) {
                        self.ramp = (self.ramp - 1.0 / 256.0).max(0.0);
                        if self.ramp == 0.0 {
                            self.faded.store(true, Ordering::Release);
                        }
                    } else {
                        self.ramp = (self.ramp + 1.0 / 256.0).min(1.0);
                    }
                    for (i, o) in out.iter_mut().enumerate() {
                        let track = self.mapping.as_ref().and_then(|m| m[i]).or_else(|| {
                            if self.mapping.is_none() && i < self.take_channels && self.mask[i] {
                                Some(i)
                            } else {
                                None
                            }
                        });
                        if let Some(track) = track.filter(|_| self.mask[i]) {
                            let level = Self::follow(
                                &mut self.levels[track],
                                Self::is_audible(audible, track),
                            );
                            let value = samples[track] * self.ramp * level;
                            *o = T::from_sample(
                                if matches!(
                                    T::FORMAT,
                                    cpal::SampleFormat::F32 | cpal::SampleFormat::F64
                                ) {
                                    value
                                } else {
                                    value.clamp(-1.0, 1.0 - f32::EPSILON)
                                },
                            );
                        }
                    }
                    self.position.store(frame + 1, Ordering::Release);
                }
                None => self.starve(),
            }
        }
    }
}

#[cfg(test)]
fn playback_worker(
    producer: rtrb::Producer<PlaybackPacket>,
    dir: PathBuf,
    manifest: TakeManifest,
    at: u64,
    looping: Option<(u64, u64)>,
    done: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
) -> io::Result<()> {
    let place = (dir, None);
    playback_worker_inner(producer, place, manifest, (at, looping), done, ready, None)
}

/// Fade the end of a region before wrapping, and the end of the take before
/// EOF. This avoids discontinuous sample jumps without changing the musical
/// loop length or dropping source frames.
pub(crate) fn edge_gain(at: u64, looping: Option<(u64, u64)>, frames: u64) -> f32 {
    let end = looping.map_or(frames, |(_, end)| end);
    let fade_frames = looping.map_or(256, |(start, end)| 256.min((end - start) / 2));
    if fade_frames == 0 {
        return 1.0;
    }
    let outgoing = ((end.saturating_sub(at + 1)) as f32 / fade_frames as f32).min(1.0);
    let incoming = looping.map_or(1.0, |(start, _)| {
        (at.saturating_sub(start) as f32 / fade_frames as f32).min(1.0)
    });
    outgoing.min(incoming)
}

/// `links` is the file that names the running plugins.
pub(crate) fn playback_worker_inner(
    mut producer: rtrb::Producer<PlaybackPacket>,
    (dir, links): (PathBuf, Option<PathBuf>),
    manifest: TakeManifest,
    initial: (u64, Option<(u64, u64)>),
    done: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    control: Option<(mpsc::Receiver<PlaybackCommand>, Arc<AtomicU64>)>,
) -> io::Result<()> {
    let audio_gain = crate::take_gain::linear(&manifest)? as f32;
    let capacity = producer.buffer().capacity();
    let mut plugins = PluginPlayback::new(&dir, links, &manifest, audio_gain, capacity);
    let (mut at, mut looping) = initial;
    let mut buffered = 0usize;
    let mut epoch = 0;
    let mut eof = false;
    let result = (|| -> io::Result<()> {
        let mut open: Option<(usize, BufReader<fs::File>, u64)> = None;
        while !done.load(Ordering::Acquire) {
            if let Some((commands, _)) = &control {
                while let Ok(command) = commands.try_recv() {
                    epoch = command.epoch;
                    at = command.at;
                    looping = command.looping;
                    buffered = 0;
                    eof = false;
                    plugins.look();
                }
            }
            if eof {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            if let Some((start, end)) = looping {
                // Before it there is only silence, since the start fades in.
                if at < start || at >= end {
                    at = start;
                }
            }
            if at >= manifest.frames {
                if producer.push((epoch, None)).is_ok() {
                    ready.store(true, Ordering::Release);
                    if let Some((_, ready_epoch)) = &control {
                        ready_epoch.store(epoch, Ordering::Release);
                        eof = true;
                    } else {
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            if plugins.active() {
                let (frames, next) = plugins.step(&mut producer, epoch, at, looping, buffered)?;
                buffered += frames;
                at = next;
                if buffered >= plugins.enough() {
                    ready.store(true, Ordering::Release);
                    if let Some((_, ready_epoch)) = &control {
                        ready_epoch.store(epoch, Ordering::Release);
                    }
                }
                continue;
            }
            if producer.is_full() {
                plugins.look();
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            let idx = manifest
                .segments
                .iter()
                .position(|s| at >= s.start_frame && at < s.start_frame + s.frames)
                .ok_or_else(|| error("missing segment"))?;
            if open.as_ref().is_none_or(|(i, _, _)| *i != idx) {
                let file = fs::File::open(dir.join(&manifest.segments[idx].file))?;
                open = Some((idx, BufReader::with_capacity(64 * 1024, file), u64::MAX));
            }
            let (_, f, next_frame) = open.as_mut().expect("playback segment opened above");
            if *next_frame != at {
                f.seek(SeekFrom::Start(
                    44 + (at - manifest.segments[idx].start_frame)
                        * u64::from(manifest.channels)
                        * 3,
                ))?;
            }
            let mut bytes = [0u8; MAX_CHANNELS * 3];
            f.read_exact(&mut bytes[..manifest.channels as usize * 3])?;
            *next_frame = at + 1;
            let mut samples = [0f32; MAX_CHANNELS];
            for (sample, b) in samples.iter_mut().zip(bytes.as_chunks::<3>().0.iter()) {
                let value = crate::pcm24_sample(b);
                *sample = (value as f32 / 8_388_608.0 * audio_gain).clamp(-1.0, 1.0);
            }
            let gain = edge_gain(at, looping, manifest.frames);
            for sample in &mut samples[..manifest.channels as usize] {
                *sample *= gain;
            }
            if producer.push((epoch, Some((at, samples)))).is_ok() {
                buffered += 1;
                if buffered >= 1024 {
                    ready.store(true, Ordering::Release);
                    if let Some((_, ready_epoch)) = &control {
                        ready_epoch.store(epoch, Ordering::Release);
                    }
                }
                at += 1;
            }
        }
        Ok(())
    })();
    if result.is_err() {
        done.store(true, Ordering::Release);
    }
    result
}

/// The output of live inserts. The stream goes first when this is dropped.
struct Inserts {
    _stream: cpal::Stream,
    live: LiveInserts,
}

pub struct RecorderService {
    /// Holds the lock of the playback.
    root: PathBuf,
    /// Hold the takes. New ones go to the first.
    folders: Vec<PathBuf>,
    selected: Option<String>,
    take: Option<String>,
    capture: Option<Recording>,
    prepared: Option<PreparedRecorder>,
    /// Single live input stream, kept alive while recording or monitoring.
    session: Option<CaptureSession>,
    monitor: Option<MonitorRuntime>,
    inserts: Option<Inserts>,
    /// How the last ones ended.
    ended_inserts: InsertStatus,
    insert_switch: InsertSwitch,
    last_error: Option<String>,
    last_frames: u64,
    last_xruns: u64,
    rate: Option<u32>,
    playback: Option<Playback>,
    position: u64,
    loop_range: Option<(u64, u64)>,
    paused: bool,
    playback_mask: Option<Vec<bool>>,
    playback_mapping: Option<Vec<Option<usize>>>,
    /// All tracks are heard as one sound, at the rate of the interface.
    listening: bool,
    track_eq: Option<TrackEq>,
    track_eq_on: Arc<AtomicBool>,
    mix: Option<MixPlan>,
    mix_on: Arc<AtomicBool>,
    mix_limited: Arc<Limited>,
    take_rate: Option<u32>,
    audible: Arc<AtomicU64>,
    selected_info: Option<DeviceInfo>,
    capture_sources: Vec<String>,
}
impl RecorderService {
    pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
        fs::create_dir_all(root.as_ref())?;
        Ok(Self::open(root))
    }
    /// Like [`Self::new`], without making the folder. One on a disk that is not
    /// connected must not be made anew on another.
    pub fn open(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_owned(),
            folders: vec![root.as_ref().to_owned()],
            selected: None,
            take: None,
            capture: None,
            prepared: None,
            session: None,
            monitor: None,
            inserts: None,
            ended_inserts: InsertStatus::default(),
            insert_switch: InsertSwitch::default(),
            last_error: None,
            last_frames: 0,
            last_xruns: 0,
            rate: None,
            playback: None,
            position: 0,
            loop_range: None,
            paused: false,
            playback_mask: None,
            playback_mapping: None,
            listening: false,
            track_eq: None,
            track_eq_on: Arc::default(),
            mix: None,
            mix_on: Arc::default(),
            mix_limited: Arc::default(),
            take_rate: None,
            audible: Arc::new(AtomicU64::new(u64::MAX)),
            selected_info: None,
            capture_sources: Vec::new(),
        }
    }
    /// Look for takes in these folders, and put new ones in the first.
    pub fn set_take_folders(&mut self, folders: Vec<PathBuf>) -> io::Result<()> {
        if folders.is_empty() {
            return Err(error("no recordings folder"));
        }
        self.ensure_no_device_in_use()?;
        self.folders = folders;
        Ok(())
    }
    /// The folder of a take. Of one that is nowhere, where it would be made.
    fn take_dir(&self, id: &str) -> PathBuf {
        crate::folder_of(&self.folders, id).join(id)
    }
    fn host() -> io::Result<cpal::Host> {
        #[cfg(target_os = "macos")]
        let id = cpal::HostId::CoreAudio;
        #[cfg(target_os = "windows")]
        let id = cpal::HostId::Asio;
        #[cfg(target_os = "linux")]
        let id = cpal::HostId::Alsa;
        cpal::host_from_id(id).map_err(error)
    }
    pub fn devices(&self) -> io::Result<Vec<DeviceInfo>> {
        #[cfg(target_os = "macos")]
        {
            crate::macos_devices::devices()
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let mut result = Vec::new();
            for d in Self::host()?.devices().map_err(error)? {
                let (Ok(id), Ok(desc)) = (d.id(), d.description()) else {
                    continue;
                };
                let input = d.default_input_config().ok();
                let output = d.default_output_config().ok();
                let Some(rate) = input
                    .as_ref()
                    .map(|c| c.sample_rate())
                    .or_else(|| output.as_ref().map(|c| c.sample_rate()))
                    .filter(|r| *r > 0)
                else {
                    continue;
                };
                let ins = max_channels_at(d.supported_input_configs().ok(), rate);
                let outs = if output.as_ref().is_some_and(|c| c.sample_rate() == rate) {
                    max_channels_at(d.supported_output_configs().ok(), rate)
                } else {
                    0
                };
                if ins > 0 || outs > 0 {
                    let id = id.to_string();
                    let name = match desc.name().trim() {
                        "" => id.clone(),
                        name => name.to_owned(),
                    };
                    result.push(DeviceInfo {
                        id,
                        name,
                        input_channels: ins,
                        output_channels: outs,
                        sample_rate: rate,
                    });
                }
            }
            Ok(result)
        }
    }
    fn ensure_no_device_in_use(&self) -> io::Result<()> {
        if self.capture.is_some()
            || self.prepared.is_some()
            || self.session.is_some()
            || self.monitor.is_some()
            || self.inserts.is_some()
            || self.playback.is_some()
        {
            return Err(error("stop transport before selecting a device"));
        }
        Ok(())
    }
    /// True while a take is recording or prepared, or playback is open.
    fn transport_busy(&self) -> bool {
        self.capture.is_some() || self.prepared.is_some() || self.playback.is_some()
    }
    fn selected_info(&self) -> io::Result<&DeviceInfo> {
        self.selected_info
            .as_ref()
            .ok_or_else(|| error("select a device first"))
    }
    pub fn select_device(&mut self, id: &str) -> io::Result<()> {
        self.ensure_no_device_in_use()?;
        let d = self
            .devices()?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| error("device not found"))?;
        self.select_discovered_device(d)
    }
    /// Select a device from a recent enumeration performed by the caller.
    /// Opening streams still validates that the device is present.
    pub fn select_discovered_device(&mut self, d: DeviceInfo) -> io::Result<()> {
        self.ensure_no_device_in_use()?;
        if d.sample_rate == 0 {
            return Err(error("invalid device sample rate"));
        }
        self.rate = Some(d.sample_rate);
        self.selected = Some(d.id.clone());
        self.selected_info = Some(d);
        self.capture_sources.clear();
        self.playback_mask = None;
        self.playback_mapping = None;
        self.listening = false;
        Ok(())
    }
    pub fn status(&self) -> RecorderStatus {
        let c = self.capture.as_ref();
        let stream_failure = self.session.as_ref().and_then(|s| {
            if !s.signal.failed.load(Ordering::Acquire) {
                return None;
            }
            Some(match s.signal.reason.load(Ordering::Acquire) {
                1 => "capture failed: audio callback channel layout changed; recover take".into(),
                3 => format!(
                    "capture device failed: {}; recover take",
                    s.signal.native_error_text()
                ),
                _ => "capture failed; recover take".into(),
            })
        });
        let recorder_failure = c.filter(|c| c.failed.load(Ordering::Relaxed)).map(|c| {
            match c.reason.load(Ordering::Acquire) {
                2 => "capture failed: capture queue overflow; recover take".into(),
                4 => "capture failed: recorder detach unconfirmed; recover take".into(),
                5 => "capture failed: recording clock could not be saved; recover take".into(),
                6 => "recording ended: disk full; take saved".into(),
                7 => DISK_FULL.into(),
                8 => DISK_FAILED.into(),
                _ => "capture writer failed; recover take".into(),
            }
        });
        let healthy = c.filter(|c| !c.failed.load(Ordering::Relaxed));
        let capture_warning = healthy.and_then(|c| c.signal.warning());
        RecorderStatus {
            selected_device_id: self.selected.clone(),
            selected_take_id: self.take.clone(),
            transport: if c.is_some() {
                "recording"
            } else if self.paused {
                "paused"
            } else if self.playback.as_ref().is_some_and(|p| {
                !p.ended.load(Ordering::Relaxed) && !p.done.load(Ordering::Relaxed)
            }) {
                "playing"
            } else {
                "stopped"
            }
            .into(),
            // Positions count frames of the take.
            sample_rate: if self.listening {
                self.take_rate
            } else {
                self.rate
            },
            recorded_frames: c.map_or(self.last_frames, |c| c.frames.load(Ordering::Relaxed)),
            position_frames: self
                .playback
                .as_ref()
                .map_or(self.position, |p| p.position.load(Ordering::Relaxed)),
            xruns: c.map_or(self.last_xruns, Recording::dropouts)
                + self
                    .playback
                    .as_ref()
                    .map_or(0, |p| p.xruns.load(Ordering::Relaxed)),
            live_peaks: match c {
                // A take reports the writer's batch peaks while input flows.
                Some(c) => (!c.failed.load(Ordering::Relaxed)
                    && !matches!(capture_warning, Some(CaptureWarning::NoFrames))
                    && c.frames.load(Ordering::Relaxed) > 0)
                    .then(|| {
                        c.peaks[..c.channels]
                            .iter()
                            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
                            .collect()
                    }),
                // Otherwise a running, healthy input stream (setup metering,
                // monitoring, or between takes) reports its held peaks.
                None => self
                    .session
                    .as_ref()
                    .filter(|s| s.playing() && !s.signal.failed.load(Ordering::Acquire))
                    .map(|s| s.input_peaks.read(s.channels)),
            },
            capture_sample_format: c.map(|c| c.sample_format.clone()),
            recording_clock: c.map(|c| {
                c.clock
                    .snapshot(
                        self.take.clone().unwrap_or_default(),
                        self.rate.unwrap_or(0),
                        c.frames.load(Ordering::Acquire),
                        c.failed.load(Ordering::Acquire),
                    )
                    .with_committed_frames(c.durable_frames.load(Ordering::Acquire))
            }),
            mix_limited: self
                .mix
                .as_ref()
                .filter(|_| self.playback.is_some() && self.listening)
                .map(|_| self.mix_limited.read()),
            capture_warning,
            error: if self
                .playback
                .as_ref()
                .is_some_and(|p| p.done.load(Ordering::Relaxed))
            {
                Some("playback device or worker failed".into())
            } else {
                stream_failure
                    .or(recorder_failure)
                    .or_else(|| self.last_error.clone())
            },
        }
    }

    /// Current state of the live input monitor, or its idle default. A failed
    /// input stream is reported even while the output worker is still alive.
    pub fn monitor_status(&self) -> MonitorStatus {
        overlay_input_failure(
            monitor_status(self.monitor.as_ref()),
            self.session.as_ref().map(|s| s.signal.as_ref()),
        )
    }

    /// Drop the input stream and its monitor output.
    fn close_session(&mut self) {
        self.close_inserts();
        self.monitor = None;
        if let Some(session) = self.session.take() {
            // Mark teardown before dropping so the error callback cannot
            // report an intentional stream close as a device failure.
            session.signal.closing.store(true, Ordering::Release);
            drop(session);
        }
    }

    /// A failed input stream with no take to protect is closed, so the next
    /// open starts a fresh device session instead of "reconfiguring" it.
    fn reopen_failed_session(&mut self, take_message: &str) -> io::Result<()> {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.signal.failed.load(Ordering::Acquire))
        {
            if self.capture.is_some() {
                return Err(error(take_message));
            }
            self.close_session();
        }
        Ok(())
    }

    /// Start (or reconfigure) the live input monitor. Uses the existing input
    /// stream when one is already open for recording, so monitoring never
    /// reopens the device or interrupts a take.
    pub fn start_monitor(&mut self, config: MonitorConfig) -> io::Result<()> {
        self.reopen_failed_session(
            "capture input failed; recover the take before starting monitoring",
        )?;
        if self.inserts.as_ref().is_some_and(|i| i.live.armed()) {
            // It must not play into what a live insert sends to the mixer.
            let output = crate::monitor::output_name(&config.output_device_id)?;
            if !crate::monitor::apart(&self.selected_info()?.name, &output) {
                return Err(error(crate::monitor::ON_INTERFACE));
            }
        }
        if let Some(runtime) = &self.monitor {
            // In-place gain/mute/routing changes must not reset the output or
            // hide an error from an active take.
            if runtime.configure(&config)? {
                return Ok(());
            }
            // The output identity changed: restart the output worker only.
            self.stop_monitor()?;
        }
        if self.session.is_none() {
            self.open_session_with(|_| {})?;
        }
        let (channels, rate) = {
            let session = self
                .session
                .as_ref()
                .ok_or_else(|| error("capture session unavailable"))?;
            (session.channels, session.rate)
        };
        let (runtime, tap) = MonitorRuntime::start(config, channels, rate)?;
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| error("capture session unavailable"))?;
        // The callback must be running before it can acknowledge the attach.
        // Any frames before the tap is attached are safely discarded.
        if let Err(e) = session.play() {
            drop(runtime);
            return Err(error(e));
        }
        if let Err(e) = session.attach_monitor(box_tap(tap)) {
            session.detach_monitor().ok();
            drop(runtime);
            return Err(e);
        }
        self.monitor = Some(runtime);
        if self.capture.is_none()
            && self
                .session
                .as_ref()
                .is_none_or(|s| !s.signal.failed.load(Ordering::Acquire))
        {
            self.last_error = None;
        }
        Ok(())
    }

    /// Open and run the selected input so `status().live_peaks` reports levels
    /// before recording. Reuses an open stream; never records or outputs audio.
    pub fn start_input_meter(&mut self) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("stop playback before metering inputs"));
        }
        self.reopen_failed_session("capture input failed; recover the take first")?;
        if self.session.is_none() {
            self.open_session_with(|_| {})?;
        }
        self.session
            .as_mut()
            .ok_or_else(|| error("capture session unavailable"))?
            .play()
    }

    /// The switch that turns all live inserts off at once, from any thread.
    pub fn set_insert_switch(&mut self, switch: InsertSwitch) {
        self.all_inserts_off();
        self.insert_switch = switch;
    }

    pub fn insert_status(&self) -> InsertStatus {
        match &self.inserts {
            Some(inserts) => inserts.live.status(),
            None => self.ended_inserts.clone(),
        }
    }

    /// Send one input through its plugins to one output of the same device.
    /// `stamp` is the count of the switch when the user asked for it.
    pub fn arm_insert(&mut self, request: &InsertRequest, stamp: u32) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("Stop playback before you turn on live inserts."));
        }
        let info = self.selected_info()?;
        if let Some(monitor) = &self.monitor {
            let output = monitor.status().output_name.unwrap_or_default();
            if !crate::monitor::apart(&info.name, &output) {
                return Err(error(crate::monitor::ON_INTERFACE));
            }
        }
        let (inputs, outputs) = (info.input_channels, info.output_channels);
        request.check(usize::from(inputs), usize::from(outputs))?;
        self.reopen_failed_session("The audio input failed. Stop the recording first.")?;
        let failed = self.inserts.as_ref().is_some_and(|i| i.live.failed());
        if self.capture.is_some() && (failed || self.inserts.is_none()) {
            // Opening an output restarts the input on some drivers.
            return Err(error(
                "Opening the outputs could interrupt the recording. Turn on a live insert before you record, or stop the recording first.",
            ));
        }
        if failed {
            self.close_inserts();
            // The input may have gone with the output.
            self.reopen_failed_session("The audio input failed.")?;
        }
        if self.inserts.is_none() {
            self.open_inserts(outputs)?;
            // The plugins are opened for the block of the device, so the answer
            // to this has to tell it.
            let start = Instant::now();
            while self.insert_status().block == 0 && start.elapsed() < Duration::from_millis(300) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let armed = match &self.inserts {
            Some(inserts) => inserts.live.arm(request, stamp),
            None => Err(error("The outputs are not open.")),
        };
        self.settle_inserts();
        armed
    }

    fn open_inserts(&mut self, outputs: u16) -> io::Result<()> {
        if self.session.is_none() {
            self.open_session_with(|_| {})?;
        }
        let selected = self.selected_info()?.id.clone();
        let list = self.root.join(PLUGIN_LINKS);
        let switch = self.insert_switch.clone();
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| error("The audio input is not open."))?;
        // It has to run to take the tap.
        session.play()?;
        let output_failed = Arc::new(AtomicBool::new(false));
        let rate = session.rate;
        let (live, engine, tap) = LiveInserts::open(InsertSetup {
            list,
            inputs: session.channels,
            outputs: usize::from(outputs),
            rate,
            together: cfg!(windows),
            exact: true,
            switch,
            input_failed: session.signal.failed.clone(),
            output_failed: output_failed.clone(),
        })?;
        let stream = Self::build_output_stream(&selected, rate, outputs, engine, output_failed)
            .map_err(|e| {
                let text = e.to_string();
                if text.contains("sample rate") {
                    return error(
                        "The outputs of this interface run at another sample rate than its inputs.",
                    );
                }
                error(format!(
                    "The outputs of this interface could not be opened: {text}"
                ))
            })?;
        stream.play().map_err(error)?;
        // First, so that it is cleaned up when the input does not answer.
        self.inserts = Some(Inserts {
            _stream: stream,
            live,
        });
        if let Err(e) = session.attach_insert(tap) {
            self.close_inserts();
            return Err(e);
        }
        Ok(())
    }

    pub fn disarm_insert(&mut self, input: usize) -> io::Result<()> {
        let result = match &self.inserts {
            Some(inserts) => inserts.live.disarm(input),
            None => {
                self.ended_inserts.returns.retain(|r| r.input != input);
                Ok(())
            }
        };
        self.settle_inserts();
        result
    }

    pub fn set_insert_level(&mut self, input: usize, db: f64) -> io::Result<()> {
        match &self.inserts {
            Some(inserts) => inserts.live.set_level(input, db),
            None => Err(error("This input is not on.")),
        }
    }

    /// The same as the switch, and closes the outputs if that is possible now.
    pub fn all_inserts_off(&mut self) {
        self.insert_switch.off();
        self.ended_inserts = InsertStatus::default();
        self.settle_inserts();
    }

    /// Outputs without a use are closed, but never under a running recording:
    /// they stay open and silent until it has ended.
    fn settle_inserts(&mut self) {
        let idle = self.inserts.as_ref().is_some_and(|i| !i.live.armed());
        if idle && self.capture.is_none() {
            self.close_inserts();
        }
    }

    /// Nothing is turned on again after this.
    fn close_inserts(&mut self) {
        let Some(inserts) = self.inserts.take() else {
            return;
        };
        inserts.live.hush();
        self.ended_inserts = InsertStatus {
            running: false,
            ..inserts.live.status()
        };
        drop(inserts);
        if let Some(session) = &mut self.session {
            if !session.signal.failed.load(Ordering::Acquire) {
                // Without the output the tap only runs into a full ring.
                let _ = session.detach_insert();
            }
        }
    }

    /// Stop monitoring only. Recording and the shared input stream continue.
    pub fn stop_monitor(&mut self) -> io::Result<()> {
        if self.monitor.take().is_none() {
            return Ok(());
        }
        if let Some(session) = &mut self.session {
            // A stalled callback may still own the tap. Report it rather than
            // stacking replacements; recording remains unaffected.
            session.detach_monitor()?;
        }
        Ok(())
    }
    pub fn take(&self, id: &str) -> io::Result<TakeManifest> {
        valid_id(id)?;
        read_manifest(self.take_dir(id))
    }
    pub fn takes(&self) -> io::Result<Vec<(String, TakeManifest)>> {
        crate::takes_in(&self.folders)
    }
    pub fn set_take_gain(&mut self, id: &str, db: f64) -> io::Result<()> {
        let db = crate::take_gain::validate_db(db)?;
        self.note_in_take(id, "audio_gain_db", serde_json::json!(db))
    }
    pub fn rename_take(&mut self, id: &str, name: &str) -> io::Result<()> {
        let name = crate::validate_take_name(name)?;
        self.note_in_take(id, "name", serde_json::json!(name))
    }
    /// Writes one value about a finished take. The audio stays as it is.
    fn note_in_take(&mut self, id: &str, key: &str, value: serde_json::Value) -> io::Result<()> {
        if self.transport_busy() {
            return Err(error(
                "stop recording, playback and monitoring before changing a take",
            ));
        }
        valid_id(id)?;
        let _guard = crate::playback_guard(&self.root)?;
        let dir = self.take_dir(id);
        crate::transfer::reject_link(&dir)?;
        crate::transfer::reject_link(&dir.join("manifest.json"))?;
        crate::transfer::reject_existing_link(&dir.join("manifest.tmp"))?;
        let mut manifest = read_manifest(&dir)?;
        if !manifest.complete {
            return Err(error("recover the take before changing it"));
        }
        manifest.metadata.insert(key.into(), value);
        crate::publish(&dir, &manifest)
    }
    pub fn delete_take(&mut self, id: &str) -> io::Result<()> {
        if self.transport_busy() {
            return Err(error("transport active"));
        }
        valid_id(id)?;
        if id.starts_with('.') || id.eq_ignore_ascii_case("transfers") {
            return Err(error("invalid take id"));
        }
        let _playback_guard = crate::playback_guard(&self.root)?;
        let dir = self.take_dir(id);
        crate::transfer::reject_link(&dir)?;
        crate::transfer::reject_link(&dir.join("manifest.json"))?;
        // Only remove a recognized take, never an arbitrary recorder directory.
        if !read_manifest(&dir)?.complete {
            drop(crate::lock_recording(&dir)?);
        }
        crate::live_waveform::cancel(&dir);
        fs::remove_dir_all(dir)?;
        if self.take.as_deref() == Some(id) {
            self.take = None;
            self.position = 0;
            self.loop_range = None;
            self.paused = false;
        }
        Ok(())
    }
    pub fn recover_take(&mut self, id: &str) -> io::Result<TakeManifest> {
        if self.transport_busy() {
            return Err(error("transport active"));
        }
        valid_id(id)?;
        if id.starts_with('.')
            || id.eq_ignore_ascii_case("transfers")
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(error("invalid take id"));
        }
        // Refuse active or orphaned playback before changing any take files.
        let _playback_guard = crate::playback_guard(&self.root)?;
        let dir = self.take_dir(id);
        crate::transfer::reject_link(&dir)?;
        crate::transfer::reject_link(&dir.join("manifest.json"))?;
        // A recorder that lost its host still finishes its take by itself.
        let _recording = crate::lock_recording(&dir)?;
        let checkpoint = read_manifest(&dir)?;
        if checkpoint.complete {
            return Err(error("take is already complete"));
        }
        crate::transfer::reject_existing_link(&dir.join("manifest.tmp"))?;
        // Preflight every segment before truncating any file.
        for segment in &checkpoint.segments {
            let path = dir.join(&segment.file);
            crate::transfer::reject_link(&path)?;
            let mut file = fs::File::open(&path)?;
            let expected =
                crate::HEADER_BYTES + segment.frames * u64::from(checkpoint.channels) * 3;
            let mut magic = [0_u8; 4];
            if !file.metadata()?.is_file() || file.metadata()?.len() < expected {
                return Err(error("segment shorter than checkpoint"));
            }
            file.read_exact(&mut magic)?;
            if &magic != b"RIFF" {
                return Err(error("invalid WAV segment"));
            }
        }
        let mut manifest = recover(&dir)?;
        if let Err(e) = crate::annotations::recover_tails(&dir) {
            eprintln!("the markers of a recovered take are not complete: {e}");
        }
        // Nothing says how much of these reached the disk. The audio does.
        crate::live_waveform::discard(&dir);
        manifest.complete = true;
        crate::publish(&dir, &manifest)?;
        Ok(manifest)
    }
    /// Build the single input stream shared by recording and monitoring.
    /// This may block in the native driver and runs on the owning helper.
    fn open_session_with(&mut self, mut progress: impl FnMut(&str)) -> io::Result<()> {
        let selected = self
            .selected
            .as_ref()
            .ok_or_else(|| error("select a device first"))?
            .clone();
        progress("enumerating_input_device");
        let device = Self::host()?
            .devices()
            .map_err(error)?
            .find(|d| d.id().is_ok_and(|i| i.to_string() == selected))
            .ok_or_else(|| error("selected device disconnected"))?;
        progress("reading_input_configuration");
        let default = device.default_input_config().map_err(error)?;
        let rate = default.sample_rate();
        let selected_info = self.selected_info()?;
        let channels = selected_info.input_channels;
        ChannelLayout::new(channels)?;
        if rate == 0 || rate != selected_info.sample_rate {
            return Err(error(
                "device sample rate changed; refresh and select the interface again",
            ));
        }
        #[cfg(windows)]
        if default.channels() != channels {
            return Err(error(
                "ASIO input layout changed; refresh and select the interface again",
            ));
        }
        progress("reading_supported_input_formats");
        let configs = device.supported_input_configs().map_err(error)?;
        let supported = best_config(configs, channels, rate).ok_or_else(|| {
            error("device does not support capture with this layout at its current sample rate")
        })?;
        let sample_format = supported.sample_format();
        let config = supported.with_sample_rate(rate).config();

        let (control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, retired_rx) = rtrb::RingBuffer::new(8);
        let signal = Arc::new(StreamSignal {
            closing: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
            reason: Arc::new(AtomicU32::new(0)),
            native_error: Arc::new(std::sync::Mutex::new(None)),
            xruns: Arc::new(AtomicU64::new(0)),
        });
        let input_peaks = InputPeaks::new();
        let mut callback = CaptureCallback {
            channels: channels as usize,
            rate,
            input_peaks: input_peaks.clone(),
            control_rx,
            retired_tx,
            signal: signal.clone(),
            recorder: None,
            monitor: None,
            insert: None,
            pending_retired: None,
        };
        let err_closing = signal.closing.clone();
        let err_reason = signal.reason.clone();
        let err_failed = signal.failed.clone();
        let err_detail = signal.native_error.clone();
        let err_xruns = signal.xruns.clone();
        macro_rules! build_input {
            ($sample:ty) => {
                device
                    .build_input_stream(
                        config,
                        move |data: &[$sample], info: &cpal::InputCallbackInfo| {
                            callback.note_delay(info);
                            callback.process(data);
                        },
                        move |e| {
                            if err_closing.load(Ordering::Acquire) {
                                return;
                            }
                            if e.kind() == cpal::ErrorKind::Xrun {
                                err_xruns.fetch_add(1, Ordering::Relaxed);
                            }
                            if !ends_stream(&e) {
                                return;
                            }
                            *err_detail.lock().unwrap() = Some(e.to_string());
                            err_reason.store(3, Ordering::Release);
                            err_failed.store(true, Ordering::Release);
                        },
                        None,
                    )
                    .map_err(error)
            };
        }
        progress("building_input_stream");
        let stream = pcm_stream!(sample_format, build_input)?;
        let sample_format = format!("{sample_format:?}");
        self.session = Some(CaptureSession::new(
            stream,
            signal,
            input_peaks,
            channels as usize,
            rate,
            sample_format,
            control_tx,
            retired_rx,
        ));
        Ok(())
    }

    /// Prepare a recorder queue. Reuses an existing live input stream, so a
    /// monitor-only session never reopens the device when recording starts.
    /// This operation may block in the native driver in an owned helper.
    pub fn prepare_capture_with(&mut self, mut progress: impl FnMut(&str)) -> io::Result<()> {
        if self.transport_busy() {
            return Err(error("transport active"));
        }
        if self.session.is_none() {
            self.open_session_with(&mut progress)?;
        }
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| error("capture session unavailable"))?;
        let (producer, consumer) = rtrb::RingBuffer::<i32>::new(
            session.rate as usize * session.channels * QUEUE_SECS,
        );
        self.prepared = Some(PreparedRecorder {
            producer,
            consumer,
            channels: session.channels,
            rate: session.rate,
            sample_format: session.sample_format.clone(),
        });
        Ok(())
    }

    /// Commit a prepared stream to a new take with an optional user-facing
    /// take name and channel names.
    pub fn commit_capture_with_channels_progress(
        &mut self,
        id: &str,
        name: Option<&str>,
        channel_names: Option<&[String]>,
        mut progress: impl FnMut(&str),
    ) -> io::Result<()> {
        let (channels, rate) = self
            .prepared
            .as_ref()
            .map(|prepared| (prepared.channels, prepared.rate))
            .ok_or_else(|| error("capture not prepared"))?;
        let names = crate::validate_channel_names(channel_names, channels as u16)?;
        valid_id(id)?;
        // It would end at its first look at the disk.
        let folder = &self.folders[0];
        if crate::available_storage_bytes(folder)
            .is_ok_and(|free| free < storage_reserve(rate, channels))
        {
            return Err(error(NO_ROOM));
        }
        let waveform_dir = folder.join(id);
        let name = name.map(crate::validate_take_name).transpose()?;
        let PreparedRecorder {
            producer,
            consumer,
            channels,
            rate,
            sample_format,
        } = self
            .prepared
            .take()
            .ok_or_else(|| error("capture not prepared"))?;
        let layout = ChannelLayout::new(channels as u16)?;
        let input_signal = self
            .session
            .as_ref()
            .ok_or_else(|| error("capture session unavailable"))?
            .signal
            .clone();
        progress("creating_take_manifest");
        let mut writer = TakeWriter::create_with_layout_name_and_channels(
            &waveform_dir,
            rate,
            capture_segment_frames(rate, layout),
            layout,
            name,
            if channel_names.is_some() {
                Some(&names)
            } else {
                None
            },
        )
        .map_err(folder_error)?;
        // From here on the folder is this start's own.
        writer.note_capture_format(&sample_format);
        if let Err(e) = writer.set_capture_sources(&self.capture_sources) {
            drop(writer);
            let _ = crate::discard_unstarted(&waveform_dir);
            return Err(e);
        }
        // Some disks know no locks. That is no reason not to record.
        let lock = crate::lock_recording(&waveform_dir)
            .map_err(|e| eprintln!("the take is recorded without a lock: {e}"))
            .ok();
        let stream_xruns = {
            let dropouts = input_signal.xruns.clone();
            let before = dropouts.load(Ordering::Relaxed);
            (dropouts, before)
        };
        let signal = Arc::new(InputSignal::new());
        let done = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let reason = Arc::new(AtomicU32::new(0));
        let xruns = Arc::new(AtomicU64::new(0));
        let frames = Arc::new(AtomicU64::new(0));
        let durable_frames = Arc::new(AtomicU64::new(0));
        let worker_durable_frames = durable_frames.clone();
        let peaks = Arc::new(std::array::from_fn(|_| AtomicU32::new(0)));
        let worker_done = done.clone();
        let worker_failed = failed.clone();
        let worker_frames = frames.clone();
        let worker_peaks = peaks.clone();
        let worker_signal = signal.clone();
        let worker_reason = reason.clone();
        let clock = Arc::new(crate::annotations::SampleClock::default());
        let worker_clock = clock.clone();
        let worker = thread::spawn(move || {
            CaptureWriter {
                lock,
                clock: worker_clock,
                durable_frames: worker_durable_frames,
                writer,
                consumer,
                worker_done,
                worker_failed,
                worker_reason,
                worker_frames,
                worker_peaks,
                worker_signal,
                input_signal,
                waveform_dir,
                rate,
                channels,
            }
            .run()
        });
        progress("starting_input_stream");
        // Start the no-frame grace interval at commit, not device preparation.
        signal.note_input();
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| error("capture session unavailable"))?;
        // Start the callback first: a stopped stream cannot acknowledge the
        // attach command. Frames before the recorder is attached are dropped.
        let attached = match session.play() {
            Err(e) => Err(error(e)),
            Ok(()) => session
                .attach_recorder(
                    producer,
                    RecorderSignal {
                        clock: clock.clone(),
                        failed: failed.clone(),
                        reason: reason.clone(),
                        xruns: xruns.clone(),
                        input: signal.clone(),
                    },
                )
                .inspect_err(|_| {
                    session.detach_recorder().ok();
                }),
        };
        if let Err(e) = attached {
            failed.store(true, Ordering::Release);
            reason.store(4, Ordering::Release);
            done.store(true, Ordering::Release);
            let _ = worker.join();
            if frames.load(Ordering::Acquire) == 0 {
                if let Err(e) = crate::discard_unstarted(&self.take_dir(id)) {
                    eprintln!("the take that did not start stays: {e}");
                }
            }
            return Err(e);
        }
        self.take = Some(id.to_owned());
        self.rate = Some(rate);
        self.last_error = None;
        self.capture = Some(Recording {
            clock,
            done,
            failed,
            reason,
            xruns,
            stream_xruns,
            frames,
            durable_frames,
            peaks,
            signal,
            channels,
            sample_format,
            worker,
        });
        Ok(())
    }

    /// Record a manual or source-observed event for this active take only.
    /// A future frame returns WouldBlock, allowing ingestion to retain the event
    /// while the writer catches up. Never clamp to the current written frame.
    pub fn append_recording_annotation(
        &self,
        annotation: crate::annotations::Annotation,
    ) -> io::Result<crate::annotations::AppendOutcome> {
        let c = self
            .capture
            .as_ref()
            .ok_or_else(|| error("recording is not active"))?;
        if self.take.as_deref() != Some(annotation.take_id.as_str()) {
            return Err(error("annotation take mismatch"));
        }
        let dir = self.take_dir(&annotation.take_id);
        // Retries remain valid even if the stream failed after the first append.
        if let Ok(journal) = crate::annotations::Journal::read(&dir) {
            if let Some(old) = journal
                .annotations
                .iter()
                .find(|e| e.event_id == annotation.event_id)
            {
                if old != &annotation {
                    return Err(error("event_id reused with different annotation"));
                }
                return Ok(crate::annotations::AppendOutcome {
                    annotation,
                    duplicate: true,
                    preserved_torn_tail: None,
                });
            }
        }
        if c.failed.load(Ordering::Acquire)
            || self
                .session
                .as_ref()
                .is_some_and(|s| s.signal.failed.load(Ordering::Acquire))
        {
            return Err(error(
                "capture failed; no new event can be aligned across an audio gap",
            ));
        }
        if annotation.frame >= c.durable_frames.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock,"annotation frame pending audio writer; retain event and retry after frames advance"));
        }
        crate::annotations::append_annotation(
            &dir,
            annotation,
            c.durable_frames.load(Ordering::Acquire),
            &[],
            true,
        )
    }

    /// Set provider-native identities for each captured interface channel.
    /// An empty list explicitly records unknown provenance.
    pub fn set_capture_sources(&mut self, sources: Vec<String>) -> io::Result<()> {
        if self.capture.is_some() || self.playback.is_some() {
            return Err(error("transport active"));
        }
        let channels = self.selected_info()?.input_channels;
        crate::validate_capture_sources(&sources, channels)?;
        self.capture_sources = sources;
        Ok(())
    }

    pub fn start_recording(&mut self, id: &str) -> io::Result<()> {
        valid_id(id)?;
        self.prepare_capture_with(|_| {})?;
        self.commit_capture_with_channels_progress(id, None, None, |_| {})
    }

    /// Finish the current take without closing the shared input stream or
    /// stopping the monitor. A following `start_recording` reuses the stream.
    pub fn stop_recording(&mut self) -> io::Result<()> {
        // A prepared-but-uncommitted queue was never attached to the callback.
        self.prepared = None;
        let stream_failed = self
            .session
            .as_ref()
            .is_some_and(|s| s.signal.failed.load(Ordering::Acquire));
        let failure = self
            .capture
            .as_ref()
            .filter(|c| {
                stream_failed
                    || c.failed.load(Ordering::Acquire) && c.reason.load(Ordering::Acquire) != 0
            })
            .and_then(|_| self.status().error);
        let Some(c) = self.capture.take() else {
            return Ok(());
        };
        if let Some(message) = failure {
            self.last_error = Some(message);
        }
        if stream_failed {
            // A lost interface calls back no more, so it cannot hand the queue
            // over. Closing the stream takes it away as well.
            c.failed.store(true, Ordering::Release);
            self.close_session();
        } else if let Some(session) = &mut self.session {
            if let Err(e) = session.detach_recorder() {
                // Never publish a complete take if the callback still owns a
                // producer that could write after the worker has finished.
                c.failed.store(true, Ordering::Release);
                c.reason.store(4, Ordering::Release);
                // The stream's control state is unconfirmed. Reopen only after
                // this take is closed, rather than presenting a live monitor.
                session.signal.reason.store(4, Ordering::Release);
                session.signal.failed.store(true, Ordering::Release);
                self.last_error = Some(e.to_string());
            }
        }
        c.done.store(true, Ordering::Release);
        let result = match c.worker.join() {
            Ok(result) => result,
            Err(_) => {
                if let Some(id) = &self.take {
                    crate::annotations::record_capture_failure(
                        &self.take_dir(id),
                        "Capture worker panicked; continuity and finalization unconfirmed",
                        c.durable_frames.load(Ordering::Acquire),
                    )?;
                }
                return Err(error("capture worker panicked"));
            }
        };
        self.last_frames = c.frames.load(Ordering::Relaxed);
        self.last_xruns = dropouts(&c.xruns, &c.stream_xruns);
        self.settle_inserts();
        if let Err(e) = result {
            // The disk can turn out to be full or gone at the very end.
            match c.reason.load(Ordering::Acquire) {
                7 => self.last_error = Some(DISK_FULL.into()),
                8 => self.last_error = Some(DISK_FAILED.into()),
                _ => {}
            }
            self.last_error.get_or_insert_with(|| e.to_string());
            return Err(e);
        }
        Ok(())
    }

    fn stop_playback(&mut self) -> io::Result<()> {
        if let Some(p) = self.playback.take() {
            p.fade.store(true, Ordering::Release);
            for _ in 0..100 {
                if p.faded.load(Ordering::Acquire)
                    || p.ended.load(Ordering::Acquire)
                    || p.done.load(Ordering::Acquire)
                {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            let failed = p.done.load(Ordering::Acquire);
            drop(p.stream);
            p.done.store(true, Ordering::Release);
            self.position = p.position.load(Ordering::Acquire);
            self.last_xruns += p.xruns.load(Ordering::Relaxed);
            let result = p
                .worker
                .join()
                .map_err(|_| error("playback worker panicked"))?;
            if let Err(e) = result {
                self.last_error = Some(e.to_string());
                return Err(e);
            }
            if failed {
                let e = error("playback device failed");
                self.last_error = Some(e.to_string());
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn set_playback_mask(&mut self, mask: Vec<bool>) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("transport active"));
        }
        let count = self.selected_info()?.output_channels as usize;
        ChannelLayout::new(count as u16)?;
        if mask.len() != count {
            return Err(error("output mask length differs from device channels"));
        }
        self.playback_mask = Some(mask);
        Ok(())
    }
    /// Which take tracks are heard, also while playing. The rest play silence.
    pub fn set_audible_tracks(&mut self, tracks: &[bool]) -> io::Result<()> {
        if tracks.is_empty() || tracks.len() > MAX_CHANNELS {
            return Err(error("invalid track list"));
        }
        let bits = tracks
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .fold(0, |bits, (track, _)| bits | 1u64 << track);
        self.audible.store(bits, Ordering::Release);
        Ok(())
    }
    /// Map each take track to a distinct zero-based output channel.
    pub fn set_playback_mapping(&mut self, mapping: Vec<Option<usize>>) -> io::Result<()> {
        let outputs = self.selected_info()?.output_channels as usize;
        if self.playback.is_some()
            || mapping.is_empty()
            || mapping.len() > 64
            || mapping.iter().flatten().any(|&n| n >= outputs)
        {
            return Err(error("invalid output mapping"));
        }
        let mut seen = std::collections::HashSet::new();
        if !mapping.iter().flatten().all(|n| seen.insert(*n)) || seen.is_empty() {
            return Err(error("output channels must be unique"));
        }
        self.playback_mapping = Some(mapping);
        Ok(())
    }
    /// Filters to try on one track while a take is listened to.
    pub fn set_track_eq(&mut self, eq: Option<TrackEq>) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("transport active"));
        }
        self.track_eq = eq;
        Ok(())
    }
    /// Whether these filters are heard, also while playing.
    pub fn set_track_eq_on(&self, on: bool) {
        self.track_eq_on.store(on, Ordering::Release);
    }
    /// A mix to hear while a take is listened to.
    pub fn set_mix(&mut self, mix: Option<MixPlan>) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("transport active"));
        }
        self.mix = mix;
        Ok(())
    }
    /// Whether it is heard, or the sound before it, also while playing.
    pub fn set_mix_on(&self, on: bool) {
        self.mix_on.store(on, Ordering::Release);
    }
    /// Play all tracks as one sound on the first two outputs, whatever the rate
    /// of the interface, instead of each track on an output of its own.
    pub fn listen(&mut self) -> io::Result<()> {
        if self.playback.is_some() {
            return Err(error("transport active"));
        }
        self.listening = true;
        Ok(())
    }
    pub fn load_take(&mut self, id: &str) -> io::Result<TakeManifest> {
        valid_id(id)?;
        if self.transport_busy() {
            return Err(error("transport active"));
        }
        let m = crate::transfer::validate_recording(&self.take_dir(id))?;
        self.take = Some(id.to_owned());
        self.take_rate = Some(m.sample_rate);
        self.position = 0;
        self.loop_range = None;
        self.paused = false;
        Ok(m)
    }
    fn fade_playback(&self) -> io::Result<()> {
        let p = self
            .playback
            .as_ref()
            .ok_or_else(|| error("playback is not active"))?;
        p.fade.store(true, Ordering::Release);
        for _ in 0..100 {
            if p.faded.load(Ordering::Acquire) || p.ended.load(Ordering::Acquire) {
                return Ok(());
            }
            if p.done.load(Ordering::Acquire) {
                return Err(error("playback device or worker failed"));
            }
            thread::sleep(Duration::from_millis(1));
        }
        // Never mutate mixer routing while output has not confirmed silence.
        Err(error("playback output did not confirm silence"))
    }
    pub fn pause(&mut self) -> io::Result<()> {
        self.fade_playback()?;
        self.paused = true;
        Ok(())
    }
    fn reposition_playback(&mut self, frame: u64) -> io::Result<()> {
        let resume = !self.paused
            && self.playback.as_ref().is_some_and(|p| {
                !p.ended.load(Ordering::Acquire) && !p.done.load(Ordering::Acquire)
            });
        self.fade_playback()?;
        // A failed command or prefetch must remain visibly paused and silent.
        self.paused = true;
        let result = (|| {
            let p = self.playback.as_ref().unwrap();
            let epoch = p.epoch.fetch_add(1, Ordering::AcqRel) + 1;
            p.commands
                .send(PlaybackCommand {
                    epoch,
                    at: frame,
                    looping: self.loop_range,
                })
                .map_err(|_| error("playback worker stopped"))?;
            p.position.store(frame, Ordering::Release);
            p.ended.store(false, Ordering::Release);
            for _ in 0..1000 {
                if p.ready_epoch.load(Ordering::Acquire) == epoch {
                    if resume {
                        p.fade.store(false, Ordering::Release);
                        p.faded.store(false, Ordering::Release);
                    }
                    return Ok(());
                }
                if p.done.load(Ordering::Acquire) {
                    return Err(error("playback device or worker failed"));
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(error("playback prefetch timed out"))
        })();
        match &result {
            Ok(()) => {
                self.paused = !resume;
                self.last_error = None;
            }
            Err(error) => self.last_error = Some(error.to_string()),
        }
        result
    }
    pub fn seek(&mut self, frame: u64) -> io::Result<()> {
        let id = self.take.as_ref().ok_or_else(|| error("no take loaded"))?;
        let m = read_manifest(self.take_dir(id))?;
        if frame > m.frames {
            return Err(error("seek beyond end of take"));
        }
        if self.playback.is_some() {
            self.reposition_playback(frame)?;
        }
        self.position = frame;
        Ok(())
    }
    pub fn set_loop(&mut self, start: u64, end: u64, enabled: bool) -> io::Result<()> {
        let id = self.take.as_ref().ok_or_else(|| error("no take loaded"))?;
        let m = read_manifest(self.take_dir(id))?;
        if enabled && (start >= end || end > m.frames) {
            return Err(error("invalid loop range"));
        }
        self.loop_range = if enabled { Some((start, end)) } else { None };
        if let Some(p) = &self.playback {
            self.reposition_playback(p.position.load(Ordering::Acquire))?;
        }
        Ok(())
    }
    fn build_output_stream(
        device_id: &str,
        sample_rate: u32,
        channels: u16,
        mut output: impl OutputSource,
        done: Arc<AtomicBool>,
    ) -> io::Result<cpal::Stream> {
        let device = Self::host()?
            .devices()
            .map_err(error)?
            .find(|d| d.id().is_ok_and(|i| i.to_string() == device_id))
            .ok_or_else(|| error("selected device disconnected"))?;
        let dropouts = output.dropouts();
        ChannelLayout::new(channels)?;
        #[cfg(target_os = "macos")]
        let config = {
            let info = crate::macos_devices::devices()?
                .into_iter()
                .find(|info| info.id == device_id)
                .ok_or_else(|| error("selected device disconnected"))?;
            validate_playback_config(info.output_channels, info.sample_rate, sample_rate)?;
            if info.output_channels != channels {
                return Err(error("device output layout changed"));
            }
            cpal::StreamConfig {
                channels,
                sample_rate,
                buffer_size: cpal::BufferSize::Default,
            }
        };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let default = device.default_output_config().map_err(error)?;
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let current = default.sample_rate();
        #[cfg(windows)]
        if default.channels() != channels {
            return Err(error(
                "ASIO output layout changed; refresh and select the interface again",
            ));
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if current != sample_rate {
            return Err(error("device sample rate differs from take"));
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let configs = device.supported_output_configs().map_err(error)?;
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let supported = best_config(configs, channels, current).ok_or_else(|| {
            error("device does not support playback with this layout at take rate")
        })?;
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let sample_format = supported.sample_format();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let config = supported.with_sample_rate(current).config();
        #[cfg(target_os = "macos")]
        let sample_format = cpal::SampleFormat::F32;
        macro_rules! build_output {
            ($sample:ty) => {
                device
                    .build_output_stream(
                        config,
                        move |data: &mut [$sample], info: &cpal::OutputCallbackInfo| {
                            output.note_delay(info);
                            output.fill(data);
                        },
                        move |e| {
                            if e.kind() == cpal::ErrorKind::Xrun {
                                dropouts.fetch_add(1, Ordering::Relaxed);
                            }
                            if ends_stream(&e) {
                                done.store(true, Ordering::Release);
                            }
                        },
                        None,
                    )
                    .map_err(error)
            };
        }
        pcm_stream!(sample_format, build_output)
    }

    /// Probe an output and invoke `built` after construction, before dropping the stream.
    pub fn probe_output_with(
        device_id: &str,
        sample_rate: u32,
        built: impl FnOnce(),
    ) -> io::Result<()> {
        let info = Self::new(std::env::temp_dir())?
            .devices()?
            .into_iter()
            .find(|d| d.id == device_id)
            .ok_or_else(|| error("device not found"))?;
        let (_producer, consumer) = rtrb::RingBuffer::<PlaybackPacket>::new(1);
        let done = Arc::new(AtomicBool::new(false));
        let output = PlaybackOutput {
            consumer,
            epoch: Arc::new(AtomicU64::new(0)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            seen_epoch: 0,
            pending: None,
            done: done.clone(),
            fade: Arc::new(AtomicBool::new(false)),
            faded: Arc::new(AtomicBool::new(false)),
            ended: Arc::new(AtomicBool::new(false)),
            position: Arc::new(AtomicU64::new(0)),
            xruns: Arc::new(AtomicU64::new(0)),
            mask: vec![false; info.output_channels as usize],
            take_channels: 0,
            mapping: None,
            ramp: 0.0,
            audible: Arc::new(AtomicU64::new(0)),
            levels: [0.0; MAX_CHANNELS],
            eq: None,
            eq_on: Arc::default(),
            mix: None,
            mix_on: Arc::default(),
            underrun: false,
        };
        let channels = info.output_channels;
        let output = (output, None);
        let stream = Self::build_output_stream(device_id, sample_rate, channels, output, done)?;
        built();
        drop(stream);
        Ok(())
    }
    /// Build and prebuffer the selected take with the device running silently.
    /// Call before mixer routing changes, then `play` to fade audio in.
    pub fn prepare_playback(&mut self) -> io::Result<()> {
        if let Some(p) = &self.playback {
            if p.done.load(Ordering::Acquire) {
                return Err(error("playback device or worker failed"));
            }
            return Ok(());
        }
        if self.capture.is_some() || self.prepared.is_some() {
            return Err(error("transport active"));
        }
        if self.inserts.as_ref().is_some_and(|i| i.live.armed()) {
            return Err(error("Turn off the live inserts before playback."));
        }
        if self.session.is_some() || self.monitor.is_some() {
            return Err(error("stop capture and monitoring before playback"));
        }
        let id = self.take.as_ref().ok_or_else(|| error("no take loaded"))?;
        let dir = self.take_dir(id);
        // Recheck even on resume. A damaged later segment must fail before
        // a new stream can emit audio from the earlier segments.
        let manifest = crate::transfer::validate_take(&dir)?;
        // A stopped/paused helper may already have reaped its ended stream.
        // Use the actual take length so replay also works after that cleanup.
        if manifest.frames > 0 && self.position >= manifest.frames {
            self.position = 0;
        }
        let selected = self
            .selected
            .as_ref()
            .ok_or_else(|| error("select a device first"))?;
        let outputs = self.selected_info()?.output_channels as usize;
        ChannelLayout::new(outputs as u16)?;
        let mask = self
            .playback_mask
            .clone()
            .unwrap_or_else(|| vec![true; outputs]);
        if self
            .playback_mapping
            .as_ref()
            .is_some_and(|m| m.len() != manifest.channels as usize)
        {
            return Err(error("mapping must include every take track"));
        }
        if mask.len() != outputs
            || (self.playback_mapping.is_none()
                && !self.listening
                && manifest.channels as usize > outputs)
        {
            return Err(error(
                "take channels exceed device outputs or mask length differs",
            ));
        }
        let (rate, mix) = if self.listening {
            let rate = self.selected_info()?.sample_rate;
            (rate, Some(Mixdown::new(manifest.sample_rate, rate)?))
        } else {
            (manifest.sample_rate, None)
        };
        let eq = match self.track_eq.as_ref().filter(|_| self.listening) {
            Some(eq) => Some(crate::take_eq::Player::new(eq, manifest.sample_rate)?),
            None => None,
        };
        let mix_player = match self.mix.as_ref().filter(|_| self.listening) {
            Some(plan) => {
                self.mix_limited = Arc::default();
                Some(Box::new(MixPlayer::new(
                    plan,
                    usize::from(manifest.channels),
                    manifest.sample_rate,
                    crate::take_gain::linear(&manifest)?,
                    self.mix_limited.clone(),
                )?))
            }
            None => None,
        };
        let (producer, consumer) =
            rtrb::RingBuffer::<PlaybackPacket>::new((manifest.sample_rate as usize / 4).max(2048));
        let done = Arc::new(AtomicBool::new(false));
        let position = Arc::new(AtomicU64::new(self.position));
        let xruns = Arc::new(AtomicU64::new(0));
        let fade = Arc::new(AtomicBool::new(true));
        let faded = Arc::new(AtomicBool::new(true));
        let epoch = Arc::new(AtomicU64::new(0));
        let ready_epoch = Arc::new(AtomicU64::new(u64::MAX));
        let (commands, receiver) = mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let output = PlaybackOutput {
            consumer,
            epoch: epoch.clone(),
            ready_epoch: ready_epoch.clone(),
            seen_epoch: 0,
            pending: None,
            done: done.clone(),
            fade: fade.clone(),
            faded: faded.clone(),
            ended: ended.clone(),
            position: position.clone(),
            xruns: xruns.clone(),
            mask,
            take_channels: manifest.channels as usize,
            mapping: self.playback_mapping.as_ref().map(|mapping| {
                let mut inverted = vec![None; outputs];
                for (track, output) in mapping.iter().enumerate() {
                    if let Some(output) = output {
                        inverted[*output] = Some(track);
                    }
                }
                inverted
            }),
            ramp: 0.0,
            audible: self.audible.clone(),
            levels: [0.0; MAX_CHANNELS],
            eq,
            eq_on: self.track_eq_on.clone(),
            mix: mix_player,
            mix_on: self.mix_on.clone(),
            underrun: false,
        };
        let output = (output, mix);
        let stream =
            Self::build_output_stream(selected, rate, outputs as u16, output, done.clone())?;
        let worker_done = done.clone();
        let ready = Arc::new(AtomicBool::new(false));
        let worker_ready = ready.clone();
        let at = self.position;
        let looping = self.loop_range;
        let worker_ready_epoch = ready_epoch.clone();
        // Beside the take only when it is in the data folder.
        let links = Some(self.root.join(PLUGIN_LINKS));
        let worker = thread::spawn(move || {
            playback_worker_inner(
                producer,
                (dir, links),
                manifest,
                (at, looping),
                worker_done,
                worker_ready,
                Some((receiver, worker_ready_epoch)),
            )
        });
        for _ in 0..1000 {
            if ready.load(Ordering::Acquire) || done.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let start = if done.load(Ordering::Acquire) {
            Err(error("playback device failed"))
        } else if !ready.load(Ordering::Acquire) {
            Err(error("playback prefetch timed out"))
        } else {
            stream.play().map_err(error)
        };
        // A device error callback can run before play() reports success.
        if start.is_err() || done.load(Ordering::Acquire) {
            done.store(true, Ordering::Release);
            drop(stream);
            let result = worker
                .join()
                .map_err(|_| error("playback worker panicked"))?;
            let failure = result
                .err()
                .or_else(|| start.err())
                .unwrap_or_else(|| error("playback device failed"));
            self.last_error = Some(failure.to_string());
            return Err(failure);
        }
        self.paused = true;
        self.last_error = None;
        self.playback = Some(Playback {
            stream,
            done,
            fade,
            faded,
            ended,
            position,
            xruns,
            worker,
            epoch,
            ready_epoch,
            commands,
        });
        Ok(())
    }
    pub fn play(&mut self) -> io::Result<()> {
        self.prepare_playback()?;
        let p = self.playback.as_ref().unwrap();
        if !self.paused && !p.ended.load(Ordering::Acquire) {
            return Err(error("transport active"));
        }
        if p.ended.load(Ordering::Acquire) {
            self.reposition_playback(0)?;
        }
        let p = self.playback.as_ref().unwrap();
        p.fade.store(false, Ordering::Release);
        p.faded.store(false, Ordering::Release);
        self.paused = false;
        Ok(())
    }
    /// Close every transport: finish the take, stop the monitor, stop playback
    /// and drop the shared input stream.
    pub fn stop(&mut self) -> io::Result<()> {
        self.insert_switch.off();
        let record_result = self.stop_recording();
        let monitor_result = self.stop_monitor();
        let playback_result = self.stop_playback();
        self.prepared = None;
        self.paused = false;
        self.position = 0;
        self.close_session();
        record_result?;
        monitor_result?;
        playback_result
    }
}
impl Drop for RecorderService {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn capture_segments_fit_riff_at_high_channel_counts_and_rates() {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for channels in [1, 16, 32, 64] {
                let layout = crate::ChannelLayout::new(channels).unwrap();
                let frames = super::capture_segment_frames(rate, layout);
                let mut header = std::io::Cursor::new(Vec::new());
                crate::header(&mut header, rate, frames, layout).unwrap();
                let bytes = header.into_inner();
                assert_eq!(bytes.len(), 44);
                let data_bytes = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
                assert_eq!(u64::from(data_bytes), frames * u64::from(channels) * 3);
                assert!(frames > 0 && frames <= u64::from(rate) * 600);
            }
        }
    }

    #[test]
    fn playback_configuration_requires_channels_and_matching_rate() {
        assert!(super::validate_playback_config(0, 48_000, 48_000).is_err());
        assert!(super::validate_playback_config(18, 44_100, 48_000).is_err());
        assert!(super::validate_playback_config(18, 48_000, 48_000).is_ok());
    }

    use super::*;
    use crate::CHANNELS;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fn root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "openfader-service-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[test]
    fn native_input_failure_keeps_queued_pcm_but_never_completes_the_take() {
        for channels in [2, 32] {
            let dir = root();
            let writer =
                TakeWriter::create(&dir, 48000, 1024, ChannelLayout::new(channels).unwrap())
                    .unwrap();
            let (mut producer, consumer) = rtrb::RingBuffer::new(8 * MAX_CHANNELS);
            let mut frame = [0; MAX_CHANNELS];
            for (i, value) in frame[..channels as usize].iter_mut().enumerate() {
                *value = (i as i32 + 1) * 123;
            }
            let used = &frame[..channels as usize];
            producer.push_entire_slice(used).unwrap();
            producer.push_entire_slice(used).unwrap();
            let failed = Arc::new(AtomicBool::new(false));
            let input = Arc::new(StreamSignal {
                closing: Arc::new(AtomicBool::new(false)),
                failed: Arc::new(AtomicBool::new(true)),
                reason: Arc::new(AtomicU32::new(3)),
                native_error: Arc::new(std::sync::Mutex::new(Some("device unplugged".into()))),
                xruns: Arc::new(AtomicU64::new(0)),
            });
            let result = CaptureWriter {
                lock: None,
                clock: Arc::new(crate::annotations::SampleClock::default()),
                durable_frames: Arc::new(AtomicU64::new(0)),
                writer,
                consumer,
                worker_done: Arc::new(AtomicBool::new(true)),
                worker_failed: failed.clone(),
                worker_reason: Arc::new(AtomicU32::new(0)),
                worker_frames: Arc::new(AtomicU64::new(0)),
                worker_peaks: Arc::new(std::array::from_fn(|_| AtomicU32::new(0))),
                worker_signal: Arc::new(InputSignal::new()),
                input_signal: input,
                waveform_dir: dir.clone(),
                rate: 48000,
                channels: channels as usize,
            }
            .run();
            assert!(result.is_err());
            assert!(failed.load(Ordering::Acquire));
            let manifest = read_manifest(&dir).unwrap();
            assert!(!manifest.complete);
            assert_eq!(manifest.frames, 2);
            assert!(crate::annotations::capture_coverage_uncertain(&dir).unwrap());
            assert!(
                crate::annotations::read_recording_clock(&dir)
                    .unwrap()
                    .failed
            );
            assert!(
                dir.join("annotations-source-gaps.jsonl")
                    .metadata()
                    .unwrap()
                    .len()
                    > 0
            );
            let pcm = fs::read(dir.join(&manifest.segments[0].file)).unwrap();
            let expected: Vec<u8> = frame[..channels as usize]
                .iter()
                .flat_map(|v| v.to_le_bytes()[..3].to_vec())
                .collect();
            assert_eq!(&pcm[crate::HEADER_BYTES as usize..], expected.repeat(2));
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn take_recovery_requires_idle_playback_and_preserves_checkpoint() {
        let root = root();
        std::fs::create_dir_all(&root).unwrap();
        let dir = root.join("take-1");
        let mut writer =
            TakeWriter::create_with_layout(&dir, 48_000, 20, ChannelLayout::new(2).unwrap())
                .unwrap();
        writer.append_interleaved(&[0; 8]).unwrap();
        writer.checkpoint().unwrap();
        writer.append_interleaved(&[0; 4]).unwrap();
        drop(writer);
        let mut service = RecorderService::new(&root).unwrap();
        let guard = crate::playback_guard(&root).unwrap();
        assert!(service.recover_take("take-1").is_err());
        assert!(!read_manifest(&dir).unwrap().complete);
        drop(guard);
        let recovered = service.recover_take("take-1").unwrap();
        assert!(recovered.complete);
        assert_eq!(recovered.frames, 4);
        assert_eq!(
            std::fs::metadata(dir.join("segment-000000.wav"))
                .unwrap()
                .len(),
            crate::HEADER_BYTES + 4 * 2 * 3
        );
        assert!(service.recover_take("take-1").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn output(consumer: rtrb::Consumer<PlaybackPacket>) -> PlaybackOutput {
        PlaybackOutput {
            consumer,
            epoch: Arc::new(AtomicU64::new(0)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            seen_epoch: 0,
            pending: None,
            done: Arc::new(AtomicBool::new(false)),
            fade: Arc::new(AtomicBool::new(false)),
            faded: Arc::new(AtomicBool::new(false)),
            ended: Arc::new(AtomicBool::new(false)),
            position: Arc::new(AtomicU64::new(0)),
            xruns: Arc::new(AtomicU64::new(0)),
            mask: vec![true; CHANNELS],
            take_channels: CHANNELS,
            mapping: None,
            ramp: 1.0,
            audible: Arc::new(AtomicU64::new(u64::MAX)),
            levels: [1.0; MAX_CHANNELS],
            eq: None,
            eq_on: Arc::default(),
            mix: None,
            mix_on: Arc::default(),
            underrun: false,
        }
    }
    #[test]
    fn prepared_and_paused_output_keeps_queued_audio_silent_without_xruns() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(2);
        let mut cb = output(consumer);
        cb.faded.store(true, Ordering::Release);
        producer.push((0, Some((7, [0.5; MAX_CHANNELS])))).unwrap();
        let mut samples = [9.0; CHANNELS * 2];
        cb.render(&mut samples);
        assert!(samples.iter().all(|sample| *sample == 0.0));
        assert_eq!(cb.position.load(Ordering::Acquire), 0);
        assert_eq!(cb.xruns.load(Ordering::Acquire), 0);
        cb.faded.store(false, Ordering::Release);
        cb.render(&mut samples[..CHANNELS]);
        assert_eq!(samples[0], 0.5);
        assert_eq!(cb.position.load(Ordering::Acquire), 8);
    }

    #[test]
    fn seek_discards_old_audio_and_eof_while_prefetch_is_pending() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(4);
        let mut cb = output(consumer);
        producer.push((0, Some((7, [0.9; MAX_CHANNELS])))).unwrap();
        producer.push((0, None)).unwrap();
        cb.epoch.store(1, Ordering::Release);
        producer.push((1, Some((20, [0.5; MAX_CHANNELS])))).unwrap();
        let mut samples = [9.0; CHANNELS];
        cb.render(&mut samples);
        assert!(samples.iter().all(|sample| *sample == 0.0));
        assert!(!cb.ended.load(Ordering::Acquire));
        assert_eq!(cb.xruns.load(Ordering::Acquire), 0);
        cb.ready_epoch.store(1, Ordering::Release);
        cb.render(&mut samples);
        assert_eq!(samples[0], 0.5 / 256.0);
        assert_eq!(cb.position.load(Ordering::Acquire), 21);
        assert_eq!(cb.xruns.load(Ordering::Acquire), 0);
    }

    #[test]
    fn draining_stale_seek_queue_does_not_report_an_underrun() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(2050);
        let mut cb = output(consumer);
        for frame in 0..2049 {
            producer
                .push((0, Some((frame, [0.9; MAX_CHANNELS]))))
                .unwrap();
        }
        producer.push((1, Some((20, [0.5; MAX_CHANNELS])))).unwrap();
        cb.epoch.store(1, Ordering::Release);
        cb.ready_epoch.store(1, Ordering::Release);
        let mut samples = [9.0; CHANNELS];
        cb.render(&mut samples);
        assert!(samples.iter().all(|sample| *sample == 0.0));
        assert_eq!(cb.xruns.load(Ordering::Acquire), 0);
        cb.render(&mut samples);
        assert_eq!(cb.position.load(Ordering::Acquire), 21);
        assert_eq!(cb.xruns.load(Ordering::Acquire), 0);
    }

    #[test]
    fn worker_accepts_seek_and_loop_commands_after_eof_without_restarting() {
        let root = root();
        let mut writer =
            TakeWriter::create(&root, 48_000, 8, ChannelLayout::new(2).unwrap()).unwrap();
        writer.append_interleaved(&[100; 8]).unwrap();
        let manifest = writer.finish().unwrap();
        let (producer, mut consumer) = rtrb::RingBuffer::new(8);
        let done = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let ready_epoch = Arc::new(AtomicU64::new(u64::MAX));
        let (commands, receiver) = mpsc::channel();
        let worker_done = done.clone();
        let worker_ready_epoch = ready_epoch.clone();
        let dir = root.clone();
        let worker = thread::spawn(move || {
            playback_worker_inner(
                producer,
                (dir, None),
                manifest,
                (3, None),
                worker_done,
                ready,
                Some((receiver, worker_ready_epoch)),
            )
        });
        for _ in 0..1000 {
            if ready_epoch.load(Ordering::Acquire) == 0 {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(consumer.pop().unwrap().1.unwrap().0, 3);
        assert!(consumer.pop().unwrap().1.is_none());
        assert!(!worker.is_finished());
        commands
            .send(PlaybackCommand {
                epoch: 1,
                at: 1,
                looping: Some((1, 3)),
            })
            .unwrap();
        let mut frames = Vec::new();
        for _ in 0..1000 {
            while let Ok((epoch, Some((frame, _)))) = consumer.pop() {
                assert_eq!(epoch, 1);
                frames.push(frame);
            }
            if frames.len() >= 6 {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(&frames[..6], &[1, 2, 1, 2, 1, 2]);
        done.store(true, Ordering::Release);
        worker.join().unwrap().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mapped_output_routes_tracks_and_leaves_unassigned_silent() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(2);
        let mut samples = [0.0; MAX_CHANNELS];
        samples[0] = 0.25;
        samples[1] = 0.5;
        samples[2] = -0.75;
        producer.push((0, Some((0, samples)))).unwrap();
        let mut cb = output(consumer);
        cb.mask = vec![true; 3];
        cb.mapping = Some(vec![Some(2), None, Some(0)]);
        cb.take_channels = 3;
        let mut data = [0.0f32; 3];
        cb.render(&mut data);
        assert_eq!(data, [-0.75, 0.0, 0.25]);
    }
    #[test]
    fn native_integer_playback_converts_and_silences_masked_channels() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(4);
        let mut samples = [0.0; MAX_CHANNELS];
        samples[0] = 0.5;
        samples[1] = -0.5;
        samples[2] = 0.75;
        producer.push((0, Some((0, samples)))).unwrap();
        let mut output = output(consumer);
        output.mask[2] = false;
        let mut data = [123i32; CHANNELS];
        output.render(&mut data);
        assert_eq!(data[0], 1 << 30);
        assert_eq!(data[1], -(1 << 30));
        assert_eq!(data[2], 0);
        assert_eq!(output.position.load(Ordering::Acquire), 1);
        let mut silence = [0u16; CHANNELS];
        output.render(&mut silence);
        assert!(silence.iter().all(|&v| v == 32768));
    }

    #[test]
    fn variable_output_strides_and_masks_preserve_alignment() {
        for channels in [1, 2, 16, 18, 32, 64] {
            let (mut producer, consumer) = rtrb::RingBuffer::new(2);
            let mut cb = output(consumer);
            cb.mask = vec![true; channels];
            cb.take_channels = channels;
            cb.mask[channels - 1] = false;
            let frame = std::array::from_fn(|i| i as f32 + 1.0);
            producer.push((0, Some((0, frame)))).unwrap();
            producer.push((0, Some((1, frame)))).unwrap();
            let mut samples = vec![9.0; channels * 2 + 1];
            cb.render(&mut samples);
            for chunk in samples[..channels * 2].chunks_exact(channels) {
                assert_eq!(&chunk[..channels - 1], &frame[..channels - 1]);
                assert_eq!(chunk[channels - 1], 0.0);
            }
            assert_eq!(samples[channels * 2], 0.0);
            assert_eq!(cb.position.load(Ordering::Relaxed), 2);
        }
    }
    #[test]
    fn mask_must_match_selected_output_stride() {
        let root = root();
        let mut service = RecorderService::new(&root).unwrap();
        service
            .select_discovered_device(DeviceInfo {
                id: "test".into(),
                name: "test".into(),
                input_channels: 16,
                output_channels: 32,
                sample_rate: 48_000,
            })
            .unwrap();
        assert!(service.set_playback_mask(vec![true; 18]).is_err());
        assert!(service.set_playback_mask(vec![true; 32]).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn input_failure_overlays_monitor_status_without_hiding_output_error() {
        let signal = super::StreamSignal {
            closing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            failed: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            reason: Arc::new(std::sync::atomic::AtomicU32::new(3)),
            native_error: Arc::new(std::sync::Mutex::new(Some("ASIO device gone".into()))),
            xruns: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        let status = super::MonitorStatus {
            active: true,
            error: Some("endpoint stopped".into()),
            ..super::MonitorStatus::default()
        };
        let overlaid = super::overlay_input_failure(status, Some(&signal));
        assert!(!overlaid.active);
        let text = overlaid.error.unwrap();
        assert!(text.contains("endpoint stopped"));
        assert!(text.contains("input device failed: ASIO device gone"));

        let healthy = super::StreamSignal {
            failed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ..signal
        };
        let ok = super::overlay_input_failure(super::MonitorStatus::default(), Some(&healthy));
        assert!(!ok.active);
        assert!(ok.error.is_none());
    }

    #[test]
    fn idle_monitor_and_recording_stops_are_noops() {
        let root = root();
        let mut service = RecorderService::new(&root).unwrap();
        assert!(!service.monitor_status().active);
        assert!(service.stop_recording().is_ok());
        assert!(service.stop_monitor().is_ok());
        assert_eq!(service.status().transport, "stopped");
        assert!(service.stop().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn capture_sources_follow_selected_input_layout_while_idle() {
        let root = root();
        let mut service = RecorderService::new(&root).unwrap();
        service
            .select_discovered_device(DeviceInfo {
                id: "test".into(),
                name: "test".into(),
                input_channels: 2,
                output_channels: 2,
                sample_rate: 48_000,
            })
            .unwrap();
        assert!(service.set_capture_sources(vec!["input:a".into()]).is_err());
        service
            .set_capture_sources(vec!["input:a".into(), "input:b".into()])
            .unwrap();
        // No device is opened, so this stays legal while only monitoring.
        assert!(service.session.is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn masked_output_preserves_frame_stride_and_position() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(3);
        let mut cb = output(consumer);
        cb.mask[14..].fill(false);
        let first = std::array::from_fn(|i| i as f32 + 1.0);
        let second = std::array::from_fn(|i| i as f32 + 21.0);
        producer.push((0, Some((4, first)))).unwrap();
        producer.push((0, Some((5, second)))).unwrap();
        let mut samples = [0.0; CHANNELS * 2];
        cb.render(&mut samples);
        assert_eq!(&samples[..14], &first[..14]);
        assert_eq!(&samples[CHANNELS..CHANNELS + 14], &second[..14]);
        assert!(samples[14..CHANNELS]
            .iter()
            .chain(&samples[CHANNELS + 14..])
            .all(|x| *x == 0.0));
        assert_eq!(cb.position.load(Ordering::Acquire), 6);
    }
    #[test]
    fn eof_underrun_and_failure_silence_output_without_losing_position() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(2);
        let mut cb = output(consumer);
        producer.push((0, Some((4, [0.5; MAX_CHANNELS])))).unwrap();
        let mut samples = [9.0; CHANNELS * 3];
        cb.render(&mut samples);
        assert_eq!(samples[0], 0.5);
        assert!(samples[CHANNELS..].iter().all(|v| *v == 0.0));
        assert_eq!(cb.position.load(Ordering::Relaxed), 5);
        assert_eq!(cb.xruns.load(Ordering::Relaxed), 1);
        cb.render(&mut samples);
        assert_eq!(cb.xruns.load(Ordering::Relaxed), 1);
        producer.push((0, Some((5, [0.5; MAX_CHANNELS])))).unwrap();
        producer.push((0, None)).unwrap();
        cb.render(&mut samples);
        assert!(cb.ended.load(Ordering::Relaxed));
        assert_eq!(cb.position.load(Ordering::Relaxed), 6);
        assert!(samples[CHANNELS..].iter().all(|v| *v == 0.0));
        assert_eq!(cb.xruns.load(Ordering::Relaxed), 1);
        let (mut producer, consumer) = rtrb::RingBuffer::new(1);
        let mut cb = output(consumer);
        producer.push((0, Some((8, [1.0; MAX_CHANNELS])))).unwrap();
        cb.done.store(true, Ordering::Release);
        cb.render(&mut samples);
        assert!(samples.iter().all(|v| *v == 0.0));
        assert_eq!(cb.position.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn generated_take_worker_delivers_eof_and_reports_read_failure() {
        let root = root();
        let mut writer = TakeWriter::create(
            &root,
            48_000,
            8,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        writer.append_interleaved(&[100; CHANNELS * 2]).unwrap();
        let manifest = writer.finish().unwrap();
        let (producer, mut consumer) = rtrb::RingBuffer::new(4);
        let done = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        playback_worker(
            producer,
            root.clone(),
            manifest.clone(),
            1,
            None,
            done.clone(),
            ready.clone(),
        )
        .unwrap();
        assert_eq!(consumer.pop().unwrap().1.unwrap().0, 1);
        assert!(consumer.pop().unwrap().1.is_none());
        assert!(ready.load(Ordering::Acquire));
        fs::remove_file(root.join(&manifest.segments[0].file)).unwrap();
        let (producer, _consumer) = rtrb::RingBuffer::new(4);
        assert!(playback_worker(
            producer,
            root.clone(),
            manifest,
            0,
            None,
            done.clone(),
            ready
        )
        .is_err());
        assert!(done.load(Ordering::Acquire));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn generated_take_worker_seeks_loops_and_stops_with_full_queue() {
        let root = root();
        let mut writer = TakeWriter::create(
            &root,
            48_000,
            2,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        for frame in 1..=4 {
            writer
                .append_interleaved(&[frame * 100_000; CHANNELS])
                .unwrap();
        }
        let manifest = writer.finish().unwrap();
        let (producer, mut consumer) = rtrb::RingBuffer::new(2);
        let done = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let worker_done = done.clone();
        let dir = root.clone();
        let worker = thread::spawn(move || {
            playback_worker(producer, dir, manifest, 2, Some((1, 4)), worker_done, ready)
        });
        let mut frames = Vec::new();
        for _ in 0..2000 {
            if let Ok((_, Some((frame, samples)))) = consumer.pop() {
                frames.push(frame);
                assert!(
                    (samples[0]
                        - if frame == 3 || frame == 1 {
                            0.0
                        } else {
                            (frame + 1) as f32 * 100_000.0 / 8_388_608.0
                        })
                    .abs()
                        < 0.000001
                );
                if frames.len() == 6 {
                    break;
                }
            } else {
                thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(frames, [2, 3, 1, 2, 3, 1]);
        // The producer can be blocked by a full bounded queue and must still stop.
        thread::sleep(Duration::from_millis(5));
        done.store(true, Ordering::Release);
        worker.join().unwrap().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn take_deletion_validates_storage_and_clears_loaded_state() {
        let root = root();
        let mut service = RecorderService::new(&root).unwrap();
        let writer =
            TakeWriter::create(root.join("take"), 48_000, 8, ChannelLayout::new(2).unwrap())
                .unwrap();
        writer.finish().unwrap();
        service.load_take("take").unwrap();
        fs::create_dir(root.join("unrelated")).unwrap();
        assert!(service.delete_take("../take").is_err());
        assert!(service.delete_take("transfers").is_err());
        assert!(service.delete_take(".hidden").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("take"), root.join("linked-take")).unwrap();
            assert!(service.delete_take("linked-take").is_err());
        }
        assert!(service.delete_take("unrelated").is_err());
        let guard = crate::playback_guard(&root).unwrap();
        assert!(service.delete_take("take").is_err());
        assert!(root.join("take").exists());
        drop(guard);
        service.delete_take("take").unwrap();
        assert!(service.status().selected_take_id.is_none());
        assert!(!root.join("take").exists());
        assert!(root.join("unrelated").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn take_transport_validates_boundaries_without_opening_a_device() {
        let root = root();
        let mut service = RecorderService::new(&root).unwrap();
        let mut writer = TakeWriter::create(
            root.join("take"),
            48_000,
            8,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        writer.append_interleaved(&[7; CHANNELS * 4]).unwrap();
        writer.finish().unwrap();
        assert_eq!(service.load_take("take").unwrap().frames, 4);
        assert!(service.seek(5).is_err());
        assert!(service.set_loop(2, 2, true).is_err());
        service.set_loop(1, 4, true).unwrap();
        service.seek(3).unwrap();
        assert_eq!(service.status().position_frames, 3);
        assert!(service.play().is_err());
        service.stop().unwrap();
        assert_eq!(service.status().position_frames, 0);
        assert!(service.load_take("../take").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod native_format_tests {
    use super::*;
    #[test]
    fn integer_capture_preserves_24_bit_alignment_and_limits() {
        assert_eq!(capture_sample(i32::MIN), -8_388_608);
        assert_eq!(capture_sample(i32::MAX), 8_388_607);
        assert_eq!(capture_sample(0i32), 0);
        assert_eq!(capture_sample(123456i32 << 8), 123456);
        assert_eq!(capture_sample(-123456i32 << 8), -123456);
        assert_eq!(capture_sample(i16::MIN), -8_388_608);
        assert_eq!(capture_sample(0u16), -8_388_608);
        assert_eq!(capture_sample(32768u16), 0);
        assert_eq!(capture_sample(f32::NAN), 0);
        assert_eq!(capture_sample(0.5f64), 4_194_304);
    }
}
