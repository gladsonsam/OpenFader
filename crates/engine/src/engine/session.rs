//! Session operations.

use super::*;

/// Discovery can display an address different from the actual dial target.
pub(super) enum LinkTarget<'a> {
    Bootstrap,
    Manual,
    Device { id: &'a str, ip: &'a str },
}

impl Engine {
    pub fn active_driver(&self) -> String {
        self.active.read().unwrap().clone()
    }

    /// Verified fader position ↔ dB law of the active driver, or `None`.
    pub fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        self.active_drv().fader_law()
    }

    /// Whether a write captured against `driver`/`generation` still targets
    /// the live, readable session.
    pub(super) fn session_live(&self, driver: &str, generation: u64) -> bool {
        self.active_driver() == driver
            && self.connection_gen.load(Ordering::Acquire) == generation
            && !self.reads_suspended.load(Ordering::Acquire)
    }

    /// Erased driver for a registered name; external names must pass `known` first.
    /// While a model is open offline, it stands in for the driver it belongs to.
    pub(super) fn drv(&self, name: &str) -> Arc<dyn DynDriver> {
        match self.offline_desk() {
            Some(desk) if desk.name() == name => desk,
            _ => self.real_drv(name),
        }
    }

    /// Erased driver behind the current selection.
    pub(super) fn active_drv(&self) -> Arc<dyn DynDriver> {
        let active = self.active_driver();
        self.drv(&active)
    }

    /// Sorted registry keys for `unknown driver` diagnostics.
    pub(super) fn expected_drivers(&self) -> String {
        driver_names(&self.drivers).join("|")
    }

    pub(super) fn known(&self, driver: &str) -> bool {
        self.drivers.contains_key(driver)
    }

    pub(super) fn default_addr(&self, driver: &str) -> &str {
        self.drivers
            .get(driver)
            .expect("connection driver is validated before resolving its default address")
            .default_addr
    }

    /// The host's initial selection and client-initiated changes share one
    /// cancellation lane. A slow bootstrap cannot finish behind a later dial.
    pub(super) async fn run_connection_intent<T>(
        &self,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        let suspension = AtomicU8::new(0);
        self.connection_lifecycle
            .run(
                async {
                    // Capture only once this intent owns the lane.
                    suspension.store(
                        1 + u8::from(self.reads_suspended.load(Ordering::Acquire)),
                        Ordering::Release,
                    );
                    work.await
                },
                || {
                    let before = suspension.load(Ordering::Acquire);
                    if before == 0 {
                        return;
                    }
                    if self.reads_suspended.load(Ordering::Acquire) {
                        self.hydrating.store(0, Ordering::Release);
                        let link = self.interrupted_link();
                        if let Ok(ready) =
                            self.settle_selection(self.connection_generation(), before == 2, link)
                        {
                            self.publish_selection(ready);
                        }
                    }
                    self.repair_dirty.store(true, Ordering::Release);
                },
            )
            .await
    }

    /// Direct adapter startup has no client to issue a post-switch command.
    /// The local simulator intentionally starts without a selected desk.
    pub async fn connect(&self, driver: &str, addr: Option<&str>) -> anyhow::Result<()> {
        self.run_connection_intent(async {
            let _session = self.command_session.write().await;
            self.select_driver(driver, addr, LinkTarget::Bootstrap)
                .await?;
            if self.tasks_started.load(Ordering::Acquire) {
                // Clients are here already and load like after their own connect.
                let started = Instant::now();
                let mut out = Vec::new();
                self.post_switch("", &mut out, false).await?;
                let sync = self.sync_state.lock().unwrap();
                for event in out {
                    self.broadcast_reconciled(event, &sync, started);
                }
            }
            Ok(())
        })
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection superseded"))?
    }

    fn publish_selection(&self, generation: u64) {
        let _sync = self.sync_state.lock().unwrap();
        if generation == self.connection_generation() {
            self.broadcast(self.caps_message());
            self.broadcast(self.link_message_cached());
            self.broadcast(self.native_snapshots_message());
        }
    }

    /// Whether a mixer is in use, also while its connection comes back.
    pub fn uses_mixer(&self) -> bool {
        {
            let link = self.link.read().unwrap();
            if link.offline || !matches!(link.state.as_str(), "connected" | "reconnecting") {
                return false;
            }
        }
        self.active_drv().is_hardware()
    }

    // A provider may retire its old socket before a replacement succeeds.
    // Do not resurrect that cached link without a fresh control response.
    fn interrupted_link(&self) -> Option<LinkState> {
        let mut link = self.link.read().unwrap().clone();
        if link.state != "connected" || !self.active_drv().is_hardware() {
            return None;
        }
        link.state = "reconnecting".into();
        Some(link)
    }

    pub(super) async fn select_driver(
        &self,
        driver: &str,
        addr: Option<&str>,
        selection: LinkTarget<'_>,
    ) -> anyhow::Result<u64> {
        self.select_desk(driver, addr, selection, None).await
    }

    /// Select a mixer, or a model of it without a connection.
    pub(super) async fn select_desk(
        &self,
        driver: &str,
        addr: Option<&str>,
        selection: LinkTarget<'_>,
        offline: Option<Arc<crate::drivers::OfflineDesk>>,
    ) -> anyhow::Result<u64> {
        if !self.known(driver) {
            anyhow::bail!(
                "unknown driver {driver:?}; expected {}",
                self.expected_drivers()
            );
        }
        let target = addr
            .map(str::to_string)
            .unwrap_or_else(|| self.default_addr(driver).to_string());
        self.confirm_mixer().await;
        // Restoration is best-effort if the desk vanished; it must not
        // prevent disconnecting or selecting another driver.
        let _ = self.active_drv().set_spectrum_target("", None).await;
        let drv: Arc<dyn DynDriver> = match &offline {
            Some(desk) => desk.clone(),
            None => self.real_drv(driver),
        };
        let lane = self.signal_lane().await;
        self.finish_signals(&lane).await;
        let handoff = self.live_edits.handoff().await;
        let was_suspended = self.reads_suspended.swap(true, Ordering::AcqRel);
        let generation = self.invalidate_connection();
        drop(handoff);
        drop(lane);
        if drv.needs_hydration() || (self.hydrate_on_connect && !drv.is_hardware()) {
            self.hydrating.store(generation, Ordering::Release);
        }
        // A cancelled dial leaves this unknown until the next connect.
        let scope_known = self.lock_scope_known.swap(false, Ordering::AcqRel);
        if let Err(e) = drv.connect(&target).await {
            self.lock_scope_known.store(scope_known, Ordering::Release);
            self.hydrating.store(0, Ordering::Release);
            let mut link = self.interrupted_link();
            if link.is_some() && self.active_drv().control_health().await.is_ok() {
                link = None;
            }
            let generation = self.settle_selection(generation, was_suspended, link)?;
            // Updates suppressed during verification belong to a live old
            // session. Repair it instead of silently losing that interval.
            self.repair_dirty.store(true, Ordering::Release);
            // The epoch already went out (clients cleared on it) while the
            // previous driver/session is retained: refill it so clients do
            // not strand empty.
            if self.can_snapshot_desk() {
                self.replay_retained_session(generation).await;
            } else {
                self.publish_selection(generation);
            }
            return Err(e);
        }
        let previous = self.active_driver();
        let left = self.active_drv();
        let closed = self.offline_desk();
        if let Some(desk) = &closed {
            self.keep_desk(desk);
        }
        let (device, ip) = match selection {
            LinkTarget::Device { id, ip } => (Some(id), ip),
            _ => (None, target.as_str()),
        };
        // Remember the desk address only on success: a failed connect must
        // not plant an unreachable address that every later scan unicast-
        // probes (slow scans, phantom rows). Hardware scans verify the
        // remembered addresses (broadcast discovery never crosses subnets).
        if offline.is_none() {
            self.remember_desk(driver, &target);
        }
        let scope = LockScope {
            driver: driver.to_string(),
            identity: drv.session_identity(),
            endpoint: drv.lock_endpoint(&target).await,
            topology: drv.topology(),
        };
        {
            let _sync = self.sync_state.lock().unwrap();
            anyhow::ensure!(
                generation == self.connection_gen.load(Ordering::Acquire),
                "Connection changed before mixer activation"
            );
            // Keep pins until a different desk is actually proven. A
            // failed dial retains the previous driver and its lock table.
            let mut prior = self.lock_scope.lock().unwrap();
            let changed = previous != driver || prior.as_ref().is_some_and(|old| old != &scope);
            *prior = Some(scope);
            drop(prior);
            self.lock_scope_known.store(true, Ordering::Release);
            *self.offline_desk.write().unwrap() = offline.clone();
            self.activate_driver(driver);
            // Fail closed if this intent is cancelled during identity reads.
            // Never bind a newly selected socket to the previous desk's link.
            *self.link.write().unwrap() = if drv.is_hardware() {
                LinkState {
                    state: "reconnecting".into(),
                    ip: ip.to_owned(),
                    fs: 0,
                    ..Default::default()
                }
            } else {
                LinkState::default()
            };
            self.health_strikes
                .store(u8::from(drv.is_hardware()), Ordering::Release);
            if changed {
                let mut locks = self.locks.write().unwrap();
                if !locks.is_empty() {
                    for ch in locks.keys() {
                        self.feedback_eq.lock().unwrap().ownership_changed(*ch);
                    }
                    locks.clear();
                    drop(locks);
                    self.publish_locks(None);
                }
            }
        }
        // A successful handshake can change the provider's family scopes.
        self.poll_static.write().unwrap().remove(driver);
        self.poll_core.write().unwrap().remove(driver);
        *self.poll_visible.write().unwrap() = None;
        self.param_cache.write().unwrap().clear();
        self.fx_cache.write().unwrap().clear();
        if drv.is_hardware() {
            self.live_edits.expire_legacy();
        }
        if previous != driver || closed.is_some() || offline.is_some() {
            let _ = left.disconnect().await;
        }
        let relabelled = self.relabel_device(drv.as_ref(), device, ip);
        let mut link = if drv.is_hardware() || !matches!(selection, LinkTarget::Bootstrap) {
            self.resolve_link(device, ip).await
        } else {
            LinkState::default()
        };
        if offline.is_some() {
            link.ip.clear();
            link.offline = true;
        }
        let ready = self.settle_selection(generation, false, Some(link))?;
        self.confirm_session(ready);
        if relabelled {
            self.broadcast(self.devices_message());
        }
        // The FX cache mirrors the active driver (sim rows / xair
        // placeholders); refresh it on every switch, including boot.
        // Seeding performs no hardware queries: actual FX types/params
        // follow channel levels, masters, mutes, names and EQ in the fill.
        self.seed_fx_cache().await;
        // Hardware meter streams need an explicit subscribe per connection
        // generation (sim synthesizes its own levels via `poll_meters`).
        // Best-effort: a failed subscribe leaves the ticker on silence,
        // never fails the connect. Every successful hardware connect
        // resubscribes: the driver drops its old session (clearing
        // `meter_latest`) and its old drain/renewal tasks exit on the
        // generation bump, so skipping the resubscribe here would leave
        // the ticker on silence forever (reconnect-same-driver,
        // disconnect-reconnect, xair->sim->xair all hit this).
        if drv.wants_meter_subscribe() {
            // Drop the previous generation's guard before resubscribing so
            // a failed subscribe cannot leave a stale receiver behind; the
            // next connect retries from clean state.
            *self.meter_guard.write().unwrap() = None;
            *self.meter_driver.write().unwrap() = None;
            match drv.subscribe_meters().await {
                Ok(rx) => {
                    *self.meter_guard.write().unwrap() = Some(rx);
                    *self.meter_driver.write().unwrap() = Some(driver.to_string());
                }
                Err(e) => {
                    openfader_core::diagnostic!(
                        "engine: {driver} meter subscribe failed (meters stay silent): {e:#}"
                    );
                }
            }
        } else {
            // Leaving a hardware meter subscription: drop the guard so the
            // old broadcast receiver is not held past the switch. The
            // driver's own renewal/drain tasks are generation-gated and
            // exit on the next hardware connect (no accumulation).
            *self.meter_guard.write().unwrap() = None;
            *self.meter_driver.write().unwrap() = None;
        }
        Ok(ready)
    }

    /// The first epoch invalidates the previous desk while the driver
    /// handshake is pending. Never activate that epoch: a relay can queue an
    /// edit carrying it behind the connect command, or an attach can still
    /// be reading the previous provider. Publish readiness under a fresh
    /// epoch after either activation or rollback.
    fn settle_selection(
        &self,
        pending: u64,
        suspended: bool,
        link: Option<LinkState>,
    ) -> anyhow::Result<u64> {
        let mut sync = self.sync_state.lock().unwrap();
        anyhow::ensure!(
            self.connection_generation() == pending,
            "Connection changed before mixer readiness"
        );
        if let Some(link) = link {
            self.health_strikes
                .store(u8::from(link.state == "reconnecting"), Ordering::Release);
            *self.link.write().unwrap() = link;
        }
        let ready = self.connection_gen.fetch_add(1, Ordering::AcqRel) + 1;
        *sync = SyncState::default();
        if suspended {
            self.hydrating.store(0, Ordering::Release);
            if !self.active_drv().is_hardware() {
                self.live_edits.local_disconnect.store(ready, Ordering::Release);
            }
        } else {
            let _ = self.hydrating.compare_exchange(
                pending, ready, Ordering::AcqRel, Ordering::Acquire,
            );
        }
        self.reads_suspended.store(suspended, Ordering::Release);
        self.broadcast(Event::SyncEpoch { epoch: ready });
        if !self.locks.read().unwrap().is_empty() {
            self.publish_locks(None);
        }
        drop(sync);
        self.connection_changed.notify_waiters();
        Ok(ready)
    }

    /// Replay the retained session after a failed [`Engine::connect`]: the
    /// generation was already invalidated (clients cleared on its `SyncEpoch`)
    /// but the previous driver stays active with its caches intact. Re-emit
    /// its `caps` + cached `link` + fresh `state` + `masters` + cached
    /// `params` so clients refill instead of stranding empty. Generation-
    /// gated like [`Engine::deferred_fill`]: a racing switch wins and this
    /// replay stays silent; live reads are best-effort (a silent desk drops
    /// frames, never the caller's error).
    pub(super) async fn replay_retained_session(&self, generation: u64) {
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        let sampled = Instant::now();
        let state = self.state_message(None).await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        {
            let sync = self.sync_state.lock().unwrap();
            if self.connection_gen.load(Ordering::Acquire) != generation {
                return;
            }
            self.broadcast_reconciled(self.caps_message(), &sync, sampled);
            self.broadcast_reconciled(self.link_message_cached(), &sync, sampled);
            self.broadcast_reconciled(state, &sync, sampled);
        }
        let masters = self.masters_snapshot().await;
        let info = self.info_message().await.ok();
        let routing = self.routing_message().await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        {
            let mut sync = self.sync_state.lock().unwrap();
            if self.connection_gen.load(Ordering::Acquire) != generation {
                return;
            }
            self.publish_destination_controls(
                &mut sync,
                self.active_drv().destination_controls(),
                None,
            );
            for frame in info
                .into_iter()
                .chain([
                    self.fx_message_cached(),
                    routing,
                    self.scenes_message(),
                    self.native_snapshots_message(),
                ])
                .chain(masters)
            {
                self.broadcast_reconciled(frame, &sync, sampled);
            }
            for frame in self.params_snapshot() {
                self.broadcast_reconciled(frame, &sync, sampled);
            }
            drop(sync);
            self.record_native_view();
        }
    }

    /// Remember a verified desk address under `driver` and persist the map
    /// (best-effort). Only successful connects/probes reach here, so a scan
    /// never unicast-probes a dead host it invented. Sim addresses are not
    /// desks (a scan skips them anyway), so they never touch `desks.json`.
    /// Holds the `desk_addrs` write lock across the synchronous atomic
    /// persist (never across `.await`) so a racing `forget_saved_mixers`
    /// clear cannot interleave between the map insert and the disk write;
    /// failures only log and never fail the connect/probe.
    pub(super) fn remember_desk(&self, driver: &str, addr: &str) {
        if !self.real_drv(driver).is_hardware() {
            return;
        }
        let mut addrs = self.desk_addrs.write().unwrap();
        addrs.insert(driver.to_string(), addr.to_string());
        let Some(dir) = self.address_dir.clone() else {
            return;
        };
        // Best-effort atomic persist while holding the write lock (never
        // across `.await`): `persist_desks` only logs on failure, so a
        // read-only data dir never fails the connect/probe.
        persist_desks(Some(dir.as_path()), &addrs);
    }

    /// Pure-local forget of every saved mixer address: clears the in-memory
    /// remembered desk map and durably persists the empty map. No driver,
    /// query, connect, disconnect, probe, scan or native-view work; no
    /// library revision, health, generation, caps or meter changes. Sync
    /// (no `.await` inside, no `std` lock held across `.await`) so tests
    /// and the `forget_saved_mixers` command share one path.
    pub fn forget_saved_mixers(&self, request_id: String) -> Event {
        const OP: &str = "forget_saved_mixers";
        let ok = |request_id: String| Event::DeviceOperationComplete {
            request_id,
            operation: OP.to_string(),
            results: Vec::new(),
            error: None,
        };
        let err = |request_id: String, message: String| Event::DeviceOperationComplete {
            request_id,
            operation: OP.to_string(),
            results: Vec::new(),
            error: Some(message),
        };
        let Some(dir) = self.address_dir.clone() else {
            self.desk_addrs.write().unwrap().clear();
            return ok(request_id);
        };
        let mut addrs = self.desk_addrs.write().unwrap();
        let empty: HashMap<String, String> = HashMap::new();
        match write_desks_atomic(&dir, &empty) {
            Ok(DesksWriteOutcome::Committed) => {
                addrs.clear();
                drop(addrs);
                ok(request_id)
            }
            Ok(DesksWriteOutcome::Uncertain(message)) => {
                // Rename landed but the directory sync did not prove
                // durability: memory matches the (possibly unproven) disk.
                addrs.clear();
                drop(addrs);
                err(request_id, message)
            }
            Err(message) => err(request_id, message),
        }
    }
}
