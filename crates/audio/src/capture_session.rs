//! Persistent input capture session shared by the recorder and the monitor.
//!
//! One CPAL input stream feeds two independent, preallocated sinks. Sinks are
//! attached and detached through a control ring; a detached sink is returned
//! through a second ring so that every allocation and deallocation happens on
//! the control thread, never in the realtime callback. The callback itself
//! performs no allocation, locking or waiting.

use crate::live_insert::{above_plugins, BareInput, InsertTap};
use crate::monitor::{MonitorRuntime, MonitorStatus, MonitorTap};
use crate::MAX_CHANNELS;
use cpal::traits::StreamTrait;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

/// A nonblocking monitor sink. Kept as a trait so the callback can be tested
/// without a real monitor runtime or audio device.
pub(super) trait Tap: Send {
    fn push(&mut self, frame: &[i32]);
    /// How old the frames of a callback are, as the driver tells.
    fn note_delay(&mut self, _delay: Duration) {}
}
impl Tap for InsertTap {
    fn push(&mut self, frame: &[i32]) {
        InsertTap::push(self, frame);
    }
    fn note_delay(&mut self, delay: Duration) {
        InsertTap::note_delay(self, delay);
    }
}
impl Tap for MonitorTap {
    fn push(&mut self, frame: &[i32]) {
        MonitorTap::push(self, frame);
    }
}

pub(super) enum Control {
    AttachRecorder(rtrb::Producer<i32>, RecorderSignal),
    AttachMonitor(Box<dyn Tap>),
    AttachInsert(Box<dyn Tap>),
    DetachRecorder,
    DetachMonitor,
    DetachInsert,
}

// Payloads are never read: they only carry ownership back to the control
// thread so that dropping them never happens in the callback.
#[allow(dead_code)]
pub(super) enum Retired {
    /// The whole recorder slot, including its shared signal Arcs, so no
    /// reference count is touched on the callback thread.
    Recorder((rtrb::Producer<i32>, RecorderSignal)),
    Monitor(Box<dyn Tap>),
    Insert(Box<dyn Tap>),
    AttachedRecorder,
    AttachedMonitor,
    AttachedInsert,
    DetachedRecorder,
    DetachedMonitor,
    DetachedInsert,
}

/// Per-recorder failure signalling. Monitor overflow never touches these.
#[derive(Clone)]
pub(super) struct RecorderSignal {
    pub failed: Arc<AtomicBool>,
    pub reason: Arc<AtomicU32>,
    pub xruns: Arc<AtomicU64>,
    pub clock: Arc<crate::annotations::SampleClock>,
    pub input: Arc<super::InputSignal>,
}

/// Stream-wide failure signalling (layout change or native device error).
pub(super) struct StreamSignal {
    pub closing: Arc<AtomicBool>,
    pub failed: Arc<AtomicBool>,
    pub reason: Arc<AtomicU32>,
    pub native_error: Arc<Mutex<Option<String>>>,
    /// Short gaps that the stream went on from.
    pub xruns: Arc<AtomicU64>,
}

impl StreamSignal {
    pub(super) fn native_error_text(&self) -> String {
        self.native_error
            .lock()
            .unwrap()
            .as_deref()
            .unwrap_or("unknown native device error")
            .to_owned()
    }
}

/// Time for a held input peak to fall to 1/e. Long enough for a client polling
/// every 80–250 ms to see transients, short enough to read as live.
const PEAK_HOLD_SECONDS: f32 = 0.3;

/// Per-input peak hold written by the callback and read by status. Values are
/// normalized absolute peaks stored as `f32` bits; reading never resets them,
/// so any number of status readers see the same levels.
pub(super) struct InputPeaks {
    levels: [AtomicU32; MAX_CHANNELS],
}

impl InputPeaks {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            levels: std::array::from_fn(|_| AtomicU32::new(0)),
        })
    }

    pub(super) fn read(&self, channels: usize) -> Vec<f32> {
        self.levels[..channels.min(MAX_CHANNELS)]
            .iter()
            .map(|level| f32::from_bits(level.load(Ordering::Relaxed)))
            .collect()
    }
}

