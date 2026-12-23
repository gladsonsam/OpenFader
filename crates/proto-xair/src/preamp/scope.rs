//! Routed preamp ownership. Keep physical addresses separate from
//! the channels currently listening to them, including a USB-selected pair.
use super::*;
use crate::input_routing::InputRoute;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

mod load;

pub(crate) type Heads =
    std::sync::Arc<[std::sync::atomic::AtomicI32; addrs::INPUT_CHANNELS as usize]>;

/// How long display reads go by a sweep that one channel did not answer.
const GAP_KEPT: Duration = Duration::from_secs(10);
/// A second sweep in this time shows that no packet got lost.
const GAP_AGAIN: Duration = Duration::from_secs(60);

/// One channel does not tell its input, while others do. It may share any
/// preamp, so nobody knows who shares one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unanswered {
    pub(super) channel: u16,
    /// Not for the first time.
    pub(super) again: bool,
}

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "xair: input of channel {} timed out", self.channel)
    }
}

impl std::error::Error for Unanswered {}

fn timed_out(error: &anyhow::Error) -> bool {
    format!("{error:#}").contains("timed out")
}

#[derive(Default)]
pub(crate) struct Cache {
    /// The last sweep with a gap, and its connection.
    gap: std::sync::Mutex<Option<(Instant, u64, Unanswered)>>,
    sample: tokio::sync::Mutex<Option<(Instant, Bank)>>,
    pub(crate) changes: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(crate) gain_revisions:
        std::sync::Arc<[std::sync::atomic::AtomicU64; addrs::INPUT_CHANNELS as usize]>,
    /// Changes that could alter who shares each channel's preamp.
    pub(crate) owners:
        std::sync::Arc<[std::sync::atomic::AtomicU64; addrs::INPUT_CHANNELS as usize]>,
    /// Mic input each channel listens to right now, or -1.
    pub(crate) heads: Heads,
    // A preset can patch several independent rows from a single review.
    // Revoke only the rows whose own selectors changed, even on reversal.
    pub(crate) routes:
        std::sync::Arc<[std::sync::atomic::AtomicU64; addrs::INPUT_CHANNELS as usize]>,
}

struct Bank {
    started: Instant,
    model: Option<&'static ModelFacts>,
    generation: u64,
    revision: u64,
    owners: Vec<u64>,
    routes: Vec<InputRoute>,
    links: [bool; 8],
    preamp_link: bool,
}

#[derive(PartialEq)]
pub(super) struct Scope {
    pub model: Option<&'static ModelFacts>,
    pub source: ActiveSource,
    pub members: Vec<StripId>,
    pub state: serde_json::Value,
    pub heads: Vec<u16>,
    routes: Vec<(u16, InputRoute)>,
    pub gain: bool,
    pub gain_independent: bool,
    pub phantom: bool,
    generation: u64,
    revision: u64,
}

/// One fully observed physical source. Keep the ownership rules identical
/// to Gain on Faders, including every dormant selector and coupled pair.
pub(crate) struct Independent(Scope);

impl Independent {
    pub(crate) fn reviewed(
        driver: &XAirDriver,
        strip: StripId,
        sample: &input_link::sample::Sample,
        generation: u64,
        revision: u64,
    ) -> anyhow::Result<Self> {
        let mut links = [false; 8];
        for (i, link) in links.iter_mut().enumerate() {
            let path = assignments::channel_link_address(StripId((i * 2) as u16))?.1;
            *link = sample.int(&path)? == 1;
        }
        let routes = (1..=addrs::INPUT_CHANNELS)
            .map(|n| {
                let root = format!("/ch/{n:02}");
                let analog = sample.int(&format!("{root}/config/insrc"))?;
                let usb = sample.int(&format!("{root}/config/rtnsrc"))?;
                let bank = sample.int(&format!("{root}/preamp/rtnsw"))?;
                anyhow::ensure!(
                    (0..=18).contains(&analog)
                        && (input::RTNSRC_MIN..=input::RTNSRC_MAX).contains(&usb)
                        && (0..=1).contains(&bank),
                    "Unknown input route"
                );
                Ok(InputRoute { analog, usb, bank })
            })
            .collect::<anyhow::Result<_>>()?;
        let scope = Bank {
            started: Instant::now(),
            model: driver.model_facts(),
            generation,
            revision,
            owners: driver.preamp_scope.owners(),
            routes,
            links,
            preamp_link: sample.int("/config/linkcfg/preamp")? == 1,
        }
        .scope(strip)?;
        anyhow::ensure!(
            scope.gain_independent && scope.phantom && scope.heads.len() == 1,
            "Independent mic/line input required"
        );
        anyhow::ensure!(scope.current(driver), "Input routes changed");
        Ok(Self(scope))
    }

