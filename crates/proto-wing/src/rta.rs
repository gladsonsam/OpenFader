//! Live analyzer: 120 bands of one source, in 1/128 dB, which the console and
//! all of its clients share (WING Remote Protocols, `/cfg/rta` and meter token 0xaa).
//!
//! A client borrows the source while an equalizer is open and gives it back
//! afterwards. A source that somebody else picked meanwhile stays.
use crate::{mapping::TOPOLOGY, WingDriver, QUERY_TIMEOUT};
use anyhow::ensure;
use openfader_core::{
    analyzer::{Authorization, Newest, Request},
    rta::{SpectrumAction, SpectrumAuthorization, SpectrumSelection},
    AudioSpectrum, StripId, StripKind,
};
use openfader_transport::{
    backoff::Backoff,
    wing::{WingBandSession, WING_BANDS},
    OscSession,
};
use rosc::{OscMessage, OscType};
use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

const STRIP: &str = "/cfg/rta/rtasrc";
const TAP: &str = "/cfg/rta/rtatap";
/// Native name and label.
const TAPS: [(&str, &str); 2] = [("PREEQ", "pre EQ"), ("POSTEQ", "post EQ")];
/// One band for each semitone, from the E that is this many Hz.
const FIRST_BAND_HZ: f32 = 20.6017;
/// The bands need this long to show a new source.
const SETTLE: Duration = Duration::from_millis(250);
/// Without an answer for this long, the source is not known any more.
const CONFIRMED: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(500);
const GIVE_BACK_AGAIN: Duration = Duration::from_secs(2);

type Check<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);

/// What the analyzer listens to.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    /// Counted from 1. The mixer accepts 0 as well.
    strip: i32,
    tap: String,
}

impl Source {
    /// Each part comes from one of these two.
    fn between(&self, a: &Source, b: &Source) -> bool {
        (self.strip == a.strip || self.strip == b.strip) && (self.tap == a.tap || self.tap == b.tap)
    }

    fn label(&self) -> String {
        let index = (self.strip - 1).max(0) as usize;
        match TOPOLOGY.iter().find(|f| f.contains(index)) {
            Some(f) => format!("{} {}", f.name_prefix, index - f.first + 1),
            None => format!("Source {}", self.strip),
        }
    }
}

/// The source to put back. It outlives a lost connection.
#[derive(Clone)]
pub(crate) struct Loan {
    mixer: SocketAddr,
    original: Source,
    selected: Source,
}
pub(crate) type SharedLoan = Arc<Mutex<Option<Loan>>>;

struct Lease {
    owner: String,
    epoch: u64,
    selected: Source,
    position: &'static str,
    confirmed: Instant,
    authorize: Authorization,
}

struct Actor {
    session: Arc<OscSession>,
    mixer: SocketAddr,
    loan: SharedLoan,
    newest: Newest,
    bands: Option<WingBandSession>,
    band_backoff: Backoff,
    band_retry_at: Instant,
    /// Nobody looks at the analyzer. Its source stays borrowed.
    resting: watch::Receiver<bool>,
    lease: Option<Lease>,
    /// Clients whose source somebody else changed. Only a release or an
    /// explicit resume lets them borrow it again.
    suspended: HashSet<String>,
    epoch: u64,
    ready: Instant,
    give_back_at: Instant,
}

/// Strips that the analyzer can listen to. Groups carry no sound.
fn sources() -> impl Iterator<Item = u16> {
    let heard = TOPOLOGY.iter().filter(|f| f.kind != StripKind::Dca);
    heard.flat_map(|f| (f.first..f.first + f.count).map(|i| i as u16))
}

fn strip_number(msg: &OscMessage) -> Option<i32> {
    match msg.args.as_slice() {
        [OscType::Int(n)] | [_, _, OscType::Int(n)] => Some(*n),
        _ => None,
    }
}

fn band_edges() -> Vec<f32> {
    let edge = |i: usize| FIRST_BAND_HZ * 2f32.powf((i as f32 - 0.5) / 12.);
    (0..=WING_BANDS).map(edge).collect()
}