pub(super) struct CaptureCallback {
    pub(super) channels: usize,
    pub(super) rate: u32,
    pub(super) input_peaks: Arc<InputPeaks>,
    pub(super) control_rx: rtrb::Consumer<Control>,
    pub(super) retired_tx: rtrb::Producer<Retired>,
    pub(super) signal: Arc<StreamSignal>,
    pub(super) recorder: Option<(rtrb::Producer<i32>, RecorderSignal)>,
    pub(super) monitor: Option<Box<dyn Tap>>,
    pub(super) insert: Option<Box<dyn Tap>>,
    /// A retired sink that could not be handed back yet. Keeping it here
    /// avoids deallocating it on the callback thread.
    pub(super) pending_retired: Option<Retired>,
}

impl CaptureCallback {
    /// Hand an owned object to the control thread. If the return ring is full
    /// (it should never be, see the slot check below), retain it for the next
    /// callback instead of dropping it here.
    fn retire(&mut self, item: Retired) -> bool {
        if let Err(rtrb::PushError::Full(returned)) = self.retired_tx.push(item) {
            self.pending_retired = Some(returned);
            return false;
        }
        true
    }

    /// Only live inserts want to know.
    pub(super) fn note_delay(&mut self, info: &cpal::InputCallbackInfo) {
        if let Some(tap) = &mut self.insert {
            let time = info.timestamp();
            tap.note_delay(time.callback.saturating_duration_since(time.capture));
        }
    }

    pub(super) fn process<T: cpal::Sample>(&mut self, data: &[T])
    where
        f64: cpal::FromSample<T>,
    {
        // A previously unreturned sink has priority over new commands.
        let mut controls_allowed = true;
        if let Some(item) = self.pending_retired.take() {
            if !self.retire(item) {
                controls_allowed = false;
            }
        }
        // Drain control before the early returns: a detached sink must come
        // back even when the stream itself has failed. Each command needs two
        // return slots (a replaced sink plus its acknowledgement).
        if controls_allowed && self.retired_tx.slots() >= 2 {
            let mut budget = 8;
            while budget > 0 && self.pending_retired.is_none() && self.retired_tx.slots() >= 2 {
                budget -= 1;
                match self.control_rx.pop() {
                    Ok(Control::AttachRecorder(producer, signal)) => {
                        if let Some(old) = self.recorder.replace((producer, signal)) {
                            if !self.retire(Retired::Recorder(old)) {
                                break;
                            }
                        }
                        self.retire(Retired::AttachedRecorder);
                    }
                    Ok(Control::AttachMonitor(tap)) => {
                        if let Some(old) = self.monitor.replace(tap) {
                            if !self.retire(Retired::Monitor(old)) {
                                break;
                            }
                        }
                        self.retire(Retired::AttachedMonitor);
                    }
                    Ok(Control::AttachInsert(tap)) => {
                        above_plugins();
                        if let Some(old) = self.insert.replace(tap) {
                            if !self.retire(Retired::Insert(old)) {
                                break;
                            }
                        }
                        self.retire(Retired::AttachedInsert);
                    }
                    Ok(Control::DetachRecorder) => match self.recorder.take() {
                        Some(recorder) => {
                            self.retire(Retired::Recorder(recorder));
                        }
                        None => {
                            self.retire(Retired::DetachedRecorder);
                        }
                    },
                    Ok(Control::DetachMonitor) => match self.monitor.take() {
                        Some(tap) => {
                            self.retire(Retired::Monitor(tap));
                        }
                        None => {
                            self.retire(Retired::DetachedMonitor);
                        }
                    },
                    Ok(Control::DetachInsert) => match self.insert.take() {
                        Some(tap) => {
                            self.retire(Retired::Insert(tap));
                        }
                        None => {
                            self.retire(Retired::DetachedInsert);
                        }
                    },
                    Err(_) => break,
                }
            }
        }
        if self.signal.closing.load(Ordering::Acquire) || self.signal.failed.load(Ordering::Relaxed)
        {
            return;
        }
        if !data.len().is_multiple_of(self.channels) {
            self.signal.reason.store(1, Ordering::Release);
            self.signal.failed.store(true, Ordering::Release);
            return;
        }
        if !data.is_empty() {
            if let Some((_, signal)) = &self.recorder {
                signal.input.note_input();
            }
        }
        let mut block = [0u32; MAX_CHANNELS];
        for chunk in data.chunks_exact(self.channels) {
            let mut frame = [0i32; MAX_CHANNELS];
            for ((dst, &v), max) in frame.iter_mut().zip(chunk).zip(block.iter_mut()) {
                *dst = super::capture_sample(v);
                *max = (*max).max(dst.unsigned_abs());
            }
            // Recorder is served first; an overflow of the others never affects it.
            if let Some((producer, signal)) = &mut self.recorder {
                if !signal.failed.load(Ordering::Relaxed) {
                    signal.clock.observe_first_frame();
                    // A frame goes in as a whole or not at all.
                    if producer.push_entire_slice(&frame[..self.channels]).is_err() {
                        signal.xruns.fetch_add(1, Ordering::Relaxed);
                        signal.reason.store(2, Ordering::Release);
                        signal.failed.store(true, Ordering::Release);
                    }
                }
            }
            if let Some(tap) = &mut self.monitor {
                tap.push(&frame[..self.channels]);
            }
            if let Some(tap) = &mut self.insert {
                tap.push(&frame[..self.channels]);
            }
        }
        self.hold_peaks(&block, data.len() / self.channels);
    }

