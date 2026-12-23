//! Live analyzer: 100 bands of one source, which the console and all of its
//! clients share (remote protocol v4.06, `/meters/15` and `/-stat/rtasource`).
//!
//! A client borrows the source while an equalizer is open and gives it back
//! afterwards. A source that somebody else picked meanwhile stays.
use crate::{addrs::X32_TOPOLOGY, telemetry::Telemetry, X32Driver, QUERY_TIMEOUT};
use openfader_core::{
    rta::{SpectrumAction, SpectrumAuthorization, SpectrumSelection},
    AudioSpectrum, StripId,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

const SOURCE: &str = "/-stat/rtasource";
/// Another way to pick the source, used by other clients.
const PICK: &str = "/-action/setrtasrc";
const METER: &str = "/meters/15";
const BANDS: usize = 100;
const POSITIONS: [&str; 2] = ["pre EQ", "post EQ"];
/// Sources count the strips in our order, once before and once after the EQ.
/// The monitor follows them and has no strip.
const MONITOR: i32 = 72;
const POST: i32 = 98;
/// The bands need this long to show a new source.
const SETTLE: Duration = Duration::from_millis(250);
const FRESH: Duration = Duration::from_millis(750);
/// Without an answer for this long, the source is not known any more.
const CONFIRMED: Duration = Duration::from_secs(2);
const RENEW: Duration = Duration::from_secs(8);
const LOOK: Duration = Duration::from_millis(500);
const GIVE_BACK_AGAIN: Duration = Duration::from_secs(2);

type Authorization = Arc<dyn Fn() -> bool + Send + Sync>;
type Check<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);
type Updates = broadcast::Receiver<(Instant, OscMessage)>;
type Cache = Arc<Mutex<Option<(String, AudioSpectrum, Authorization)>>>;

/// The source to put back. It outlives a lost connection.
#[derive(Clone)]
pub(crate) struct Loan {
    mixer: String,
    original: i32,
    selected: i32,
}
pub(crate) type SharedLoan = Arc<Mutex<Option<Loan>>>;

struct Request {
    owner: String,
    strip: Option<StripId>,
    action: SpectrumAction,
    authorize: Authorization,
    reply: oneshot::Sender<Result<Option<SpectrumSelection>, String>>,
}

pub(crate) struct RtaStream {
    tx: mpsc::Sender<Request>,
    cache: Cache,
    task: tokio::task::JoinHandle<()>,
}

struct Lease {
    owner: String,
    epoch: u64,
    selected: i32,
    /// The source before, until the console first reports ours. Its late
    /// answers are no change by somebody else.
    before: Option<i32>,
    sent: Instant,
    confirmed: Instant,
    authorize: Authorization,
}

struct Actor {
    session: Arc<OscSession>,
    telemetry: Arc<Telemetry>,
    generation: u64,
    mixer: String,
    loan: SharedLoan,
    cache: Cache,
    updates: Updates,
    /// Nobody looks at the analyzer. Its source stays borrowed.
    resting: watch::Receiver<bool>,
    lease: Option<Lease>,
    /// Clients whose source somebody else changed. Only a release or an
    /// explicit resume lets them borrow it again.
    suspended: HashSet<String>,
    epoch: u64,
    ready: Instant,
    asked: Option<Instant>,
    heard: Option<Instant>,
    give_back_at: Instant,
}

fn valid(source: i32) -> bool {
    (0..=MONITOR).contains(&source) || (POST..=POST + MONITOR).contains(&source)
}

fn source_strip(source: i32) -> Option<StripId> {
    let index = if source >= POST {
        source - POST
    } else {
        source
    };
    (0..MONITOR)
        .contains(&index)
        .then_some(StripId(index as u16))
}

fn source_label(source: i32) -> String {
    let Some(strip) = source_strip(source).map(|s| usize::from(s.0)) else {
        return "Monitor".into();
    };
    match X32_TOPOLOGY.iter().find(|f| f.contains(strip)) {
        Some(f) if f.count == 1 => f.label.into(),
        Some(f) => format!("{} {}", f.name_prefix, strip - f.first + 1),
        None => format!("Source {source}"),
    }
}

