//! Recorded channels played back through their plugin chains.
//!
//! Runs on the playback worker, never in a device callback. The worker sends
//! blocks to the chains, waits for them and puts the results into the queue
//! the callback plays from. Every chain is fed as far ahead as it delays, so
//! each queued frame holds the same moment of the take on all tracks.
//!
//! Frames are counted from the last seek (`out`, `fed` and so on), so a loop
//! is one long stream; [`Source::place`] says where in the take a frame is.
use crate::{
    service::{edge_gain, playback_worker_inner, PlaybackCommand, PlaybackPacket},
    TakeManifest, MAX_CHANNELS,
};
use openfader_plugins::{
    fallback::Fallback,
    link::{Block, ChainClient, LinkInfo, PLACES},
    model::MAX_CHAIN_CHANNELS,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// How often the list of chains is looked at.
const LOOK: Duration = Duration::from_millis(200);
/// A list larger than this is not ours.
const LONGEST_LIST: u64 = 1 << 20;
/// Start and seek wait this long for connections, and this long in all. The
/// caller gives up after a second.
const CONNECT: Duration = Duration::from_millis(300);
const PRIME: Duration = Duration::from_millis(600);
/// A chain that owes a block for this long is given up.
const STALLED: Duration = Duration::from_millis(500);
/// Longest wait for one chain before the others are looked after again.
const SLICE: Duration = Duration::from_millis(2);
/// Most frames sent to a chain at once.
const CHUNK: usize = 512;
/// New delays in a row, without a usable block between them.
const MOST_MOVES: u32 = 8;
/// Longest delay of a chain, and how far one may fall behind, in seconds.
const LONGEST_DELAY: usize = 10;
const FARTHEST_BEHIND: u64 = 5;
/// Missing audio is forgiven at a twentieth of the time that goes well.
const FORGIVE: u64 = 20;

/// One chain of the list.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    tracks: Vec<usize>,
    link: LinkInfo,
}

#[derive(Deserialize)]
struct List {
    version: u32,
    scope: serde_json::Value,
    #[serde(default)]
    chains: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Entry {
    channels: Vec<usize>,
    link: LinkInfo,
}

/// `None` when this is no list. Entries that do not fit the take are left out.
fn read_list(text: &[u8], take: &str, manifest: &TakeManifest) -> Option<Vec<Want>> {
    let list: List = serde_json::from_slice(text).ok()?;
    if list.version != 1 {
        return None;
    }
    let mut wanted = Vec::new();
    if list.scope["take"].as_str() != Some(take) {
        return Some(wanted);
    }
    let mut used = [false; MAX_CHANNELS];
    for chain in list.chains {
        let Ok(Entry { channels, link }) = serde_json::from_value(chain) else {
            continue;
        };
        let mut taken = used;
        let fits = (1..=MAX_CHAIN_CHANNELS).contains(&channels.len())
            && channels.len() == usize::from(link.channels)
            && link.sample_rate == manifest.sample_rate
            && link.max_block > 0
            && channels.iter().all(|&track| {
                track < usize::from(manifest.channels)
                    && !std::mem::replace(&mut taken[track], true)
            });
        if fits {
            used = taken;
            wanted.push(Want {
                tracks: channels,
                link,
            });
        }
    }
    Some(wanted)
}

/// The recorded audio as one stream: loops go round, silence follows the end.
struct Source {
    dir: PathBuf,
    manifest: TakeManifest,
    channels: usize,
    gain: f32,
    at: u64,
    looping: Option<(u64, u64)>,
    /// Interleaved frames from `first` on.
    samples: Vec<f32>,
    first: u64,
    bytes: Vec<u8>,
    /// Segment, file and the take position the file is at.
    open: Option<(usize, File, u64)>,
}

impl Source {
    fn begin(&mut self, at: u64, looping: Option<(u64, u64)>) {
        self.at = at;
        self.looping = looping;
        self.samples.clear();
        self.first = 0;
    }

    /// The take position of a frame and how many frames follow without a
    /// jump, itself included. `None` after the end of the take.
    fn place(&self, frame: u64) -> Option<(u64, u64)> {
        let mut at = self.at + frame;
        let mut end = self.manifest.frames;
        if let Some((from, to)) = self.looping.filter(|(from, to)| from < to) {
            if at >= to {
                at = from + (at - to) % (to - from);
            }
            end = end.min(to);
        }
        (at < end).then(|| (at, end - at))
    }

