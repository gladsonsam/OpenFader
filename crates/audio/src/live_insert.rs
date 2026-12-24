//! Live inputs through their plugin chains to outputs of the same device.
//!
//! The input callback only puts frames into a ring ([`InsertTap`]). The output
//! callback owns the [`Engine`]: it sends every block to the chains and plays
//! the block before. Neither waits, allocates, locks or opens anything. All of
//! that is done by [`LiveInserts`] on threads of its own; chains and returns go
//! to the callback and come back through rings.
//!
//! Frames are counted from the start. The callback that takes in the frames
//! from `at` on plays those from `at - delay` on, and `delay` is the largest
//! block the device asked for.
use crate::{
    insert_guard::{Alarm, Guard},
    plugin_links::{Links, Want},
    plugin_playback::Track,
    MAX_CHANNELS,
};
use openfader_plugins::{
    fallback::CEILING,
    link::{Block, ChainClient, PLACES},
    model::{MAX_BLOCK, MAX_CHAIN_CHANNELS},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::VecDeque,
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Frame = [i32; MAX_CHANNELS];

/// Frames worked on at once within a callback.
const CHUNK: usize = 256;
/// Largest block a device may ask for.
const LARGEST: usize = 8192;
/// Late blocks in a row until a chain is given up, and the least time for it as
/// a part of a second: with small blocks a short hiccup is many of them.
const MOST_MISSES: usize = 8;
const LEAST_TIME: usize = 25;
/// A chain that is late again and again without that is given up too. A late
/// frame costs `LATE`, a good one pays back 1: more than every ninth is too much.
const LATE: usize = 8;
const MOST_LATE: usize = 32;
const LEAST_LATE_TIME: usize = 6;
/// A louder sample is a fault of the plugin, +24 dBFS.
const LOUDEST: f32 = 15.848_932;
const LOWEST_DB: f64 = -60.0;
/// Seconds: a return waits for its chain before it starts without it, and a
/// chain that left the list is still replaced instead of played around.
const PATIENCE: usize = 3;
/// A chain that is not open for the block of the device is about to be opened
/// again. A return that was just turned on is silent meanwhile, so that this is
/// not heard; after this time it takes the chain as it is.
const SETTLE: Duration = Duration::from_secs(2);

const PUMP: Duration = Duration::from_millis(10);
/// The device has stopped calling.
const STALLED_AFTER: Duration = Duration::from_secs(1);

// Why a return ended. 0 is a return that is on.
const TURNED_OFF: u32 = 1;
const ALL_OFF: u32 = 2;
const CLOSED: u32 = 3;
const RISING: u32 = 4;
const STUCK: u32 = 5;
const NO_INPUT: u32 = 6;
const INPUT_FAILED: u32 = 7;
const OUTPUT_FAILED: u32 = 8;
const LAYOUT: u32 = 9;
const TOO_LARGE: u32 = 10;
const STALLED: u32 = 11;
const OTHER_RACK: u32 = 12;

/// `None` when the user knows.
fn text(reason: u32) -> Option<&'static str> {
    Some(match reason {
        0 | TURNED_OFF | ALL_OFF => return None,
        RISING => "Muted because the level kept rising like feedback. Check the routing before you turn it on again.",
        STUCK => "Muted because the level stayed at full scale. Check the routing before you turn it on again.",
        NO_INPUT => "Turned off because no input arrived.",
        INPUT_FAILED => "Turned off because the audio input failed.",
        OUTPUT_FAILED => "Turned off because the audio output failed.",
        LAYOUT => "Turned off because the outputs of the interface changed.",
        TOO_LARGE => "Turned off because the buffer of the interface is too large.",
        STALLED => "Turned off because the interface stopped asking for audio.",
        OTHER_RACK => "Turned off because the plugins of a recording were opened.",
        _ => "Turned off because the audio interface was closed.",
    })
}

fn error(text: &str) -> io::Error {
    io::Error::other(text)
}

/// Turns every live insert off at once, from any thread. What was asked for
/// before it cannot come on after it.
#[derive(Clone, Default)]
pub struct InsertSwitch(Arc<AtomicU32>);

impl InsertSwitch {
    pub fn off(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }

    /// Goes with a request to arm, taken when the request came in.
    pub fn count(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
}

/// Inputs and outputs are zero-based.
#[derive(Clone, Debug, Deserialize)]
pub struct InsertRequest {
    pub input: usize,
    pub output: usize,
    pub level_db: f64,
    #[serde(default)]
    pub confirmed: bool,
}

impl InsertRequest {
    pub fn check(&self, inputs: usize, outputs: usize) -> io::Result<()> {
        if !self.confirmed {
            return Err(error("Confirm the routing before you turn this on."));
        }
        if outputs == 0 {
            return Err(error("This audio interface has no outputs."));
        }
        if self.input >= inputs.min(MAX_CHANNELS) {
            return Err(error("This interface does not have this input."));
        }
        if self.output >= outputs {
            return Err(error("This interface does not have this output."));
        }
        check_level(self.level_db)
    }
}

fn check_level(db: f64) -> io::Result<()> {
    if !(LOWEST_DB..=0.0).contains(&db) {
        return Err(error("The level must be between -60 and 0 dB."));
    }
    Ok(())
}

fn linear(db: f64) -> f32 {
    (10f64.powf(db / 20.0) as f32).min(1.0)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InsertStatus {
    /// At least one return is on.
    pub running: bool,
    /// Why all of them ended, when it was not the user.
    pub reason: Option<String>,
    pub sample_rate: u32,
    /// Most frames the device asked for at once; 0 while unknown.
    pub block: u32,
    /// What this adds to the delay of the interface and the plugins.
    pub delay_frames: u32,
    pub delay_ms: f32,
    /// Delay of the interface itself, as its driver tells; 0 while unknown.
    #[serde(default)]
    pub input_frames: u32,
    #[serde(default)]
    pub output_frames: u32,
    pub missed_blocks: u64,
    /// How often the signal had to stop and fade in again.
    pub interruptions: u64,
    pub returns: Vec<InsertReturn>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InsertReturn {
    pub input: usize,
    pub output: usize,
    pub armed: bool,
    pub level_db: f64,
    pub peak: f32,
    pub muted: Option<String>,
    /// `none`, `waiting` or `active`.
    pub plugins: String,
    pub plugin_delay_frames: u32,
}

/// One input, seen from both sides.
struct Slot {
    ended: AtomicU32,
    level: AtomicU32,
    peak: AtomicU32,
    /// A chain is meant to be here, and one is heard.
    covered: AtomicBool,
    wet: AtomicBool,
    latency: AtomicU32,
}

struct Shared {
    switch: InsertSwitch,
    /// Ends everything until the outputs are opened again.
    failure: AtomicU32,
    closing: AtomicBool,
    /// Nothing is left in the callback and the device got silence.
    quiet: AtomicBool,
    beats: AtomicU64,
    block: AtomicU32,
    delay: AtomicU32,
    /// Of the interface itself, as its driver tells.
    input_delay: AtomicU32,
    output_delay: AtomicU32,
    /// Thread of the input callback, 0 before the first frame.
    input_thread: AtomicUsize,
    misses: AtomicU64,
    gaps: AtomicU64,
    slots: [Slot; MAX_CHANNELS],
}

impl Shared {
    /// The first reason stays.
    fn fail(&self, reason: u32) {
        let (order, other) = (Ordering::AcqRel, Ordering::Acquire);
        let _ = self.failure.compare_exchange(0, reason, order, other);
    }
}

fn load(value: &AtomicU32) -> f32 {
    f32::from_bits(value.load(Ordering::Relaxed))
}

/// The last frames of one signal, by their number.
struct History {
    data: Box<[f32]>,
    begin: u64,
}

impl History {
    fn new(frames: usize) -> Self {
        // Written once so that the memory is there before the callback is.
        let mut data = vec![1.0f32; frames.next_power_of_two()];
        std::hint::black_box(&mut data).fill(0.0);
        Self {
            data: data.into_boxed_slice(),
            begin: u64::MAX,
        }
    }

    fn write(&mut self, at: u64, samples: &[f32]) {
        self.begin = self.begin.min(at);
        let mask = self.data.len() - 1;
        for (i, sample) in samples.iter().enumerate() {
            self.data[(at as usize).wrapping_add(i) & mask] = *sample;
        }
    }

    fn read(&self, at: u64, samples: &mut [f32]) {
        let mask = self.data.len() - 1;
        for (i, sample) in samples.iter_mut().enumerate() {
            let known = at + i as u64 >= self.begin;
            let value = self.data[(at as usize).wrapping_add(i) & mask];
            *sample = if known { value } else { 0.0 };
        }
    }
}

#[derive(Clone, Copy)]
struct Sent {
    number: u64,
    start: u64,
    frames: usize,
}

/// A chain in the callback.
struct Chain {
    channels: [usize; MAX_CHAIN_CHANNELS],
    count: usize,
    client: ChainClient,
    piece: usize,
    sent: VecDeque<Sent>,
    /// One answer, channel after channel.
    answer: Vec<f32>,
    wet: Vec<History>,
    /// Processed frames that are there, without a hole.
    from: u64,
    to: u64,
    /// First frame since the plugins started from silence.
    began: u64,
    reset: bool,
    latency: usize,
    longest: usize,
    /// It has the frames for this callback.
    good: bool,
    primed: bool,
    /// It was of use before, so it has no excuse for a slow start.
    proven: bool,
    /// Frames it was late for: in a row, and in all.
    missed: usize,
    late: usize,
    /// Frames it was waited for before it was of use.
    waited: usize,
    dead: bool,
}

impl Chain {
    fn new(want: &Want, client: ChainClient, rate: usize) -> Self {
        let mut channels = [0; MAX_CHAIN_CHANNELS];
        let count = want.channels.len().min(MAX_CHAIN_CHANNELS);
        channels[..count].copy_from_slice(&want.channels[..count]);
        let piece = (want.link.max_block as usize).min(LARGEST);
        Self {
            channels,
            count,
            client,
            piece,
            sent: VecDeque::with_capacity(PLACES),
            answer: vec![0.0; piece * count],
            wet: (0..count).map(|_| History::new(LARGEST * 4)).collect(),
            from: 0,
            to: 0,
            began: 0,
            reset: true,
            latency: 0,
            longest: rate,
            good: false,
            primed: false,
            proven: false,
            missed: 0,
            late: 0,
            waited: 0,
            dead: false,
        }
    }

    fn channels(&self) -> &[usize] {
        &self.channels[..self.count]
    }

    /// Take what is done. False when the chain is of no use any more.
    fn collect(&mut self) -> bool {
        while let Some(sent) = self.sent.front().copied() {
            let mut outputs: [&mut [f32]; MAX_CHAIN_CHANNELS] =
                std::array::from_fn(|_| Default::default());
            let rows = self.answer.chunks_exact_mut(self.piece);
            for (output, row) in outputs.iter_mut().zip(rows) {
                *output = &mut row[..sent.frames];
            }
            match self.client.collect(sent.number, &mut outputs[..self.count]) {
                Block::Pending => return true,
                Block::Failed => return false,
                Block::Ready => {}
            }
            self.sent.pop_front();
            for (row, wet) in self.answer.chunks_exact(self.piece).zip(&mut self.wet) {
                let row = &row[..sent.frames];
                if row.iter().any(|x| x.abs() > LOUDEST) {
                    return false;
                }
                wet.write(sent.start, row);
            }
            self.latency = (self.client.latency() as usize).min(self.longest);
            if self.to != sent.start {
                self.from = sent.start;
            }
            self.to = sent.start + sent.frames as u64;
            // Before this the plugins give the silence they started with.
            self.from = self.from.max(self.began + self.latency as u64);
        }
        true
    }

    /// Hand over the frames from `at` on.
    fn send(&mut self, at: u64, frames: usize, planes: &[f32]) {
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(self.piece);
            let mut inputs: [&[f32]; MAX_CHAIN_CHANNELS] = [&[]; MAX_CHAIN_CHANNELS];
            for (input, channel) in inputs.iter_mut().zip(&self.channels[..self.count]) {
                *input = &planes[channel * LARGEST + done..][..n];
            }
            let start = at + done as u64;
            let sent = self.client.submit(&inputs[..self.count], n, self.reset);
            if let Some(number) = sent {
                if std::mem::take(&mut self.reset) {
                    self.began = start;
                }
                self.sent.push_back(Sent {
                    number,
                    start,
                    frames: n,
                });
            } else {
                // A hole in the input; go on from silence after it.
                self.reset = true;
                self.primed = false;
            }
            done += n;
        }
    }

    /// `at` is the first new frame, `play` the first one that is heard now.
    fn exchange(&mut self, at: u64, play: u64, frames: usize, rate: usize, planes: &[f32]) -> bool {
        self.good = false;
        if !self.collect() {
            self.dead = true;
            return false;
        }
        self.good = self.from <= play && self.to >= play + frames as u64;
        let most = (MOST_MISSES * frames).max(rate / LEAST_TIME);
        let mut missed = false;
        if self.good {
            (self.primed, self.proven) = (true, true);
            self.missed = 0;
            self.late = self.late.saturating_sub(frames);
            self.waited = self.waited.saturating_sub(frames);
        } else if self.primed {
            missed = true;
            self.missed += frames;
            self.late += LATE * frames;
            let late = (MOST_LATE * frames).max(rate / LEAST_LATE_TIME);
            self.dead = self.missed >= most || self.late >= LATE * late;
        } else {
            self.waited += frames;
            self.dead = self.waited > 2 * rate + self.latency;
        }
        // All places can be taken before that; then nothing is sent or missed.
        if let (true, Some(sent)) = (self.proven, self.sent.front()) {
            self.dead |= play.saturating_sub(sent.start) >= most as u64;
        }
        if !self.dead {
            self.send(at, frames, planes);
        }
        missed
    }
}

/// One input on its way to one output.
struct Return {
    input: usize,
    output: usize,
    stamp: u32,
    dry: History,
    track: Track,
    guard: Guard,
    latency: usize,
    /// The delay before the last change, and the way from it to the new one.
    before: usize,
    turned: f32,
    patience: usize,
    /// Smoothed level, and the fade from silence.
    gain: f32,
    fade: f32,
    fade_step: f32,
    /// What was heard last runs out within 5 ms.
    last: f32,
    tail: f32,
    fall: f32,
    fall_step: f32,
    ending: u32,
}

/// What all returns need in one callback.
struct Moment<'a> {
    shared: &'a Shared,
    chains: &'a [Option<Box<Chain>>; MAX_CHANNELS],
    play: u64,
    rate: usize,
    width: usize,
    /// False when there is nothing to play now.
    live: bool,
}

impl Return {
    fn new(request: &InsertRequest, stamp: u32, rate: usize) -> Self {
        Self {
            input: request.input,
            output: request.output,
            stamp,
            dry: History::new(rate + LARGEST * 4),
            track: Track::new(rate as u32),
            guard: Guard::new(rate),
            latency: 0,
            before: 0,
            turned: 1.0,
            patience: PATIENCE * rate,
            gain: 0.0,
            fade: 0.0,
            fade_step: 1.0 / rate as f32,
            last: 0.0,
            tail: 0.0,
            fall: 0.0,
            fall_step: 200.0 / rate as f32,
            ending: 0,
        }
    }