    /// Fold this callback's peaks into the decaying hold. Atomics only: no
    /// allocation, locking or waiting on the realtime thread.
    fn hold_peaks(&self, block: &[u32; MAX_CHANNELS], frames: usize) {
        if self.rate == 0 || frames == 0 {
            return;
        }
        let fall = (-(frames as f32) / (self.rate as f32 * PEAK_HOLD_SECONDS)).exp();
        for (level, &peak) in self.input_peaks.levels[..self.channels]
            .iter()
            .zip(block.iter())
        {
            let held = f32::from_bits(level.load(Ordering::Relaxed)) * fall;
            let now = (peak as f32 / 8_388_608.0).min(1.0);
            level.store(held.max(now).to_bits(), Ordering::Relaxed);
        }
    }
}

const ACK_ATTEMPTS: usize = 2000;
const ACK_DELAY: Duration = Duration::from_millis(1);

/// Control side of the callback handshake. Kept separate from the stream so
/// detach timeouts can be exercised in unit tests without an audio device.
struct ControlLink {
    control_tx: rtrb::Producer<Control>,
    retired_rx: rtrb::Consumer<Retired>,
}

impl ControlLink {
    fn send(&mut self, control: Control) -> bool {
        let mut pending = Some(control);
        for _ in 0..1000 {
            match self
                .control_tx
                .push(pending.take().expect("control pending once"))
            {
                Ok(()) => return true,
                Err(rtrb::PushError::Full(returned)) => {
                    pending = Some(returned);
                    thread::sleep(ACK_DELAY);
                }
            }
        }
        false
    }

    /// Send one command and wait for the callback's matching reply. A sink
    /// returned by a detach is dropped here, on the control thread.
    fn command(
        &mut self,
        control: Control,
        matched: impl Fn(&Retired) -> bool,
        (queue_full, no_ack): (&str, &str),
        attempts: usize,
        delay: Duration,
    ) -> io::Result<()> {
        if !self.send(control) {
            return Err(super::error(queue_full));
        }
        for _ in 0..attempts {
            match self.retired_rx.pop() {
                Ok(item) if matched(&item) => return Ok(()),
                Ok(_) => continue,
                Err(_) => thread::sleep(delay),
            }
        }
        Err(super::error(no_ack))
    }

