//! Shared memory between the process that has the audio and one plugin chain.
//!
//! Eight places for blocks go round. A place belongs to one side at a time and
//! its `state` says to which; the sample data is written before the state
//! changes (release) and read after it was seen (acquire). Neither side trusts
//! the numbers it finds: they are read once, checked and then used.
use crate::{
    model::{MAX_BLOCK, MAX_CHAIN_CHANNELS},
    shm::{self, Place, Shared},
    wake::{self, Listener, Ringer},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    io,
    mem::{offset_of, size_of},
    sync::atomic::{
        AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
    time::{Duration, Instant},
};

const MAGIC: u32 = 0x4f46_504c;
const VERSION: u32 = 1;
/// Blocks that can be on the way at once.
pub const PLACES: usize = 8;
/// The host's audio thread shows itself at least this often.
const BEAT: Duration = Duration::from_millis(100);
/// Without a sign for this long the host counts as hung.
pub const HUNG_AFTER: Duration = Duration::from_secs(2);

// States of the link.
const RUNNING: u32 = 1;
const CLOSED: u32 = 2;

// States of a place. The client moves it from FREE, DONE and REFUSED, the host
// from SENT and BUSY.
const FREE: u32 = 0;
const SENT: u32 = 1;
const BUSY: u32 = 2;
const DONE: u32 = 3;
const REFUSED: u32 = 4;

const RESET: u32 = 1;

#[repr(C, align(64))]
struct PlaceHead {
    state: AtomicU32,
    frames: AtomicU32,
    flags: AtomicU32,
    /// Which client sent it.
    epoch: AtomicU32,
    number: AtomicU64,
}

#[repr(C, align(64))]
struct Header {
    magic: AtomicU32,
    version: AtomicU32,
    sample_rate: AtomicU32,
    max_block: AtomicU32,
    channels: AtomicU32,
    process: AtomicU32,
    state: AtomicU32,
    latency: AtomicU32,
    /// Bits of an `f32`.
    load: AtomicU32,
    heartbeat: AtomicU32,
    /// Counts the clients; the newest one owns the link.
    epoch: AtomicU32,
    /// The client that gave the chain up, by its count. The host has to start
    /// again then.
    given_up: AtomicU32,
    places: [PlaceHead; PLACES],
}

const DATA: usize = size_of::<Header>().next_multiple_of(1024);
const _: () = assert!(offset_of!(Header, places) == 64 && size_of::<PlaceHead>() == 64);

/// Everything the audio side needs to attach.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkInfo {
    /// Mapping name on Windows, directory with the mapped file elsewhere.
    pub name: String,
    pub sample_rate: u32,
    pub max_block: u32,
    pub channels: u16,
}

impl LinkInfo {
    fn check(&self) -> io::Result<()> {
        let sizes = (1..=MAX_BLOCK).contains(&(self.max_block as usize))
            && (1..=MAX_CHAIN_CHANNELS).contains(&(self.channels as usize));
        if !sizes {
            return Err(io::Error::other("block size or channel count out of range"));
        }
        if !(8_000..=768_000).contains(&self.sample_rate) {
            return Err(io::Error::other("sample rate out of range"));
        }
        Ok(())
    }
}

/// The mapping with its (already checked) sizes.
struct Memory {
    shared: Shared,
    max_block: usize,
    channels: usize,
}

impl Memory {
    /// Samples from one channel to the next, a whole number of cache lines.
    fn stride(max_block: usize) -> usize {
        max_block.next_multiple_of(16)
    }

    fn length(info: &LinkInfo) -> usize {
        let samples = Self::stride(info.max_block as usize) * info.channels as usize;
        DATA + PLACES * 2 * samples * size_of::<f32>()
    }

    fn header(&self) -> &Header {
        // SAFETY: the mapping is at least `DATA` long, page aligned, lives as
        // long as `self`, and every field is an atomic.
        unsafe { self.shared.address().cast::<Header>().as_ref() }
    }

    fn samples(&self, place: usize, output: bool, channel: usize) -> *mut f32 {
        assert!(place < PLACES && channel < self.channels);
        let row = (place * 2 + output as usize) * self.channels + channel;
        // SAFETY: with the check above the row lies inside the mapping.
        unsafe {
            let data = self.shared.address().as_ptr().add(DATA).cast::<f32>();
            data.add(row * Self::stride(self.max_block))
        }
    }

