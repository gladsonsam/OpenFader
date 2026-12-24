//! Link operations.

use super::session::LinkTarget;
use super::*;

/// Not every mixer tells its sample rate. A connection waits this much longer
/// for it than for the reads it needs, and the identity this long.
const SAMPLE_RATE_GRACE: Duration = Duration::from_millis(100);
const SAMPLE_RATE_WAIT: Duration = Duration::from_secs(1);

/// How long a mixer has to answer a question outside of the lost session.
const REVIVE_ASK: Duration = Duration::from_secs(1);
/// The same while somebody waits for the verdict of a check.
const REVIVE_ASK_NOW: Duration = Duration::from_millis(500);
/// A mixer behind an address with a port of its own cannot be asked first. Its
/// session gets this long to come back by itself.
const REVIVE_BLIND: Duration = Duration::from_secs(8);
/// A mixer that answers again gets this long to do so in the session in use,
/// which is asked at least twice meanwhile. A new one forgets every value and
/// closes what is open.
const REVIVE_PATIENCE: Duration = Duration::from_secs(5);

/// What is known about a lost connection that is to be made again.
pub(super) struct Revival {
    lost: Option<Instant>,
    /// Since when the mixer answers outside of the session.
    answers: Option<Instant>,
    /// Not before this, after an attempt that failed.
    next: Option<Instant>,
    pause: openfader_transport::Backoff,
}

impl Default for Revival {
    fn default() -> Self {
        Self {
            lost: None,
            answers: None,
            next: None,
            pause: openfader_transport::Backoff::new(
                Duration::from_secs(2),
                Duration::from_secs(30),
            ),
        }
    }
}

impl Revival {
    /// Whoever asked does not wait for the next attempt.
    pub(super) fn now(&mut self) {
        let fresh = Self::default();
        self.next = fresh.next;
        self.pause = fresh.pause;
    }
}

impl Engine {
    /// Do `work` and read the sample rate at the same time. The rate is `None`
    /// when it did not come within `grace` after the end of `work`.
    async fn with_sample_rate<T>(
        drv: &dyn DynDriver,
        grace: Duration,
        work: impl std::future::Future<Output = T>,
    ) -> (T, Option<u32>) {
        let rate = drv.reported_sample_rate();
        tokio::pin!(work, rate);
        tokio::select! {
            biased;
            done = &mut work => (done, tokio::time::timeout(grace, rate).await.ok().flatten()),
            rate = &mut rate => (work.await, rate),
        }
    }

    /// Keep explicit device labels. A generated model label from discovery
    /// is only a fallback once the console can report its actual name.
    pub(super) async fn resolve_link(&self, device_id: Option<&str>, ip: &str) -> LinkState {
        let drv = self.active_drv();
        let entry = self
            .devices
            .read()
            .unwrap()
            .iter()
            .find(|d| {
                d.ip == ip
                    && device_id.map_or_else(
                        || !drv.is_hardware() || drv.claims_device(&d.id, &d.model),
                        |id| d.id == id,
                    )
            })
            .cloned();
        let naming = async { match entry {
            Some(d) => {
                let mut name = d.name;
                if d.kind == "console"
                    && drv.is_hardware()
                    && (name.is_empty() || name == drv.display_name(&d.model))
                {
                    if let Ok(Ok(info)) = tokio::time::timeout(
                        std::time::Duration::from_millis(400),
                        drv.query_info(),
                    )
                    .await
                    {
                        if !info.name.trim().is_empty() && info.model == d.model {
                            name = info.name;
                        }
                    }
                }
                (name, Some(d.id))
            }
            None => {
                // Manual add-by-IP with no prior scan: resolve the steady-state
                // name from the desk `/info` reply (index 1 = console name,
                // e.g. `Studio`; index 2 = model, e.g. `XR18`, see
                // `info_from_strings`). The console name wins; the model is
                // only a degraded fallback, never the steady state when
                // `/info` answered. Unverified `/info` paths are NOT probed
                // this reuses the single supported `query_info` codec.
                let driver = self.active_driver();
                match self.drv(&driver).query_info().await {
                    Ok(info) if !info.name.is_empty() => (info.name, None),
                    Ok(info) if !info.model.is_empty() => {
                        openfader_core::diagnostic!("engine: link name from model fallback {:?}", info.model);
                        (self.drv(&driver).model_name(&info.model), None)
                    }
                    _ => {
                        openfader_core::diagnostic!(
                            "engine: link name from driver key {driver:?} (/info unanswered)"
                        );
                        (driver, None)
                    }
                }
            }
        }};
        // Some drivers serve query_info from their handshake cache. Prove the
        // control socket independently before advertising a connected desk.
        let health = async {
            let started = Instant::now();
            let verified = !drv.is_hardware() || drv.control_health().await.is_ok();
            (verified, started.elapsed())
        };
        // Independent reads: one round trip instead of three in a row.
        let needed = async { tokio::join!(naming, health) };
        let (((name, device), (verified, latency)), sample_rate) =
            Self::with_sample_rate(drv.as_ref(), SAMPLE_RATE_GRACE, needed).await;
        let sample_rate = sample_rate.unwrap_or(0);
        LinkState {
            state: if verified {
                "connected"
            } else {
                "reconnecting"
            }
            .into(),
            name,
            ip: ip.to_owned(),
            fs: sample_rate,
            latency_ms: if verified && drv.is_hardware() {
                latency.as_secs_f32() * 1000.0
            } else {
                0.0
            },
            device_id: device.or_else(|| device_id.map(str::to_string)),
            offline: false,
        }
    }

