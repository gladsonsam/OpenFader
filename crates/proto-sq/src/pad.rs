//! The SQ app connection: frames, handshake, state block, changes and setters.

use crate::link::Shared;
use crate::models::ModelFacts;
use crate::params::Value;
use crate::strips::{self, Family};
use anyhow::{anyhow, bail};
use openfader_core::StripId;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant, MissedTickBehavior};

/// Control port of the app connection.
pub const PORT: u16 = 51_326;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(30);
const KEEPALIVE: Duration = Duration::from_secs(1);
const BLOB_MAX_AGE: Duration = Duration::from_secs(3);
const HEALTH_POLL: Duration = Duration::from_millis(250);
const HANDSHAKE_STEP: Duration = Duration::from_millis(40);
const MAX_PAYLOAD: usize = 97_376;
const PAD_QUEUE: usize = 256;

const BLOB_LEN: usize = 97_376;
const SCENE_LIST_LEN: usize = 5_407;
const SCENES: usize = 300;
const SCENE_PREFIX: [u8; 7] = [0x02, 0x02, 0x21, 0x00, 0x00, 0x00, 0x00];
const SCENE_REQUEST: [u8; 8] = [0xF7, 0x02, 0x02, 0x20, 0xFF, 0xFF, 0xFF, 0xFF];
const BLOCK_BASE: usize = 884;
const BLOCK_STRIDE: usize = 336;
const SECTION_BASE: usize = 43_520;
const SECTION_STRIDE: usize = 300;
const PREAMP_BASE: usize = 80_028;
const PREAMP_STRIDE: usize = 4;

const COMP_RATIOS: [f32; 41] = [
    1.0, 1.03, 1.05, 1.07, 1.1, 1.15, 1.2, 1.25, 1.3, 1.35, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9,
    2.0, 2.3, 2.5, 2.7, 3.0, 3.1, 3.5, 3.7, 4.0, 4.3, 4.5, 4.7, 5.0, 5.3, 5.5, 5.7, 6.0,
    7.0, 8.0, 10.0, 12.0, 16.0, 20.0, 40.0, 101.0,
];

type Commands = Arc<Mutex<Option<mpsc::Sender<Vec<u8>>>>>;

pub(crate) struct Pad {
    commands: Commands,
    task: JoinHandle<()>,
}

impl Pad {
    pub(crate) fn spawn(shared: Arc<Shared>, addr: String) -> Self {
        let commands: Commands = Arc::new(Mutex::new(None));
        let task = tokio::spawn(run(shared, addr, commands.clone()));
        Self { commands, task }
    }

    pub(crate) fn send(&self, bytes: Vec<u8>) -> anyhow::Result<()> {
        let sender = { self.commands.lock().unwrap().clone() };
        let sender = sender.ok_or_else(|| anyhow!("sq: the app connection is not available"))?;
        sender
            .try_send(bytes)
            .map_err(|_| anyhow!("sq: the app connection is busy"))
    }

    pub(crate) fn abort(self) {
        self.task.abort();
    }
}

/// The strip block number of a strip, when the app side serves it.
pub(crate) fn handles(family: Family, index: usize) -> Option<u8> {
    match family {
        Family::Ch if index < 48 => Some(index as u8),
        Family::FxRet if index < 4 => Some(0x40 + index as u8),
        Family::Bus if index < 12 => Some(0x58 + index as u8),
        Family::Main if index == 0 => Some(0x68),
        _ => None,
    }
}

fn strip_at_b3(b3: u8) -> Option<(Family, usize)> {
    match b3 {
        0x00..=0x2F => Some((Family::Ch, usize::from(b3))),
        0x40..=0x43 => Some((Family::FxRet, usize::from(b3 - 0x40))),
        0x58..=0x63 => Some((Family::Bus, usize::from(b3 - 0x58))),
        0x68 => Some((Family::Main, 0)),
        _ => None,
    }
}

enum Frame {
    Header { subtype: u8, payload: Vec<u8> },
    Dsp([u8; 8]),
}

struct FrameParser {
    buffer: Vec<u8>,
    frames: VecDeque<Frame>,
}

impl FrameParser {
    fn new() -> Self {
        Self {
            buffer: Vec::new(),
            frames: VecDeque::new(),
        }
    }