    pub(crate) fn head(&self) -> u16 {
        self.0.heads[0]
    }

    pub(crate) fn current(&self, driver: &XAirDriver) -> bool {
        self.0.current(driver)
    }

    pub(crate) fn dispatched<'a>(&'a self, driver: &'a XAirDriver) -> PhysicalDispatch<'a> {
        PhysicalDispatch(RefreshAfterWrite {
            driver,
            scope: &self.0,
            skip: None,
        })
    }
}

/// Invalidate an interrupted physical write even when its future is dropped.
pub(crate) struct PhysicalDispatch<'a>(RefreshAfterWrite<'a>);

impl PhysicalDispatch<'_> {
    pub(crate) fn confirmed(mut self, strip: StripId) {
        self.0.skip = Some(strip);
    }
}

impl Cache {
    fn owners(&self) -> Vec<u64> {
        self.owners
            .iter()
            .map(|revision| revision.load(Ordering::Acquire))
            .collect()
    }

    /// Something that any channel can depend on may have changed.
    pub(crate) fn owners_changed(&self) {
        for revision in self.owners.iter() {
            revision.fetch_add(1, Ordering::AcqRel);
        }
        self.changes.fetch_add(1, Ordering::AcqRel);
    }
}

impl Bank {
    // XR18 1.20 couples the headamps selected by linked channel pairs,
    // including dormant analog selectors. A headamp shared between pairs
    // joins their gain controls transitively. USB trim stays strip-local.
    fn gain_component(&self, source: i32) -> (BTreeSet<i32>, bool) {
        let mics = 0..self.model.map_or(0, |m| i32::from(m.mic_preamps));
        let mut heads = BTreeSet::from([source]);
        let mut available = true;
        if !self.preamp_link {
            return (heads, available);
        }
        loop {
            let size = heads.len();
            for (i, [a, b]) in self.routes.as_chunks::<2>().0.iter().enumerate() {
                let uses = |r: &InputRoute| heads.contains(&gain_source(r.analog));
                if !self.links[i] || !(uses(a) || uses(b)) {
                    continue;
                }
                if !mics.contains(&a.analog) || !mics.contains(&b.analog) {
                    // Coupling to Line, Aux or Off has not been characterized.
                    available = false;
                    continue;
                }
                heads.extend([a.analog, b.analog]);
            }
            if size == heads.len() {
                break;
            }
        }
        (heads, available)
    }

