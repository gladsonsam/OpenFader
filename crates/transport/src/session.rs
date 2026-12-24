//! Generic OSC-over-UDP session. Drivers call this; none spawn their own
//! socket loops. Covers: bind+connect, serialized request/response (`query`),
//! fire-and-forget `send`, `/xremote`-style keepalive task, meter broadcast,
//! and `/info`-style string discovery.
use crate::meters::parse_meter_message;
use crate::osc;
use crate::read_only::{note_answer, Access, Guard, Traffic, Wire};
use openfader_core::MeterFrame;
use rosc::{OscMessage, OscType};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, oneshot, Mutex, Notify};
use tokio::task::JoinHandle;

pub const DEFAULT_QUERY_TIMEOUT: Duration = Duration::from_secs(2);
const RECV_BUF: usize = 65535;

/// Connect-burst query budget (connect/verify + first-paint reads only):
/// one lost datagram here must not cost the steady-state 2 s tail above.
/// Steady-state poller traffic keeps `DEFAULT_QUERY_TIMEOUT` (venue-wifi
/// safety: a slow gig reply must not drop a poll read).
pub const CONNECT_BURST_TIMEOUT: Duration = Duration::from_millis(300);
/// The first question of a connection repeats for this long. A weak network
/// loses some of the packets and delays the others.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Read retries over a lossy network. A read may repeat, a write never does.
/// This long when the mixer sent something since the read started.
const RETRY_LIMIT: Duration = Duration::from_millis(3000);
/// This long when it was last heard that recently before the read. A mixer
/// that has been silent for longer gets the caller's own timeout.
const RETRY_RECENT: Duration = Duration::from_millis(1000);
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_MIN: Duration = Duration::from_millis(40);
/// Above the round trip of a slow network, or every read there would repeat.
const RETRY_MAX: Duration = Duration::from_millis(800);
/// Repeats slow down to this pace, unless the round trip is longer.
const RETRY_SLOWEST: Duration = Duration::from_millis(200);
/// A read that got no answer for this long, while the mixer was heard, makes
/// room for another one. A mixer may never answer some addresses.
const RETRY_ASIDE: Duration = Duration::from_millis(1000);
/// Time for a second reply to land before the address is read again.
const RETRY_DRAIN: Duration = Duration::from_millis(60);
/// No reply is slower than this.
const RETRY_LATE: Duration = Duration::from_millis(2000);

/// Reads in flight at once on a session that repeats them. A long round trip
/// allows more of them, so that the mixer gets the same number per second.
const QUERY_WINDOW: usize = 128;
const QUERY_WINDOW_NEAR: usize = 16;
/// Reads without an answer that may wait beside the window, see [`RETRY_ASIDE`].
const QUERY_WINDOW_UNANSWERED: usize = 16;
/// The round trip in microseconds from which on the whole window is open.
const QUERY_WINDOW_FAR: u64 = 80_000;
/// Over a round trip of at least this many microseconds the window grows up to
/// `QUERY_WINDOW_MOST` times while no more replies get lost than before.
const QUERY_WINDOW_GROWS: u64 = 10_000;
const QUERY_WINDOW_MOST: u32 = 4;
/// Reads in flight at once on a session that only reads. It works beside the
/// session in use and must not slow that one down.
const QUERY_WINDOW_ASIDE: usize = 4;
/// What the whole window is divided into.
const QUERY_WINDOW_PARTS: usize = QUERY_WINDOW * QUERY_WINDOW_MOST as usize;
/// Replies that one decision about the window is based on.
const PACE_SAMPLE: u32 = 200;
/// The share of lost replies above the usual one that makes the window shrink.
const PACE_LOSS: f32 = 0.05;
/// Replies this much later than with the usual window make it shrink too. The
/// mixer or the network has a queue then, and an edit would wait in it.
const PACE_WAIT: u64 = 30_000;
/// Decisions without growth after the window had to shrink.
const PACE_REST: u32 = 10;

/// Nothing confirms a keepalive, and changes made on the mixer are missed
/// without it. So it is sent more than once when the mixer is heard again.
const KEEPALIVE_AGAIN: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(400)];

struct ReadRetry {
    enabled: AtomicBool,
    window: tokio::sync::Semaphore,
    /// Places for reads that the mixer does not seem to answer.
    unanswered: tokio::sync::Semaphore,
    /// Keeps the window at `QUERY_WINDOW_ASIDE`.
    aside: bool,
    /// How many times the usual window is open.
    growth: AtomicU32,
    pace: std::sync::Mutex<Pace>,
    /// Smoothed round trip in microseconds, 0 before the first reply.
    round_trip: AtomicU64,
    /// The round trip without the time a request waits in a busy mixer, 0
    /// before the first reply.
    network_trip: AtomicU64,
    /// Microseconds since `started` when the last packet arrived.
    heard: AtomicU64,
    /// Addresses read more than once, and when their late replies are due.
    draining: std::sync::Mutex<HashMap<String, std::time::Instant>>,
    /// Addresses read more than once.
    late: std::sync::Mutex<HashMap<String, Late>>,
    /// Optional addresses that this mixer has answered.
    answered: std::sync::Mutex<HashSet<String>>,
}

/// What the last replies say about the size of the window.
#[derive(Default)]
struct Pace {
    answered: u32,
    repeated: u32,
    /// Replies whose round trip is known, and the sum of those in microseconds.
    timed: u32,
    trips: u64,
    /// Replies to reads that left before the last change.
    skip: u32,
    rest: u32,
    /// A read had to wait for the window.
    full: bool,
    /// The share of lost replies with the usual window.
    usual: Option<f32>,
    /// The average round trip with the usual window, in microseconds.
    usual_trip: Option<u64>,
}

/// An address that was read more than once.
struct Late {
    /// How long an unasked packet may still be the answer to that read.
    until: std::time::Instant,
    /// The reply that was used, until the setting may have changed since.
    used: Option<Vec<OscType>>,
}

/// Unconfirmed writes since `log_writes(true)`.
#[derive(Default)]
struct WriteLog {
    sent: Vec<(String, Vec<OscType>)>,
    /// How many of them there may be before the replaced ones go.
    tidy_at: usize,
    /// When each address was last written, and what the mixer reported for
    /// it afterwards without being asked. That is somebody else's change.
    after: HashMap<String, (std::time::Instant, Option<Vec<OscType>>)>,
    /// Settings that must keep these values, and whether one did not.
    watched: HashMap<String, Watched>,
    moved: bool,
}

struct Watched {
    value: Vec<OscType>,
    /// When this app changed it.
    ours: Option<std::time::Instant>,
}

/// A reply from before our own write can arrive this long after it.
const OLD_REPLY: Duration = Duration::from_secs(2);

/// Below this many writes a log keeps all of them.
const LOG_TIDY: usize = 4096;

impl WriteLog {
    /// The last write to each address, in the order they were sent.
    fn last_sent(&self) -> Vec<(String, Vec<OscType>)> {
        let mut seen = HashSet::new();
        let mut last: Vec<_> = self
            .sent
            .iter()
            .rev()
            .filter(|(addr, _)| seen.insert(addr.as_str()))
            .cloned()
            .collect();
        last.reverse();
        last
    }

    /// Any packet with another value tells of a change, also one that answers
    /// a read.
    fn watch(&mut self, at: std::time::Instant, msg: &OscMessage) {
        let Some(watched) = self.watched.get(&msg.addr) else {
            return;
        };
        let old = watched.ours.is_some_and(|ours| at < ours + OLD_REPLY);
        if !old && !msg.args.is_empty() && watched.value != msg.args {
            self.moved = true;
        }
    }

    fn reported(&mut self, at: std::time::Instant, msg: &OscMessage) {
        if msg.args.is_empty() {
            return;
        }
        if let Some((sent, value)) = self.after.get_mut(&msg.addr) {
            if at > *sent {
                *value = Some(msg.args.clone());
            }
        }
    }
}

impl Default for ReadRetry {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::default(),
            window: tokio::sync::Semaphore::new(QUERY_WINDOW_PARTS),
            unanswered: tokio::sync::Semaphore::new(QUERY_WINDOW_UNANSWERED),
            aside: false,
            growth: AtomicU32::new(1),
            pace: Default::default(),
            round_trip: AtomicU64::default(),
            network_trip: AtomicU64::default(),
            heard: AtomicU64::default(),
            draining: Default::default(),
            late: Default::default(),
            answered: Default::default(),
        }
    }
}

impl ReadRetry {
    /// The reply after a repeat may answer either packet, so it can only
    /// raise the estimate slowly.
    fn observe(&self, sample: Duration, repeated: bool) {
        let mut sample = sample.as_micros() as u64;
        if !repeated {
            self.observe_network(sample);
        }
        let old = self.round_trip.load(Ordering::Relaxed);
        if repeated && old != 0 {
            sample = sample.min(old * 2);
        }
        let next = if old == 0 { sample } else { (old * 7 + sample) / 8 };
        self.round_trip.store(next.max(1), Ordering::Relaxed);
    }

    /// Any reply can show a shorter way. Only one that came while hardly
    /// anything else was asked can show a longer one, or a mixer with a long
    /// queue would get even more reads.
    fn observe_network(&self, sample: u64) {
        let old = self.network_trip.load(Ordering::Relaxed);
        let used = QUERY_WINDOW_PARTS - self.window.available_permits();
        let quiet = used * self.growth.load(Ordering::Relaxed) as usize <= QUERY_WINDOW_PARTS / 8;
        let next = if old == 0 || sample < old {
            sample
        } else if quiet {
            (old * 7 + sample) / 8
        } else {
            return;
        };
        self.network_trip.store(next.max(1), Ordering::Relaxed);
    }