fn position(source: i32) -> &'static str {
    POSITIONS[usize::from(source >= POST)]
}

/// The source that this message reports.
fn reported(msg: &OscMessage) -> Option<i32> {
    match msg.args.as_slice() {
        [OscType::Int(source)] if msg.addr == SOURCE || msg.addr == PICK => Some(*source),
        _ => None,
    }
}

/// 100 little-endian shorts in 50 words, each 1/256 dB.
fn bands(msg: &OscMessage) -> Option<Vec<f32>> {
    if msg.addr.trim_start_matches('/') != METER.trim_start_matches('/') {
        return None;
    }
    let [OscType::Blob(blob)] = msg.args.as_slice() else {
        return None;
    };
    if blob.len() != 4 + 2 * BANDS
        || i32::from_le_bytes(blob[..4].try_into().ok()?) as usize != BANDS / 2
    {
        return None;
    }
    let words = blob[4..].as_chunks::<2>().0;
    Some(
        words
            .iter()
            .map(|w| f32::from(i16::from_le_bytes(*w)) / 256.)
            .collect(),
    )
}

/// Refuse when the source moved away from this one, even for a moment. Late
/// answers with the `earlier` source may come first.
fn unchanged(updates: &mut Updates, expected: i32, mut earlier: Option<i32>) -> anyhow::Result<()> {
    loop {
        let msg = match updates.try_recv() {
            Ok((_, msg)) => msg,
            Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
            Err(_) => anyhow::bail!("RTA source updates interrupted"),
        };
        let Some(source) = reported(&msg) else {
            continue;
        };
        if source == expected {
            earlier = None;
        } else {
            anyhow::ensure!(earlier == Some(source), "RTA source changed elsewhere");
        }
    }
}

impl Lease {
    /// Whether the source is still ours after the console reported this one.
    fn observe(&mut self, source: i32) -> bool {
        if source == self.selected {
            self.before = None;
            self.confirmed = Instant::now();
            return true;
        }
        self.before == Some(source)
    }
}

impl Actor {
    fn live(&self) -> bool {
        self.telemetry.current() == self.generation
    }

    fn drop_frame(&self) {
        *self.cache.lock().unwrap() = None;
    }

    fn loan(&self) -> Option<Loan> {
        let loan = self.loan.lock().unwrap();
        loan.clone().filter(|loan| loan.mixer == self.mixer)
    }

    fn forget_loan(&self) {
        let mut loan = self.loan.lock().unwrap();
        if loan.as_ref().is_some_and(|l| l.mixer == self.mixer) {
            *loan = None;
        }
    }

    /// Somebody else picked a source. It stays.
    fn taken_over(&mut self) {
        self.drop_frame();
        self.forget_loan();
        if let Some(lease) = self.lease.take() {
            self.suspended.insert(lease.owner);
        }
    }

    async fn read(&self) -> anyhow::Result<i32> {
        let reply = self.session.query_timeout(SOURCE, QUERY_TIMEOUT).await?;
        let source = crate::mapping::strict_int(&reply)?;
        anyhow::ensure!(valid(source), "x32: unknown RTA source {source}");
        Ok(source)
    }

    async fn write(&mut self, before: i32, source: i32, check: Check<'_>) -> anyhow::Result<()> {
        let earlier = self.lease.as_ref().and_then(|l| l.before);
        let updates = Mutex::new(&mut self.updates);
        let ready = || {
            check()?;
            unchanged(&mut updates.lock().unwrap(), before, earlier)
        };
        self.session
            .send_checked(SOURCE, vec![OscType::Int(source)], &ready)
            .await
    }