    fn feed(&mut self, data: &[u8]) -> anyhow::Result<()> {
        self.buffer.extend_from_slice(data);
        while let Some(&marker) = self.buffer.first() {
            match marker {
                0x7F => {
                    if self.buffer.len() < 6 {
                        break;
                    }
                    let Some(&subtype) = self.buffer.get(1) else {
                        break;
                    };
                    let Some(length_bytes) = self.buffer.get(2..6) else {
                        break;
                    };
                    let Ok(length_array) = <[u8; 4]>::try_from(length_bytes) else {
                        break;
                    };
                    let length = u32::from_le_bytes(length_array) as usize;
                    if length > MAX_PAYLOAD {
                        bail!("sq: an app frame is too large");
                    }
                    let Some(total) = 6usize.checked_add(length) else {
                        bail!("sq: an app frame is too large");
                    };
                    if self.buffer.len() < total {
                        break;
                    }
                    let Some(payload) = self.buffer.get(6..total) else {
                        break;
                    };
                    let payload = payload.to_vec();
                    self.buffer.drain(..total);
                    self.frames.push_back(Frame::Header { subtype, payload });
                }
                0xF7 => {
                    if self.buffer.len() < 8 {
                        break;
                    }
                    let Some(bytes) = self.buffer.get(..8) else {
                        break;
                    };
                    let mut raw = [0_u8; 8];
                    raw.copy_from_slice(bytes);
                    self.buffer.drain(..8);
                    self.frames.push_back(Frame::Dsp(raw));
                }
                _ => bail!("sq: unexpected app frame marker"),
            }
        }
        Ok(())
    }

    fn pop(&mut self) -> Option<Frame> {
        self.frames.pop_front()
    }
}

fn header_frame(subtype: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.push(0x7F);
    out.push(subtype);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn dsp_frame(b0: u8, category: u8, register: u8, ch: u8, modifier: u8, value: u16) -> Vec<u8> {
    vec![
        0xF7,
        b0,
        category,
        register,
        ch,
        modifier,
        (value & 0xFF) as u8,
        (value >> 8) as u8,
    ]
}

async fn write_frame(stream: &mut TcpStream, bytes: &[u8]) -> anyhow::Result<()> {
    match timeout(SEND_LIMIT, stream.write_all(bytes)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => bail!("sq: cannot send to the app: {error}"),
        Err(_) => bail!("sq: the app connection did not take the request"),
    }
}

async fn next_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    parser: &mut FrameParser,
    limit: Duration,
) -> anyhow::Result<Frame> {
    loop {
        if let Some(frame) = parser.pop() {
            return Ok(frame);
        }
        let mut buffer = [0_u8; 4096];
        match timeout(limit, reader.read(&mut buffer)).await {
            Ok(Ok(0)) => bail!("sq: the app connection closed"),
            Ok(Ok(count)) => parser.feed(&buffer[..count])?,
            Ok(Err(error)) => bail!("sq: the app connection closed: {error}"),
            Err(_) => bail!("sq: the app did not answer in time"),
        }
    }
}

fn expect_header(frame: Frame, subtype: u8, length: Option<usize>) -> anyhow::Result<Vec<u8>> {
    match frame {
        Frame::Header {
            subtype: got,
            payload,
        } if got == subtype && length.is_none_or(|wanted| payload.len() == wanted) => Ok(payload),
        _ => bail!("sq: unexpected app handshake frame"),
    }
}

fn app_addr(addr: &str) -> anyhow::Result<String> {
    let Some((host, _)) = addr.rsplit_once(':') else {
        bail!("sq: mixer address has no host");
    };
    if host.is_empty() {
        bail!("sq: empty mixer address");
    }
    Ok(format!("{host}:{PORT}"))
}

async fn run(shared: Arc<Shared>, addr: String, commands: Commands) {
    loop {
        if shared.stopping() {
            break;
        }
        let _ = session(&shared, &addr, &commands).await;
        {
            *commands.lock().unwrap() = None;
        }
        shared.set_app_health(false);
        if shared.stopping() {
            break;
        }
        let mut stop = shared.stop_receiver();
        tokio::select! {
            _ = sleep(RETRY) => {}
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
        }
    }
}

