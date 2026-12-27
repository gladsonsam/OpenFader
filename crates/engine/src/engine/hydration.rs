//! Connection epoch transitions and staged initial state hydration.

use super::load_progress::LoadProgress;
use super::*;

/// Longest time for the levels of the masters.
const MASTERS_LIMIT: Duration = Duration::from_secs(30);
/// A load that ran this long stops once it gets no new values. It has no other
/// limit, because a slow network can need long for a large mixer.
const LOAD_PATIENCE: Duration = Duration::from_secs(5);
const LOAD_QUIET: Duration = Duration::from_secs(4);
/// Drivers limit each read themselves. This covers sections of many reads.
const LOAD_READ_TIMEOUT: Duration = Duration::from_secs(10);
const LOAD_TICK: Duration = Duration::from_millis(100);
/// With reads under way, a mixer that sends nothing for this long is gone for
/// now. What it did not answer meanwhile is asked again.
const LOAD_SILENCE: Duration = Duration::from_millis(500);
/// A read without an answer for this long, while the mixer answers others, may
/// never get one. The levels count as read without it, and another read may
/// start beside it.
const LOAD_LATE: Duration = Duration::from_millis(1500);
/// So many of those may wait beside the others.
const LOAD_MOST_LATE: usize = 16;

type Leaf = (u16, &'static str);

/// One read of the initial load: a single value, or a section of the mixer
/// that answers several of them.
#[derive(Clone)]
pub(super) struct LoadRead {
    phase: u8,
    section: Option<String>,
    pub(super) leaves: Vec<Leaf>,
    retried: bool,
    /// Its values are counted in the progress already.
    counted: bool,
}

/// A read of the initial load that is under way.
struct Asked {
    at: Instant,
    phase: u8,
    leaves: Vec<Leaf>,
    counted: bool,
    late: bool,
}

pub(super) enum LoadStep {
    /// The levels of the outputs, or the open effect. Both are stored already.
    Masters,
    Read(LoadRead, Instant, anyhow::Result<Vec<(u16, &'static str, ParamValue)>>),
}

impl LoadRead {
    /// Read this value by itself.
    pub(super) fn one(leaf: Leaf) -> Self {
        Self {
            phase: initial_load_priority(leaf.1),
            section: None,
            leaves: vec![leaf],
            retried: false,
            counted: false,
        }
    }

    /// Levels, mutes and names of every strip come first, with the values
    /// behind the faders on screen right after the levels, then the rest of
    /// the strips on screen, then the rest of the mixer. What the mixer did not
    /// answer before comes last.
    fn rank(&self, visible: &[u16], first: &[String]) -> (u8, bool, u8, u16) {
        let ch = self.leaves[0].0;
        if self.retried {
            return (4, false, self.phase, ch);
        }
        if self.phase > 0 && self.leaves.iter().any(|(_, id)| first.iter().any(|f| f == id)) {
            return (1, false, 0, ch);
        }
        if self.phase <= 2 {
            return (self.phase, false, self.phase, ch);
        }
        let shown = self.leaves.iter().any(|(ch, _)| visible.contains(ch));
        (3, !shown, self.phase, ch)
    }
}

impl Engine {
    /// Shared post-switch flow for `connect` / `connect_device` / `offline`:
    /// fast-first. Invalidate parameter caches and queue the
    /// paint-critical `state` + `caps` + cached `link` + `info` set
    /// immediately: caps needs no I/O at all, and an in-process model
    /// answers state/info at once. The remainder
    /// (state + info of a hardware mixer, full FX params, routing, masters)
    /// lands via the fill worker ([`Engine::deferred_fill`]), one broadcast
    /// per frame as it arrives. When an offline change list is pending, the
    /// `offline_diff` is informational. Only reconnecting directly to the
    /// same in-process editor can offer local confirmation.
    pub(super) async fn post_switch(
        &self,
        writer: &str,
        out: &mut Vec<Event>,
        entering_offline: bool,
    ) -> anyhow::Result<()> {
        // End local recording before the first asynchronous read of the
        // new selection. Only offer its diff once the switch has settled.
        let editing = !entering_offline && std::mem::take(&mut self.offline.write().unwrap().active);
        self.param_cache.write().unwrap().clear();
        let driver = self.active_driver();
        self.param_dropped
            .write()
            .unwrap()
            .retain(|(d, _)| d != &driver);
        self.poll_timeouts
            .write()
            .unwrap()
            .retain(|(d, _), _| d != &driver);
        // Push-cache drivers need the same ordered publication as query
        // drivers: reading their initial cache is cheap, but the normal
        // background sweep would otherwise take minutes to expose DSP.
        if self.hydrate_on_connect
            || self.active_drv().needs_hydration()
            || self.active_drv().is_hardware()
        {
            self.hydrating.store(
                self.connection_gen.load(Ordering::Acquire),
                Ordering::Release,
            );
        }
        // connect() already seeded FX for this session. Do not repeat its
        // type queries ahead of channel levels and bus masters.
        self.note_writer_activity(writer);
        // Paint-critical frames first: caps + cached link need no I/O at
        // all (the UI flips to online on caps).
        let labels = self.active_drv().param_label_overrides();
        out.push(self.caps_message());
        self.sync_state.lock().unwrap().caps_labels = Some((driver, labels));
        out.push(self.link_message_cached());
        // A mixer on the network answers after a round trip or more, and a
        // full state takes dozens. The load brings the same values sooner.
        if !self.active_drv().is_hardware() {
            let (state, info) =
                tokio::join!(self.state_message(Some(writer)), self.info_message());
            out.push(state);
            out.extend(info);
        }
        // The read-only native slot frame is sync and needs no I/O, so it
        // always rides along (fresh status on every switch, never the
        // last desk's slots).
        out.push(self.native_snapshots_message());
        self.request_destination_refresh();
        self.record_native_view();
        if entering_offline {
            self.kick_fill();
            return Ok(());
        }
        if self.offer_offline_draft(writer, editing) {
            out.push(self.offline_diff_message());
        }
        self.kick_fill();
        Ok(())
    }

    /// Deferred remainder of [`Engine::post_switch`]: priority control fill
    /// (including masters), state/info, then FX, routing and assignments.
    /// Each phase streams as it lands. Idempotent (cache diffs keep repeats quiet);
    /// every section is best-effort so a silent desk never fails the fill.
    pub(super) async fn deferred_fill(self: &Arc<Self>, generation: u64) {
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return;
        }
        let identity = async {
            let Ok(info) = self.info_message().await else {
                return;
            };
            let known = !matches!(&info, Event::Info { sample_rate: 0, .. });
            self.broadcast(info);
            if known || !self.active_drv().is_hardware() {
                return;
            }
            // The sample rate may only have got lost.
            if let Ok(info @ Event::Info { sample_rate: 1.., .. }) = self.info_message().await {
                self.broadcast(info);
            }
        };
        if self.hydrating.load(Ordering::Acquire) != generation {
            identity.await;
        } else {
            let recovery = self.control_recoveries.load(Ordering::Acquire);
            let (_, ended) =
                tokio::join!(identity, self.hydrate_initial(generation, recovery, true));
            // A recovered link asked for a load of its own, which follows.
            if !ended {
                return;
            }
            // The burst already served pending focus/visible entries.
            // Keep failures queued for normal retry; do not re-read every
            // successfully hydrated input before serving other banks.
            {
                let cache = self.param_cache.read().unwrap();
                self.focus_queue.write().unwrap().retain(|(_, ch, id, _)| {
                    !cache.get(ch).is_some_and(|values| values.contains_key(id))
                });
            }
            self.prio_armed.store(false, Ordering::Relaxed);
            let _ =
                self.hydrating
                    .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire);
        }
        self.fill_rest(generation).await;
    }

    /// What follows the values of the strips.
    async fn fill_rest(&self, generation: u64) {
        let sampled = Instant::now();
        // Everything was just read. Ask again only when something is missing.
        let state = self.known_state_message().await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        {
            let sync = self.sync_state.lock().unwrap();
            self.broadcast_reconciled(state, &sync, sampled);
        }
        // Lower-priority rack/routing/assignment detail follows the controls;
        // the initial fill already streamed bus/subgroup/main master levels.
        self.refresh_fx_cache().await;
        self.broadcast(self.fx_message().await);
        let masters = async {
            self.broadcast(self.routing_message().await);
            let sampled = Instant::now();
            let masters = self.masters_snapshot().await;
            if self.connection_gen.load(Ordering::Acquire) != generation {
                return;
            }
            let sync = self.sync_state.lock().unwrap();
            for frame in masters {
                self.broadcast_reconciled(frame, &sync, sampled);
            }
        };
        tokio::join!(masters, self.load_later(generation));
    }

    /// Read what the load left out, now that the mixer is ready. The poller
    /// reads what gets lost here too.
    async fn load_later(&self, generation: u64) {
        use futures::{stream::FuturesUnordered, StreamExt};
        let driver = &self.active_driver();
        let drv = self.drv(driver);
        let mut waiting: Vec<(Leaf, bool)> = self
            .static_poll_list(driver)
            .into_iter()
            .filter(|(_, id)| drv.param_loads_later(id))
            .map(|leaf| (leaf, false))
            .collect();
        // The next read is at the end. The open strip comes first.
        let open = self.visible.read().unwrap().first().copied();
        waiting.sort_by_key(|((ch, _), _)| std::cmp::Reverse((open != Some(*ch), *ch)));
        let mut running = FuturesUnordered::new();
        loop {
            let quiet = drv.silent_for();
            if self.connection_gen.load(Ordering::Acquire) != generation
                || self.reads_suspended.load(Ordering::Acquire)
                || self.hydrating.load(Ordering::Acquire) != 0
                || quiet >= LOAD_QUIET
            {
                return;
            }
            let yields = quiet >= LOAD_SILENCE
                || Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed));
            // Leaves room for the faders and for writes.
            let most = (self.load_inflight(driver) / 2).max(1);
            while !yields && running.len() < most {
                let Some((leaf, again)) = waiting.pop() else {
                    break;
                };
                if self.fill_settled(driver, leaf.0, leaf.1) {
                    continue;
                }
                running.push(async move {
                    let read = LoadRead::one(leaf);
                    (leaf, again, self.recheck(driver, generation, read).await)
                });
            }
            if running.is_empty() {
                if waiting.is_empty() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            }
            if let Some((leaf, false, false)) = running.next().await {
                waiting.push((leaf, true));
            }
        }
    }

    /// Stop old-session work before replacing a driver session.
    pub(super) fn invalidate_connection(&self) -> u64 {
        // Epoch publication and snapshot delivery share the same barrier.
        let mut sync = self.sync_state.lock().unwrap();
        let generation = self.connection_gen.fetch_add(1, Ordering::AcqRel) + 1;
        if self.active_drv().is_hardware() {
            self.live_edits.expire_legacy();
        }
        self.mix_drafts.interrupt();
        *sync = SyncState::default();
        self.expire_personal_grants();
        self.read_failures.write().unwrap().clear();
        self.broadcast(Event::SyncEpoch { epoch: generation });
        // Clients reset their lock table at the epoch barrier. Preserve
        // still-live ownership through a failed or same-desk reconnect.
        if !self.locks.read().unwrap().is_empty() {
            self.publish_locks(None);
        }
        drop(sync);
        self.connection_changed.notify_waiters();
        self.hydrating.store(0, Ordering::Release);
        self.focus_queue.write().unwrap().clear();
        self.settle_reads.lock().unwrap().clear();
        self.unsent.lock().unwrap().clear();
        generation
    }

    /// Publish only under the session barrier, so a late read cannot refill
    /// a frontend that has already cleared for a different connection.
    pub(super) fn publish_initial(&self, generation: u64, event: Event, sampled: Instant) -> bool {
        let sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return false;
        }
        // An old fill may already have taken its params snapshot when a
        // health recovery invalidated the cache. Do not replay that frame.
        if !sync.master_recovery.as_ref().is_some_and(|m| sampled < m.since) {
            self.broadcast_reconciled(event, &sync, sampled);
        }
        true
    }

    /// Take and send the snapshot under one lock. A push landing between the
    /// two would otherwise be sent first, then replaced by its older value.
    fn replay_initial_params(&self, generation: u64, sampled: Instant) -> bool {
        let sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return false;
        }
        if !sync
            .master_recovery
            .as_ref()
            .is_some_and(|m| sampled < m.since)
        {
            for event in self.params_snapshot() {
                self.broadcast_reconciled(event, &sync, sampled);
            }
        }
        true
    }

    /// Publish changed values under the same barrier as attach and
    /// invalidation. Read current verified cache values here: a newer push or
    /// write eviction must win over a value read earlier in the ready batch.
    pub(super) fn publish_params<K: AsRef<str>>(
        &self,
        generation: u64,
        pending: &BTreeMap<u16, HashSet<K>>,
    ) -> bool {
        let _sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return false;
        }
        let cache = self.param_cache.read().unwrap();
        for (&ch, fields) in pending {
            let Some(row) = cache.get(&ch) else { continue };
            let values: BTreeMap<String, Value> = fields
                .iter()
                .filter_map(|id| Some((id.as_ref().to_string(), row.get(id.as_ref())?.clone())))
                .collect();
            if values.is_empty() {
                continue;
            }
            let authority = Some(
                values
                    .keys()
                    .map(|id| (id.clone(), "verified".to_string()))
                    .collect(),
            );
            self.broadcast(Event::Params {
                ch,
                values,
                key: self.active_strip_key(ch),
                authority,
            });
        }
        true
    }

    /// Bus/subgroup/main display pairs arrive before channel labels or DSP.
    /// Publish each master immediately rather than waiting for assignments,
    /// solo banks, FX, or the rest of the master's snapshot to finish.
    pub(super) async fn hydrate_master_levels(
        &self,
        driver: &str,
        generation: u64,
        deadline: Instant,
    ) {
        let recovery = self.sync_state.lock().unwrap().master_recovery.as_ref()
            .map(master_recovery::MasterRecovery::reads);
        if let Some(reads) = recovery {
            for (index, id) in reads {
                let started = Instant::now();
                if self.connection_gen.load(Ordering::Acquire) != generation
                    || self.reads_suspended.load(Ordering::Acquire)
                    || started >= deadline
                {
                    return;
                }
                if let Ok(Ok(value)) = tokio::time::timeout(
                    deadline.saturating_duration_since(started),
                    self.read_param(driver, StripId(index), &id),
                ).await {
                    self.apply_received(index, &id, &value, Instant::now(), Some(started));
                }
            }
            return;
        }
        let drv = self.drv(driver);
        // Masters that are ordinary strips too arrive with those strips.
        let list = self.static_poll_list(driver);
        let topology = drv.topology();
        let is_strip = |kind, offset: usize| {
            topology.iter().find(|f| f.kind == kind).is_some_and(|f| {
                offset < f.count
                    && ["fader", "mute"]
                        .iter()
                        .all(|id| list.contains(&((f.first + offset) as u16, *id)))
            })
        };
        let sampled = Instant::now();
        if !is_strip(openfader_core::StripKind::Main, 0) {
            let budget = deadline
                .saturating_duration_since(sampled)
                .min(drv.initial_read_timeout());
            let read = async {
                if drv.concurrent_initial_master_reads() {
                    let (fader, muted) = tokio::join!(drv.get_main_fader(), drv.get_main_mute());
                    (fader.ok(), muted.ok())
                } else {
                    (
                        drv.get_main_fader().await.ok(),
                        drv.get_main_mute().await.ok(),
                    )
                }
            };
            if let Ok((fader, muted)) = tokio::time::timeout(budget, read).await {
                self.publish_initial(generation, Event::Main { fader, muted }, sampled);
            }
            if sampled.elapsed() >= Duration::from_millis(300) {
                openfader_core::diagnostic!(
                    "engine: {driver} slow initial main: {:?}",
                    sampled.elapsed()
                );
            }
        }
        for bus in 0..drv.bus_count() {
            if is_strip(openfader_core::StripKind::Bus, usize::from(bus)) {
                continue;
            }
            let sampled = Instant::now();
            let read = async { Ok((drv.get_bus_fader(bus).await?, drv.get_bus_mute(bus).await?)) };
            let event = |fader, muted| Event::Bus {
                bus,
                fader,
                muted,
                key: bus_event_key(bus),
            };
            if !self
                .publish_initial_master(generation, deadline, drv.as_ref(), read, event)
                .await
            {
                return;
            }
            if sampled.elapsed() >= Duration::from_millis(300) {
                openfader_core::diagnostic!(
                    "engine: {driver} slow initial bus {bus}: {:?}",
                    sampled.elapsed()
                );
            }
            if Instant::now() >= deadline {
                return;
            }
        }
        for group in 0..drv.subgroup_count() {
            let read = async {
                Ok((
                    drv.get_subgroup_fader(group).await?,
                    drv.get_subgroup_mute(group).await?,
                ))
            };
            let event = |fader, muted| Event::Subgroup {
                group,
                fader,
                muted,
                key: subgroup_event_key(group),
            };
            if !self
                .publish_initial_master(generation, deadline, drv.as_ref(), read, event)
                .await
                || Instant::now() >= deadline
            {
                return;
            }
        }
    }

    /// Publish one bus/subgroup fader+mute read within the fill deadline.
    /// False means the session changed and the master fill must stop.
    async fn publish_initial_master(
        &self,
        generation: u64,
        deadline: Instant,
        drv: &dyn DynDriver,
        read: impl std::future::Future<Output = anyhow::Result<(f32, bool)>>,
        event: impl FnOnce(f32, bool) -> Event,
    ) -> bool {
        let sampled = Instant::now();
        let budget = deadline
            .saturating_duration_since(sampled)
            .min(drv.initial_read_timeout());
        match tokio::time::timeout(budget, read).await {
            Ok(Ok((fader, muted))) => {
                self.publish_initial(generation, event(fader, muted), sampled)
            }
            _ => true,
        }
    }

    /// Group the values still to be read into reads. Provider scopes and
    /// capabilities have already decided which values exist.
    pub(super) fn load_reads(
        &self,
        driver: &str,
        list: &[Leaf],
        known: impl Fn(u16, &str) -> bool,
    ) -> Vec<LoadRead> {
        let drv = self.drv(driver);
        let inputs = drv.preamp_invalidation_fields(true);
        // A page cannot show a control before the value that decides about it,
        // such as the loaded processor model.
        let mut deciding = HashSet::new();
        for when in drv.param_presentations().iter().filter_map(|row| row.when) {
            when.collect_ids(&mut deciding);
        }
        // Routed input controls need a source and its guard before the
        // deeper processing sweep. Keep the initial fader bursts first.
        let phase = |id: &str| {
            let phase = if inputs.contains(&id) { 3 } else { initial_load_priority(id) };
            if deciding.contains(id) { phase.min(3) } else { phase }
        };
        let mut reads: Vec<LoadRead> = Vec::new();
        let mut sections = HashMap::<String, usize>::new();
        let mut seen = HashSet::new();
        for &(ch, id) in list {
            // Fetch solo through the regular bank lane, after DSP. The list
            // can hold a pair twice (catalogue plus extra rows).
            if id == "solo" || !seen.insert((ch, id)) || known(ch, id) {
                continue;
            }
            let section = drv.param_section(StripId(ch), id);
            if let Some(&at) = section.as_ref().and_then(|key| sections.get(key)) {
                reads[at].phase = reads[at].phase.min(phase(id));
                reads[at].leaves.push((ch, id));
                continue;
            }
            if let Some(key) = &section {
                sections.insert(key.clone(), reads.len());
            }
            reads.push(LoadRead {
                phase: phase(id),
                section,
                leaves: vec![(ch, id)],
                retried: false,
                counted: false,
            });
        }
        reads
    }

    pub(super) async fn load_read(&self, driver: &str, read: LoadRead) -> LoadStep {
        let started = Instant::now();
        let work = async {
            match (&read.section, read.leaves.as_slice()) {
                (_, &[(ch, id)]) => {
                    let value = self.read_unless_resting(driver, StripId(ch), id).await?;
                    Ok(vec![(ch, id, value)])
                }
                (Some(section), _) => self.drv(driver).read_section(section).await,
                (None, _) => Ok(Vec::new()),
            }
        };
        let result = tokio::time::timeout(LOAD_READ_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("load read timed out")));
        LoadStep::Read(read, started, result)
    }

    /// Bounded concurrent load of the whole mixer, see [`LoadRead::rank`]
    /// for the order. The strips on screen are looked up for every read, so
    /// a page change during the load is followed at once. It ends when
    /// everything was asked, or when the mixer sends something but no answers.
    /// Values still missing then go to the poller's queue in the same order.
    /// While the mixer sends nothing at all, the load waits for it if `wait`
    /// is set. False means that the load is not over: another one replaces it,
    /// or the mixer is silent and the caller has to start it again.
    pub(super) async fn hydrate_initial(
        &self,
        generation: u64,
        recovery: u64,
        wait: bool,
    ) -> bool {
        use futures::{future::BoxFuture, stream::FuturesUnordered, FutureExt, StreamExt};
        let driver = self.active_driver();
        let start = Instant::now();
        let drv = self.drv(&driver);
        let hardware = drv.is_hardware();
        let mut list = self.static_poll_list(&driver);
        // A strip that is open during a reload keeps all of its settings.
        let open = self.visible.read().unwrap().first().copied();
        let mut later = list.clone();
        list.retain(|(ch, id)| open == Some(*ch) || !drv.param_loads_later(id));
        later.retain(|(ch, id)| open != Some(*ch) && drv.param_loads_later(id));
        list.sort_by_key(|(ch, id)| (initial_load_priority(id), *ch));
        let mut waiting = self.load_reads(&driver, &list, |ch, id| self.fill_settled(&driver, ch, id));
        let inputs = self.drv(&driver).preamp_invalidation_fields(true);
        let stage = |id: &str| LoadProgress::stage(id, inputs);
        let mut progress = LoadProgress::new(
            waiting.iter().flat_map(|read| read.leaves.iter().map(|(_, id)| *id)),
            inputs,
        );
        let mut running = FuturesUnordered::<BoxFuture<'_, LoadStep>>::new();
        let mut asked = HashMap::<Leaf, Asked>::new();
        let mut masters_asked = false;
        let mut fx_asked = None;
        let mut answered = start;
        // The last moment without a sign of the mixer.
        let mut silent: Option<Instant> = None;
        // The last moment when reads had to wait.
        let mut held: Option<Instant> = None;
        let mut reads = 0usize;
        // Not there now, such as the settings of a model that is not loaded.
        let mut refused = HashSet::<Leaf>::new();
        // What the waiting reads were sorted for, and how many were left.
        let mut ordered: Option<(Vec<u16>, Vec<String>, usize)> = None;
        loop {
            if self.connection_gen.load(Ordering::Acquire) != generation
                || self.control_recoveries.load(Ordering::Acquire) != recovery
            {
                return false;
            }
            let now = Instant::now();
            let quiet = drv.silent_for();
            if quiet >= LOAD_SILENCE {
                if !wait && now - start >= LOAD_PATIENCE && quiet >= LOAD_QUIET {
                    return false;
                }
                silent = Some(now);
                held = Some(now);
                answered = now;
            }
            if now - start >= LOAD_PATIENCE && now - answered >= LOAD_QUIET {
                break;
            }
            // Nothing is late that waited for a silent mixer or for a write.
            for read in asked.values_mut().filter(|read| {
                !read.late && now - read.at >= LOAD_LATE && held.is_none_or(|held| held < read.at)
            }) {
                read.late = true;
                if !std::mem::replace(&mut read.counted, true) {
                    read.leaves
                        .iter()
                        .for_each(|(_, id)| progress.settled(stage(id)));
                }
            }
            if hardware && quiet < LOAD_SILENCE {
                if let Some(event) = progress.event(generation, None) {
                    self.publish_initial(generation, event, start);
                }
            }
            let levels_read = !waiting.iter().any(|read| read.phase == 0 && !read.counted)
                && !asked.values().any(|read| read.phase == 0 && !read.counted);
            if levels_read && !masters_asked {
                masters_asked = true;
                openfader_core::diagnostic!(
                    "engine: {driver} initial levels ready in {:?}",
                    start.elapsed()
                );
                if !self.replay_initial_params(generation, start) {
                    return false;
                }
                self.levels_read.store(generation, Ordering::Release);
                let driver = driver.as_str();
                let deadline = now + MASTERS_LIMIT;
                running.push(
                    async move {
                        self.hydrate_master_levels(driver, generation, deadline).await;
                        LoadStep::Masters
                    }
                    .boxed(),
                );
            }
            // An open effect does not wait for the settings of every strip.
            if masters_asked && quiet < LOAD_SILENCE {
                let open = self.open_numbered_fx(drv.as_ref());
                if let Some(slot) = open.filter(|_| open != fx_asked) {
                    fx_asked = open;
                    let drv = drv.as_ref();
                    running.push(
                        async move {
                            self.read_open_fx(drv, generation, slot).await;
                            LoadStep::Masters
                        }
                        .boxed(),
                    );
                }
            }
            // A write in progress goes first. Reads already sent still finish.
            let yields = Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed));
            if yields {
                held = Some(now);
            }
            // Follows the round trip, which is known better after a while.
            let late = asked.values().filter(|read| read.late).count();
            let inflight = self.load_inflight(&driver) + late.min(LOAD_MOST_LATE);
            if !yields && running.len() < inflight && !waiting.is_empty() {
                // The next read is at the end. Sort again only for another
                // page or a read that came back.
                let mut shown = self.visible.read().unwrap().clone();
                let open = shown.first().copied();
                // The page that is shown while the mixer loads has no open
                // strip yet, but previews of all that are in sight.
                for strips in self.shown.read().unwrap().values() {
                    for &ch in strips {
                        if !shown.contains(&ch) {
                            shown.push(ch);
                        }
                    }
                }
                let first = self.read_first.read().unwrap().clone();
                // A strip that opens during the load gets all of its settings.
                if let Some(open) = open {
                    let own: Vec<_> = later.iter().filter(|(ch, _)| *ch == open).copied().collect();
                    if !own.is_empty() {
                        later.retain(|(ch, _)| *ch != open);
                        waiting.extend(self.load_reads(&driver, &own, |ch, id| {
                            self.fill_settled(&driver, ch, id)
                        }));
                    }
                }
                if ordered.as_ref() != Some(&(shown.clone(), first.clone(), waiting.len())) {
                    waiting.sort_by_cached_key(|read| std::cmp::Reverse(read.rank(&shown, &first)));
                }
                while running.len() < inflight {
                    let Some(mut read) = waiting.pop() else {
                        break;
                    };
                    // The mixer may have sent some of these by itself.
                    read.leaves.retain(|&(ch, id)| {
                        let settled = self.fill_settled(&driver, ch, id);
                        if settled && !read.counted {
                            progress.settled(stage(id));
                        }
                        !settled
                    });
                    let Some(&key) = read.leaves.first() else {
                        continue;
                    };
                    reads += 1;
                    let under_way = Asked {
                        at: Instant::now(),
                        phase: read.phase,
                        leaves: read.leaves.clone(),
                        counted: read.counted,
                        late: false,
                    };
                    asked.insert(key, under_way);
                    running.push(self.load_read(&driver, read).boxed());
                }
                ordered = Some((shown, first, waiting.len()));
            }
            if running.is_empty() {
                if waiting.is_empty() && masters_asked {
                    break;
                }
                if yields {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                continue;
            }
            let Ok(Some(first)) = tokio::time::timeout(LOAD_TICK, running.next()).await else {
                continue;
            };
            // Gather only what is ready already, so slow reads never hold
            // back the values of others.
            let mut ready = vec![first];
            while let Some(Some(step)) = running.next().now_or_never() {
                ready.push(step);
            }
            let mut changed = BTreeMap::<u16, HashSet<&str>>::new();
            for step in ready {
                let LoadStep::Read(mut read, started, result) = step else {
                    continue;
                };
                let was = asked.remove(&read.leaves[0]);
                read.counted |= was.is_some_and(|was| was.counted);
                if self.connection_gen.load(Ordering::Acquire) != generation {
                    return false;
                }
                if started.elapsed() >= Duration::from_millis(300) {
                    openfader_core::diagnostic!(
                        "engine: {driver} slow initial read {:?}: {:?}",
                        read.leaves[0],
                        started.elapsed()
                    );
                }
                let mut settled = |id: &str| {
                    if !read.counted {
                        progress.settled(stage(id));
                    }
                };
                let mut left = read.leaves.clone();
                match result {
                    Ok(values) => {
                        let received = Instant::now();
                        for (ch, id, value) in values {
                            let Some(at) = left.iter().position(|leaf| *leaf == (ch, id)) else {
                                continue;
                            };
                            left.swap_remove(at);
                            answered = received;
                            settled(id);
                            self.note_read_ok(&driver, ch, id);
                            self.apply_initial_received(ch, id, &value, received, started);
                            if !id.starts_with('_') {
                                changed.entry(ch).or_default().insert(id);
                            }
                        }
                    }
                    Err(e) if is_timeout_error(&e) => {
                        // Not refused: the mixer was away while this waited.
                        let away = silent.is_some_and(|at| at >= started);
                        if away {
                            waiting.push(read);
                            continue;
                        }
                        left.iter().for_each(|(_, id)| settled(id));
                        match *left {
                            // The poller must not wait for it at once.
                            [(ch, id)] if read.retried => {
                                refused.insert((ch, id));
                                self.rest_read(&driver, ch, id);
                            }
                            // A mixer may answer values, but not the section.
                            _ if read.retried => {
                                waiting.extend(left.into_iter().map(|leaf| LoadRead {
                                    section: None,
                                    leaves: vec![leaf],
                                    counted: true,
                                    ..read
                                }));
                            }
                            _ => waiting.push(LoadRead {
                                retried: true,
                                counted: true,
                                ..read
                            }),
                        }
                        continue;
                    }
                    Err(e) => {
                        if let [(ch, id)] = *left {
                            settled(id);
                            refused.insert((ch, id));
                            self.note_read_error(&driver, ch, id, &e);
                            continue;
                        }
                    }
                }
                // What a section did not hold is read value by value.
                waiting.extend(left.into_iter().map(|leaf| LoadRead {
                    phase: read.phase,
                    section: None,
                    leaves: vec![leaf],
                    retried: false,
                    counted: read.counted,
                }));
            }
            if !self.publish_params(generation, &changed) {
                return false;
            }
        }
        drop(running);
        for read in asked.values().filter(|read| read.late) {
            if let [(ch, id)] = *read.leaves {
                refused.insert((ch, id));
                self.rest_read(&driver, ch, id);
            }
        }
        // Individual reads already stream. This also covers clients that
        // attached during the load.
        if !self.replay_initial_params(generation, start) {
            return false;
        }
        // Do not strand unfilled EQ behind a strip-major background sweep.
        // Preserve explicit focus ahead of this continuation and deduplicate
        // against it. The regular poll budget/fairness/write priority applies.
        // A value whose reply got lost goes before those the mixer refused.
        list.sort_by_key(|leaf| refused.contains(leaf));
        let sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return false;
        }
        let cache = self.param_cache.read().unwrap();
        let dropped = self.param_dropped.read().unwrap();
        let mut queue = self.focus_queue.write().unwrap();
        let provider = self.drv(&driver);
        // The mixer may have no such setting on this strip as it is patched now.
        let absent = |ch: u16, id: &str| {
            let strips = provider.param_applicable_strips(id);
            strips.is_some_and(|strips| !strips.contains(&ch))
        };
        let mut missing = 0;
        for (ch, id) in list {
            if !cache.get(&ch).is_some_and(|v| v.contains_key(id)) && absent(ch, id) {
                continue;
            }
            if id != "solo" && !cache.get(&ch).is_some_and(|v| v.contains_key(id)) {
                missing += 1;
            }
            if id != "solo"
                && !cache.get(&ch).is_some_and(|v| v.contains_key(id))
                && !dropped.contains(&(driver.clone(), id.to_string()))
                && !queue
                    .iter()
                    .any(|(d, c, p, _)| d == &driver && *c == ch && p == id)
            {
                queue.push_back((driver.clone(), ch, id.to_string(), String::new()));
            }
        }
        drop(queue);
        drop(dropped);
        drop(cache);
        if let Some(event) = progress.event(generation, Some(missing)).filter(|_| hardware) {
            self.broadcast(event);
        }
        drop(sync);
        openfader_core::diagnostic!(
            "engine: {driver} initial fill {:?} ({reads} reads); the poller reads what is missing",
            start.elapsed()
        );
        true
    }

    /// Whether an initial-fill leaf is already cached or dropped for `driver`.
    fn fill_settled(&self, driver: &str, ch: u16, id: &str) -> bool {
        self.param_cache
            .read()
            .unwrap()
            .get(&ch)
            .is_some_and(|values| values.contains_key(id))
            || self
                .param_dropped
                .read()
                .unwrap()
                .contains(&(driver.to_string(), id.to_string()))
    }

    /// Wake the fill worker for one [`Engine::deferred_fill`] pass
    /// (coalesced by generation, see [`Engine::ensure_tasks`]).
    pub(super) fn kick_fill(&self) {
        self.fill_connection_gen.store(
            self.connection_gen.load(Ordering::Acquire),
            Ordering::Release,
        );
        self.fill_gen.fetch_add(1, Ordering::AcqRel);
        self.fill_notify.notify_one();
    }
}