    /// Silence from here on, then a new fade.
    fn cut(&mut self) {
        if self.last != 0.0 {
            (self.tail, self.fall) = (self.last, 1.0);
        }
        self.fade = 0.0;
        self.guard.reset();
    }

    fn end(&mut self, reason: u32, slot: &Slot) {
        if self.ending == 0 {
            self.ending = reason;
            slot.ended.store(reason, Ordering::Release);
            self.cut();
        }
    }

    fn ended(&self) -> bool {
        self.ending != 0 && self.fall == 0.0
    }

    fn play<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, now: &Moment, out: &mut [T]) {
        let slot = &now.shared.slots[self.input];
        let frames = out.len() / now.width;
        let mut peak = 0.0f32;
        for (index, out) in out.chunks_mut(CHUNK * now.width).enumerate() {
            let mut block = [0.0; CHUNK];
            let block = &mut block[..out.len() / now.width];
            let mut reason = 0;
            if now.live && self.ending == 0 {
                reason = self.signal(now, slot, now.play + (index * CHUNK) as u64, block);
            }
            for (out, sample) in out.chunks_exact_mut(now.width).zip(block) {
                let sample = *sample + self.tail * self.fall;
                self.fall = (self.fall - self.fall_step).max(0.0);
                self.last = if sample.is_finite() {
                    sample.clamp(-CEILING, CEILING)
                } else {
                    0.0
                };
                peak = peak.max(self.last.abs());
                out[self.output] = T::from_sample(self.last);
            }
            if reason != 0 {
                self.end(reason, slot);
            }
        }
        let held = load(&slot.peak) * (-(frames as f32) / (now.rate as f32 * 0.3)).exp();
        slot.peak.store(peak.max(held).to_bits(), Ordering::Relaxed);
    }

