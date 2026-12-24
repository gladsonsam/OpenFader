//! Session ownership, pending requests, push stores, and initialization.

use super::*;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, oneshot, Mutex};
use tokio::task::JoinHandle;

mod controls;
mod device;
mod diagnostics;
pub use diagnostics::ReceivedState;
mod files;
mod receive;
mod values;

use receive::{rx_loop, send_frame};

#[derive(Debug)]
struct RequestFailed(String);

impl std::fmt::Display for RequestFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "mixer request failed: {}", self.0)
    }
}

impl std::error::Error for RequestFailed {}

type PendingResult = Result<Message, RequestFailed>;

#[derive(Clone, Copy)]
struct ValueRead {
    start: u32,
    count: u32,
    value_type: u8,
}

impl ValueRead {
    fn request(command: Command, body: &[u8]) -> Option<Self> {
        if command != Command::ShowStatus || body.len() != 8 {
            return None;
        }
        let start = u32::from_be_bytes(body[..4].try_into().ok()?);
        let meta = u32::from_be_bytes(body[4..].try_into().ok()?);
        let count = meta >> 16;
        let value_type = (meta >> 8) as u8;
        ((1..=65535).contains(&start)
            && count > 0
            && start.checked_add(count - 1).is_some_and(|end| end <= 65535)
            && matches!(value_type, VALUE_TYPE_PARAM | VALUE_TYPE_MUTE_GROUP)
            && meta == ((count << 16) | (u32::from(value_type) << 8)))
            .then_some(Self {
                start,
                count,
                value_type,
            })
    }

    fn validate(&self, message: &Message) -> bool {
        message.msg_type == MessageType::Response
            && message.command == Command::ShowStatus
            && message.body.len() == (self.count as usize + 2) * 4
            && message.body[..8] == build_read_request(self.start, self.count, self.value_type)
    }
}

struct PendingRequest {
    tx: oneshot::Sender<PendingResult>,
    value_read: Option<ValueRead>,
    show_info: bool,
}

/// Push caches shared between the session struct and its rx task.
/// Value words with own-write provenance under ONE lock (R2 TOCTOU fix):
/// the cached word and its pending mark update/read atomically, so a
/// verified reader can never observe our own just-written value with the
/// pending mark absent, and a write can never interleave between another
/// thread's provenance check and value read. Push ingest clears pending in
/// the same critical section it inserts desk values. No second connection,
/// no invented wire fields, provenance only, values unchanged.
#[derive(Default)]
struct ValueStore {
    observed: HashMap<u32, (u32, u64, u64)>,
    sequence: u64,
    values: HashMap<u32, u32>,
    pending: HashSet<u32>,
}

impl ValueStore {
    /// Cache an acknowledged own write as accepted-but-unverified.
    fn record_own_write(&mut self, address: u32, raw: u32) {
        self.values.insert(address, raw);
        self.pending.insert(address);
    }

    /// Desk-observed `(raw, revision, receipt)`, withheld while own-write pending.
    fn verified(&self, address: &u32) -> Option<(u32, u64, u64)> {
        if self.pending.contains(address) {
            return None;
        }
        self.observed.get(address).copied()
    }

    /// Cached word, withheld while own-write pending.
    fn verified_raw(&self, address: u32) -> Option<u32> {
        if self.pending.contains(&address) {
            return None;
        }
        self.values.get(&address).copied()
    }

    /// All-or-nothing verified capture of `addresses` under one lock.
    fn verified_snapshot(&self, addresses: &[u32]) -> Option<Vec<(u32, u64, u64)>> {
        addresses.iter().map(|a| self.verified(a)).collect()
    }
}

/// Channel-name slots with own-write provenance under ONE lock (same
/// atomicity contract as [`ValueStore`]).
#[derive(Default)]
struct NameStore {
    observed: HashMap<u32, (String, u64, u64)>,
    sequence: u64,
    received: HashMap<u32, String>,
    names: HashMap<u32, String>,
    pending: HashSet<u32>,
}

