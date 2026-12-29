//! Native WING change notifications on a separate TCP connection.
//!
//! The console pushes `0xd7 id value` tokens on the control channel without a
//! request. Only the node id is kept as a hint. Ids are matched to paths lazily
//! through node definitions; no pushed value is decoded or published.
use crate::{backoff::Backoff, read_only::Guard};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncReadExt,
    net::TcpStream,
    task::JoinHandle,
};

const KEEPALIVE: Duration = Duration::from_secs(7);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
const READ_POLL: Duration = Duration::from_millis(100);
const MAX_READ: usize = 8192;
const MAX_TOKEN_BUFFER: usize = 64 * 1024;
const MAX_DEFINITION: usize = 16 * 1024;
const MAX_EVENTS: usize = 8192;
const MAX_DEPTH: usize = 16;
const MAX_QUEUED_HINTS: usize = 64;
const MAX_UNKNOWN: usize = 64;
const MAX_METADATA: usize = 4096;
const MAX_RESOLVED: usize = 8192;
const MAX_PATH: usize = 512;

#[derive(Default)]
struct Queue {
    generation: AtomicU64,
    paths: Mutex<Paths>,
}
#[derive(Default)]
struct Paths {
    order: VecDeque<String>,
    set: HashSet<String>,
    overflow: bool,
}

impl Queue {
    fn reset(&self, generation: u64) {
        let mut paths = self.paths.lock().unwrap();
        paths.order.clear();
        paths.set.clear();
        paths.overflow = false;
        self.generation.store(generation, Ordering::Release);
    }
    fn enqueue(&self, path: String) {
        if path.is_empty() || path.len() > MAX_PATH {
            return;
        }
        let mut paths = self.paths.lock().unwrap();
        if paths.set.contains(&path) {
            return;
        }
        if paths.order.len() >= MAX_QUEUED_HINTS {
            paths.overflow = true;
            return;
        }
        paths.set.insert(path.clone());
        paths.order.push_back(path);
    }
    fn overflow(&self) {
        self.paths.lock().unwrap().overflow = true;
    }
}

pub struct WingPushSession {
    queue: Arc<Queue>,
    task: JoinHandle<()>,
}

impl WingPushSession {
    /// Start the change connection. It connects and reconnects on its own; a
    /// refused or broken connection never affects the main OSC session.
    pub fn spawn(peer: SocketAddr, guard: Guard) -> Self {
        let queue = Arc::new(Queue::default());
        let task = tokio::spawn(run(peer, guard, queue.clone()));
        Self { queue, task }
    }

    /// The live connection generation (0 when absent), path hints collected
    /// since the last call, and whether hints were dropped.
    pub fn take(&self) -> (u64, Vec<String>, bool) {
        let generation = self.queue.generation.load(Ordering::Acquire);
        let mut paths = self.queue.paths.lock().unwrap();
        let overflow = std::mem::replace(&mut paths.overflow, false);
        if generation == 0 {
            paths.order.clear();
            paths.set.clear();
            return (0, Vec::new(), overflow);
        }
        let hints: Vec<String> = paths.order.drain(..).collect();
        paths.set.clear();
        (generation, hints, overflow)
    }
}

impl Drop for WingPushSession {
    fn drop(&mut self) {
        self.task.abort();
        self.queue.reset(0);
    }
}

fn escape_into(out: &mut Vec<u8>, bytes: &[u8]) {
    for &byte in bytes {
        out.push(byte);
        if byte == 0xdf {
            out.push(0xde);
        }
    }
}

fn control_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 8);
    frame.extend_from_slice(&[0xdf, 0xd1]);
    escape_into(&mut frame, payload);
    frame
}

fn keepalive_frame() -> Vec<u8> {
    vec![0xdf, 0xd1]
}

fn definition_query(id: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(7);
    payload.push(0xd7);
    payload.extend_from_slice(&id.to_be_bytes());
    payload.extend_from_slice(&[0xdb, 0xdd]);
    control_frame(&payload)
}

