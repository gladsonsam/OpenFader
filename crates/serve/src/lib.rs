//! openfader-serve: thin adapter over [`openfader_engine::Engine`].
//!
//! Serves the static `ui/` directory over HTTP plus a WebSocket JSON mixer
//! API on one port. Every socket owns one engine client: inbound text lines
//! decode to [`Cmd`](openfader_engine::Cmd), live
//! [`Event`](openfader_engine::Event)s encode back to text (or to WS BINARY
//! frames for meter fan-out when the client opted in via `hello`). No mixer
//! state lives here, sessions, the driver bank, the poller, shows, pins
//! and the roster all live in the engine. The wire protocol is specified in
//! the private engine protocol notes.
//!
//! Realtime duties of this adapter (MR1):
//! - `TCP_NODELAY` on every accepted socket (`configure_accepted`, wired
//!   into the accept loop below); no permessage-deflate anywhere, the
//!   upgrade path (`axum` over a raw hyper connection) never negotiates
//!   extensions, so frames go out uncompressed.
//! - Latest-only meter delivery: per client, per stream (`meters`, `gr`,
//!   `spectrum`) a bounded slot of 1 (`Outbox`). A slow socket's stale
//!   frame is replaced, never queued; drops are counted and exposed via the
//!   [`stats_json`] reply to `{"cmd":"stats"}`. Control frames (`state`,
//!   `params`, `locks`, …) keep reliable ordered delivery.
//! - Binary meter encoding for opted-in clients
//!   (`{"cmd":"hello","binary_meters":true}` → [`openfader_engine::Event::to_binary`]).

mod automation;
mod awake;
pub mod capture_client;
pub mod coordinator_backend;
mod disk_look;
pub mod engine_adapter;
mod monitor_interrupt;
pub mod playback_client;
mod plugins;
mod recorder;
pub mod recording_annotations;
mod insert_routes;
mod session_shutdown;
mod take_folders;
mod take_reports;
pub use recorder::data_dir as recorder_data_dir;
pub use take_folders::VARIABLE as RECORDINGS_VARIABLE;
pub use recorder::soundcheck_backend;
pub mod remote_access;
pub mod remote_listener;
pub mod routing_transaction;
pub mod soundcheck;
pub mod soundcheck_transport;
mod web_host;

use std::{
    collections::{HashMap, VecDeque},
    path::{Path as StdPath, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State as AxumState,
    },
    http::{header, StatusCode},
    response::{Html, IntoResponse},
    routing::get,
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use tokio::sync::{mpsc, Mutex, Notify};

use recording_annotations::AnnotationService;

pub use openfader_engine::{LOCK_TTL, PARAM_POLL_INTERVAL};

/// How often a client that holds a signal is asked for an answer.
const PROBE: Duration = Duration::from_secs(1);
/// How long a client may take nothing before it counts as gone. Until then
/// what it has to be told waits in memory.
const STALLED: Duration = Duration::from_secs(60);
/// A client that is behind by more than this for as long as [`STALLED`] will
/// not catch up. A new connection starts with the values of that moment.
const FAR_BEHIND: usize = 4096;

/// Where the desktop app keeps shows and snapshots: beside its recordings. The
/// host lock leaves one writer. `None` when nothing can be stored there and
/// nothing is there yet, so that the app says that shows will not be saved.
pub fn desktop_library_dir() -> Option<PathBuf> {
    let root = recorder::data_dir()?;
    let probe = root.join(format!(".library-{}.tmp", std::process::id()));
    let writable = std::fs::create_dir_all(&root).is_ok()
        && std::fs::write(&probe, b"\n").is_ok()
        && std::fs::remove_file(&probe).is_ok();
    let present = std::fs::symlink_metadata(root.join("scenes.json")).is_ok();
    (writable || present).then_some(root)
}

#[derive(Clone, Debug)]
pub struct ServeOptions {
    /// Load the full mixer surface for an interactive app on connection.
    pub hydrate_on_connect: bool,
    /// Restrict this relay to in-memory simulation; disable LAN discovery.
    pub sim_only: bool,
    /// Initial driver: `sim` (default), `xair`, `dl32s`.
    pub driver: String,
    /// Initial mixer address (hardware drivers; sim ignores it).
    pub addr: Option<String>,
    /// Sim desk preset (`generic|xr18|dl32s|studio`). Hardware drivers ignore it.
    pub preset: Option<String>,
    /// Directory of static UI files. `None` = auto-detect (`ui/`).
    pub static_dir: Option<PathBuf>,
    pub web_dir: Option<PathBuf>,
    pub web_port: Option<u16>,
    pub web_bind: std::net::IpAddr,
    pub app_port: Option<u16>,
    pub app_bind: std::net::IpAddr,
    /// R2 poller pipelining: max concurrent driver queries per poll tick
    /// (`--poll-inflight`; `None` = per-driver default: sim 4, xair 1).
    pub poll_inflight: Option<usize>,
    /// R2 scene library directory (`--data-dir`; persisted `scenes.json`,
    /// reloaded on restart). `None` = in-memory scenes only.
    pub data_dir: Option<PathBuf>,
    /// Also keep the addresses of found mixers in `data_dir`.
    pub keep_addresses: bool,
    /// End in order when the system asks the program to stop. For a program
    /// of its own: it takes over the signals of the whole process.
    pub end_on_signal: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            hydrate_on_connect: false,
            sim_only: false,
            driver: "sim".to_string(),
            addr: None,
            preset: None,
            static_dir: None,
            web_dir: None,
            web_port: None,
            web_bind: std::net::Ipv4Addr::UNSPECIFIED.into(),
            app_port: None,
            app_bind: std::net::Ipv4Addr::UNSPECIFIED.into(),
            poll_inflight: None,
            data_dir: None,
            keep_addresses: true,
            end_on_signal: false,
        }
    }
}

/// Socket options for an accepted connection (MR1): notice a client that is
/// gone, and disable Nagle so fader/meter frames go out immediately. No permessage-deflate is
/// configured anywhere (the upgrade path never negotiates extensions),
/// which this function documents by taking no compression parameter.
pub(crate) fn configure_accepted(stream: &tokio::net::TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    // A phone that left the network says no goodbye. Its connection ends after
    // some minutes, or they would add up over a long show.
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(15));
    if let Err(error) = socket2::SockRef::from(stream).set_tcp_keepalive(&keepalive) {
        eprintln!("openfader-serve: TCP keepalive failed: {error}");
    }
    Ok(())
}

/// Whether a page of another website asks. A program that is no browser does not
/// say where it comes from.
fn from_elsewhere(headers: &axum::http::HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return false;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let page = origin.to_str().ok().and_then(|v| v.parse::<axum::http::Uri>().ok());
    let page = page.as_ref().and_then(|page| page.authority());
    !matches!((page, host), (Some(page), Some(host)) if page.as_str().eq_ignore_ascii_case(host))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(params): Query<std::collections::HashMap<String, String>>,
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if !app.remote_audience && from_elsewhere(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Only full access sends libraries. A device that got it since it connected
    // may have to connect again before a large one.
    let largest = if app.remote_audience
        && remote_token(&app, &headers)
            .and_then(|token| app.remote.access.recorder_permit(token))
            .is_none()
    {
        4 * 1024 * 1024
    } else {
        160 * 1024 * 1024
    };
    let page = params.get("page").filter(|page| page.len() <= 64).cloned();
    let active = if app.remote_audience {
        remote_token(&app, &headers)
            .and_then(|t| app.remote.access.authenticate_connection(t))
            .map(|(id, active)| RemoteSession {
                host: Arc::clone(&app.remote),
                id,
                active,
                page,
            })
    } else {
        None
    };
    if (app.remote_audience && active.is_none())
        || (!app.remote_audience
            && app.recorder_token.is_some()
            && !recorder_authorized(&app, &headers))
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let name = params.get("name").cloned();
    ws.max_message_size(largest)
        .max_frame_size(largest)
        .on_upgrade(move |socket| handle_socket(socket, app.engine, name, app.sim_only, active))
        .into_response()
}

/// Which meter stream a queued outbound frame belongs to (for drop/send
/// accounting). `Control` frames are never dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamKind {
    Meters,
    Spectrum,
    Gr,
    Control,
}

/// Values that follow a message with values this soon wait, so the next
/// message holds all of them. The first one always goes at once.
const JOIN_PARAMS: Duration = Duration::from_millis(10);
/// About the largest message with several values.
const JOINED_BYTES: usize = 64 * 1024;

fn is_params(frame: &openfader_engine::SharedEvent) -> bool {
    matches!(&*frame.event, openfader_engine::Event::Params { .. })
}

/// Per-connection latest-only outbox (MR1).
///
/// Meter-class events land in bounded slots of 1 (`meters`, per-tap
/// `taps` maps, per-channel `spectrum` / `gr` maps): storing a frame
/// while the previous one is still unsent replaces it and counts a drop.
/// Everything else queues in `control` FIFO with reliable ordered
/// delivery. The sender task drains control first, then one stream frame
/// per pass.
#[derive(Default)]
struct Outbox {
    binary: bool,
    /// R2 taps preference (`hello {"taps":true}`): taps frames encode as
    /// WS BINARY type 3 when set, JSON text otherwise.
    taps_binary: bool,
    /// Output levels without names go as binary frames.
    outputs_binary: bool,
    /// One message may hold several `params` events, one per line.
    join_params: bool,
    params_sent: Option<Instant>,
    /// Until when the queued values wait for more. Set by `take_next`.
    held_until: Option<Instant>,
    seq: u32,
    meters: Option<openfader_engine::SharedEvent>,
    meters_sent: u64,
    meters_dropped: u64,
    /// R2 per-tap latest-only slots (one frame per tap id). Drops/sends
    /// fold into the meters counters (the `stats` shape is pinned).
    taps: HashMap<String, openfader_engine::SharedEvent>,
    spectrum: HashMap<u16, openfader_engine::SharedEvent>,
    spectrum_sent: u64,
    spectrum_dropped: u64,
    gr: HashMap<u16, openfader_engine::SharedEvent>,
    automix: HashMap<u16, openfader_engine::SharedEvent>,
    gr_sent: u64,
    gr_dropped: u64,
    outputs: Option<openfader_engine::SharedEvent>,
    dynamics: Option<openfader_engine::SharedEvent>,
    control: VecDeque<openfader_engine::SharedEvent>,
    /// Since when more than [`FAR_BEHIND`] waits.
    behind: Option<Instant>,
    pump_closed: bool,
}

impl Outbox {
    /// Store one engine event: meter-class events collapse into bounded
    /// slots of 1 (replacement counts a drop), everything else queues in
    /// the reliable control FIFO. The pump task calls this per mailbox
    /// event; it never blocks, so the engine mailbox stays drained even
    /// when the socket stalls. Frames carry their wire JSON serialized
    /// once at broadcast time and shared across clients (see
    /// [`openfader_engine::SharedEvent`]); the text path below reuses it
    /// instead of re-serializing per client.
    fn store(&mut self, frame: openfader_engine::SharedEvent) {
        use openfader_engine::Event as E;
        match &*frame.event {
            E::SyncEpoch { .. } => {
                self.meters = None;
                self.outputs = None;
                self.taps.clear();
                self.spectrum.clear();
                self.gr.clear();
                self.automix.clear();
                self.dynamics = None;
                self.control.push_back(frame);
            }
            E::OutputMeters { .. } | E::OutputLevels { .. } => {
                self.outputs = Some(frame);
            }
            E::Meters { .. } => {
                if self.meters.replace(frame).is_some() {
                    self.meters_dropped += 1;
                }
            }
            E::Taps { tap, .. } => {
                if self.taps.insert(tap.clone(), frame).is_some() {
                    self.meters_dropped += 1;
                }
            }
            E::AudioSpectrum { .. } => {
                if self.spectrum.insert(u16::MAX, frame).is_some() {
                    self.spectrum_dropped += 1;
                }
            }
            E::Spectrum { ch, .. } => {
                if self.spectrum.insert(*ch, frame).is_some() {
                    self.spectrum_dropped += 1;
                }
            }
            E::Gr { ch, .. } => {
                if self.gr.insert(*ch, frame).is_some() {
                    self.gr_dropped += 1;
                }
            }
            E::AutomixGain { ch, .. } => {
                if self.automix.insert(*ch, frame).is_some() {
                    self.gr_dropped += 1;
                }
            }
            E::GrBatch { .. } => {
                if self.gr.insert(u16::MAX, frame).is_some() {
                    self.gr_dropped += 1;
                }
            }
            E::AutomixGainBatch { .. } => {
                if self.automix.insert(u16::MAX, frame).is_some() {
                    self.gr_dropped += 1;
                }
            }
            E::DynamicsMeters { .. } => {
                if self.dynamics.replace(frame).is_some() {
                    self.gr_dropped += 1;
                }
            }
            _ => self.control.push_back(frame),
        }
    }