async fn session(
    shared: &Arc<Shared>,
    addr: &str,
    commands: &Commands,
) -> anyhow::Result<()> {
    let authority = app_addr(addr)?;
    let mut stream = match timeout(CONNECT_TIMEOUT, TcpStream::connect(&authority)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => bail!("sq: cannot connect to the app at {authority}: {error}"),
        Err(_) => bail!("sq: no answer from the app at {authority}"),
    };
    let udp = UdpSocket::bind("0.0.0.0:0").await?;
    let udp_port = udp.local_addr()?.port();
    let mut parser = FrameParser::new();

    write_frame(&mut stream, &header_frame(0x00, &udp_port.to_le_bytes())).await?;
    let _meter = expect_header(
        next_frame(&mut stream, &mut parser, HANDSHAKE_TIMEOUT).await?,
        0x00,
        Some(2),
    )?;
    write_frame(&mut stream, &header_frame(0x01, &[])).await?;
    let _version = expect_header(
        next_frame(&mut stream, &mut parser, HANDSHAKE_TIMEOUT).await?,
        0x02,
        Some(12),
    )?;
    write_frame(&mut stream, &header_frame(0x14, &[])).await?;
    let _initial = expect_header(
        next_frame(&mut stream, &mut parser, HANDSHAKE_TIMEOUT).await?,
        0x15,
        Some(720),
    )?;
    write_frame(&mut stream, &header_frame(0x0B, &[0x02, 0x00])).await?;
    let types = expect_header(
        next_frame(&mut stream, &mut parser, HANDSHAKE_TIMEOUT).await?,
        0x0C,
        Some(2),
    )?;
    if types != [0x01, 0x00] {
        bail!("sq: unexpected app type reply");
    }
    let subscribe = vec![0xFF_u8; 8192];
    write_frame(&mut stream, &header_frame(0x0A, &subscribe)).await?;
    for subtype in [0x0D, 0x11, 0x0F] {
        sleep(HANDSHAKE_STEP).await;
        write_frame(&mut stream, &header_frame(subtype, &[])).await?;
    }
    sleep(HANDSHAKE_STEP).await;
    write_frame(&mut stream, &SCENE_REQUEST).await?;
    write_frame(&mut stream, &header_frame(0x03, &[])).await?;

    let (mut reader, mut writer) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(PAD_QUEUE);
    let (failed_tx, mut failed_rx) = watch::channel(false);
    let writer_task = tokio::spawn(async move {
        while let Some(bytes) = rx.recv().await {
            let sent = matches!(
                timeout(SEND_LIMIT, writer.write_all(&bytes)).await,
                Ok(Ok(()))
            );
            if !sent {
                let _ = failed_tx.send(true);
                return;
            }
        }
    });
    {
        *commands.lock().unwrap() = Some(tx.clone());
    }
    let result = read_session(shared, &mut reader, &mut parser, &tx, &mut failed_rx).await;
    {
        *commands.lock().unwrap() = None;
    }
    writer_task.abort();
    result
}

async fn read_session(
    shared: &Arc<Shared>,
    reader: &mut OwnedReadHalf,
    parser: &mut FrameParser,
    tx: &mpsc::Sender<Vec<u8>>,
    failed_rx: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let facts = shared.facts();
    let mut stop = shared.stop_receiver();
    let mut got_blob = false;
    let mut got_scenes = false;
    let mut healthy = false;
    let mut last_blob: Option<Instant> = None;
    let started = Instant::now();
    let mut buffer = [0_u8; 8192];
    let mut keepalive = tokio::time::interval_at(Instant::now() + KEEPALIVE, KEEPALIVE);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut health = tokio::time::interval(HEALTH_POLL);
    health.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        if shared.stopping() {
            return Ok(());
        }
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    return Ok(());
                }
            }
            changed = failed_rx.changed() => {
                if changed.is_err() || *failed_rx.borrow() {
                    return Ok(());
                }
            }
            _ = health.tick() => {
                if last_blob.is_some_and(|at| at.elapsed() > BLOB_MAX_AGE) {
                    return Ok(());
                }
                if (!got_blob || !got_scenes) && started.elapsed() > BLOB_MAX_AGE {
                    return Ok(());
                }
            }
            _ = keepalive.tick() => {
                tx.try_send(header_frame(0x03, &[]))
                    .map_err(|_| anyhow!("sq: the app connection is busy"))?;
            }
            read = reader.read(&mut buffer) => {
                let count = match read {
                    Ok(0) => return Ok(()),
                    Ok(count) => count,
                    Err(error) => return Err(anyhow!("sq: app connection closed: {error}")),
                };
                parser.feed(&buffer[..count])?;
                while let Some(frame) = parser.pop() {
                    match frame {
                        Frame::Header { subtype: 0x04, payload } => {
                            apply_blob(shared, facts, &payload)?;
                            got_blob = true;
                            last_blob = Some(Instant::now());
                        }
                        Frame::Header { subtype: 0x08, payload } => {
                            if payload.len() == SCENE_LIST_LEN {
                                let names = parse_scene_list(&payload)?;
                                shared.set_scene_names(names);
                                got_scenes = true;
                            }
                        }
                        Frame::Header { .. } => {}
                        Frame::Dsp(raw) => apply_dsp(shared, facts, &raw),
                    }
                    if !healthy
                        && got_blob
                        && got_scenes
                        && last_blob.is_some_and(|at| at.elapsed() <= BLOB_MAX_AGE)
                    {
                        shared.set_app_health(true);
                        healthy = true;
                    }
                }
            }
        }
    }
}