/// True only for frames this module sends over an otherwise read-only guard.
pub(crate) fn is_read_request(frame: &[u8]) -> bool {
    if frame.len() < 2 || frame[0] != 0xdf || frame[1] != 0xd1 {
        return false;
    }
    let mut payload = Vec::new();
    let mut i = 2;
    while i < frame.len() {
        let byte = frame[i];
        if byte == 0xdf {
            if frame.get(i + 1) != Some(&0xde) {
                return false;
            }
            payload.push(0xdf);
            i += 2;
        } else {
            payload.push(byte);
            i += 1;
        }
    }
    payload.is_empty()
        || (payload.len() == 7
            && payload[0] == 0xd7
            && payload[5] == 0xdb
            && payload[6] == 0xdd)
}

#[derive(Clone, Debug)]
struct Definition {
    id: u32,
    parent: u32,
    index: u16,
    name: String,
}

impl Definition {
    fn segment(&self) -> String {
        if self.name.is_empty() {
            self.index.to_string()
        } else {
            self.name.clone()
        }
    }
}

enum Event {
    Value(u32),
    Definition(Definition),
    End,
}

#[derive(Default)]
struct Deframer {
    escaped: bool,
    channel: Option<u8>,
}
impl Deframer {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        for &byte in bytes {
            if !self.escaped {
                if byte == 0xdf {
                    self.escaped = true;
                } else if self.channel == Some(1) {
                    out.push(byte);
                }
                continue;
            }
            self.escaped = false;
            if byte == 0xdf {
                if self.channel == Some(1) {
                    out.push(0xdf);
                }
                self.escaped = true;
            } else if byte == 0xde {
                if self.channel == Some(1) {
                    out.push(0xdf);
                }
            } else if (0xd0..=0xdd).contains(&byte) {
                self.channel = Some(byte - 0xd0);
            } else if self.channel == Some(1) {
                out.push(0xdf);
                out.push(byte);
            }
        }
    }
}

struct Tokenizer {
    buffer: Vec<u8>,
    current: Option<u32>,
}

impl Tokenizer {
    fn new() -> Self {
        Self {
            buffer: Vec::new(),
            current: None,
        }
    }

    fn parse_definition(body: &[u8]) -> Result<Definition, ()> {
        if body.len() < 11 {
            return Err(());
        }
        let parent = i32::from_be_bytes(body[0..4].try_into().map_err(|_| ())?) as u32;
        let id = i32::from_be_bytes(body[4..8].try_into().map_err(|_| ())?) as u32;
        let index = u16::from_be_bytes(body[8..10].try_into().map_err(|_| ())?);
        let name_len = body[10] as usize;
        let name_end = 11usize.checked_add(name_len).ok_or(())?;
        if name_end > body.len() {
            return Err(());
        }
        let name = std::str::from_utf8(&body[11..name_end])
            .map_err(|_| ())?
            .to_owned();
        let long_len = *body.get(name_end).ok_or(())? as usize;
        let tail = name_end + 1 + long_len + 2;
        if tail > body.len() {
            return Err(());
        }
        Ok(Definition {
            id,
            parent,
            index,
            name,
        })
    }