    fn maybe_late(&self, addr: &str) -> bool {
        let late = self.late.lock().unwrap();
        late.get(addr)
            .is_some_and(|late| late.until > std::time::Instant::now())
    }

    fn used(&self, msg: &OscMessage) {
        if let Some(late) = self.late.lock().unwrap().get_mut(&msg.addr) {
            late.used = Some(msg.args.clone());
        }
    }

    /// Whether this unasked packet only repeats the reply that was used. A
    /// repeated read gets several, and they must not pass for changes.
    fn repeats_reply(&self, msg: &OscMessage) -> bool {
        let mut late = self.late.lock().unwrap();
        let Some(late) = late.get_mut(&msg.addr) else {
            return false;
        };
        let same = late.until > std::time::Instant::now() && late.used.as_ref() == Some(&msg.args);
        if !same {
            late.used = None;
        }
        same
    }

    /// A reply may still come. The next read of the address waits for it.
    fn drain(&self, addr: &str) {
        let due = std::time::Instant::now() + RETRY_DRAIN.max(self.interval());
        let mut draining = self.draining.lock().unwrap();
        draining.retain(|_, at| at.elapsed().is_zero());
        draining.insert(addr.to_string(), due);
    }

    /// After a write, the old value is a change again.
    fn wrote(&self, addr: &str) {
        if let Some(late) = self.late.lock().unwrap().get_mut(addr) {
            late.used = None;
        }
    }

    /// How much smaller than the whole usual window it is on this network.
    fn narrowing(&self) -> u32 {
        let most = (QUERY_WINDOW / QUERY_WINDOW_NEAR) as u64;
        let trip = self.network_trip.load(Ordering::Relaxed).max(1);
        (QUERY_WINDOW_FAR / trip).clamp(1, most) as u32
    }

    /// The part of the window that one read takes.
    fn share(&self) -> u32 {
        if self.aside {
            return (QUERY_WINDOW_PARTS / QUERY_WINDOW_ASIDE) as u32;
        }
        self.narrowing() * QUERY_WINDOW_MOST / self.growth.load(Ordering::Relaxed)
    }

    async fn enter(&self) -> Result<tokio::sync::SemaphorePermit<'_>, tokio::sync::AcquireError> {
        let share = self.share();
        if self.window.available_permits() < share as usize {
            self.pace.lock().unwrap().full = true;
        }
        self.window.acquire_many(share).await
    }

    /// Count a read that ended. The window doubles while it is used up and
    /// loses no more replies than usual, and halves when it loses more or when
    /// they come later. `trip` is the round trip, where it is known.
    fn paced(&self, repeated: bool, trip: Option<Duration>) {
        let mut pace = self.pace.lock().unwrap();
        let growth = self.growth.load(Ordering::Relaxed);
        if self.network_trip.load(Ordering::Relaxed) < QUERY_WINDOW_GROWS {
            if growth != 1 {
                self.growth.store(1, Ordering::Relaxed);
                *pace = Pace::default();
            }
            return;
        }
        if pace.skip > 0 {
            pace.skip -= 1;
            return;
        }
        pace.answered += 1;
        pace.repeated += u32::from(repeated);
        if let Some(trip) = trip {
            pace.timed += 1;
            pace.trips += trip.as_micros() as u64;
        }
        if pace.answered < PACE_SAMPLE {
            return;
        }
        let lost = pace.repeated as f32 / pace.answered as f32;
        let trip = pace.trips.checked_div(u64::from(pace.timed));
        let full = std::mem::take(&mut pace.full);
        pace.answered = 0;
        pace.repeated = 0;
        pace.timed = 0;
        pace.trips = 0;
        // Only the usual window shows that the network itself got worse. A
        // better one shows at any size, such as after an interruption.
        if growth == 1 {
            pace.usual = Some(lost);
            pace.usual_trip = trip.or(pace.usual_trip);
        } else {
            pace.usual = Some(pace.usual.map_or(lost, |usual| usual.min(lost)));
            pace.usual_trip = match (pace.usual_trip, trip) {
                (Some(usual), Some(trip)) => Some(usual.min(trip)),
                (usual, trip) => usual.or(trip),
            };
        }
        let loses = pace.usual.is_some_and(|usual| lost > usual + PACE_LOSS);
        let waits = matches!(
            (pace.usual_trip, trip),
            (Some(usual), Some(trip)) if trip > usual + PACE_WAIT
        );
        let next = if growth > 1 && (loses || waits) {
            pace.rest = PACE_REST;
            growth / 2
        } else if pace.rest > 0 {
            pace.rest -= 1;
            growth
        } else if full {
            (growth * 2).min(QUERY_WINDOW_MOST)
        } else {
            growth
        };
        if next != growth {
            pace.skip = QUERY_WINDOW as u32 / self.narrowing() * growth;
            self.growth.store(next, Ordering::Relaxed);
        }
    }

    fn interval(&self) -> Duration {
        match self.round_trip.load(Ordering::Relaxed) {
            0 => RETRY_FIRST,
            us => Duration::from_micros(us * 3 / 2).clamp(RETRY_MIN, RETRY_MAX),
        }
    }
}

/// One lock per queried address. Same-address queries take turns, because the
/// pending map holds one reply slot per address. Different addresses never wait
/// for each other, so a read the desk does not answer costs only its own time.
#[derive(Default)]
struct QueryLocks(std::sync::Mutex<Lanes>);

#[derive(Default)]
struct Lanes {
    by_address: HashMap<String, Arc<Lane>>,
    /// How many there may be before the idle ones go.
    tidy_at: usize,
}

#[derive(Default)]
struct Lane {
    turn: Arc<Mutex<()>>,
    /// Edits that wait for this lane.
    urgent: AtomicUsize,
    wanted: Notify,
}

struct Urgent<'a>(&'a Lane);

impl Drop for Urgent<'_> {
    fn drop(&mut self) {
        self.0.urgent.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Lane {
    async fn urgent(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.urgent.fetch_add(1, Ordering::AcqRel);
        let _waiting = Urgent(self);
        self.wanted.notify_waiters();
        self.turn.clone().lock_owned().await
    }

    /// Ends when an edit waits for this lane.
    async fn wanted(&self) {
        let notified = self.wanted.notified();
        if self.urgent.load(Ordering::Acquire) == 0 {
            notified.await;
        }
    }
}

impl QueryLocks {
    /// Below this count, idle lanes stay.
    const IDLE_LIMIT: usize = 512;

    /// Every address has its own lane. In a shared one, an edit would wait for
    /// a setting that this mixer never answers, and give up.
    fn of(&self, addr: &str) -> Arc<Lane> {
        let mut lanes = self.0.lock().unwrap();
        if let Some(lane) = lanes.by_address.get(addr) {
            return lane.clone();
        }
        if lanes.by_address.len() >= lanes.tidy_at.max(Self::IDLE_LIMIT) {
            lanes
                .by_address
                .retain(|_, lane| Arc::strong_count(lane) > 1 || Arc::strong_count(&lane.turn) > 1);
            // A load can use thousands at a time. Do not look at all of them
            // again for each one that comes.
            lanes.tidy_at = lanes.by_address.len() * 2;
        }
        let lane = Arc::<Lane>::default();
        lanes.by_address.insert(addr.to_string(), lane.clone());
        lane
    }
}

/// How a query behaves on a session that repeats lost reads.
#[derive(Clone, Copy, PartialEq)]
enum Asks {
    /// It may change something, or the mixer may not know it.
    Once,
    /// The mixer may not know the address. No answer is no silence.
    Unsure,
    Again,
    /// Whether the mixer still answers. It stands in no queue, and every wait
    /// counts towards its timeout.
    Health,
}

type Turn<'a> = (
    Option<tokio::sync::SemaphorePermit<'a>>,
    tokio::sync::OwnedMutexGuard<()>,
);

#[derive(Clone, Debug)]
pub struct KeepaliveConfig {
    pub addr: String,
    pub interval: Duration,
}

impl KeepaliveConfig {
    pub fn xremote() -> Self {
        // ~10 s desk-side expiry is inferred (meters dribble without
        // renewals); 5 s gives two lost datagrams of margin before the
        // desk stops broadcasting change notifications to this session.
        // One extra tiny packet per 5 s is negligible next to the meter
        // stream.
        Self {
            addr: "/xremote".into(),
            interval: Duration::from_secs(5),
        }
    }
}

/// Shared keepalive ticker: the first tick fires immediately, and missed ticks
/// use `Delay` so a stalled loop resumes with one ping instead of a catch-up
/// burst. Used by [`OscSession`] (`/xremote`) and by `MackieSession`
/// (KeepAlive frames).
pub fn keepalive_ticker(interval: Duration) -> tokio::time::Interval {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker
}