    /// Read until the console reports the new source. A lost packet is sent
    /// again as long as the console still has the source from before.
    async fn confirm(&self, before: i32, source: i32, check: Check<'_>) -> anyhow::Result<()> {
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let Ok(now) = self.read().await else { continue };
            if now == source {
                return Ok(());
            }
            anyhow::ensure!(now == before, "RTA source changed");
            self.session
                .send_checked(SOURCE, vec![OscType::Int(source)], check)
                .await?;
        }
        anyhow::bail!("RTA source unconfirmed")
    }

    /// Put the borrowed source back, unless another one is set by now.
    /// Without an answer the loan stays for the next try.
    async fn give_back(&mut self) {
        let Some(loan) = self.loan() else { return };
        self.give_back_at = Instant::now() + GIVE_BACK_AGAIN;
        // Answers from before say nothing about the source now.
        self.updates = self.updates.resubscribe();
        let Ok(now) = self.read().await else { return };
        if now == loan.selected {
            let check = || -> anyhow::Result<()> { Ok(()) };
            if self.write(now, loan.original, &check).await.is_err()
                || self.confirm(now, loan.original, &check).await.is_err()
            {
                return;
            }
        }
        self.forget_loan();
    }

    /// Whether this request may use the analyzer now.
    fn admit(&self, req: &Request) -> anyhow::Result<()> {
        let resume = matches!(req.action, SpectrumAction::Resume);
        anyhow::ensure!(
            self.live() && !req.owner.is_empty() && (req.authorize)(),
            "RTA session changed"
        );
        if let Some(lease) = &self.lease {
            anyhow::ensure!(lease.owner == req.owner, "RTA in use");
            anyhow::ensure!((lease.authorize)(), "RTA session changed");
        }
        anyhow::ensure!(
            resume || !self.suspended.contains(&req.owner),
            "RTA source changed"
        );
        let frame = self.cache.lock().unwrap();
        let shown = frame
            .as_ref()
            .filter(|(owner, f, _)| owner == &req.owner && f.received_at.elapsed() < FRESH)
            .map(|(_, f, _)| (f.epoch, f.strip));
        match &req.action {
            SpectrumAction::Follow => Ok(()),
            // An old menu must not move an analyzer that runs again.
            SpectrumAction::Resume => {
                anyhow::ensure!(shown.is_none(), "RTA already active");
                Ok(())
            }
            // A choice belongs to the measurement that it was made on.
            SpectrumAction::Retarget {
                epoch,
                solo_priority: false,
            } => {
                anyhow::ensure!(
                    shown.is_some_and(|(e, _)| e == *epoch),
                    "RTA source changed"
                );
                Ok(())
            }
            SpectrumAction::Position(epoch, label) => {
                anyhow::ensure!(
                    POSITIONS.contains(&label.as_str()),
                    "RTA position unavailable"
                );
                anyhow::ensure!(shown == Some((*epoch, req.strip)), "RTA source changed");
                Ok(())
            }
            _ => anyhow::bail!("Solo priority unavailable"),
        }
    }

    async fn borrow(&mut self, req: &Request, strip: StripId) -> anyhow::Result<SpectrumSelection> {
        self.admit(req)?;
        let index = i32::from(strip.0);
        anyhow::ensure!(index < MONITOR, "No analyzer source for this strip");
        let post = match &req.action {
            SpectrumAction::Position(_, label) => label == POSITIONS[1],
            _ => self.lease.as_ref().is_some_and(|l| l.selected >= POST),
        };
        let selected = if post { index + POST } else { index };
        // Without a lease there is nothing to defend yet.
        if self.lease.is_none() {
            self.updates = self.updates.resubscribe();
        }
        let before = self.read().await?;
        if self.lease.as_ref().is_some_and(|l| l.selected != before) {
            self.taken_over();
            anyhow::bail!("RTA source changed");
        }
        let original = self
            .loan()
            .filter(|loan| loan.selected == before)
            .map_or(before, |loan| loan.original);
        let (telemetry, generation) = (self.telemetry.clone(), self.generation);
        let authorized = || {
            anyhow::ensure!(
                !req.reply.is_closed() && telemetry.current() == generation && (req.authorize)(),
                "RTA session changed"
            );
            Ok(())
        };
        authorized()?;
        self.drop_frame();
        self.epoch += 1;
        self.ask_bands().await;
        if selected == before {
            let earlier = self.lease.as_ref().and_then(|l| l.before);
            unchanged(&mut self.updates, before, earlier)?;
        } else if let Err(error) = self.write(before, selected, &authorized).await {
            if authorized().is_ok() {
                self.taken_over();
            }
            return Err(error);
        }
        *self.loan.lock().unwrap() = (original != selected).then(|| Loan {
            mixer: self.mixer.clone(),
            original,
            selected,
        });
        let now = Instant::now();
        self.lease = Some(Lease {
            owner: req.owner.clone(),
            epoch: self.epoch,
            selected,
            before: (selected != before).then_some(before),
            sent: now,
            confirmed: now,
            authorize: req.authorize.clone(),
        });
        self.ready = now + SETTLE;
        if selected != before {
            self.confirm(before, selected, &authorized).await?;
        }
        authorized()?;
        self.suspended.remove(&req.owner);
        self.ready = Instant::now() + SETTLE;
        Ok(SpectrumSelection {
            epoch: self.epoch,
            position: position(selected).into(),
            choices: POSITIONS.map(String::from).to_vec(),
            sources: (0..MONITOR as u16).collect(),
            solo_priority: None,
        })
    }

    async fn answer(&mut self, req: Request) {
        let result = match req.strip {
            Some(strip) => self.borrow(&req, strip).await.map(Some),
            None => {
                self.release(&req.owner).await;
                Ok(None)
            }
        };
        let _ = req.reply.send(result.map_err(|e| e.to_string()));
    }

    /// End the lease of this client, or any lease for an empty name.
    async fn release(&mut self, owner: &str) {
        if owner.is_empty() {
            self.suspended.clear();
        } else {
            self.suspended.remove(owner);
        }
        let ours = |lease: &Lease| owner.is_empty() || lease.owner == owner;
        if self.lease.as_ref().is_some_and(ours) {
            self.lease = None;
            self.drop_frame();
            self.give_back().await;
        }
    }

    async fn ask_bands(&mut self) {
        self.asked = Some(Instant::now());
        let stream = vec![OscType::String(METER.into())];
        let _ = self.session.send("/meters", stream).await;
    }

    /// Twice a second: ask for the source, and for bands that stopped.
    async fn look(&mut self) {
        let Some(lease) = &self.lease else {
            if Instant::now() >= self.give_back_at {
                self.give_back().await;
            }
            return;
        };
        if !self.live() || !(lease.authorize)() {
            self.lease = None;
            self.drop_frame();
            self.give_back().await;
            return;
        }
        if *self.resting.borrow() {
            return;
        }
        // The answer comes with the other updates, so nothing waits for it.
        let _ = self.session.send(SOURCE, vec![]).await;
        let silent = self.heard.is_none_or(|at| at.elapsed() > 2 * LOOK);
        if silent || self.asked.is_none_or(|at| at.elapsed() >= RENEW) {
            self.ask_bands().await;
        }
    }

    async fn receive(&mut self, at: Instant, msg: OscMessage) {
        if let Some(source) = reported(&msg) {
            let Some(lease) = &mut self.lease else {
                if self.loan().is_some_and(|loan| loan.selected != source) {
                    self.forget_loan();
                }
                return;
            };
            let unsettled = lease.before.is_some();
            if !lease.observe(source) {
                self.taken_over();
            } else if unsettled && lease.before.is_none() {
                self.ready = Instant::now() + SETTLE;
            } else if unsettled && lease.sent.elapsed() > LOOK {
                // The console never got our source.
                lease.sent = Instant::now();
                let (selected, authorize) = (lease.selected, lease.authorize.clone());
                let check = || {
                    anyhow::ensure!(authorize(), "RTA session changed");
                    Ok(())
                };
                let _ = self
                    .session
                    .send_checked(SOURCE, vec![OscType::Int(selected)], &check)
                    .await;
            }
            return;
        }
        let Some(bins_db) = bands(&msg) else { return };
        self.heard = Some(at);
        let Some(lease) = &self.lease else { return };
        if at < self.ready
            || lease.before.is_some()
            || lease.confirmed.elapsed() > CONFIRMED
            || !(lease.authorize)()
        {
            return;
        }
        let edge = |i: usize| 20. * 1000f32.powf(i as f32 / BANDS as f32);
        let frame = AudioSpectrum {
            strip: source_strip(lease.selected),
            priority_base: None,
            selector_epoch: Some(lease.epoch),
            received_at: at,
            bins_db,
            band_edges_hz: (0..=BANDS).map(edge).collect(),
            source: source_label(lease.selected),
            position: position(lease.selected).into(),
            epoch: lease.epoch,
        };
        *self.cache.lock().unwrap() = Some((lease.owner.clone(), frame, lease.authorize.clone()));
    }

    async fn run(mut self, mut requests: mpsc::Receiver<Request>) {
        let mut look = tokio::time::interval(LOOK);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                req = requests.recv() => match req {
                    Some(req) => self.answer(req).await,
                    None => break,
                },
                _ = look.tick() => self.look().await,
                Ok(()) = self.resting.changed() => {
                    // Somebody looks again, and the bands come back at once.
                    self.asked = None;
                    self.look().await;
                }
                update = self.updates.recv() => match update {
                    Ok((at, msg)) => self.receive(at, msg).await,
                    // A change may be among the lost updates. The next answer tells.
                    Err(broadcast::error::RecvError::Lagged(_)) => self.drop_frame(),
                    Err(_) => break,
                },
            }
        }
        self.release("").await;
    }
}