    fn parse(&mut self, out: &mut Vec<Event>) -> Result<(), ()> {
        let mut at = 0usize;
        while at < self.buffer.len() {
            let first = self.buffer[at];
            let needed = match first {
                0x00..=0x3f | 0x40..=0x7f | 0xd0 | 0xd8 | 0xda..=0xdd => 1,
                0x80..=0xbf => 1 + (first - 0x7f) as usize,
                0xc0..=0xcf => 1 + (first - 0xbf) as usize,
                0xd1 => match self.buffer.get(at + 1) {
                    Some(&n) => 3 + n as usize,
                    None => break,
                },
                0xd2 | 0xd3 => 3,
                0xd4..=0xd7 => 5,
                0xd9 => 2,
                0xde => 1,
                0xdf => {
                    if self.buffer.len() < at + 3 {
                        break;
                    }
                    let short = u16::from_be_bytes([self.buffer[at + 1], self.buffer[at + 2]]) as usize;
                    if short == 0 {
                        if self.buffer.len() < at + 7 {
                            break;
                        }
                        let long = u32::from_be_bytes(
                            self.buffer[at + 3..at + 7].try_into().map_err(|_| ())?,
                        ) as usize;
                        7 + long
                    } else {
                        3 + short
                    }
                }
                _ => return Err(()),
            };
            if at + needed > self.buffer.len() {
                break;
            }
            match first {
                0x00..=0x3f | 0x80..=0xbf | 0xd0 | 0xd1 | 0xd3..=0xd6 | 0xd8 | 0xd9 => {
                    if let Some(id) = self.current {
                        out.push(Event::Value(id));
                    }
                    if out.len() > MAX_EVENTS {
                        return Err(());
                    }
                }
                0x40..=0x7f | 0xc0..=0xcf | 0xd2 | 0xda | 0xdb => self.current = None,
                0xd7 => {
                    self.current = Some(u32::from_be_bytes(
                        self.buffer[at + 1..at + 5].try_into().map_err(|_| ())?,
                    ));
                }
                0xdc | 0xdd => {}
                0xde => {
                    out.push(Event::End);
                    self.current = None;
                    if out.len() > MAX_EVENTS {
                        return Err(());
                    }
                }
                0xdf => {
                    let header = if u16::from_be_bytes([self.buffer[at + 1], self.buffer[at + 2]]) == 0 {
                        7
                    } else {
                        3
                    };
                    let body = &self.buffer[at + header..at + needed];
                    if body.len() > MAX_DEFINITION {
                        return Err(());
                    }
                    let def = Self::parse_definition(body)?;
                    out.push(Event::Definition(def));
                    if out.len() > MAX_EVENTS {
                        return Err(());
                    }
                }
                _ => return Err(()),
            }
            at += needed;
        }
        if at > 0 {
            self.buffer.drain(..at);
        }
        if self.buffer.len() > MAX_TOKEN_BUFFER {
            return Err(());
        }
        Ok(())
    }
}

struct Resolve {
    target: u32,
    current: u32,
    segments: Vec<String>,
    definitions: Vec<Definition>,
    started: Instant,
}

struct Resolver {
    metadata: HashMap<u32, Definition>,
    resolved: HashMap<u32, Option<String>>,
    unknown: VecDeque<u32>,
    pending: Option<Resolve>,
}

impl Resolver {
    fn new() -> Self {
        Self {
            metadata: HashMap::new(),
            resolved: HashMap::new(),
            unknown: VecDeque::new(),
            pending: None,
        }
    }

    fn cached_path(&self, id: u32) -> Option<String> {
        let mut segments = Vec::new();
        let mut current = id;
        for _ in 0..MAX_DEPTH {
            let def = self.metadata.get(&current)?;
            segments.push(def.segment());
            if def.parent == 0 {
                segments.reverse();
                let path = format!("/{}", segments.join("/"));
                return (path.len() <= MAX_PATH).then_some(path);
            }
            current = def.parent;
        }
        None
    }

    fn remember(&mut self, id: u32, path: Option<String>) {
        if self.resolved.len() >= MAX_RESOLVED {
            self.resolved.clear();
        }
        self.resolved.insert(id, path);
    }

    fn learn(&mut self, def: &Definition) {
        if self.metadata.len() < MAX_METADATA || self.metadata.contains_key(&def.id) {
            self.metadata.insert(def.id, def.clone());
        }
    }

    fn hint(&mut self, id: u32, queue: &Queue) {
        if id == 0 {
            return;
        }
        match self.resolved.get(&id) {
            Some(Some(path)) => {
                queue.enqueue(path.clone());
                return;
            }
            Some(None) => return,
            None => {}
        }
        if let Some(path) = self.cached_path(id) {
            self.remember(id, Some(path.clone()));
            queue.enqueue(path);
            return;
        }
        if !self.unknown.contains(&id) {
            if self.unknown.len() >= MAX_UNKNOWN {
                queue.overflow();
                return;
            }
            self.unknown.push_back(id);
        }
    }

    fn finish(&mut self, queue: &Queue) -> Option<u32> {
        // A late answer to an earlier question has no definition for this one.
        let def = self.pending.as_ref().and_then(|state| {
            let current = state.current;
            state.definitions.iter().find(|def| def.id == current).cloned()
        })?;
        let state = self.pending.take()?;
        let mut segments = state.segments;
        segments.push(def.segment());
        if def.parent == 0 {
            if segments.len() <= MAX_DEPTH {
                segments.reverse();
                let path = format!("/{}", segments.join("/"));
                if path.len() <= MAX_PATH {
                    self.remember(state.target, Some(path.clone()));
                    queue.enqueue(path);
                } else {
                    self.remember(state.target, None);
                }
            } else {
                self.remember(state.target, None);
            }
            None
        } else if segments.len() >= MAX_DEPTH {
            self.remember(state.target, None);
            None
        } else {
            let next = def.parent;
            self.pending = Some(Resolve {
                target: state.target,
                current: next,
                segments,
                definitions: Vec::new(),
                started: Instant::now(),
            });
            Some(next)
        }
    }
}