    /// Whether the client takes less than there is, and that for long.
    fn hopeless(&mut self) -> bool {
        if self.control.len() <= FAR_BEHIND {
            self.behind = None;
            return false;
        }
        self.behind.get_or_insert_with(Instant::now).elapsed() >= STALLED
    }

    fn queue_depth(&self) -> usize {
        self.control.len()
            + usize::from(self.outputs.is_some())
            + usize::from(self.dynamics.is_some())
            + usize::from(self.meters.is_some())
            + self.taps.len()
            + self.spectrum.len()
            + self.gr.len()
            + self.automix.len()
    }

    fn is_empty(&self) -> bool {
        self.queue_depth() == 0
    }

    fn snapshot(&self) -> StatsSnapshot {
        StatsSnapshot {
            meters_sent: self.meters_sent,
            meters_dropped: self.meters_dropped,
            gr_sent: self.gr_sent,
            gr_dropped: self.gr_dropped,
            spectrum_sent: self.spectrum_sent,
            spectrum_dropped: self.spectrum_dropped,
            queue_depth: self.queue_depth(),
            binary: self.binary,
        }
    }

    /// Next frame to put on the socket: control FIFO first, then one
    /// stream frame. Encodes binary when the client opted in and the event
    /// supports it ([`openfader_engine::Event::to_binary`]);
    /// control frames (and `spectrum`, which stays JSON) always encode as
    /// text, so JSON stays byte-identical for clients that did not opt in.
    /// R2 taps frames encode binary (type 3) only for taps-negotiated
    /// clients and count into the meters stream (the `stats` shape is
    /// pinned, so taps fold into `meters_sent`/`meters_dropped`).
    fn take_next(&mut self, engine: &openfader_engine::Engine) -> Option<(Message, StreamKind)> {
        self.held_until = self.hold_params();
        if self.held_until.is_none() {
            if let Some(text) = self.take_params() {
                return Some((Message::Text(text.into()), StreamKind::Control));
            }
            if let Some(frame) = self.control.pop_front() {
                return Some((
                    Message::Text(frame.json.to_string().into()),
                    StreamKind::Control,
                ));
            }
        }
        let t_ms = engine.now_ms();
        if let Some(frame) = self.outputs.take() {
            let binary = self
                .outputs_binary
                .then(|| frame.event.levels_to_binary(self.seq, t_ms))
                .flatten();
            let message = match binary {
                Some(bytes) => {
                    self.seq = self.seq.wrapping_add(1);
                    Message::Binary(bytes.into())
                }
                None => Message::Text(frame.json.to_string().into()),
            };
            return Some((message, StreamKind::Meters));
        }
        if let Some(event) = self.meters.take() {
            return Some((
                encode_stream(event, &mut self.seq, t_ms, self.binary),
                StreamKind::Meters,
            ));
        }
        let (event, binary, kind) = if let Some(event) = self.dynamics.take() {
            (event, false, StreamKind::Gr)
        } else if let Some(event) = pop_any(&mut self.taps) {
            (event, self.taps_binary, StreamKind::Meters)
        } else if let Some(event) = pop_any(&mut self.spectrum) {
            (event, self.binary, StreamKind::Spectrum)
        } else if let Some(event) = pop_any(&mut self.gr) {
            (event, self.binary, StreamKind::Gr)
        } else {
            // Automix gains are JSON-only latest values.
            (pop_any(&mut self.automix)?, false, StreamKind::Gr)
        };
        Some((encode_stream(event, &mut self.seq, t_ms, binary), kind))
    }

    /// When the values that wait may go, or `None` for now. Anything else in
    /// the queue goes at once, and what is before it.
    fn hold_params(&self) -> Option<Instant> {
        if !self.join_params || self.pump_closed || self.control.is_empty() {
            return None;
        }
        let until = self.params_sent? + JOIN_PARAMS;
        (Instant::now() < until && self.control.iter().all(is_params)).then_some(until)
    }

    /// The `params` events at the front of the queue, one per line.
    fn take_params(&mut self) -> Option<String> {
        if !self.join_params || !self.control.front().is_some_and(is_params) {
            return None;
        }
        let mut text = String::new();
        while let Some(frame) = self.control.front().filter(|frame| is_params(frame)) {
            if !text.is_empty() {
                if text.len() + frame.json.len() > JOINED_BYTES {
                    break;
                }
                text.push('\n');
            }
            text.push_str(&frame.json);
            self.control.pop_front();
        }
        self.params_sent = Some(Instant::now());
        Some(text)
    }

    fn mark_sent(&mut self, kind: StreamKind) {
        match kind {
            StreamKind::Meters => self.meters_sent += 1,
            StreamKind::Spectrum => self.spectrum_sent += 1,
            StreamKind::Gr => self.gr_sent += 1,
            StreamKind::Control => {}
        }
    }
}

fn pop_any<K: Clone + Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>) -> Option<V> {
    let key = map.keys().next()?.clone();
    map.remove(&key)
}

fn encode_stream(
    frame: openfader_engine::SharedEvent,
    seq: &mut u32,
    t_ms: u32,
    binary: bool,
) -> Message {
    if binary {
        if let Some(bytes) = frame.event.to_binary(*seq, t_ms) {
            *seq = seq.wrapping_add(1);
            return Message::Binary(bytes.into());
        }
    }
    // JSON fallback reuses the broadcast-time serialization shared across
    // clients (binary stays per-client: the sequence number is per
    // connection).
    Message::Text(frame.json.to_string().into())
}

/// Per-connection realtime counters behind the `stats` event.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatsSnapshot {
    pub meters_sent: u64,
    pub meters_dropped: u64,
    pub gr_sent: u64,
    pub gr_dropped: u64,
    pub spectrum_sent: u64,
    pub spectrum_dropped: u64,
    pub queue_depth: usize,
    pub binary: bool,
}

/// Build the unicast `stats` reply (`{"type":"stats",…}`).
///
/// Keys are byte-stable (serde_json sorts map keys); the example shape is
/// pinned in `crates/serve/tests/golden/stats.json`.
pub fn stats_json(s: &StatsSnapshot) -> String {
    serde_json::json!({
        "type": "stats",
        "meters_sent": s.meters_sent,
        "meters_dropped": s.meters_dropped,
        "gr_sent": s.gr_sent,
        "gr_dropped": s.gr_dropped,
        "spectrum_sent": s.spectrum_sent,
        "spectrum_dropped": s.spectrum_dropped,
        "queue_depth": s.queue_depth,
        "binary": s.binary,
    })
    .to_string()
}

/// True when `text` is a `stats` request (answered locally from the
/// connection's `Outbox` counters, never forwarded to the engine).
fn is_stats_request(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| {
            v.get("cmd")
                .and_then(serde_json::Value::as_str)
                .map(|cmd| cmd == "stats")
        })
        .unwrap_or(false)
}

/// Commands a simulation-only host refuses: hardware connections and discovery.
pub(crate) fn sim_only_blocks(cmd: &openfader_engine::Cmd) -> bool {
    use openfader_engine::Cmd;
    match cmd {
        Cmd::Connect { driver, .. } => driver != "sim",
        Cmd::Scan
        | Cmd::Probe { .. }
        | Cmd::ConnectDevice { .. }
        | Cmd::RefreshDevices { .. }
        | Cmd::DiscoverDevices { .. } => true,
        _ => false,
    }
}

/// The unicast reply a simulation-only socket sends instead of forwarding `cmd`.
fn sim_only_refusal(cmd: openfader_engine::Cmd) -> Option<openfader_engine::Event> {
    use openfader_engine::{Cmd, Event};
    let (request_id, operation) = match cmd {
        Cmd::RefreshDevices { request_id, .. } => (request_id, "refresh"),
        Cmd::DiscoverDevices { request_id } => (request_id, "discover"),
        cmd => {
            return sim_only_blocks(&cmd).then(|| Event::Error {
                message: "Simulation only: hardware connections and discovery are disabled".into(),
                locked_by: None,
                ch: None,
                request_id: None,
            })
        }
    };
    Some(Event::DeviceOperationComplete {
        request_id,
        operation: operation.into(),
        results: Vec::new(),
        error: Some("Simulation only: hardware discovery is disabled".into()),
    })
}

enum SenderJob {
    Stats,
}

/// A write that fails when the client takes nothing for [`STALLED`].
async fn within_stall(
    write: impl std::future::Future<Output = Result<(), axum::Error>>,
) -> Result<(), axum::Error> {
    tokio::time::timeout(STALLED, write)
        .await
        .unwrap_or_else(|_| Err(axum::Error::new("the client takes nothing")))
}