    /// The frames from `at` on, with level and fade. Returns why this return
    /// has to end, or 0.
    fn signal(&mut self, now: &Moment, slot: &Slot, at: u64, block: &mut [f32]) -> u32 {
        let covered = slot.covered.load(Ordering::Acquire);
        let mut chains = now.chains.iter().flatten();
        let found = chains.find_map(|chain| {
            let mut channels = chain.channels().iter();
            let index = channels.position(|channel| *channel == self.input)?;
            Some((chain, index))
        });
        let wet = found.filter(|(chain, _)| chain.good && covered);
        slot.wet.store(wet.is_some(), Ordering::Relaxed);
        let level = load(&slot.level).min(1.0);
        if self.fade == 0.0 {
            if covered && wet.is_none() && self.patience > 0 {
                self.patience = self.patience.saturating_sub(block.len());
                return 0;
            }
            self.track.presence = f32::from(u8::from(covered));
            self.gain = level;
        }
        let latency = match wet {
            Some((chain, _)) => chain.latency,
            None if !covered && self.track.presence == 0.0 => 0,
            None => self.latency,
        };
        if self.fade == 0.0 {
            (self.latency, self.turned) = (latency, 1.0);
        } else if self.turned == 1.0 && latency != self.latency {
            // Heard already: a jump in time would click.
            self.before = std::mem::replace(&mut self.latency, latency);
            self.turned = 0.0;
        }
        slot.latency.store(self.latency as u32, Ordering::Relaxed);

        let n = block.len();
        let (mut dry, mut processed) = ([0.0; CHUNK], [0.0; CHUNK]);
        let (dry, processed) = (&mut dry[..n], &mut processed[..n]);
        let near = 100.0 / now.rate as f32;
        self.dry.read(at - self.latency as u64, dry);
        if self.turned < 1.0 {
            let mut old = [0.0; CHUNK];
            let old = &mut old[..n];
            self.dry.read(at - self.before as u64, old);
            for (dry, old) in dry.iter_mut().zip(old.iter()) {
                self.turned = (self.turned + near).min(1.0);
                *dry = old * (1.0 - self.turned) + *dry * self.turned;
            }
        }
        if let Some((chain, index)) = wet {
            chain.wet[index].read(at, processed);
        }
        self.track.covered = covered;
        let wet = wet.is_some().then_some(&*processed);
        self.track.render(dry, wet, block, now.rate);

        let mut reason = 0;
        for (sample, dry) in block.iter_mut().zip(dry.iter()) {
            let signal = if sample.is_finite() { *sample } else { 0.0 };
            self.gain += (level - self.gain) * near;
            if (level - self.gain).abs() < 1e-5 {
                self.gain = level;
            }
            let levelled = signal * self.gain;
            self.fade = (self.fade + self.fade_step).min(1.0);
            *sample = levelled * self.fade;
            let alarm = self.guard.sample(*dry, signal, levelled, *sample);
            if let (Some(alarm), 0) = (alarm, reason) {
                reason = match alarm {
                    Alarm::Rising => RISING,
                    Alarm::Stuck => STUCK,
                };
            }
        }
        reason
    }
}

enum Command {
    Arm(Box<Return>),
    Disarm(usize, u32),
    Chain(usize, Box<Chain>),
    Unchain(usize),
}

/// On the way back, to be dropped outside the callback.
enum Retired {
    Return(Box<Return>),
    Chain(Box<Chain>),
}

/// Input side. A full ring means that the output does not run; the frames are
/// dropped then and nothing else happens.
pub(crate) struct InsertTap {
    ring: rtrb::Producer<Frame>,
    shared: Arc<Shared>,
    rate: u32,
    known: bool,
}

/// A number no other living thread has, never 0. Neither locks nor allocates.
fn this_thread() -> usize {
    thread_local!(static HERE: u8 = const { 0 });
    HERE.with(|here| std::ptr::from_ref(here).addr())
}

fn frames_of(time: Duration, rate: u32) -> u32 {
    (time.as_secs_f64() * f64::from(rate)).round() as u32
}

impl InsertTap {
    pub(crate) fn push(&mut self, samples: &[i32]) {
        if !std::mem::replace(&mut self.known, true) {
            let thread = &self.shared.input_thread;
            thread.store(this_thread(), Ordering::Release);
        }
        let mut frame = [0; MAX_CHANNELS];
        let n = samples.len().min(MAX_CHANNELS);
        frame[..n].copy_from_slice(&samples[..n]);
        let _ = self.ring.push(frame);
    }

    /// How old the frames of this callback are, once for each.
    pub(crate) fn note_delay(&mut self, delay: Duration) {
        let frames = frames_of(delay, self.rate);
        self.shared.input_delay.store(frames, Ordering::Relaxed);
    }
}

/// Plugins get real-time priority where the system allows it. A callback of the
/// interface has to come before them, or they could hold up a recording. Called
/// once by each callback thread; it does not wait.
pub(crate) fn above_plugins() {
    // The other systems give their callback threads such a priority.
    #[cfg(target_os = "linux")]
    // SAFETY: valid values for the calling thread. A refusal changes nothing.
    unsafe {
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = 20;
        let policy = libc::SCHED_FIFO | libc::SCHED_RESET_ON_FORK;
        libc::sched_setscheduler(0, policy, &param);
    }
}

/// How the output keeps in step with the input.
struct Clock {
    /// Frames left in the ring on purpose, against jitter.
    cushion: usize,
    waiting: bool,
    starved: usize,
    /// Fewest frames left over in the last second.
    lowest: usize,
    window: usize,
    last_gap: Option<u64>,
    /// Fewest frames left over since then, without the last second: a gap
    /// empties the ring before it is one.
    spare: usize,
}

/// Seconds without a gap that show how much of a larger cushion is not needed.
const CALM: u64 = 60;

/// Lives in the output callback.
pub(crate) struct Engine {
    shared: Arc<Shared>,
    input: rtrb::Consumer<Frame>,
    commands: rtrb::Consumer<Command>,
    retired: rtrb::Producer<Retired>,
    outputs: usize,
    rate: usize,
    /// Both callbacks come one after the other on one thread.
    together: bool,
    /// Whether that is so was looked at.
    compared: bool,
    raised: bool,
    /// The new block, `LARGEST` frames for each input.
    planes: Vec<f32>,
    chains: [Option<Box<Chain>>; MAX_CHANNELS],
    returns: [Option<Box<Return>>; MAX_CHANNELS],
    clock: Clock,
    at: u64,
    delay: usize,
    silent: u32,
}