async fn send_read(guard: &Guard, stream: &mut TcpStream, frame: &[u8]) -> anyhow::Result<()> {
    let sent = guard.ask_for_native_read(stream, frame);
    tokio::time::timeout(QUERY_TIMEOUT, sent)
        .await
        .map_err(|_| anyhow::anyhow!("WING: native write timed out"))??;
    Ok(())
}

async fn start_next(
    guard: &Guard,
    stream: &mut TcpStream,
    resolver: &mut Resolver,
) -> anyhow::Result<()> {
    if resolver.pending.is_some() {
        return Ok(());
    }
    while let Some(next) = resolver.unknown.pop_front() {
        if resolver.resolved.contains_key(&next) {
            continue;
        }
        resolver.pending = Some(Resolve {
            target: next,
            current: next,
            segments: Vec::new(),
            definitions: Vec::new(),
            started: Instant::now(),
        });
        send_read(guard, stream, &definition_query(next)).await?;
        return Ok(());
    }
    Ok(())
}

async fn session(
    mut stream: TcpStream,
    guard: &Guard,
    queue: &Arc<Queue>,
) -> anyhow::Result<()> {
    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + KEEPALIVE,
        KEEPALIVE,
    );
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    send_read(guard, &mut stream, &keepalive_frame()).await?;
    let mut ticker = tokio::time::interval(READ_POLL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut deframer = Deframer::default();
    let mut tokenizer = Tokenizer::new();
    let mut resolver = Resolver::new();
    let mut read_buf = [0u8; MAX_READ];
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                send_read(guard, &mut stream, &keepalive_frame()).await?;
            }
            _ = ticker.tick() => {
                if resolver
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.started.elapsed() >= QUERY_TIMEOUT)
                {
                    let failed = resolver.pending.take().map(|pending| pending.target);
                    if let Some(target) = failed {
                        resolver.remember(target, None);
                    }
                }
                start_next(guard, &mut stream, &mut resolver).await?;
            }
            result = stream.read(&mut read_buf) => {
                let n = result?;
                if n == 0 {
                    return Ok(());
                }
                let mut incoming = Vec::new();
                deframer.feed(&read_buf[..n], &mut incoming);
                if tokenizer.buffer.len() + incoming.len() > MAX_TOKEN_BUFFER {
                    return Err(anyhow::anyhow!("WING: native buffer full"));
                }
                tokenizer.buffer.extend_from_slice(&incoming);
                let mut events = Vec::new();
                tokenizer
                    .parse(&mut events)
                    .map_err(|()| anyhow::anyhow!("WING: invalid native data"))?;
                for event in events {
                    match event {
                        Event::Value(id) => resolver.hint(id, queue),
                        Event::Definition(def) => {
                            resolver.learn(&def);
                            if let Some(pending) = resolver.pending.as_mut() {
                                pending.definitions.push(def);
                                if pending.definitions.len() > MAX_METADATA {
                                    return Err(anyhow::anyhow!("WING: too many definitions"));
                                }
                            }
                        }
                        Event::End => {
                            if let Some(next) = resolver.finish(queue) {
                                send_read(guard, &mut stream, &definition_query(next)).await?;
                            }
                        }
                    }
                }
                start_next(guard, &mut stream, &mut resolver).await?;
            }
        }
    }
}

async fn run(peer: SocketAddr, guard: Guard, queue: Arc<Queue>) {
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
    let mut generation = 0u64;
    loop {
        let connected = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(peer)).await;
        let stream = match connected {
            Ok(Ok(stream)) => stream,
            _ => {
                queue.reset(0);
                tokio::time::sleep(backoff.next_delay()).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        generation = generation.wrapping_add(1).max(1);
        queue.reset(generation);
        let started = Instant::now();
        let _ = session(stream, &guard, &queue).await;
        queue.reset(0);
        if started.elapsed() >= Duration::from_secs(5) {
            backoff.reset();
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}