    fn scope(&self, strip: StripId) -> anyhow::Result<Scope> {
        let source = self
            .routes
            .get(usize::from(strip.0))
            .ok_or_else(|| anyhow::anyhow!("xair: invalid preamp channel"))?
            .active_source();
        let target = source.preamp(self.model)?;
        let (heads, gain) = self.gain_component(gain_source(source.index));
        let uses = |route: &InputRoute| heads.contains(&gain_source(route.analog));
        let mut members = Vec::new();
        let mut consumers = Vec::new();
        let mut links = Vec::new();
        let mut routes = Vec::new();
        let mut linked_head = target.phantom && self.links[usize::from((target.headamp - 1) / 2)];
        for (i, route) in self.routes.iter().enumerate() {
            let ch = i as u16;
            let peer = self.routes[i ^ 1];
            let linked = self.links[i / 2] && (uses(route) || uses(&peer));
            linked_head |= linked;
            let consumes = route.bank == 0 && uses(route);
            if consumes {
                consumers.push(ch);
            }
            // With preamp linking off a stereo partner needs access only
            // when it independently uses this same physical source.
            if !consumes && !(linked && self.preamp_link) {
                continue;
            }
            members.push(StripId(ch));
            routes.push((ch, *route));
            if linked {
                links.push((ch, peer.active_label(self.model)));
            }
        }
        if !target.phantom {
            // Aux L/R can also feed the stereo return.
            members.push(StripId(35));
        }
        // Linked 48 V propagation has not been established on this hardware.
        let phantom = target.phantom && !linked_head;
        let partners: Vec<_> = heads
            .iter()
            .filter(|&&h| h != gain_source(source.index))
            .map(|&h| input::source_label(self.model, 0, h))
            .collect();
        // A quick gain edit must affect exactly this input. An active-only
        // consumer list misses the stereo Aux return and parked selectors.
        // Keep ordinary shared and linked edits in the preamp inspector.
        let gain_independent = gain
            && heads.len() == 1
            && members.as_slice() == [strip]
            && consumers.as_slice() == [strip.0]
            && links.is_empty()
            && self
                .routes
                .iter()
                .enumerate()
                .all(|(i, route)| i == usize::from(strip.0) || route.analog != source.index);
        let state = serde_json::json!({
            "source": source.label(self.model), "channel": strip.0, "generation": self.generation,
            "revision": self.owners[usize::from(strip.0)],
            "gain_independent": gain_independent,
            "gain_available": gain, "gain_min": headamp::GAIN_MIN_DB, "gain_max": target.max_db,
            "gain_reason": (!gain).then_some("Linked to an input without a preamp"),
            "phantom_reason": (!target.phantom).then_some(NO_AUX_PHANTOM),
            "phantom_present": target.phantom, "phantom_available": phantom,
            "members": members.iter().map(|ch| ch.0).collect::<Vec<_>>(),
            "consumers": consumers,
            "gain_pair": (!partners.is_empty()).then(|| partners.join(" + ")),
            "preamp_link": (!links.is_empty()).then_some(self.preamp_link),
            "linked_inputs": links,
            "routes": routes.iter().map(|(ch, r)| (*ch, r.bank, r.analog, r.usb)).collect::<Vec<_>>(),
            "guard_value": true,
        });
        // Keep the complete ownership proof on the provider. Only the
        // affected routes belong in the client-visible guard above.
        if gain_independent {
            routes = self
                .routes
                .iter()
                .copied()
                .enumerate()
                .map(|(i, route)| (i as u16, route))
                .collect();
        }
        Ok(Scope {
            model: self.model,
            source,
            members,
            routes,
            state,
            heads: heads.into_iter().map(|h| h as u16 + 1).collect(),
            gain,
            gain_independent,
            phantom,
            generation: self.generation,
            revision: self.revision,
        })
    }
}

impl InputRoute {
    // One extra selector per channel, in parallel with the active one.
    // Keep the bank checks on either side of the two stored selections.
    async fn for_preamp(session: &OscSession, channel: u16) -> anyhow::Result<Self> {
        let bank_path = format!("/ch/{channel:02}/preamp/rtnsw");
        let analog_path = format!("/ch/{channel:02}/config/insrc");
        let usb_path = input::config_rtnsrc(channel);
        let bank = input::source_selector(&session.query(&bank_path).await?, 1)?;
        let (analog, usb) =
            tokio::try_join!(session.query(&analog_path), session.query(&usb_path))?;
        anyhow::ensure!(
            input::source_selector(&session.query(&bank_path).await?, 1)? == bank,
            "xair: preamp bank changed while reading"
        );
        Ok(Self {
            bank,
            analog: input::source_selector(&analog, 18)?,
            usb: input::source_selector(&usb, 17)?,
        })
    }