impl Actor {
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
        self.newest.clear();
        self.forget_loan();
        self.bands = None;
        if let Some(lease) = self.lease.take() {
            self.suspended.insert(lease.owner);
        }
    }

    async fn read(&self) -> anyhow::Result<Source> {
        let (strip, tap) = tokio::try_join!(
            self.session.query_timeout(STRIP, QUERY_TIMEOUT),
            self.session.query_timeout(TAP, QUERY_TIMEOUT)
        )?;
        let strip = strip_number(&strip);
        let strip = strip.ok_or_else(|| anyhow::anyhow!("WING: unknown analyzer source"))?;
        // The last text is the value, and one before it is how it is shown.
        let tap = tap.args.into_iter().rev().find_map(OscType::string);
        let tap = tap.ok_or_else(|| anyhow::anyhow!("WING: unknown analyzer position"))?;
        Ok(Source { strip, tap })
    }

    async fn write(&self, now: &Source, wanted: &Source, check: Check<'_>) -> anyhow::Result<()> {
        if now.strip != wanted.strip {
            let strip = vec![OscType::Int(wanted.strip)];
            self.session.send_checked(STRIP, strip, check).await?;
        }
        if now.tap != wanted.tap {
            let tap = vec![OscType::String(wanted.tap.clone())];
            self.session.send_checked(TAP, tap, check).await?;
        }
        Ok(())
    }

    /// Change the source and read until the mixer reports it. A lost packet is
    /// sent again as long as nobody picked something else.
    async fn pick(&self, before: &Source, wanted: &Source, check: Check<'_>) -> anyhow::Result<()> {
        let mut now = before.clone();
        for _ in 0..4 {
            self.write(&now, wanted, check).await?;
            tokio::time::sleep(Duration::from_millis(25)).await;
            let Ok(read) = self.read().await else {
                continue;
            };
            if read == *wanted {
                return Ok(());
            }
            ensure!(read.between(before, wanted), "RTA source changed");
            now = read;
        }
        anyhow::bail!("RTA source unconfirmed")
    }

    /// Put the borrowed source back, unless another one is set by now.
    /// Without an answer the loan stays for the next try.
    async fn give_back(&mut self) {
        let Some(loan) = self.loan() else { return };
        self.give_back_at = Instant::now() + GIVE_BACK_AGAIN;
        let Ok(now) = self.read().await else { return };
        if now != loan.original && now.between(&loan.original, &loan.selected) {
            let check = || -> anyhow::Result<()> { Ok(()) };
            let back = self.pick(&now, &loan.original, &check).await;
            if back.is_err() {
                return;
            }
        }
        self.forget_loan();
    }

    /// Whether this request may use the analyzer now.
    fn admit(&self, req: &Request) -> anyhow::Result<()> {
        let user = self
            .lease
            .as_ref()
            .map(|l| (l.owner.as_str(), &l.authorize));
        req.admit(
            user,
            &self.suspended,
            &self.newest,
            &TAPS.map(|(_, label)| label),
        )
    }

    async fn borrow(&mut self, req: &Request, strip: StripId) -> anyhow::Result<SpectrumSelection> {
        self.admit(req)?;
        ensure!(
            sources().any(|source| source == strip.0),
            "No analyzer source for this strip"
        );
        let wanted = match &req.action {
            SpectrumAction::Position(_, label) => label.as_str(),
            _ => self.lease.as_ref().map_or(TAPS[0].1, |l| l.position),
        };
        let (tap, position) = TAPS
            .into_iter()
            .find(|(_, label)| *label == wanted)
            .ok_or_else(|| anyhow::anyhow!("RTA position unavailable"))?;
        let selected = Source {
            strip: i32::from(strip.0) + 1,
            tap: tap.into(),
        };
        let before = self.read().await?;
        if self.lease.as_ref().is_some_and(|l| l.selected != before) {
            self.taken_over();
            anyhow::bail!("RTA source changed");
        }
        // One that was not given back yet is still ours.
        let original = self
            .loan()
            .filter(|loan| before.between(&loan.original, &loan.selected))
            .map_or_else(|| before.clone(), |loan| loan.original);
        let authorized = || {
            ensure!(req.stands(), "RTA session changed");
            Ok(())
        };
        authorized()?;
        self.newest.clear();
        self.epoch += 1;
        // Before the change, so that a lost answer gives it back as well.
        *self.loan.lock().unwrap() = (original != selected).then(|| Loan {
            mixer: self.mixer,
            original,
            selected: selected.clone(),
        });
        self.lease = Some(Lease {
            owner: req.owner.clone(),
            epoch: self.epoch,
            selected: selected.clone(),
            position,
            confirmed: Instant::now(),
            authorize: req.authorize.clone(),
        });
        if let Err(error) = self.pick(&before, &selected, &authorized).await {
            self.lease = None;
            self.bands = None;
            self.give_back().await;
            return Err(error);
        }
        authorized()?;
        self.suspended.remove(&req.owner);
        self.ready = Instant::now() + SETTLE;
        if let Some(lease) = &mut self.lease {
            lease.confirmed = Instant::now();
        }
        self.open_bands().await;
        Ok(SpectrumSelection {
            epoch: self.epoch,
            position: position.into(),
            choices: TAPS.map(|(_, label)| label.to_string()).to_vec(),
            sources: sources().collect(),
            solo_priority: None,
        })
    }

    async fn open_bands(&mut self) {
        if self.bands.is_none()
            && !*self.resting.borrow()
            && Instant::now() >= self.band_retry_at
        {
            match WingBandSession::connect(self.mixer, self.session.guard()).await {
                Ok(bands) => {
                    self.band_backoff.reset();
                    self.bands = Some(bands);
                }
                Err(_) => {
                    self.band_retry_at = Instant::now() + self.band_backoff.next_delay();
                }
            }
        }
    }

    async fn answer(&mut self, req: Request) {
        let result = match req.strip {
            Some(strip) => self.borrow(&req, strip).await.map(Some),
            None => {
                self.release(&req.owner).await;
                Ok(None)
            }
        };
        req.answer(result);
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
            self.finish().await;
        }
    }

    async fn finish(&mut self) {
        self.lease = None;
        self.bands = None;
        self.newest.clear();
        self.give_back().await;
    }

    /// Twice a second: whether the source is still ours. The mixer tells
    /// nobody that it changed.
    async fn look(&mut self) {
        let Some(lease) = &self.lease else {
            if Instant::now() >= self.give_back_at {
                self.give_back().await;
            }
            return;
        };
        if !(lease.authorize)() {
            self.finish().await;
            return;
        }
        if *self.resting.borrow() {
            self.bands = None;
            return;
        }
        let Ok(now) = self.read().await else { return };
        let Some(lease) = &mut self.lease else { return };
        if now != lease.selected {
            self.taken_over();
            return;
        }
        lease.confirmed = Instant::now();
        self.open_bands().await;
    }

    fn receive(&mut self, at: Instant, bins_db: Vec<f32>) {
        let Some(lease) = &self.lease else { return };
        if at < self.ready || lease.confirmed.elapsed() > CONFIRMED || !(lease.authorize)() {
            return;
        }
        let frame = AudioSpectrum {
            strip: u16::try_from(lease.selected.strip - 1).ok().map(StripId),
            priority_base: None,
            selector_epoch: Some(lease.epoch),
            received_at: at,
            bins_db,
            band_edges_hz: band_edges(),
            source: lease.selected.label(),
            position: lease.position.into(),
            epoch: lease.epoch,
        };
        self.newest.put(&lease.owner, frame, &lease.authorize);
    }

    async fn run(mut self, mut requests: mpsc::Receiver<Request>) {
        let mut look = tokio::time::interval(LOOK);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let bands = &mut self.bands;
            let next = async move {
                match bands {
                    Some(bands) => bands.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                req = requests.recv() => match req {
                    Some(req) => self.answer(req).await,
                    None => break,
                },
                _ = look.tick() => self.look().await,
                // When somebody looks again, the bands come back at once.
                Ok(()) = self.resting.changed() => self.look().await,
                frame = next => match frame {
                    Some((at, bins_db)) => self.receive(at, bins_db),
                    // The next look opens it again after the pause.
                    None => {
                        self.bands = None;
                        self.band_retry_at = Instant::now() + self.band_backoff.next_delay();
                        self.newest.clear();
                    },
                },
            }
        }
        self.release("").await;
    }
}