fn byte_at(data: &[u8], offset: usize) -> Option<u8> {
    data.get(offset).copied()
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let bytes = data.get(offset..end)?;
    let array: [u8; 2] = bytes.try_into().ok()?;
    Some(u16::from_le_bytes(array))
}

fn db_value(raw: u16) -> Value {
    Value::Db((f32::from(raw) - 32_768.0) / 256.0)
}

fn level_value(raw: u16) -> Value {
    if raw == 0 {
        Value::Db(f32::NEG_INFINITY)
    } else {
        db_value(raw)
    }
}

fn freq_value(raw: u16) -> Value {
    let hz = 10.0_f32.powf((f32::from(raw) + 9_206.0) / 15_308.0);
    Value::Number(if hz.is_finite() {
        hz.clamp(20.0, 20_000.0)
    } else {
        20.0
    })
}

fn ratio_value(raw: u16) -> Value {
    Value::Number(COMP_RATIOS[usize::from(raw.min(40))])
}

fn parse_scene_list(payload: &[u8]) -> anyhow::Result<Vec<String>> {
    if payload.len() != SCENE_LIST_LEN {
        bail!("sq: the app scene list has {} bytes", payload.len());
    }
    if payload.get(..SCENE_PREFIX.len()) != Some(SCENE_PREFIX.as_slice()) {
        bail!("sq: unexpected app scene list header");
    }
    let mut names = Vec::with_capacity(SCENES);
    for index in 0..SCENES {
        let start = SCENE_PREFIX.len() + index * 18;
        let Some(record) = payload.get(start..start + 18) else {
            bail!("sq: the app scene list is short");
        };
        let flag = record[0];
        let Some(text) = record.get(1..17) else {
            bail!("sq: the app scene list is short");
        };
        let end = text
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(text.len());
        let name = String::from_utf8_lossy(&text[..end]).trim_end().to_string();
        names.push(if flag != 0 { name } else { String::new() });
    }
    Ok(names)
}