    // An interactive edit names both selectors. Confirm their aggregate
    // against the separate leaves before dispatch and at the final receipt.
    pub(super) async fn confirm_config(
        self,
        session: &OscSession,
        strip: u16,
    ) -> anyhow::Result<()> {
        let msg = session
            .query(&format!("/ch/{:02}/config", strip + 1))
            .await?;
        anyhow::ensure!(
            matches!(msg.args.as_slice(),
                [OscType::String(_), OscType::Int(_), OscType::Int(a), OscType::Int(u)]
                if *a == self.analog && *u == self.usb),
            "xair: stored preamp selectors disagree"
        );
        Ok(())
    }

    fn active_source(self) -> ActiveSource {
        ActiveSource {
            mode: self.bank,
            index: if self.bank == 0 {
                self.analog
            } else {
                self.usb
            },
        }
    }
}

impl Scope {
    pub(super) async fn confirm_configs(
        &self,
        session: &OscSession,
        param: &str,
    ) -> anyhow::Result<()> {
        if self.gain_independent && param == "gain" {
            // A stale selector on a different input could conceal a second
            // owner. Cross-check both stored selectors on every input.
            let (pairs, extra) = self.routes.as_chunks::<2>();
            anyhow::ensure!(extra.is_empty(), "xair: incomplete preamp bank");
            futures::future::try_join_all(
                pairs
                    .iter()
                    .flatten()
                    .map(|&(strip, route)| route.confirm_config(session, strip)),
            )
            .await?;
        } else {
            futures::future::try_join_all(
                self.routes
                    .iter()
                    .filter(|(strip, _)| self.members.contains(&StripId(*strip)))
                    .map(|&(strip, route)| route.confirm_config(session, strip)),
            )
            .await?;
        }
        Ok(())
    }

    pub fn current(&self, driver: &XAirDriver) -> bool {
        driver.known_model()
            && driver.connected.load(Ordering::Acquire)
            && driver.connection_generation.load(Ordering::Acquire) == self.generation
            && driver.preamp_scope.changes.load(Ordering::Acquire) == self.revision
    }
}