    /// Only for the side that owns the place at the moment.
    fn write(&self, place: usize, output: bool, channel: usize, from: &[f32]) {
        assert!(from.len() <= self.max_block);
        // SAFETY: the row holds `max_block` samples. The other process keeps
        // away from it; if it does not, only sample values suffer.
        unsafe {
            let row = self.samples(place, output, channel);
            row.copy_from_nonoverlapping(from.as_ptr(), from.len());
        }
    }

    /// Only for the side that owns the place at the moment.
    fn read(&self, place: usize, output: bool, channel: usize, to: &mut [f32]) {
        assert!(to.len() <= self.max_block);
        // SAFETY: as in `write`; every bit pattern is a valid `f32`.
        unsafe {
            let row = self.samples(place, output, channel);
            row.copy_to_nonoverlapping(to.as_mut_ptr(), to.len());
        }
    }
}

/// Outcome of a block handed to a chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Ready,
    Pending,
    /// The chain stopped, failed or returned something unusable.
    Failed,
}

/// Audio side of one chain. Blocks come back in the order they were sent.
/// Asking for a block gives up the ones before it.
pub struct ChainClient {
    info: LinkInfo,
    memory: Memory,
    listener: Listener,
    ringer: Ringer,
    epoch: u32,
    next: u64,
    /// Sent and not yet collected or given up: number and frames.
    sent: [Option<(u64, usize)>; PLACES],
    beat: Cell<u32>,
    /// When the beat last changed, and when it was last looked at.
    changed: Cell<Instant>,
    looked: Cell<Instant>,
    excused: Cell<bool>,
}

