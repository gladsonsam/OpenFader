//! Clients operations.

use super::*;

/// What a newcomer is here for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joins {
    Stay,
    Read,
    Command,
}

impl Engine {
    pub(super) fn can_snapshot_desk(&self) -> bool {
        !self.active_drv().is_hardware()
            || (!self.reads_suspended.load(Ordering::Acquire)
                && self.link.read().unwrap().state == "connected")
    }

    // An unanswered health probe must not put a new client behind a whole
    // sequence of provider timeouts. Keep topology and link available while
    // waiting for the ordinary recovery worker to refill observed controls.
    async fn desk_snapshot(&self, live: bool) -> (Event, Option<Event>, Option<Event>, Vec<Event>) {
        if !live {
            let state = Event::State {
                driver: self.active_driver(),
                output_meter_targets: self.active_drv().output_meter_targets(),
                strips: Vec::new(),
                main_fader: None,
                by: None,
                repeats_params: false,
            };
            return (state, None, None, Vec::new());
        }
        let (state, info, routing, masters) = tokio::join!(
            self.state_message(None),
            self.info_message(),
            self.routing_message(),
            self.masters_snapshot(),
        );
        (state, info.ok(), Some(routing), masters)
    }

    /// Attach a client: allocate its id, register it, and queue the
    /// initial snapshot (`you`, `state`, `shows`, `clients`, `locks`,
    /// slim `caps` (essentials lane, the full catalogue follows on the
    /// client's first `hello`), `devices`,
    /// `link`, `info`?, `scenes`, `fx`, `routing`? (while reachable),
    /// master-section frames (`bus`/`subgroup`/`mute_group` + sparse
    /// assigns + `main` + sparse `solo`), then one `params` frame per
    /// cached channel, then the read-only `native_snapshots` frame, then
    /// (device mode only) the `local_library_status` frame) into the new
    /// mailbox before any live broadcast can reach it. The join roster
    /// update goes to the already-connected siblings only.
    ///
    /// Dropping the returned handle detaches the client (roster update +
    /// lock auto-release); call [`ClientHandle::detach`] for an explicit
    /// async detach. Starts the background poller/sweeper/meter tasks on
    /// first call (requires a Tokio runtime).
    pub async fn attach(self: &Arc<Self>, label: Option<String>) -> ClientHandle {
        self.attach_with_policy(label, Policy::admin(), Joins::Stay)
            .await
    }

    /// For somebody who reads the snapshot and goes. The others are not told,
    /// and the mixer is not asked for anything.
    pub async fn attach_to_read(self: &Arc<Self>, label: Option<String>) -> ClientHandle {
        self.attach_with_policy(label, Policy::admin(), Joins::Read)
            .await
    }

    /// For somebody who sends a command and goes. The snapshot has only the
    /// strips, the scenes, the link and what the mixer can do.
    pub async fn attach_to_command(self: &Arc<Self>, label: Option<String>) -> ClientHandle {
        self.attach_with_policy(label, Policy::admin(), Joins::Command)
            .await
    }

    /// The output pair that a strip belongs to. An edit has to name it.
    pub fn output_relationship(
        &self,
        target: &str,
    ) -> Option<openfader_core::output_relationships::OutputRelationship> {
        self.active_drv()
            .output_relationships()
            .into_iter()
            .find(|pair| pair.members.iter().any(|member| member == target))
    }

    /// Remote sockets start without edit authority until the trusted
    /// host binds the authenticated identity to this attachment.
    pub async fn attach_remote(self: &Arc<Self>, label: Option<String>) -> ClientHandle {
        self.attach_with_policy(label, Policy::musician([]), Joins::Stay)
            .await
    }