impl RtaStream {
    fn start(
        session: Arc<OscSession>,
        telemetry: Arc<Telemetry>,
        mixer: String,
        loan: SharedLoan,
    ) -> Self {
        let (tx, requests) = mpsc::channel(16);
        let cache = Cache::default();
        let generation = telemetry.current();
        let now = Instant::now();
        let actor = Actor {
            updates: session.subscribe_received_updates(),
            resting: telemetry.resting(),
            session,
            telemetry,
            generation,
            mixer,
            loan,
            cache: cache.clone(),
            lease: None,
            suspended: HashSet::new(),
            epoch: generation << 32,
            ready: now,
            asked: None,
            heard: None,
            give_back_at: now,
        };
        let task = tokio::spawn(actor.run(requests));
        Self { tx, cache, task }
    }

    /// Give the source back and end.
    async fn stop(self) {
        let Self { tx, task, .. } = self;
        drop(tx);
        let _ = task.await;
    }

    fn poll(&self) -> Option<AudioSpectrum> {
        // Never run the callback under the cache lock.
        let (_, frame, authorize) = self.cache.lock().unwrap().clone()?;
        (frame.received_at.elapsed() < FRESH && authorize()).then_some(frame)
    }
}

impl X32Driver {
    /// A session that only reads never borrows the analyzer.
    pub(crate) fn start_rta(&self, session: Arc<OscSession>, mixer: String) {
        let stream = (!session.reads_only()).then(|| {
            let loan = self.rta_loan.clone();
            RtaStream::start(session, self.telemetry.clone(), mixer, loan)
        });
        *self.rta.lock().unwrap() = stream;
    }

    pub(crate) async fn stop_rta(&self) {
        let stream = self.rta.lock().unwrap().take();
        if let Some(stream) = stream {
            stream.stop().await;
        }
    }

    pub(crate) fn rta_frames(&self) -> Vec<AudioSpectrum> {
        let stream = self.rta.lock().unwrap();
        stream
            .as_ref()
            .and_then(RtaStream::poll)
            .into_iter()
            .collect()
    }

    pub async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: SpectrumAction,
        authorize: SpectrumAuthorization,
    ) -> anyhow::Result<Option<SpectrumSelection>> {
        let tx = self.rta.lock().unwrap().as_ref().map(|s| s.tx.clone());
        let Some(tx) = tx else {
            anyhow::ensure!(strip.is_none(), "RTA unavailable");
            return Ok(None);
        };
        let (reply, answer) = oneshot::channel();
        let request = Request {
            owner: owner.into(),
            strip,
            action,
            authorize: Arc::from(authorize),
            reply,
        };
        let closed = || anyhow::anyhow!("RTA session closed");
        tx.send(request).await.map_err(|_| closed())?;
        drop(tx);
        answer
            .await
            .map_err(|_| closed())?
            .map_err(anyhow::Error::msg)
    }
}