fn apply_blob(shared: &Shared, facts: &ModelFacts, payload: &[u8]) -> anyhow::Result<()> {
    if payload.len() != BLOB_LEN {
        bail!("sq: the app state block has {} bytes", payload.len());
    }
    let mut updates: Vec<(StripId, &'static str, Value)> = Vec::with_capacity(4096);
    for family in [Family::Ch, Family::FxRet, Family::Bus, Family::Main] {
        for index in 0..family.count(facts) {
            let Some(b3) = handles(family, index) else {
                continue;
            };
            let Some(strip) = strips::strip_of(family, index, facts) else {
                continue;
            };
            let b3 = usize::from(b3);
            let block = BLOCK_BASE + b3 * BLOCK_STRIDE;
            if let Some(raw) = payload.get(block..block + 16) {
                let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
                let name = String::from_utf8_lossy(&raw[..end]).into_owned();
                if !name.is_empty() {
                    updates.push((strip, "name", Value::Text(name)));
                }
            }
            if let Some(on) = byte_at(payload, block + 87) {
                updates.push((strip, "hpf_on", Value::Switch(on != 0)));
            }
            if let Some(raw) = u16_at(payload, block + 84) {
                updates.push((strip, "hpf_freq", freq_value(raw)));
            }
            if let Some(on) = byte_at(payload, block + 121) {
                updates.push((strip, "gate_on", Value::Switch(on != 0)));
            }
            if let Some(raw) = u16_at(payload, block + 98) {
                updates.push((strip, "gate_thr", db_value(raw)));
            }
            if let Some(on) = byte_at(payload, block + 302) {
                updates.push((strip, "comp_on", Value::Switch(on != 0)));
            }
            if let Some(ratio) = byte_at(payload, block + 267) {
                updates.push((strip, "comp_ratio", ratio_value(u16::from(ratio))));
            }
            if let Some(on) = byte_at(payload, block + 173) {
                updates.push((strip, "eq_on", Value::Switch(on != 0)));
            }
            for (band, gain_offset, freq_offset) in
                [(1, 124, 126), (2, 130, 132), (3, 136, 138), (4, 142, 144)]
            {
                if let Some(raw) = u16_at(payload, block + gain_offset) {
                    let id = match band {
                        1 => "eq1_gain",
                        2 => "eq2_gain",
                        3 => "eq3_gain",
                        _ => "eq4_gain",
                    };
                    updates.push((strip, id, db_value(raw)));
                }
                if let Some(raw) = u16_at(payload, block + freq_offset) {
                    let id = match band {
                        1 => "eq1_freq",
                        2 => "eq2_freq",
                        3 => "eq3_freq",
                        _ => "eq4_freq",
                    };
                    updates.push((strip, id, freq_value(raw)));
                }
            }
            if let Some(on) = byte_at(payload, block + 306) {
                updates.push((strip, "delay_on", Value::Switch(on != 0)));
            }
            if let Some(raw) = u16_at(payload, block + 304) {
                updates.push((strip, "delay_ms", Value::Number(f32::from(raw) / 96.0)));
            }
            if let Some(raw) = u16_at(payload, block + 324) {
                updates.push((strip, "trim", db_value(raw)));
            }
            if let Some(flags) = byte_at(payload, block + 332) {
                updates.push((strip, "mute", Value::Switch(flags & 0x02 != 0)));
            }
            let section = SECTION_BASE + b3 * SECTION_STRIDE;
            if let Some(raw) = u16_at(payload, section + 96) {
                updates.push((strip, "fader", level_value(raw)));
            }
            if family == Family::Ch {
                let preamp = PREAMP_BASE + index * PREAMP_STRIDE;
                if let Some(raw) = u16_at(payload, preamp) {
                    updates.push((strip, "gain", db_value(raw)));
                }
                if let Some(on) = byte_at(payload, preamp + 2) {
                    updates.push((strip, "phantom", Value::Switch(on != 0)));
                }
            }
        }
    }
    shared.apply_app_values(updates);
    Ok(())
}

fn apply_dsp(shared: &Shared, facts: &ModelFacts, raw: &[u8; 8]) {
    let category = raw[2];
    let register = raw[3];
    let b3 = raw[4];
    let modifier = raw[5];
    let value = u16::from_le_bytes([raw[6], raw[7]]);
    if category == 0x02 && register == 0x1C && value == 0xFFFF {
        let id = u16::from(raw[4]) | (u16::from(raw[5]) << 8);
        if id < SCENES as u16 {
            shared.notice_scene(u32::from(id) + 1);
        }
        return;
    }
    let Some((family, index)) = strip_at_b3(b3) else {
        return;
    };
    let Some(strip) = strips::strip_of(family, index, facts) else {
        return;
    };
    let update = match (category, register, modifier) {
        (0x07, 0x0C, _) => Some(("mute", Value::Switch(value != 0))),
        (0x07, 0x0E, 0x20) => Some(("fader", level_value(value))),
        (0x0C, 0x0C, _) => Some(("gain", db_value(value))),
        (0x0C, 0x0D, _) => Some(("phantom", Value::Switch(value != 0))),
        (0x0C, 0x0F, _) => Some(("trim", db_value(value))),
        (0x0E, 0x0C, _) => Some(("hpf_on", Value::Switch(value != 0))),
        (0x0E, 0x0D, _) => Some(("hpf_freq", freq_value(value))),
        (0x0F, 0x0C, _) => Some(("gate_on", Value::Switch(value != 0))),
        (0x0F, 0x0E, _) => Some(("gate_thr", db_value(value))),
        (0x13, 0x0C, _) => Some(("comp_on", Value::Switch(value != 0))),
        (0x13, 0x0F, _) => Some(("comp_ratio", ratio_value(value))),
        (0x11, 0x1A, _) => Some(("eq_on", Value::Switch(value != 0))),
        (0x11, 0x0C, _) => Some(("eq1_gain", db_value(value))),
        (0x11, 0x0D, _) => Some(("eq1_freq", freq_value(value))),
        (0x11, 0x10, _) => Some(("eq2_gain", db_value(value))),
        (0x11, 0x11, _) => Some(("eq2_freq", freq_value(value))),
        (0x11, 0x13, _) => Some(("eq3_gain", db_value(value))),
        (0x11, 0x14, _) => Some(("eq3_freq", freq_value(value))),
        (0x11, 0x16, _) => Some(("eq4_gain", db_value(value))),
        (0x11, 0x17, _) => Some(("eq4_freq", freq_value(value))),
        (0x14, 0x0C, _) => Some(("delay_on", Value::Switch(value != 0))),
        (0x14, 0x0D, _) => Some(("delay_ms", Value::Number(f32::from(value) / 96.0))),
        _ => None,
    };
    if let Some((id, value)) = update {
        shared.apply_app_values(vec![(strip, id, value)]);
    }
}

fn db_to_wire(db: f32) -> Option<u16> {
    if !db.is_finite() {
        return None;
    }
    let raw = (32_768.0 + db * 256.0).round();
    if !raw.is_finite() || !(0.0..=65_535.0).contains(&raw) {
        return None;
    }
    Some(raw as u16)
}

fn level_to_wire(db: f32) -> anyhow::Result<u16> {
    if db.is_nan() {
        bail!("sq: fader level is not a number");
    }
    if !db.is_finite() {
        return Ok(0);
    }
    let raw = (32_768.0 + db * 256.0).round();
    Ok(raw.clamp(0.0, 35_328.0) as u16)
}

fn freq_to_wire(hz: f32) -> Option<u16> {
    if !hz.is_finite() || !(20.0..=2_000.0).contains(&hz) {
        return None;
    }
    let raw = (-9_206.0 + 15_308.0 * hz.log10()).round();
    if !raw.is_finite() || !(0.0..=65_535.0).contains(&raw) {
        return None;
    }
    Some(raw as u16)
}

pub(crate) fn set_frame(id: &str, b3: u8, value: &Value) -> anyhow::Result<Vec<u8>> {
    match id {
        "fader" => {
            let Value::Db(db) = value else {
                bail!("sq: fader requires a number");
            };
            let wire = level_to_wire(*db)?;
            Ok(dsp_frame(0x07, 0x07, 0x0E, b3, 0x20, wire))
        }
        "mute" => {
            let Value::Switch(on) = value else {
                bail!("sq: mute requires a switch");
            };
            Ok(dsp_frame(0x07, 0x07, 0x0C, b3, 0x00, u16::from(*on)))
        }
        "gain" => {
            let Value::Db(db) = value else {
                bail!("sq: gain requires a number");
            };
            if !db.is_finite() || !(0.0..=60.0).contains(db) {
                bail!("sq: gain out of range 0..60");
            }
            let wire = db_to_wire(*db).ok_or_else(|| anyhow!("sq: gain out of range 0..60"))?;
            Ok(dsp_frame(0x08, 0x0C, 0x0C, b3, 0x01, wire))
        }
        "phantom" => {
            let Value::Switch(on) = value else {
                bail!("sq: phantom requires a switch");
            };
            Ok(dsp_frame(0x38, 0x0C, 0x0D, b3, 0x01, u16::from(*on)))
        }
        "hpf_on" => {
            let Value::Switch(on) = value else {
                bail!("sq: hpf_on requires a switch");
            };
            Ok(dsp_frame(0x08, 0x0E, 0x0C, b3, 0x00, u16::from(*on)))
        }
        "hpf_freq" => {
            let Value::Number(hz) = value else {
                bail!("sq: hpf_freq requires a number");
            };
            let wire = freq_to_wire(*hz)
                .ok_or_else(|| anyhow!("sq: hpf_freq out of range 20..2000"))?;
            Ok(dsp_frame(0x08, 0x0E, 0x0D, b3, 0x00, wire))
        }
        _ => bail!("sq: {id} cannot be set through the app connection"),
    }
}