    fn attach_recorder(
        &mut self,
        producer: rtrb::Producer<i32>,
        signal: RecorderSignal,
    ) -> io::Result<()> {
        self.command(
            Control::AttachRecorder(producer, signal),
            |r| matches!(r, Retired::AttachedRecorder),
            (
                "capture control queue is full",
                "capture callback did not acknowledge recorder attach",
            ),
            ACK_ATTEMPTS,
            ACK_DELAY,
        )
    }

    fn detach_recorder_with(&mut self, attempts: usize, delay: Duration) -> io::Result<()> {
        self.command(
            Control::DetachRecorder,
            |r| matches!(r, Retired::Recorder(_) | Retired::DetachedRecorder),
            (
                "capture control queue full; recorder detach unconfirmed",
                "capture callback did not acknowledge recorder detach",
            ),
            attempts,
            delay,
        )
    }

    fn detach_recorder(&mut self) -> io::Result<()> {
        self.detach_recorder_with(ACK_ATTEMPTS, ACK_DELAY)
    }

    fn attach_monitor(&mut self, tap: Box<dyn Tap>) -> io::Result<()> {
        self.command(
            Control::AttachMonitor(tap),
            |r| matches!(r, Retired::AttachedMonitor),
            (
                "capture control queue is full",
                "capture callback did not acknowledge monitor attach",
            ),
            ACK_ATTEMPTS,
            ACK_DELAY,
        )
    }

    fn detach_monitor_with(&mut self, attempts: usize, delay: Duration) -> io::Result<()> {
        self.command(
            Control::DetachMonitor,
            |r| matches!(r, Retired::Monitor(_) | Retired::DetachedMonitor),
            (
                "capture control queue full; monitor detach unconfirmed",
                "capture callback did not acknowledge monitor detach",
            ),
            attempts,
            delay,
        )
    }

    fn detach_monitor(&mut self) -> io::Result<()> {
        self.detach_monitor_with(ACK_ATTEMPTS, ACK_DELAY)
    }

    fn attach_insert(&mut self, tap: Box<dyn Tap>) -> io::Result<()> {
        self.command(
            Control::AttachInsert(tap),
            |r| matches!(r, Retired::AttachedInsert),
            (
                "The audio input is busy. Try again.",
                "The audio input does not answer.",
            ),
            ACK_ATTEMPTS,
            ACK_DELAY,
        )
    }

    fn detach_insert(&mut self) -> io::Result<()> {
        self.command(
            Control::DetachInsert,
            |r| matches!(r, Retired::Insert(_) | Retired::DetachedInsert),
            (
                "The audio input is busy. Try again.",
                "The audio input does not answer.",
            ),
            ACK_ATTEMPTS,
            ACK_DELAY,
        )
    }
}

pub(super) struct CaptureSession {
    pub signal: Arc<StreamSignal>,
    pub input_peaks: Arc<InputPeaks>,
    pub channels: usize,
    pub rate: u32,
    pub sample_format: String,
    stream: cpal::Stream,
    control: ControlLink,
    playing: bool,
}

impl CaptureSession {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        stream: cpal::Stream,
        signal: Arc<StreamSignal>,
        input_peaks: Arc<InputPeaks>,
        channels: usize,
        rate: u32,
        sample_format: String,
        control_tx: rtrb::Producer<Control>,
        retired_rx: rtrb::Consumer<Retired>,
    ) -> Self {
        Self {
            signal,
            input_peaks,
            channels,
            rate,
            sample_format,
            stream,
            control: ControlLink {
                control_tx,
                retired_rx,
            },
            playing: false,
        }
    }

    pub(super) fn attach_recorder(
        &mut self,
        producer: rtrb::Producer<i32>,
        signal: RecorderSignal,
    ) -> io::Result<()> {
        self.control.attach_recorder(producer, signal)
    }

    pub(super) fn detach_recorder(&mut self) -> io::Result<()> {
        self.control.detach_recorder()
    }

    pub(super) fn attach_monitor(&mut self, tap: Box<dyn Tap>) -> io::Result<()> {
        self.control.attach_monitor(tap)
    }

    pub(super) fn detach_monitor(&mut self) -> io::Result<()> {
        self.control.detach_monitor()
    }

    pub(super) fn attach_insert(&mut self, tap: InsertTap) -> io::Result<()> {
        self.control.attach_insert(Box::new(tap))
    }

    pub(super) fn detach_insert(&mut self) -> io::Result<()> {
        self.control.detach_insert()
    }

    /// True once the stream runs, so its peaks describe live input.
    pub(super) fn playing(&self) -> bool {
        self.playing
    }

    pub(super) fn play(&mut self) -> io::Result<()> {
        if !self.playing {
            self.stream.play().map_err(super::error)?;
            self.playing = true;
        }
        Ok(())
    }
}