    /// Frames from `frame` to the end of the take, `most` at most.
    fn left(&self, frame: u64, most: usize) -> usize {
        let mut left = 0;
        while left < most as u64 {
            let Some((_, run)) = self.place(frame + left) else {
                break;
            };
            left += run;
        }
        left.min(most as u64) as usize
    }

    fn end(&self) -> u64 {
        self.first + (self.samples.len() / self.channels) as u64
    }

    /// Have every frame before `end` in memory.
    fn fill(&mut self, end: u64) -> io::Result<()> {
        while self.end() < end {
            let missing = (end - self.end()).min(4096);
            match self.place(self.end()) {
                Some((at, run)) => self.read(at, missing.min(run))?,
                None => {
                    let silent = self.samples.len() + missing as usize * self.channels;
                    self.samples.resize(silent, 0.0);
                }
            }
        }
        Ok(())
    }

    /// Append at most `frames` frames of the take, at least one.
    fn read(&mut self, at: u64, frames: u64) -> io::Result<()> {
        let segments = &self.manifest.segments;
        let index = segments
            .iter()
            .position(|s| at >= s.start_frame && at < s.start_frame + s.frames)
            .ok_or_else(|| io::Error::other("missing segment"))?;
        let segment = &segments[index];
        let frames = frames.min(segment.start_frame + segment.frames - at);
        let (mut file, next) = match self.open.take() {
            Some((opened, file, next)) if opened == index => (file, next),
            _ => (File::open(self.dir.join(&segment.file))?, u64::MAX),
        };
        let width = self.channels * 3;
        if next != at {
            let offset = (at - segment.start_frame) * width as u64;
            file.seek(SeekFrom::Start(crate::HEADER_BYTES + offset))?;
        }
        self.bytes.resize(frames as usize * width, 0);
        file.read_exact(&mut self.bytes)?;
        self.open = Some((index, file, at + frames));
        let gain = self.gain;
        let samples = self.bytes.as_chunks::<3>().0.iter().map(|bytes| {
            let value = crate::pcm24_sample(bytes);
            (value as f32 / 8_388_608.0 * gain).clamp(-1.0, 1.0)
        });
        self.samples.extend(samples);
        Ok(())
    }

    /// Copy one track from `frame` on; the frames are in memory.
    fn copy(&self, frame: u64, track: usize, to: &mut [f32]) {
        let start = (frame - self.first) as usize * self.channels + track;
        let track = self.samples[start..].iter().step_by(self.channels);
        for (to, from) in to.iter_mut().zip(track) {
            *to = *from;
        }
    }

    /// Frames before this one are no longer needed.
    fn release(&mut self, frame: u64) {
        let old = frame.min(self.end()).saturating_sub(self.first);
        let samples = old as usize * self.channels;
        // Seldom enough that moving the rest costs little.
        if samples * 2 >= self.samples.len() {
            self.samples.drain(..samples);
            self.first += old;
        }
    }
}

/// Buffers used again and again, and numbers all chains need.
struct Work {
    input: Vec<Vec<f32>>,
    wet: Vec<Vec<f32>>,
    dry: Vec<f32>,
    mixed: Vec<f32>,
    frames: Vec<[f32; MAX_CHANNELS]>,
    rate: usize,
    /// Frames without plugins when a chain starts again, for the fades.
    gap: u64,
}

#[derive(Clone, Copy)]
struct Sent {
    number: u64,
    /// First frame of the block; `None` when the answer is of no use any more.
    start: Option<u64>,
    frames: usize,
}

struct Chain {
    want: Want,
    /// `None` once it is given up. Only a new link brings it back.
    client: Option<ChainClient>,
    latency: usize,
    /// Next frame to send, and the first one that may be heard.
    fed: u64,
    valid: u64,
    reset: bool,
    sent: VecDeque<Sent>,
    /// Processed audio of each channel from frame `head` on.
    have: Vec<VecDeque<f32>>,
    head: u64,
    /// It gave the last block in time, so the next one is worth a wait.
    steady: bool,
    /// It gave a block since it started again.
    primed: bool,
    moves: u32,
    /// Frames it did not give in time, times `FORGIVE`.
    missing: u64,
    stalled: Duration,
    seen: Instant,
}

impl Chain {
    fn new(want: Want, client: Option<ChainClient>) -> Self {
        Self {
            have: vec![VecDeque::new(); want.tracks.len()],
            want,
            client,
            latency: 0,
            fed: 0,
            valid: 0,
            reset: true,
            sent: VecDeque::with_capacity(PLACES),
            head: 0,
            steady: false,
            primed: false,
            moves: 0,
            missing: 0,
            stalled: Duration::ZERO,
            seen: Instant::now(),
        }
    }

