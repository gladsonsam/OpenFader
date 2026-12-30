//! The Qu's second connection (port 51326): UDP heartbeat, state dump,
//! scene list, input links and effect settings. An addition to the MIDI link;
//! its absence leaves the MIDI driver as it is.

use crate::models::ModelFacts;
use crate::QuDriver;
use anyhow::{anyhow, ensure};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};

pub(crate) const PORT: u16 = 51326;

pub(crate) const FX_AT: usize = 11_574;
pub(crate) const FX_REC: usize = 74;
pub(crate) const FX_UNITS: usize = 4;
pub(crate) const FX_PARAMS: usize = 24;

const DUMP_LEN: usize = 25_888;
const RECORD: usize = 192;
const INPUTS: usize = 32;
const VERSION_LEN: usize = 12;
const SCENES: usize = 100;
const SCENE_RECORD: usize = 40;
const MAX_FRAME: usize = 32_768;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const HEARTBEAT_EVERY: Duration = Duration::from_secs(1);
const STATE_EVERY: Duration = Duration::from_secs(2);
const SCENES_EVERY: Duration = Duration::from_secs(20);
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

const REFUSED: &str = "The mixer refused the extra connection.";
const SILENT: &str = "The mixer did not answer the extra connection.";
const CLOSED: &str = "The mixer closed the extra connection.";
const UNEXPECTED: &str = "The mixer gave an unexpected answer on the extra connection.";
const MEASURED: &str = "The mixer model or firmware is not the measured one.";
const OTHER_MODEL: &str = "Scene names, links and effects were only measured on another model.";
const NOT_READY: &str = "The mixer's extra connection is not ready.";

const HEARTBEAT: [u8; 4] = [0x7F, 0x25, 0x00, 0x00];

#[derive(Clone)]
pub(crate) struct SceneSlot {
    pub slot: u16,
    pub stored: bool,
    pub name: String,
    pub record: [u8; SCENE_RECORD],
}

struct Inner {
    ready: bool,
    ready_revision: u64,
    reason: Option<&'static str>,
    dump: Vec<u8>,
    links: [u8; INPUTS],
    scenes: Option<Vec<SceneSlot>>,
    scene_revision: u64,
}

enum Command {
    Frame(Vec<u8>),
}

enum Frame {
    General { kind: u8, payload: Vec<u8> },
    Value([u8; 9]),
    Closed,
    Bad,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            ready: false,
            ready_revision: 0,
            reason: None,
            dump: Vec::new(),
            links: [0; INPUTS],
            scenes: None,
            scene_revision: 0,
        }
    }
}

impl Inner {
    fn set_ready(&mut self, ready: bool) {
        if self.ready != ready {
            self.ready = ready;
            self.ready_revision = self.ready_revision.wrapping_add(1);
        }
    }
}

pub(crate) struct FxRecord {
    pub type_id: u8,
    pub params: [u16; FX_PARAMS],
}

fn parse_record(dump: &[u8], unit: usize) -> Option<FxRecord> {
    if unit >= FX_UNITS {
        return None;
    }
    let start = FX_AT.checked_sub(1)?.checked_add(unit * FX_REC)?;
    let end = start.checked_add(1 + FX_REC)?;
    if end > dump.len() {
        return None;
    }
    let type_id = dump[start];
    let mut params = [0_u16; FX_PARAMS];
    for (index, word) in params.iter_mut().enumerate() {
        let at = start + 1 + 20 + index * 2;
        *word = u16::from_le_bytes([dump[at], dump[at + 1]]);
    }
    Some(FxRecord { type_id, params })
}

pub(crate) struct Pad {
    inner: Arc<Mutex<Inner>>,
    commands: mpsc::UnboundedSender<Command>,
    stop: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Pad {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Ok(mut task) = self.task.lock() {
            if let Some(task) = task.take() {
                task.abort();
            }
        }
    }
}