    /// Under the session barrier, refresh just the active link and its live
    /// discovery row. A saved alias, another console at a reused address and
    /// an intervening change to a different name are never overwritten.
    pub(super) fn accept_mixer_name(
        &self,
        captured: &LinkState,
        driver: &str,
        model: &str,
        name: &str,
        out: &mut Vec<Event>,
    ) -> bool {
        let mut link = self.link.write().unwrap();
        if link.state != "connected"
            || link.ip != captured.ip
            || link.device_id != captured.device_id
            || (link.name != captured.name && link.name != name)
        {
            return false;
        }
        if name.is_empty() || link.name == name {
            return true;
        }
        name.clone_into(&mut link.name);
        let id = link
            .device_id
            .clone()
            .unwrap_or_else(|| format!("{driver}-{}", link.ip));
        let mut changed = false;
        if let Some(row) = self.devices.write().unwrap().iter_mut().find(|row| {
            row.kind == "console"
                && row.id == id
                && row.ip == link.ip
                && row.model.eq_ignore_ascii_case(model)
        }) {
            name.clone_into(&mut row.name);
            changed = true;
        }
        drop(link);
        out.push(self.link_message_cached());
        if changed {
            out.push(self.devices_message());
        }
        true
    }

    /// Coalesce unsolicited changes off the control ingest path. No queries
    /// run between notifications. Reuse the same verified provider read as
    /// the editor without taking the lane for unrelated native operations.
    pub(super) fn watch_mixer_name(self: &Arc<Self>, driver: &str) {
        use openfader_core::mixer_name::{Action, Receipt};
        let Some(mut rx) = self.drv(driver).mixer_name_changes() else {
            return;
        };
        let weak = Arc::downgrade(self);
        let driver = driver.to_owned();
        tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                let Some(engine) = weak.upgrade() else {
                    break;
                };
                let hint = rx.borrow_and_update().clone();
                let epoch = engine.connection_gen.load(Ordering::Acquire);
                let captured = engine.link.read().unwrap().clone();
                let drv = engine.drv(&driver);
                if captured.ip.is_empty()
                    || (hint.endpoint != captured.ip
                        && hint.endpoint != drv.dial_addr(&captured.ip))
                {
                    continue;
                }
                let current = || {
                    !rx.has_changed().unwrap_or(true)
                        && epoch == engine.connection_gen.load(Ordering::Acquire)
                        && !engine.reads_suspended.load(Ordering::Acquire)
                        && engine.active_driver() == driver
                        && engine.link.read().unwrap().state == "connected"
                };
                // Discovery may briefly lag the preference. Retry only reads
                // and abandon this hint as soon as a newer event arrives.
                let mut delays = [40, 120, 300].into_iter().peekable();
                while let Some(delay) = delays.next() {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    if !current() {
                        break;
                    }
                    let Receipt::Verified {
                        snapshot, model, ..
                    } = drv.mixer_name(&Action::Read, &current).await
                    else {
                        continue;
                    };
                    // A newer UDP notification can be lost. When all readbacks
                    // still agree on a different name, prefer them to the hint.
                    if delays.peek().is_some()
                        && hint
                            .name
                            .as_ref()
                            .is_some_and(|name| name != &snapshot.name)
                    {
                        continue;
                    }
                    let _sync = engine.sync_state.lock().unwrap();
                    if current() {
                        let mut out = Vec::new();
                        engine.accept_mixer_name(
                            &captured,
                            &driver,
                            model,
                            &snapshot.name,
                            &mut out,
                        );
                        for event in out {
                            engine.broadcast(event);
                        }
                    }
                    break;
                }
            }
        });
    }

    /// Pre-write value for the offline change list (`None` unless offline
    /// editing is active, avoids an extra desk query per write online).
    pub(super) async fn offline_from(&self, strip: StripId, id: &str) -> Option<Value> {
        if !self.offline.read().unwrap().active {
            return None;
        }
        let driver = self.active_driver();
        self.read_param(&driver, strip, id)
            .await
            .ok()
            .map(|pv| param_value_json(&pv))
    }
}