type ValueAdmission = dyn Fn(u8, u32, &[u32]) -> bool + Send + Sync;

struct Caches {
    silence: Arc<crate::edit::Silence>,
    value_admission: StdMutex<Option<Arc<ValueAdmission>>>,
    values: StdMutex<ValueStore>,
    type2_values: StdMutex<ValueStore>,
    names: StdMutex<NameStore>,
    extra_values: StdMutex<std::collections::BTreeMap<(u8, u32), u32>>,
    meter_blocks: StdMutex<std::collections::BTreeMap<u32, ValueBlock>>,
    info_frames: StdMutex<std::collections::BTreeMap<(u8, u8, u32), Message>>,
    snapshot_names: StdMutex<HashMap<u32, String>>,
    /// Push-only native snapshot record (verified desk evidence): written
    /// EXCLUSIVELY by the receive loop when a genuine desk snapshot push
    /// (recall relay / rename relay) arrives. Own writes never touch it, so
    /// no readback path can mistake our own optimism for desk confirmation.
    /// A fresh session starts empty (a new connect means a new `Caches`), so
    /// stale desks never survive a session change.
    snapshot_names_pushed: StdMutex<HashMap<u32, String>>,
    current_snapshot_pushed: StdMutex<Option<u32>>,
    snapshot_history: StdMutex<openfader_core::snapshot_history::SnapshotHistory>,
    snapshot_history_tx: tokio::sync::watch::Sender<u64>,
    verified_snapshot_names: StdMutex<openfader_core::snapshot_history::SnapshotNames>,
    /// Own-write provenance: words/slots whose cached entry came from a
    /// local `write_*`/`set_channel_name` instead of a desk push live in the
    /// same [`ValueStore`]/[`NameStore`] lock as the value itself (see the
    /// store docs). The mixer never echoes our own writes back, so a desk
    /// push covering the address (someone else moved the same leaf, or a
    /// fresh bulk) is the only thing that clears an entry. Until then the
    /// word is accepted-but-unverified and the `*_verified` accessors
    /// withhold it, so no readback path can mistake our own optimism for
    /// desk confirmation.
    push_tx: broadcast::Sender<PushEvent>,
}

/// Desk-originated push, emitted for every inbound value/name/snapshot
/// frame: the mixer's unprompted requests, its broadcasts, AND our own
/// query replies (the desk relays state to every client alike). Drivers
/// decode these into `ParamUpdate`s; the engine dedups them against its
/// cache, so own-write echoes converge instead of looping.
#[derive(Clone, Debug)]
pub enum PushEvent {
    /// One `ChannelValues` block: `value_type` 5 = params, 2 = mute-group
    /// masters, 1 = meters (BE-f32 dB; the DL32S driver decodes the first
    /// 32 words as input meters, other drivers skip it).
    Values {
        value_type: u8,
        start: u32,
        raws: Vec<u32>,
    },
    /// One `ChannelNames` table (`(slot, name)` pairs, 1-based slots).
    Names { pairs: Vec<(u32, String)> },
    /// Snapshot recall relay (desk state changed wholesale, the poller
    /// converges; drivers do not fan this out as strip updates).
    SnapshotRecall(u32),
    /// Snapshot slot rename relay.
    SnapshotRename { slot: u32, name: String },
    /// A pushed block that the provider schema refused. Its words are
    /// unconfirmed until they are read again.
    Rejected {
        value_type: u8,
        start: u32,
        count: u32,
    },
}