/// One socket: inbound text lines → engine, engine events → socket.
///
/// Three tasks, one concern each: `inbound` forwards commands (and answers
/// `stats` requests via the sender), `pump` drains the engine mailbox into
/// the latest-only `Outbox` without ever blocking on the socket, and
/// `sender` puts frames on the wire. Parse failures and command errors
/// arrive as unicast `error` events; leaving the loop detaches the client.
async fn handle_socket(
    socket: WebSocket,
    engine: Arc<openfader_engine::Engine>,
    name: Option<String>,
    sim_only: bool,
    remote: Option<RemoteSession>,
) {
    // What still comes in over the connection that this one replaces is late.
    let page = remote.as_ref().and_then(|session| {
        let page = session.page.as_deref()?;
        Some(session.host.access.open_page(&session.id, page))
    });
    let client = if let Some(session) = &remote {
        let client = engine.attach_remote(name).await;
        if !session
            .host
            .access
            .bind_actor(&session.id, &client.id, &engine)
        {
            client.detach().await;
            return;
        }
        client
    } else {
        engine.attach(name).await
    };
    let active = remote.as_ref().map(|session| session.active.clone());
    let id = client.id.clone();
    let (ws_tx, ws_rx) = socket.split();
    let outbox = Arc::new(Mutex::new(Outbox::default()));
    let notify = Arc::new(Notify::new());
    let (job_tx, job_rx) = mpsc::channel::<SenderJob>(8);
    // Nothing more is read once the sender is gone. A connection that broke
    // without a word would otherwise be waited for without end.
    let (sending, sender_gone) = tokio::sync::oneshot::channel::<()>();
    let ws_rx = ws_rx.take_until(sender_gone);

    // Inbound: socket -> engine. Owns no handle: commands go through
    // `Engine::handle_json`; the binary/taps preferences are re-read from
    // the engine after every command (single source of truth).
    let mut gone;
    let mut inbound = {
        let active = active.clone();
        let engine = Arc::clone(&engine);
        let outbox = Arc::clone(&outbox);
        let notify = Arc::clone(&notify);
        let id = id.clone();
        let mut rx = monitor_interrupt::Inbox::new(ws_rx, Arc::clone(&engine), id.clone());
        gone = rx.gone();
        tokio::spawn(async move {
            while let Some(text) = rx.next().await {
                if active.as_ref().is_some_and(|rx| !*rx.borrow()) {
                    break;
                }
                let refusal = sim_only
                    .then(|| openfader_engine::parse_cmd(&text).ok())
                    .flatten()
                    .and_then(sim_only_refusal);
                if let Some(event) = refusal {
                    outbox
                        .lock()
                        .await
                        .control
                        .push_back(openfader_engine::SharedEvent::new(event));
                    notify.notify_one();
                    continue;
                }
                if is_stats_request(&text) {
                    if job_tx.send(SenderJob::Stats).await.is_err() {
                        break;
                    }
                } else {
                    if !rx.dispatch().await {
                        break;
                    }
                    // An older app comes back at once, with the mixer as it is.
                    if active.is_some() && engine.must_attach_again(&id) {
                        break;
                    }
                    let mut outbox = outbox.lock().await;
                    outbox.binary = engine.client_binary_meters(&id);
                    outbox.taps_binary = engine.client_taps(&id);
                    outbox.outputs_binary = engine.client_binary_outputs(&id);
                    outbox.join_params = engine.client_joined_params(&id);
                }
            }
            engine.detach_client(&id).await;
        })
    };

    // Pump: engine mailbox -> outbox. Never blocks on the socket, so the
    // engine mailbox stays drained even when the peer stalls; meter-class
    // events collapse into slots of 1 (drop counted), control stays FIFO.
    let mut pump = {
        let outbox = Arc::clone(&outbox);
        let notify = Arc::clone(&notify);
        tokio::spawn(async move {
            let mut client = client;
            while let Some(event) = client.events.recv().await {
                outbox.lock().await.store(event);
                notify.notify_one();
            }
            outbox.lock().await.pump_closed = true;
            notify.notify_one();
            client.detach().await;
        })
    };

    // Sender: outbox -> socket. The only task that blocks on the wire;
    // backpressure here never grows the engine mailbox (the pump keeps
    // draining it into bounded slots).
    let mut sender = {
        let engine = Arc::clone(&engine);
        let outbox = Arc::clone(&outbox);
        let notify = Arc::clone(&notify);
        let id = id.clone();
        let mut job_rx = job_rx;
        tokio::spawn(async move {
            let _sending = sending;
            let mut tx = ws_tx;
            let mut probed: Option<Instant> = None;
            // Runs until the socket fails or everything is drained.
            let sent = async {
                loop {
                    while job_rx.try_recv().is_ok() {
                        let text = stats_json(&outbox.lock().await.snapshot());
                        within_stall(tx.send(Message::Text(text.into()))).await?;
                    }
                    let (next, held) = {
                        let mut outbox = outbox.lock().await;
                        if outbox.hopeless() {
                            return Err(axum::Error::new("the client is too slow"));
                        }
                        let next = outbox.take_next(&engine);
                        (next, outbox.held_until)
                    };
                    if let Some((msg, kind)) = next {
                        // Frames that wait go out together. Over TLS each
                        // write is a record of its own, which costs a phone
                        // more time than what is in it.
                        within_stall(tx.feed(msg)).await?;
                        outbox.lock().await.mark_sent(kind);
                        continue;
                    }
                    within_stall(tx.flush()).await?;
                    let drained = {
                        let o = outbox.lock().await;
                        o.pump_closed && o.is_empty() && job_rx.is_closed()
                    };
                    if drained {
                        return Ok::<(), axum::Error>(());
                    }
                    // Wait for pump output or a stats request. A job
                    // received here must be answered, not dropped (the
                    // top-of-loop drain only sees jobs queued while a
                    // frame was ready).
                    // Values that are held go when their time is up.
                    let due = async {
                        match held {
                            Some(at) => tokio::time::sleep_until(at.into()).await,
                            None => std::future::pending().await,
                        }
                    };
                    // Who holds talkback or the oscillator has to answer.
                    let holds = engine.probe_signal(&id);
                    if holds && probed.is_none_or(|at| at.elapsed() >= PROBE) {
                        probed = Some(Instant::now());
                        within_stall(tx.send(Message::Ping(Default::default()))).await?;
                    }
                    let probe = async {
                        match probed.filter(|_| holds) {
                            Some(at) => tokio::time::sleep_until((at + PROBE).into()).await,
                            None => std::future::pending().await,
                        }
                    };
                    let job = if job_rx.is_closed() {
                        tokio::select! {
                            _ = notify.notified() => {}
                            _ = due => {}
                            _ = probe => {}
                        }
                        None
                    } else {
                        tokio::select! {
                            _ = notify.notified() => None,
                            _ = due => None,
                            _ = probe => None,
                            res = job_rx.recv() => res,
                        }
                    };
                    if job.is_some() {
                        let text = stats_json(&outbox.lock().await.snapshot());
                        within_stall(tx.send(Message::Text(text.into()))).await?;
                    }
                }
            }
            .await;
            if sent.is_err() {
                use monitor_interrupt::Gone;
                // After a normal close the commands that wait still run, and
                // only for a client that is attached.
                let known = gone.wait_for(|gone| *gone != Gone::Not);
                let closed = tokio::time::timeout(Duration::from_secs(1), known)
                    .await
                    .is_ok_and(|gone| gone.is_ok_and(|gone| *gone == Gone::Closed));
                if closed {
                    // Ends with the inbox.
                    let _ = gone.changed().await;
                }
            }
            engine.detach_client(&id).await;
        })
    };

    if let Some(mut active) = active {
        let replaced = async {
            match page {
                Some(replaced) => {
                    let _ = replaced.await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = async { if *active.borrow() { let _ = active.changed().await; } } => {},
            _ = replaced => {},
            _ = &mut inbound => {},
            _ = &mut pump => {},
            _ = &mut sender => {},
        }
        // Who was sent away recalls nothing any more. Who only lost the
        // connection gets the whole scene, unless the rights go meanwhile.
        if !*active.borrow() {
            engine.stop_recalls(&id);
        }
        inbound.abort();
        pump.abort();
        sender.abort();
        if let Some(session) = remote {
            let rights = session.host.access.unbind_actor(&session.id, &id);
            match rights {
                Some(rights) => {
                    tokio::spawn(end_recalls_with(rights, Arc::clone(&engine), id.clone()));
                }
                None => engine.stop_recalls(&id),
            }
        }
        engine.detach_client(&id).await;
    } else {
        let _ = tokio::join!(inbound, pump, sender);
    }
}

/// End what a client that is gone recalled as soon as its rights are limited or
/// it is removed.
async fn end_recalls_with(
    mut rights: tokio::sync::watch::Receiver<()>,
    engine: Arc<openfader_engine::Engine>,
    client: String,
) {
    while engine.recall_runs(&client) {
        // Only an end of the rights comes here, as nothing is ever sent.
        if tokio::time::timeout(Duration::from_secs(1), rights.changed())
            .await
            .is_ok()
        {
            engine.stop_recalls(&client);
        }
    }
}

async fn health(AxumState(app): AxumState<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({"ok": true, "driver": app.engine.active_driver()}))
}

/// A JSON `{"error": ...}` reply with `status`.
pub(crate) fn error_reply(
    status: StatusCode,
    error: impl Into<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(serde_json::json!({ "error": error.into() })))
}

// Recorder access is enabled only for an explicitly provisioned loopback host.
fn bearer(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}
/// The remote client token: the browser session cookie on the web host, the
/// bearer header on the native listener.
fn remote_token<'a>(app: &AppState, headers: &'a axum::http::HeaderMap) -> Option<&'a str> {
    if app.web_audience {
        web_host::authorized_token(app, headers)
    } else {
        bearer(headers)
    }
}
fn recorder_authorized(app: &AppState, headers: &axum::http::HeaderMap) -> bool {
    if app.remote_audience {
        return remote_token(app, headers)
            .and_then(|t| app.remote.access.authenticate(t))
            .is_some();
    }
    let (Some(expected), Some(actual)) = (app.recorder_token.as_deref(), bearer(headers)) else {
        return false;
    };
    let a = actual.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}