/// Discovered-device dial address: a bare IPv4 address gains an explicit
/// port; `host:port` / `SocketAddr` forms and every other input pass
/// through untouched (hostnames, bare IPv6 which contains ':'). Providers
/// pass their own `PORT`; no default is implied for other drivers.
pub fn dial_addr_with_port(ip: &str, port: u16) -> String {
    if ip.parse::<SocketAddr>().is_ok() {
        return ip.to_string();
    }
    if let Some((h, p)) = ip.rsplit_once(':') {
        if p.parse::<u16>().is_ok() && h.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
            return ip.to_string();
        }
    }
    if ip.parse::<IpAddr>().is_ok() && !ip.contains(':') {
        return format!("{ip}:{port}");
    }
    ip.to_string()
}

/// Parse `host[:port]` with a default port (X-Air: 10024).
pub fn resolve_peer(addr: &str, default_port: u16) -> anyhow::Result<SocketAddr> {
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Ok(sa);
    }
    let host = addr.trim().trim_matches(['[', ']']);
    if host.is_empty() {
        anyhow::bail!("empty mixer address");
    }
    if let Some((h, p)) = host.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            let candidate = format!("{h}:{port}");
            if let Ok(sa) = candidate.parse::<SocketAddr>() {
                return Ok(sa);
            }
        }
    }
    let candidate = format!("{host}:{default_port}");
    candidate
        .parse::<SocketAddr>()
        .map_err(|e| anyhow::anyhow!("bad mixer address {addr:?}: {e}"))
}

/// A message without values is a query. These carry values but change nothing
/// on the mixer.
fn reads_only(addr: &str, args: &[OscType]) -> bool {
    args.is_empty()
        || addr == "/node"
        || addr == "/subscribe"
        || addr == "/batchsubscribe"
        || addr == "/renew"
        || addr == "/unsubscribe"
        || addr.starts_with("/meters")
}

/// How often a setting is read again while its readings differ.
const WRITTEN_READS: usize = 3;
/// A mixer applies a write a little after it arrives.
const WRITTEN_PAUSE: Duration = Duration::from_millis(30);

enum ReplyPredicate {
    Shape(fn(&OscMessage) -> bool),
    Matching(Box<dyn Fn(&OscMessage) -> bool + Send + Sync>),
    Readback(Box<dyn Fn(&OscMessage) -> bool + Send + Sync>),
}

impl ReplyPredicate {
    fn accepts(&self, message: &OscMessage) -> bool {
        match self {
            Self::Shape(accepts) => accepts(message),
            Self::Matching(accepts) => accepts(message),
            // A contradictory readback must reach the writer too.
            Self::Readback(_) => true,
        }
    }
}

struct PendingQuery {
    tx: oneshot::Sender<(std::time::Instant, OscMessage)>,
    accepts: ReplyPredicate,
}

type UpdateObserver = Box<dyn Fn(&OscMessage) + Send + Sync>;
type WriteObserver = Box<dyn Fn(&str) + Send + Sync>;
type MeterDecoder = fn(&OscMessage) -> Option<MeterFrame>;

/// Socket-ordered notifications and the replies selected by a driver.
#[derive(Clone)]
pub struct ControlUpdate {
    pub received_at: std::time::Instant,
    pub message: OscMessage,
    pub matched: bool,
    /// The guarded writer owns refresh on this exact readback.
    pub expected_write: bool,
}

struct UpdateSubscription {
    reply_prefix: &'static str,
    tx: broadcast::Sender<ControlUpdate>,
}

/// Shared UDP session. Cloneable via Arc internals through &self methods.
pub struct OscSession {
    socket: Arc<Wire>,
    started: std::time::Instant,
    retry: Arc<ReadRetry>,
    silence: Arc<crate::edit::Silence>,
    written: Arc<std::sync::Mutex<Option<WriteLog>>>,
    pending: Arc<Mutex<HashMap<String, PendingQuery>>>,
    query_locks: QueryLocks,
    meter_tx: broadcast::Sender<MeterFrame>,
    /// Desk-originated traffic: every non-meter message that matches no
    /// outstanding query (change broadcasts to all `/xremote` subscribers,
    /// other clients' query replies the desk echoes to everyone, stale
    /// late replies). Drivers subscribe here to learn desk-side changes
    /// without polling. Bounded (256); slow readers lag, never block.
    update_tx: broadcast::Sender<OscMessage>,
    update_observer: Arc<std::sync::OnceLock<UpdateObserver>>,
    write_observer: std::sync::OnceLock<WriteObserver>,
    updates_with_replies: Arc<std::sync::OnceLock<UpdateSubscription>>,
    received_tx: broadcast::Sender<(std::time::Instant, OscMessage)>,
    latest_meter: Arc<std::sync::Mutex<Option<(std::time::Instant, MeterFrame)>>>,
    meter_decoder: Arc<std::sync::OnceLock<MeterDecoder>>,
    received_address_forwarding: Arc<std::sync::OnceLock<HashSet<String>>>,
    hold_writes: AtomicBool,
    /// Asks for change reports again, ahead of the keepalive's next turn.
    renew: Arc<tokio::sync::Notify>,
    _recv: JoinHandle<()>,
    _keepalive: Option<JoinHandle<()>>,
}

impl OscSession {
    /// Bind an ephemeral local port and start the recv loop + optional keepalive.
    pub async fn connect(
        peer: SocketAddr,
        keepalive: Option<KeepaliveConfig>,
    ) -> anyhow::Result<Self> {
        Self::connect_as(peer, keepalive, Access::Full).await
    }

    pub async fn connect_as(
        peer: SocketAddr,
        keepalive: Option<KeepaliveConfig>,
        access: Access,
    ) -> anyhow::Result<Self> {
        let socket = UdpSocket::bind("0.0.0.0:0").await?;
        socket.connect(peer).await?;
        Ok(Self::over(Wire::new(Arc::new(socket), access), keepalive))
    }

    /// Wrap an already-connected socket (used by tests with loopback pairs).
    pub fn from_connected_socket(
        socket: Arc<UdpSocket>,
        keepalive: Option<KeepaliveConfig>,
    ) -> Self {
        Self::over(Wire::new(socket, Access::Full), keepalive)
    }

