//! TCP link, state store, keep-alive, end detection, discovery and probe.

use crate::library::Library;
use crate::meters::{self, Meters};
use crate::models::{self, Facts};
use crate::params;
use crate::strips;
use crate::tree::{self, Tree};
use crate::wire::{self, Value};
use crate::StudioLiveDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate, ParamValue, StripId};
use openfader_transport::discovery::DiscoveredDevice;
use openfader_transport::read_only::{Access, Traffic};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

/// Control port of the mixer.
pub const PORT: u16 = wire::CONTROL_PORT;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const STATE_LIMIT: Duration = Duration::from_secs(10);
const HEALTH_SILENCE: Duration = Duration::from_secs(5);
const LOST_SILENCE: Duration = Duration::from_secs(6);
/// The app reports a mixer that is silent for two seconds.
const ASK_AFTER_SILENCE: Duration = Duration::from_millis(500);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(1);
const EXPIRE_EVERY: Duration = Duration::from_millis(250);
const PENDING_LIMIT: Duration = Duration::from_secs(3);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const IDENTITY_WAIT: Duration = Duration::from_secs(2);
const BURST: usize = 40;
const BURST_REST: Duration = Duration::from_millis(10);
const OUTBOUND_QUEUE: usize = 4096;

pub(crate) type State = params::State;

struct Pending {
    value: Value,
    at: Instant,
    active: bool,
}

#[derive(Default)]
pub(crate) struct Store {
    pub(crate) values: State,
    /// Last value the mixer reported.
    told: State,
    pending: HashMap<String, Vec<Pending>>,
}

struct Shared {
    facts: Mutex<Facts>,
    store: Mutex<Store>,
    last_received: Mutex<Instant>,
    ended: AtomicBool,
    end_error: Mutex<Option<String>>,
    ready: AtomicBool,
    state_in: AtomicBool,
    reply_in: AtomicBool,
    traffic: Arc<Traffic>,
    access: Access,
    hold: Arc<AtomicBool>,
    updates: broadcast::Sender<ParamUpdate>,
    stop: watch::Sender<bool>,
    outbound: mpsc::Sender<Vec<u8>>,
    meters: Arc<Meters>,
    library: Arc<Mutex<Library>>,
}

impl Shared {
    fn fail(&self, message: impl Into<String>) {
        if let Ok(mut error) = self.end_error.lock() {
            if error.is_none() {
                *error = Some(message.into());
            }
        }
        self.ended.store(true, Ordering::Release);
        let _ = self.stop.send(true);
    }
}

fn current_facts(shared: &Shared) -> Facts {
    match shared.facts.lock() {
        Ok(facts) => facts.clone(),
        Err(_) => models::offline(),
    }
}

pub(crate) struct Live {
    pub(crate) info: MixerInfo,
    pub(crate) addr: String,
    pub(crate) meters: Arc<Meters>,
    pub(crate) library: Arc<Mutex<Library>>,
    shared: Arc<Shared>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
    meter_task: JoinHandle<()>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.shared.stop.send(true);
        self.read_task.abort();
        self.write_task.abort();
        self.meter_task.abort();
    }
}