    /// The rack then starts it again with a new link.
    fn give_up(&mut self) {
        if let Some(client) = self.client.take() {
            client.give_up();
        }
    }

    /// Start from silence, to be heard from `frame` on.
    fn restart(&mut self, frame: u64) {
        if let Some(client) = &self.client {
            self.latency = client.latency() as usize;
        }
        self.fed = frame;
        self.valid = frame;
        self.reset = true;
        // The places are free again only after the answers were taken.
        self.sent.iter_mut().for_each(|sent| sent.start = None);
        self.have.iter_mut().for_each(VecDeque::clear);
        self.steady = false;
        self.primed = false;
    }

    /// Take what is done, waiting up to `wait` for the oldest block, and send
    /// what is needed to play `n` frames from `out` on.
    fn pump(
        &mut self,
        source: &mut Source,
        work: &mut Work,
        out: u64,
        n: usize,
        mut wait: Duration,
    ) -> io::Result<()> {
        let mut answered = false;
        let mut moved = false;
        while let (Some(client), Some(sent)) = (&mut self.client, self.sent.front().copied()) {
            let mut outputs: [&mut [f32]; MAX_CHAIN_CHANNELS] =
                std::array::from_fn(|_| Default::default());
            for (output, buffer) in outputs.iter_mut().zip(&mut work.wet) {
                *output = &mut buffer[..sent.frames];
            }
            let outputs = &mut outputs[..self.want.tracks.len()];
            match client.wait(sent.number, outputs, std::mem::take(&mut wait)) {
                Block::Pending => break,
                Block::Failed => {
                    self.give_up();
                    break;
                }
                Block::Ready => {}
            }
            answered = true;
            self.sent.pop_front();
            let Some(start) = sent.start else {
                continue;
            };
            if client.latency() as usize != self.latency {
                // This block may already have the new delay.
                moved = true;
                break;
            }
            self.keep(start, sent.frames, out, &work.wet);
        }
        let now = Instant::now();
        // Not all of the time after a pause or a sleep of the computer.
        let passed = (now - std::mem::replace(&mut self.seen, now)).min(STALLED / 10);
        if answered || self.sent.is_empty() {
            self.stalled = Duration::ZERO;
        } else {
            self.stalled += passed;
        }
        if moved {
            self.moves += 1;
            self.restart(out + work.gap);
        }
        if self.stalled > STALLED
            || self.moves > MOST_MOVES
            || self.latency > LONGEST_DELAY * work.rate
            || self.fed + FARTHEST_BEHIND * (work.rate as u64) < out
        {
            self.give_up();
        }
        self.feed(source, work, out.max(self.valid) + n as u64)
    }

    /// Send what is needed to get every frame before `end`.
    fn feed(&mut self, source: &mut Source, work: &mut Work, end: u64) -> io::Result<()> {
        let end = end + self.latency as u64;
        while let (Some(client), true) =
            (&mut self.client, self.fed < end && self.sent.len() < PLACES)
        {
            let most = CHUNK.min(client.info().max_block as usize);
            let frames = (end - self.fed).min(most as u64) as usize;
            source.fill(self.fed + frames as u64)?;
            let mut inputs: [&[f32]; MAX_CHAIN_CHANNELS] = [&[]; MAX_CHAIN_CHANNELS];
            let buffers = inputs.iter_mut().zip(&mut work.input);
            for ((input, buffer), &track) in buffers.zip(&self.want.tracks) {
                source.copy(self.fed, track, &mut buffer[..frames]);
                *input = &buffer[..frames];
            }
            let inputs = &inputs[..self.want.tracks.len()];
            let Some(number) = client.submit(inputs, frames, self.reset) else {
                if self.sent.is_empty() {
                    // Nothing is on the way and still it takes nothing.
                    self.give_up();
                }
                break;
            };
            self.sent.push_back(Sent {
                number,
                start: Some(self.fed),
                frames,
            });
            self.fed += frames as u64;
            self.reset = false;
        }
        Ok(())
    }