impl Pad {
    pub(crate) fn start(host: &str, port: u16, facts: &'static ModelFacts) -> Self {
        let measurements = facts.pad_firmware.is_some();
        let inner = Arc::new(Mutex::new(Inner {
            reason: (!measurements).then_some(OTHER_MODEL),
            ..Default::default()
        }));
        let (commands, receiver) = mpsc::unbounded_channel();
        let (stop, stop_rx) = watch::channel(false);
        let task = measurements.then(|| {
            tokio::spawn(run_pad(
                inner.clone(),
                host.to_string(),
                port,
                facts,
                receiver,
                stop_rx,
            ))
        });
        Self {
            inner,
            commands,
            stop,
            task: Mutex::new(task),
        }
    }

    pub(crate) async fn wait_settled(&self, limit: Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            {
                let inner = self.inner.lock().unwrap();
                if inner.ready || inner.reason.is_some() {
                    return;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn ready(&self) -> bool {
        self.inner.lock().unwrap().ready
    }

    pub(crate) fn ready_revision(&self) -> u64 {
        self.inner.lock().unwrap().ready_revision
    }

    pub(crate) fn reason(&self) -> Option<&'static str> {
        let inner = self.inner.lock().unwrap();
        if inner.ready {
            None
        } else {
            Some(inner.reason.unwrap_or(NOT_READY))
        }
    }

    pub(crate) fn send_frame(&self, bytes: Vec<u8>) -> anyhow::Result<()> {
        {
            let inner = self.inner.lock().unwrap();
            ensure!(inner.ready, "qu: {}", inner.reason.unwrap_or(NOT_READY));
        }
        self.commands
            .send(Command::Frame(bytes))
            .map_err(|_| anyhow!("qu: extra connection closed"))?;
        Ok(())
    }

    pub(crate) fn request_state(&self) -> anyhow::Result<()> {
        self.send_frame(state_request())
    }

    pub(crate) fn request_scenes(&self) -> anyhow::Result<()> {
        self.send_frame(scene_list_request())
    }

    pub(crate) fn pair_linked(&self, input: usize) -> Option<bool> {
        let left = input & !1;
        if left + 1 >= INPUTS {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        if !inner.ready {
            return None;
        }
        Some(inner.links[left] != 0 && inner.links[left + 1] != 0)
    }

    pub(crate) fn send_link(&self, input: usize, linked: bool) -> anyhow::Result<()> {
        ensure!(input < INPUTS && input.is_multiple_of(2), "qu: input {input} has no stereo pair");
        let first = u8::try_from(input).map_err(|_| anyhow!("qu: input {input} out of range"))?;
        self.send_frame(link_frame(first, linked))
    }

    pub(crate) fn scene_revision(&self) -> u64 {
        self.inner.lock().unwrap().scene_revision
    }

    pub(crate) fn scenes(&self) -> Option<Vec<SceneSlot>> {
        self.inner.lock().unwrap().scenes.clone()
    }

    pub(crate) fn fx_record(&self, unit: usize) -> Option<FxRecord> {
        self.with_dump(|dump| parse_record(dump, unit)).flatten()
    }

    pub(crate) fn with_dump<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let inner = self.inner.lock().unwrap();
        if !inner.ready || inner.dump.len() != DUMP_LEN {
            return None;
        }
        Some(read(&inner.dump))
    }

    /// Load a factory preset and wait until the mixer shows its effect.
    pub(crate) async fn recall_fx(&self, unit: usize, preset: u8, type_id: u8) -> anyhow::Result<()> {
        ensure!(unit < FX_UNITS, "qu: effect {unit} out of range");
        self.send_frame(vec![0xF7, 0x11, 0x11, 0x09, 0, unit as u8, 0, preset, 0])?;
        for _ in 0..8 {
            self.request_state()?;
            sleep(Duration::from_millis(250)).await;
            if self.fx_record(unit).is_some_and(|record| record.type_id == type_id) {
                return Ok(());
            }
        }
        Err(anyhow!("qu: the mixer did not load the effect"))
    }

    pub(crate) fn write_fx(&self, unit: usize, param: u8, word: u16) -> anyhow::Result<()> {
        ensure!(unit < FX_UNITS, "qu: effect {unit} out of range");
        ensure!(usize::from(param) < FX_PARAMS, "qu: effect parameter out of range");
        {
            let mut inner = self.inner.lock().unwrap();
            ensure!(inner.ready, "qu: {}", inner.reason.unwrap_or(NOT_READY));
            if inner.dump.len() == DUMP_LEN {
                let at = FX_AT + unit * FX_REC + 20 + usize::from(param) * 2;
                if at + 1 < inner.dump.len() {
                    inner.dump[at] = (word & 0xFF) as u8;
                    inner.dump[at + 1] = (word >> 8) as u8;
                }
            }
        }
        let unit = u8::try_from(unit).map_err(|_| anyhow!("qu: effect out of range"))?;
        self.send_frame(fx_set_frame(unit, param, word))
    }
}

impl QuDriver {
    pub(crate) fn pad(&self) -> Option<Arc<Pad>> {
        let guard = self.link.read().unwrap();
        guard.as_ref().and_then(|live| live.pad.clone())
    }
}

pub(crate) fn valid_scene_name(name: &str) -> anyhow::Result<()> {
    ensure!(!name.is_empty(), "Enter a name");
    ensure!(name.len() <= 14, "Scene names have at most 14 characters");
    ensure!(name.trim() == name, "Remove spaces at the ends of the name");
    ensure!(
        name.bytes().all(|byte| (0x20..=0x7E).contains(&byte)),
        "Scene names use plain text only"
    );
    Ok(())
}

fn scene_name(record: &[u8]) -> Option<String> {
    let name = &record[8..SCENE_RECORD];
    let end = name.iter().position(|byte| *byte == 0).unwrap_or(name.len());
    let text = std::str::from_utf8(&name[..end]).ok()?;
    if text.bytes().all(|byte| (0x20..=0x7E).contains(&byte)) {
        Some(text.to_string())
    } else {
        None
    }
}

fn general(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.push(0x7F);
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn hello_frame(port: u16) -> Vec<u8> {
    general(0x00, &port.to_le_bytes())
}

pub(crate) fn state_request() -> Vec<u8> {
    general(0x04, &[0x02, 0x00])
}

fn version_request() -> Vec<u8> {
    general(0x04, &[0x00, 0x01])
}

pub(crate) fn scene_list_request() -> Vec<u8> {
    general(0x04, &[0x0F, 0x00])
}

pub(crate) fn link_frame(first: u8, linked: bool) -> Vec<u8> {
    let mut payload = Vec::with_capacity(10);
    payload.push(first);
    payload.push(first.saturating_add(1));
    payload.push(u8::from(linked));
    payload.extend_from_slice(&[0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    general(0x09, &payload)
}

pub(crate) fn scene_store_frame(slot: u16, clear: bool) -> Vec<u8> {
    let command = if clear { 0x08 } else { 0x06 };
    let mut out = Vec::with_capacity(9);
    out.extend_from_slice(&[0xF7, 0x0F, 0x0F, command, 0, 0, 0]);
    out.extend_from_slice(&slot.to_le_bytes());
    out
}

pub(crate) fn scene_rename_frame(record: &[u8; SCENE_RECORD], name: &str) -> Vec<u8> {
    let mut payload = [0_u8; SCENE_RECORD];
    payload[..8].copy_from_slice(&record[..8]);
    let bytes = name.as_bytes();
    let count = bytes.len().min(SCENE_RECORD - 8);
    payload[8..8 + count].copy_from_slice(&bytes[..count]);
    general(0x17, &payload)
}

fn fx_set_frame(unit: u8, param: u8, word: u16) -> Vec<u8> {
    let bytes = word.to_le_bytes();
    vec![
        0xF7, 0x1A, 0x1A, 0x06, 0x00, unit, param, bytes[0], bytes[1],
    ]
}

fn validate_dump(dump: &[u8]) -> bool {
    if dump.len() != DUMP_LEN {
        return false;
    }
    (0..INPUTS).all(|input| dump[RECORD * (input + 1)] <= 1)
}

fn apply_dump(inner: &mut Inner, dump: Vec<u8>) -> bool {
    if !validate_dump(&dump) {
        return false;
    }
    inner.links = [0; INPUTS];
    for (input, flag) in inner.links.iter_mut().enumerate() {
        *flag = dump[RECORD * (input + 1)];
    }
    inner.dump = dump;
    true
}

fn parse_scenes(payload: &[u8]) -> Option<Vec<SceneSlot>> {
    if payload.len() != 2 + SCENES * SCENE_RECORD || payload[0] != 0x01 {
        return None;
    }
    let mut slots: Vec<Option<SceneSlot>> = vec![None; SCENES];
    for index in 0..SCENES {
        let at = 2 + index * SCENE_RECORD;
        let record_slice = &payload[at..at + SCENE_RECORD];
        let mut record = [0_u8; SCENE_RECORD];
        record.copy_from_slice(record_slice);
        let slot = u16::from_le_bytes([record[0], record[1]]);
        if usize::from(slot) >= SCENES || record[2] > 1 {
            return None;
        }
        let name = scene_name(&record)?;
        if slots[usize::from(slot)].is_some() {
            return None;
        }
        slots[usize::from(slot)] = Some(SceneSlot {
            slot,
            stored: record[2] == 1,
            name,
            record,
        });
    }
    let mut out = Vec::with_capacity(SCENES);
    for slot in slots {
        out.push(slot?);
    }
    Some(out)
}

fn check_version(payload: &[u8], facts: &ModelFacts) -> Result<(), &'static str> {
    if payload.len() != VERSION_LEN {
        return Err(UNEXPECTED);
    }
    if payload[0] != facts.box_id {
        return Err(MEASURED);
    }
    let minor = payload[2];
    let major = payload[3];
    if major == 0 || major > 9 || minor > 99 {
        return Err(MEASURED);
    }
    let firmware = format!("{major}.{minor}");
    if facts.pad_firmware == Some(firmware.as_str()) {
        Ok(())
    } else {
        Err(MEASURED)
    }
}

async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> std::io::Result<Frame> {
    let mut first = [0_u8; 1];
    reader.read_exact(&mut first).await?;
    match first[0] {
        0x7F => {
            let mut header = [0_u8; 3];
            reader.read_exact(&mut header).await?;
            let length = u16::from_le_bytes([header[1], header[2]]) as usize;
            if length > MAX_FRAME {
                return Ok(Frame::Bad);
            }
            let mut payload = vec![0_u8; length];
            reader.read_exact(&mut payload).await?;
            Ok(Frame::General {
                kind: header[0],
                payload,
            })
        }
        0xF7 => {
            let mut rest = [0_u8; 8];
            reader.read_exact(&mut rest).await?;
            let mut bytes = [0_u8; 9];
            bytes[0] = 0xF7;
            bytes[1..].copy_from_slice(&rest);
            Ok(Frame::Value(bytes))
        }
        _ => Ok(Frame::Bad),
    }
}

async fn write_timeout<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    timeout(WRITE_TIMEOUT, writer.write_all(bytes))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "write timed out"))?
}

async fn read_hello(stream: &mut TcpStream) -> Result<u16, &'static str> {
    let deadline = tokio::time::Instant::now() + REPLY_TIMEOUT;
    loop {
        let frame = match tokio::time::timeout_at(deadline, read_frame(stream)).await {
            Ok(Ok(frame)) => frame,
            Ok(Err(_)) => return Err(REFUSED),
            Err(_) => return Err(SILENT),
        };
        match frame {
            Frame::General { kind: 0, payload } if payload.len() == 2 => {
                let port = u16::from_le_bytes([payload[0], payload[1]]);
                if port == 0 {
                    return Err(UNEXPECTED);
                }
                return Ok(port);
            }
            Frame::General { kind: 0, .. } => return Err(UNEXPECTED),
            Frame::Closed => return Err(REFUSED),
            Frame::Bad => return Err(UNEXPECTED),
            Frame::Value(_) => continue,
            Frame::General { .. } => return Err(UNEXPECTED),
        }
    }
}