impl Live {
    pub(crate) async fn open(
        addr: &str,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
    ) -> anyhow::Result<Self> {
        let authority = normalize_addr(addr)?;
        let stream =
            match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&authority)).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => bail!("studiolive: cannot connect to {authority}: {error}"),
                Err(_) => bail!("studiolive: no answer from {authority}"),
            };
        let _ = stream.set_nodelay(true);
        let mixer_ip = stream
            .peer_addr()
            .map_err(|error| anyhow!("studiolive: cannot read mixer address: {error}"))?
            .ip();
        let meter_socket =
            tokio::net::UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))
                .await
                .map_err(|error| anyhow!("studiolive: cannot bind meter port: {error}"))?;
        let meter_port = meter_socket
            .local_addr()
            .map_err(|error| anyhow!("studiolive: cannot read meter port: {error}"))?
            .port();
        let meters = Arc::new(Meters::new());
        let library = Arc::new(Mutex::new(Library::new()));
        let offline = models::offline();
        let (read_half, write_half) = stream.into_split();
        let (out_tx, out_rx) = mpsc::channel(OUTBOUND_QUEUE);
        let (stop_tx, stop_rx) = watch::channel(false);
        let traffic = Arc::new(Traffic::default());
        let shared = Arc::new(Shared {
            facts: Mutex::new(models::offline()),
            store: Mutex::new(Store::default()),
            last_received: Mutex::new(Instant::now()),
            ended: AtomicBool::new(false),
            end_error: Mutex::new(None),
            ready: AtomicBool::new(false),
            state_in: AtomicBool::new(false),
            reply_in: AtomicBool::new(false),
            traffic,
            access,
            hold,
            updates,
            stop: stop_tx,
            outbound: out_tx,
            meters: meters.clone(),
            library: library.clone(),
        });
        let write_task = tokio::spawn(writer_task(
            write_half,
            out_rx,
            shared.clone(),
            stop_rx.clone(),
        ));
        let read_task = tokio::spawn(reader_task(read_half, shared.clone(), stop_rx.clone()));
        let meter_task = tokio::spawn(meter_receiver_task(
            meter_socket,
            mixer_ip,
            shared.clone(),
            stop_rx,
        ));
        let mut live = Self {
            info: MixerInfo {
                name: offline.display_name(),
                model: offline.name,
                firmware: String::new(),
                addr: authority.clone(),
            },
            addr: authority,
            meters,
            library,
            shared,
            read_task,
            write_task,
            meter_task,
        };
        let subscribe = wire::jm_subscribe()?;
        live.queue_frame("JM", &subscribe)?;
        live.wait_ready().await?;
        let facts = live.facts();
        let firmware = match live.get("global/mixer_version") {
            Some(Value::Text(text)) => text,
            _ => String::new(),
        };
        live.info = MixerInfo {
            name: facts.display_name(),
            model: facts.name.clone(),
            firmware,
            addr: live.addr.clone(),
        };
        live.shared.ready.store(true, Ordering::Release);
        let _ = live.queue_frame("UM", &meter_port.to_le_bytes());
        Ok(live)
    }

    async fn wait_ready(&self) -> anyhow::Result<()> {
        let deadline = tokio::time::Instant::now() + STATE_LIMIT;
        loop {
            if self.shared.ended.load(Ordering::Acquire) {
                let error = self.end_error().unwrap_or_else(|| {
                    "studiolive: connection closed before the mixer state arrived".into()
                });
                bail!("{error}");
            }
            if self.shared.state_in.load(Ordering::Acquire)
                && self.shared.reply_in.load(Ordering::Acquire)
            {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                let missing = if !self.shared.state_in.load(Ordering::Acquire) {
                    "state"
                } else {
                    "subscription reply"
                };
                bail!(
                    "studiolive: mixer did not finish the subscription within {} s ({missing} missing)",
                    STATE_LIMIT.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub(crate) fn facts(&self) -> Facts {
        current_facts(&self.shared)
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, Store> {
        self.shared.store.lock().unwrap()
    }

    pub(crate) fn get(&self, key: &str) -> Option<Value> {
        self.shared
            .store
            .lock()
            .ok()
            .and_then(|store| store.values.get(key).cloned())
    }

    pub(crate) fn queue_frame(&self, code: &str, payload: &[u8]) -> anyhow::Result<()> {
        if self.shared.ended.load(Ordering::Acquire) {
            bail!("studiolive: connection is closed; reconnect first");
        }
        ensure!(
            code.len() == 2 && code.is_ascii(),
            "studiolive: message code must be two ASCII characters"
        );
        let code_bytes: [u8; 2] = code
            .as_bytes()
            .try_into()
            .map_err(|_| anyhow!("studiolive: message code must be two bytes"))?;
        if self.shared.access == Access::ReadOnly && !wire::read_only_allowed(&code_bytes, payload)
        {
            self.shared.traffic.count_refused();
            bail!("studiolive: this connection only reads the mixer");
        }
        let middle = if code == "UM" {
            wire::UM_MIDDLE
        } else {
            wire::OUT_MIDDLE
        };
        let bytes = wire::encode_frame_with_middle(code, payload, middle)?;
        self.shared
            .outbound
            .try_send(bytes)
            .map_err(|_| anyhow!("studiolive: the mixer takes no more changes now"))
    }

    pub(crate) fn writes_held(&self) -> bool {
        self.shared.hold.load(Ordering::Acquire)
    }

    pub(crate) fn write_value_with(
        &self,
        key: &str,
        value: &Value,
        flags: [u8; 2],
    ) -> anyhow::Result<()> {
        if self.shared.hold.load(Ordering::Acquire) {
            bail!("studiolive: writes are held until the mixer is confirmed");
        }
        if self.shared.ended.load(Ordering::Acquire) {
            bail!("studiolive: connection is closed; reconnect first");
        }
        let (code, payload) = match value {
            Value::Number(number) => {
                let number = *number;
                ensure!(number.is_finite(), "studiolive: value is not finite");
                let wire_value = number as f32;
                ensure!(wire_value.is_finite(), "studiolive: value is out of range");
                ("PV", wire::pv_payload(key, wire_value, flags)?)
            }
            Value::Text(text) => ("PS", wire::ps_payload(key, text)?),
            Value::Color(color) => ("PC", wire::pc_payload(key, *color, flags)?),
        };
        let old = {
            let mut store = self.shared.store.lock().unwrap();
            let old = store
                .values
                .get(key)
                .cloned()
                .ok_or_else(|| anyhow!("studiolive: {key} not reported by the mixer"))?;
            store
                .told
                .entry(key.to_string())
                .or_insert_with(|| old.clone());
            if let Some(entries) = store.pending.get_mut(key) {
                for entry in entries.iter_mut() {
                    entry.active = false;
                }
            }
            store
                .pending
                .entry(key.to_string())
                .or_default()
                .push(Pending {
                    value: value.clone(),
                    at: Instant::now(),
                    active: true,
                });
            store.values.insert(key.to_string(), value.clone());
            old
        };
        if let Err(error) = self.queue_frame(code, &payload) {
            let mut store = self.shared.store.lock().unwrap();
            store.values.insert(key.to_string(), old);
            let mut remove = false;
            if let Some(entries) = store.pending.get_mut(key) {
                entries.pop();
                remove = entries.is_empty();
            }
            if remove {
                store.pending.remove(key);
            }
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::Acquire)
    }

    pub(crate) fn end_error(&self) -> Option<String> {
        match self.shared.end_error.lock() {
            Ok(error) => error.clone(),
            Err(_) => None,
        }
    }

    pub(crate) fn silent_for(&self) -> Duration {
        self.shared
            .last_received
            .lock()
            .map_or(Duration::ZERO, |at| at.elapsed())
    }

    pub(crate) async fn close(self) {
        if !self.shared.ended.load(Ordering::Acquire) {
            if let Ok(unsubscribe) = wire::jm_unsubscribe() {
                let _ = self.queue_frame("JM", &unsubscribe);
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        }
        let _ = self.shared.stop.send(true);
        self.read_task.abort();
        self.write_task.abort();
        self.meter_task.abort();
    }
}

async fn writer_task(
    mut stream: OwnedWriteHalf,
    mut out: mpsc::Receiver<Vec<u8>>,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    let mut alive = tokio::time::interval_at(
        tokio::time::Instant::now() + KEEPALIVE_EVERY,
        KEEPALIVE_EVERY,
    );
    alive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut fr_id: u16 = 1;
    loop {
        if *stop.borrow() {
            break;
        }
        let frames = tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
                continue;
            }
            message = out.recv() => {
                let Some(first) = message else { break };
                let mut frames = vec![first];
                while frames.len() < BURST {
                    match out.try_recv() {
                        Ok(frame) => frames.push(frame),
                        Err(_) => break,
                    }
                }
                frames
            }
            _ = alive.tick() => {
                let mut frames = Vec::new();
                if let Ok(frame) = wire::encode_frame("KA", &[]) {
                    frames.push(frame);
                }
                let silent = shared
                    .last_received
                    .lock()
                    .map_or(Duration::ZERO, |at| at.elapsed());
                if silent >= ASK_AFTER_SILENCE {
                    if let Ok(frame) = wire::encode_frame("FR", &wire::fr_alive(fr_id)) {
                        frames.push(frame);
                        fr_id = fr_id.wrapping_add(1);
                    }
                }
                frames
            }
        };
        if frames.is_empty() {
            continue;
        }
        let count = frames.len();
        let mut joined = Vec::new();
        for frame in frames {
            joined.extend_from_slice(&frame);
        }
        match tokio::time::timeout(SEND_LIMIT, stream.write_all(&joined)).await {
            Ok(Ok(())) => {
                for _ in 0..count {
                    shared.traffic.count_sent();
                }
            }
            _ => {
                shared.fail("studiolive: cannot send to the mixer");
                break;
            }
        }
        if count >= BURST {
            tokio::time::sleep(BURST_REST).await;
        }
    }
}

async fn meter_receiver_task(
    socket: tokio::net::UdpSocket,
    mixer_ip: IpAddr,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    let mut buffer = vec![0_u8; 65536];
    loop {
        if *stop.borrow() {
            break;
        }
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            received = socket.recv_from(&mut buffer) => {
                match received {
                    Ok((count, from)) => {
                        if from.ip() != mixer_ip {
                            continue;
                        }
                        if let Some(packet) = meters::parse_datagram(&buffer[..count]) {
                            let facts = current_facts(&shared);
                            shared.meters.receive(packet, &facts);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

async fn reader_task(
    mut stream: OwnedReadHalf,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    let mut buffer = Vec::new();
    let mut chunks = wire::Chunks::default();
    let mut read_buf = [0_u8; 8192];
    let mut expire = tokio::time::interval(EXPIRE_EVERY);
    expire.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if *stop.borrow() {
            break;
        }
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            _ = expire.tick() => {
                let silent = shared
                    .last_received
                    .lock()
                    .map_or(Duration::ZERO, |at| at.elapsed());
                if silent >= LOST_SILENCE {
                    shared.fail("studiolive: no message from the mixer for 6 s");
                    break;
                }
                expire_pending(&shared);
            }
            read = stream.read(&mut read_buf) => {
                match read {
                    Ok(0) => {
                        shared.ended.store(true, Ordering::Release);
                        let _ = shared.stop.send(true);
                        break;
                    }
                    Ok(count) => {
                        if let Ok(mut at) = shared.last_received.lock() {
                            *at = Instant::now();
                        }
                        buffer.extend_from_slice(&read_buf[..count]);
                    }
                    Err(_) => {
                        shared.ended.store(true, Ordering::Release);
                        let _ = shared.stop.send(true);
                        break;
                    }
                }
            }
        }
        let mut protocol_error = None;
        loop {
            match wire::frame_length(&buffer) {
                Err(error) => {
                    protocol_error = Some(error.to_string());
                    break;
                }
                Ok(None) => break,
                Ok(Some(total)) if buffer.len() < total => break,
                Ok(Some(total)) => {
                    let frame = match wire::decode_frame(&buffer[..total]) {
                        Ok(frame) => frame,
                        Err(error) => {
                            protocol_error = Some(error.to_string());
                            break;
                        }
                    };
                    let rest = buffer.split_off(total);
                    buffer = rest;
                    if let Err(error) = handle_frame(&shared, frame, &mut chunks) {
                        protocol_error = Some(error.to_string());
                        break;
                    }
                }
            }
        }
        if let Some(error) = protocol_error {
            shared.fail(error);
            break;
        }
    }
}

fn handle_frame(
    shared: &Shared,
    frame: wire::Frame,
    chunks: &mut wire::Chunks,
) -> anyhow::Result<()> {
    if frame.code == wire::PV {
        if let Some((key, value)) = wire::parse_pv(&frame.payload)
            .ok()
            .filter(|(key, _)| !wire::is_secret(key))
        {
            handle_value(shared, key, Value::Number(f64::from(value)));
        }
    } else if frame.code == wire::PS {
        if let Some((key, value)) = wire::parse_ps(&frame.payload)
            .ok()
            .filter(|(key, _)| !wire::is_secret(key))
        {
            handle_value(shared, key, Value::Text(value));
        }
    } else if frame.code == wire::PC {
        if let Some((key, color)) = wire::parse_pc(&frame.payload)
            .ok()
            .filter(|(key, _)| !wire::is_secret(key))
        {
            handle_value(shared, key, Value::Color(color));
        }
    } else if frame.code == wire::ZB {
        let blob = wire::zb_blob(&frame.payload)?;
        let tree = tree::parse_zlib(blob)?;
        chunks.clear();
        install_state(shared, tree)?;
    } else if frame.code == wire::CK {
        let chunk = wire::parse_ck(&frame.payload)?;
        if let Some(blob) = chunks.push(chunk)? {
            let tree = tree::parse_zlib(&blob)?;
            install_state(shared, tree)?;
        }
    } else if frame.code == wire::MS && frame.payload.starts_with(b"fdrs") {
        let faders = wire::parse_bulk(&frame.payload, b"fdrs", 2)?;
        apply_bulk(shared, "volume", faders, |raw| f64::from(raw) / f64::from(u16::MAX));
    } else if frame.code == wire::MB && frame.payload.starts_with(b"mt64") {
        let mutes = wire::parse_bulk(&frame.payload, b"mt64", 1)?;
        apply_bulk(shared, "mute", mutes, |raw| f64::from(u8::from(raw == 1)));
    } else if frame.code == wire::JM {
        if let Ok(value) = wire::parse_jm(&frame.payload) {
            if value.get("id").and_then(serde_json::Value::as_str) == Some("SubscriptionReply") {
                shared.reply_in.store(true, Ordering::Release);
            }
            if let Ok(mut library) = shared.library.lock() {
                library.receive_jm(&value);
            }
        }
    } else if frame.code == wire::FD {
        if let Ok(chunk) = wire::parse_fd(&frame.payload) {
            if let Ok(mut library) = shared.library.lock() {
                library.receive_fd(chunk);
            }
        }
    }
    Ok(())
}

fn install_state(shared: &Shared, tree: Tree) -> anyhow::Result<()> {
    let counts = strips::counts(&tree);
    let name = match tree.values.get("global/mixer_name") {
        Some(Value::Text(name)) if !name.trim().is_empty() => name.clone(),
        _ => "StudioLive".to_string(),
    };
    let facts = models::session_facts(&name, counts);
    let changed = {
        let mut store = shared.store.lock().unwrap();
        let ready = shared.ready.load(Ordering::Acquire);
        let old = std::mem::take(&mut store.values);
        let new_values = tree.values;
        let changed: Vec<String> = if ready {
            new_values
                .iter()
                .filter(|(key, value)| old.get(*key) != Some(*value))
                .map(|(key, _)| key.to_string())
                .collect()
        } else {
            Vec::new()
        };
        store.values = new_values;
        store.told = store.values.clone();
        store.pending.clear();
        changed
    };
    if let Ok(mut current) = shared.facts.lock() {
        *current = facts;
    }
    if let Ok(mut library) = shared.library.lock() {
        library.receive_state();
    }
    shared.state_in.store(true, Ordering::Release);
    if shared.ready.load(Ordering::Acquire) && !changed.is_empty() {
        let facts = current_facts(shared);
        let store = shared.store.lock().unwrap();
        let mut found = Vec::new();
        for key in &changed {
            found.extend(params::updates_for_key(key, &facts, &store.values));
        }
        drop(store);
        publish(&shared.updates, found);
    }
    Ok(())
}

/// Families of strips by their number in a bulk message.
const BULK_ROOTS: [Option<&str>; 9] = [
    Some("line"), Some("return"), Some("fxreturn"), None, Some("aux"),
    Some("fxbus"), Some("sub"), Some("main"), Some("mono"),
];

fn apply_bulk(shared: &Shared, field: &str, parts: Vec<(u8, Vec<u16>)>, value: impl Fn(u16) -> f64) {
    for (family, values) in parts {
        let Some(root) = BULK_ROOTS.get(usize::from(family)).copied().flatten() else {
            continue;
        };
        for (number, raw) in (1..).zip(values) {
            let key = format!("{root}/ch{number}/{field}");
            let known = shared.store.lock().unwrap().values.contains_key(&key);
            if known {
                handle_value(shared, key, Value::Number(value(raw)));
            }
        }
    }
}

fn handle_value(shared: &Shared, key: String, value: Value) {
    let announce = {
        let mut store = shared.store.lock().unwrap();
        let mut list = store.pending.remove(&key);
        let mut announce = false;
        if let Some(entries) = list.as_mut() {
            if let Some(position) = entries
                .iter()
                .rposition(|entry| entry.active && entry.value.same_as(&value))
            {
                entries.remove(position);
                store.values.insert(key.clone(), value.clone());
                store.told.insert(key.clone(), value.clone());
            } else if let Some(position) = entries
                .iter()
                .rposition(|entry| entry.value.same_as(&value))
            {
                entries.remove(position);
            } else {
                let previous = store.values.insert(key.clone(), value.clone());
                store.told.insert(key.clone(), value.clone());
                announce = previous != Some(value);
                entries.clear();
            }
        } else {
            let previous = store.values.insert(key.clone(), value.clone());
            store.told.insert(key.clone(), value.clone());
            announce = previous != Some(value);
        }
        if let Some(entries) = list.filter(|entries| !entries.is_empty()) {
            store.pending.insert(key.clone(), entries);
        }
        announce
    };
    if announce && shared.ready.load(Ordering::Acquire) {
        announce_key(shared, &key);
    }
}

fn expire_pending(shared: &Shared) {
    let mut restored = Vec::new();
    {
        let mut store = shared.store.lock().unwrap();
        let pending = std::mem::take(&mut store.pending);
        let now = Instant::now();
        let mut keep = HashMap::new();
        for (key, entries) in pending {
            let mut active_expired = None;
            let mut remaining = Vec::new();
            for entry in entries {
                if now.duration_since(entry.at) >= PENDING_LIMIT {
                    if entry.active {
                        active_expired = Some(entry.value);
                    }
                } else {
                    remaining.push(entry);
                }
            }
            if let Some(value) = active_expired {
                if let Some(told) = store
                    .told
                    .get(&key)
                    .cloned()
                    .filter(|told| !value.same_as(told))
                {
                    store.values.insert(key.clone(), told);
                    restored.push(key.clone());
                }
            }
            if !remaining.is_empty() {
                keep.insert(key, remaining);
            }
        }
        store.pending = keep;
    }
    if shared.ready.load(Ordering::Acquire) {
        for key in &restored {
            announce_key(shared, key);
        }
    }
}

fn announce_key(shared: &Shared, key: &str) {
    let facts = current_facts(shared);
    let found = {
        let store = shared.store.lock().unwrap();
        params::updates_for_key(key, &facts, &store.values)
    };
    publish(&shared.updates, found);
}

fn publish(
    updates: &broadcast::Sender<ParamUpdate>,
    found: Vec<(StripId, &'static str, ParamValue)>,
) {
    let now = Instant::now();
    for (strip, param, value) in found {
        let _ = updates.send(ParamUpdate {
            received_at: now,
            strip,
            param: param.to_string(),
            value,
        });
    }
}

fn normalize_addr(addr: &str) -> anyhow::Result<String> {
    let text = addr.trim();
    if text.is_empty() {
        bail!("studiolive: empty mixer address");
    }
    if text.parse::<SocketAddr>().is_ok() {
        return Ok(text.to_string());
    }
    if let Some((host, port)) = text.rsplit_once(':') {
        if !host.is_empty() && !host.contains(':') && port.parse::<u16>().is_ok() {
            return Ok(text.to_string());
        }
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, PORT).to_string());
    }
    Ok(format!("{text}:{PORT}"))
}

fn identity_from_tree(tree: &Tree) -> anyhow::Result<MixerIdentity> {
    let name = match tree.values.get("global/mixer_name") {
        Some(Value::Text(name)) if !name.trim().is_empty() => name.clone(),
        _ => bail!("studiolive: no mixer name in the state"),
    };
    let counts = strips::counts(tree);
    let facts = models::session_facts(&name, counts);
    let firmware = match tree.values.get("global/mixer_version") {
        Some(Value::Text(version)) => version.clone(),
        _ => String::new(),
    };
    Ok(MixerIdentity {
        model: facts.name,
        firmware,
    })
}

async fn probe_identity(addr: &str, budget: Duration) -> anyhow::Result<MixerIdentity> {
    let authority = normalize_addr(addr)?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut stream = match tokio::time::timeout_at(deadline, TcpStream::connect(&authority)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => bail!("studiolive: cannot connect to {authority}: {error}"),
        Err(_) => bail!("studiolive: no answer from {authority}"),
    };
    let subscribe = wire::encode_frame("JM", &wire::jm_subscribe()?)?;
    match tokio::time::timeout_at(deadline, stream.write_all(&subscribe)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => bail!("studiolive: cannot send to {authority}: {error}"),
        Err(_) => bail!("studiolive: no answer from {authority}"),
    }
    let mut buffer = Vec::new();
    let mut chunks = wire::Chunks::default();
    let mut read_buf = [0_u8; 8192];
    loop {
        loop {
            let total = match wire::frame_length(&buffer)? {
                Some(total) if buffer.len() >= total => total,
                _ => break,
            };
            let frame = wire::decode_frame(&buffer[..total])?;
            let rest = buffer.split_off(total);
            buffer = rest;
            let tree = if frame.code == wire::ZB {
                Some(tree::parse_zlib(wire::zb_blob(&frame.payload)?)?)
            } else if frame.code == wire::CK {
                let chunk = wire::parse_ck(&frame.payload)?;
                chunks
                    .push(chunk)?
                    .map(|blob| tree::parse_zlib(&blob))
                    .transpose()?
            } else {
                None
            };
            if let Some(tree) = tree {
                let identity = identity_from_tree(&tree)?;
                if let Ok(unsubscribe) = wire::jm_unsubscribe() {
                    if let Ok(frame) = wire::encode_frame("JM", &unsubscribe) {
                        let _ = tokio::time::timeout_at(deadline, stream.write_all(&frame)).await;
                    }
                }
                return Ok(identity);
            }
        }
        let read = tokio::time::timeout_at(deadline, stream.read(&mut read_buf)).await;
        match read {
            Ok(Ok(0)) | Err(_) => bail!("studiolive: no identity from {authority}"),
            Ok(Err(error)) => bail!("studiolive: connection to {authority} failed: {error}"),
            Ok(Ok(count)) => {
                buffer.extend_from_slice(&read_buf[..count]);
                ensure!(
                    buffer.len() <= wire::MAX_FRAME_BYTES + 16,
                    "studiolive: reply from {authority} is too large"
                );
            }
        }
    }
}

async fn bind_discovery() -> anyhow::Result<tokio::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    let address = SocketAddr::new(
        IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
        wire::DISCOVERY_PORT,
    );
    let address: socket2::SockAddr = address.into();
    socket.bind(&address)?;
    let std_socket: std::net::UdpSocket = socket.into();
    Ok(tokio::net::UdpSocket::from_std(std_socket)?)
}

struct Announcement {
    serial: String,
    device: DiscoveredDevice,
}

fn parse_announcement(data: &[u8], from: SocketAddr) -> Option<Announcement> {
    if data.len() <= 32 || !data.starts_with(&wire::MAGIC) || data[6] != b'D' || data[7] != b'A' {
        return None;
    }
    let announced = u16::from_le_bytes([data[4], data[5]]);
    let port = if announced == 0 { PORT } else { announced };
    let mut parts = data[32..].split(|byte| *byte == 0);
    let model = std::str::from_utf8(parts.next()?).ok()?.trim();
    let _kind = parts.next()?;
    let serial = std::str::from_utf8(parts.next()?).ok()?.trim();
    if model.is_empty() || serial.is_empty() {
        return None;
    }
    if !model.to_ascii_lowercase().starts_with("studiolive") {
        return None;
    }
    let model = models::identify(model)
        .map(|found| found.name.to_string())
        .unwrap_or_else(|| model.to_string());
    let addr = SocketAddr::new(from.ip(), port);
    Some(Announcement {
        serial: serial.to_string(),
        device: DiscoveredDevice {
            driver: "studiolive",
            addr,
            model,
            raw: serial.to_string(),
        },
    })
}

impl StudioLiveDriver {
    pub(crate) async fn connect_access(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        let previous = { self.link.write().unwrap().take() };
        if let Some(previous) = previous {
            previous.close().await;
        }
        let live = Live::open(addr, access, self.hold.clone(), self.updates.clone()).await?;
        let traffic = live.shared.traffic.clone();
        let mut link = self.link.write().unwrap();
        self.hold.store(false, Ordering::Release);
        *link = Some(live);
        Ok(traffic)
    }

    pub async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<Traffic>> {
        self.connect_access(addr, Access::ReadOnly).await
    }

    pub(crate) async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let live = { self.link.write().unwrap().take() };
        if let Some(live) = live {
            live.close().await;
        }
        Ok(())
    }

    pub fn session_identity(&self) -> Option<MixerIdentity> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        let facts = live.facts();
        Some(MixerIdentity {
            model: facts.name,
            firmware: live.info.firmware.clone(),
        })
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let (addr, ended, identity) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("studiolive: not connected"))?;
            let facts = live.facts();
            (
                live.addr.clone(),
                live.ended(),
                MixerIdentity {
                    model: facts.name,
                    firmware: live.info.firmware.clone(),
                },
            )
        };
        if !ended {
            return Ok(identity);
        }
        probe_identity(&addr, IDENTITY_WAIT).await
    }

    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        if live.ended() {
            if let Some(error) = live.end_error() {
                bail!("{error}");
            }
            bail!("studiolive: connection is closed");
        }
        let silent = live.silent_for();
        if silent >= HEALTH_SILENCE {
            bail!(
                "studiolive: no message from the mixer for {:.1} s",
                silent.as_secs_f32()
            );
        }
        Ok(())
    }

    pub async fn identify(ip: IpAddr, budget: Duration) -> Option<DiscoveredDevice> {
        let addr = SocketAddr::new(ip, PORT);
        let identity = probe_identity(&addr.to_string(), budget).await.ok()?;
        Some(DiscoveredDevice {
            driver: "studiolive",
            addr,
            model: identity.model,
            raw: identity.firmware,
        })
    }

    pub async fn discover(budget: Duration) -> Vec<DiscoveredDevice> {
        let socket = match bind_discovery().await {
            Ok(socket) => socket,
            Err(_) => return Vec::new(),
        };
        let deadline = tokio::time::Instant::now() + budget;
        let mut found: HashMap<String, DiscoveredDevice> = HashMap::new();
        let mut buffer = [0_u8; 2048];
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break;
            }
            match tokio::time::timeout(left, socket.recv_from(&mut buffer)).await {
                Ok(Ok((count, from))) => {
                    if let Some(found_device) = parse_announcement(&buffer[..count], from) {
                        let Announcement { serial, device } = found_device;
                        found.entry(serial).or_insert(device);
                    }
                }
                Ok(Err(_)) | Err(_) => break,
            }
        }
        let mut out: Vec<DiscoveredDevice> = found.into_values().collect();
        out.sort_by_key(|device| device.addr);
        out
    }

    pub fn discovered_name(device: &DiscoveredDevice) -> String {
        models::display_name(&device.model)
    }

    pub fn connection_ended(&self) -> bool {
        let guard = self.link.read().unwrap();
        guard.as_ref().is_some_and(Live::ended)
    }

    pub fn silent_for(&self) -> Duration {
        let guard = self.link.read().unwrap();
        guard.as_ref().map_or(Duration::ZERO, Live::silent_for)
    }

    pub fn hold_writes(&self, hold: bool) {
        self.hold.store(hold, Ordering::Release);
    }
}
