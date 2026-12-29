//! WebSocket link, state store, keep-alive, end detection and identification.
use crate::library::{self, Library};
use crate::meters::{Levels, Meters};
use crate::models::{self, ModelFacts};
use crate::params;
use crate::strips;
use crate::wire::{self, Line, Value};
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail, Context};
use futures::{SinkExt, StreamExt};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate, ParamValue, StripId};
use openfader_transport::discovery::DiscoveredDevice;
use openfader_transport::read_only::{Access, Traffic};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{connect_async_with_config, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Listen port of the Ui control page.
pub const PORT: u16 = 80;
const WS_TIMEOUT: Duration = Duration::from_secs(4);
/// Most bytes read of the answer that holds the session.
const HANDSHAKE_LIMIT: u64 = 4096;
const STATE_QUIET: Duration = Duration::from_millis(200);
const STATE_LIMIT: Duration = Duration::from_secs(8);
/// The mixer sends levels all the time, so this much silence means trouble.
const HEALTH_SILENCE: Duration = Duration::from_secs(5);
/// Changes that wait for the network. More are refused, so that a stalled
/// connection never delivers old fader moves later.
const WAITING_CHANGES: usize = 1024;
const SEND_LIMIT: Duration = Duration::from_secs(3);
const ALIVE_EVERY: Duration = Duration::from_secs(1);
const IDENTITY_WAIT: Duration = Duration::from_secs(2);

enum Outbound {
    Command(String),
    Raw(String),
}

#[derive(Default)]
pub(crate) struct Stats {
    binary_ignored: AtomicU64,
    parse_errors: AtomicU64,
    keys_dropped: AtomicU64,
}

pub(crate) struct Live {
    pub(crate) facts: &'static ModelFacts,
    pub(crate) info: MixerInfo,
    pub(crate) addr: String,
    store: Arc<Mutex<HashMap<String, Value>>>,
    last_received: Arc<Mutex<Instant>>,
    ended: Arc<AtomicBool>,
    writer: Arc<Mutex<Option<mpsc::Sender<Outbound>>>>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
    stop: watch::Sender<bool>,
    traffic: Arc<Traffic>,
    access: Access,
    hold: Arc<AtomicBool>,
    state_changed: Arc<Mutex<Option<Instant>>>,
    ready: Arc<AtomicBool>,
    pub(crate) library: Arc<Mutex<Library>>,
    pub(crate) meters: Arc<Meters>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.read_task.abort();
        self.write_task.abort();
    }
}

impl Live {
    pub(crate) async fn open(
        addr: &str,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
    ) -> anyhow::Result<Self> {
        let authority = normalize_authority(addr)?;
        let ws = open_ws_authority(&authority).await?;
        let (sink, stream) = ws.split();
        let now = Instant::now();
        let store = Arc::new(Mutex::new(HashMap::new()));
        let last_received = Arc::new(Mutex::new(now));
        let state_changed = Arc::new(Mutex::new(None));
        let meters = Arc::new(Meters::new());
        let library = Arc::new(Mutex::new(Library::default()));
        let ended = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::channel(WAITING_CHANGES);
        let writer = Arc::new(Mutex::new(Some(out_tx)));
        let (stop_tx, stop_rx) = watch::channel(false);
        let traffic = Arc::new(Traffic::default());
        let stats = Arc::new(Stats::default());

        let write_task = tokio::spawn(writer_task(
            sink,
            out_rx,
            stop_rx,
            ended.clone(),
            writer.clone(),
            access,
            traffic.clone(),
        ));
        let read_task = tokio::spawn(reader_task(
            stream,
            store.clone(),
            last_received.clone(),
            state_changed.clone(),
            ended.clone(),
            writer.clone(),
            updates,
            ready.clone(),
            library.clone(),
            meters.clone(),
            stats.clone(),
            stop_tx.clone(),
        ));

        let mut live = Live {
            facts: models::offline(),
            info: MixerInfo {
                name: models::display_name(models::offline().name),
                model: models::offline().name.to_string(),
                firmware: String::new(),
                addr: authority.clone(),
            },
            addr: authority,
            store,
            last_received,
            ended,
            writer,
            read_task,
            write_task,
            stop: stop_tx,
            traffic,
            access,
            hold,
            state_changed,
            ready,
            library,
            meters,
        };
        let facts = live.wait_ready().await?;
        let firmware = live.text("firmware").unwrap_or_default();
        live.ready.store(true, Ordering::Release);
        let request = library::request(&live.state());
        if let Some(request) = request {
            live.send_command(&request)?;
        }
        live.facts = facts;
        live.info = MixerInfo {
            name: models::display_name(facts.name),
            model: facts.name.to_string(),
            firmware,
            addr: live.addr.clone(),
        };
        Ok(live)
    }