impl Caches {
    fn fresh() -> Self {
        let (push_tx, _) = broadcast::channel(256);
        let history =
            openfader_core::snapshot_history::SnapshotHistory::new("mackie-native-snapshot", 4096);
        let names =
            openfader_core::snapshot_history::SnapshotNames::new(history.cursor().source_id);
        Self {
            silence: Arc::default(),
            value_admission: StdMutex::default(),
            values: StdMutex::default(),
            type2_values: StdMutex::default(),
            extra_values: StdMutex::default(),
            meter_blocks: StdMutex::default(),
            info_frames: StdMutex::default(),
            names: StdMutex::default(),
            snapshot_names: StdMutex::default(),
            snapshot_names_pushed: StdMutex::default(),
            current_snapshot_pushed: StdMutex::default(),
            snapshot_history: StdMutex::new(history),
            verified_snapshot_names: StdMutex::new(names),
            snapshot_history_tx: tokio::sync::watch::channel(0).0,
            push_tx,
        }
    }

    fn clear_pushed_snapshot_names(&self) {
        self.snapshot_names_pushed
            .lock()
            .expect("snapshot names poisoned")
            .clear();
    }
}

/// Cloneable, read-only access to transport-received parameter evidence.
/// Reads never wait for a driver's session lock or its delayed push consumer.
#[derive(Clone)]
pub struct MackieValueCache {
    caches: Arc<Caches>,
}

/// Receipt baseline bound to the transport cache that created it.
pub struct ValueReceiptBarrier {
    caches: Arc<Caches>,
    sequence: u64,
}

impl std::fmt::Debug for MackieValueCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MackieValueCache").finish_non_exhaustive()
    }
}

impl MackieValueCache {
    /// Capture the receive baseline before issuing a read-only request.
    pub fn receipt_barrier(&self) -> ValueReceiptBarrier {
        let sequence = self
            .caches
            .values
            .lock()
            .expect("value cache poisoned")
            .sequence;
        ValueReceiptBarrier {
            caches: self.caches.clone(),
            sequence,
        }
    }

    /// Return all values received since the barrier, or the missing addresses.
    /// A barrier from another session cannot establish freshness.
    pub fn received_since(
        &self,
        barrier: &ValueReceiptBarrier,
        addresses: &[u32],
    ) -> Result<Vec<(u32, u64, u64)>, Vec<u32>> {
        if !Arc::ptr_eq(&self.caches, &barrier.caches) {
            return Err(addresses.to_vec());
        }
        let store = self.caches.values.lock().expect("value cache poisoned");
        let mut missing = Vec::new();
        let mut values = Vec::with_capacity(addresses.len());
        for address in addresses {
            match store.verified(address) {
                Some(value) if value.2 > barrier.sequence => values.push(value),
                _ => missing.push(*address),
            }
        }
        if missing.is_empty() {
            Ok(values)
        } else {
            Err(missing)
        }
    }
    pub fn verified_snapshot(&self, addresses: &[u32]) -> Option<Vec<(u32, u64, u64)>> {
        self.caches.values.lock().ok()?.verified_snapshot(addresses)
    }
    /// Same-session type-2 evidence; ACKs cannot establish verification.
    pub fn verified_type2_snapshot(&self, addresses: &[u32]) -> Option<Vec<(u32, u64, u64)>> {
        self.caches
            .type2_values
            .lock()
            .ok()?
            .verified_snapshot(addresses)
    }

    /// Name evidence preserves known blanks and observed ABA revisions.
    /// Optimistic renames never advance these desk-received witnesses.
    pub fn verified_names(&self, slots: &[u32]) -> Option<Vec<(String, u64, u64)>> {
        let store = self.caches.names.lock().ok()?;
        slots
            .iter()
            .map(|slot| {
                (!store.pending.contains(slot))
                    .then(|| store.observed.get(slot).cloned())
                    .flatten()
            })
            .collect()
    }

    /// Receive baselines for an independent complete refresh after acceptance.
    pub fn receipt_sequences(&self) -> (u64, u64, u64) {
        let parameters = self
            .caches
            .values
            .lock()
            .expect("value cache poisoned")
            .sequence;
        let globals = self
            .caches
            .type2_values
            .lock()
            .expect("global cache poisoned")
            .sequence;
        let names = self
            .caches
            .names
            .lock()
            .expect("name cache poisoned")
            .sequence;
        (parameters, globals, names)
    }