pub(super) fn monitor_status(monitor: Option<&MonitorRuntime>) -> MonitorStatus {
    monitor.map_or_else(MonitorStatus::default, MonitorRuntime::status)
}

pub(super) fn box_tap(tap: MonitorTap) -> Box<dyn Tap> {
    Box::new(tap)
}

/// The input callback with a recording under way and without a device, for
/// checks from outside this crate.
#[doc(hidden)]
pub struct BareCapture {
    callback: CaptureCallback,
    recorded: rtrb::Consumer<i32>,
    failed: Arc<AtomicBool>,
}

impl BareCapture {
    pub fn new(channels: usize, rate: u32, insert: Option<BareInput>) -> Self {
        let (_, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, _) = rtrb::RingBuffer::new(8);
        let (producer, recorded) = rtrb::RingBuffer::new(rate as usize * channels);
        let failed = Arc::new(AtomicBool::new(false));
        let signal = RecorderSignal {
            failed: failed.clone(),
            reason: Arc::new(AtomicU32::new(0)),
            xruns: Arc::new(AtomicU64::new(0)),
            clock: Arc::new(crate::annotations::SampleClock::default()),
            input: Arc::new(super::InputSignal::new()),
        };
        let callback = CaptureCallback {
            channels,
            rate,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal: Arc::new(StreamSignal {
                closing: Arc::new(AtomicBool::new(false)),
                failed: Arc::new(AtomicBool::new(false)),
                reason: Arc::new(AtomicU32::new(0)),
                native_error: Arc::new(Mutex::new(None)),
                xruns: Arc::new(AtomicU64::new(0)),
            }),
            recorder: Some((producer, signal)),
            monitor: None,
            insert: insert.map(|insert| Box::new(insert.0) as Box<dyn Tap>),
            pending_retired: None,
        };
        Self {
            callback,
            recorded,
            failed,
        }
    }

    pub fn process(&mut self, data: &[f32]) {
        self.callback.process(data);
    }