    async fn wait_ready(&self) -> anyhow::Result<&'static ModelFacts> {
        let deadline = Instant::now() + STATE_LIMIT;
        loop {
            if self.ended.load(Ordering::Acquire) {
                bail!("soundcraft-ui: connection closed before the mixer state arrived");
            }
            let model = self.text("model");
            if let Some(model) = model.as_deref() {
                if model.trim().is_empty() {
                    bail!("{}", openfader_core::unsupported_model(models::FAMILY, ""));
                }
                let Some(facts) = models::facts(model) else {
                    bail!(
                        "{}",
                        openfader_core::unsupported_model(models::FAMILY, model)
                    );
                };
                let (missing, last_state) = {
                    let store = self.store.lock().unwrap();
                    (
                        missing_mixes(&store, facts),
                        *self.state_changed.lock().unwrap(),
                    )
                };
                let quiet = last_state.is_some_and(|at| at.elapsed() >= STATE_QUIET);
                if missing.is_empty() && quiet {
                    return Ok(facts);
                }
                if Instant::now() >= deadline {
                    if missing.is_empty() {
                        bail!(
                            "soundcraft-ui: initial state incomplete after {} s: state did not settle",
                            STATE_LIMIT.as_secs()
                        );
                    }
                    let shown: Vec<&str> = missing.iter().take(8).map(String::as_str).collect();
                    let more = missing.len().saturating_sub(shown.len());
                    let suffix = if more > 0 {
                        format!(" (and {more} more)")
                    } else {
                        String::new()
                    };
                    bail!(
                        "soundcraft-ui: initial state incomplete after {} s: missing {}{suffix}",
                        STATE_LIMIT.as_secs(),
                        shown.join(", ")
                    );
                }
            } else if Instant::now() >= deadline {
                bail!(
                    "soundcraft-ui: initial state incomplete after {} s: model not reported",
                    STATE_LIMIT.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<Value> {
        self.store.lock().unwrap().get(key).cloned()
    }

    /// The whole state. Held only for a read.
    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, HashMap<String, Value>> {
        self.store.lock().unwrap()
    }

    pub(crate) fn text(&self, key: &str) -> Option<String> {
        match self.get(key) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn write_value(&self, key: &str, value: &Value) -> anyhow::Result<()> {
        if self.hold.load(Ordering::Acquire) {
            bail!("soundcraft-ui: writes are held until the mixer is confirmed");
        }
        if self.ended.load(Ordering::Acquire) {
            bail!("soundcraft-ui: connection is closed; reconnect first");
        }
        if !self.store.lock().unwrap().contains_key(key) {
            bail!("soundcraft-ui: {key} not reported by the mixer");
        }
        let command = wire::set_command(key, value);
        self.send_command(&command)?;
        self.store
            .lock()
            .unwrap()
            .insert(key.to_string(), value.clone());
        Ok(())
    }

    /// A trigger key stays at 1 on the mixer; write 0 back after the echo.
    pub(crate) fn pulse_reset(&self, key: &str) {
        let sender = self.writer.lock().unwrap().as_ref().cloned();
        let Some(sender) = sender else {
            return;
        };
        let store = self.store.clone();
        let hold = self.hold.clone();
        let key = key.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if hold.load(Ordering::Acquire) {
                return;
            }
            let still_one = matches!(
                store.lock().unwrap().get(&key),
                Some(Value::Number(number)) if *number == 1.0
            );
            if !still_one {
                return;
            }
            let command = wire::set_command(&key, &Value::Number(0.0));
            if sender.try_send(Outbound::Command(command)).is_ok() {
                store.lock().unwrap().insert(key, Value::Number(0.0));
            }
        });
    }

    pub(crate) fn send_command(&self, command: &str) -> anyhow::Result<()> {
        if self.ended.load(Ordering::Acquire) {
            bail!("soundcraft-ui: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly && !wire::read_only_allowed(command) {
            self.traffic.count_refused();
            bail!("soundcraft-ui: this connection only reads the mixer");
        }
        let sender = self.writer.lock().unwrap().as_ref().cloned();
        let Some(sender) = sender else {
            bail!("soundcraft-ui: connection is closed; reconnect first");
        };
        sender
            .try_send(Outbound::Command(command.to_string()))
            .map_err(|_| anyhow!("soundcraft-ui: the mixer takes no more changes now"))
    }

    pub(crate) fn writes_held(&self) -> bool {
        self.hold.load(Ordering::Acquire)
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn silent_for(&self) -> Duration {
        self.last_received.lock().unwrap().elapsed()
    }
}

type Sink = futures::stream::SplitSink<Ws, Message>;

async fn send(sink: &mut Sink, text: String) -> bool {
    matches!(
        tokio::time::timeout(SEND_LIMIT, sink.send(Message::text(text))).await,
        Ok(Ok(()))
    )
}

async fn writer_task(
    mut sink: Sink,
    mut out: mpsc::Receiver<Outbound>,
    mut stop: watch::Receiver<bool>,
    ended: Arc<AtomicBool>,
    writer: Arc<Mutex<Option<mpsc::Sender<Outbound>>>>,
    access: Access,
    traffic: Arc<Traffic>,
) {
    let mut alive =
        tokio::time::interval_at(tokio::time::Instant::now() + ALIVE_EVERY, ALIVE_EVERY);
    loop {
        tokio::select! {
            _ = alive.tick() => {
                if !send(&mut sink, wire::app_message(wire::ALIVE)).await {
                    break;
                }
                traffic.count_sent();
            }
            message = out.recv() => {
                let Some(message) = message else { break };
                let text = match message {
                    Outbound::Command(command) => {
                        if access == Access::ReadOnly && !wire::read_only_allowed(&command) {
                            traffic.count_refused();
                            continue;
                        }
                        wire::app_message(&command)
                    }
                    Outbound::Raw(text) => text,
                };
                if !send(&mut sink, text).await {
                    break;
                }
                traffic.count_sent();
            }
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
        }
    }
    ended.store(true, Ordering::Release);
    *writer.lock().unwrap() = None;
    let _ = tokio::time::timeout(SEND_LIMIT, sink.close()).await;
}

#[allow(clippy::too_many_arguments)]
async fn reader_task(
    mut stream: futures::stream::SplitStream<Ws>,
    store: Arc<Mutex<HashMap<String, Value>>>,
    last_received: Arc<Mutex<Instant>>,
    state_changed: Arc<Mutex<Option<Instant>>>,
    ended: Arc<AtomicBool>,
    writer: Arc<Mutex<Option<mpsc::Sender<Outbound>>>>,
    updates: broadcast::Sender<ParamUpdate>,
    ready: Arc<AtomicBool>,
    library: Arc<Mutex<Library>>,
    meters: Arc<Meters>,
    stats: Arc<Stats>,
    stop: watch::Sender<bool>,
) {
    while let Some(next) = stream.next().await {
        match next {
            Ok(Message::Text(text)) => {
                *last_received.lock().unwrap() = Instant::now();
                let text = text.as_str();
                if text.len() > wire::MAX_MESSAGE_BYTES {
                    stats.parse_errors.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if text.starts_with("2::") {
                    let sender = writer.lock().unwrap().as_ref().cloned();
                    if let Some(sender) = sender {
                        let _ = sender.try_send(Outbound::Raw(text.to_string()));
                    }
                    continue;
                }
                if text.starts_with("1::") || text.starts_with("0::") {
                    continue;
                }
                let payload = wire::strip_prefix(text);
                for raw in payload.split('\n') {
                    let line = raw.strip_suffix('\r').unwrap_or(raw);
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(payload) = line.strip_prefix("VU2^") {
                        match Levels::parse(payload) {
                            Some(levels) => meters.receive(levels, known_facts(&store)),
                            None => {
                                stats.parse_errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        continue;
                    }
                    if let Some(payload) = line.strip_prefix("VUA^") {
                        if !meters.receive_vua(payload) {
                            stats.parse_errors.fetch_add(1, Ordering::Relaxed);
                        }
                        continue;
                    }
                    if let Some(payload) = line.strip_prefix("RTA^") {
                        if !meters.receive_rta(payload) {
                            stats.parse_errors.fetch_add(1, Ordering::Relaxed);
                        }
                        continue;
                    }
                    let read_again = library.lock().unwrap().receive(line);
                    match wire::parse_line(line) {
                        Line::State { key, value } => {
                            if key == "var.rta" {
                                meters.clear_rta();
                            }
                            let news = ready.load(Ordering::Acquire).then_some(&updates);
                            handle_state(&store, &state_changed, news, &stats, key, value);
                        }
                        Line::Other => {}
                        Line::Invalid => {
                            stats.parse_errors.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if read_again && ready.load(Ordering::Acquire) {
                        let request = library::request(&store.lock().unwrap());
                        let sender = writer.lock().unwrap().as_ref().cloned();
                        if let (Some(request), Some(sender)) = (request, sender) {
                            let _ = sender.try_send(Outbound::Command(request));
                        }
                    }
                }
            }
            Ok(Message::Binary(_)) => {
                *last_received.lock().unwrap() = Instant::now();
                stats.binary_ignored.fetch_add(1, Ordering::Relaxed);
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {
                *last_received.lock().unwrap() = Instant::now();
            }
        }
    }
    ended.store(true, Ordering::Release);
    let _ = stop.send(true);
}

type Update = (StripId, String, ParamValue);

fn publish(updates: &broadcast::Sender<ParamUpdate>, found: Vec<Update>) {
    for (strip, param, value) in found {
        let _ = updates.send(ParamUpdate {
            received_at: Instant::now(),
            strip,
            param,
            value,
        });
    }
}

fn known_facts(store: &Mutex<HashMap<String, Value>>) -> Option<&'static ModelFacts> {
    match store.lock().unwrap().get("model") {
        Some(Value::Text(model)) => models::facts(model),
        _ => None,
    }
}

/// Everything that a change of this key means for the app.
fn updates_for_key(
    key: &str,
    facts: &ModelFacts,
    state: &HashMap<String, Value>,
) -> anyhow::Result<Vec<Update>> {
    let mut found = crate::effects::updates_for_key(key, facts, state);
    found.extend(crate::groups::updates_for_key(key, facts, state));
    for (strip, param, value) in params::updates_for_key(key, facts, state)? {
        found.push((strip, param.to_string(), value));
    }
    let solo = state.get(key);
    let solo = solo.and_then(|value| crate::solo::update_for_key(key, value, facts));
    found.extend(solo.map(|(strip, value)| (strip, "solo".to_string(), value)));
    Ok(found)
}

fn handle_state(
    store: &Arc<Mutex<HashMap<String, Value>>>,
    state_changed: &Arc<Mutex<Option<Instant>>>,
    updates: Option<&broadcast::Sender<ParamUpdate>>,
    stats: &Stats,
    key: String,
    value: Value,
) {
    let found = {
        let mut map = store.lock().unwrap();
        if !map.contains_key(&key) && map.len() >= wire::MAX_STORE_KEYS {
            stats.keys_dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        map.insert(key.clone(), value);
        // The first state is read as a whole once it is complete.
        match (map.get("model"), updates) {
            (Some(Value::Text(model)), Some(_)) => {
                models::facts(model).map(|facts| updates_for_key(&key, facts, &map))
            }
            _ => None,
        }
    };
    *state_changed.lock().unwrap() = Some(Instant::now());
    let (Some(found), Some(updates)) = (found, updates) else {
        return;
    };
    match found {
        Ok(found) => publish(updates, found),
        Err(_) => {
            stats.parse_errors.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn missing_mixes(store: &HashMap<String, Value>, facts: &ModelFacts) -> Vec<String> {
    let mut missing = Vec::new();
    for family in strips::ALL_FAMILIES {
        for index in 0..family.count(facts) {
            let Some(strip) = strips::strip_of(family, index, facts) else {
                continue;
            };
            let Some(key) = strips::key(strip, "mix", facts) else {
                continue;
            };
            let present = matches!(store.get(&key), Some(Value::Number(n)) if n.is_finite());
            if !present {
                missing.push(key);
            }
        }
    }
    missing
}

fn normalize_authority(addr: &str) -> anyhow::Result<String> {
    let mut text = addr.trim();
    if let Some(rest) = text.strip_prefix("ws://") {
        text = rest;
    } else if let Some(rest) = text.strip_prefix("http://") {
        text = rest;
    }
    let text = text.trim_end_matches('/');
    if text.is_empty() {
        bail!("soundcraft-ui: empty mixer address");
    }
    if text.parse::<SocketAddr>().is_ok() {
        return Ok(text.to_string());
    }
    if let Some((host, port)) = text.rsplit_once(':') {
        if port.parse::<u16>().is_ok() && !host.is_empty() && !host.contains(':') {
            return Ok(text.to_string());
        }
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, PORT).to_string());
    }
    Ok(format!("{text}:{PORT}"))
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(wire::MAX_MESSAGE_BYTES))
        .max_frame_size(Some(wire::MAX_MESSAGE_BYTES))
}

async fn connect_url(url: &str) -> Result<Ws, WsError> {
    let (ws, _) = connect_async_with_config(url, Some(ws_config()), true).await?;
    Ok(ws)
}

/// Older handshakes give out a session first, `<session>:<n>:<n>:websocket`.
/// It can be used once.
async fn fetch_session(authority: &str) -> anyhow::Result<String> {
    let mut stream = TcpStream::connect(authority).await?;
    let request = format!("GET /socket.io/1/ HTTP/1.0\r\nHost: {authority}\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut reply = String::new();
    stream
        .take(HANDSHAKE_LIMIT)
        .read_to_string(&mut reply)
        .await?;
    reply
        .lines()
        .filter(|line| line.contains("websocket"))
        .find_map(|line| line.trim().split_once(':'))
        .map(|(session, _)| session.to_string())
        .filter(|session| {
            (1..=64).contains(&session.len()) && session.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .ok_or_else(|| anyhow!("soundcraft-ui: no session in the answer"))
}

async fn open_ws_authority(authority: &str) -> anyhow::Result<Ws> {
    let first = format!("ws://{authority}/");
    let result = tokio::time::timeout(WS_TIMEOUT, connect_url(&first))
        .await
        .map_err(|_| anyhow!("soundcraft-ui: connection to {authority} timed out"))?;
    match result {
        Ok(ws) => Ok(ws),
        Err(WsError::Http(_)) => {
            let session = tokio::time::timeout(WS_TIMEOUT, fetch_session(authority)).await;
            if let Ok(Ok(session)) = session {
                let second = format!("ws://{authority}/socket.io/1/websocket/{session}");
                if let Ok(Ok(ws)) = tokio::time::timeout(WS_TIMEOUT, connect_url(&second)).await {
                    return Ok(ws);
                }
            }
            let last = format!("ws://{authority}/socket.io/1/websocket");
            let result = tokio::time::timeout(WS_TIMEOUT, connect_url(&last))
                .await
                .map_err(|_| anyhow!("soundcraft-ui: connection to {authority} timed out"))?;
            result.map_err(|error| anyhow!("soundcraft-ui: WebSocket connection failed: {error}"))
        }
        Err(error) => Err(anyhow!(
            "soundcraft-ui: WebSocket connection failed: {error}"
        )),
    }
}

async fn probe_identity(
    addr: &str,
    budget: Duration,
    want_firmware: bool,
) -> anyhow::Result<MixerIdentity> {
    let authority = normalize_authority(addr)?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut ws = match tokio::time::timeout_at(deadline, open_ws_authority(&authority)).await {
        Ok(result) => result?,
        Err(_) => bail!("soundcraft-ui: no answer from {authority}"),
    };
    let mut model: Option<String> = None;
    let mut firmware: Option<String> = None;
    loop {
        let next = tokio::time::timeout_at(deadline, ws.next()).await;
        let message = match next {
            Ok(Some(Ok(message))) => message,
            Ok(Some(Err(_))) | Ok(None) => break,
            Err(_) => break,
        };
        let Message::Text(text) = message else {
            continue;
        };
        if text.starts_with("2::") || text.starts_with("1::") || text.starts_with("0::") {
            continue;
        }
        let payload = wire::strip_prefix(text.as_str());
        for raw in payload.split('\n') {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let Line::State { key, value } = wire::parse_line(line) else {
                continue;
            };
            let Value::Text(value) = value else {
                continue;
            };
            match key.as_str() {
                "model" => model = Some(value),
                "firmware" => firmware = Some(value),
                _ => {}
            }
        }
        if model.is_some() && (!want_firmware || firmware.is_some()) {
            break;
        }
    }
    let model = model.ok_or_else(|| anyhow!("soundcraft-ui: no model reported by {authority}"))?;
    Ok(MixerIdentity {
        model,
        firmware: firmware.unwrap_or_default(),
    })
}

impl SoundcraftUiDriver {
    pub(crate) async fn connect_access(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        *self.link.write().unwrap() = None;
        *self.spectrum.lock().unwrap() = None;
        let live = Live::open(addr, access, self.hold.clone(), self.updates.clone())
            .await
            .with_context(|| format!("soundcraft-ui: cannot open {addr}"))?;
        let traffic = live.traffic.clone();
        let mut link = self.link.write().unwrap();
        // What was held back belonged to the connection before.
        self.hold.store(false, Ordering::Release);
        *link = Some(live);
        Ok(traffic)
    }

    /// The mixer does not send our own changes back. This tells the app what
    /// else changed with them.
    pub(crate) fn announce(&self, live: &Live, key: &str, written: Option<(StripId, &str)>) {
        let found = updates_for_key(key, live.facts, &live.state());
        if let Ok(mut found) = found {
            found.retain(|(strip, param, _)| Some((*strip, param.as_str())) != written);
            publish(&self.updates, found);
        }
    }

    pub async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<Traffic>> {
        self.connect_access(addr, Access::ReadOnly).await
    }

    pub async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        *self.link.write().unwrap() = None;
        *self.spectrum.lock().unwrap() = None;
        Ok(())
    }

    pub fn session_identity(&self) -> Option<MixerIdentity> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let model = live.text("model")?;
        if model.is_empty() {
            return None;
        }
        Some(MixerIdentity {
            model,
            firmware: live.text("firmware").unwrap_or_default(),
        })
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let addr = {
            let guard = self.link.read().unwrap();
            guard
                .as_ref()
                .map(|live| live.addr.clone())
                .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?
        };
        probe_identity(&addr, IDENTITY_WAIT, true).await
    }

    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        if live.ended() {
            bail!("soundcraft-ui: connection is closed");
        }
        let silent = live.silent_for();
        if silent >= HEALTH_SILENCE {
            bail!(
                "soundcraft-ui: no message from the mixer for {:.1} s",
                silent.as_secs_f32()
            );
        }
        Ok(())
    }

    pub async fn identify(ip: IpAddr, budget: Duration) -> Option<DiscoveredDevice> {
        let addr = SocketAddr::new(ip, PORT);
        let identity = probe_identity(&addr.to_string(), budget, false)
            .await
            .ok()?;
        Some(DiscoveredDevice {
            driver: "soundcraft-ui",
            addr,
            model: identity.model,
            raw: identity.firmware,
        })
    }

    pub async fn discover(_budget: Duration) -> Vec<DiscoveredDevice> {
        Vec::new()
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