    /// Value, observed-change revision, receipt sequence; own ACKs are withheld.
    /// Revisions describe received transitions, not invisible/same-value peers.
    pub fn verified(&self, address: u32) -> Option<(u32, u64, u64)> {
        self.caches.values.lock().ok()?.verified(&address)
    }
}

/// The sending half of the connection. Empty once it was cut.
struct WriteLane(Option<OwnedWriteHalf>);

impl WriteLane {
    fn open(&mut self) -> std::io::Result<&mut OwnedWriteHalf> {
        self.0
            .as_mut()
            .ok_or_else(|| std::io::ErrorKind::NotConnected.into())
    }

    async fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.open()?.write_all(bytes).await
    }

    async fn flush(&mut self) -> std::io::Result<()> {
        self.open()?.flush().await
    }
}

/// Live Mackie TCP session. Cloneable via Arc internals through `&self`
/// methods, mirroring [`crate::session::OscSession`].
pub struct MackieSession {
    // File operations share a device-side handle; never interleave transfers.
    file_lane: Mutex<()>,
    write: Arc<Mutex<WriteLane>>,
    seq: StdMutex<u8>,
    pending: Arc<StdMutex<HashMap<u8, PendingRequest>>>,
    caches: Arc<Caches>,
    rx_task: JoinHandle<()>,
    keepalive_task: JoinHandle<()>,
}