    /// The next frame the recorder got.
    pub fn recorded(&mut self) -> Option<[i32; MAX_CHANNELS]> {
        let channels = self.callback.channels;
        if self.recorded.slots() < channels {
            return None;
        }
        let mut frame = [0; MAX_CHANNELS];
        for sample in &mut frame[..channels] {
            *sample = self.recorded.pop().ok()?;
        }
        Some(frame)
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Frames = Arc<Mutex<Vec<Vec<i32>>>>;

    struct TestTap {
        frames: Frames,
    }
    impl Tap for TestTap {
        fn push(&mut self, frame: &[i32]) {
            self.frames.lock().unwrap().push(frame.to_vec());
        }
    }

    fn stream_signal() -> Arc<StreamSignal> {
        Arc::new(StreamSignal {
            closing: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
            reason: Arc::new(AtomicU32::new(0)),
            native_error: Arc::new(Mutex::new(None)),
            xruns: Arc::new(AtomicU64::new(0)),
        })
    }

    fn recorder_signal() -> RecorderSignal {
        RecorderSignal {
            clock: Arc::new(crate::annotations::SampleClock::default()),
            failed: Arc::new(AtomicBool::new(false)),
            reason: Arc::new(AtomicU32::new(0)),
            xruns: Arc::new(AtomicU64::new(0)),
            input: Arc::new(crate::service::InputSignal::new()),
        }
    }

    fn tap(frames: &Frames) -> Box<dyn Tap> {
        Box::new(TestTap {
            frames: frames.clone(),
        })
    }

    fn control_link() -> (
        ControlLink,
        rtrb::Consumer<Control>,
        rtrb::Producer<Retired>,
    ) {
        let (control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, retired_rx) = rtrb::RingBuffer::new(8);
        (
            ControlLink {
                control_tx,
                retired_rx,
            },
            control_rx,
            retired_tx,
        )
    }

    #[test]
    fn recorder_detach_without_callback_ack_is_an_error() {
        let (mut link, mut control_rx, _retired_tx) = control_link();
        assert!(link
            .detach_recorder_with(3, Duration::from_millis(1))
            .is_err());
        assert!(matches!(control_rx.pop().unwrap(), Control::DetachRecorder));
    }

    #[test]
    fn recorder_detach_succeeds_when_callback_returns_the_sink() {
        let (mut link, _control_rx, mut retired_tx) = control_link();
        retired_tx.push(Retired::DetachedRecorder).unwrap();
        assert!(link
            .detach_recorder_with(3, Duration::from_millis(1))
            .is_ok());
    }

    #[test]
    fn monitor_detach_without_callback_ack_is_an_error() {
        let (mut link, mut control_rx, _retired_tx) = control_link();
        assert!(link
            .detach_monitor_with(3, Duration::from_millis(1))
            .is_err());
        assert!(matches!(control_rx.pop().unwrap(), Control::DetachMonitor));
    }

    #[test]
    fn feeds_recorder_and_monitor_verbatim_after_attach_ack() {
        let (mut control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, mut retired_rx) = rtrb::RingBuffer::new(8);
        let (recorder_tx, mut recorder_rx) = rtrb::RingBuffer::<i32>::new(4);
        let signal = stream_signal();
        let recorder_signal = recorder_signal();
        let frames: Frames = Arc::new(Mutex::new(Vec::new()));
        let mut cb = CaptureCallback {
            channels: 2,
            rate: 48_000,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal: signal.clone(),
            recorder: None,
            monitor: None,
            insert: None,
            pending_retired: None,
        };
        control_tx
            .push(Control::AttachRecorder(
                recorder_tx,
                recorder_signal.clone(),
            ))
            .expect("attach recorder command");
        control_tx
            .push(Control::AttachMonitor(tap(&frames)))
            .expect("attach monitor command");
        cb.process(&[256i32, 512, -256, 0]);
        assert!(matches!(
            retired_rx.pop().unwrap(),
            Retired::AttachedRecorder
        ));
        assert!(matches!(
            retired_rx.pop().unwrap(),
            Retired::AttachedMonitor
        ));
        let (mut first, mut second) = ([0; 2], [0; 2]);
        recorder_rx.pop_entire_slice(&mut first).unwrap();
        recorder_rx.pop_entire_slice(&mut second).unwrap();
        assert_eq!(first[0], super::super::capture_sample(256i32));
        assert_eq!(first[1], super::super::capture_sample(512i32));
        assert_eq!(second[0], super::super::capture_sample(-256i32));
        assert_eq!(second[1], 0);
        assert_eq!(
            frames.lock().unwrap()[0],
            first[..2],
            "monitor receives the same converted frame"
        );
        assert_eq!(frames.lock().unwrap()[1], second[..2]);
        assert!(!signal.failed.load(Ordering::Relaxed));
    }

    #[test]
    fn recorder_overflow_fails_only_the_recorder() {
        let (mut control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, _) = rtrb::RingBuffer::new(8);
        let (recorder_tx, mut recorder_rx) = rtrb::RingBuffer::<i32>::new(1);
        let signal = stream_signal();
        let recorder_signal = recorder_signal();
        let frames: Frames = Arc::new(Mutex::new(Vec::new()));
        let mut cb = CaptureCallback {
            channels: 1,
            rate: 48_000,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal: signal.clone(),
            recorder: None,
            monitor: None,
            insert: None,
            pending_retired: None,
        };
        control_tx
            .push(Control::AttachRecorder(
                recorder_tx,
                recorder_signal.clone(),
            ))
            .expect("attach recorder command");
        control_tx
            .push(Control::AttachMonitor(tap(&frames)))
            .expect("attach monitor command");
        cb.process(&[256i32]);
        cb.process(&[512i32]);
        cb.process(&[768i32]);
        assert_eq!(
            recorder_rx.pop().unwrap(),
            super::super::capture_sample(256i32)
        );
        assert!(recorder_rx.pop().is_err());
        assert!(recorder_signal.failed.load(Ordering::Relaxed));
        assert_eq!(recorder_signal.reason.load(Ordering::Acquire), 2);
        assert_eq!(recorder_signal.xruns.load(Ordering::Relaxed), 1);
        assert_eq!(frames.lock().unwrap().len(), 3, "monitor saw every frame");
        assert!(!signal.failed.load(Ordering::Relaxed));
    }

    #[test]
    fn detach_returns_sinks_outside_the_callback() {
        let (mut control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, mut retired_rx) = rtrb::RingBuffer::new(8);
        let (recorder_tx, mut recorder_rx) = rtrb::RingBuffer::<i32>::new(4);
        let signal = stream_signal();
        let recorder_signal = recorder_signal();
        let frames: Frames = Arc::new(Mutex::new(Vec::new()));
        let mut cb = CaptureCallback {
            channels: 1,
            rate: 48_000,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal,
            recorder: Some((recorder_tx, recorder_signal)),
            monitor: Some(tap(&frames)),
            insert: None,
            pending_retired: None,
        };
        control_tx
            .push(Control::DetachRecorder)
            .expect("detach recorder command");
        control_tx
            .push(Control::DetachMonitor)
            .expect("detach monitor command");
        cb.process(&[256i32]);
        assert!(matches!(retired_rx.pop().unwrap(), Retired::Recorder(_)));
        assert!(matches!(retired_rx.pop().unwrap(), Retired::Monitor(_)));
        assert!(cb.recorder.is_none());
        assert!(cb.monitor.is_none());
        assert!(recorder_rx.pop().is_err());
        assert!(frames.lock().unwrap().is_empty());
    }

    #[test]
    fn layout_change_marks_stream_failure_and_stops_all_sinks() {
        let (_, control_rx) = rtrb::RingBuffer::<Control>::new(1);
        let (retired_tx, _) = rtrb::RingBuffer::new(8);
        let signal = stream_signal();
        let frames: Frames = Arc::new(Mutex::new(Vec::new()));
        let mut cb = CaptureCallback {
            channels: 2,
            rate: 48_000,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal: signal.clone(),
            recorder: None,
            monitor: Some(tap(&frames)),
            insert: None,
            pending_retired: None,
        };
        cb.process(&[256i32, 512, 768]);
        assert!(signal.failed.load(Ordering::Relaxed));
        assert_eq!(signal.reason.load(Ordering::Acquire), 1);
        assert!(frames.lock().unwrap().is_empty());
    }

    #[test]
    fn failed_stream_still_acknowledges_detach() {
        let (mut control_tx, control_rx) = rtrb::RingBuffer::new(8);
        let (retired_tx, mut retired_rx) = rtrb::RingBuffer::new(8);
        let signal = stream_signal();
        signal.failed.store(true, Ordering::Release);
        let mut cb = CaptureCallback {
            channels: 1,
            rate: 48_000,
            input_peaks: InputPeaks::new(),
            control_rx,
            retired_tx,
            signal,
            recorder: None,
            monitor: None,
            insert: None,
            pending_retired: None,
        };
        control_tx
            .push(Control::DetachRecorder)
            .expect("detach recorder command");
        control_tx
            .push(Control::DetachMonitor)
            .expect("detach monitor command");
        cb.process(&[256i32]);
        assert!(matches!(
            retired_rx.pop().unwrap(),
            Retired::DetachedRecorder
        ));
        assert!(matches!(
            retired_rx.pop().unwrap(),
            Retired::DetachedMonitor
        ));
    }
}