impl ChainClient {
    /// May block and allocate; not for the audio thread. A client that was
    /// attached before loses the link.
    pub fn attach(info: &LinkInfo) -> io::Result<Self> {
        info.check()?;
        let memory = Memory {
            shared: shm::open(&info.name, Memory::length(info))?,
            max_block: info.max_block as usize,
            channels: info.channels as usize,
        };
        let header = memory.header();
        let state = header.state.load(Acquire);
        let same = header.magic.load(Relaxed) == MAGIC
            && header.version.load(Relaxed) == VERSION
            && header.sample_rate.load(Relaxed) == info.sample_rate
            && header.max_block.load(Relaxed) == info.max_block
            && header.channels.load(Relaxed) == info.channels as u32;
        if state != RUNNING || !same {
            return Err(io::Error::other("the plugin link does not fit"));
        }
        let (listener, ringer) = wake::client(&info.name, header.process.load(Relaxed))?;
        let epoch = header.epoch.fetch_add(1, AcqRel).wrapping_add(1);
        // Take back what an earlier client left. Only a block that is being
        // processed needs waiting for.
        let deadline = Instant::now() + HUNG_AFTER;
        for place in &header.places {
            loop {
                let state = place.state.load(Acquire);
                if state != BUSY {
                    if place
                        .state
                        .compare_exchange(state, FREE, AcqRel, Acquire)
                        .is_ok()
                    {
                        break;
                    }
                } else if Instant::now() > deadline || listener.gone() {
                    return Err(io::Error::other("the plugin host does not answer"));
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let now = Instant::now();
        Ok(Self {
            info: info.clone(),
            beat: Cell::new(header.heartbeat.load(Relaxed)),
            memory,
            listener,
            ringer,
            epoch,
            next: 0,
            sent: [None; PLACES],
            changed: Cell::new(now),
            looked: Cell::new(now),
            excused: Cell::new(false),
        })
    }

    pub fn info(&self) -> &LinkInfo {
        &self.info
    }

    fn mine(&self) -> bool {
        let header = self.memory.header();
        header.state.load(Acquire) == RUNNING && header.epoch.load(Relaxed) == self.epoch
    }

    /// Never blocks. Returns the block's number, or `None` when all places
    /// are in use. `reset` clears the plugins' audio before this block.
    /// `frames` must be 1 to the link's largest block, else also `None`.
    pub fn submit(&mut self, inputs: &[&[f32]], frames: usize, reset: bool) -> Option<u64> {
        let index = (self.next % PLACES as u64) as usize;
        if !(1..=self.memory.max_block).contains(&frames)
            || self.sent[index].is_some()
            || !self.mine()
        {
            return None;
        }
        let place = &self.memory.header().places[index];
        if matches!(place.state.load(Acquire), SENT | BUSY) {
            return None;
        }
        for channel in 0..self.memory.channels {
            let input = inputs.get(channel).copied().unwrap_or_default();
            let input = &input[..input.len().min(frames)];
            self.memory.write(index, false, channel, input);
            const SILENCE: [f32; 256] = [0.0; 256];
            let mut at = input.len();
            while at < frames {
                let n = (frames - at).min(SILENCE.len());
                // SAFETY: `at + n` is at most `frames`, which fits the row.
                unsafe {
                    let row = self.memory.samples(index, false, channel).add(at);
                    row.copy_from_nonoverlapping(SILENCE.as_ptr(), n);
                }
                at += n;
            }
        }
        let number = self.next;
        place.frames.store(frames as u32, Relaxed);
        place.flags.store(if reset { RESET } else { 0 }, Relaxed);
        place.epoch.store(self.epoch, Relaxed);
        place.number.store(number, Relaxed);
        place.state.store(SENT, Release);
        self.ringer.ring();
        self.sent[index] = Some((number, frames));
        self.next += 1;
        Some(number)
    }

    /// Never blocks. Copies block `number` out when it is done.
    pub fn collect(&mut self, number: u64, outputs: &mut [&mut [f32]]) -> Block {
        for sent in &mut self.sent {
            if sent.is_some_and(|(earlier, _)| earlier < number) {
                *sent = None;
            }
        }
        let index = (number % PLACES as u64) as usize;
        let Some((_, frames)) = self.sent[index].filter(|(sent, _)| *sent == number) else {
            return Block::Failed;
        };
        let place = &self.memory.header().places[index];
        let state = place.state.load(Acquire);
        let newest = self.memory.header().epoch.load(Relaxed) == self.epoch;
        match state {
            _ if !newest => return Block::Failed,
            SENT | BUSY if self.alive() => return Block::Pending,
            DONE => {}
            _ => return Block::Failed,
        }
        let mut good = place.number.load(Relaxed) == number;
        for (channel, output) in outputs.iter_mut().enumerate() {
            let n = match channel < self.memory.channels {
                true => output.len().min(frames),
                false => 0,
            };
            if n > 0 {
                self.memory.read(index, true, channel, &mut output[..n]);
                good &= output[..n]
                    .iter()
                    .fold(true, |good, x| good & x.is_finite());
            }
            output[n..].fill(0.0);
        }
        place.state.store(FREE, Release);
        self.sent[index] = None;
        match good {
            true => Block::Ready,
            false => {
                outputs.iter_mut().for_each(|output| output.fill(0.0));
                Block::Failed
            }
        }
    }

    /// Waits up to `limit`; not for the audio thread.
    pub fn wait(&mut self, number: u64, outputs: &mut [&mut [f32]], limit: Duration) -> Block {
        let deadline = Instant::now() + limit;
        loop {
            let block = self.collect(number, outputs);
            let left = deadline.saturating_duration_since(Instant::now());
            if block != Block::Pending || left.is_zero() {
                return block;
            }
            // `collect` finds out whether the host is gone or hung.
            self.listener.listen(left.min(BEAT));
        }
    }

    /// Delay of the whole chain in samples, as last reported.
    pub fn latency(&self) -> u32 {
        self.memory.header().latency.load(Relaxed)
    }

    /// Share of the time available for a block that the chain needs.
    pub fn load(&self) -> f32 {
        let load = f32::from_bits(self.memory.header().load.load(Relaxed));
        if load.is_finite() {
            load.max(0.0)
        } else {
            0.0
        }
    }

    /// The host process lives and its audio thread answers. Never blocks. An
    /// ended process is noticed at once, a hung one after [`HUNG_AFTER`].
    pub fn alive(&self) -> bool {
        if !self.mine() || self.listener.gone() {
            return false;
        }
        let now = Instant::now();
        let beat = self.memory.header().heartbeat.load(Relaxed);
        let rested = now - self.looked.replace(now) > HUNG_AFTER / 2;
        if beat != self.beat.replace(beat) {
            self.changed.set(now);
            self.excused.set(false);
        } else if rested && !self.excused.replace(true) {
            // Nobody looked for a while, or the computer slept: the host gets
            // the full time once more.
            self.changed.set(now);
        }
        now - self.changed.get() <= HUNG_AFTER
    }

    /// The chain is of no use any more, though its host may live. Asks for a
    /// new one, unless a newer client has the link. Just drop the client when
    /// the chain is not needed for now.
    pub fn give_up(self) {
        if self.mine() {
            let given_up = &self.memory.header().given_up;
            given_up.store(self.epoch, Release);
            self.ringer.ring();
        }
    }
}

/// A block the host took. Give it back with [`ChainServer::finish`].
#[derive(Debug)]
pub struct Job {
    place: usize,
    pub frames: usize,
    /// Forget all audio before this block.
    pub reset: bool,
}

/// Host side of one chain, used by its audio thread.
pub struct ChainServer {
    info: LinkInfo,
    memory: Memory,
    listener: Listener,
    ringer: Ringer,
    epoch: u32,
    next: u64,
    /// The first block of a client starts from silence.
    fresh: bool,
    // Last: the names disappear after everything else.
    _place: Place,
}

impl ChainServer {
    /// Also returns what wakes the audio thread from another thread.
    pub fn create(sample_rate: u32, max_block: u32, channels: u16) -> io::Result<(Self, Ringer)> {
        let place = Place::create()?;
        let info = LinkInfo {
            name: place.name(),
            sample_rate,
            max_block,
            channels,
        };
        info.check()?;
        let memory = Memory {
            shared: shm::create(&place, Memory::length(&info))?,
            max_block: max_block as usize,
            channels: channels as usize,
        };
        let (listener, ringer, waker) = wake::host(&place)?;
        let header = memory.header();
        header.magic.store(MAGIC, Relaxed);
        header.version.store(VERSION, Relaxed);
        header.sample_rate.store(sample_rate, Relaxed);
        header.max_block.store(max_block, Relaxed);
        header.channels.store(channels as u32, Relaxed);
        header.process.store(std::process::id(), Relaxed);
        header.state.store(RUNNING, Release);
        let server = Self {
            info,
            memory,
            listener,
            ringer,
            epoch: 0,
            next: 0,
            fresh: true,
            _place: place,
        };
        Ok((server, waker))
    }

    pub fn info(&self) -> &LinkInfo {
        &self.info
    }

    /// The next block, copied into `inputs`, one buffer of the largest block
    /// for each channel. Waits a short time at most and then returns `None`.
    pub fn take(&mut self, inputs: &mut [Vec<f32>]) -> Option<Job> {
        self.beat();
        self.try_take(inputs).or_else(|| {
            self.listener.listen(BEAT);
            self.beat();
            self.try_take(inputs)
        })
    }

    fn try_take(&mut self, inputs: &mut [Vec<f32>]) -> Option<Job> {
        let header = self.memory.header();
        loop {
            let epoch = header.epoch.load(Acquire);
            if epoch != self.epoch {
                self.epoch = epoch;
                self.next = 0;
                self.fresh = true;
            }
            let index = (self.next % PLACES as u64) as usize;
            let place = &header.places[index];
            if place
                .state
                .compare_exchange(SENT, BUSY, AcqRel, Acquire)
                .is_err()
            {
                return None;
            }
            let sender = place.epoch.load(Relaxed);
            if sender != self.epoch {
                // Newer than the epoch read above: look again. Older: drop it.
                let newer = header.epoch.load(Acquire) == sender;
                place.state.store(if newer { SENT } else { FREE }, Release);
                if newer {
                    continue;
                }
                return None;
            }
            let frames = place.frames.load(Relaxed) as usize;
            let flags = place.flags.load(Relaxed);
            let number = place.number.load(Relaxed);
            self.next += 1;
            if number != self.next - 1 || !(1..=self.memory.max_block).contains(&frames) {
                place.state.store(REFUSED, Release);
                self.ringer.ring();
                continue;
            }
            for (channel, input) in inputs.iter_mut().enumerate().take(self.memory.channels) {
                self.memory
                    .read(index, false, channel, &mut input[..frames]);
            }
            return Some(Job {
                place: index,
                frames,
                reset: std::mem::take(&mut self.fresh) || flags & RESET != 0,
            });
        }
    }

    pub fn finish(&mut self, job: Job, outputs: &[Vec<f32>]) {
        for (channel, output) in outputs.iter().enumerate().take(self.memory.channels) {
            self.memory
                .write(job.place, true, channel, &output[..job.frames]);
        }
        self.memory.header().places[job.place]
            .state
            .store(DONE, Release);
        self.beat();
        self.ringer.ring();
    }

    fn beat(&self) {
        self.memory.header().heartbeat.fetch_add(1, Relaxed);
    }

    /// The newest client wants no more of this chain.
    pub fn given_up(&self) -> bool {
        let header = self.memory.header();
        let by = header.given_up.load(Acquire);
        by != 0 && by == header.epoch.load(Relaxed)
    }

    pub fn report(&self, latency: u32, load: f32) {
        self.memory.header().latency.store(latency, Relaxed);
        self.memory.header().load.store(load.to_bits(), Relaxed);
    }
}

impl Drop for ChainServer {
    fn drop(&mut self) {
        self.memory.header().state.store(CLOSED, Release);
        self.ringer.ring();
    }
}

/// Remove links that processes which no longer live have left behind.
pub use shm::clean_left_overs;