    /// Put a processed block behind the earlier ones, without what comes
    /// before the start and what is too late.
    fn keep(&mut self, start: u64, frames: usize, out: u64, wet: &[Vec<f32>]) {
        let first = start as i64 - self.latency as i64;
        let mut skip = 0;
        if self.have[0].is_empty() {
            let from = self.valid.max(out) as i64;
            skip = (from - first).clamp(0, frames as i64) as usize;
            if skip == frames {
                return;
            }
            self.head = (first + skip as i64) as u64;
        }
        for (have, wet) in self.have.iter_mut().zip(wet) {
            have.extend(&wet[skip..frames]);
        }
    }

    fn lacks(&self, out: u64, n: usize) -> bool {
        let end = self.head + self.have[0].len() as u64;
        let covers = self.head <= out && end >= out + n as u64;
        self.client.is_some() && out >= self.valid && !covers
    }

    /// The processed frames from `out` on, if all of them are there.
    fn take(&mut self, out: u64, n: usize, wet: &mut [Vec<f32>], rate: usize) -> bool {
        let late = out.saturating_sub(self.head) as usize;
        let late = late.min(self.have[0].len());
        self.have.iter_mut().for_each(|have| {
            have.drain(..late);
        });
        self.head += late as u64;
        self.steady = self.head == out && self.have[0].len() >= n;
        if self.steady {
            for (wet, have) in wet.iter_mut().zip(&mut self.have) {
                for (wet, x) in wet.iter_mut().zip(have.drain(..n)) {
                    *wet = x;
                }
            }
            self.head += n as u64;
            self.primed = true;
            self.moves = 0;
            self.missing = self.missing.saturating_sub(n as u64);
        } else if self.primed {
            self.missing += FORGIVE * n as u64;
            let limit = STALLED.as_millis() as u64 * rate as u64 / 1000;
            if self.missing > FORGIVE * limit {
                self.give_up();
            }
        }
        self.steady
    }
}

/// What is heard of one track of the take.
struct Track {
    fallback: Fallback,
    /// A chain is meant to be here.
    covered: bool,
    /// 1 is the chain or what replaces it, 0 the recording as it is.
    presence: f32,
}

impl Track {
    fn render(&mut self, dry: &[f32], wet: Option<&[f32]>, out: &mut [f32], rate: usize) {
        // A new chain comes in with its first block.
        let comes = self.covered && wet.is_some();
        if self.presence == 0.0 && !comes {
            out.copy_from_slice(dry);
            return;
        }
        self.fallback.block(dry, wet, out);
        if self.covered && self.presence == 1.0 {
            return;
        }
        let step = 100.0 / rate as f32;
        let step = if self.covered { step } else { -step };
        for (out, dry) in out.iter_mut().zip(dry) {
            self.presence = (self.presence + step).clamp(0.0, 1.0);
            *out = dry * (1.0 - self.presence) + *out * self.presence;
        }
        if self.presence == 0.0 {
            self.fallback = Fallback::new(rate as u32);
        }
    }
}

/// The plugin side of the playback worker.
pub(crate) struct PluginPlayback {
    list: Option<PathBuf>,
    take: String,
    text: Vec<u8>,
    looked: Option<Instant>,
    absent: bool,
    wanted: Vec<Want>,
    connecting: Vec<Want>,
    sender: mpsc::Sender<(Want, Option<ChainClient>)>,
    connected: mpsc::Receiver<(Want, Option<ChainClient>)>,
    chains: Vec<Chain>,
    tracks: Vec<Track>,
    source: Source,
    work: Work,
    /// Epoch, take position of the next frame, and loop.
    key: Option<(u64, u64, Option<(u64, u64)>)>,
    /// Next frame to play.
    out: u64,
    /// Nothing is heard yet, there is time to wait for the chains.
    starting: bool,
    snap: bool,
    began: Instant,
    block: usize,
    target: usize,
    low: usize,
}

impl PluginPlayback {
    pub(crate) fn new(dir: &Path, manifest: &TakeManifest, gain: f32, capacity: usize) -> Self {
        let rate = manifest.sample_rate as usize;
        // About 5 ms. The queue holds about 100 ms, so a changed setting is
        // heard soon. The last 40 ms of it are never spent on waiting: they
        // cover a late wake-up, a slow disk and a large device buffer.
        let block = if rate < 88_200 { 256 } else { CHUNK };
        let block = block.min(capacity / 2).max(1);
        let target = (rate / 10).max(2048).min(capacity);
        let channels = usize::from(manifest.channels);
        let buffers = || vec![vec![0.0; CHUNK]; MAX_CHAIN_CHANNELS];
        let (sender, connected) = mpsc::channel();
        let track = || Track {
            fallback: Fallback::new(manifest.sample_rate),
            covered: false,
            presence: 0.0,
        };
        let mut new = Self {
            list: dir.parent().map(|root| root.join("plugins/links.json")),
            take: dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            text: Vec::new(),
            looked: None,
            absent: false,
            wanted: Vec::new(),
            connecting: Vec::new(),
            sender,
            connected,
            chains: Vec::new(),
            tracks: (0..channels).map(|_| track()).collect(),
            source: Source {
                dir: dir.to_owned(),
                manifest: manifest.clone(),
                channels,
                gain,
                at: 0,
                looping: None,
                samples: Vec::new(),
                first: 0,
                bytes: Vec::new(),
                open: None,
            },
            work: Work {
                input: buffers(),
                wet: buffers(),
                dry: vec![0.0; CHUNK],
                mixed: vec![0.0; CHUNK],
                frames: vec![[0.0; MAX_CHANNELS]; CHUNK],
                rate,
                gap: 0,
            },
            key: None,
            out: 0,
            starting: false,
            snap: false,
            began: Instant::now(),
            block,
            target,
            low: target * 2 / 5,
        };
        new.look();
        new
    }