impl Engine {
    /// Cached `link` event (no measurement; the snapshot + change paths).
    pub(super) fn link_message_cached(&self) -> Event {
        let link = self.link.read().unwrap();
        Event::Link {
            state: if link.state == "connected" && self.reads_suspended.load(Ordering::Acquire) {
                "reconnecting".into()
            } else {
                link.state.clone()
            },
            name: link.name.clone(),
            ip: link.ip.clone(),
            fs: link.fs,
            latency_ms: link.latency_ms,
            silent: link.state == "connected" && self.silent.load(Ordering::Acquire),
            unread: link.state == "connected" && self.unread.load(Ordering::Acquire) != 0,
            offline: link.offline,
        }
    }

    /// Tell clients when the connected mixer stops answering and when it
    /// answers again.
    pub(super) fn watch_silence(&self) {
        let _sync = self.sync_state.lock().unwrap();
        let suspended = self.reads_suspended.load(Ordering::Acquire);
        let silent = !suspended && self.active_drv().silent_for() >= SILENT_AFTER;
        let before = self.silent.swap(silent, Ordering::AcqRel);
        if before && !silent && !suspended {
            // Nobody told us what changed meanwhile. A new session reads
            // everything anyway.
            self.repair_dirty.store(true, Ordering::Release);
        }
        if before != silent && self.link.read().unwrap().state == "connected" {
            self.broadcast(self.link_message_cached());
        }
    }

    /// See whether this device slept since the last look. The mixer may have
    /// forgotten it meanwhile, and nobody told us what changed. A clock that was
    /// set forward only costs a read. True when it slept.
    pub(super) fn notice_sleep(&self) -> bool {
        let now = std::time::SystemTime::now();
        let before = std::mem::replace(&mut *self.awake_at.lock().unwrap(), now);
        let slept = now.duration_since(before).unwrap_or_default();
        if slept < SLEPT_AFTER || self.reads_suspended.load(Ordering::Acquire) {
            return false;
        }
        openfader_core::diagnostic!(
            "engine: awake again after {} s; asking the mixer for everything",
            slept.as_secs()
        );
        // The reports first, so that no change falls between them and the reads.
        self.active_drv().renew_reports();
        self.repair_dirty.store(true, Ordering::Release);
        self.read_levels_again();
        self.check_link();
        true
    }

    /// Somebody may have moved the faders meanwhile. Clients hear when the
    /// levels and mutes are right again, so that nobody grabs an old one.
    pub(super) fn read_levels_again(&self) {
        let Some(engine) = self.me.get().and_then(Weak::upgrade) else {
            return;
        };
        if !self.active_drv().is_hardware() || self.link.read().unwrap().state != "connected" {
            return;
        }
        let run = u64::from(self.now_ms()).max(1);
        self.unread.store(run, Ordering::Release);
        self.broadcast(self.link_message_cached());
        tokio::spawn(async move {
            let _ = tokio::time::timeout(LEVELS_AGAIN, engine.reread_levels()).await;
            // After another sleep the next run says it.
            if engine
                .unread
                .compare_exchange(run, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                engine.broadcast(engine.link_message_cached());
            }
        });
    }