    async fn attach_with_policy(
        self: &Arc<Self>,
        label: Option<String>,
        policy: Policy,
        joins: Joins,
    ) -> ClientHandle {
        let whole = joins != Joins::Command;
        self.ensure_tasks();
        let (id, clean) = self.alloc_client(label.as_deref());
        let (tx, rx) = mpsc::unbounded_channel();
        // A connection can change while the async snapshot is being read.
        // Retry before registering so no old rows follow the new epoch.
        loop {
            let generation = self.connection_gen.load(Ordering::Acquire);

            // Snapshot the world before registering, so no live broadcast can
            // overtake the initial frames in the newcomer's mailbox. The async
            // pieces are independent reads, join them so the wall time is the
            // slowest, not the sum (on hardware drivers these are desk
            // queries); the sync pieces (shows/locks/caps/devices/link/params)
            // are lock-local and stay serial.
            let stable = !self.reads_suspended.load(Ordering::Acquire);
            let snapshot_started = Instant::now();
            // Per-mailbox realtime coalescing state: created per attach
            // attempt (a generation retry discards it with the snapshot).
            let rt = Arc::new(std::sync::Mutex::new(RtSlots::default()));
            let queued = Arc::new(AtomicUsize::new(0));
            let you = Event::You { id: id.clone() };
            let shows = self.shows_message();
            let caps = self.caps_slim_message();
            let devices = self.devices_message();
            let live = self.can_snapshot_desk();
            // Sync lock-local read (no I/O): the read-only native slot
            // frame for this snapshot.
            let native = self.native_snapshots_message();
            let scenes = self.scenes_message();
            // The engine follows every change on the mixer, so the newcomer gets
            // what the others know and does not wait for the mixer.
            let known = live && self.active_drv().is_hardware();
            let loading = self.hydrating.load(Ordering::Acquire) != 0;
            let (state, mut info, mut routing, mut masters) = if !known {
                self.desk_snapshot(live).await
            } else if loading {
                (self.observed_state_message(None), None, None, Vec::new())
            } else {
                (self.known_state_message().await, None, None, Vec::new())
            };
            let command_snapshot = joins == Joins::Command;

            {
                // No async work under these locks. Prefix, current cache replay
                // and registration are indivisible with respect to live delivery.
                let mut sync = self.sync_state.lock().unwrap();
                if self.connection_gen.load(Ordering::Acquire) != generation
                    || self.can_snapshot_desk() != live
                {
                    continue;
                }
                let link = self.link_message_cached();
                let params = if live && whole {
                    let mut params = self.params_snapshot();
                    params.extend(self.sent_params(&sync));
                    params
                } else {
                    Vec::new()
                };
                let fx = self.fx_message_cached();
                let mut clients = self.clients.write().unwrap();
                if known && whole {
                    (info, routing, masters) = self.known_desk();
                } else if known && command_snapshot {
                    masters = self.known_command_masters();
                }
                self.policy_revisions.write().unwrap().insert(id.clone(), 0);
                self.live_edits
                    .attach(&id, stable && !self.reads_suspended.load(Ordering::Acquire));
                clients.insert(
                    id.clone(),
                    ClientEntry {
                        mailbox: tx.clone(),
                        rt: Arc::clone(&rt),
                        queued: Arc::clone(&queued),
                        label: clean.clone(),
                        connected_at: Instant::now(),
                        last_write: None,
                        policy: self.with_level_limit(policy),
                        grant: None,
                        binary_meters: false,
                        taps: false,
                        meter_batches: false,
                        strip_params: false,
                        output_levels: false,
                        destination_changes: false,
                        binary_outputs: false,
                        joined_params: false,
                        quiet: false,
                        spectrum: true,
                        meters: true,
                        caps_full: false,
                    },
                );
                let mut writers: Vec<_> = clients
                    .iter()
                    .filter(|(_, c)| c.last_write.is_some_and(|t| t.elapsed().as_secs() < 10))
                    .map(|(id, _)| id.clone())
                    .collect();
                writers.sort();
                let roster = Event::Clients {
                    count: clients.len(),
                    writers,
                };
                self.looked_at.notify_waiters();
                let entry = clients.get(&id).expect("client just inserted");
                // Sample under the registration barrier after the async
                // desk reads. Later lock broadcasts queue behind this replay.
                let locks = self.locks_message();
                let limited = self.limited_locks_message(entry, &clients);
                // Read-only native slots ride after the param plane (past
                // every position existing snapshots assert) and before the
                // epoch barrier.
                let frames = [you, state, shows, roster, locks, caps, devices, link]
                    .into_iter()
                    .chain(info)
                    .chain([scenes, fx])
                    .chain(routing)
                    .chain(Self::partial_masters(&sync).filter(|_| live))
                    .chain(masters)
                    .chain(params)
                    .chain(std::iter::once(native))
                    .chain(self.device_library_status())
                    .chain(limited)
                    .chain(
                        sync.typed
                            .values()
                            .filter(|event| live && !matches!(event, Event::Master { .. }))
                            .cloned(),
                    )
                    .chain(std::iter::once(Event::SyncEpoch { epoch: generation }));
                for frame in frames {
                    let needed = matches!(
                        frame,
                        Event::You { .. }
                            | Event::State { .. }
                            | Event::Caps { .. }
                            | Event::Link { .. }
                            | Event::Scenes { .. }
                            | Event::MuteGroup { .. }
                            | Event::Main { .. }
                            | Event::SyncEpoch { .. }
                    );
                    if !whole && !needed {
                        continue;
                    }
                    if let Some(event) = self.reconcile_event(frame, &sync, snapshot_started) {
                        Self::push_to(entry, SharedEvent::new(event));
                    }
                }
                if live && whole {
                    self.publish_destination_controls(
                        &mut sync,
                        self.active_drv().destination_controls(),
                        Some((&id, &clients)),
                    );
                    if let Some(frame) = self.group_mutes_message(generation) {
                        Self::push_to(entry, SharedEvent::new(frame));
                    }
                    if let Some(event) = self.known_load() {
                        Self::push_to(entry, SharedEvent::new(event));
                    }
                } else if whole {
                    // The newcomer has no controls that a change could name.
                    sync.destination_extras = None;
                }
                // Remember the emitted native view so the ticker stays quiet until it
                // changes. A push landing between the sample above and
                // this record only delays one frame (views are cumulative
                // state, nothing is lost).
                self.record_native_view();
            }
            // Siblings learn about the join; the newcomer already has it.
            let stays = joins == Joins::Stay;
            if stays {
                self.broadcast_except(self.clients_message(), &id);
            }
            // A fresh page on a seeded-but-incomplete FX cache (boot with a
            // numbered rack) completes the params in the background instead of
            // waiting out the one-param-per-tick poller trickle.
            if live
                && stays
                && (self.hydrating.load(Ordering::Acquire) != 0 || !self.fx_cache_complete())
            {
                self.kick_fill();
            }
            // A running load tells everything at its end.
            if known && stays && self.hydrating.load(Ordering::Acquire) == 0 {
                self.check_known_desk(generation);
            }
            return ClientHandle {
                id: id.clone(),
                engine: Arc::clone(self),
                runtime: tokio::runtime::Handle::try_current().ok(),
                events: ClientMailbox::new(rx, tx, rt, queued),
            };
        }
    }