    /// While this is false the worker plays the take without this module.
    pub(crate) fn active(&self) -> bool {
        !self.chains.is_empty()
            || !self.connecting.is_empty()
            || self.tracks.iter().any(|track| track.presence > 0.0)
    }

    /// Frames in the queue before playback may start.
    pub(crate) fn enough(&self) -> usize {
        self.target - self.block + 1
    }

    /// Read the list if it is time to, and connect to what is new in it.
    pub(crate) fn look(&mut self) {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK) {
            self.looked = Some(Instant::now());
            self.read();
        }
        while let Ok((want, client)) = self.connected.try_recv() {
            self.connecting.retain(|other| *other != want);
            if self.wanted.contains(&want) {
                self.install(want, client);
            }
        }
        for want in &self.wanted {
            let known = self.connecting.contains(want)
                || self.chains.iter().any(|chain| chain.want == *want);
            if known {
                continue;
            }
            // Connecting may take a while when the other side hangs.
            let (sender, new) = (self.sender.clone(), want.clone());
            let connect = move || {
                let client = ChainClient::attach(&new.link).ok();
                let _ = sender.send((new, client));
            };
            let thread = thread::Builder::new().name("plugin link".into());
            if thread.spawn(connect).is_err() {
                let _ = self.sender.send((want.clone(), None));
            }
            self.connecting.push(want.clone());
        }
    }