impl MackieSession {
    /// Connect to `host[:port]` (default port 50001) and run the init
    /// handshake. Resolves via the shared [`crate::session::resolve_peer`].
    /// The dial itself is bounded by [`DIAL_TIMEOUT`]: without it a
    /// blackhole relay leg hangs the connect on OS SYN retries.
    pub async fn connect(addr: &str) -> anyhow::Result<Self> {
        let peer: SocketAddr = crate::session::resolve_peer(addr, DEFAULT_PORT)?;
        let stream = tokio::time::timeout(DIAL_TIMEOUT, TcpStream::connect(peer))
            .await
            .map_err(|_| anyhow::anyhow!("connect to {peer} timed out after {DIAL_TIMEOUT:?}"))??;
        stream.set_nodelay(true)?;
        let (read, write) = stream.into_split();
        let pending: Arc<StdMutex<HashMap<u8, PendingRequest>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        let caches = Arc::new(Caches::fresh());
        let write = Arc::new(Mutex::new(WriteLane(Some(write))));

        let rx_task = {
            let write = write.clone();
            let pending = pending.clone();
            let caches = caches.clone();
            tokio::spawn(async move { rx_loop(read, write, pending, caches).await })
        };

        let keepalive_task = {
            let write = write.clone();
            tokio::spawn(async move {
                let mut ticker = crate::session::keepalive_ticker(KEEPALIVE_INTERVAL);
                loop {
                    ticker.tick().await;
                    if send_frame(&write, 0, MessageType::Request, Command::KeepAlive, vec![])
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            })
        };

        let this = Self {
            file_lane: Mutex::new(()),
            write,
            seq: StdMutex::new(0),
            pending,
            caches,
            rx_task,
            keepalive_task,
        };
        this.initialize().await?;
        Ok(this)
    }

    /// Install provider-owned typed admission before publishing a session.
    /// Rejected native payloads cannot advance evidence and remain unavailable
    /// until a later admitted receive covers their complete addresses.
    pub fn set_value_admission(
        &self,
        admission: impl Fn(u8, u32, &[u32]) -> bool + Send + Sync + 'static,
    ) {
        *self
            .caches
            .value_admission
            .lock()
            .expect("value admission poisoned") = Some(Arc::new(admission));
        for store in [&self.caches.values, &self.caches.type2_values] {
            let mut store = store.lock().expect("value cache poisoned");
            let addresses = store.values.keys().copied().collect::<Vec<_>>();
            store.pending.extend(addresses);
        }
    }

    /// Best-effort shutdown: stop the background tasks. Also runs on drop.
    pub fn close(&self) {
        self.shutdown("session closed");
    }

    /// Close without delivering what the mixer has not received yet.
    async fn cut(&self) {
        if let Some(lane) = self.write.lock().await.0.take() {
            if let Err(error) = lane.as_ref().set_zero_linger() {
                openfader_core::diagnostic!("connection cut without discarding its data: {error}");
            }
            lane.forget();
        }
        self.shutdown("connection cut");
    }

    fn shutdown(&self, reason: &str) {
        self.rx_task.abort();
        self.keepalive_task.abort();
        fail_pending(&self.pending, reason);
    }

    /// When this mixer leaves requests unanswered.
    pub fn silence(&self) -> Arc<crate::edit::Silence> {
        self.caches.silence.clone()
    }

    /// Task-liveness probe: true while BOTH background tasks are still
    /// running. Reports only that the rx and keepalive tasks have not
    /// finished, no ACK, no RTT, no wire probe. Both tasks finish solely on
    /// fatal/close/drop paths (rx EOF/read error, keepalive send failure, or
    /// explicit close/drop abort), never on a transient healthy-init
    /// completion, so a finished handle means the transport is closed.
    pub fn is_alive(&self) -> bool {
        !self.rx_task.is_finished() && !self.keepalive_task.is_finished()
    }

    /// Tap the desk-originated push feed: every inbound value/name/snapshot
    /// frame is forwarded here as well as into the caches. Drivers decode
    /// these into `ParamUpdate`s for live ingest (another client's moves
    /// arrive without a poll sweep). Lagged receivers skip, never block.
    pub fn subscribe_pushes(&self) -> broadcast::Receiver<PushEvent> {
        self.caches.push_tx.subscribe()
    }

    fn next_seq(&self) -> u8 {
        let mut seq = self.seq.lock().expect("seq poisoned");
        *seq = seq.wrapping_add(1);
        if *seq == 0 {
            *seq = 1;
        }
        *seq
    }

    /// Send a request and await the correlated response.
    pub async fn send_request(
        &self,
        command: Command,
        body: Vec<u8>,
        timeout: Duration,
    ) -> anyhow::Result<Message> {
        self.send_request_guarded(command, body, timeout, &|| true)
            .await
    }

    /// Recheck caller authority after acquiring the socket write lane, before
    /// allocating a request or sending bytes. The synchronous callback must
    /// not acquire this session's write lock or call session I/O. A rejection
    /// sends nothing, creates no pending request and is never replayed.
    ///
    /// This is a dispatch boundary, not a transaction: revocation after bytes
    /// start leaving cannot retract them. Cancellation while waiting for the
    /// lane sends nothing; cancellation after dispatch remains uncertain.
    pub async fn send_request_guarded(
        &self,
        command: Command,
        body: Vec<u8>,
        timeout: Duration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Message> {
        if !body.len().is_multiple_of(4) {
            anyhow::bail!("request body length must be a multiple of 4");
        }
        let writes = ValueRead::request(command, &body).is_none();
        let (seq, rx) = {
            let (tx, rx) = oneshot::channel();
            let mut guard = self.write.lock().await;
            anyhow::ensure!(authorize(), "Request authority changed before dispatch");
            if writes {
                crate::edit::admit_write(&self.caches.silence)?;
            }
            self.caches.silence.asked();
            let seq = self.next_seq();
            self.pending
                .lock()
                .map(|mut p| {
                    p.insert(
                        seq,
                        PendingRequest {
                            tx,
                            value_read: ValueRead::request(command, &body),
                            show_info: command == Command::FileInfo && body == 5u32.to_be_bytes(),
                        },
                    )
                })
                .expect("pending poisoned");
            let msg = Message::new(seq, MessageType::Request, command, body)?;
            let bytes = msg.encode();
            guard.write_all(&bytes).await?;
            guard.flush().await?;
            (seq, rx)
        };
        let forget = || {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&seq);
            }
        };
        let answer = if writes && crate::edit::current().is_some() {
            let silence = &self.caches.silence;
            // Listen until the connection would be cut.
            let timeout = timeout.max(crate::edit::CUT_LIMIT + Duration::from_millis(500));
            let answer = tokio::time::timeout(timeout, rx);
            let answer = tokio::select! {
                biased;
                answer = answer => Some(answer),
                () = silence.lasted(crate::edit::CUT_LIMIT) => None,
            };
            let lost = match &answer {
                Some(Ok(_)) => false,
                _ => silence.reaches(crate::edit::CUT_LIMIT).await,
            };
            if lost {
                // The system would deliver the edit whenever the mixer
                // returns. Only a cut connection drops it.
                crate::edit::unanswered();
                self.cut().await;
                anyhow::bail!("The mixer did not answer.");
            }
            answer.ok_or_else(|| anyhow::anyhow!("The mixer did not answer."))?
        } else {
            tokio::time::timeout(timeout, rx).await
        };
        match answer {
            Ok(Ok(Ok(msg))) => Ok(msg),
            Ok(Ok(Err(e))) => {
                forget();
                Err(e.into())
            }
            Ok(Err(_)) => anyhow::bail!("request channel closed"),
            Err(_) => {
                forget();
                anyhow::bail!("{command:?} request timed out after {timeout:?}")
            }
        }
    }