    fn over(socket: Wire, keepalive: Option<KeepaliveConfig>) -> Self {
        let socket = Arc::new(socket);
        let pending: Arc<Mutex<HashMap<String, PendingQuery>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (meter_tx, _) = broadcast::channel::<MeterFrame>(64);
        let update_observer = Arc::new(std::sync::OnceLock::<UpdateObserver>::new());
        let (update_tx, _) = broadcast::channel::<OscMessage>(256);
        let (received_tx, _) = broadcast::channel(2048);
        let updates_with_replies = Arc::new(std::sync::OnceLock::<UpdateSubscription>::new());
        let latest_meter = Arc::new(std::sync::Mutex::new(None));
        let meter_decoder = Arc::new(std::sync::OnceLock::<MeterDecoder>::new());
        let received_address_forwarding = Arc::new(std::sync::OnceLock::<HashSet<String>>::new());

        let started = std::time::Instant::now();
        let retry = Arc::new(ReadRetry {
            aside: socket.guard().reads_only(),
            ..Default::default()
        });
        let silence = Arc::new(crate::edit::Silence::default());
        let back = Arc::new(tokio::sync::Notify::new());
        let written = Arc::new(std::sync::Mutex::new(None::<WriteLog>));

        let recv = {
            let retry = retry.clone();
            let silence = silence.clone();
            let back = back.clone();
            let written = written.clone();
            let socket = socket.clone();
            let pending = pending.clone();
            let meter_tx = meter_tx.clone();
            let update_tx = update_tx.clone();
            let update_observer = update_observer.clone();
            let updates_with_replies = updates_with_replies.clone();
            let received_tx = received_tx.clone();
            let latest_meter = latest_meter.clone();
            let meter_decoder = meter_decoder.clone();
            let received_address_forwarding = received_address_forwarding.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; RECV_BUF];
                loop {
                    let n = match socket.recv(&mut buf).await {
                        Ok(n) => n,
                        Err(error) => {
                            openfader_core::diagnostic!(
                                "OSC receive error: {error}; retrying same connected peer in 250ms"
                            );
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            continue;
                        }
                    };
                    let packet = match osc::decode_packet(&buf[..n]) {
                        Ok(p) => p,
                        Err(_) => continue,
                    };
                    let received = std::time::Instant::now();
                    let at = (received - started).as_micros() as u64;
                    let first = retry.heard.swap(at.max(1), Ordering::Relaxed) == 0;
                    if silence.heard() || first {
                        back.notify_one();
                    }
                    for msg in osc::flatten(packet) {
                        // Drivers can claim opaque receive addresses before
                        // the shared level parser consumes their payloads.
                        if received_address_forwarding
                            .get()
                            .is_some_and(|addresses| addresses.contains(&msg.addr))
                        {
                            let _ = received_tx.send((received, msg.clone()));
                            continue;
                        }
                        let level = if let Some(decode) = meter_decoder
                            .get()
                            .filter(|_| crate::meters::is_meter_addr(&msg.addr))
                        {
                            let Some(frame) = decode(&msg) else {
                                // A provider-owned bank never enters the
                                // primary cache or the generic level parser.
                                let _ = received_tx.send((received, msg));
                                continue;
                            };
                            Some(frame)
                        } else {
                            parse_meter_message(&msg)
                        };
                        if let Some(frame) = level {
                            *latest_meter.lock().unwrap() = Some((received, frame.clone()));
                            let _ = meter_tx.send(frame);
                            continue;
                        }
                        // Query replies also enter the ordered receive plane. A
                        // late query caller must not hide a newer desk change.
                        let _ = received_tx.send((received, msg.clone()));
                        if let Some(log) = written.lock().unwrap().as_mut() {
                            log.watch(received, &msg);
                        }
                        let mut guard = pending.lock().await;
                        let query = guard.get(&msg.addr);
                        let matched = query.is_some_and(|q| q.accepts.accepts(&msg));
                        if matched {
                            retry.used(&msg);
                        } else if retry.repeats_reply(&msg) {
                            continue;
                        }
                        if let Some(subscription) = updates_with_replies
                            .get()
                            .filter(|s| !matched || msg.addr.starts_with(s.reply_prefix))
                        {
                            let _ = subscription.tx.send(ControlUpdate {
                                received_at: received,
                                message: msg.clone(),
                                matched,
                                expected_write: query.is_some_and(|q| {
                                    !q.tx.is_closed()
                                        && matches!(&q.accepts, ReplyPredicate::Readback(exact) if exact(&msg))
                                }),
                            });
                        }
                        if matched {
                            let query = guard.remove(&msg.addr).expect("matched pending query");
                            if let Err((_, unclaimed)) = query.tx.send((received, msg)) {
                                // A cancelled query must not swallow a desk change.
                                if let Some(observe) = update_observer.get() {
                                    observe(&unclaimed);
                                }
                            }
                        } else {
                            // No outstanding query: desk-originated traffic.
                            // Forward a clone to update subscribers (drivers
                            // ingest these into live param caches); drops
                            // when nobody listens, lags slow readers.
                            drop(guard);
                            if let Some(log) = written.lock().unwrap().as_mut() {
                                if !retry.maybe_late(&msg.addr) {
                                    log.reported(received, &msg);
                                }
                            }
                            if let Some(observe) = update_observer.get() {
                                observe(&msg);
                            }
                            let _ = update_tx.send(msg);
                        }
                    }
                }
            })
        };

        let keep = keepalive.map(|cfg| {
            let socket = socket.clone();
            let back = back.clone();
            tokio::spawn(async move {
                let bytes = osc::query_message(&cfg.addr).unwrap_or_default();
                let mut ticker = keepalive_ticker(cfg.interval);
                loop {
                    // A mixer that restarted has forgotten this client and
                    // reports no changes until it hears from it again. A new
                    // session may have asked while the network was still away.
                    let again: &[Duration] = tokio::select! {
                        _ = ticker.tick() => &[],
                        () = back.notified() => &KEEPALIVE_AGAIN,
                    };
                    let _ = socket.send(&bytes).await;
                    for wait in again {
                        tokio::time::sleep(*wait).await;
                        let _ = socket.send(&bytes).await;
                    }
                }
            })
        });

        Self {
            socket,
            started,
            retry,
            written,
            pending,
            query_locks: QueryLocks::default(),
            meter_tx,
            update_tx,
            update_observer,
            write_observer: std::sync::OnceLock::new(),
            updates_with_replies,
            received_tx,
            latest_meter,
            meter_decoder,
            received_address_forwarding,
            silence,
            hold_writes: AtomicBool::new(false),
            renew: back,
            _recv: recv,
            _keepalive: keep,
        }
    }

    /// Ask for change reports again now. The mixer may have stopped them.
    pub fn renew_reports(&self) {
        self.renew.notify_one();
    }

    /// Whether this device reaches the mixer from another address now, as after
    /// a change of the network. The socket keeps the one it was opened with, so
    /// no answer can come any more. This sends nothing.
    pub fn address_changed(&self) -> bool {
        let (Ok(own), Ok(peer)) = (self.socket.local_addr(), self.socket.peer_addr()) else {
            return false;
        };
        let now = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
            socket.connect(peer)?;
            socket.local_addr()
        });
        now.is_ok_and(|now| now.ip() != own.ip())
    }

    /// When this mixer leaves requests unanswered.
    pub fn silence(&self) -> Arc<crate::edit::Silence> {
        self.silence.clone()
    }

    /// How many reads may be under way now: more of them over a long round
    /// trip, for the same number per second.
    pub fn read_window(&self) -> usize {
        if self.retry.aside {
            return QUERY_WINDOW_ASIDE;
        }
        QUERY_WINDOW / self.retry.narrowing() as usize
    }

    /// The same for a long row of reads: more while the network carries them.
    pub fn load_window(&self) -> usize {
        QUERY_WINDOW_PARTS / self.retry.share() as usize
    }

    /// Repeat unanswered reads for as long as the mixer is still heard.
    pub fn retry_reads(&self) {
        self.retry.enabled.store(true, Ordering::Relaxed);
    }

    /// Forward these exact addresses to the ordered receive plane, bypassing
    /// the shared level parser. Drivers own address and payload semantics.
    /// Configure once per session; other sessions retain the default parser.
    pub fn forward_received_addresses(
        &self,
        addresses: impl IntoIterator<Item = String>,
    ) -> anyhow::Result<()> {
        self.received_address_forwarding
            .set(addresses.into_iter().collect())
            .map_err(|_| anyhow::anyhow!("receive forwarding already configured"))
    }

    /// Refuse values while it is not known which mixer answers at the peer
    /// address. Queries and stream subscriptions still go out.
    pub fn hold_writes(&self, hold: bool) {
        self.hold_writes.store(hold, Ordering::Release);
    }

    fn check_hold(&self, reads: bool) -> anyhow::Result<()> {
        anyhow::ensure!(
            reads || !self.hold_writes.load(Ordering::Acquire),
            "Mixer not confirmed after an interruption"
        );
        Ok(())
    }

    /// Start a new log of unconfirmed writes, or drop it.
    pub fn log_writes(&self, on: bool) {
        *self.written.lock().unwrap() = on.then(WriteLog::default);
    }

    /// Notice when somebody changes one of these settings while writes are
    /// logged, even if it changes back. Our own writes do not count.
    pub fn watch_settings(&self, settings: HashMap<String, Vec<OscType>>) {
        if let Some(log) = self.written.lock().unwrap().as_mut() {
            let watched = |(addr, value)| (addr, Watched { value, ours: None });
            log.watched = settings.into_iter().map(watched).collect();
        }
    }

    pub fn watched_setting_moved(&self) -> bool {
        self.written.lock().unwrap().as_ref().is_some_and(|log| log.moved)
    }

    pub fn logging_writes(&self) -> bool {
        self.written.lock().unwrap().is_some()
    }

    /// The last logged write to each address, in the order they were sent.
    pub fn logged_writes(&self) -> Vec<(String, Vec<OscType>)> {
        let log = self.written.lock().unwrap();
        log.as_ref().map(WriteLog::last_sent).unwrap_or_default()
    }

    /// Read several addresses at the same time. Replies keep the order asked.
    pub async fn query_all<S: AsRef<str>>(
        &self,
        addrs: &[S],
        timeout: Duration,
    ) -> anyhow::Result<Vec<(std::time::Instant, OscMessage)>> {
        use futures::stream::{StreamExt, TryStreamExt};
        // Built first: a closure inside the stream breaks Send inference.
        let reads: Vec<_> = addrs
            .iter()
            .map(|addr| self.query_received_timeout(addr.as_ref(), timeout))
            .collect();
        futures::stream::iter(reads)
            .buffered(QUERY_WINDOW)
            .try_collect()
            .await
    }

    pub async fn send(&self, addr: &str, args: Vec<OscType>) -> anyhow::Result<()> {
        let reads = reads_only(addr, &args);
        self.check_hold(reads)?;
        let bytes = osc::encode_message(addr, args.clone())?;
        if !reads {
            crate::edit::admit_write(&self.silence)?;
            self.observe_write(addr);
        }
        self.log_write(addr, &args);
        self.socket.send(&bytes).await?;
        Ok(())
    }

    fn log_write(&self, addr: &str, args: &[OscType]) {
        if args.is_empty() {
            return;
        }
        self.retry.wrote(addr);
        if let Some(log) = self.written.lock().unwrap().as_mut() {
            if let Some(watched) = log.watched.get_mut(addr) {
                if watched.value != args {
                    watched.value = args.to_vec();
                    watched.ours = Some(std::time::Instant::now());
                }
            }
            log.sent.push((addr.to_string(), args.to_vec()));
            if log.sent.len() >= log.tidy_at.max(LOG_TIDY) {
                log.sent = log.last_sent();
                log.tidy_at = log.sent.len() * 2;
            }
            log.after
                .insert(addr.to_string(), (std::time::Instant::now(), None));
        }
    }

    /// What the mixer reported for a logged write after it was sent, without
    /// being asked. It does not echo our own writes, so another client set
    /// it. The packet can get lost: None is no proof that nobody did.
    pub fn reported_since_write(&self, addr: &str) -> Option<Vec<OscType>> {
        let log = self.written.lock().unwrap();
        log.as_ref()?.after.get(addr)?.1.clone()
    }

    pub async fn send_checked(
        &self,
        addr: &str,
        args: Vec<OscType>,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let reads = reads_only(addr, &args);
        let bytes = osc::encode_message(addr, args.clone())?;
        loop {
            self.socket.writable().await?;
            check()?;
            self.check_hold(reads)?;
            if !reads {
                crate::edit::admit_write(&self.silence)?;
            }
            match self.socket.try_send(&bytes) {
                Ok(_) => {
                    if !reads {
                        self.observe_write(addr);
                    }
                    self.log_write(addr, &args);
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Send a no-arg query and await the mixer's reply to the same address.
    /// Same-address queries take turns so they never steal
    /// each other's reply; distinct addresses run concurrently.
    pub async fn query(&self, addr: &str) -> anyhow::Result<OscMessage> {
        self.query_timeout(addr, DEFAULT_QUERY_TIMEOUT).await
    }

    pub async fn query_timeout(&self, addr: &str, timeout: Duration) -> anyhow::Result<OscMessage> {
        self.query_with_args_timeout(addr, vec![], timeout, |_| true)
            .await
    }

    /// A read that some mixers never answer. It is repeated only when this
    /// mixer has answered it before, so a missing address costs no more than
    /// its own timeout.
    pub async fn query_optional_timeout(
        &self,
        addr: &str,
        timeout: Duration,
    ) -> anyhow::Result<OscMessage> {
        let any = ReplyPredicate::Shape(|_| true);
        let known = self.retry.answered.lock().unwrap().contains(addr);
        let (_, message) = self
            .query_received(addr, vec![], timeout, any, if known { Asks::Again } else { Asks::Unsure })
            .await?;
        if !known {
            self.retry.answered.lock().unwrap().insert(addr.to_string());
        }
        Ok(message)
    }

    /// Ask whether the mixer still answers. Other reads never hold this up: a
    /// silent mixer fails within the timeout, however much is being read. While
    /// other packets still arrive, a lost reply gets more time.
    pub async fn query_health(
        &self,
        addr: &str,
        timeout: Duration,
        accepts: fn(&OscMessage) -> bool,
    ) -> anyhow::Result<OscMessage> {
        let accepts = ReplyPredicate::Shape(accepts);
        self.query_received(addr, vec![], timeout, accepts, Asks::Health)
            .await
            .map(|(_, message)| message)
    }

    /// Query through interleaved same-address notifications using a wire-value
    /// predicate. Nonmatching packets remain on the update plane. This never
    /// retries writes and retains the ordinary query deadline.
    pub async fn query_matching_timeout(
        &self,
        addr: &str,
        timeout: Duration,
        accepts: impl Fn(&OscMessage) -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<OscMessage> {
        self.query_received_filtered_timeout(
            addr,
            vec![],
            timeout,
            ReplyPredicate::Matching(Box::new(accepts)),
        )
        .await
        .map(|(_, message)| message)
    }

    /// Read a setting after writing it. An older value, reported for another
    /// client or read before the write, can still be on its way and be taken
    /// for the reply. So a reply that does not agree counts only when the next
    /// read says the same. The write is never sent again.
    pub async fn query_written(
        &self,
        addr: &str,
        timeout: Duration,
        agrees: &(dyn Fn(&OscMessage) -> bool + Send + Sync),
    ) -> anyhow::Result<OscMessage> {
        let mut reply = self.query_timeout(addr, timeout).await?;
        for _ in 0..WRITTEN_READS {
            if agrees(&reply) {
                break;
            }
            tokio::time::sleep(WRITTEN_PAUSE).await;
            let next = self.query_timeout(addr, timeout).await?;
            let settled = next.args == reply.args;
            reply = next;
            if settled {
                break;
            }
        }
        Ok(reply)
    }

    /// Mark the intended transition on an immediate, guarded post-write read.
    /// The writer must refresh on failure or cancellation. A different value
    /// remains an ordinary observation and also reaches the writer.
    pub async fn query_write_readback(
        &self,
        addr: &str,
        exact: impl Fn(&OscMessage) -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<OscMessage> {
        self.query_received_filtered_timeout(
            addr,
            vec![],
            DEFAULT_QUERY_TIMEOUT,
            ReplyPredicate::Readback(Box::new(exact)),
        )
        .await
        .map(|(_, message)| message)
    }

    /// Query reply with the same socket receipt timestamp published on the
    /// ordered receive plane. Consumers can wait for their cache actor to
    /// reach this reply without assigning fresh times to older observations.
    pub async fn query_received_timeout(
        &self,
        addr: &str,
        timeout: Duration,
    ) -> anyhow::Result<(std::time::Instant, OscMessage)> {
        self.query_received_filtered_timeout(addr, vec![], timeout, ReplyPredicate::Shape(|_| true))
            .await
    }

    /// Query a mixer-specific OSC operation and accept only its reply shape.
    /// For example, WING node definitions and values share addresses but use
    /// different payload types. Unmatched traffic stays on the update plane.
    /// Same-address queries take turns (one pending reply slot per
    /// address); distinct addresses proceed concurrently.
    /// Encoding/send errors remove the pending reply slot.
    pub async fn query_with_args_timeout(
        &self,
        addr: &str,
        args: Vec<OscType>,
        timeout: Duration,
        accepts: fn(&OscMessage) -> bool,
    ) -> anyhow::Result<OscMessage> {
        self.query_received_filtered_timeout(addr, args, timeout, ReplyPredicate::Shape(accepts))
            .await
            .map(|(_, message)| message)
    }

    /// A plain read that accepts only one shape of reply, with the time at
    /// which that reply came in.
    pub async fn query_received_shape(
        &self,
        addr: &str,
        timeout: Duration,
        accepts: fn(&OscMessage) -> bool,
    ) -> anyhow::Result<(std::time::Instant, OscMessage)> {
        self.query_received_filtered_timeout(addr, vec![], timeout, ReplyPredicate::Shape(accepts))
            .await
    }

    /// A read whose request carries arguments. It may repeat like any other
    /// read, so the operation must not change anything in the mixer.
    pub async fn read_with_args_timeout(
        &self,
        addr: &str,
        args: Vec<OscType>,
        timeout: Duration,
        accepts: fn(&OscMessage) -> bool,
    ) -> anyhow::Result<OscMessage> {
        let accepts = ReplyPredicate::Shape(accepts);
        crate::edit::read(
            addr,
            &self.silence,
            self.query_received(addr, args, timeout, accepts, Asks::Again),
        )
        .await
        .map(|(_, message)| message)
    }

    async fn query_received_filtered_timeout(
        &self,
        addr: &str,
        args: Vec<OscType>,
        timeout: Duration,
        accepts: ReplyPredicate,
    ) -> anyhow::Result<(std::time::Instant, OscMessage)> {
        let asks = if args.is_empty() { Asks::Again } else { Asks::Once };
        crate::edit::read(
            addr,
            &self.silence,
            self.query_received(addr, args, timeout, accepts, asks),
        )
        .await
    }

    async fn query_received(
        &self,
        addr: &str,
        args: Vec<OscType>,
        timeout: Duration,
        accepts: ReplyPredicate,
        asks: Asks,
    ) -> anyhow::Result<(std::time::Instant, OscMessage)> {
        let repeats = self.retry.enabled.load(Ordering::Relaxed);
        let read = repeats && matches!(asks, Asks::Again | Asks::Health);
        let begun = std::time::Instant::now();
        let bytes = osc::encode_message(addr, args)?;
        // The few reads of an edit do not queue behind a load or a poll.
        let background = asks == Asks::Again && read && crate::edit::current().is_none();
        let (slot, _guard) = if background {
            let turn = self.background_turn(addr).await?;
            self.socket.traffic().way_is_free().await;
            turn
        } else {
            let turn = self.query_locks.of(addr);
            let turn = turn.urgent();
            let guard = if asks == Asks::Health {
                self.in_time(begun, timeout, turn).await
            } else {
                Some(turn.await)
            };
            let Some(guard) = guard else {
                anyhow::bail!("{addr}: timed out after {timeout:?}");
            };
            (None, guard)
        };
        // A new read must not take the second reply to an older one.
        let due = self.retry.draining.lock().unwrap().remove(addr);
        if let Some(due) = due {
            tokio::time::sleep_until(due.into()).await;
        }
        let begun = if asks == Asks::Health { begun } else { std::time::Instant::now() };
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .await
            .insert(addr.to_string(), PendingQuery { tx, accepts });
        if asks != Asks::Unsure {
            self.silence.asked();
        }
        if let Err(error) = self.socket.send(&bytes).await {
            self.pending.lock().await.remove(addr);
            return Err(error.into());
        }
        let reply = if read {
            let reply = self
                .await_read(addr, &bytes, begun, timeout, rx, slot)
                .await;
            // One that ended for a newer move of the control was not lost.
            if reply.is_none() && !crate::edit::replaced() {
                self.retry.paced(true, None);
            }
            reply
        } else {
            tokio::time::timeout(timeout, rx).await.ok()
        };
        let answer = reply.as_ref().and_then(|reply| reply.as_ref().ok());
        note_answer(addr, answer.map(|(_, message)| message.args.as_slice()));
        match reply.ok_or(()) {
            Ok(Ok(msg)) => Ok(msg),
            Ok(Err(_)) => anyhow::bail!("{addr}: reply channel closed"),
            Err(_) => {
                self.pending.lock().await.remove(addr);
                crate::edit::unanswered();
                anyhow::bail!("{addr}: timed out after {timeout:?}")
            }
        }
    }

    /// The address and a place in the window. A read that still waits for its
    /// place gives the address to an edit, and keeps its position.
    async fn background_turn(&self, addr: &str) -> anyhow::Result<Turn<'_>> {
        let lane = self.query_locks.of(addr);
        let mut guard = lane.turn.clone().lock_owned().await;
        let slot = self.retry.enter();
        tokio::pin!(slot);
        loop {
            tokio::select! {
                biased;
                _ = lane.wanted() => {
                    drop(guard);
                    guard = lane.turn.clone().lock_owned().await;
                }
                slot = &mut slot => return Ok((Some(slot?), guard)),
            }
        }
    }

    fn heard_since(&self, begun: std::time::Instant) -> bool {
        let since = (begun - self.started).as_micros() as u64;
        self.retry.heard.load(Ordering::Relaxed) > since
    }

    /// How long a read that began then may take. More when the mixer was heard
    /// since, because then only its reply got lost.
    fn read_limit(&self, begun: std::time::Instant, timeout: Duration) -> Duration {
        let since = (begun - self.started).as_micros() as u64;
        let heard = self.retry.heard.load(Ordering::Relaxed);
        if heard > since {
            timeout.max(RETRY_LIMIT)
        } else if heard + RETRY_RECENT.as_micros() as u64 > since {
            timeout.max(RETRY_RECENT)
        } else {
            timeout
        }
    }

    async fn in_time<T>(
        &self,
        begun: std::time::Instant,
        timeout: Duration,
        wait: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        tokio::pin!(wait);
        loop {
            let limit = self.read_limit(begun, timeout);
            let left = limit.checked_sub(begun.elapsed()).filter(|d| !d.is_zero())?;
            if let Ok(done) = tokio::time::timeout(left, &mut wait).await {
                return Some(done);
            }
        }
    }

    /// Wait for the reply to a read that was just sent, repeating the read.
    async fn await_read<'a>(
        &'a self,
        addr: &str,
        bytes: &[u8],
        begun: std::time::Instant,
        timeout: Duration,
        mut rx: oneshot::Receiver<(std::time::Instant, OscMessage)>,
        mut slot: Option<tokio::sync::SemaphorePermit<'a>>,
    ) -> Option<Result<(std::time::Instant, OscMessage), oneshot::error::RecvError>> {
        let sent = std::time::Instant::now();
        let mut interval = self.retry.interval();
        let mut repeated = false;
        let mut stays = slot.is_none() || self.retry.aside;
        // A late reply to an earlier repeat would look like a very short trip.
        let unclear = self.retry.maybe_late(addr);
        loop {
            let limit = self.read_limit(begun, timeout);
            let left = limit.checked_sub(begun.elapsed()).filter(|d| !d.is_zero())?;
            let reply = tokio::select! {
                biased;
                reply = tokio::time::timeout(interval.min(left), &mut rx) => reply.ok(),
                () = crate::edit::until_replaced(), if repeated => None,
            };
            if let Some(reply) = reply {
                let trip = sent.elapsed();
                let unclear = repeated || unclear;
                self.retry.observe(trip, unclear);
                self.retry.paced(repeated, (!unclear).then_some(trip));
                if repeated {
                    self.retry.drain(addr);
                }
                return Some(reply);
            }
            // Only the newest move of a control has to be confirmed. It waits
            // for this read to end.
            if crate::edit::replaced() {
                self.retry.drain(addr);
                return None;
            }
            if begun.elapsed() < limit {
                let patience = RETRY_ASIDE.max(self.retry.interval() * 3);
                if !stays && begun.elapsed() >= patience && self.heard_since(begun) {
                    if let Ok(place) = self.retry.unanswered.try_acquire() {
                        drop(slot.replace(place));
                        stays = true;
                    }
                }
                {
                    let now = std::time::Instant::now();
                    let mut late = self.retry.late.lock().unwrap();
                    late.retain(|_, late| late.until > now);
                    let until = now + RETRY_LATE;
                    late.insert(addr.to_string(), Late { until, used: None });
                }
                let _ = self.socket.send(bytes).await;
                self.socket.traffic().repeats();
                repeated = true;
                interval = (interval * 5 / 4).min(RETRY_SLOWEST.max(interval));
            }
        }
    }

    pub fn subscribe_meters(&self) -> broadcast::Receiver<MeterFrame> {
        self.meter_tx.subscribe()
    }

    /// Observe unsolicited controls in socket order, before any bounded
    /// subscriber queues. Keep this callback short, synchronous and free
    /// of I/O. Claimed replies and meter streams are deliberately excluded.
    pub fn set_update_observer(
        &self,
        observe: impl Fn(&OscMessage) + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        self.update_observer
            .set(Box::new(observe))
            .map_err(|_| anyhow::anyhow!("update observer already configured"))
    }

    /// Learn the address of everything this session changes with `send` and
    /// `send_checked`, as the mixer does not report that back. Keep it as short
    /// as an update observer.
    pub fn set_write_observer(
        &self,
        observe: impl Fn(&str) + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        self.write_observer
            .set(Box::new(observe))
            .map_err(|_| anyhow::anyhow!("write observer already configured"))
    }

    fn observe_write(&self, addr: &str) {
        if let Some(observe) = self.write_observer.get() {
            observe(addr);
        }
    }

    /// Desk-originated message receiver (fed by the recv loop): every
    /// non-meter message that matches no outstanding query. Drivers use
    /// this to ingest desk-side change broadcasts without polling.
    pub fn subscribe_updates(&self) -> broadcast::Receiver<OscMessage> {
        self.update_tx.subscribe()
    }

    /// Like `subscribe_updates`, including matched replies for one provider
    /// prefix. One cursor preserves their order even when a reply and its
    /// echo arrive together. Other subscribers retain the original contract.
    pub fn subscribe_updates_with_replies(
        &self,
        reply_prefix: &'static str,
    ) -> anyhow::Result<broadcast::Receiver<ControlUpdate>> {
        let (tx, rx) = broadcast::channel(256);
        self.updates_with_replies
            .set(UpdateSubscription { reply_prefix, tx })
            .map_err(|_| anyhow::anyhow!("update subscription already configured"))?;
        Ok(rx)
    }

    /// Ordered control receives, timestamped at the socket, including replies.
    pub fn subscribe_received_updates(
        &self,
    ) -> broadcast::Receiver<(std::time::Instant, OscMessage)> {
        self.received_tx.subscribe()
    }

    /// Most recent socket-received level sample; never refresh its age on replay.
    pub fn latest_meter_sample(&self) -> Option<(std::time::Instant, MeterFrame)> {
        self.latest_meter.lock().unwrap().clone()
    }

    /// Opt into an exact primary stream. Other meter messages go only to
    /// ordered receive subscribers for provider-owned bank decoding.
    pub fn set_meter_decoder(&self, decoder: MeterDecoder) -> anyhow::Result<()> {
        self.meter_decoder
            .set(decoder)
            .map_err(|_| anyhow::anyhow!("meter decoder already configured"))
    }

    /// Per-param push subscribe (VERIFIED live 2026-10-19, XR18
    /// FW 1.20, XR18 protocol notes from desk research §4):
    /// sends `/subscribe` with `sub_slot` (string, e.g. `"meters/9"`),
    /// `path` (string) and `long(1)`. The desk then streams that param's
    /// value at ~20/s addressed as the param itself; other-param changes
    /// do not leak in. Stop the stream with
    /// [`unsubscribe`](Self::unsubscribe).
    ///
    /// NOTE: `/subscribe` with one string arg, or with a `/meters/N` path,
    /// elicits NO meter flow, meter blobs need [`batchsubscribe`](Self::batchsubscribe).
    pub async fn subscribe_param(&self, sub_slot: &str, path: &str) -> anyhow::Result<()> {
        self.send(
            "/subscribe",
            vec![
                OscType::String(sub_slot.to_string()),
                OscType::String(path.to_string()),
                OscType::Long(1),
            ],
        )
        .await
    }

    /// Meter blob subscribe (VERIFIED live 2026-10-19, XR18 FW
    /// 1.20, XR18 protocol notes from desk research §4):
    /// sends `/batchsubscribe` with `sub_slot` (string, e.g.
    /// `"meters/1"`), `meter_path` (string, e.g. `"/meters/1"`) and `long`
    /// ×3 (zeros; trailing values do not gate the flow, their meaning is
    /// unknown). The desk streams blobs addressed `meters/N` (**no leading
    /// slash**) at ~20/s for ~10 s. Extend a live subscription with
    /// [`renew`](Self::renew); stopping is
    /// [`unsubscribe`](Self::unsubscribe). The no-slash blobs route into
    /// the existing meter parse path (`meters::parse_meter_message`).
    ///
    /// NOT implemented (static-only shapes, live-untested): the multi-path
    /// `/batchsubscribe` variant (n ≤ 64 paths + 3 longs in one message)
    /// and `/formatsubscribe` (several messages per packet).
    pub async fn batchsubscribe(&self, sub_slot: &str, meter_path: &str) -> anyhow::Result<()> {
        self.send(
            "/batchsubscribe",
            vec![
                OscType::String(sub_slot.to_string()),
                OscType::String(meter_path.to_string()),
                OscType::Long(0),
                OscType::Long(0),
                OscType::Long(0),
            ],
        )
        .await
    }

    /// Subscription renewal (VERIFIED live 2026-10-19, XR18 FW
    /// 1.20, XR18 protocol notes from desk research §4): sends `/renew` +
    /// `sub_slot` (string). Sent while the subscription is live it EXTENDS
    /// the stream (alive at t+14 s); sent after death it does NOT
    /// resurrect, resubscribe instead.
    pub async fn renew(&self, sub_slot: &str) -> anyhow::Result<()> {
        self.send("/renew", vec![OscType::String(sub_slot.to_string())])
            .await
    }

    /// Subscription stop (VERIFIED live 2026-10-19, XR18 FW 1.20
    /// XR18 protocol notes from desk research §4): sends `/unsubscribe` +
    /// `sub_slot` (string). Expect a few in-flight residuals after the stop.
    pub async fn unsubscribe(&self, sub_slot: &str) -> anyhow::Result<()> {
        self.send("/unsubscribe", vec![OscType::String(sub_slot.to_string())])
            .await
    }

    /// Raw socket access for driver-specific fire-and-forget flows.
    pub fn socket(&self) -> &Arc<Wire> {
        &self.socket
    }

    /// Whether this session refuses everything but reads.
    pub fn reads_only(&self) -> bool {
        self.socket.guard().reads_only()
    }

    /// For another connection to the same mixer.
    pub fn guard(&self) -> Guard {
        self.socket.guard().clone()
    }

    /// Counts of what this session sent.
    pub fn traffic(&self) -> Arc<Traffic> {
        self.socket.traffic().clone()
    }
}

/// Join-handle discipline: dropping a session aborts its recv + keepalive
/// loops. Without this every reconnect (gig wifi flapping) leaks two tasks
/// that hold the old socket `Arc` alive and keep pinging a dead peer.
impl Drop for OscSession {
    fn drop(&mut self) {
        self._recv.abort();
        if let Some(keep) = &self._keepalive {
            keep.abort();
        }
    }
}

// ---------------------------------------------------------------------------

/// A bound UDP socket with convenience send/recv helpers.
pub struct UdpPeer {
    socket: UdpSocket,
}

impl UdpPeer {
    /// Bind to `bind_addr` (e.g. `"0.0.0.0:0"` for an ephemeral port).
    /// Set `broadcast(true)` so discovery probes can use `<broadcast>:port`.
    pub async fn bind(bind_addr: &str) -> anyhow::Result<Self> {
        let socket = UdpSocket::bind(bind_addr).await?;
        socket.set_broadcast(true)?;
        Ok(Self { socket })
    }

    pub async fn ephemeral() -> anyhow::Result<Self> {
        Self::bind("0.0.0.0:0").await
    }

    pub fn local_addr(&self) -> anyhow::Result<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }

    pub async fn send_to(&self, data: &[u8], target: &str) -> anyhow::Result<usize> {
        Ok(self.socket.send_to(data, target).await?)
    }

    pub async fn recv_from(&self, buf: &mut [u8]) -> anyhow::Result<(usize, SocketAddr)> {
        Ok(self.socket.recv_from(buf).await?)
    }

    pub async fn recv_from_timeout(
        &self,
        buf: &mut [u8],
        timeout: Duration,
    ) -> anyhow::Result<(usize, SocketAddr)> {
        Ok(tokio::time::timeout(timeout, self.socket.recv_from(buf)).await??)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    pub(super) async fn loopback_pair() -> (OscSession, Arc<UdpSocket>) {
        let mixer = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mixer_addr = mixer.local_addr().unwrap();
        let client_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        client_sock.connect(mixer_addr).await.unwrap();
        let session = OscSession::from_connected_socket(client_sock, None);
        (session, mixer)
    }

    #[tokio::test]
    async fn query_response_roundtrip() {
        let (session, mixer) = loopback_pair().await;
        let mixer_addr = session.socket().peer_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            let (n, peer) = mixer.recv_from(&mut buf).await.unwrap();
            let _ = mixer.connect(peer).await;
            let packet = osc::decode_packet(&buf[..n]).unwrap();
            for msg in osc::flatten(packet) {
                assert_eq!(msg.addr, "/info");
                let _ = mixer_addr;
                let reply = osc::encode_message(
                    "/info",
                    vec![
                        OscType::String("XR18".into()),
                        OscType::String("1.22".into()),
                    ],
                )
                .unwrap();
                mixer.send(&reply).await.unwrap();
            }
        });
        let reply = session
            .query_timeout("/info", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(osc::string_args(&reply), vec!["XR18", "1.22"]);
    }

    #[tokio::test]
    async fn keepalive_config_shape() {
        let cfg = KeepaliveConfig::xremote();
        assert_eq!(cfg.addr, "/xremote");
        assert_eq!(cfg.interval, Duration::from_secs(5));
        let bytes = osc::query_message(&cfg.addr).unwrap();
        let msgs = osc::flatten(osc::decode_packet(&bytes).unwrap());
        assert_eq!(msgs[0].addr, "/xremote");
        assert!(msgs[0].args.is_empty());
    }

    /// Gig wifi: nobody answers. The query must fail fast with a timeout
    /// error, never hang the caller.
    #[tokio::test]
    async fn query_timeout_is_clean_error() {
        let (session, _mixer) = loopback_pair().await;
        let res = tokio::time::timeout(
            Duration::from_secs(5),
            session.query_timeout("/no/reply", Duration::from_millis(50)),
        )
        .await
        .expect("query must not hang");
        let err = res.unwrap_err();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected error: {err}"
        );
    }

    /// A timed-out query must drop its pending entry: the late reply to
    /// attempt #1 must not steal the reply slot of attempt #2 (which would
    /// hang it forever on a flaky link).
    #[tokio::test]
    async fn query_timeout_cleans_stale_entry() {
        let (session, mixer) = loopback_pair().await;
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65535];
            let mut seen = 0u32;
            loop {
                let Ok((n, peer)) = mixer.recv_from(&mut buf).await else {
                    break;
                };
                let Ok(packet) = osc::decode_packet(&buf[..n]) else {
                    continue;
                };
                for msg in osc::flatten(packet) {
                    if msg.addr == "/info" && msg.args.is_empty() {
                        seen += 1;
                        if seen >= 2 {
                            let reply = osc::encode_message(
                                "/info",
                                vec![rosc::OscType::String("late".into())],
                            )
                            .unwrap();
                            let _ = mixer.send_to(&reply, peer).await;
                        }
                    }
                }
            }
        });
        let err = session
            .query_timeout("/info", Duration::from_millis(100))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("timed out"));
        let reply = session
            .query_timeout("/info", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(osc::string_args(&reply), vec!["late"]);
    }

    /// `UdpPeer` timeout reads fail fast with an error, never block.
    #[tokio::test]
    async fn udp_peer_recv_timeout_is_clean_error() {
        let peer = UdpPeer::ephemeral().await.unwrap();
        let mut buf = vec![0u8; 2048];
        let start = std::time::Instant::now();
        let res = tokio::time::timeout(
            Duration::from_secs(5),
            peer.recv_from_timeout(&mut buf, Duration::from_millis(50)),
        )
        .await
        .expect("recv must not hang");
        assert!(res.is_err(), "expected timeout error, got a datagram");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    /// Dropping a session must terminate its recv + keepalive tasks. They share
    /// the wire with the session, so the last of them lets go of the socket.
    #[tokio::test]
    async fn dropped_session_aborts_background_tasks() {
        let mixer = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mixer_addr = mixer.local_addr().unwrap();
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.connect(mixer_addr).await.unwrap();
        {
            let session = OscSession::from_connected_socket(
                sock.clone(),
                Some(KeepaliveConfig {
                    addr: "/xremote".into(),
                    interval: Duration::from_millis(10),
                }),
            );
            assert_eq!(Arc::strong_count(session.socket()), 3);
            assert_eq!(Arc::strong_count(&sock), 2);
            drop(session);
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if Arc::strong_count(&sock) == 1 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "background tasks leaked: strong_count={}",
                Arc::strong_count(&sock)
            );
            tokio::task::yield_now().await;
        }
    }

    /// After drop, the keepalive task must stop pinging: drain in-flight
    /// pings, wait several intervals, then assert radio silence.
    #[tokio::test]
    async fn dropped_session_stops_keepalive() {
        let mixer = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mixer_addr = mixer.local_addr().unwrap();
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        sock.connect(mixer_addr).await.unwrap();
        let session = OscSession::from_connected_socket(
            sock,
            Some(KeepaliveConfig {
                addr: "/xremote".into(),
                interval: Duration::from_millis(10),
            }),
        );
        let mut buf = vec![0u8; 2048];
        let mut got = 0;
        while got < 2 {
            tokio::time::timeout(Duration::from_millis(500), mixer.recv(&mut buf))
                .await
                .expect("keepalive should fire while session lives")
                .unwrap();
            got += 1;
        }
        drop(session);
        loop {
            match mixer.try_recv(&mut buf) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                _ => {}
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        match mixer.try_recv(&mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("keepalive task survived drop: {other:?}"),
        }
    }

    /// Reconnect storm: rapid connect/drop cycles (flapping venue wifi)
    /// must neither hang nor poison the next session.
    #[tokio::test]
    async fn reconnect_storm_stays_usable() {
        let blackhole = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let peer = blackhole.local_addr().unwrap();
        let start = std::time::Instant::now();
        for _ in 0..30 {
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            sock.connect(peer).await.unwrap();
            let session = OscSession::from_connected_socket(
                sock,
                Some(KeepaliveConfig {
                    addr: "/xremote".into(),
                    interval: Duration::from_millis(5),
                }),
            );
            drop(session);
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "reconnect storm hung"
        );
        let (session, mixer) = loopback_pair().await;
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            let Ok((n, peer)) = mixer.recv_from(&mut buf).await else {
                return;
            };
            let Ok(packet) = osc::decode_packet(&buf[..n]) else {
                return;
            };
            for msg in osc::flatten(packet) {
                if msg.addr == "/info" {
                    let reply =
                        osc::encode_message("/info", vec![rosc::OscType::String("back".into())])
                            .unwrap();
                    let _ = mixer.send_to(&reply, peer).await;
                }
            }
        });
        let reply = session
            .query_timeout("/info", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(osc::string_args(&reply), vec!["back"]);
    }

    /// Slow meter consumer must not kill the relay: flood 200 blobs (past
    /// the 64-frame broadcast buffer) with nobody reading, then prove a
    /// query still round-trips and the lagging reader sees `Lagged`
    /// (skip-and-continue, the semantics the serve relay relies on).
    #[tokio::test]
    async fn meter_flood_does_not_block_queries() {
        let (session, mixer) = loopback_pair().await;
        let mut meters = session.subscribe_meters();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65535];
            loop {
                let Ok((n, peer)) = mixer.recv_from(&mut buf).await else {
                    break;
                };
                let Ok(packet) = osc::decode_packet(&buf[..n]) else {
                    continue;
                };
                for msg in osc::flatten(packet) {
                    if msg.addr == "/info" && msg.args.is_empty() {
                        for _ in 0..200 {
                            let blob = crate::meters::build_meter_blob(&[0.1, 0.5]);
                            let bytes =
                                osc::encode_message("/meters/1", vec![rosc::OscType::Blob(blob)])
                                    .unwrap();
                            let _ = mixer.send_to(&bytes, peer).await;
                        }
                        let reply =
                            osc::encode_message("/info", vec![rosc::OscType::String("ok".into())])
                                .unwrap();
                        let _ = mixer.send_to(&reply, peer).await;
                    }
                }
            }
        });
        let reply = session
            .query_timeout("/info", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(osc::string_args(&reply), vec!["ok"]);
        match meters.try_recv() {
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            other => panic!("expected lagged meter backlog, got {other:?}"),
        }
    }

    /// Read one datagram off the fake mixer and flatten it to a single message.
    async fn capture_one(mixer: &Arc<UdpSocket>) -> OscMessage {
        let mut buf = vec![0u8; 65535];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), mixer.recv_from(&mut buf))
            .await
            .expect("desk datagram must arrive")
            .unwrap();
        let mut msgs = osc::flatten(osc::decode_packet(&buf[..n]).unwrap());
        assert_eq!(msgs.len(), 1);
        msgs.pop().unwrap()
    }

    /// §4 VERIFIED wire form: `/subscribe meters/9 /ch/14/mix/fader 1`
    /// (sub + path strings, `long` count).
    #[tokio::test]
    async fn subscribe_param_wire_shape() {
        let (session, mixer) = loopback_pair().await;
        session
            .subscribe_param("meters/9", "/ch/14/mix/fader")
            .await
            .unwrap();
        let msg = capture_one(&mixer).await;
        assert_eq!(msg.addr, "/subscribe");
        assert_eq!(
            msg.args,
            vec![
                OscType::String("meters/9".into()),
                OscType::String("/ch/14/mix/fader".into()),
                OscType::Long(1),
            ]
        );
    }

    /// §4 VERIFIED wire form: `/batchsubscribe meters/1 /meters/1 0 0 0`
    /// (sub + path strings, three `long` zeros).
    #[tokio::test]
    async fn batchsubscribe_wire_shape() {
        let (session, mixer) = loopback_pair().await;
        session
            .batchsubscribe("meters/1", "/meters/1")
            .await
            .unwrap();
        let msg = capture_one(&mixer).await;
        assert_eq!(msg.addr, "/batchsubscribe");
        assert_eq!(
            msg.args,
            vec![
                OscType::String("meters/1".into()),
                OscType::String("/meters/1".into()),
                OscType::Long(0),
                OscType::Long(0),
                OscType::Long(0),
            ]
        );
    }

    /// §4 VERIFIED wire forms: `/renew` + sub, `/unsubscribe` + sub
    /// (single string arg each).
    #[tokio::test]
    async fn renew_and_unsubscribe_wire_shapes() {
        let (session, mixer) = loopback_pair().await;
        session.renew("meters/1").await.unwrap();
        let msg = capture_one(&mixer).await;
        assert_eq!(msg.addr, "/renew");
        assert_eq!(msg.args, vec![OscType::String("meters/1".into())]);
        session.unsubscribe("meters/9").await.unwrap();
        let msg = capture_one(&mixer).await;
        assert_eq!(msg.addr, "/unsubscribe");
        assert_eq!(msg.args, vec![OscType::String("meters/9".into())]);
    }

    /// Desk-addressed blobs WITHOUT the leading slash (`meters/1`, the
    /// `/batchsubscribe` reply form) must reach the meter channel exactly
    /// like the slashed form, both through the session recv loop.
    #[tokio::test]
    async fn no_slash_meter_blob_reaches_meter_channel() {
        let (session, mixer) = loopback_pair().await;
        let mut meters = session.subscribe_meters();
        let client = session.socket().local_addr().unwrap();
        for addr in ["meters/1", "/meters/1"] {
            let blob = crate::meters::build_meter_blob(&[0.1, 0.5]);
            let bytes = osc::encode_message(addr, vec![rosc::OscType::Blob(blob)]).unwrap();
            mixer.send_to(&bytes, client).await.unwrap();
            let frame = tokio::time::timeout(Duration::from_secs(2), meters.recv())
                .await
                .expect("meter frame must arrive")
                .unwrap();
            assert_eq!(frame.levels.len(), 2, "{addr}");
        }
    }
}