impl XAirDriver {
    /// An interruption can hide a route change and its reversal. Reject
    /// every pre-interruption control even when the same values return.
    pub fn expire_preamp_guards(&self) {
        self.preamp_scope.owners_changed();
        for revision in self.preamp_scope.routes.iter() {
            revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// The sender need not receive its own OSC push. Invalidate membership
    /// after dispatch, including when a later verification read times out.
    pub(crate) fn preamp_routes_changed(&self) {
        if !self.known_model() {
            return;
        }
        self.preamp_scope.owners_changed();
        let _ = self.update_tx.send(openfader_core::ParamUpdate {
            received_at: Instant::now(),
            strip: StripId(u16::MAX),
            param: "_preamp_routes_dirty".into(),
            value: ParamValue::Bool(true),
        });
    }

    async fn read_preamp_bank(&self) -> anyhow::Result<Bank> {
        let started = Instant::now();
        let generation = self.connection_generation.load(Ordering::Acquire);
        let revision = self.preamp_scope.changes.load(Ordering::Acquire);
        let owners = self.preamp_scope.owners();
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut links = [false; 8];
        let (read, pairs) = tokio::join!(
            futures::future::join_all(
                (1..=addrs::INPUT_CHANNELS).map(|ch| InputRoute::for_preamp(&session, ch)),
            ),
            futures::future::try_join_all(
                (0..links.len() as u16).map(|pair| self.read_stereo_link(StripId(pair * 2))),
            ),
        );
        links.copy_from_slice(&pairs?);
        let mut routes = Vec::new();
        let mut silent = None;
        for (channel, route) in (1..).zip(read) {
            match route {
                Ok(route) => routes.push(route),
                Err(error) if timed_out(&error) => {
                    silent.get_or_insert((channel, error));
                }
                Err(error) => return Err(error),
            }
        }
        if let Some((channel, error)) = silent {
            if routes.is_empty() {
                return Err(error);
            }
            let again = false;
            return Err(Unanswered { channel, again }.into());
        }
        let preamp_link = if links.contains(&true) {
            let msg = session.query("/config/linkcfg/preamp").await?;
            input::source_selector(&msg, 1)? == 1
        } else {
            false
        };
        anyhow::ensure!(
            self.known_model()
                && generation == self.connection_generation.load(Ordering::Acquire)
                && revision == self.preamp_scope.changes.load(Ordering::Acquire),
            "xair: preamp routes changed while reading"
        );
        Ok(Bank {
            started,
            model: self.model_facts(),
            generation,
            revision,
            owners,
            routes,
            links,
            preamp_link,
        })
    }

    /// Only display reads and the first look of a gain edit or a recalled
    /// preamp setting may reuse a recent sweep. The write path always checks
    /// uncached membership before dispatch and again after the write.
    pub(super) async fn display_preamp_scope(
        &self,
        strip: StripId,
        source: &ActiveSource,
    ) -> anyhow::Result<Scope> {
        let mut cache = self.preamp_scope.sample.lock().await;
        if let Some((at, bank)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(1)
                && bank
                    .routes
                    .get(usize::from(strip.0))
                    .is_some_and(|r| r.active_source() == *source)
                && bank.generation == self.connection_generation.load(Ordering::Acquire)
                && bank.revision == self.preamp_scope.changes.load(Ordering::Acquire)
            {
                return bank.scope(strip);
            }
        }
        // The others that wait must not ask a silent channel one by one.
        let generation = self.connection_generation.load(Ordering::Acquire);
        let gap = *self.preamp_scope.gap.lock().unwrap();
        let gap = gap.filter(|(_, session, _)| *session == generation);
        if let Some((at, _, gap)) = gap {
            if gap.again && at.elapsed() < GAP_KEPT {
                return Err(gap.into());
            }
        }
        let bank = match self.read_preamp_bank().await {
            Ok(bank) => bank,
            Err(error) => {
                let Some(mut now) = error.downcast_ref::<Unanswered>().copied() else {
                    return Err(error);
                };
                now.again = gap.is_some_and(|(at, _, before)| {
                    before.channel == now.channel && at.elapsed() < GAP_AGAIN
                });
                *self.preamp_scope.gap.lock().unwrap() = Some((Instant::now(), generation, now));
                return Err(now.into());
            }
        };
        *self.preamp_scope.gap.lock().unwrap() = None;
        let scope = bank.scope(strip)?;
        anyhow::ensure!(scope.source == *source, "xair: input changed while reading");
        *cache = Some((Instant::now(), bank));
        Ok(scope)
    }

    /// What the moves of a gain control start from. The sweep that the last one
    /// ended with serves the next. Nothing is sent before a new sweep has shown
    /// the same.
    pub(super) async fn recent_preamp_scope(&self, strip: StripId) -> Option<Scope> {
        openfader_transport::edit::made()?;
        if self.live_session().await.ok()?.logging_writes() {
            return None;
        }
        self.kept_preamp_scope(strip).await
    }

    /// The same for the writes of a recall, which follow each other.
    pub(super) async fn recalled_preamp_scope(&self, strip: StripId) -> Option<Scope> {
        if !self.live_session().await.ok()?.logging_writes() {
            return None;
        }
        self.kept_preamp_scope(strip).await
    }

    async fn kept_preamp_scope(&self, strip: StripId) -> Option<Scope> {
        let cache = self.preamp_scope.sample.lock().await;
        let (at, bank) = cache.as_ref()?;
        let scope = bank.scope(strip).ok()?;
        (at.elapsed() < Duration::from_secs(1) && scope.current(self)).then_some(scope)
    }

    pub(super) async fn fresh_preamp_scope(&self, strip: StripId) -> anyhow::Result<Scope> {
        // Callers that asked before the last sweep began can share it.
        let asked = Instant::now();
        let mut cache = self.preamp_scope.sample.lock().await;
        if let Some((_, bank)) = cache.as_ref().filter(|(_, bank)| {
            bank.started >= asked
                && bank.generation == self.connection_generation.load(Ordering::Acquire)
                && bank.revision == self.preamp_scope.changes.load(Ordering::Acquire)
        }) {
            return bank.scope(strip);
        }
        let bank = self.read_preamp_bank().await?;
        let scope = bank.scope(strip);
        *cache = Some((Instant::now(), bank));
        scope
    }
}