    /// A list that cannot be read or understood changes nothing.
    fn read(&mut self) {
        let Some(path) = &self.list else {
            return;
        };
        let mut text = Vec::new();
        let read = File::open(path).and_then(|file| file.take(LONGEST_LIST).read_to_end(&mut text));
        let wanted = match read {
            Ok(_) if text == self.text => return,
            Ok(_) => read_list(&text, &self.take, &self.source.manifest),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Once may be the moment in which it is replaced.
                if !std::mem::replace(&mut self.absent, true) {
                    return;
                }
                Some(Vec::new())
            }
            Err(_) => return,
        };
        if !text.is_empty() {
            self.absent = false;
        }
        self.text = text;
        if let Some(wanted) = wanted {
            self.wanted = wanted;
            for (index, track) in self.tracks.iter_mut().enumerate() {
                track.covered = self.wanted.iter().any(|want| want.tracks.contains(&index));
            }
        }
    }

    /// The tracks keep their levels, so a restarted chain is replaced and
    /// comes back without a jump.
    fn install(&mut self, want: Want, client: Option<ChainClient>) {
        self.chains.retain(|chain| {
            let mut tracks = chain.want.tracks.iter();
            !tracks.any(|track| want.tracks.contains(track))
        });
        let mut chain = Chain::new(want, client);
        chain.restart(self.out + self.gap());
        self.chains.push(chain);
    }

    fn gap(&self) -> u64 {
        if self.starting {
            return 0;
        }
        // The fade of 10 ms and a block more.
        let fade = self.work.rate / 100 + self.block;
        fade.next_multiple_of(self.block) as u64
    }

    fn begin(&mut self, at: u64, looping: Option<(u64, u64)>, starting: bool) {
        self.source.begin(at, looping);
        self.out = 0;
        self.starting = starting;
        self.snap = starting;
        self.began = Instant::now();
        let from = self.gap();
        self.chains.iter_mut().for_each(|chain| chain.restart(from));
    }

    /// Queue the next block, or wait a moment when that is not possible yet.
    /// `buffered` frames were queued since the last command. Returns how many
    /// were added and the take position of the next one.
    pub(crate) fn step(
        &mut self,
        producer: &mut rtrb::Producer<PlaybackPacket>,
        epoch: u64,
        at: u64,
        looping: Option<(u64, u64)>,
        buffered: usize,
    ) -> io::Result<(usize, u64)> {
        if self.key != Some((epoch, at, looping)) {
            self.begin(at, looping, buffered == 0);
            self.key = Some((epoch, at, looping));
        }
        self.starting &= buffered < self.enough();
        self.look();
        if self.starting && !self.connecting.is_empty() && self.began.elapsed() < CONNECT {
            thread::sleep(Duration::from_millis(1));
            return Ok((0, at));
        }
        self.work.gap = self.gap();
        let (out, n) = (self.out, self.source.left(self.out, self.block));
        let free = producer.slots();
        // Frames from before a seek may still be in there.
        let queued = (producer.buffer().capacity() - free).min(buffered);
        if free < n || queued + self.block > self.target {
            for chain in &mut self.chains {
                chain.pump(&mut self.source, &mut self.work, out, n, Duration::ZERO)?;
            }
            thread::sleep(Duration::from_millis(2));
            return Ok((0, at));
        }
        let deadline = if self.starting {
            self.began + PRIME
        } else {
            let spare = queued.saturating_sub(self.low) as f64;
            Instant::now() + Duration::from_secs_f64(spare / self.work.rate as f64)
        };
        self.exchange(out, n, deadline)?;
        self.render(out, n)?;
        for (i, samples) in self.work.frames[..n].iter_mut().enumerate() {
            let Some((at, _)) = self.source.place(out + i as u64) else {
                break;
            };
            let gain = edge_gain(at, looping, self.source.manifest.frames);
            samples[..self.source.channels]
                .iter_mut()
                // A plugin may go above full scale, a device must not get that.
                .for_each(|sample| *sample = (*sample * gain).clamp(-1.0, 1.0));
            producer
                .push((epoch, Some((at, *samples))))
                .map_err(|_| io::Error::other("the playback queue is full"))?;
        }
        self.out += n as u64;
        let tracks = &self.tracks;
        self.chains.retain(|chain| {
            let mut own = chain.want.tracks.iter().map(|&track| &tracks[track]);
            own.any(|track| track.covered || track.presence > 0.0)
        });
        let live = self.chains.iter().filter(|chain| chain.client.is_some());
        let needed = live.map(|chain| chain.fed).fold(self.out, u64::min);
        self.source.release(needed);
        let end = self.source.manifest.frames;
        let next = self.source.place(self.out).map_or(end, |(at, _)| at);
        self.key = Some((epoch, next, looping));
        Ok((n, next))
    }

    /// Send to all chains first, then wait for those that keep up. The others
    /// are only looked at, so that they cost nobody any time.
    fn exchange(&mut self, out: u64, n: usize, deadline: Instant) -> io::Result<()> {
        loop {
            for chain in &mut self.chains {
                chain.pump(&mut self.source, &mut self.work, out, n, Duration::ZERO)?;
            }
            let mut complete = true;
            for chain in &mut self.chains {
                let expected = self.starting || chain.steady;
                if !expected || !chain.lacks(out, n) {
                    continue;
                }
                complete = false;
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(());
                }
                chain.pump(&mut self.source, &mut self.work, out, n, left.min(SLICE))?;
            }
            if complete {
                return Ok(());
            }
        }
    }

    /// Put the block together in `work.frames`, before the fades.
    fn render(&mut self, out: u64, n: usize) -> io::Result<()> {
        self.source.fill(out + n as u64)?;
        if std::mem::take(&mut self.snap) {
            // Nobody hears what was before.
            for track in &mut self.tracks {
                track.presence = f32::from(u8::from(track.covered));
            }
        }
        let Work {
            wet,
            dry,
            mixed,
            frames,
            rate,
            ..
        } = &mut self.work;
        let (dry, mixed) = (&mut dry[..n], &mut mixed[..n]);
        let frames = &mut frames[..n];
        frames.fill([0.0; MAX_CHANNELS]);
        let mut done = [false; MAX_CHANNELS];
        let mut put = |track: usize, wet: Option<&[f32]>| {
            self.source.copy(out, track, dry);
            self.tracks[track].render(dry, wet, mixed, *rate);
            for (frame, sample) in frames.iter_mut().zip(mixed.iter()) {
                frame[track] = *sample;
            }
        };
        for chain in &mut self.chains {
            let good = chain.take(out, n, wet, *rate);
            for (&track, wet) in chain.want.tracks.iter().zip(wet.iter()) {
                done[track] = true;
                put(track, good.then_some(&wet[..n]));
            }
        }
        for (track, done) in done.iter().enumerate().take(self.source.channels) {
            if !done {
                put(track, None);
            }
        }
        Ok(())
    }
}