async fn session(
    inner: Arc<Mutex<Inner>>,
    host: &str,
    port: u16,
    facts: &'static ModelFacts,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    stop_rx: &mut watch::Receiver<bool>,
    reached_ready: &mut bool,
) -> &'static str {
    let mut stream = match timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port))).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(_)) => return REFUSED,
        Err(_) => return SILENT,
    };
    let Ok(peer) = stream.peer_addr() else {
        return REFUSED;
    };
    let bind = if peer.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let udp = match UdpSocket::bind(bind).await {
        Ok(udp) => udp,
        Err(_) => return REFUSED,
    };
    let Ok(local) = udp.local_addr() else {
        return REFUSED;
    };
    if write_timeout(&mut stream, &hello_frame(local.port())).await.is_err() {
        return REFUSED;
    }
    let mixer_port = match read_hello(&mut stream).await {
        Ok(port) => port,
        Err(reason) => return reason,
    };
    let mixer = std::net::SocketAddr::new(peer.ip(), mixer_port);
    let _ = udp.send_to(&HEARTBEAT, mixer).await;

    if write_timeout(&mut stream, &version_request()).await.is_err()
        || write_timeout(&mut stream, &scene_list_request()).await.is_err()
        || write_timeout(&mut stream, &state_request()).await.is_err()
    {
        return CLOSED;
    }

    let mut version_ok = false;
    let mut dump: Option<Vec<u8>> = None;
    let mut scenes: Option<Vec<SceneSlot>> = None;
    let deadline = Instant::now() + REPLY_TIMEOUT.max(Duration::from_secs(3));
    while !(version_ok && dump.is_some() && scenes.is_some()) {
        if *stop_rx.borrow() {
            return CLOSED;
        }
        let frame = match tokio::time::timeout_at(deadline, read_frame(&mut stream)).await {
            Ok(Ok(frame)) => frame,
            Ok(Err(_)) => return CLOSED,
            Err(_) => return SILENT,
        };
        match frame {
            Frame::General { kind: 0x01, payload } => {
                if let Err(reason) = check_version(&payload, facts) {
                    return reason;
                }
                version_ok = true;
            }
            Frame::General { kind: 0x06, payload } => {
                if !validate_dump(&payload) {
                    return UNEXPECTED;
                }
                dump = Some(payload);
            }
            Frame::General { kind: 0x16, payload } => {
                let Some(list) = parse_scenes(&payload) else {
                    return UNEXPECTED;
                };
                scenes = Some(list);
            }
            Frame::General { kind: 0x00, .. } => {}
            Frame::General { .. } | Frame::Value(_) => {}
            Frame::Closed => return CLOSED,
            Frame::Bad => return UNEXPECTED,
        }
    }

    {
        let mut state = inner.lock().unwrap();
        if !apply_dump(&mut state, dump.unwrap_or_default()) {
            return UNEXPECTED;
        }
        state.scenes = scenes;
        state.scene_revision = state.scene_revision.saturating_add(1);
        state.reason = None;
        state.set_ready(true);
    }
    *reached_ready = true;
    while commands.try_recv().is_ok() {}
    let (mut read_half, write_half) = stream.into_split();
    let (frames_tx, mut frames_rx) = mpsc::channel::<Frame>(16);
    let reader = tokio::spawn(async move {
        loop {
            let frame = match read_frame(&mut read_half).await {
                Ok(frame) => frame,
                Err(_) => Frame::Closed,
            };
            let ended = matches!(frame, Frame::Closed | Frame::Bad);
            if frames_tx.send(frame).await.is_err() || ended {
                break;
            }
        }
    });

    let mut out_writer = write_half;
    let mut heartbeat = tokio::time::interval_at(Instant::now() + HEARTBEAT_EVERY, HEARTBEAT_EVERY);
    let mut state_timer = tokio::time::interval_at(Instant::now() + STATE_EVERY, STATE_EVERY);
    let mut scenes_timer = tokio::time::interval_at(Instant::now() + SCENES_EVERY, SCENES_EVERY);
    let reason = loop {
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break CLOSED;
                }
            }
            frame = frames_rx.recv() => match frame {
                Some(Frame::Closed) | None => break CLOSED,
                Some(Frame::Bad) => break UNEXPECTED,
                Some(Frame::Value(bytes)) => {
                    let changed = bytes[1] == 0x22 && bytes[2] == 0x15;
                    if changed && write_timeout(&mut out_writer, &state_request()).await.is_err() {
                        break CLOSED;
                    }
                }
                Some(Frame::General { kind, payload }) => match kind {
                    0x06 => {
                        let mut state = inner.lock().unwrap();
                        if !apply_dump(&mut state, payload) { break UNEXPECTED; }
                    }
                    0x01 => {
                        if let Err(reason) = check_version(&payload, facts) { break reason; }
                    }
                    0x16 => {
                        let Some(list) = parse_scenes(&payload) else { break UNEXPECTED; };
                        let mut state = inner.lock().unwrap();
                        state.scenes = Some(list);
                        state.scene_revision = state.scene_revision.saturating_add(1);
                    }
                    0x09 if payload.len() >= 3 => {
                        let left = if usize::from(payload[1]) < INPUTS { usize::from(payload[1]) & !1 } else { usize::from(payload[0]) & !1 };
                        if left + 1 < INPUTS {
                            let on = u8::from(payload[2] != 0);
                            let mut state = inner.lock().unwrap();
                            state.links[left] = on;
                            state.links[left + 1] = on;
                        }
                        if write_timeout(&mut out_writer, &state_request()).await.is_err() { break CLOSED; }
                    }
                    _ => {}
                },
            },
            command = commands.recv() => match command {
                Some(Command::Frame(bytes)) => {
                    if write_timeout(&mut out_writer, &bytes).await.is_err() { break CLOSED; }
                }
                None => break CLOSED,
            },
            _ = heartbeat.tick() => {
                let _ = udp.send_to(&HEARTBEAT, mixer).await;
            }
            _ = state_timer.tick() => {
                if write_timeout(&mut out_writer, &state_request()).await.is_err() { break CLOSED; }
            }
            _ = scenes_timer.tick() => {
                if write_timeout(&mut out_writer, &scene_list_request()).await.is_err() { break CLOSED; }
            }
        }
    };
    reader.abort();
    let _ = out_writer.shutdown().await;
    {
        let mut state = inner.lock().unwrap();
        state.set_ready(false);
        state.reason = Some(reason);
    }
    reason
}

async fn run_pad(
    inner: Arc<Mutex<Inner>>,
    host: String,
    port: u16,
    facts: &'static ModelFacts,
    mut commands: mpsc::UnboundedReceiver<Command>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut backoff = BACKOFF_MIN;
    loop {
        if *stop_rx.borrow() {
            break;
        }
        let mut reached_ready = false;
        let reason = session(
            inner.clone(),
            &host,
            port,
            facts,
            &mut commands,
            &mut stop_rx,
            &mut reached_ready,
        )
        .await;
        if *stop_rx.borrow() {
            break;
        }
        {
            let mut state = inner.lock().unwrap();
            state.set_ready(false);
            state.reason = Some(reason);
        }
        if reason == MEASURED {
            break;
        }
        let wait = if reached_ready {
            backoff = BACKOFF_MIN;
            BACKOFF_MIN
        } else {
            let wait = backoff;
            backoff = (backoff * 2).min(BACKOFF_MAX);
            wait
        };
        tokio::select! {
            _ = sleep(wait) => {}
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() { break; }
            }
        }
    }
    let mut state = inner.lock().unwrap();
    state.set_ready(false);
    if state.reason != Some(MEASURED) {
        state.reason = Some(CLOSED);
    }
}