impl Engine {
    pub(crate) fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, out: &mut [T]) {
        if !std::mem::replace(&mut self.raised, true) {
            above_plugins();
        }
        out.fill(T::EQUILIBRIUM);
        self.shared.beats.fetch_add(1, Ordering::Relaxed);
        self.obey();
        let frames = out.len() / self.outputs;
        let mut live = false;
        if !out.len().is_multiple_of(self.outputs) {
            self.shared.fail(LAYOUT);
        } else if frames > LARGEST {
            self.shared.fail(TOO_LARGE);
        } else if frames > 0 {
            self.shared
                .block
                .fetch_max(frames as u32, Ordering::Relaxed);
            live = self.receive(frames);
        }
        let play = self.at - self.delay as u64;
        if live {
            self.exchange(play, frames);
        }

        let failure = self.shared.failure.load(Ordering::Acquire);
        let closing = self.shared.closing.load(Ordering::Acquire);
        let count = self.shared.switch.count();
        let now = Moment {
            shared: &self.shared,
            chains: &self.chains,
            play,
            rate: self.rate,
            width: self.outputs,
            live,
        };
        let whole = frames * self.outputs;
        for back in self.returns.iter_mut().flatten() {
            let slot = &self.shared.slots[back.input];
            if back.stamp != count {
                back.end(ALL_OFF, slot);
            } else if failure != 0 {
                back.end(failure, slot);
            } else if closing {
                back.end(CLOSED, slot);
            }
            back.play(&now, &mut out[..whole]);
        }
        if live {
            self.at += frames as u64;
        }
        self.clear(closing);
    }

    /// How long until the frames of this callback are heard.
    pub(crate) fn note_delay(&mut self, delay: Duration) {
        let frames = frames_of(delay, self.rate as u32);
        self.shared.output_delay.store(frames, Ordering::Relaxed);
    }

    fn obey(&mut self) {
        // Every command gives back one object at most.
        while self.retired.slots() > 0 {
            let Ok(command) = self.commands.pop() else {
                return;
            };
            let back = match command {
                Command::Arm(new) => {
                    let taken = self.returns[new.input].is_some()
                        || new.output >= self.outputs
                        || (self.returns.iter().flatten()).any(|old| old.output == new.output);
                    if taken {
                        let slot = &self.shared.slots[new.input];
                        slot.ended.store(CLOSED, Ordering::Release);
                        Some(Retired::Return(new))
                    } else {
                        let index = new.input;
                        self.returns[index] = Some(new);
                        None
                    }
                }
                Command::Disarm(input, reason) => {
                    if let Some(back) = &mut self.returns[input] {
                        back.end(reason, &self.shared.slots[input]);
                    }
                    None
                }
                Command::Chain(index, new) => self.chains[index].replace(new).map(Retired::Chain),
                Command::Unchain(index) => self.chains[index].take().map(Retired::Chain),
            };
            if let Some(back) = back {
                let _ = self.retired.push(back);
            }
        }
    }

    /// Take `frames` frames out of the ring. False when they are not there.
    fn receive(&mut self, frames: usize) -> bool {
        if frames > self.delay {
            // More time for the chains, from here on.
            self.delay = frames;
            if !self.together {
                self.clock.cushion = self.clock.cushion.max(frames);
            }
            self.clock.waiting = true;
            self.interrupt();
        }
        if !self.compared {
            // Before the first frame, so nothing was heard yet.
            let input = self.shared.input_thread.load(Ordering::Acquire);
            self.compared = input != 0;
            if input == this_thread() {
                self.together = true;
                self.clock.cushion = 0;
            }
        }
        let ready = self.input.slots();
        let clock = &mut self.clock;
        let wanted = frames + clock.cushion;
        if clock.waiting {
            if ready < wanted {
                clock.starved += frames;
                if clock.starved > self.rate {
                    self.shared.fail(NO_INPUT);
                }
                return false;
            }
            clock.waiting = false;
            (clock.lowest, clock.window) = (usize::MAX, 0);
            self.skip(ready - wanted);
        } else if ready < frames {
            clock.waiting = true;
            clock.starved = 0;
            // Once may be chance; twice within 10 s needs a larger cushion. What
            // was never used of it goes again: here the sound stops anyway.
            let rate = self.rate as u64;
            let since = clock.last_gap.map_or(u64::MAX, |at| self.at - at);
            if since < 10 * rate {
                let more = clock.cushion.max(frames);
                clock.cushion = (clock.cushion + more).min(LARGEST);
            } else if since > CALM * rate {
                let least = if self.together { 0 } else { self.delay };
                let unused = clock.spare.min(clock.cushion) / 2;
                clock.cushion = (clock.cushion - unused).max(least);
            }
            clock.spare = usize::MAX;
            clock.last_gap = Some(self.at);
            self.interrupt();
            return false;
        }
        self.clock.starved = 0;

        let mut used = [false; MAX_CHANNELS];
        for back in self.returns.iter().flatten() {
            used[back.input] = true;
        }
        for chain in self.chains.iter().flatten() {
            chain
                .channels()
                .iter()
                .for_each(|&input| used[input] = true);
        }
        let Ok(chunk) = self.input.read_chunk(frames) else {
            return false;
        };
        let (first, second) = chunk.as_slices();
        let planes = self.planes.as_chunks_mut::<LARGEST>().0;
        for (input, plane) in planes.iter_mut().enumerate() {
            if used[input] {
                for (sample, frame) in plane.iter_mut().zip(first.iter().chain(second)) {
                    *sample = frame[input] as f32 / 8_388_608.0;
                }
            }
        }
        chunk.commit_all();
        for back in self.returns.iter_mut().flatten() {
            let plane = &self.planes[back.input * LARGEST..][..frames];
            back.dry.write(self.at, plane);
        }

        // An output that missed its turn leaves frames behind for good.
        let clock = &mut self.clock;
        clock.lowest = clock.lowest.min(self.input.slots());
        clock.window += frames;
        if clock.window >= self.rate {
            clock.spare = clock.spare.min(clock.lowest);
            let extra = clock.lowest.saturating_sub(clock.cushion);
            (clock.lowest, clock.window) = (usize::MAX, 0);
            if extra >= frames {
                self.skip(extra);
                self.interrupt();
            }
        }
        let delay = self.delay + self.clock.cushion;
        self.shared.delay.store(delay as u32, Ordering::Relaxed);
        true
    }

    fn skip(&mut self, frames: usize) {
        if let Ok(old) = self.input.read_chunk(frames) {
            old.commit_all();
        }
    }

    fn interrupt(&mut self) {
        let mut heard = false;
        for back in self.returns.iter_mut().flatten() {
            heard |= back.fade > 0.0;
            back.cut();
        }
        if heard {
            self.shared.gaps.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn exchange(&mut self, play: u64, frames: usize) {
        for chain in self.chains.iter_mut().flatten() {
            if !chain.dead && chain.exchange(self.at, play, frames, self.rate, &self.planes) {
                self.shared.misses.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Hand back what has ended.
    fn clear(&mut self, closing: bool) {
        for place in &mut self.returns {
            if self.retired.slots() > 0 && place.as_ref().is_some_and(|back| back.ended()) {
                if let Some(back) = place.take() {
                    self.shared.slots[back.input]
                        .peak
                        .store(0, Ordering::Relaxed);
                    let _ = self.retired.push(Retired::Return(back));
                }
            }
        }
        for place in &mut self.chains {
            let ends = place.as_ref().is_some_and(|chain| closing || chain.dead);
            if self.retired.slots() > 0 && ends {
                if let Some(chain) = place.take() {
                    let _ = self.retired.push(Retired::Chain(chain));
                }
            }
        }
        let empty = self.returns.iter().all(Option::is_none);
        if closing && empty && self.chains.iter().all(Option::is_none) {
            // Some drivers go on with their last buffers after the end.
            self.silent += 1;
            if self.silent > 3 {
                self.shared.quiet.store(true, Ordering::Release);
            }
        }
    }
}

struct Entry {
    input: usize,
    output: usize,
    level_db: f64,
    stamp: u32,
    /// The callback has given it back.
    back: bool,
    /// When a chain for it was last in the list.
    covered: Option<Instant>,
    since: Instant,
}

struct Control {
    shared: Arc<Shared>,
    commands: rtrb::Producer<Command>,
    retired: rtrb::Consumer<Retired>,
    links: Links,
    /// By their place in the callback.
    placed: [Option<Want>; MAX_CHANNELS],
    entries: Vec<Entry>,
    outputs: usize,
    inputs: usize,
    rate: u32,
    exact: bool,
    input_failed: Arc<AtomicBool>,
    output_failed: Arc<AtomicBool>,
    beat: (u64, Instant),
}

impl Control {
    fn slot(&self, input: usize) -> &Slot {
        &self.shared.slots[input]
    }

    fn is_on(&self, entry: &Entry) -> bool {
        !entry.back
            && entry.stamp == self.shared.switch.count()
            && self.slot(entry.input).ended.load(Ordering::Acquire) == 0
            && self.shared.failure.load(Ordering::Acquire) == 0
    }

    fn armed(&self) -> bool {
        self.entries.iter().any(|entry| self.is_on(entry))
    }

    fn reason(&self, entry: &Entry) -> Option<&'static str> {
        if self.is_on(entry) || entry.stamp != self.shared.switch.count() {
            return None;
        }
        text(match self.slot(entry.input).ended.load(Ordering::Acquire) {
            0 => self.shared.failure.load(Ordering::Acquire),
            ended => ended,
        })
    }

    fn pump(&mut self) {
        while let Ok(back) = self.retired.pop() {
            match back {
                Retired::Return(back) => {
                    for entry in &mut self.entries {
                        entry.back |= entry.input == back.input;
                    }
                }
                // Its entry stays in `placed`, so only a new link comes back.
                Retired::Chain(chain) if chain.dead => chain.client.give_up(),
                Retired::Chain(_) => {}
            }
        }
        let mut entries = std::mem::take(&mut self.entries);
        entries.retain(|entry| !entry.back || self.reason(entry).is_some());
        self.entries = entries;

        if self.input_failed.load(Ordering::Acquire) {
            self.shared.fail(INPUT_FAILED);
        }
        if self.output_failed.load(Ordering::Acquire) {
            self.shared.fail(OUTPUT_FAILED);
        }
        let beats = self.shared.beats.load(Ordering::Relaxed);
        if beats != self.beat.0 || !self.armed() {
            self.beat = (beats, Instant::now());
        } else if self.beat.1.elapsed() > STALLED_AFTER {
            self.shared.fail(STALLED);
        }
        self.links.look();
        self.follow();
    }

    /// Bring the chains in the callback in line with the list.
    fn follow(&mut self) {
        if self.links.foreign() {
            for index in 0..self.entries.len() {
                if self.is_on(&self.entries[index]) {
                    let input = self.entries[index].input;
                    let _ = self.commands.push(Command::Disarm(input, OTHER_RACK));
                }
            }
        }
        let mut on = [false; MAX_CHANNELS];
        for index in 0..self.entries.len() {
            let entry = &self.entries[index];
            let input = entry.input;
            on[input] = self.is_on(entry);
            let listed = (self.links.wanted().iter()).any(|want| want.channels.contains(&input));
            let entry = &mut self.entries[index];
            if listed {
                entry.covered = Some(Instant::now());
            }
            let patience = Duration::from_secs(PATIENCE as u64);
            let covered = entry.covered.is_some_and(|at| at.elapsed() < patience);
            self.slot(input).covered.store(covered, Ordering::Release);
        }
        let needed = |want: &Want| want.channels.iter().any(|&channel| on[channel]);
        for (index, placed) in self.placed.iter_mut().enumerate() {
            let ends = placed
                .as_ref()
                .is_some_and(|want| !needed(want) || !self.links.wanted().contains(want));
            if ends && self.commands.push(Command::Unchain(index)).is_ok() {
                *placed = None;
            }
        }
        while let Some((want, client)) = self.links.connected() {
            if !needed(&want) {
                continue;
            }
            let Some(index) = self.placed.iter().position(Option::is_none) else {
                break;
            };
            if let Some(client) = client {
                let chain = Chain::new(&want, client, self.rate as usize);
                if (self.commands)
                    .push(Command::Chain(index, Box::new(chain)))
                    .is_err()
                {
                    continue;
                }
            }
            self.placed[index] = Some(want);
        }
        let block = self
            .shared
            .block
            .load(Ordering::Relaxed)
            .min(MAX_BLOCK as u32);
        let (entries, exact) = (&self.entries, self.exact && block != 0);
        let settles = |want: &Want| {
            let new = |entry: &Entry| {
                want.channels.contains(&entry.input) && entry.since.elapsed() < SETTLE
            };
            exact && want.link.max_block != block && entries.iter().any(new)
        };
        let placed = &self.placed;
        self.links.connect(|want| {
            needed(want) && !settles(want) && placed.iter().flatten().all(|placed| placed != want)
        });
    }

    fn arm(&mut self, request: &InsertRequest, stamp: u32) -> io::Result<()> {
        request.check(self.inputs, self.outputs)?;
        let clash = |entries: &[Entry]| {
            let same = |e: &Entry| e.input == request.input || e.output == request.output;
            entries.iter().any(|entry| !entry.back && same(entry))
        };
        self.pump();
        if let Some(text) = text(self.shared.failure.load(Ordering::Acquire)) {
            return Err(error(text));
        }
        for entry in self.entries.iter().filter(|entry| self.is_on(entry)) {
            if entry.input == request.input {
                return Err(error("This input is already on. Turn it off first."));
            }
            if entry.output == request.output {
                return Err(error("Another input already uses this output."));
            }
        }
        // One that has just ended is still fading.
        let start = Instant::now();
        while clash(&self.entries) {
            if start.elapsed() > Duration::from_millis(500) {
                return Err(error("The interface does not answer. Try again."));
            }
            thread::sleep(Duration::from_millis(5));
            self.pump();
        }
        self.links.look_now();
        if self.links.foreign() {
            return Err(error("The live plugins are not open."));
        }
        self.entries.retain(|entry| entry.input != request.input);
        let back = Box::new(Return::new(request, stamp, self.rate as usize));
        let level = linear(request.level_db).to_bits();
        let slot = self.slot(request.input);
        slot.level.store(level, Ordering::Relaxed);
        slot.peak.store(0, Ordering::Relaxed);
        slot.wet.store(false, Ordering::Relaxed);
        slot.latency.store(0, Ordering::Relaxed);
        slot.ended.store(0, Ordering::Release);
        self.entries.push(Entry {
            input: request.input,
            output: request.output,
            level_db: request.level_db,
            stamp,
            back: false,
            covered: None,
            since: Instant::now(),
        });
        // Says whether a chain covers it, before it is there.
        self.follow();
        if stamp != self.shared.switch.count() || self.commands.push(Command::Arm(back)).is_err() {
            self.entries.retain(|entry| entry.input != request.input);
            return Err(error("Live inserts were turned off in the meantime."));
        }
        Ok(())
    }

    fn disarm(&mut self, input: usize) -> io::Result<()> {
        self.pump();
        let known = self.entries.iter().position(|entry| entry.input == input);
        let Some(index) = known else {
            return Ok(());
        };
        let failed = self.shared.failure.load(Ordering::Acquire) != 0;
        if self.entries[index].back || failed {
            self.entries.remove(index);
            return Ok(());
        }
        if (self.commands)
            .push(Command::Disarm(input, TURNED_OFF))
            .is_err()
        {
            return Err(error(
                "The interface does not answer. Turn all inserts off.",
            ));
        }
        // It counts as off from here on; the callback says the same soon.
        self.slot(input).ended.store(TURNED_OFF, Ordering::Release);
        Ok(())
    }

    fn set_level(&mut self, input: usize, db: f64) -> io::Result<()> {
        check_level(db)?;
        let known = self.entries.iter().position(|entry| entry.input == input);
        let index = known
            .filter(|&index| self.is_on(&self.entries[index]))
            .ok_or_else(|| error("This input is not on."))?;
        self.entries[index].level_db = db;
        let level = linear(db).to_bits();
        self.slot(input).level.store(level, Ordering::Relaxed);
        Ok(())
    }

    fn status(&self) -> InsertStatus {
        let shared = &self.shared;
        let delay = shared.delay.load(Ordering::Relaxed);
        let entries = self.entries.iter().filter(|entry| {
            // What the user has turned off is gone at once.
            self.is_on(entry) || self.reason(entry).is_some()
        });
        InsertStatus {
            running: self.armed(),
            reason: text(shared.failure.load(Ordering::Acquire)).map(str::to_owned),
            sample_rate: self.rate,
            block: shared.block.load(Ordering::Relaxed),
            delay_frames: delay,
            delay_ms: delay as f32 * 1000.0 / self.rate as f32,
            input_frames: shared.input_delay.load(Ordering::Relaxed),
            output_frames: shared.output_delay.load(Ordering::Relaxed),
            missed_blocks: shared.misses.load(Ordering::Relaxed),
            interruptions: shared.gaps.load(Ordering::Relaxed),
            returns: entries
                .map(|entry| {
                    let (slot, armed) = (self.slot(entry.input), self.is_on(entry));
                    let covered = slot.covered.load(Ordering::Acquire);
                    let plugins = match (covered, slot.wet.load(Ordering::Relaxed)) {
                        (false, _) => "none",
                        (true, false) => "waiting",
                        (true, true) => "active",
                    };
                    InsertReturn {
                        input: entry.input,
                        output: entry.output,
                        armed,
                        level_db: entry.level_db,
                        peak: if armed { load(&slot.peak) } else { 0.0 },
                        muted: self.reason(entry).map(str::to_owned),
                        plugins: plugins.into(),
                        plugin_delay_frames: slot.latency.load(Ordering::Relaxed),
                    }
                })
                .collect(),
        }
    }
}

/// What the device has to fit, and where the list of chains is.
pub(crate) struct InsertSetup {
    pub(crate) list: PathBuf,
    pub(crate) inputs: usize,
    pub(crate) outputs: usize,
    pub(crate) rate: u32,
    /// Both callbacks are known to come in turn on one thread. Else the engine
    /// looks; on two threads the output stays a block behind, against jitter.
    pub(crate) together: bool,
    /// Whoever writes the list opens the chains for the block of this device.
    pub(crate) exact: bool,
    pub(crate) switch: InsertSwitch,
    pub(crate) input_failed: Arc<AtomicBool>,
    pub(crate) output_failed: Arc<AtomicBool>,
}

/// The side that may wait.
pub(crate) struct LiveInserts {
    control: Arc<Mutex<Control>>,
    done: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl LiveInserts {
    /// Nothing is on yet. The engine goes to the output, the tap to the input.
    pub(crate) fn open(setup: InsertSetup) -> io::Result<(Self, Engine, InsertTap)> {
        let InsertSetup {
            list,
            inputs,
            outputs,
            rate,
            together,
            exact,
            switch,
            input_failed,
            output_failed,
        } = setup;
        if inputs == 0 || inputs > MAX_CHANNELS || outputs == 0 || rate == 0 {
            return Err(error("This audio interface does not fit live inserts."));
        }
        let slot = |_| Slot {
            ended: AtomicU32::new(CLOSED),
            level: AtomicU32::new(0),
            peak: AtomicU32::new(0),
            covered: AtomicBool::new(false),
            wet: AtomicBool::new(false),
            latency: AtomicU32::new(0),
        };
        let shared = Arc::new(Shared {
            switch,
            failure: AtomicU32::new(0),
            closing: AtomicBool::new(false),
            quiet: AtomicBool::new(false),
            beats: AtomicU64::new(0),
            block: AtomicU32::new(0),
            delay: AtomicU32::new(0),
            input_delay: AtomicU32::new(0),
            output_delay: AtomicU32::new(0),
            input_thread: AtomicUsize::new(0),
            misses: AtomicU64::new(0),
            gaps: AtomicU64::new(0),
            slots: std::array::from_fn(slot),
        });
        let frames = (rate as usize / 4).max(LARGEST * 4);
        let (mut tap, mut input) = rtrb::RingBuffer::<Frame>::new(frames);
        // Touch the memory before the callbacks do.
        while tap.push([0; MAX_CHANNELS]).is_ok() {}
        while input.pop().is_ok() {}
        let (commands, obeyed) = rtrb::RingBuffer::new(256);
        let (back, retired) = rtrb::RingBuffer::new(256);
        let engine = Engine {
            shared: shared.clone(),
            input,
            commands: obeyed,
            retired: back,
            outputs,
            rate: rate as usize,
            together,
            compared: together,
            raised: false,
            planes: vec![1.0; inputs * LARGEST],
            chains: std::array::from_fn(|_| None),
            returns: std::array::from_fn(|_| None),
            clock: Clock {
                cushion: 0,
                waiting: true,
                starved: 0,
                lowest: usize::MAX,
                window: 0,
                last_gap: None,
                spare: usize::MAX,
            },
            // Far from zero, so that an earlier frame always has a number.
            at: 1 << 40,
            delay: 0,
            silent: 0,
        };
        let tap = InsertTap {
            ring: tap,
            shared: shared.clone(),
            rate,
            known: false,
        };
        let control = Arc::new(Mutex::new(Control {
            shared,
            commands,
            retired,
            links: Links::new(Some(list), json!("live"), inputs, rate),
            placed: std::array::from_fn(|_| None),
            entries: Vec::new(),
            outputs,
            inputs,
            rate,
            exact,
            input_failed,
            output_failed,
            beat: (0, Instant::now()),
        }));
        let done = Arc::new(AtomicBool::new(false));
        let (own, stop) = (control.clone(), done.clone());
        let worker = thread::Builder::new()
            .name("live inserts".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    lock(&own).pump();
                    thread::sleep(PUMP);
                }
            })?;
        let new = Self {
            control,
            done,
            worker: Some(worker),
        };
        Ok((new, engine, tap))
    }

    pub(crate) fn arm(&self, request: &InsertRequest, stamp: u32) -> io::Result<()> {
        lock(&self.control).arm(request, stamp)
    }

    pub(crate) fn disarm(&self, input: usize) -> io::Result<()> {
        lock(&self.control).disarm(input)
    }

    pub(crate) fn set_level(&self, input: usize, db: f64) -> io::Result<()> {
        lock(&self.control).set_level(input, db)
    }

    pub(crate) fn armed(&self) -> bool {
        lock(&self.control).armed()
    }

    /// The device or the input failed; only opening it again helps.
    pub(crate) fn failed(&self) -> bool {
        let control = lock(&self.control);
        control.shared.failure.load(Ordering::Acquire) != 0
    }

    pub(crate) fn status(&self) -> InsertStatus {
        lock(&self.control).status()
    }

    /// Fade out, take everything back and give the device silence. The stream
    /// may be dropped after this. Waits 300 ms at most.
    pub(crate) fn hush(&self) {
        let start = Instant::now();
        loop {
            let mut control = lock(&self.control);
            control.shared.closing.store(true, Ordering::Release);
            control.pump();
            let gone = control.output_failed.load(Ordering::Acquire);
            if gone || control.shared.quiet.load(Ordering::Acquire) {
                // What came back since then.
                control.pump();
                return;
            }
            drop(control);
            if start.elapsed() > Duration::from_millis(300) {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for LiveInserts {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn lock(control: &Mutex<Control>) -> MutexGuard<'_, Control> {
    control
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The whole path without a device, for checks from outside this crate.
#[doc(hidden)]
pub struct BareInsert {
    inserts: LiveInserts,
    pub switch: InsertSwitch,
    pub input_failed: Arc<AtomicBool>,
    pub output_failed: Arc<AtomicBool>,
}

/// Goes to the thread that stands for the input callback.
#[doc(hidden)]
pub struct BareInput(pub(crate) InsertTap);

/// Goes to the thread that stands for the output callback.
#[doc(hidden)]
pub struct BareOutput(Engine);

impl BareInsert {
    /// `list` is the file with the chains.
    pub fn open(
        list: PathBuf,
        (inputs, outputs): (usize, usize),
        rate: u32,
        together: bool,
    ) -> io::Result<(Self, BareInput, BareOutput)> {
        let switch = InsertSwitch::default();
        let input_failed = Arc::new(AtomicBool::new(false));
        let output_failed = Arc::new(AtomicBool::new(false));
        let (inserts, engine, tap) = LiveInserts::open(InsertSetup {
            list,
            inputs,
            outputs,
            rate,
            together,
            exact: false,
            switch: switch.clone(),
            input_failed: input_failed.clone(),
            output_failed: output_failed.clone(),
        })?;
        let new = Self {
            inserts,
            switch,
            input_failed,
            output_failed,
        };
        Ok((new, BareInput(tap), BareOutput(engine)))
    }

    pub fn arm(&self, request: &InsertRequest, stamp: u32) -> io::Result<()> {
        self.inserts.arm(request, stamp)
    }

    pub fn disarm(&self, input: usize) -> io::Result<()> {
        self.inserts.disarm(input)
    }

    pub fn set_level(&self, input: usize, db: f64) -> io::Result<()> {
        self.inserts.set_level(input, db)
    }

    pub fn status(&self) -> InsertStatus {
        self.inserts.status()
    }

    /// As before the device is closed.
    pub fn hush(&self) {
        self.inserts.hush();
    }
}

impl BareInput {
    /// One frame, 24 bit.
    pub fn push(&mut self, frame: &[i32]) {
        self.0.push(frame);
    }
}

impl BareOutput {
    /// Interleaved, all outputs of the device.
    pub fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, out: &mut [T]) {
        self.0.render(out);
    }
}