/// The playback worker without a device, for checks from outside this crate.
#[doc(hidden)]
pub struct BarePlayback {
    consumer: rtrb::Consumer<PlaybackPacket>,
    commands: mpsc::Sender<PlaybackCommand>,
    epoch: u64,
    ready_epoch: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    worker: JoinHandle<io::Result<()>>,
}

impl BarePlayback {
    pub fn start(dir: &Path, at: u64, looping: Option<(u64, u64)>) -> io::Result<Self> {
        let manifest = crate::read_manifest(dir)?;
        let dir = fs::canonicalize(dir)?;
        let capacity = (manifest.sample_rate as usize / 4).max(2048);
        let (producer, consumer) = rtrb::RingBuffer::new(capacity);
        let (commands, receiver) = mpsc::channel();
        let ready_epoch = Arc::new(AtomicU64::new(u64::MAX));
        let done = Arc::new(AtomicBool::new(false));
        let control = Some((receiver, ready_epoch.clone()));
        let stop = done.clone();
        let worker = thread::spawn(move || {
            let ready = Arc::new(AtomicBool::new(false));
            playback_worker_inner(producer, dir, manifest, (at, looping), stop, ready, control)
        });
        Ok(Self {
            consumer,
            commands,
            epoch: 0,
            ready_epoch,
            done,
            worker,
        })
    }

    pub fn seek(&mut self, at: u64, looping: Option<(u64, u64)>) {
        self.epoch += 1;
        let _ = self.commands.send(PlaybackCommand {
            epoch: self.epoch,
            at,
            looping,
        });
    }

    /// Also throws away what is left from before the last seek.
    pub fn ready(&mut self) -> bool {
        while self
            .consumer
            .peek()
            .is_ok_and(|(epoch, _)| *epoch != self.epoch)
        {
            let _ = self.consumer.pop();
        }
        self.ready_epoch.load(Ordering::Acquire) == self.epoch
    }

    /// The worker ended, by itself or after an error.
    pub fn ended(&self) -> bool {
        self.worker.is_finished()
    }

    /// Packets in the queue, those from before a seek included.
    pub fn queued(&self) -> usize {
        self.consumer.slots()
    }

    /// The next frame, `Some(None)` at the end of the take, `None` when the
    /// queue is empty.
    pub fn pop(&mut self) -> Option<Option<(u64, [f32; MAX_CHANNELS])>> {
        loop {
            let (epoch, frame) = self.consumer.pop().ok()?;
            if epoch == self.epoch {
                return Some(frame);
            }
        }
    }

    pub fn stop(self) -> io::Result<()> {
        self.done.store(true, Ordering::Release);
        self.worker
            .join()
            .map_err(|_| io::Error::other("playback worker panicked"))?
    }
}