async fn recorder_request(
    app: AppState,
    headers: axum::http::HeaderMap,
    request: serde_json::Value,
) -> (StatusCode, Json<serde_json::Value>) {
    if app.recorder_token.is_none() || app.recorder.is_none() {
        return error_reply(
            StatusCode::SERVICE_UNAVAILABLE,
            "recorder bootstrap unavailable",
        );
    }
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let part = sees_part(&app, &headers);
    if part && request["op"] != "state" {
        return part_reply();
    }
    // Whoever sees the recorder may see the markers of its takes, and may make
    // the live inserts silent.
    let free = matches!(
        request["command"]["action"].as_str(),
        Some("list_markers" | "inserts_off")
    );
    // A scan opens the audio interfaces of the computer.
    let acts = matches!(request["op"].as_str(), Some("command" | "refresh_devices")) && !free;
    let automatic_permit = if app.remote_audience && acts {
        let Some(permit) =
            remote_token(&app, &headers).and_then(|value| app.remote.access.recorder_permit(value))
        else {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"ok":false,"error":"You need full access for this."})),
            );
        };
        match request["command"]["action"].as_str() {
            Some("enter_soundcheck") => Some(permit),
            _ => None,
        }
    } else {
        None
    };
    if app.remote_audience
        && request["op"] == "command"
        && request["command"]["action"] == "arm_insert"
    {
        return error_reply(
            StatusCode::FORBIDDEN,
            "Live inserts can only be turned on on the recorder computer.",
        );
    }
    if app.remote_audience
        && request["op"] == "command"
        && matches!(
            request["command"]["action"].as_str(),
            Some(
                "import_take"
                    | "export_take"
                    | "cancel_transfer"
                    | "recover_take"
                    | "delete_take"
                    | "set_recordings_folder"
            )
        )
    {
        return (
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({"ok":false,"error":"take transfer, recovery, deletion and the recordings folder require local administrator"}),
            ),
        );
    }
    if app.remote_audience
        && request["op"] == "command"
        && request["command"]["action"] == "start_recording"
        && !app
            .remote
            .microphone_authorized
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        return (
            StatusCode::OK,
            Json(
                serde_json::json!({"ok":false, "request_id":request["command"]["request_id"], "error":"Allow microphone access in OpenFader on the computer"}),
            ),
        );
    }
    let markers = app
        .automation
        .as_ref()
        .and_then(automation::Automation::annotation_service);
    if let Some(action) = request["command"]["action"]
        .as_str()
        .filter(|action| AnnotationService::is_marker_action(action))
    {
        // These do not wait for the recorder and leave its devices alone.
        let command = &request["command"];
        let value = match &markers {
            Some(service) => {
                let id = command["request_id"].as_str().unwrap_or("");
                service.request(id, action, &command["args"]).await
            }
            None => serde_json::json!({"ok":false,"error":"Markers are not available"}),
        };
        return (StatusCode::OK, Json(value));
    }
    let is_state = request["op"] == "state";
    let starts_or_stops = request["op"] == "command"
        && matches!(
            request["command"]["action"].as_str(),
            Some("start_recording" | "stop" | "stop_recording")
        );
    let command = &request["command"];
    let arms = request["op"] == "command" && command["action"] == "arm_insert";
    let live = app.plugins.clone().zip(app.recorder.clone());
    let live = live.filter(|_| arms);
    let mut request = request;
    if arms {
        // From before the plugins are loaded, which takes a while.
        request["inserts_off_count"] = serde_json::json!(capture_client::inserts_off_count());
    }
    if let Some((plugins, recorder)) = &live {
        plugins.prepare_live(recorder).await;
    }
    let recorder = app.recorder.clone().unwrap();
    let routes = recorder.insert_routes().cloned();
    let action = request["command"]["action"].as_str().unwrap_or("");
    let mut value = match &routes {
        Some(routes) if arms && request["command"]["args"]["mixer"] == true => {
            let (routes, recorder) = (routes.clone(), recorder.clone());
            // Goes on when the client is gone, so that nothing stays half done.
            tokio::spawn(async move { routes.turn_on(&recorder, request).await })
                .await
                .unwrap_or_else(|_| serde_json::json!({"ok":false,"error":"The live insert was not turned on."}))
        }
        Some(routes) if action.starts_with("enter_") && routes.pending() => {
            serde_json::json!({"ok":false, "request_id":request["command"]["request_id"],
                "error":"Turn off the live inserts first."})
        }
        Some(routes) if action == "disarm_insert" => {
            let (routes, recorder) = (routes.clone(), recorder.clone());
            tokio::spawn(async move {
                match routes.before_off(request["command"]["args"]["input"].as_u64()).await {
                    Ok(()) => recorder.request_with_permit(request, automatic_permit).await,
                    Err(error) => serde_json::json!({"ok":false,
                        "request_id":request["command"]["request_id"], "error":error}),
                }
            })
            .await
            .unwrap_or_else(|_| serde_json::json!({"ok":false,"error":"The live insert was not turned off."}))
        }
        _ => recorder.request_with_permit(request, automatic_permit).await,
    };
    if let Some(routes) = routes.filter(|_| is_state) {
        routes.describe(&mut value);
    }
    if let Some((plugins, recorder)) = live.filter(|_| value["ok"] == true) {
        // The outputs run now, so the block size is known. The return is silent
        // until its plugins are open for it.
        tokio::spawn(async move { plugins.prepare_live(&recorder).await });
    }
    if let Some(service) = &markers {
        if is_state && value.is_object() {
            value["markers"] = service.markers();
        } else if starts_or_stops {
            service.wake();
        }
    }
    if part {
        // Whether it records, without the channels it records.
        if let Some(fields) = value.as_object_mut() {
            fields.retain(|name, _| {
                matches!(
                    name.as_str(),
                    "ok" | "error" | "transport" | "input_mode" | "soundcheck_pending"
                )
            });
            // The text can name a channel or a file.
            if let Some(error) = fields.get_mut("error").filter(|error| !error.is_null()) {
                *error = serde_json::json!("The recorder reports a problem");
            }
        }
    }
    (StatusCode::OK, Json(value))
}
/// See [`remote_access::RemoteAccess::sees_part`].
fn sees_part(app: &AppState, headers: &axum::http::HeaderMap) -> bool {
    app.remote_audience
        && remote_token(app, headers).is_some_and(|token| app.remote.access.sees_part(token))
}
/// Whether this one may operate the recorder. A device that may only look has
/// workers of its own, so it cannot keep an operator waiting.
fn operates(app: &AppState, headers: &axum::http::HeaderMap) -> bool {
    !app.remote_audience
        || remote_token(app, headers)
            .is_some_and(|token| app.remote.access.recorder_permit(token).is_some())
}
fn part_reply() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({"ok":false,"error":"Not available for a musician"})),
    )
}
async fn desktop_host(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, Json<serde_json::Value>) {
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    match &app.desktop_instance {
        Some(id) => (
            StatusCode::OK,
            Json(serde_json::json!({"version":1,"instance_id":id.as_str()})),
        ),
        None => error_reply(StatusCode::NOT_FOUND, "desktop host unavailable"),
    }
}
async fn desktop_shutdown(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, Json<serde_json::Value>) {
    if !recorder_authorized(&app, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"ok":false,"error":"unauthorized"})),
        );
    }
    if app.desktop_instance.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"ok":false,"error":"desktop host unavailable"})),
        );
    }
    let Some(recorder) = &app.recorder else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ok":false,"error":"recorder unavailable"})),
        );
    };
    if let Some(routes) = recorder.insert_routes() {
        // No channel may be left without sound.
        routes.release_all().await;
    }
    // Before anything that takes time or can refuse to end.
    capture_client::inserts_off_now();
    if let Some(automation) = &app.automation {
        if let Some(service) = automation.annotation_service() {
            service.finish().await;
        }
    }
    let result = recorder.request(serde_json::json!({"op":"shutdown"})).await;
    if result["ok"] == true {
        if let Some(plugins) = &app.plugins {
            plugins.shut_down().await;
        }
        app.shutdown.notify_one();
        (StatusCode::OK, Json(result))
    } else {
        (StatusCode::CONFLICT, Json(result))
    }
}
async fn recorder_state(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    recorder_request(app, headers, serde_json::json!({"op":"state"})).await
}
async fn recorder_devices(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    recorder_request(app, headers, serde_json::json!({"op":"devices"})).await
}
async fn recorder_refresh_devices(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    recorder_request(app, headers, serde_json::json!({"op":"refresh_devices"})).await
}
async fn recorder_waveform(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if sees_part(&app, &headers) {
        return part_reply();
    }
    let Some(root) = recorder::data_dir() else {
        return error_reply(StatusCode::SERVICE_UNAVAILABLE, "recorder unavailable");
    };
    let (Some(id), Some(start), Some(end), Some(buckets)) = (
        request["take_id"].as_str(),
        request["start_frame"].as_u64(),
        request["end_frame"].as_u64(),
        request["buckets"].as_u64(),
    ) else {
        return error_reply(StatusCode::BAD_REQUEST, "invalid waveform request");
    };
    let Ok(buckets) = usize::try_from(buckets) else {
        return error_reply(StatusCode::BAD_REQUEST, "invalid waveform resolution");
    };
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    static LOOKING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let limit = if operates(&app, &headers) {
        &LIMIT
    } else {
        &LOOKING
    };
    let id = id.to_owned();
    let worker_id = id.clone();
    let packed = request["packed"] == true;
    match take_worker(limit, "waveform", move || {
        let folders = take_folders::TakeFolders::read(&root);
        let root = folders.of(&worker_id);
        let preview = openfader_audio::waveform_preview(root, &worker_id, start, end, buckets)?;
        let channels: serde_json::Value = if packed {
            preview.channels.iter().map(|c| pack_peaks(c)).collect()
        } else {
            serde_json::json!(preview.channels)
        };
        std::io::Result::Ok(
            serde_json::json!({"take_id":worker_id,"start_frame":preview.start_frame,"end_frame":preview.end_frame,"buckets":preview.buckets,"complete":preview.complete,"channels":channels}),
        )
    })
    .await
    {
        Ok(reply) => (StatusCode::OK, Json(reply)),
        Err(reply) => reply,
    }
}
/// Lowest and highest of each step as 16-bit little-endian pairs, in base64. A
/// drawing needs no more, and as numbers in text they take eight times as much.
fn pack_peaks(peaks: &[[f32; 2]]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = peaks
        .iter()
        .flatten()
        .flat_map(|value| ((value * 32767.0).round() as i16).to_le_bytes())
        .collect();
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let at = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
        let bits = (at(0) << 16) | (at(1) << 8) | at(2);
        for digit in 0..4 {
            text.push(if digit > part.len() {
                '='
            } else {
                char::from(DIGITS[((bits >> (18 - 6 * digit)) & 63) as usize])
            });
        }
    }
    text
}
/// Run blocking take analysis on a bounded worker pool; `kind` names the
/// worker in the busy and failure replies. Several devices that open a take at
/// once wait for each other, for less time than the app waits.
async fn take_worker<T: Send + 'static, E: std::fmt::Display + Send + 'static>(
    limit: &'static tokio::sync::Semaphore,
    kind: &str,
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, (StatusCode, Json<serde_json::Value>)> {
    let turn = tokio::time::timeout(Duration::from_secs(2), limit.acquire()).await;
    let Ok(Ok(permit)) = turn else {
        return Err(error_reply(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{kind} workers busy"),
        ));
    };
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(error_reply(StatusCode::BAD_REQUEST, e.to_string())),
        Err(_) => Err(error_reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{kind} worker failed"),
        )),
    }
}
async fn recorder_inspect(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if sees_part(&app, &headers) {
        return part_reply();
    }
    let (Some(root), Some(id)) = (recorder::data_dir(), request["take_id"].as_str()) else {
        return error_reply(StatusCode::BAD_REQUEST, "invalid inspection request");
    };
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    static LOOKING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let limit = if operates(&app, &headers) {
        &LIMIT
    } else {
        &LOOKING
    };
    let id = id.to_owned();
    match take_worker(limit, "inspection", move || {
        let folders = take_folders::TakeFolders::read(&root);
        openfader_audio::inspect_take(folders.of(&id), &id)
    })
    .await
    {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(reply) => reply,
    }
}
/// The reply for whoever may not listen to whole takes.
fn refused(
    app: &AppState,
    headers: &axum::http::HeaderMap,
) -> Option<(StatusCode, Json<serde_json::Value>)> {
    if !recorder_authorized(app, headers) {
        return Some(error_reply(StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    sees_part(app, headers).then(part_reply)
}
/// Listens to a take and says what is wrong with its channels.
async fn recorder_check(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Some(reply) = refused(&app, &headers) {
        return reply;
    }
    let Some(id) = request["take_id"].as_str().map(str::to_owned) else {
        return error_reply(StatusCode::BAD_REQUEST, "invalid check request");
    };
    listen_closely(app, "check", id.clone(), move |folder, keep_on| {
        openfader_audio::take_check::check_take(folder, &id, keep_on)
    })
    .await
}
/// Listens to a take and makes a mix of it.
async fn recorder_mix(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Some(reply) = refused(&app, &headers) {
        return reply;
    }
    let request: openfader_audio::take_mix::MixRequest = match serde_json::from_value(request) {
        Ok(request) => request,
        Err(_) => return error_reply(StatusCode::BAD_REQUEST, "invalid mix request"),
    };
    let id = request.take_id.clone();
    listen_closely(app, "mix", id, move |folder, keep_on| {
        openfader_audio::take_mix::make_mix(folder, &request, keep_on)
    })
    .await
}
/// Runs `work` on the folder of a take, one at a time, until a recording needs
/// the disk.
async fn listen_closely<T: serde::Serialize + Send + 'static>(
    app: AppState,
    name: &'static str,
    id: String,
    work: impl FnOnce(&std::path::Path, &(dyn Fn() -> bool + Sync)) -> std::io::Result<T>
        + Send
        + 'static,
) -> (StatusCode, Json<serde_json::Value>) {
    let (Some(root), Some(recorder)) = (recorder::data_dir(), app.recorder.clone()) else {
        return error_reply(StatusCode::BAD_REQUEST, "invalid request");
    };
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let disk_free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    // A recording has the disk for itself, also one that begins meanwhile.
    let watch = {
        let disk_free = disk_free.clone();
        async move {
            loop {
                let state = recorder.request(serde_json::json!({"op":"state"})).await;
                if state["transport"] == "recording" {
                    disk_free.store(false, std::sync::atomic::Ordering::Release);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    };
    let work = take_worker(&LIMIT, name, move || {
        let folders = take_folders::TakeFolders::read(&root);
        work(folders.of(&id), &|| {
            disk_free.load(std::sync::atomic::Ordering::Acquire)
        })
    });
    let result = tokio::select! {
        result = work => result,
        () = watch => unreachable!("the watch never ends"),
    };
    match result {
        Ok(found) => (StatusCode::OK, Json(serde_json::json!(found))),
        Err(reply) => reply,
    }
}
async fn recorder_takes(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let plugins = app.plugins.clone();
    let (status, Json(mut value)) =
        recorder_request(app, headers, serde_json::json!({"op":"takes"})).await;
    if let Some(plugins) = plugins {
        plugins.mark_takes(&mut value).await;
    }
    (status, Json(value))
}
async fn recorder_command(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(command): Json<serde_json::Value>,
) -> impl IntoResponse {
    if command["action"] == "probe_output" && app.remote_audience {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok":false,"error":"local administration required"})),
        );
    }
    recorder_request(
        app,
        headers,
        serde_json::json!({"op":"command", "command":command}),
    )
    .await
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

async fn static_root(AxumState(app): AxumState<AppState>) -> impl IntoResponse {
    match app.static_dir.as_deref() {
        Some(dir) => read_index(dir).await,
        None => api_only(),
    }
}

fn api_only() -> axum::response::Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<h1>openfader-serve</h1><p>No static UI found. WebSocket API at <code>/ws</code>.</p>",
        ),
    )
        .into_response()
}

async fn read_index(dir: &StdPath) -> axum::response::Response {
    match tokio::fs::read(dir.join("index.html")).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, Html("<h1>not found</h1>")).into_response(),
    }
}

async fn static_file(
    AxumState(app): AxumState<AppState>,
    Path(path): Path<String>,
) -> axum::response::Response {
    let Some(dir) = app.static_dir.as_deref() else {
        return api_only();
    };
    // Only files below the UI folder.
    if !StdPath::new(&path)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Fall back to index.html for unknown paths (SPA).
    match tokio::fs::read(dir.join(&path)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, content_type(&path))], bytes).into_response(),
        Err(_) => read_index(dir).await,
    }
}

