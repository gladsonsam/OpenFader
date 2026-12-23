//! XR18 RTA100, verified on FW1.20. See XR18 RTA verification notes.
//! This actor shares the driver OSC session; selector queries run concurrently
//! with hydration and never enter the strip poll budget. It is the sole writer for the shared selector. Other
//! desk clients can take over; we then relinquish ownership instead of fighting.
use openfader_core::{
    rta::{SpectrumAction, SpectrumAuthorization, SpectrumSelection},
    AudioSpectrum, StripId,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

mod priority;
use priority::{Bank, Priority};

type Authorization = Arc<dyn Fn() -> bool + Send + Sync>;
const SELECTOR: &str = "/-stat/rta";
const SOURCE: &str = "/-stat/rta/source";
const POSITION: &str = "/-stat/rta/pos";
const POSITIONS: [&str; 2] = ["pre EQ", "post EQ"];
const TIMEOUT: Duration = Duration::from_millis(300);
const SETTLE: Duration = Duration::from_millis(250);
const FRESH: Duration = Duration::from_millis(750);
// Keep lease ownership private. Every listener may display the spectrum,
// only the requesting operator may review a temporary change from it.
type Cache = Arc<Mutex<Option<(String, AudioSpectrum, Authorization)>>>;
type Updates = broadcast::Receiver<(Instant, OscMessage)>;

struct Request {
    owner: String,
    strip: Option<StripId>,
    action: SpectrumAction,
    authorize: Authorization,
    stop: bool,
    reply: oneshot::Sender<Result<Option<SpectrumSelection>, String>>,
}

pub struct RtaStream {
    tx: mpsc::Sender<Request>,
    cache: Cache,
}

/// The desk `_rtasrctxt` table, mapped to our topology.
fn source_strip(source: i32) -> Option<StripId> {
    Some(StripId(match source {
        0..=15 => source as u16,
        16 => 35,
        17..=20 => (source - 1) as u16,
        21..=26 => (source - 1) as u16,
        27..=30 => (source - 1) as u16,
        31 => 30,
        _ => return None, // Monitor has no strip.
    }))
}
fn strip_source(strip: StripId) -> anyhow::Result<i32> {
    match strip.0 {
        0..=15 => Ok(strip.0 as i32),
        16..=29 => Ok(strip.0 as i32 + 1),
        30 => Ok(31),
        35 => Ok(16),
        _ => anyhow::bail!("xair: this strip has no RTA audio source"),
    }
}
fn source_label(source: i32) -> String {
    match source {
        0..=15 => format!("Ch{:02}", source + 1),
        16 => "Aux".into(),
        17..=20 => format!("FX{} return", source - 16),
        21..=26 => format!("Bus{}", source - 20),
        27..=30 => format!("FX{} send", source - 26),
        31 => "Main LR".into(),
        32 => "Monitor".into(),
        _ => format!("source {source}"),
    }
}
fn selector(msg: &OscMessage) -> Option<(i32, i32)> {
    match msg.args.as_slice() {
        [OscType::Int(s @ 0..=32), OscType::Int(p @ 0..=1)] => Some((*s, *p)),
        _ => None,
    }
}
/// Exact count and length gate; never use the linear strip-meter decoder.
fn bins(msg: &OscMessage) -> Option<Vec<f32>> {
    if !matches!(msg.addr.as_str(), "/meters/4" | "meters/4") {
        return None;
    }
    let [OscType::Blob(blob)] = msg.args.as_slice() else {
        return None;
    };
    if blob.len() != 204 || i32::from_le_bytes(blob[..4].try_into().ok()?) != 100 {
        return None;
    }
    Some(
        blob[4..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 256.0)
            .collect(),
    )
}
async fn read(session: &OscSession) -> anyhow::Result<(i32, i32)> {
    // A node SET emits an empty parent ACK at this same address. It is not
    // a selector value and must never satisfy association/readback.
    for _ in 0..3 {
        let msg = session.query_timeout(SELECTOR, TIMEOUT).await?;
        if let Some(value) = selector(&msg) {
            return Ok(value);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("xair: no complete RTA selector readback")
}
fn selector_node(msg: &OscMessage) -> bool {
    msg.addr == "/node"
        && matches!(msg.args.as_slice(), [OscType::String(s)] if s.lines().any(|line| line.starts_with(SELECTOR)))
}

fn matches_selector(msg: &OscMessage, expected: (i32, i32)) -> bool {
    match msg.addr.as_str() {
        SELECTOR => selector(msg) == Some(expected),
        SOURCE => matches!(msg.args.as_slice(), [OscType::Int(v)] if *v == expected.0),
        POSITION => matches!(msg.args.as_slice(), [OscType::Int(v)] if *v == expected.1),
        "/node" => !selector_node(msg),
        _ => true,
    }
}

#[derive(Debug)]
struct SoloChanged;

impl std::fmt::Display for SoloChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RTA solo changed")
    }
}

/// Check the ordered socket feed at dispatch. A peer can move the selector
/// and put it back between two matching reads.
fn unchanged(
    updates: &mut Updates,
    expected: (i32, i32),
    bank: Option<Bank>,
) -> anyhow::Result<()> {
    loop {
        let (at, msg) = match updates.try_recv() {
            Ok(update) => update,
            Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
            Err(_) => anyhow::bail!("RTA selector updates interrupted"),
        };
        anyhow::ensure!(
            matches_selector(&msg, expected),
            "RTA source changed elsewhere"
        );
        if bank.is_some_and(|b| b.conflicts(at, &msg)) {
            return Err(anyhow::Error::msg(SoloChanged));
        }
    }
}

/// Accept our empty ACK and the old selector until the first confirmed
/// target. A third source, even briefly, breaks ownership. Do not discard
/// solo transitions together with the old meter samples.
fn observed_move(
    updates: &mut Updates,
    before: (i32, i32),
    lease: &mut Lease,
) -> anyhow::Result<()> {
    let mut confirmed = before == lease.selected;
    loop {
        let (at, msg) = match updates.try_recv() {
            Ok(update) => update,
            Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
            Err(_) => anyhow::bail!("RTA selector updates interrupted"),
        };
        lease.observe_solo(at, &msg);
        if msg.addr == SELECTOR {
            if before != lease.selected && msg.args.is_empty() {
                continue;
            }
            if !confirmed && selector(&msg) == Some(before) {
                continue;
            }
            confirmed = true;
        }
        anyhow::ensure!(
            matches_selector(&msg, lease.selected),
            "RTA source changed elsewhere"
        );
    }
}

async fn dispatch(
    session: &OscSession,
    updates: &mut Updates,
    before: (i32, i32),
    value: (i32, i32),
    bank: Option<Bank>,
    combined: bool,
    check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
) -> anyhow::Result<()> {
    if before == value {
        check()?;
        return unchanged(updates, before, bank);
    }
    let cursor = Mutex::new(updates);
    let ready = || {
        check()?;
        if bank.is_some_and(|b| !b.fresh()) {
            return Err(anyhow::Error::msg(SoloChanged));
        }
        unchanged(&mut cursor.lock().unwrap(), before, bank)
    };
    if combined {
        let both = vec![OscType::Int(value.0), OscType::Int(value.1)];
        return session.send_checked(SELECTOR, both, &ready).await;
    }
    let mut leaves = Vec::new();
    if before.0 != value.0 {
        leaves.push((SOURCE, value.0));
    }
    if before.1 != value.1 {
        leaves.push((POSITION, value.1));
    }
    for (i, (leaf, value)) in leaves.into_iter().enumerate() {
        // One check covers the move. Half a move must not look like a refusal.
        let first = || if i == 0 { ready() } else { Ok(()) };
        session
            .send_checked(leaf, vec![OscType::Int(value)], &first)
            .await?;
    }
    Ok(())
}

async fn confirm(session: &OscSession, value: (i32, i32)) -> anyhow::Result<()> {
    // The desk applies node writes asynchronously, after its empty ACK.
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if read(session).await? == value {
            return Ok(());
        }
    }
    anyhow::bail!("xair: RTA selector readback mismatch")
}