    /// Send a frame without awaiting a response (snapshot-recall pair leg).
    async fn send_frame_no_reply(
        &self,
        msg_type: MessageType,
        command: Command,
        body: Vec<u8>,
    ) -> anyhow::Result<()> {
        if !body.len().is_multiple_of(4) {
            anyhow::bail!("frame body length must be a multiple of 4");
        }
        let mut guard = self.write.lock().await;
        let seq = self.next_seq();
        let msg = Message::new(seq, msg_type, command, body)?;
        guard.write_all(&msg.encode()).await?;
        guard.flush().await?;
        Ok(())
    }

    /// Minimal init sequence from observation: keepalive, channel-info
    /// control (large-message permit), handshake, general-info query, meter
    /// layout + broadcast control, then the channel-data request that makes
    /// the mixer push its whole value space. Each step is best-effort.
    async fn initialize(&self) -> anyhow::Result<()> {
        let _ = self
            .send_frame_no_reply(MessageType::Request, Command::KeepAlive, vec![])
            .await;
        for (command, body) in [
            (Command::ChannelInfoControl, vec![0; 8]),
            (Command::ClientHandshake, vec![]),
            (Command::GeneralInfo, 2u32.to_be_bytes().to_vec()),
            (
                Command::MeterLayout,
                build_meter_layout(&dl32_family_meter_addresses()),
            ),
            (Command::BroadcastControl, BROADCAST_CONTROL_BODY.to_vec()),
            (Command::ChannelInfoControl, 6u32.to_be_bytes().to_vec()),
        ] {
            let _ = self.send_request(command, body, REQUEST_TIMEOUT).await;
        }
        Ok(())
    }
}

impl Drop for MackieSession {
    fn drop(&mut self) {
        self.shutdown("session dropped");
    }
}

/// Fail every outstanding request with `reason`.
fn fail_pending(pending: &StdMutex<HashMap<u8, PendingRequest>>, reason: &str) {
    let senders: Vec<oneshot::Sender<PendingResult>> = pending
        .lock()
        .map(|mut p| p.drain().map(|(_, request)| request.tx).collect())
        .unwrap_or_default();
    for tx in senders {
        let _ = tx.send(Err(RequestFailed(reason.to_string())));
    }
}