    /// Find out now whether the mixer still answers.
    pub(super) fn check_link(&self) {
        self.link_check.notify_one();
    }

    /// The check that [`Self::check_link`] asked for. As many missed answers
    /// decide as at any other time, only without the usual pause between them.
    pub(super) async fn run_link_check(&self) {
        self.checking_link.store(true, Ordering::Release);
        loop {
            self.publish_link().await;
            let strikes = self.health_strikes.load(Ordering::Acquire);
            if strikes == 0
                || strikes >= POLL_TIMEOUT_STRIKES
                || self.reads_suspended.load(Ordering::Acquire)
                || self.link.read().unwrap().state != "connected"
            {
                break;
            }
            let epoch = self.connection_generation();
            let (answers, ()) = tokio::join!(
                self.mixer_answers(REVIVE_ASK_NOW),
                tokio::time::sleep(LINK_CHECK_PAUSE)
            );
            // One lost packet is no dead session, and a session that can come
            // back gets the time for it.
            if strikes > 1
                && answers
                && self.active_drv().connection_ended()
                && self.connection_lifecycle.idle()
            {
                openfader_core::diagnostic!("engine: only the session is dead; connecting again");
                self.redial(epoch).await;
                break;
            }
        }
        self.checking_link.store(false, Ordering::Release);
    }

    /// Fresh `link` event with a new round-trip measurement stored.
    pub(super) async fn publish_link(&self) {
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let (latency_ms, replaced) = self.measure_latency().await;
        if replaced {
            self.reconnect_replaced(epoch).await;
            return;
        }
        let mut sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != epoch {
            return;
        }
        let recovered = !self.reads_suspended.load(Ordering::Acquire)
            && self.health_strikes.load(Ordering::Acquire) == 0
            && self.link.read().unwrap().state == "reconnecting";
        if recovered {
            self.active_drv().hold_writes(false);
            self.refill_recovered_controls(&mut sync, epoch);
        }
        {
            let mut link = self.link.write().unwrap();
            link.latency_ms = latency_ms;
            if recovered {
                link.state = "connected".into();
                openfader_core::diagnostic!("engine: control health recovered; link connected");
            }
        }
        if recovered {
            // A device that joined meanwhile does not know the functions yet.
            self.broadcast(self.caps_message());
        }
        self.broadcast(self.link_message_cached());
        self.restore_personal_grants();
        if recovered {
            self.kick_fill();
        }
    }

    /// Clients discard verified controls on loss of control health. A
    /// same-session recovery must republish even unchanged values, only
    /// after new provider reads. Reuse the ordinary bounded fill worker.
    fn refill_recovered_controls(&self, sync: &mut SyncState, epoch: u64) {
        self.control_recoveries.fetch_add(1, Ordering::AcqRel);
        let driver = self.active_driver();
        let provider = self.active_drv();
        provider.expire_preamp_guards();
        provider.expire_fx_guards();
        self.hydrating.store(epoch, Ordering::Release);
        let mut fields = BTreeMap::<u16, Vec<String>>::new();
        let catalogue = self.static_poll_list(&driver);
        let barrier = Instant::now();
        let masters = master_recovery::MasterRecovery::new(self.active_drv().as_ref(), barrier);
        self.forget_frames();
        sync.typed.retain(|_, event| {
            !matches!(
                event,
                Event::Master { .. } | Event::Main { .. } | Event::Bus { .. } | Event::Subgroup { .. }
            )
        });
        {
            let mut cache = self.param_cache.write().unwrap();
            for (ch, id) in catalogue
                .into_iter()
                .filter(|(_, id)| !id.starts_with('_'))
                .chain(masters.fields())
                .collect::<std::collections::BTreeSet<_>>()
            {
                // Exclude pending reads from before recovery as well as
                // old cache entries, including keys never seen this session.
                sync.revision += 1;
                sync.received
                    .insert((ch, id.into()), (barrier, sync.revision));
                if let Some(row) = cache.get_mut(&ch) {
                    row.remove(id);
                }
                if !id.starts_with('_') {
                    fields.entry(ch).or_default().push(id.into());
                }
            }
        }
        sync.master_recovery = Some(masters);
        self.read_failures
            .write()
            .unwrap()
            .retain(|(d, _, _), _| d != &driver);
        for (ch, fields) in fields {
            self.broadcast(Event::ParamInvalidated { ch, fields });
        }
        // The progress of an earlier load says nothing about these values.
        self.announce_connecting("levels");
    }