    /// Queue a FRESH snapshot into an already-attached client's mailbox
    /// the resume path for adapters whose transport was suspended (mobile
    /// WebView backgrounded: the pushes stop, the world moves on). Same
    /// frame set an [`attach`](Engine::attach) snapshot carries, minus
    /// `you`, but with the FULL `caps` catalogue (attach ships the slim
    /// lane; a resumed UI already holds the catalogue and must never have
    /// it downgraded): `state`, `shows`, `clients`, `locks`, `caps`,
    /// `devices`, `link`, `info` (best-effort), `scenes`, `fx`, `routing`,
    /// `masters_snapshot`, then one `params` frame per cached channel,
    /// then the read-only `native_snapshots` frame, then (device mode
    /// only) the `local_library_status` frame.
    ///
    /// Never re-inserts the client, never touches locks/roles, and no-ops
    /// when the id is not attached. Cheap enough to be idempotent: adapters
    /// call it on every foreground transition so a suspended UI catches up
    /// in one batch instead of replaying frames queued while hidden.
    pub async fn push_snapshot(&self, client_id: &str) {
        let attached = self.clients.read().unwrap().contains_key(client_id);
        if !attached {
            return;
        }
        let mut same_mixer = false;
        if self.active_drv().is_hardware() && self.can_snapshot_desk() {
            // The app may have slept through a swap of the mixer.
            let drv = self.active_drv();
            match self.mixer_replaced(drv.as_ref()).await {
                Ok(true) => self.hold_replaced(drv.as_ref()),
                Ok(false) => same_mixer = true,
                Err(_) => {}
            }
        }
        if self.active_drv().is_hardware() && self.can_snapshot_desk() {
            // Explicit native resync is a generation boundary, unlike
            // ordinary push delivery. Hydrate within the existing 5s budget;
            // unknowns remain absent if that budget is spent.
            let epoch = self.connection_gen.load(Ordering::Acquire);
            let lane = self.signal_lane().await;
            if epoch != self.connection_gen.load(Ordering::Acquire)
                || !self.can_snapshot_desk()
                || !self.has_client(client_id)
            {
                return;
            }
            self.finish_key_listen(&lane).await;
            let handoff = self.live_edits.handoff().await;
            let generation = self.invalidate_connection();
            drop(handoff);
            if same_mixer {
                self.confirm_session(generation);
            }
            self.param_cache.write().unwrap().clear();
            for row in self.fx_cache.write().unwrap().iter_mut() {
                row.params.clear();
            }
            self.hydrating.store(generation, Ordering::Release);
            drop(lane);
            if let Err(error) = self.active_drv().refresh_streams().await {
                openfader_core::diagnostic!("engine: resume stream renewal failed: {error}");
            }
            let recovery = self.control_recoveries.load(Ordering::Acquire);
            let ended = self.hydrate_initial(generation, recovery, false).await;
            if self.connection_gen.load(Ordering::Acquire) != generation {
                return;
            }
            if ended {
                let _ =
                    self.hydrating
                        .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire);
                self.refresh_fx_cache().await;
            } else {
                // The client gets what is known, and the load goes on.
                self.kick_fill();
            }
        }
        // Build everything before touching the mailbox: same order as
        // `attach` (R1 prefix then R2), so a resumed client parses exactly
        // what a fresh one does.
        let generation = self.connection_gen.load(Ordering::Acquire);
        let snapshot_started = Instant::now();
        let live = self.can_snapshot_desk();
        let (state, info, routing, masters) = self.desk_snapshot(live).await;
        let shows = self.shows_message();
        let roster = self.clients_message();
        let locks = self.locks_message();
        let caps = self.caps_message();
        let devices = self.devices_message();
        let scenes = self.scenes_message();
        let mut sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.can_snapshot_desk() != live
        {
            return;
        }
        let link = self.link_message_cached();
        let params = if live {
            let mut params = self.params_snapshot();
            params.extend(self.sent_params(&sync));
            params
        } else {
            Vec::new()
        };
        let fx = self.fx_message_cached();
        // Read-only native slots ride after the param plane (same position
        // as `attach`), before the epoch barrier.
        let native = self.native_snapshots_message();
        for event in [state, shows, roster, locks, caps, devices, link]
            .into_iter()
            .chain(info)
            .chain([scenes, fx])
            .chain(routing)
            .chain(Self::partial_masters(&sync).filter(|_| live))
            .chain(masters)
            .chain(params)
            .chain(std::iter::once(native))
            .chain(self.device_library_status())
            .chain(
                sync.typed
                    .values()
                    .filter(|event| live && !matches!(event, Event::Master { .. }))
                    .cloned(),
            )
            .chain(std::iter::once(Event::SyncEpoch { epoch: generation }))
        {
            if let Some(event) = self.reconcile_event(event, &sync, snapshot_started) {
                self.unicast(client_id, event);
            }
        }
        if live {
            self.publish_destination_controls(
                &mut sync,
                self.active_drv().destination_controls(),
                Some((client_id, &self.clients.read().unwrap())),
            );
            if let Some(frame) = self.group_mutes_message(generation) {
                self.unicast(client_id, frame);
            }
        } else {
            sync.destination_extras = None;
        }
        drop(sync);
        self.record_native_view();
        self.publish_client_policy(client_id);
    }

    pub(super) fn publish_client_policy(&self, id: &str) {
        if let Some(entry) = self.clients.read().unwrap().get(id) {
            self.queue_client_policy(id, entry);
        }
    }

    // Hold the clients lock through enqueue so no older hello/resync can
    // overtake a policy replacement. Never put this frame on the shared bus.
    pub(super) fn queue_client_policy(&self, id: &str, entry: &ClientEntry) {
        let policy = &entry.policy;
        let role = match policy.role {
            Role::Admin => "admin",
            Role::Engineer => "engineer",
            Role::Musician => "musician",
        };
        let allowed_strips = policy.allowed_strips.as_ref().map(|strips| {
            let mut sorted: Vec<_> = strips.iter().copied().collect();
            sorted.sort_unstable();
            sorted
        });
        Self::push_to(
            entry,
            SharedEvent::new(Event::ClientPolicy {
                id: id.to_owned(),
                role: role.to_owned(),
                allowed_strips,
                allow_main: policy.allow_main,
                allow_main_faders: policy.allow_main_faders,
                allow_rename: policy.allow_rename,
                allow_recall: policy.allow_recall,
                allow_files: policy.allow_files,
                allow_select: policy.allow_shared_change().is_ok(),
                max_fader: policy.max_fader.unwrap_or(0.0),
                own_mixes: policy.own_mixes.iter().copied().collect(),
                destinations: policy
                    .allowed_strips
                    .as_ref()
                    .map(|_| policy.destinations.iter().cloned().collect()),
                own_destinations: policy.own_destinations.iter().cloned().collect(),
                hidden_strips: entry.hidden_strips(),
            }),
        );
        self.notify.notify_one();
    }

    /// Read under the same client lock used to replace the policy. A
    /// disconnected client has no review authority, even at revision zero.
    pub(super) fn client_policy_revision(&self, id: &str) -> Option<u64> {
        let clients = self.clients.read().unwrap();
        clients.get(id)?;
        self.policy_revisions.read().unwrap().get(id).copied()
    }

    /// Replace a connected client's access policy (default: admin).
    ///
    /// Adapters use this to host restricted roles (e.g. musician) on one
    /// shared session; denied writes surface as unicast `error` events.
    /// Returns false when the client is unknown.
    pub fn set_client_policy(&self, id: &str, policy: Policy) -> bool {
        if let Some(client) = self.clients.write().unwrap().get_mut(id) {
            client.grant = None;
        }
        if self.apply_sight(id, None) {
            self.show_again(id);
        }
        self.replace_client_policy(id, policy)
    }

    pub(super) fn replace_client_policy(&self, id: &str, policy: Policy) -> bool {
        let may_signal = policy.allow_master().is_ok();
        let released = {
            let mut clients = self.clients.write().unwrap();
            let Some(entry) = clients.get_mut(id) else {
                return false;
            };
            self.mix_drafts.revoke(id);
            self.live_edits.interrupt_client(id, false);
            self.feedback_eq.lock().unwrap().revoke(id, false);
            *self
                .policy_revisions
                .write()
                .unwrap()
                .entry(id.to_owned())
                .or_default() += 1;
            self.monitor_groups.lock().unwrap().revoke(id);
            entry.policy = self.with_level_limit(policy);
            self.queue_client_policy(id, entry);
            let mut locks = self.locks.write().unwrap();
            let before = locks.len();
            locks.retain(|&ch, lock| {
                if lock.holder != id
                    || entry
                        .policy
                        .allow_direct_edit(StripId(ch), || self.active_drv().topology())
                        .is_ok()
                {
                    return true;
                }
                self.feedback_eq.lock().unwrap().ownership_changed(ch);
                false
            });
            before != locks.len()
        };
        if !may_signal {
            self.revoke_signals(id);
        }
        if released {
            self.broadcast(self.locks_message_inner());
        } else {
            self.publish_limited_locks();
        }
        true
    }
}