/// Resolve the static UI directory: explicit flag > `$OPENFADER_UI_DIR` >
/// `ui/` under the CWD > `ui/` next to the workspace checkout (dev).
pub fn resolve_static_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return dir.is_dir().then_some(dir);
    }
    if let Ok(env) = std::env::var("OPENFADER_UI_DIR") {
        let p = PathBuf::from(env);
        if p.is_dir() {
            return Some(p);
        }
    }
    [
        PathBuf::from("ui"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui"),
    ]
    .into_iter()
    .find(|candidate| candidate.is_dir())
}

/// Single axum state for every route: WS/API share the [`Engine`](openfader_engine::Engine), static
/// files read the (optional) UI directory.
#[derive(Clone)]
struct AppState {
    sim_only: bool,
    engine: Arc<openfader_engine::Engine>,
    static_dir: Option<Arc<PathBuf>>,
    recorder: Option<recorder::Recorder>,
    plugins: Option<plugins::Plugins>,
    automation: Option<automation::Automation>,
    recorder_token: Option<Arc<String>>,
    desktop_instance: Option<Arc<String>>,
    shutdown: Arc<tokio::sync::Notify>,
    remote: Arc<RemoteHost>,
    remote_audience: bool,
    web_audience: bool,
}

// In-memory identity is used by tests and platforms without server storage.
#[derive(Default)]
struct MemoryIdentity(std::sync::Mutex<Option<remote_access::TlsIdentity>>);
impl remote_access::IdentityStorage for MemoryIdentity {
    fn load_or_create(
        &self,
        create: &mut dyn FnMut() -> anyhow::Result<remote_access::TlsIdentity>,
    ) -> anyhow::Result<remote_access::TlsIdentity> {
        let mut identity = self.0.lock().unwrap();
        if identity.is_none() {
            *identity = Some(create()?);
        }
        Ok(identity.as_ref().unwrap().clone())
    }
}
type RemoteListener = (
    std::net::SocketAddr,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
);
/// Signal a listener to stop and wait for its task. A client that never finishes
/// its request must not hold the owner up.
async fn stop_listener(listener: Option<RemoteListener>) {
    const PATIENCE: Duration = Duration::from_secs(3);
    if let Some((_, stop, mut task)) = listener {
        let _ = stop.send(());
        if tokio::time::timeout(PATIENCE, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
    }
}

struct RemoteSession {
    host: Arc<RemoteHost>,
    id: String,
    active: tokio::sync::watch::Receiver<bool>,
    /// Which window of the client it is, if it says so.
    page: Option<String>,
}
struct RemoteHost {
    access: remote_access::RemoteAccess,
    listener: tokio::sync::Mutex<Option<RemoteListener>>,
    web_listener: tokio::sync::Mutex<Option<RemoteListener>>,
    web_clients: std::sync::Mutex<std::collections::HashSet<String>>,
    web_dir: Option<PathBuf>,
    web_preferences: Option<PathBuf>,
    web_startup_error: std::sync::Mutex<Option<String>>,
    /// Why app connections that are wanted do not run.
    app_startup_error: std::sync::Mutex<Option<String>>,
    microphone_authorized: std::sync::atomic::AtomicBool,
}
/// The desktop toggle and headless CLI start the same native TLS service.
async fn enable_app_listener(
    app: &AppState,
    listener: &mut Option<RemoteListener>,
    ip: std::net::IpAddr,
    port: u16,
) -> Result<(), String> {
    if listener.is_some() {
        return Ok(());
    }
    let bound = tokio::net::TcpListener::bind((ip, port))
        .await
        .map_err(|e| web_host::bind_error(port, "app connections", e))?;
    let addr = bound.local_addr().map_err(|e| e.to_string())?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.remote.access.set_enabled(true);
    let mut remote_app = app.clone();
    remote_app.remote_audience = true;
    remote_app.web_audience = false;
    let router = remote_router(remote_app);
    let identity = app.remote.access.tls_identity().clone();
    let task = tokio::spawn(async move {
        let _ = remote_listener::serve(bound, router, identity, async {
            let _ = rx.await;
        })
        .await;
    });
    *listener = Some((addr, tx, task));
    Ok(())
}

async fn remote_admin(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    method: axum::http::Method,
    uri: axum::http::Uri,
    body: Option<Json<serde_json::Value>>,
) -> (StatusCode, Json<serde_json::Value>) {
    if app.remote_audience || !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let mut listener = app.remote.listener.lock().await;
    let result = match (method.as_str(), uri.path()) {
        ("GET", "/api/remote/v1/status") => {
            let mut status = web_host::status(&app).await;
            status.as_object_mut().unwrap().extend(serde_json::json!({"enabled":listener.is_some(),"app_reason":app.remote.app_startup_error.lock().unwrap().clone(),"port":listener.as_ref().map(|v| v.0.port()),"fingerprint":app.remote.access.fingerprint(),"password_required":app.remote.access.password_required(),"paired":app.remote.access.paired(),"waiting":app.remote.access.waiting(&app.engine)}).as_object().unwrap().clone());
            status
        }
        ("POST", "/api/remote/v1/web_enable") => {
            let ip = body
                .as_ref()
                .and_then(|v| v.0["ip"].as_str())
                .unwrap_or("0.0.0.0")
                .parse::<std::net::IpAddr>();
            let port = body
                .as_ref()
                .and_then(|v| v.0["port"].as_u64())
                .unwrap_or(8846);
            let (Ok(ip), Ok(port)) = (ip, u16::try_from(port)) else {
                return error_reply(StatusCode::BAD_REQUEST, "Invalid browser address or port");
            };
            if let Err(error) = web_host::set_enabled(&app, ip, port, listener.is_some()).await {
                return error_reply(StatusCode::CONFLICT, error);
            }
            web_host::status(&app).await
        }
        ("POST", "/api/remote/v1/web_disable") => {
            if let Err(error) = web_host::save_preference(&app, None) {
                return error_reply(StatusCode::CONFLICT, error);
            }
            web_host::disable(&app, listener.is_some()).await;
            *app.remote.web_startup_error.lock().unwrap() = None;
            web_host::status(&app).await
        }
        ("POST", "/api/remote/v1/password") => {
            let Some(password) = body
                .as_ref()
                .and_then(|v| v.0.get("password"))
                .and_then(|v| v.as_str())
            else {
                return error_reply(StatusCode::BAD_REQUEST, "password must be a string");
            };
            let password = password.to_owned();
            let remote = app.remote.clone();
            match tokio::task::spawn_blocking(move || remote.access.set_password(&password)).await {
                Ok(Ok(())) => {
                    serde_json::json!({"password_required":app.remote.access.password_required()})
                }
                _ => {
                    return error_reply(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not save server password",
                    )
                }
            }
        }
        ("POST", "/api/remote/v1/microphone") => {
            let authorized = body
                .as_ref()
                .and_then(|v| v.0.get("authorized"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            app.remote
                .microphone_authorized
                .store(authorized, std::sync::atomic::Ordering::SeqCst);
            serde_json::json!({"authorized":authorized})
        }
        ("POST", "/api/remote/v1/enable") => {
            if listener.is_none() {
                let ip = body
                    .as_ref()
                    .and_then(|v| v.0.get("ip"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("0.0.0.0");
                let Ok(ip) = ip.parse::<std::net::IpAddr>() else {
                    return error_reply(StatusCode::BAD_REQUEST, "invalid ip");
                };
                let port = body
                    .as_ref()
                    .and_then(|v| v.0.get("port"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(8845);
                let Ok(port) = u16::try_from(port) else {
                    return error_reply(StatusCode::BAD_REQUEST, "invalid port");
                };
                if let Err(error) = enable_app_listener(&app, &mut listener, ip, port).await {
                    return error_reply(StatusCode::INTERNAL_SERVER_ERROR, error);
                }
            }
            *app.remote.app_startup_error.lock().unwrap() = None;
            let address = listener.as_ref().unwrap().0;
            if let Err(error) = web_host::save_app_preference(&app, Some(address)) {
                return error_reply(StatusCode::CONFLICT, error);
            }
            serde_json::json!({"enabled":true,"port":address.port()})
        }
        ("POST", "/api/remote/v1/disable") => {
            if app.remote.web_listener.lock().await.is_none() {
                app.remote.access.set_enabled(false);
            } else {
                let web_clients = app.remote.web_clients.lock().unwrap();
                for id in app.remote.access.clients() {
                    if !web_clients.contains(&id) {
                        app.remote.access.end_session(&id);
                    }
                }
            }
            stop_listener(listener.take()).await;
            *app.remote.app_startup_error.lock().unwrap() = None;
            if let Err(error) = web_host::save_app_preference(&app, None) {
                return error_reply(StatusCode::CONFLICT, error);
            }
            serde_json::json!({"enabled":false})
        }
        ("POST", "/api/remote/v1/pairing") => {
            // An app that names no role gets the default of new clients.
            let grant = match body.as_ref().map(|b| &b.0).filter(|b| b.get("role").is_some()) {
                Some(body) => match remote_access::RemoteAccess::requested_grant(&app.engine, body)
                {
                    Ok(grant) => Some(grant),
                    Err(error) => return error_reply(StatusCode::CONFLICT, error.to_string()),
                },
                None => None,
            };
            let addr = listener.as_ref().map(|(addr, _, _)| *addr);
            if addr.is_none() && app.remote.web_listener.lock().await.is_none() {
                return error_reply(StatusCode::CONFLICT, "remote access disabled");
            }
            let Ok(secret) = app
                .remote
                .access
                .begin_pairing_as(Duration::from_secs(120), grant)
            else {
                return error_reply(StatusCode::CONFLICT, "remote access disabled");
            };
            // None while only browsers may join.
            let hosts: Vec<String> = match addr {
                None => vec![],
                Some(addr) if addr.ip().is_unspecified() => {
                    openfader_transport::discovery::shared_addresses()
                        .into_iter()
                        .map(|ip| ip.to_string())
                        .collect()
                }
                Some(addr) => vec![addr.ip().to_string()],
            };
            serde_json::json!({"secret":secret,"expires_in":120,"fingerprint":app.remote.access.fingerprint(),"port":addr.map_or(0, |addr| addr.port()),"hosts":hosts,"paired":app.remote.access.paired()})
        }
        ("POST", "/api/remote/v1/pairing_end") => {
            app.remote.access.end_pairing();
            serde_json::json!({"ended":true})
        }
        ("GET", "/api/remote/v1/clients") => app.remote.access.client_access(&app.engine),
        ("POST", "/api/remote/v1/access") => {
            let remote = Arc::clone(&app.remote);
            let engine = Arc::clone(&app.engine);
            let request = body.map(|b| b.0).unwrap_or_default();
            match tokio::task::spawn_blocking(move || {
                remote.access.update_access(&engine, &request)?;
                Ok::<_, anyhow::Error>(remote.access.client_access(&engine))
            })
            .await
            {
                Ok(Ok(view)) => view,
                Ok(Err(error)) => {
                    return (
                        StatusCode::CONFLICT,
                        Json(serde_json::json!({"error":error.to_string()})),
                    )
                }
                Err(_) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({"error":"Client access update failed."})),
                    )
                }
            }
        }
        ("POST", "/api/remote/v1/revoke") => {
            let id = body
                .as_ref()
                .and_then(|v| v.0.get("client_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match app.remote.access.remove(id) {
                Ok(revoked) => serde_json::json!({"revoked":revoked}),
                Err(_) => {
                    return error_reply(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Removed until the next start. The change could not be saved.",
                    )
                }
            }
        }
        _ => return error_reply(StatusCode::NOT_FOUND, "not found"),
    };
    (StatusCode::OK, Json(result))
}
async fn remote_connect_info(
    AxumState(app): AxumState<AppState>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !app.remote.access.is_enabled() {
        return error_reply(StatusCode::SERVICE_UNAVAILABLE, "remote access disabled");
    }
    (
        StatusCode::OK,
        Json(
            serde_json::json!({"password_required":app.remote.access.password_required(),"fingerprint":app.remote.access.fingerprint()}),
        ),
    )
}
/// Set for each connection by the listener that took it.
type Peer = axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>;

/// How long a sign-in waits for its turn before it is turned away. The app gives
/// up after four seconds.
const TURN: Duration = Duration::from_millis(2500);

/// Checks a password away from the tasks that serve the connections. [kept] is
/// what the client has from its last sign-in, or empty. Several devices can
/// share one address, so a short wait of that address passes unnoticed.
async fn sign_in(
    remote: Arc<RemoteHost>,
    peer: Option<Peer>,
    body: serde_json::Value,
    kept: Option<(remote_access::Keeper, String)>,
) -> Result<anyhow::Result<remote_access::ClientCredential>, tokio::task::JoinError> {
    let address = peer.map(|peer| peer.0 .0.ip().to_canonical());
    let asked = Arc::new((body, kept));
    let began = Instant::now();
    loop {
        let (remote, asked) = (remote.clone(), asked.clone());
        let result = tokio::task::spawn_blocking(move || {
            let (body, kept) = &*asked;
            remote.access.connect_from(
                address,
                body["password"].as_str().unwrap_or(""),
                body["device"].as_str(),
                kept.as_ref()
                    .map(|(keeper, token)| (*keeper, token.as_str())),
            )
        })
        .await?;
        match result {
            Err(e) if e.to_string() == "retry later" && began.elapsed() < TURN => {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            result => return Ok(result),
        }
    }
}
async fn remote_connect(
    AxumState(app): AxumState<AppState>,
    peer: Option<Peer>,
    Json(body): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    // An older app does not send it and is a new client each time.
    let kept = body["kept"]
        .as_str()
        .map(|token| (remote_access::Keeper::App, token.to_owned()));
    let result = sign_in(app.remote.clone(), peer, body, kept).await;
    match result {
        Ok(Ok(c)) => (
            StatusCode::OK,
            Json(serde_json::json!({"client_id":c.client_id,"token":c.bearer_token})),
        ),
        Ok(Err(e)) if e.to_string() == "retry later" => error_reply(
            StatusCode::TOO_MANY_REQUESTS,
            "Please wait before trying again",
        ),
        _ => error_reply(
            StatusCode::UNAUTHORIZED,
            "Invalid server password or server disabled",
        ),
    }
}
async fn remote_pair(
    AxumState(app): AxumState<AppState>,
    Json(body): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    match app
        .remote
        .access
        .exchange_as(
            body["secret"].as_str().unwrap_or(""),
            body["device"].as_str(),
        )
    {
        Ok(c) => (
            StatusCode::OK,
            Json(serde_json::json!({"client_id":c.client_id,"token":c.bearer_token})),
        ),
        Err(_) => error_reply(
            StatusCode::UNAUTHORIZED,
            "invalid or expired pairing secret",
        ),
    }
}
/// Lets a joined device ask whether the host still knows it.
async fn remote_device(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, Json<serde_json::Value>) {
    if !app.remote.access.is_enabled() {
        return error_reply(StatusCode::SERVICE_UNAVAILABLE, "remote access disabled");
    }
    match remote_token(&app, &headers).and_then(|t| app.remote.access.authenticate(t)) {
        Some(id) => (StatusCode::OK, Json(serde_json::json!({"client_id":id}))),
        None => error_reply(StatusCode::UNAUTHORIZED, "unknown device"),
    }
}
/// Routes every audience shares: the mixer socket and the recorder API.
fn client_routes() -> Router<AppState> {
    Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/recorder/v1/state", get(recorder_state))
        .route("/api/recorder/v1/devices", get(recorder_devices))
        .route(
            "/api/recorder/v1/devices/refresh",
            axum::routing::post(recorder_refresh_devices),
        )
        .route("/api/recorder/v1/takes", get(recorder_takes))
        .route(
            "/api/recorder/v1/inspect",
            axum::routing::post(recorder_inspect),
        )
        .route(
            "/api/recorder/v1/check",
            axum::routing::post(recorder_check),
        )
        .route("/api/recorder/v1/mix", axum::routing::post(recorder_mix))
        .route(
            "/api/recorder/v1/report",
            axum::routing::post(take_reports::recorder_report),
        )
        .route(
            "/api/recorder/v1/waveform",
            axum::routing::post(recorder_waveform),
        )
        .route(
            "/api/recorder/v1/command",
            // Each is kept for some minutes with its answer.
            axum::routing::post(recorder_command)
                .layer(axum::extract::DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/api/recorder/v1/plugins", get(plugins::state))
        .route(
            "/api/recorder/v1/plugins/command",
            axum::routing::post(plugins::command),
        )
}
fn remote_router(app: AppState) -> Router {
    Router::new()
        .route("/connect", get(remote_connect_info).post(remote_connect))
        .route("/pair", axum::routing::post(remote_pair))
        .route("/device", get(remote_device))
        .merge(client_routes())
        .with_state(app)
}

/// Accept loop with MR1 socket options (see `configure_accepted`).
///
/// `axum::serve` applies the same `TCP_NODELAY` via `.tcp_nodelay(true)`,
/// but its accept path is not unit-testable from here; this loop keeps the
/// option-setting in `configure_accepted`, covered by
/// `accepted_socket_has_nodelay` below. Otherwise identical behaviour:
/// HTTP/1 + upgrades, one task per connection.
async fn serve_loop(
    listener: tokio::net::TcpListener,
    app: Router,
    shutdown: Arc<tokio::sync::Notify>,
) -> std::io::Result<()> {
    let (drain, draining) = tokio::sync::watch::channel(false);
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            result = listener.accept() => result,
            _ = shutdown.notified() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => continue,
        };
        let (stream, _peer) = match accepted {
            Ok(v) => v,
            Err(e) => {
                eprintln!("openfader-serve: accept error: {e:#}; continuing");
                // Without a free socket it would fail again at once.
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionRefused
                ) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                continue;
            }
        };
        if let Err(e) = configure_accepted(&stream) {
            eprintln!("openfader-serve: TCP_NODELAY failed: {e:#}");
        }
        let svc = TowerToHyperService::new(app.clone());
        let mut draining = draining.clone();
        connections.spawn(async move {
            let io = TokioIo::new(stream);
            let builder = Builder::new(TokioExecutor::new());
            let connection = builder.serve_connection_with_upgrades(io, svc);
            tokio::pin!(connection);
            let result = tokio::select! {
                result = &mut connection => result,
                _ = draining.changed() => {
                    connection.as_mut().graceful_shutdown();
                    connection.await
                }
            };
            if let Err(e) = result {
                eprintln!("openfader-serve: connection error: {e:#}");
            }
        });
    }
    drop(listener);
    // The shutdown handler notifies before its HTTP response is flushed.
    // Drain responses before main drops the runtime; otherwise Windows resets
    // the socket and the GUI interprets the successful quit as a failure.
    let _ = drain.send(true);
    if tokio::time::timeout(Duration::from_secs(2), async {
        while connections.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        connections.abort_all();
        while connections.join_next().await.is_some() {}
    }
    Ok(())
}

/// Serve the API + static UI until the listener errors or the future is
/// dropped (tests abort the spawned task).
pub async fn run(listener: tokio::net::TcpListener, opts: ServeOptions) -> anyhow::Result<()> {
    run_with_lock_ttl(listener, opts, LOCK_TTL).await
}

/// Production passes [`LOCK_TTL`] (60 s); tests pass a short TTL (e.g.
/// 200 ms) to cover expiry without waiting a minute.
pub async fn run_with_lock_ttl(
    listener: tokio::net::TcpListener,
    opts: ServeOptions,
    lock_ttl: Duration,
) -> anyhow::Result<()> {
    run_with_poll(listener, opts, lock_ttl, PARAM_POLL_INTERVAL).await
}

/// Production passes [`PARAM_POLL_INTERVAL`] (one driver query per 50 ms =
/// 20 queries/s total); tests pass a short interval (e.g. 1 ms) so a full
/// sweep finishes in milliseconds.
pub async fn run_with_poll(
    listener: tokio::net::TcpListener,
    opts: ServeOptions,
    lock_ttl: Duration,
    poll_interval: Duration,
) -> anyhow::Result<()> {
    run_with_full(listener, opts, lock_ttl, poll_interval, None, None).await
}

pub async fn run_with_full(
    listener: tokio::net::TcpListener,
    opts: ServeOptions,
    lock_ttl: Duration,
    poll_interval: Duration,
    poll_inflight: Option<usize>,
    data_dir: Option<PathBuf>,
) -> anyhow::Result<()> {
    use openfader_engine::{Engine, EngineConfig};

    let local = listener.local_addr()?;
    anyhow::ensure!(
        (opts.web_port.is_none() && opts.app_port.is_none()) || local.ip().is_loopback(),
        "Remote hosting requires a loopback administration listener"
    );
    if opts.sim_only
        && (opts.driver != "sim"
            || opts.addr.is_some()
            || opts.data_dir.is_some()
            || data_dir.is_some())
    {
        anyhow::bail!(
            "--sim-only requires the sim driver, no mixer address, and an in-memory scene library"
        );
    }
    let preset = match opts.preset.as_deref() {
        None => None,
        Some(name) => Some(openfader_sim::SimPreset::parse(name).ok_or_else(|| {
            anyhow::anyhow!("unknown --preset {name:?} (want generic|xr18|dl32s|studio)")
        })?),
    };
    let remote_settings_dir = data_dir
        .clone()
        .or_else(|| opts.data_dir.clone())
        .or_else(recorder::data_dir);
    let engine = Engine::new(EngineConfig {
        lock_ttl,
        poll_interval,
        hydrate_on_connect: opts.hydrate_on_connect,
        preset,
        data_dir: data_dir.or(opts.data_dir),
        keep_addresses: opts.keep_addresses,
        poll_inflight: poll_inflight.or(opts.poll_inflight),
        scanner: None,
    });

    // Hardware may be unreachable at boot. Go on, and connect when it answers
    // unless a client chooses another connection first.
    if let Err(e) = engine.connect(&opts.driver, opts.addr.as_deref()).await {
        eprintln!(
            "openfader-serve: initial connect ({} @ {}) failed: {e:#}; \
             connecting as soon as the mixer answers",
            opts.driver,
            opts.addr.as_deref().unwrap_or("(default)"),
        );
        let (engine, driver, addr) = (engine.clone(), opts.driver.clone(), opts.addr.clone());
        tokio::spawn(async move { engine.connect_when_found(&driver, addr.as_deref()).await });
    }

    let static_dir = resolve_static_dir(opts.static_dir).map(Arc::new);
    match &static_dir {
        Some(dir) => eprintln!("openfader-serve: serving UI from {}", dir.display()),
        None => eprintln!("openfader-serve: no ui/ directory found; API only"),
    }
    let token = std::env::var("OPENFADER_RECORDER_TOKEN")
        .ok()
        .filter(|s| s.len() >= 32 && s.is_ascii());
    let token = if token.is_none() && (opts.web_port.is_some() || opts.app_port.is_some()) {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| anyhow::anyhow!("Could not initialize host credential: {e}"))?;
        Some(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
    } else {
        token
    };
    let recorder_token = if local.ip().is_loopback() {
        token.map(Arc::new)
    } else {
        None
    };
    let data = recorder_token.as_ref().and_then(|_| recorder::data_dir());
    let plugins = data.clone().map(plugins::Plugins::start);
    let recorder =
        data.map(|root| recorder::Recorder::start(root, engine.clone(), plugins.clone()));
    let desktop_instance = std::env::var("OPENFADER_DESKTOP_INSTANCE")
        .ok()
        .map(Arc::new);
    let shutdown = Arc::new(tokio::sync::Notify::new());
    let automation = recorder_token
        .as_ref()
        .map(|_| automation::Automation::start(engine.clone(), recorder.clone(), opts.sim_only));
    #[cfg(windows)]
    let _session_window = recorder
        .as_ref()
        .map(|recorder| {
            session_shutdown::SessionWindow::start_with_annotations(
                recorder.clone(),
                shutdown.clone(),
                automation
                    .as_ref()
                    .and_then(automation::Automation::annotation_service),
            )
        })
        .transpose()?;
    #[cfg(unix)]
    let _stop_signal = opts
        .end_on_signal
        .then(|| {
            session_shutdown::StopSignal::start(
                recorder.clone(),
                automation
                    .as_ref()
                    .and_then(automation::Automation::annotation_service),
                shutdown.clone(),
            )
        })
        .transpose()?;
    let access = {
        if let Some(root) = remote_settings_dir.as_ref() {
            // Without the desktop app nobody could give the rights.
            if desktop_instance.is_some() {
                remote_access::start_read_only(root)?;
            }
            remote_access::RemoteAccess::new(&remote_access::FileIdentity(
                root.join("remote-identity.json"),
            ))?
            .with_password_file(root.join("remote-password.json"))?
            .with_access_marker(root.join(remote_access::NEW_CLIENTS))?
            .with_devices_file(root.join("remote-devices.json"))?
        } else {
            remote_access::RemoteAccess::new(&MemoryIdentity::default())?
        }
    };
    let remote = Arc::new(RemoteHost {
        web_clients: std::sync::Mutex::new(access.browsers()),
        access,
        listener: tokio::sync::Mutex::new(None),
        web_listener: tokio::sync::Mutex::new(None),
        web_dir: web_host::resolve_dir(opts.web_dir.clone()),
        web_preferences: remote_settings_dir
            .as_ref()
            .filter(|_| desktop_instance.is_some())
            .map(|root| root.join("web-host.json")),
        web_startup_error: std::sync::Mutex::new(None),
        app_startup_error: std::sync::Mutex::new(None),
        // Only macOS requires authorization relayed from the desktop UI. ASIO
        // reports its own device access failures when the stream is opened.
        microphone_authorized: std::sync::atomic::AtomicBool::new(!cfg!(target_os = "macos")),
    });
    let app = Router::new()
        .route(
            "/api/remote/v1/{action}",
            get(remote_admin).post(remote_admin),
        )
        .merge(client_routes())
        .route("/healthz", get(health))
        .route("/api/automation/v1/state", get(automation::state))
        .route(
            "/api/automation/v1/snapshot-history",
            get(automation::snapshot_history),
        )
        .route(
            "/api/automation/v1/command",
            axum::routing::post(automation::command)
                .layer(axum::extract::DefaultBodyLimit::max(160 * 1024 * 1024)),
        )
        .route("/api/recorder/v1/host", get(desktop_host))
        .route(
            "/api/recorder/v1/shutdown",
            axum::routing::post(desktop_shutdown),
        )
        .route("/", get(static_root))
        .route("/{*path}", get(static_file));
    let state = AppState {
        engine,
        static_dir,
        sim_only: opts.sim_only,
        recorder,
        plugins: plugins.clone(),
        automation,
        recorder_token,
        desktop_instance,
        shutdown: shutdown.clone(),
        remote: remote.clone(),
        remote_audience: false,
        web_audience: false,
    };
    if let Some(password) = std::env::var_os("OPENFADER_SERVER_PASSWORD") {
        let password = password
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Server password is not valid Unicode"))?;
        // Setting it signs every device out.
        if !remote.access.is_password(password) {
            remote.access.set_password(password)?;
        }
    }
    if let Some(port) = opts.app_port {
        enable_app_listener(
            &state,
            &mut *remote.listener.lock().await,
            opts.app_bind,
            port,
        )
        .await
        .map_err(anyhow::Error::msg)?;
    }
    let mut waits = false;
    if opts.app_port.is_none() {
        let mut listener = remote.listener.lock().await;
        if let Err(error) = web_host::restore_app(&state, &mut listener).await {
            eprintln!("openfader-serve: {error}");
            *remote.app_startup_error.lock().unwrap() = Some(error);
            waits = true;
        }
    }
    if let Some(port) = opts.web_port {
        if let Err(error) = web_host::enable(&state, opts.web_bind, port).await {
            remote.access.close();
            stop_listener(remote.listener.lock().await.take()).await;
            return Err(anyhow::Error::msg(error));
        }
    }
    if opts.web_port.is_none() {
        if let Err(error) = web_host::restore(&state).await {
            eprintln!("openfader-serve: {error}");
            *remote.web_startup_error.lock().unwrap() = Some(error);
            waits = true;
        }
    }
    let restoring = (waits && opts.app_port.is_none() && opts.web_port.is_none())
        .then(|| tokio::spawn(web_host::keep_restoring(state.clone())));
    let saving = tokio::spawn({
        let remote = Arc::clone(&remote);
        async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let remote = Arc::clone(&remote);
                let _ = tokio::task::spawn_blocking(move || remote.access.save_again()).await;
            }
        }
    });
    let _awake = awake::watch(&state.engine, &remote);
    let reports = (state.recorder.clone())
        .map(|recorder| tokio::spawn(take_reports::keep_prepared(recorder)));
    let app = app.with_state(state.clone());

    eprintln!("openfader-serve: listening on http://{local} (ws://{local}/ws)");
    let result = serve_loop(listener, app, shutdown).await;
    if let Some(restoring) = restoring {
        restoring.abort();
        let _ = restoring.await;
    }
    saving.abort();
    if let Some(reports) = reports {
        reports.abort();
    }
    state.engine.save_prepared();
    remote.access.close();
    stop_listener(remote.web_listener.lock().await.take()).await;
    stop_listener(remote.listener.lock().await.take()).await;
    if let Some(plugins) = plugins {
        plugins.shut_down().await;
    }
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_flushes_response_before_server_returns() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shutdown = Arc::new(Notify::new());
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let router = Router::new().route(
            "/shutdown",
            axum::routing::post({
                let shutdown = shutdown.clone();
                let entered = entered.clone();
                let release = release.clone();
                move || {
                    let release = release.clone();
                    shutdown.notify_one();
                    entered.notify_one();
                    async move {
                        axum::body::Body::from_stream(futures::stream::once(async move {
                            release.notified().await;
                            Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                                b"{\"ok\":true}",
                            ))
                        }))
                    }
                }
            }),
        );
        let mut server = tokio::spawn(serve_loop(listener, router, shutdown));
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        client.write_all(b"POST /shutdown HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut server)
                .await
                .is_err(),
            "shutdown returned before the response body was available"
        );
        release.notify_one();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(String::from_utf8(response)
            .unwrap()
            .contains("{\"ok\":true}"));
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    /// The accept path sets TCP_NODELAY on the accepted stream (MR1):
    /// real loopback pair, real `configure_accepted`, real `getsockopt`.
    #[tokio::test]
    async fn accepted_socket_has_nodelay() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = tokio::spawn(async move { listener.accept().await.unwrap().0 });
        let _client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let stream = accepted.await.unwrap();
        configure_accepted(&stream).unwrap();
        assert!(
            socket2::SockRef::from(&stream).tcp_nodelay().unwrap(),
            "TCP_NODELAY must be set on accepted sockets"
        );
    }

    #[test]
    fn stats_json_shape() {
        let s = StatsSnapshot {
            meters_sent: 120,
            meters_dropped: 3,
            gr_sent: 40,
            gr_dropped: 1,
            spectrum_sent: 40,
            spectrum_dropped: 0,
            queue_depth: 2,
            binary: true,
        };
        let v: serde_json::Value = serde_json::from_str(&stats_json(&s)).unwrap();
        assert_eq!(v.get("type"), Some(&serde_json::json!("stats")));
        for key in [
            "meters_sent",
            "meters_dropped",
            "gr_sent",
            "gr_dropped",
            "spectrum_sent",
            "spectrum_dropped",
            "queue_depth",
        ] {
            assert!(
                v.get(key).and_then(serde_json::Value::as_u64).is_some(),
                "stats carries integer {key}: {v}"
            );
        }
        assert_eq!(v.get("binary"), Some(&serde_json::json!(true)));
    }

    #[test]
    fn stats_request_detection() {
        assert!(is_stats_request(r#"{"cmd":"stats"}"#));
        assert!(!is_stats_request(r#"{"cmd":"hello","binary_meters":true}"#));
        assert!(!is_stats_request(r#"{"cmd":"list_shows"}"#));
        assert!(!is_stats_request("not json"));
    }

    /// Latest-only slots (MR1): a second meter-class frame replaces the
    /// first (drop counted); control stays FIFO and reliable; the sender
    /// drains control first, then one stream frame per pass.
    /// R2 taps slots: one latest-only slot per tap id (replacement counts
    /// into the meters drop counter, the `stats` shape is pinned), and
    /// taps frames go binary (type 3) only for taps-negotiated clients.
    #[test]
    fn outbox_taps_latest_only_and_binary() {
        use openfader_engine::protocol::BIN_TYPE_TAPS;
        use openfader_engine::Event;
        let engine = openfader_engine::Engine::new(openfader_engine::EngineConfig::default());
        let mut o = Outbox::default();
        let shared = openfader_engine::SharedEvent::new;
        o.store(shared(Event::Taps {
            tap: "in".into(),
            levels: vec![0.1],
        }));
        o.store(shared(Event::Taps {
            tap: "post".into(),
            levels: vec![0.2],
        }));
        assert_eq!(o.queue_depth(), 2);
        o.store(shared(Event::Taps {
            tap: "in".into(),
            levels: vec![0.3],
        }));
        assert_eq!(o.meters_dropped, 1);
        assert_eq!(o.queue_depth(), 2);
        // JSON by default…
        let (msg, kind) = o.take_next(&engine).unwrap();
        assert!(matches!(kind, StreamKind::Meters));
        assert!(matches!(msg, Message::Text(_)));
        // …binary type 3 once the client negotiated taps.
        o.taps_binary = true;
        o.store(shared(Event::Taps {
            tap: "gr_comp".into(),
            levels: vec![6.0],
        }));
        // Drain remaining queued taps first (per-tap slots are unordered).
        while o.taps.len() > 1 {
            let _ = o.take_next(&engine).unwrap();
        }
        let (msg, _) = o.take_next(&engine).unwrap();
        match msg {
            Message::Binary(bytes) => assert_eq!(bytes[0], BIN_TYPE_TAPS),
            Message::Text(_) => panic!("taps-negotiated client gets binary taps"),
            _ => panic!("unexpected control frame kind"),
        }
        o.mark_sent(StreamKind::Meters);
        let snap = o.snapshot();
        assert_eq!(snap.queue_depth, 0);
    }

    #[test]
    fn outbox_latest_only_slots() {
        use openfader_engine::Event;
        let engine = openfader_engine::Engine::new(openfader_engine::EngineConfig::default());
        let mut o = Outbox::default();
        let shared = openfader_engine::SharedEvent::new;
        // Two meter frames with no take in between: one drop.
        o.store(shared(Event::Meters { levels: vec![0.1] }));
        o.store(shared(Event::Meters { levels: vec![0.2] }));
        assert_eq!(o.meters_dropped, 1);
        assert_eq!(o.queue_depth(), 1);
        // Per-channel spectrum/gr slots are independent per channel.
        o.store(shared(Event::Spectrum {
            ch: 3,
            bins: vec![],
        }));
        o.store(shared(Event::Gr {
            ch: 3,
            gate: 1.0,
            comp: 0.0,
        }));
        assert_eq!(o.queue_depth(), 3);
        o.store(shared(Event::Spectrum {
            ch: 3,
            bins: vec![],
        }));
        assert_eq!(o.spectrum_dropped, 1);
        o.store(shared(Event::Gr {
            ch: 4,
            gate: 0.0,
            comp: 0.0,
        }));
        assert_eq!(o.gr_dropped, 0, "other channels do not collide");
        // Control first, then streams; marks advance the sent counters.
        o.store(shared(Event::You {
            id: "client-1".into(),
        }));
        let (first, kind) = o.take_next(&engine).unwrap();
        assert!(matches!(kind, StreamKind::Control));
        assert!(matches!(first, Message::Text(_)));
        let (_, kind) = o.take_next(&engine).unwrap();
        assert!(matches!(kind, StreamKind::Meters));
        o.mark_sent(kind);
        assert_eq!(o.meters_sent, 1);
        let snap = o.snapshot();
        assert_eq!(snap.queue_depth, 3, "spectrum(3) + gr(3,4) remain");
    }
}

#[cfg(test)]
mod remote_router_tests {
    use super::*;
    use futures::StreamExt;
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
    use tokio_rustls::rustls::{
        pki_types::{CertificateDer, ServerName},
        ClientConfig, RootCertStore,
    };
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    const MASTER: &str = "01234567890123456789012345678901";
    async fn request<S: AsyncRead + AsyncWrite + Unpin>(
        mut stream: S,
        method: &str,
        path: &str,
        token: &str,
        body: &str,
    ) -> (u16, serde_json::Value) {
        let body = if body.is_empty() { "{}" } else { body };
        let req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut data = Vec::new();
        // Password verification runs the real KDF, including on slower debug builds.
        tokio::time::timeout(Duration::from_secs(30), stream.read_to_end(&mut data))
            .await
            .unwrap_or_else(|_| panic!("timed out reading {method} {path}"))
            .expect("read HTTP response");
        let text = String::from_utf8(data).unwrap();
        let (headers, body) = text.split_once("\r\n\r\n").unwrap();
        (
            headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
            serde_json::from_str(body).unwrap_or_else(|_| panic!("invalid response: {text:?}")),
        )
    }
    async fn tls(
        addr: std::net::SocketAddr,
        identity: &remote_access::TlsIdentity,
    ) -> tokio_rustls::client::TlsStream<tokio::net::TcpStream> {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from(identity.certificate_der.clone()))
            .unwrap();
        let config = ClientConfig::builder_with_provider(remote_listener::crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(
                ServerName::try_from("localhost").unwrap(),
                tokio::net::TcpStream::connect(addr).await.unwrap(),
            )
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn native_startup_listener_uses_shared_optional_password() {
        let root = std::env::temp_dir().join(format!(
            "openfader-native-startup-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let remote = Arc::new(RemoteHost {
            access: remote_access::RemoteAccess::new(&MemoryIdentity::default())
                .unwrap()
                .with_password_file(root.join("password.json"))
                .unwrap(),
            listener: Mutex::new(None),
            web_listener: Mutex::new(None),
            web_clients: std::sync::Mutex::new(Default::default()),
            web_dir: None,
            web_preferences: None,
            web_startup_error: std::sync::Mutex::new(None),
            app_startup_error: std::sync::Mutex::new(None),
            microphone_authorized: std::sync::atomic::AtomicBool::new(false),
        });
        let app = AppState {
            engine: openfader_engine::Engine::new(Default::default()),
            static_dir: None,
            sim_only: true,
            recorder: None,
            plugins: None,
            automation: None,
            recorder_token: Some(Arc::new(MASTER.into())),
            desktop_instance: None,
            shutdown: Arc::new(Notify::new()),
            remote: remote.clone(),
            remote_audience: false,
            web_audience: false,
        };
        enable_app_listener(
            &app,
            &mut *remote.listener.lock().await,
            "127.0.0.1".parse().unwrap(),
            0,
        )
        .await
        .unwrap();
        let addr = remote.listener.lock().await.as_ref().unwrap().0;
        let identity = remote.access.tls_identity().clone();
        let no_password = request(tls(addr, &identity).await, "POST", "/connect", "", "{}").await;
        assert_eq!(no_password.0, 200);
        let original = no_password.1["token"].as_str().unwrap();
        assert!(remote.access.authenticate(original).is_some());
        remote
            .access
            .set_password("native-startup-fixture")
            .unwrap();
        assert!(remote.access.authenticate(original).is_none());
        assert_eq!(
            request(tls(addr, &identity).await, "GET", "/connect", "", "")
                .await
                .1["password_required"],
            true
        );
        assert_eq!(
            request(tls(addr, &identity).await, "POST", "/connect", "", "{}")
                .await
                .0,
            401
        );
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(
            request(
                tls(addr, &identity).await,
                "POST",
                "/connect",
                "",
                r#"{"password":"native-startup-fixture"}"#
            )
            .await
            .0,
            200
        );
        remote.access.set_enabled(false);
        if let Some((_, stop, task)) = remote.listener.lock().await.take() {
            let _ = stop.send(());
            task.await.unwrap();
        }
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn remote_host_routes_and_lifecycle() {
        let engine = openfader_engine::Engine::new(Default::default());
        engine.connect("sim", None).await.unwrap();
        let root =
            std::env::temp_dir().join(format!("openfader-remote-test-{}", std::process::id()));
        let remote = Arc::new(RemoteHost {
            access: remote_access::RemoteAccess::new(&MemoryIdentity::default()).unwrap(),
            listener: tokio::sync::Mutex::new(None),
            web_listener: tokio::sync::Mutex::new(None),
            web_clients: std::sync::Mutex::new(Default::default()),
            web_dir: None,
            web_preferences: None,
            web_startup_error: std::sync::Mutex::new(None),
            app_startup_error: std::sync::Mutex::new(None),
            microphone_authorized: std::sync::atomic::AtomicBool::new(false),
        });
        let app = AppState {
            sim_only: true,
            recorder: Some(recorder::Recorder::start(
                root.clone(),
                engine.clone(),
                None,
            )),
            plugins: None,
            automation: None,
            engine,
            static_dir: None,
            recorder_token: Some(Arc::new(MASTER.into())),
            desktop_instance: None,
            shutdown: Arc::new(tokio::sync::Notify::new()),
            remote: remote.clone(),
            remote_audience: false,
            web_audience: false,
        };
        let router = Router::new()
            .route(
                "/api/remote/v1/{action}",
                get(remote_admin).post(remote_admin),
            )
            .route("/api/recorder/v1/state", get(recorder_state))
            .with_state(app);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        async fn local_req(
            addr: std::net::SocketAddr,
            method: &str,
            path: &str,
            token: &str,
            body: &str,
        ) -> (u16, serde_json::Value) {
            request(
                tokio::net::TcpStream::connect(addr).await.unwrap(),
                method,
                path,
                token,
                body,
            )
            .await
        }
        let status = local_req(local, "GET", "/api/remote/v1/status", MASTER, "")
            .await
            .1;
        assert_eq!(status["enabled"], false);
        assert_eq!(
            local_req(local, "POST", "/api/remote/v1/pairing", MASTER, "{}")
                .await
                .0,
            409
        );
        let enabled = local_req(
            local,
            "POST",
            "/api/remote/v1/enable",
            MASTER,
            r#"{"ip":"127.0.0.1"}"#,
        )
        .await
        .1;
        let addr =
            std::net::SocketAddr::from(([127, 0, 0, 1], enabled["port"].as_u64().unwrap() as u16));
        let identity = remote.access.tls_identity().clone();
        let pairing = local_req(local, "POST", "/api/remote/v1/pairing", MASTER, "{}")
            .await
            .1;
        let body = serde_json::json!({"secret":pairing["secret"]}).to_string();
        let (code, credentials) =
            request(tls(addr, &identity).await, "POST", "/pair", "", &body).await;
        assert_eq!(code, 200);
        assert_eq!(
            request(tls(addr, &identity).await, "POST", "/pair", "", &body)
                .await
                .0,
            401
        );
        let token = credentials["token"].as_str().unwrap();
        assert_eq!(
            local_req(local, "GET", "/api/remote/v1/status", token, "")
                .await
                .0,
            401
        );
        assert_eq!(
            request(
                tls(addr, &identity).await,
                "GET",
                "/api/recorder/v1/state",
                MASTER,
                ""
            )
            .await
            .0,
            401
        );
        let start = r#"{"request_id":"permission-test","action":"start_recording","args":{}}"#;
        let denied = request(
            tls(addr, &identity).await,
            "POST",
            "/api/recorder/v1/command",
            token,
            start,
        )
        .await;
        assert_eq!(
            denied.1["error"],
            "Allow microphone access in OpenFader on the computer"
        );
        assert_eq!(
            local_req(
                local,
                "POST",
                "/api/remote/v1/microphone",
                token,
                r#"{"authorized":true}"#
            )
            .await
            .0,
            401
        );
        assert_eq!(
            local_req(
                local,
                "POST",
                "/api/remote/v1/microphone",
                MASTER,
                r#"{"authorized":true}"#
            )
            .await
            .1["authorized"],
            true
        );
        let accepted = request(
            tls(addr, &identity).await,
            "POST",
            "/api/recorder/v1/command",
            token,
            start,
        )
        .await;
        assert_ne!(
            accepted.1["error"],
            "Allow microphone access in OpenFader on the computer"
        );
        // Capture mapping is populated asynchronously. Compare both routes
        // after the simulator's input names have arrived.
        let local_state = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let state = local_req(local, "GET", "/api/recorder/v1/state", MASTER, "").await;
                assert_eq!(state.0, 200);
                if state.1["mixer_input_names"].is_object() {
                    break state;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("simulator capture mapping did not arrive");
        let remote_state = request(
            tls(addr, &identity).await,
            "GET",
            "/api/recorder/v1/state",
            token,
            "",
        )
        .await;
        // The recorder lists monitor outputs in the background, so this field
        // can legitimately change between the two reads (for example when the
        // capture helper is not installed on the machine running the test).
        let settled = |mut state: (u16, serde_json::Value)| {
            if let Some(object) = state.1.as_object_mut() {
                object.remove("monitor_outputs_error");
                // Free space is sampled from the live filesystem.
                object.remove("disk_free_bytes");
            }
            state
        };
        assert_eq!(settled(local_state), settled(remote_state.clone()));
        assert_eq!(remote_state.0, 200);
        let mut master_req = "wss://localhost/ws".into_client_request().unwrap();
        master_req
            .headers_mut()
            .insert("Authorization", format!("Bearer {MASTER}").parse().unwrap());
        assert!(
            tokio_tungstenite::client_async(master_req, tls(addr, &identity).await)
                .await
                .is_err()
        );
        let mut req = "wss://localhost/ws".into_client_request().unwrap();
        req.headers_mut()
            .insert("Authorization", format!("Bearer {token}").parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::client_async(req, tls(addr, &identity).await)
            .await
            .unwrap();
        let clients = local_req(local, "GET", "/api/remote/v1/clients", MASTER, "")
            .await
            .1;
        assert!(clients["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == &credentials["client_id"]));
        let revoke = serde_json::json!({"client_id":credentials["client_id"]}).to_string();
        assert_eq!(
            local_req(local, "POST", "/api/remote/v1/revoke", MASTER, &revoke)
                .await
                .1["revoked"],
            true
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(msg)) = ws.next().await {
                if msg.is_close() {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(
            request(
                tls(addr, &identity).await,
                "GET",
                "/api/recorder/v1/state",
                token,
                ""
            )
            .await
            .0,
            401
        );
        assert_eq!(
            local_req(local, "POST", "/api/remote/v1/disable", MASTER, "{}")
                .await
                .1["enabled"],
            false
        );
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        let again = local_req(
            local,
            "POST",
            "/api/remote/v1/enable",
            MASTER,
            r#"{"ip":"127.0.0.1"}"#,
        )
        .await
        .1;
        assert_eq!(again["enabled"], true);
        let addr2 =
            std::net::SocketAddr::from(([127, 0, 0, 1], again["port"].as_u64().unwrap() as u16));
        let pairing2 = local_req(local, "POST", "/api/remote/v1/pairing", MASTER, "{}")
            .await
            .1;
        let body2 = serde_json::json!({"secret":pairing2["secret"]}).to_string();
        let credential2 = request(tls(addr2, &identity).await, "POST", "/pair", "", &body2)
            .await
            .1;
        let mut req2 = "wss://localhost/ws".into_client_request().unwrap();
        req2.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", credential2["token"].as_str().unwrap())
                .parse()
                .unwrap(),
        );
        let (mut ws2, _) = tokio_tungstenite::client_async(req2, tls(addr2, &identity).await)
            .await
            .unwrap();

        local_req(local, "POST", "/api/remote/v1/disable", MASTER, "{}").await;
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(msg)) = ws2.next().await {
                if msg.is_close() {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(tokio::net::TcpStream::connect(addr2).await.is_err());
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(root);
    }
}