struct Lease {
    owner: String,
    epoch: u64,
    original: (i32, i32),
    selected: (i32, i32),
    priority: Option<Priority>,
    authorize: Authorization,
    combined: bool,
}

impl Lease {
    fn base(&self) -> Option<StripId> {
        self.priority
            .as_ref()
            .map(|p| p.base)
            .or_else(|| source_strip(self.selected.0))
    }

    fn measured(&self) -> Option<(i32, i32)> {
        match &self.priority {
            Some(priority) => priority.target().filter(|s| *s == self.selected),
            None => Some(self.selected),
        }
    }

    fn observe_solo(&mut self, at: Instant, msg: &OscMessage) -> bool {
        if let Some(priority) = &mut self.priority {
            if priority.bank.is_some_and(|b| b.conflicts(at, msg)) {
                priority.bank = None;
                return true;
            }
        }
        false
    }

    async fn refresh(
        &mut self,
        session: &OscSession,
        updates: &mut Updates,
        authorized: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<(i32, i32)>> {
        let Ok(before) = read(session).await else {
            return Ok(None);
        };
        anyhow::ensure!(before == self.selected, "RTA source changed");
        let Some(priority) = &mut self.priority else {
            return Ok(Some(before));
        };
        priority.refresh(session).await;
        let Some(target) = priority.target() else {
            return Ok(None);
        };
        if target != before {
            if let Err(error) = dispatch(
                session,
                updates,
                before,
                target,
                priority.bank,
                self.combined,
                authorized,
            )
            .await
            {
                // A solo can change independently of the shared selector.
                // Keep its restore obligation, then wait for a fresh bank.
                if error.is::<SoloChanged>() || authorized().is_err() {
                    priority.bank = None;
                    return Ok(None);
                }
                return Err(error);
            }
            self.selected = target;
            if confirm(session, target).await.is_err() {
                return Ok(None);
            }
            observed_move(updates, before, self)?;
        }
        Ok(self.measured())
    }

    async fn restore(&self, session: &OscSession, updates: &mut Updates) -> anyhow::Result<()> {
        if self.original != self.selected && read(session).await? == self.selected {
            dispatch(
                session,
                updates,
                self.selected,
                self.original,
                None,
                self.combined,
                &|| Ok(()),
            )
            .await?;
            confirm(session, self.original).await?;
        }
        Ok(())
    }
}

impl RtaStream {
    pub fn start(
        session: Arc<OscSession>,
        generation: u64,
        live: Arc<AtomicU64>,
        combined: bool,
        mut resting: watch::Receiver<bool>,
    ) -> Self {
        let (tx, mut requests) = mpsc::channel::<Request>(16);
        let cache: Cache = Arc::new(Mutex::new(None));
        let shared = cache.clone();
        tokio::spawn(async move {
            let mut updates = session.subscribe_received_updates();
            let mut lease: Option<Lease> = None;
            // A desk takeover also suspends automatic channel-follow requests.
            // Only a release or an explicit resume permits a fresh acquisition.
            let mut suspended = HashSet::new();
            let mut current = None;
            let mut confirmed = Instant::now() - Duration::from_secs(10);
            let mut ready = Instant::now() + SETTLE;
            let mut epoch = generation << 32;
            let mut check = tokio::time::interval(Duration::from_millis(500));
            check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut renewal = tokio::time::interval(crate::addrs::METER_RENEW_INTERVAL);
            renewal.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    req = requests.recv() => {
                        // Closing the driver/client restores only a still-owned selector.
                        let Some(req) = req else { break; };
                        let resume = matches!(req.action, SpectrumAction::Resume | SpectrumAction::SoloPriority { resume: true });
                        let priority_mode = matches!(req.action, SpectrumAction::SoloPriority { .. }
                            | SpectrumAction::Retarget { solo_priority: true, .. });
                        if req.strip.is_some() {
                            if req.reply.is_closed() { continue; }
                            if generation != live.load(Ordering::Acquire) || req.owner.is_empty() || !(req.authorize)() {
                                let _ = req.reply.send(Err("RTA session changed".into()));
                                continue;
                            }
                            // A rejected client must not interrupt the active owner's stream.
                            if lease.as_ref().is_some_and(|l| l.owner != req.owner) {
                                let _ = req.reply.send(Err("RTA in use".into()));
                                continue;
                            }
                            // A new request cannot re-authorize a measurement
                            // captured by a lapsed lease before its next poll.
                            if lease.as_ref().is_some_and(|l| !(l.authorize)()) {
                                let _ = req.reply.send(Err("RTA session changed".into()));
                                continue;
                            }
                            if suspended.contains(&req.owner) && !resume {
                                let _ = req.reply.send(Err("RTA source changed".into()));
                                continue;
                            }
                            // An old idle menu must not retarget a recovered stream.
                            if resume && lease.as_ref().is_some_and(|l|
                                l.base() != req.strip ||
                                shared.lock().unwrap().as_ref().is_some_and(|(_, frame, _)| frame.received_at.elapsed() < FRESH))
                            {
                                let _ = req.reply.send(Err("RTA already active".into()));
                                continue;
                            }
                        }
                        // A menu selection may replace only the measurement it
                        // was opened on. While multiple solos pause the graph,
                        // the same owner can still turn priority off in place.
                        if let SpectrumAction::Retarget { epoch: expected, .. } = req.action {
                            let valid = lease.as_ref().is_some_and(|l| {
                                if l.owner != req.owner || !(l.authorize)() {
                                    return false;
                                }
                                if current.is_none() {
                                    return !priority_mode && l.priority.is_some()
                                        && l.base() == req.strip && l.epoch == expected;
                                }
                                epoch == expected && confirmed.elapsed() < FRESH
                                    && l.measured() == current
                                    && shared.lock().unwrap().as_ref().is_some_and(|(owner, frame, _)| {
                                        owner == &req.owner && frame.epoch == expected
                                            && frame.received_at.elapsed() < FRESH
                                    })
                            });
                            if !valid {
                                let _ = req.reply.send(Err("RTA source changed".into()));
                                continue;
                            }
                        }
                        // A position edit can never acquire or retarget a lease.
                        // Reject a stale popup without disrupting the live stream.
                        let mut position = lease.as_ref().map_or(0, |l| l.selected.1);
                        if let SpectrumAction::Position(expected, label) = &req.action {
                            let Some(index) = POSITIONS.iter().position(|p| p == label) else {
                                let _ = req.reply.send(Err("RTA position unavailable".into()));
                                continue;
                            };
                            let aligned = shared.lock().unwrap().as_ref().is_some_and(|(owner, frame, _)| {
                                owner == &req.owner && frame.epoch == *expected && epoch == *expected
                                    && frame.strip == req.strip && frame.received_at.elapsed() < FRESH
                            });
                            if !aligned || confirmed.elapsed() >= FRESH
                                || !lease.as_ref().is_some_and(|l|
                                    l.owner == req.owner && l.priority.is_none() && Some(l.selected) == current
                                        && (0..=15).contains(&l.selected.0)
                                        && source_strip(l.selected.0) == req.strip)
                            {
                                let _ = req.reply.send(Err("RTA source changed".into()));
                                continue;
                            }
                            position = index as i32;
                        }
                        let result: anyhow::Result<Option<SpectrumSelection>> = async {
                            if req.strip.is_none() {
                                if req.owner.is_empty() {
                                    suspended.clear();
                                } else {
                                    suspended.remove(&req.owner);
                                }
                                if lease.as_ref().is_some_and(|l| req.owner.is_empty() || l.owner == req.owner) {
                                    let old = lease.take().unwrap();
                                    *shared.lock().unwrap() = None;
                                    current = None;
                                    // Compare before restoring; never overwrite another client's move.
                                    old.restore(&session, &mut updates).await?;
                                    ready = Instant::now() + SETTLE;
                                    epoch += 1;
                                }
                                return Ok(None);
                            }
                            let source = strip_source(req.strip.unwrap())?;
                            // No previous lease to defend on initial acquisition.
                            if lease.is_none() { updates = updates.resubscribe(); }
                            let before = read(&session).await?;
                            if let Some(old) = &lease {
                                if before != old.selected {
                                    suspended.insert(old.owner.clone());
                                    lease = None;
                                    anyhow::bail!("RTA source changed");
                                }
                            }
                            let original = lease.as_ref().map_or(before, |l| l.original);
                            let input = (0..=15).contains(&source);
                            let priority = if priority_mode {
                                Some(Priority::new(&session, req.strip.unwrap(), position).await)
                            } else {
                                None
                            };
                            let selected = match &priority {
                                Some(priority) => priority.target().unwrap_or(before),
                                None => (source, if input { position } else { 0 }),
                            };
                            let bank = priority.as_ref().and_then(|p| p.bank);
                            let authorized = || {
                                anyhow::ensure!(!req.reply.is_closed() && generation == live.load(Ordering::Acquire) && (req.authorize)(),
                                    "RTA session changed");
                                Ok(())
                            };
                            authorized()?;
                            *shared.lock().unwrap() = None;
                            current = None;
                            epoch += 1;
                            session.send("/meters", vec![OscType::String("/meters/4".into())]).await?;
                            if let Err(error) = dispatch(&session, &mut updates, before, selected, bank, combined, &authorized).await {
                                if !error.is::<SoloChanged>() && authorized().is_ok() {
                                    if let Some(old) = lease.take() { suspended.insert(old.owner); }
                                }
                                return Err(error);
                            }
                            // Keep the original across position changes. Only a sent
                            // command can create a compare-and-restore obligation.
                            lease = Some(Lease {
                                owner: req.owner.clone(), epoch, original, selected, priority,
                                authorize: req.authorize.clone(), combined,
                            });
                            if selected != before { confirm(&session, selected).await?; }
                            let verified = read(&session).await?;
                            let active = lease.as_mut().unwrap();
                            if verified != selected || observed_move(&mut updates, before, active).is_err() {
                                suspended.insert(req.owner.clone());
                                lease = None;
                                anyhow::bail!("RTA source changed");
                            }
                            authorized()?;
                            suspended.remove(&req.owner);
                            current = active.measured();
                            confirmed = Instant::now();
                            ready = Instant::now() + SETTLE;
                            Ok(Some(SpectrumSelection {
                                epoch,
                                position: POSITIONS[selected.1 as usize].into(),
                                choices: if input && !priority_mode { POSITIONS.map(String::from).to_vec() } else { vec![] },
                                sources: (0..=31).filter_map(source_strip).map(|s| s.0).collect(),
                                solo_priority: Some(priority_mode),
                            }))
                        }.await;
                        if result.is_err() { *shared.lock().unwrap() = None; current = None; }
                        let _ = req.reply.send(result.map_err(|e| e.to_string()));
                        if req.stop { break; }
                    }
                    _ = renewal.tick() => {
                        // The source stays borrowed while nobody looks.
                        if *resting.borrow() || !lease.as_ref().is_some_and(|l| (l.authorize)()) { continue; }
                        let _ = session.send("/meters", vec![OscType::String("/meters/4".into())]).await;
                    }
                    // Somebody looks again, and the bands come back at once.
                    Ok(()) = resting.changed() => renewal.reset_immediately(),
                    _ = check.tick() => {
                        let Some(active) = &mut lease else { continue };
                        let auth = active.authorize.clone();
                        let authorized = || {
                            anyhow::ensure!(generation == live.load(Ordering::Acquire) && auth(), "RTA session changed");
                            Ok(())
                        };
                        if authorized().is_err() {
                            current = None;
                            *shared.lock().unwrap() = None;
                            let old = lease.take().unwrap();
                            suspended.insert(old.owner.clone());
                            let _ = old.restore(&session, &mut updates).await;
                            continue;
                        }
                        let measured = match active.refresh(&session, &mut updates, &authorized).await {
                            Ok(value) => value,
                            Err(_) => {
                                let old = lease.take().unwrap();
                                suspended.insert(old.owner);
                                None
                            }
                        };
                        if measured != current || confirmed.elapsed() >= FRESH {
                            *shared.lock().unwrap() = None;
                            epoch += 1;
                            ready = Instant::now() + SETTLE;
                        }
                        current = measured;
                        confirmed = Instant::now();
                    }
                    msg = updates.recv() => {
                        match msg {
                            Ok((_, msg)) if lease.as_ref().is_some_and(|l| !matches_selector(&msg, l.selected)) => {
                                current = None;
                                *shared.lock().unwrap() = None;
                                epoch += 1;
                                if let Some(old) = lease.take() {
                                    suspended.insert(old.owner);
                                }
                            }
                            Ok((received_at, msg)) => {
                                let Some(active) = &mut lease else { continue; };
                                if active.observe_solo(received_at, &msg) {
                                    current = None;
                                    epoch += 1;
                                    *shared.lock().unwrap() = None;
                                    continue;
                                }
                                if let (Some((source, pos)), Some(bins_db)) = (current, bins(&msg)) {
                                    if received_at < ready || confirmed.elapsed() > FRESH
                                        || active.measured() != current || !(active.authorize)() { continue; }
                                    let frame = AudioSpectrum {
                                        strip: source_strip(source), received_at, bins_db,
                                        priority_base: active.priority.as_ref().map(|p| p.base),
                                        selector_epoch: Some(active.epoch),
                                        // The 100-bar display renders equal-width bars on a
                                        // log(20)..log(20000) axis: these are band EDGES.
                                        band_edges_hz: (0..=100).map(|i| 20.0 * 1000f32.powf(i as f32 / 100.0)).collect(),
                                        source: source_label(source),
                                        position: POSITIONS[pos as usize].into(), epoch,
                                    };
                                    *shared.lock().unwrap() = Some((active.owner.clone(), frame, active.authorize.clone()));
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                current = None; *shared.lock().unwrap() = None;
                                if let Some(old) = lease.take() { suspended.insert(old.owner); }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            *shared.lock().unwrap() = None;
            if let Some(old) = lease {
                let _ = old.restore(&session, &mut updates).await;
            }
            // Session drop stops receive + keepalive. Meter subscription expires
            // on the desk; no global subscription or audio settings are touched.
        });
        Self { tx, cache }
    }
    // A cached measurement must belong to a continuous lease, even
    // between the actor's selector polls. Never run the callback under
    // the cache lock.
    fn measurement(&self, writer: Option<&str>) -> Option<AudioSpectrum> {
        let (frame, authorize) = {
            let cache = self.cache.lock().unwrap();
            let (owner, frame, authorize) = cache.as_ref()?;
            if frame.received_at.elapsed() >= FRESH || writer.is_some_and(|id| owner != id) {
                return None;
            }
            (frame.clone(), authorize.clone())
        };
        authorize().then_some(frame)
    }

    pub fn poll(&self) -> Vec<AudioSpectrum> {
        self.measurement(None).into_iter().collect()
    }
    pub(super) fn owned_measurement(&self, writer: &str) -> Option<AudioSpectrum> {
        self.measurement(Some(writer))
            .filter(|frame| frame.priority_base.is_none() && frame.position == POSITIONS[0])
    }
    pub async fn target(
        &self,
        owner: &str,
        strip: Option<StripId>,
        stop: bool,
    ) -> anyhow::Result<()> {
        self.select(
            owner,
            strip,
            stop,
            SpectrumAction::Follow,
            Box::new(|| true),
        )
        .await
        .map(|_| ())
    }
    async fn select(
        &self,
        owner: &str,
        strip: Option<StripId>,
        stop: bool,
        action: SpectrumAction,
        authorize: SpectrumAuthorization,
    ) -> anyhow::Result<Option<SpectrumSelection>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Request {
                owner: owner.into(),
                strip,
                action,
                authorize: Arc::from(authorize),
                stop,
                reply,
            })
            .await
            .map_err(|_| anyhow::anyhow!("xair: RTA session closed"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("xair: RTA session closed"))?
            .map_err(anyhow::Error::msg)
    }
}

impl super::XAirDriver {
    pub async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: SpectrumAction,
        authorize: SpectrumAuthorization,
    ) -> anyhow::Result<Option<SpectrumSelection>> {
        let stream = self.rta.lock().unwrap().clone();
        let Some(stream) = stream else {
            anyhow::ensure!(
                strip.is_none() && matches!(action, SpectrumAction::Follow),
                "RTA unavailable"
            );
            return Ok(None);
        };
        stream.select(owner, strip, false, action, authorize).await
    }

    pub fn feedback_spectrum_eligible(&self, frame: &AudioSpectrum) -> bool {
        self.known_model() && frame.priority_base.is_none() && frame.position == POSITIONS[0]
    }
}

pub(super) struct FeedbackSelector {
    selected: (i32, i32),
    checked: Instant,
    updates: Mutex<Updates>,
}

impl FeedbackSelector {
    pub(super) fn check(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.checked.elapsed() < FRESH, "Analyzer source expired");
        unchanged(&mut self.updates.lock().unwrap(), self.selected, None)
    }
}

impl super::XAirDriver {
    pub(super) async fn feedback_selector(
        &self,
        strip: StripId,
    ) -> anyhow::Result<FeedbackSelector> {
        let session = self.session().await?.as_ref().unwrap().clone();
        let selected = (strip_source(strip)?, 0);
        let updates = Mutex::new(session.subscribe_received_updates());
        anyhow::ensure!(read(&session).await? == selected, "Analyzer source changed");
        Ok(FeedbackSelector {
            selected,
            checked: Instant::now(),
            updates,
        })
    }
}