#[cfg(test)]
mod typed_query_tests {
    use super::*;

    #[tokio::test]
    async fn typed_query_keeps_same_address_values_and_late_blobs_out_of_reply_slot() {
        let (session, mixer) = super::tests::loopback_pair().await;
        let mut updates = session.subscribe_updates();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            let (n, peer) = mixer.recv_from(&mut buf).await.unwrap();
            let request = osc::flatten(osc::decode_packet(&buf[..n]).unwrap());
            assert_eq!(request[0].args, vec![OscType::Blob(vec![0xdd])]);
            let value = osc::encode_message("/delay", vec![OscType::Float(12.)]).unwrap();
            let blob = osc::encode_message("/delay", vec![OscType::Blob(vec![0xde])]).unwrap();
            // Neither this value nor another-address blob can complete DD.
            mixer.send_to(&value, peer).await.unwrap();
            mixer
                .send_to(
                    &osc::encode_message("/other", vec![OscType::Blob(vec![0xde])]).unwrap(),
                    peer,
                )
                .await
                .unwrap();
            mixer.send_to(&blob, peer).await.unwrap();
            let (n, _) = mixer.recv_from(&mut buf).await.unwrap();
            let request = osc::flatten(osc::decode_packet(&buf[..n]).unwrap());
            assert!(request[0].args.is_empty());
            // A delayed DD response must not complete the numeric read.
            mixer.send_to(&blob, peer).await.unwrap();
            mixer.send_to(&value, peer).await.unwrap();
        });
        let blob = session
            .query_with_args_timeout(
                "/delay",
                vec![OscType::Blob(vec![0xdd])],
                Duration::from_secs(2),
                |msg| matches!(msg.args.as_slice(), [OscType::Blob(_)]),
            )
            .await
            .unwrap();
        assert_eq!(blob.args, vec![OscType::Blob(vec![0xde])]);
        let value = session
            .query_with_args_timeout("/delay", vec![], Duration::from_secs(2), |msg| {
                matches!(msg.args.as_slice(), [OscType::Float(_)])
            })
            .await
            .unwrap();
        assert_eq!(value.args, vec![OscType::Float(12.)]);
        assert_eq!(
            updates.recv().await.unwrap().args,
            vec![OscType::Float(12.)]
        );
        assert_eq!(updates.recv().await.unwrap().addr, "/other");
        assert_eq!(
            updates.recv().await.unwrap().args,
            vec![OscType::Blob(vec![0xde])]
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn wrong_shape_times_out_and_releases_pending_slot_for_next_query() {
        let (session, mixer) = super::tests::loopback_pair().await;
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            for _ in 0..2 {
                let (_, peer) = mixer.recv_from(&mut buf).await.unwrap();
                mixer
                    .send_to(
                        &osc::encode_message("/delay", vec![OscType::Float(2.)]).unwrap(),
                        peer,
                    )
                    .await
                    .unwrap();
            }
        });
        assert!(session
            .query_with_args_timeout(
                "/delay",
                vec![OscType::Blob(vec![0xdd])],
                Duration::from_millis(50),
                |msg| matches!(msg.args.as_slice(), [OscType::Blob(_)])
            )
            .await
            .is_err());
        assert!(session.pending.lock().await.is_empty());
        assert_eq!(
            session.query("/delay").await.unwrap().args,
            vec![OscType::Float(2.)]
        );
        task.await.unwrap();
    }
    #[tokio::test]
    async fn typed_query_send_failure_does_not_leave_a_pending_reply_slot() {
        let (session, _mixer) = super::tests::loopback_pair().await;
        let result = session
            .query_with_args_timeout(
                "/oversized",
                vec![OscType::Blob(vec![0; 70_000])],
                Duration::from_secs(1),
                |_| true,
            )
            .await;
        assert!(result.is_err());
        assert!(session.pending.lock().await.is_empty());
    }
}
