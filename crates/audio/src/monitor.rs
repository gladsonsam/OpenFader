//! Host input monitoring. The recorder only performs a bounded queue push here.
//! Mixing, asynchronous resampling and endpoint rendering never run on capture.
use serde::{Deserialize, Serialize};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorChannel {
    pub enabled: bool,
    pub gain_db: f32,
    /// -1 left, 0 centre, +1 right (constant-power pan).
    pub pan: f32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorConfig {
    pub schema: u32,
    pub output_device_id: String,
    pub auto_start: bool,
    pub channels: Vec<MonitorChannel>,
    pub master_gain_db: f32,
    pub muted: bool,
}
impl MonitorConfig {
    pub fn validate(&self, input_channels: usize) -> io::Result<()> {
        if self.schema != 1
            || self.output_device_id.is_empty()
            || self.output_device_id.len() > 4096
            || !(1..=crate::MAX_CHANNELS).contains(&input_channels)
            || self.channels.len() != input_channels
            || !self.master_gain_db.is_finite()
            || !(-60.0..=24.0).contains(&self.master_gain_db)
            || self.channels.iter().any(|c| {
                !c.gain_db.is_finite()
                    || !(-60.0..=24.0).contains(&c.gain_db)
                    || !c.pan.is_finite()
                    || !(-1.0..=1.0).contains(&c.pan)
            })
        {
            return Err(io::Error::other(
                "Invalid monitor configuration or changed input layout",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MonitorOutput {
    pub id: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MonitorStatus {
    pub active: bool,
    /// The output it plays to, while it plays.
    #[serde(default)]
    pub output_name: Option<String>,
    pub error: Option<String>,
    pub peak_left: f32,
    pub peak_right: f32,
    pub dropped_frames: u64,
    pub underrun_frames: u64,
    pub clipped_frames: u64,
    pub queue_frames: u64,
    pub drift_ppm: f32,
}
#[derive(Default)]
struct Metrics {
    dropped: AtomicU64,
    underrun: AtomicU64,
    clipped: AtomicU64,
    queued: AtomicU64,
    peaks: [AtomicU32; 2],
    drift: AtomicU32,
    failed: AtomicBool,
}
#[derive(Clone, Copy)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
struct Frame {
    samples: [i32; crate::MAX_CHANNELS],
    sequence: u64,
}
pub struct MonitorTap {
    producer: rtrb::Producer<Frame>,
    metrics: Arc<Metrics>,
    sequence: u64,
}
impl MonitorTap {
    pub fn push(&mut self, frame: &[i32]) {
        let mut samples = [0; crate::MAX_CHANNELS];
        let n = frame.len().min(crate::MAX_CHANNELS);
        samples[..n].copy_from_slice(&frame[..n]);
        if self
            .producer
            .push(Frame {
                samples,
                sequence: self.sequence,
            })
            .is_err()
        {
            self.metrics.dropped.fetch_add(1, Ordering::Relaxed);
        }
        self.sequence = self.sequence.wrapping_add(1);
    }
}
struct Controls {
    gains: Vec<[AtomicU32; 2]>,
}
impl Controls {
    #[cfg(any(windows, test))]
    fn new(config: &MonitorConfig) -> Self {
        let controls = Self {
            gains: config
                .channels
                .iter()
                .map(|_| [AtomicU32::new(0), AtomicU32::new(0)])
                .collect(),
        };
        controls.update(config);
        controls
    }
    fn update(&self, config: &MonitorConfig) {
        for (gains, slots) in channel_gains(config).zip(&self.gains) {
            slots[0].store(gains[0].to_bits(), Ordering::Relaxed);
            slots[1].store(gains[1].to_bits(), Ordering::Relaxed);
        }
    }
}
/// Left/right linear gains per input: master and channel gain with a
/// constant-power pan; muted or disabled inputs are silent.
fn channel_gains(config: &MonitorConfig) -> impl Iterator<Item = [f32; 2]> + '_ {
    let master = if config.muted {
        0.0
    } else {
        10f32.powf(config.master_gain_db / 20.0)
    };
    config.channels.iter().map(move |channel| {
        let gain = if channel.enabled {
            master * 10f32.powf(channel.gain_db / 20.0)
        } else {
            0.0
        };
        let angle = (channel.pan + 1.0) * std::f32::consts::FRAC_PI_4;
        [gain * angle.cos(), gain * angle.sin()]
    })
}
pub struct MonitorRuntime {
    controls: Arc<Controls>,
    output_device_id: String,
    output_name: Option<String>,
    stop: Arc<AtomicBool>,
    metrics: Arc<Metrics>,
    worker: Option<JoinHandle<()>>,
}
impl MonitorRuntime {
    pub fn start(
        config: MonitorConfig,
        input_channels: usize,
        rate: u32,
    ) -> io::Result<(Self, MonitorTap)> {
        config.validate(input_channels)?;
        if !(8000..=192000).contains(&rate) {
            return Err(io::Error::other("Unsupported monitor input rate"));
        }
        #[cfg(not(windows))]
        {
            let _ = rate;
            Err(io::Error::other(
                "Live monitor output currently requires Windows / WASAPI",
            ))
        }
        #[cfg(windows)]
        {
            static OUTPUT_WORKER: AtomicBool = AtomicBool::new(false);
            // Normal stream teardown needs a few milliseconds. Bound this
            // control-thread wait; a hung driver must not block recording.
            let mut claimed = false;
            for attempt in 0..=20 {
                if OUTPUT_WORKER
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    claimed = true;
                    break;
                }
                if attempt < 20 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            if !claimed {
                return Err(io::Error::other(
                    "Previous monitor endpoint is still closing; retry shortly",
                ));
            }
            let output_name = output_name(&config.output_device_id)?;
            let controls = Arc::new(Controls::new(&config));
            let worker_controls = controls.clone();
            let output_device_id = config.output_device_id.clone();
            let metrics = Arc::new(Metrics::default());
            let (producer, consumer) = rtrb::RingBuffer::new(rate as usize / 4);
            let tap = MonitorTap {
                producer,
                metrics: metrics.clone(),
                sequence: 0,
            };
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let worker_metrics = metrics.clone();
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let worker = std::thread::spawn(move || {
                struct Guard;
                impl Drop for Guard {
                    fn drop(&mut self) {
                        OUTPUT_WORKER.store(false, Ordering::Release);
                    }
                }
                let _guard = Guard;
                match windows_output::stream(
                    config,
                    rate,
                    consumer,
                    worker_metrics.clone(),
                    worker_stop.clone(),
                    worker_controls,
                ) {
                    Ok(stream) => {
                        use cpal::traits::StreamTrait;
                        if worker_stop.load(Ordering::Acquire) {
                            return;
                        }
                        match stream.play() {
                            Ok(()) => {
                                let _ = tx.send(Ok(()));
                            }
                            Err(e) => {
                                let _ = tx.send(Err(io::Error::other(e.to_string())));
                                return;
                            }
                        }
                        while !worker_stop.load(Ordering::Acquire)
                            && !worker_metrics.failed.load(Ordering::Acquire)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            });
            let runtime = Self {
                controls,
                output_device_id,
                output_name: Some(output_name),
                stop,
                metrics,
                worker: Some(worker),
            };
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .map_err(|_| {
                    io::Error::other("Monitor endpoint initialization timed out or stopped")
                })??;
            Ok((runtime, tap))
        }
    }
    /// Returns false only when changing endpoint requires a new output stream.
    pub fn configure(&self, config: &MonitorConfig) -> io::Result<bool> {
        config.validate(self.controls.gains.len())?;
        if config.output_device_id != self.output_device_id
            || self.metrics.failed.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        self.controls.update(config);
        Ok(true)
    }
    pub fn status(&self) -> MonitorStatus {
        let m = &self.metrics;
        let failed = m.failed.load(Ordering::Acquire);
        MonitorStatus {
            active: !failed,
            output_name: self.output_name.clone(),
            error: failed.then(|| {
                "Monitor endpoint stopped; reconnecting requires reopening the saved output".into()
            }),
            peak_left: f32::from_bits(m.peaks[0].load(Ordering::Relaxed)),
            peak_right: f32::from_bits(m.peaks[1].load(Ordering::Relaxed)),
            dropped_frames: m.dropped.load(Ordering::Relaxed),
            underrun_frames: m.underrun.load(Ordering::Relaxed),
            clipped_frames: m.clipped.load(Ordering::Relaxed),
            queue_frames: m.queued.load(Ordering::Relaxed),
            drift_ppm: f32::from_bits(m.drift.load(Ordering::Relaxed)),
        }
    }
}
impl Drop for MonitorRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
            // A native endpoint teardown must never block recorder commands.
            // The worker observes stop; its callback emits silence immediately.
        }
    }
}
/// Why monitoring and live inserts exclude each other.
pub const ON_INTERFACE: &str =
    "Input monitoring plays to this interface. Choose another output for it, or stop it.";

/// The name of an output, by its id.
pub fn output_name(id: &str) -> io::Result<String> {
    output_devices()?
        .into_iter()
        .find(|output| output.id == id)
        .map(|output| output.name)
        .ok_or_else(|| io::Error::other("Saved monitor playback endpoint is unavailable"))
}

/// Whether an output certainly belongs to another device than the interface.
/// The two come from different driver systems, so only the names can tell: a
/// name in common, or an interface without a name of its own, counts as the
/// same device.
pub fn apart(interface: &str, output: &str) -> bool {
    const COMMON: [&str; 14] = [
        "asio", "audio", "class", "device", "driver", "generic", "high", "interface", "line",
        "output", "speakers", "stream", "universal", "windows",
    ];
    let words = |name: &str| -> Vec<String> {
        name.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() > 3 || word.chars().any(|c| c.is_ascii_digit()))
            .filter(|word| !COMMON.contains(word))
            .map(str::to_owned)
            .collect()
    };
    let (interface, output) = (words(interface), words(output));
    !interface.is_empty() && !output.is_empty() && !interface.iter().any(|w| output.contains(w))
}

pub fn output_devices() -> io::Result<Vec<MonitorOutput>> {
    #[cfg(windows)]
    {
        windows_output::devices()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

// Compiled on desktop test hosts too, so the real output algorithm can be
// exercised without a Windows endpoint or a second ASIO owner.
#[cfg(any(windows, test))]
mod render {
    use super::*;
    use rubato::{
        Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters,
        SincInterpolationType, WindowFunction,
    };
    const BLOCK: usize = 128;
    pub(super) struct Renderer {
        consumer: rtrb::Consumer<Frame>,
        metrics: Arc<Metrics>,
        gains: Vec<[f32; 2]>,
        pub(super) controls: Arc<Controls>,
        desired: Vec<[f32; 2]>,
        resampler: Async<f32>,
        input: [Vec<f32>; 2],
        output: Vec<Vec<f32>>,
        position: usize,
        available: usize,
        primed: bool,
        target: usize,
        ratio: f64,
        correction: f64,
        integral: f64,
        expected: Option<u64>,
        fade: f32,
        peak_hold: [f32; 2],
        peak_decay: f32,
    }
    impl Renderer {
        pub(super) fn new(
            config: &MonitorConfig,
            input_rate: u32,
            output_rate: u32,
            consumer: rtrb::Consumer<Frame>,
            metrics: Arc<Metrics>,
        ) -> io::Result<Self> {
            let ratio = output_rate as f64 / input_rate as f64;
            let resampler = Async::new_sinc(
                ratio,
                1.01,
                &SincInterpolationParameters {
                    sinc_len: 128,
                    f_cutoff: Some(0.94),
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                BLOCK,
                2,
                FixedAsync::Input,
            )
            .map_err(|e| io::Error::other(e.to_string()))?;
            let output = vec![vec![0.0; resampler.output_frames_max()]; 2];
            let gains: Vec<[f32; 2]> = channel_gains(config).collect();
            Ok(Self {
                consumer,
                metrics,
                desired: gains.clone(),
                controls: Arc::new(Controls::new(config)),
                gains,
                resampler,
                input: [vec![0.0; BLOCK], vec![0.0; BLOCK]],
                output,
                position: 0,
                available: 0,
                primed: false,
                target: input_rate as usize * 80 / 1000,
                ratio,
                correction: 0.0,
                integral: 0.0,
                expected: None,
                fade: 0.0,
                peak_hold: [0.0; 2],
                peak_decay: (-1.0 / (output_rate as f32 * 0.15)).exp(),
            })
        }
        fn reset(&mut self) {
            self.resampler.reset();
            self.primed = false;
            self.position = 0;
            self.available = 0;
            self.expected = None;
            self.fade = 0.0;
            self.integral = 0.0;
        }
        fn refill(&mut self) -> bool {
            let queued = self.consumer.slots();
            self.metrics.queued.store(queued as u64, Ordering::Relaxed);
            if !self.primed {
                if queued < self.target {
                    return false;
                }
                self.primed = true;
            }
            if queued < BLOCK {
                self.reset();
                return false;
            }
            // A full monitor queue means this path fell behind: discard stale
            // program audio only, returning to bounded latency.
            if queued > self.target * 2 {
                let discard = queued - self.target;
                for _ in 0..discard {
                    let _ = self.consumer.pop();
                }
                self.metrics
                    .dropped
                    .fetch_add(discard as u64, Ordering::Relaxed);
                self.reset();
                return false;
            }
            let error = (queued as f64 - self.target as f64) / self.target as f64;
            self.integral = (self.integral + error * 0.000001).clamp(-0.0008, 0.0008);
            let wanted = (error * 0.001 + self.integral).clamp(-0.001, 0.001);
            self.correction += (wanted - self.correction).clamp(-0.000002, 0.000002);
            self.metrics
                .drift
                .store((self.correction as f32 * 1e6).to_bits(), Ordering::Relaxed);
            if self
                .resampler
                .set_resample_ratio(self.ratio / (1.0 + self.correction), true)
                .is_err()
            {
                self.reset();
                return false;
            }
            for (desired, slots) in self.desired.iter_mut().zip(&self.controls.gains) {
                *desired = [
                    f32::from_bits(slots[0].load(Ordering::Relaxed)),
                    f32::from_bits(slots[1].load(Ordering::Relaxed)),
                ];
            }
            for n in 0..BLOCK {
                let Ok(frame) = self.consumer.pop() else {
                    self.reset();
                    return false;
                };
                if self.expected.is_some_and(|s| s != frame.sequence) {
                    self.reset();
                    return false;
                }
                self.expected = Some(frame.sequence.wrapping_add(1));
                let mut sum = [0.0; 2];
                for (gains, desired) in self.gains.iter_mut().zip(&self.desired) {
                    gains[0] += (desired[0] - gains[0]) / 240.0;
                    gains[1] += (desired[1] - gains[1]) / 240.0;
                }
                for (sample, gains) in frame.samples.iter().zip(&self.gains) {
                    let value = *sample as f32 / 8_388_608.0;
                    sum[0] += value * gains[0];
                    sum[1] += value * gains[1];
                }
                self.input[0][n] = sum[0];
                self.input[1][n] = sum[1];
            }
            // Borrow preallocated planar buffers; adapter construction does not
            // copy samples or allocate on the render path.
            let input = rubato::audioadapter_buffers::direct::SequentialSliceOfVecs::new(
                &self.input,
                2,
                BLOCK,
            )
            .expect("fixed monitor input buffer shape");
            let output_frames = self.output[0].len();
            let mut output = rubato::audioadapter_buffers::direct::SequentialSliceOfVecs::new_mut(
                &mut self.output,
                2,
                output_frames,
            )
            .expect("fixed monitor output buffer shape");
            match self
                .resampler
                .process_into_buffer(&input, &mut output, None)
            {
                Ok((_, count)) => {
                    self.position = 0;
                    self.available = count;
                    count > 0
                }
                Err(_) => {
                    self.reset();
                    false
                }
            }
        }
        fn meter(&mut self, channel: usize, value: f32) {
            self.peak_hold[channel] = (self.peak_hold[channel] * self.peak_decay).max(value.abs());
            self.metrics.peaks[channel].store(self.peak_hold[channel].to_bits(), Ordering::Relaxed);
        }
        pub(super) fn next(&mut self) -> [f32; 2] {
            if self.position >= self.available && !self.refill() {
                self.meter(0, 0.0);
                self.meter(1, 0.0);
                self.metrics.underrun.fetch_add(1, Ordering::Relaxed);
                return [0.0; 2];
            }
            self.fade = (self.fade + 1.0 / 240.0).min(1.0);
            let mut sample = [self.output[0][self.position], self.output[1][self.position]];
            self.position += 1;
            let mut clipped = false;
            for (i, v) in sample.iter_mut().enumerate() {
                *v *= self.fade;
                if !v.is_finite() {
                    *v = 0.0;
                }
                clipped |= v.abs() > 1.0;
                self.meter(i, *v);
                *v = v.clamp(-1.0, 1.0);
            }
            if clipped {
                self.metrics.clipped.fetch_add(1, Ordering::Relaxed);
            }
            sample
        }
    }
}

#[cfg(windows)]
mod windows_output {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait};
    fn error(e: impl std::fmt::Display) -> io::Error {
        io::Error::other(e.to_string())
    }
    fn host() -> io::Result<cpal::Host> {
        cpal::host_from_id(cpal::HostId::Wasapi).map_err(error)
    }
    pub(super) fn devices() -> io::Result<Vec<MonitorOutput>> {
        let mut outputs = Vec::new();
        for device in host()?.output_devices().map_err(error)? {
            let (Ok(id), Ok(name), Ok(config)) = (
                device.id(),
                device.description(),
                device.default_output_config(),
            ) else {
                continue;
            };
            if config.channels() == 2 {
                outputs.push(MonitorOutput {
                    id: id.to_string(),
                    name: name.name().to_owned(),
                    sample_rate: config.sample_rate(),
                    channels: config.channels(),
                });
            }
        }
        Ok(outputs)
    }
    pub(super) fn stream(
        config: MonitorConfig,
        rate: u32,
        consumer: rtrb::Consumer<Frame>,
        metrics: Arc<Metrics>,
        stop: Arc<AtomicBool>,
        controls: Arc<Controls>,
    ) -> io::Result<cpal::Stream> {
        let device = host()?
            .output_devices()
            .map_err(error)?
            .find(|d| {
                d.id()
                    .is_ok_and(|id| id.to_string() == config.output_device_id)
            })
            .ok_or_else(|| error("Saved monitor playback endpoint is unavailable"))?;
        let format = device.default_output_config().map_err(error)?;
        if format.channels() != 2 {
            return Err(error("Monitor output must expose a stereo mix format"));
        }
        let mut renderer = render::Renderer::new(
            &config,
            rate,
            format.sample_rate(),
            consumer,
            metrics.clone(),
        )?;
        renderer.controls = controls;
        let failed = metrics;
        macro_rules! build {
            ($sample:ty) => {
                device
                    .build_output_stream(
                        format.config(),
                        move |data: &mut [$sample], _| {
                            use cpal::Sample;
                            for frame in data.chunks_exact_mut(2) {
                                let sample = if stop.load(Ordering::Relaxed) {
                                    [0.0; 2]
                                } else {
                                    renderer.next()
                                };
                                frame[0] = sample[0].to_sample::<$sample>();
                                frame[1] = sample[1].to_sample::<$sample>();
                            }
                        },
                        move |e| {
                            if crate::service::ends_stream(&e) {
                                failed.failed.store(true, Ordering::Release);
                            }
                        },
                        Some(std::time::Duration::from_secs(2)),
                    )
                    .map_err(error)
            };
        }
        // CPAL 0.18.2's WASAPI backend initializes event-driven SHARED output
        // using the endpoint mix format. It does not open another ASIO stream.
        match format.sample_format() {
            cpal::SampleFormat::F32 => build!(f32),
            cpal::SampleFormat::I16 => build!(i16),
            cpal::SampleFormat::I32 => build!(i32),
            _ => Err(error("Unsupported monitor endpoint PCM format")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_output_with_another_name_is_apart_from_the_interface() {
        let cable = "Speakers (VB-Audio Virtual Cable)";
        assert!(apart("Mackie ASIO Driver", cable));
        assert!(!apart("Mackie ASIO Driver", "Line (Mackie DL32S)"));
        assert!(!apart("XR18 ASIO Driver", "Speakers (XR18)"));
        assert!(!apart("USB Audio ASIO Driver", cable));
        assert!(!apart("Mackie ASIO Driver", ""));
    }
    fn config(n: usize) -> MonitorConfig {
        MonitorConfig {
            schema: 1,
            output_device_id: "endpoint".into(),
            auto_start: true,
            channels: (0..n)
                .map(|i| MonitorChannel {
                    enabled: true,
                    gain_db: 0.0,
                    pan: if i == 0 { -1.0 } else { 1.0 },
                })
                .collect(),
            master_gain_db: 0.0,
            muted: false,
        }
    }
    #[test]
    fn configuration_rejects_changed_layout_and_nonfinite_gains() {
        for n in [2, 18, 32, 64] {
            let c = config(n);
            assert!(c.validate(n).is_ok());
            assert!(c.validate(n + 1).is_err());
        }
        let mut c = config(2);
        c.channels[0].gain_db = f32::NAN;
        assert!(c.validate(2).is_err());
        c.channels[0].gain_db = 0.0;
        c.channels[1].pan = 2.0;
        assert!(c.validate(2).is_err());
    }
    #[test]
    fn full_monitor_queue_drops_without_blocking() {
        let metrics = Arc::new(Metrics::default());
        let (producer, mut consumer) = rtrb::RingBuffer::new(2);
        let mut tap = MonitorTap {
            producer,
            metrics: metrics.clone(),
            sequence: 0,
        };
        for _ in 0..100 {
            tap.push(&[123, 456]);
        }
        assert_eq!(metrics.dropped.load(Ordering::Relaxed), 98);
        assert_eq!(consumer.pop().unwrap().samples[0], 123);
    }
    #[test]
    fn stereo_sum_and_mute_use_actual_configuration() {
        for (count, muted) in [2, 18, 32, 64]
            .into_iter()
            .flat_map(|count| [false, true].map(|muted| (count, muted)))
        {
            let mut c = config(count);
            for channel in &mut c.channels {
                channel.enabled = false;
            }
            c.channels[count - 2].enabled = true;
            c.channels[count - 2].pan = -1.0;
            c.channels[count - 1].enabled = true;
            c.channels[count - 1].pan = 1.0;
            c.muted = muted;
            let metrics = Arc::new(Metrics::default());
            let (producer, consumer) = rtrb::RingBuffer::new(12000);
            let mut tap = MonitorTap {
                producer,
                metrics: metrics.clone(),
                sequence: 0,
            };
            let mut frame = [5_000_000; crate::MAX_CHANNELS];
            frame[count - 2] = 2_097_152;
            frame[count - 1] = -4_194_304;
            for _ in 0..5000 {
                tap.push(&frame[..count]);
            }
            let mut renderer = render::Renderer::new(&c, 48000, 48000, consumer, metrics).unwrap();
            let mut last = [0.0; 2];
            for _ in 0..1500 {
                last = renderer.next();
            }
            let scale = if muted { 0.0 } else { 1.0 };
            assert!((last[0] - 0.25 * scale).abs() < 0.001);
            assert!((last[1] + 0.5 * scale).abs() < 0.001);
        }
    }
    #[test]
    fn asynchronous_clocks_remain_bounded_without_frame_slips() {
        for ppm in [-500.0, 0.0, 500.0] {
            let metrics = Arc::new(Metrics::default());
            let (producer, consumer) = rtrb::RingBuffer::new(12000);
            let mut tap = MonitorTap {
                producer,
                metrics: metrics.clone(),
                sequence: 0,
            };
            for _ in 0..3840 {
                tap.push(&[1_000_000, -1_000_000]);
            }
            let mut renderer =
                render::Renderer::new(&config(2), 48000, 48000, consumer, metrics.clone()).unwrap();
            let mut fraction = 0.0;
            // Thirty seconds, varying render-request sizes, independent input clock.
            for tick in 0..3000 {
                let request = if tick % 2 == 0 { 352 } else { 608 };
                fraction += request as f64 * (1.0 + ppm / 1e6);
                let incoming = fraction as usize;
                fraction -= incoming as f64;
                for _ in 0..incoming {
                    tap.push(&[1_000_000, -1_000_000]);
                }
                for _ in 0..request {
                    let _ = renderer.next();
                }
            }
            assert_eq!(metrics.dropped.load(Ordering::Relaxed), 0, "clock {ppm}");
            assert_eq!(metrics.underrun.load(Ordering::Relaxed), 0, "clock {ppm}");
            let queued = metrics.queued.load(Ordering::Relaxed);
            assert!(
                (2000..6500).contains(&queued),
                "queue {queued}, clock {ppm}"
            );
        }
    }
    #[test]
    fn starvation_and_stale_queue_are_reported_and_reprimed() {
        let metrics = Arc::new(Metrics::default());
        let (producer, consumer) = rtrb::RingBuffer::new(12000);
        let mut tap = MonitorTap {
            producer,
            metrics: metrics.clone(),
            sequence: 0,
        };
        let mut renderer =
            render::Renderer::new(&config(2), 48000, 48000, consumer, metrics.clone()).unwrap();
        assert_eq!(renderer.next(), [0.0; 2]);
        assert_eq!(metrics.underrun.load(Ordering::Relaxed), 1);
        for _ in 0..10000 {
            tap.push(&[1_000_000, -1_000_000]);
        }
        assert_eq!(renderer.next(), [0.0; 2]);
        assert!(metrics.dropped.load(Ordering::Relaxed) > 0);
        for _ in 0..1000 {
            let _ = renderer.next();
        }
        assert!(f32::from_bits(metrics.peaks[0].load(Ordering::Relaxed)) > 0.1);
    }
    #[test]
    fn live_gain_changes_are_smoothed_without_resetting_the_stream() {
        let mut c = config(2);
        let metrics = Arc::new(Metrics::default());
        let (producer, consumer) = rtrb::RingBuffer::new(12000);
        let mut tap = MonitorTap {
            producer,
            metrics: metrics.clone(),
            sequence: 0,
        };
        for _ in 0..6000 {
            tap.push(&[2_097_152, -4_194_304]);
        }
        let mut renderer =
            render::Renderer::new(&c, 48000, 48000, consumer, metrics.clone()).unwrap();
        let mut before = [0.0; 2];
        for _ in 0..1000 {
            before = renderer.next();
        }
        c.muted = true;
        renderer.controls.update(&c);
        let first = renderer.next();
        assert!((first[0] - before[0]).abs() < 0.005);
        let mut last = first;
        for _ in 0..2000 {
            last = renderer.next();
        }
        assert!(last[0].abs() < 0.001 && last[1].abs() < 0.001);
        assert_eq!(metrics.underrun.load(Ordering::Relaxed), 0);
    }
}