    /// Read-only control-health round trip through the provider hook. The
    /// default probes the display main fader; push-cache providers override
    /// it with a correlated wire query so a silent route cannot look healthy
    /// indefinitely from old values. It never verifies a mixer write and
    /// never opens a second session. Failures retain the last RTT sample.
    ///
    /// Bounded failure policy (matches the poller's
    /// [`POLL_TIMEOUT_STRIKES`] tolerance): a single failed query only arms
    /// the bounded `repair_dirty` reconciliation and keeps `connected`, one
    /// lost datagram must not flap the status UI while the independent UDP
    /// meter stream stays live. The `link` flips to `reconnecting` only
    /// after [`POLL_TIMEOUT_STRIKES`] consecutive failures (cadence depends
    /// on the provider's bounded query timeout and [`LINK_INTERVAL`]).
    /// The strike count resets on any success and on
    /// every link reset (connect/disconnect/offline), and fresh meters
    /// NEVER reset it, so a dead control path always surfaces after ~6 s
    /// and cannot be masked indefinitely by live levels.
    ///
    /// After a missed probe, in a check that was asked for, or in a session that is not confirmed yet, the
    /// second value says that another mixer now answers at this address. The
    /// link is then held for a full connect.
    pub(super) async fn measure_latency(&self) -> (f32, bool) {
        let last = self.link.read().unwrap().latency_ms;
        if self.reads_suspended.load(Ordering::Acquire) {
            return (last, false);
        }
        if self.active_drv().is_hardware() {
            let generation = self.connection_gen.load(Ordering::Acquire);
            let t0 = Instant::now();
            let drv = self.active_drv();
            let interrupted = self.confirmed_session.load(Ordering::Acquire) != generation
                || self.checking_link.load(Ordering::Acquire)
                || self.health_strikes.load(Ordering::Acquire) > 0
                || self.link.read().unwrap().state == "reconnecting";
            let health = drv.control_health();
            let mut target = if self.checking_link.load(Ordering::Acquire) {
                tokio::time::timeout(LINK_CHECK_TIMEOUT, health)
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("no answer in time")))
            } else {
                health.await
            };
            let round_trip = t0.elapsed();
            let mut replaced = false;
            if target.is_ok() && interrupted {
                match self.mixer_replaced(drv.as_ref()).await {
                    Ok(other) => replaced = other,
                    Err(error) => target = Err(error),
                }
            }
            let _sync = self.sync_state.lock().unwrap();
            if generation != self.connection_gen.load(Ordering::Acquire)
                || self.reads_suspended.load(Ordering::Acquire)
            {
                return (last, false);
            }
            if replaced {
                self.hold_replaced(drv.as_ref());
                return (last, true);
            }
            let latency = match target {
                Ok(_) => {
                    self.health_strikes.store(0, Ordering::Release);
                    self.read_unsent();
                    self.confirmed_session.store(generation, Ordering::Release);
                    round_trip.as_secs_f32() * 1000.0
                }
                Err(error) => {
                    self.repair_dirty.store(true, Ordering::Release);
                    let strikes = self
                        .health_strikes
                        .load(Ordering::Acquire)
                        .saturating_add(1);
                    self.health_strikes.store(strikes, Ordering::Release);
                    if strikes >= POLL_TIMEOUT_STRIKES {
                        let mut link = self.link.write().unwrap();
                        if !self.reads_suspended.load(Ordering::Acquire) {
                            link.state = "reconnecting".into();
                            drv.hold_writes(true);
                            self.mix_drafts.interrupt();
                            self.live_edits.interrupt();
                        }
                        openfader_core::diagnostic!("engine: control health query failed ({strikes} in a row): {error}; link reconnecting, bounded repair armed");
                    } else {
                        openfader_core::diagnostic!("engine: control health query failed ({strikes} in a row, tolerating up to {}): {error}; link holds connected, bounded repair armed", POLL_TIMEOUT_STRIKES);
                    }
                    last
                }
            };
            (latency, false)
        } else {
            (1.0 + ((self.now_ms() / 100) % 5) as f32 * 0.1, false)
        }
    }

    /// Whether another mixer than the one this session was opened with answers
    /// at its address. Two mixers of one model and firmware look the same.
    pub(super) async fn mixer_replaced(&self, drv: &dyn DynDriver) -> anyhow::Result<bool> {
        match drv.session_identity() {
            Some(opened) => Ok(drv.read_identity().await? != opened),
            None => Ok(false),
        }
    }

    /// Stop edits and writes for a mixer that is gone. The link ticker then
    /// opens a new session with the one that answers.
    pub(super) fn hold_replaced(&self, drv: &dyn DynDriver) {
        drv.hold_writes(true);
        self.link.write().unwrap().state = "reconnecting".into();
        self.health_strikes.store(1, Ordering::Release);
        self.mix_drafts.interrupt();
        self.live_edits.interrupt();
    }

    /// Releases may still go out while the link recovers, but only to the
    /// mixer they were made for.
    pub(super) async fn confirm_mixer(&self) {
        if self.link.read().unwrap().state != "reconnecting" {
            return;
        }
        let drv = self.active_drv();
        let check = tokio::time::timeout(
            openfader_transport::session::CONNECT_BURST_TIMEOUT,
            self.mixer_replaced(drv.as_ref()),
        );
        if matches!(check.await, Ok(Ok(false))) {
            drv.hold_writes(false);
        }
    }

    /// A full connect to the mixer that now answers at the linked address. A
    /// connect that someone asked for meanwhile goes first.
    async fn reconnect_replaced(&self, epoch: u64) {
        if !self.connection_lifecycle.idle() {
            return;
        }
        openfader_core::diagnostic!("engine: another mixer answers at this address; connecting to it");
        self.redial(epoch).await;
    }

    /// Whether the linked mixer answers a question from a new socket. Nothing
    /// about the session in use changes.
    async fn mixer_answers(&self, budget: Duration) -> bool {
        let ip = self.link.read().unwrap().ip.parse::<IpAddr>();
        let Ok(ip) = ip else {
            return false;
        };
        let drv = self.active_drv();
        let asked = tokio::time::timeout(budget, drv.identify(ip, budget)).await;
        matches!(asked, Ok(Some(_)))
    }

    /// A session does not survive everything: its socket keeps the address that
    /// this device had when it was opened, and a closed connection stays
    /// closed. Open a new one then, or when the mixer answers for some time and
    /// the session still does not.
    /// This never gives up, and needs no client to ask for it.
    pub(super) async fn revive_link(&self, revival: &mut Revival) {
        if self.reads_suspended.load(Ordering::Acquire) || !self.connection_lifecycle.idle() {
            return;
        }
        let epoch = self.connection_generation();
        let link = self.link.read().unwrap().clone();
        if link.state != "reconnecting"
            || link.offline
            || link.ip.is_empty()
            || !self.active_drv().is_hardware()
        {
            *revival = Revival::default();
            return;
        }
        let now = Instant::now();
        let lost = *revival.lost.get_or_insert(now);
        if revival.next.is_some_and(|at| now < at) {
            return;
        }
        let ready = if link.ip.parse::<IpAddr>().is_err() {
            now.duration_since(lost) >= REVIVE_BLIND
        } else if self.mixer_answers(REVIVE_ASK).await {
            let since = *revival.answers.get_or_insert(now);
            now.duration_since(since) >= REVIVE_PATIENCE
        } else {
            revival.answers = None;
            return;
        };
        let ready = ready || self.active_drv().connection_ended();
        if !ready || !self.connection_lifecycle.idle() {
            return;
        }
        openfader_core::diagnostic!("engine: the mixer is back but the session is not; connecting again");
        self.redial(epoch).await;
        if self.link.read().unwrap().state == "reconnecting" {
            revival.next = Some(Instant::now() + revival.pause.next_delay());
        }
    }

    /// A full connect to the linked address, unless the connection is another
    /// one by now.
    async fn redial(&self, epoch: u64) {
        self.run_connection_intent(async {
            let _session = self.command_session.write().await;
            if self.connection_generation() != epoch {
                return;
            }
            let driver = self.active_driver();
            let link = self.link.read().unwrap().clone();
            let connected = match link.device_id.as_deref() {
                Some(id) => {
                    let dial = self.drv(&driver).dial_addr(&link.ip);
                    let target = LinkTarget::Device { id, ip: &link.ip };
                    self.select_driver(&driver, Some(&dial), target).await
                }
                None => {
                    self.select_driver(&driver, Some(&link.ip), LinkTarget::Manual)
                        .await
                }
            };
            let started = Instant::now();
            let mut out = Vec::new();
            let result = match connected {
                Ok(_) => self.post_switch("", &mut out, false).await,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                openfader_core::diagnostic!("engine: connecting again failed: {error:#}");
            }
            let sync = self.sync_state.lock().unwrap();
            for event in out {
                self.broadcast_reconciled(event, &sync, started);
            }
        })
        .await;
    }

    /// Connect to a mixer that was not there when the host started, as soon as
    /// it answers. Ends when somebody chooses a connection meanwhile.
    pub async fn connect_when_found(&self, driver: &str, addr: Option<&str>) {
        if !self.known(driver) || !self.real_drv(driver).is_hardware() {
            return;
        }
        let target = addr.unwrap_or_else(|| self.default_addr(driver)).to_owned();
        let mut chosen = self.connection_lifecycle.intents();
        // Each attempt that fails sets back everybody who is here already.
        let mut pause = openfader_transport::Backoff::new(LINK_INTERVAL, Duration::from_secs(30));
        let mut wait = LINK_INTERVAL;
        loop {
            tokio::time::sleep(wait).await;
            let Some(ip) = Self::discovery_ip(&target).await else {
                continue;
            };
            let found = self.real_drv(driver).identify(ip, REVIVE_ASK).await.is_some();
            if self.connection_lifecycle.intents() != chosen {
                return;
            }
            if !found {
                pause.reset();
                wait = LINK_INTERVAL;
                continue;
            }
            let Err(error) = self.connect(driver, Some(&target)).await else {
                return;
            };
            // The attempt itself is one.
            chosen += 1;
            if self.connection_lifecycle.intents() != chosen {
                return;
            }
            openfader_core::diagnostic!(
                "engine: the mixer answered but the connect failed: {error:#}"
            );
            wait = pause.next_delay();
        }
    }

    /// Give the listed device at this address the model that answered there.
    pub(super) fn relabel_device(&self, drv: &dyn DynDriver, id: Option<&str>, ip: &str) -> bool {
        let Some(now) = drv.session_identity() else {
            return false;
        };
        let mut devices = self.devices.write().unwrap();
        let Some(row) = devices.iter_mut().find(|row| {
            row.kind == "console"
                && row.ip == ip
                && id.map_or_else(|| drv.claims_device(&row.id, &row.model), |id| row.id == id)
        }) else {
            return false;
        };
        if row.model == now.model {
            return false;
        }
        row.name = drv.display_name(&now.model);
        row.fw = row.fw.is_some().then_some(now.firmware);
        row.model = now.model;
        true
    }

    /// Desk identity block for `info` (connect + on request). Errors when
    /// the driver cannot answer (hardware drivers while unconnected).
    pub(super) async fn info_message(&self) -> anyhow::Result<Event> {
        let generation = self.connection_gen.load(Ordering::Acquire);
        let driver = self.active_driver();
        let drv = self.drv(&driver);
        let (info, sample_rate) =
            Self::with_sample_rate(drv.as_ref(), SAMPLE_RATE_WAIT, drv.query_info()).await;
        let (info, sample_rate) = (info?, sample_rate.unwrap_or(0));
        anyhow::ensure!(
            self.connection_gen.load(Ordering::Acquire) == generation,
            "connection changed during identity read"
        );
        if sample_rate != 0 {
            let mut link = self.link.write().unwrap();
            if link.state == "connected" {
                link.fs = sample_rate;
            }
        }
        Ok(Event::Info {
            model_name: Self::other_model_name(drv.as_ref(), &info.model),
            model: info.model,
            firmware: info.firmware,
            sample_rate,
            console_name: info.name,
            driver,
        })
    }
}