impl WingDriver {
    /// A session that only reads never borrows the analyzer.
    pub(crate) fn start_rta(&self, session: Arc<OscSession>, peer: SocketAddr, generation: u64) {
        if session.reads_only() {
            return;
        }
        let now = Instant::now();
        self.rta.start(|requests, newest| {
            let actor = Actor {
                session,
                mixer: SocketAddr::new(peer.ip(), 2222),
                loan: self.rta_loan.clone(),
                newest,
                bands: None,
                band_backoff: Backoff::new(Duration::from_secs(1), Duration::from_secs(30)),
                band_retry_at: now,
                resting: self.rta_resting.subscribe(),
                lease: None,
                suspended: HashSet::new(),
                epoch: generation << 32,
                ready: now,
                give_back_at: now,
            };
            actor.run(requests)
        });
    }

    /// The analyzer pauses while nobody looks. The level meters stay, because
    /// they show that the mixer is still there.
    pub fn rest_meters(&self, rest: bool) {
        self.rta_resting
            .send_if_modified(|now| std::mem::replace(now, rest) != rest);
    }

    pub async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: SpectrumAction,
        authorize: SpectrumAuthorization,
    ) -> anyhow::Result<Option<SpectrumSelection>> {
        self.ensure_writable()?;
        self.rta.select(owner, strip, action, authorize).await
    }
}
