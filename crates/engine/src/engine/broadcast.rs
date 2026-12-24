//! Broadcast operations.

use super::*;

impl Engine {
    /// Send an event to every connected client (skips closed mailboxes;
    /// the sweeper prunes them). Notifies [`tick_notify`](Engine::tick_notify)
    /// waiters (edge push tasks), one permit per call, coalesced by design.
    ///
    /// The event is serialized once and shared: one [`SharedEvent`] (one
    /// `serde_json` run, one backing allocation) is built here and an `Arc`
    /// clone is handed to each mailbox, so N clients pay one serialization
    /// instead of N. Per-client binary meter encoding still happens in the
    /// adapters (binary frames carry a per-connection sequence number).
    pub(super) fn broadcast(&self, event: Event) {
        if matches!(event, Event::Locks { .. }) {
            return self.publish_locks(None);
        }
        let repeats = matches!(&event, Event::State { repeats_params: true, .. });
        let clients = self.clients.read().unwrap();
        self.remember_frame(&event);
        let shared = SharedEvent::new(event);
        for entry in clients.values().filter(|e| !(repeats && e.strip_params)) {
            Self::push_to(entry, shared.clone());
        }
        drop(clients);
        self.notify.notify_one();
    }

    /// Send one batch to the clients that asked for batches and the
    /// per-channel `rows` to the others.
    pub(super) fn broadcast_batch(&self, batch: Event, rows: impl Iterator<Item = Event>) {
        let clients = self.clients.read().unwrap();
        let batch = SharedEvent::new(batch);
        for entry in clients.values().filter(|e| e.meter_batches) {
            Self::push_to(entry, batch.clone());
        }
        if clients.values().any(|e| !e.meter_batches) {
            for row in rows.map(SharedEvent::new) {
                for entry in clients.values().filter(|e| !e.meter_batches) {
                    Self::push_to(entry, row.clone());
                }
            }
        }
        drop(clients);
        self.notify.notify_one();
    }

    /// Send each client the form of the output meters it asked for. Neither
    /// is made when nobody wants it.
    pub(super) fn broadcast_outputs(
        &self,
        levels: impl FnOnce() -> Event,
        meters: impl FnOnce() -> Event,
    ) {
        let clients = self.clients.read().unwrap();
        for (wanted, event) in [
            (true, Box::new(levels) as Box<dyn FnOnce() -> Event>),
            (false, Box::new(meters)),
        ] {
            if !clients.values().any(|e| e.output_levels == wanted) {
                continue;
            }
            let shared = SharedEvent::new(event());
            for entry in clients.values().filter(|e| e.output_levels == wanted) {
                Self::push_to(entry, shared.clone());
            }
        }
        drop(clients);
        self.notify.notify_one();
    }

    /// Send the rows that `changed` to the clients that follow changes, and
    /// the `whole` view to the others. It is not made when nobody wants it.
    /// A client that is not told everything has fewer `controls`, so it gets
    /// its own rows with its own places, and nothing when none is for it.
    pub(super) fn broadcast_controls(
        &self,
        changed: Option<Event>,
        controls: &[openfader_core::destinations::DestinationControl],
        whole: impl Fn() -> Event,
    ) {
        let clients = self.clients.read().unwrap();
        let changed = changed.map(SharedEvent::new);
        let mut all = None;
        for entry in clients.values() {
            let mut own = changed.clone();
            if let (Some(changed), Some(hidden)) = (&changed, entry.sight()) {
                own = hidden
                    .own_changes(&changed.event, controls)
                    .map(SharedEvent::new);
                // What only others may see must not send this client its list again.
                if own.is_none() {
                    continue;
                }
            }
            let frame = own
                .filter(|_| entry.destination_changes)
                .unwrap_or_else(|| all.get_or_insert_with(|| SharedEvent::new(whole())).clone());
            Self::push_to(entry, frame);
        }
        drop(clients);
        self.notify.notify_one();
    }

    /// [`broadcast`] to everyone except one client (join roster updates).
    /// Notifies tick waiters like [`broadcast`](Engine::broadcast) does.
    /// Serialization is shared exactly like [`broadcast`].
    pub(super) fn broadcast_except(&self, event: Event, skip: &str) {
        let shared = SharedEvent::new(event);
        let clients = self.clients.read().unwrap();
        for (id, entry) in clients.iter() {
            if id != skip {
                Self::push_to(entry, shared.clone());
            }
        }
        drop(clients);
        self.notify.notify_one();
    }

    /// Unicast one event to a single client (direct replies, denials).
    /// Notifies tick waiters like [`broadcast`](Engine::broadcast) does.
    pub(super) fn unicast(&self, id: &str, event: Event) {
        if matches!(event, Event::Locks { .. }) {
            return self.publish_locks(Some(id));
        }
        if let Some(entry) = self.clients.read().unwrap().get(id) {
            Self::push_to(entry, SharedEvent::new(event));
        }
        self.notify.notify_one();
    }

    /// Deliver one frame to one mailbox (the single choke point behind
    /// [`broadcast`](Engine::broadcast), `broadcast_except` and `unicast`,
    /// plus the attach snapshot).
    ///
    /// Control frames (everything [`rt_slot_key`] rejects: state changes,
    /// params, roster, locks, errors, …) always queue reliably in order and
    /// are never dropped or coalesced. Meter-class frames queue directly on
    /// the fast path (no realtime backlog), but while a realtime frame is
    /// still queued they collapse into that mailbox's latest-only slots
    /// the newer frame supersedes the older same-key one, so a stalled
    /// client accumulates at most one queued realtime frame plus one slot
    /// set no matter how fast the ticker runs.
    pub(super) fn push_to(entry: &ClientEntry, frame: SharedEvent) {
        if let Some(key) = rt_slot_key(&frame) {
            let analyzer = matches!(key, RtSlot::Spectrum(_) | RtSlot::Audio(_));
            let shown = if analyzer {
                entry.spectrum
            } else {
                entry.meters
            };
            if entry.quiet || !shown {
                return;
            }
            let mut rt = entry.rt.lock().unwrap();
            if rt.inflight {
                rt.store(key, frame);
                return;
            }
            // Count before publishing: a receiver can consume immediately.
            entry.queued.fetch_add(1, Ordering::Relaxed);
            if entry.mailbox.send(frame).is_ok() {
                rt.inflight = true;
            } else {
                entry.queued.fetch_sub(1, Ordering::Relaxed);
            }
            return;
        }
        entry.queued.fetch_add(1, Ordering::Relaxed);
        if entry.mailbox.send(frame).is_err() {
            entry.queued.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Edge-adapter wakeup handle (P0): an edge-adapter `push_task` waits on
    /// this instead of a second 50 ms poll. Notified on every mailbox
    /// write (broadcasts, unicasts, attach snapshot); the 50 ms interval
    /// stays as a fallback ceiling. [`Notify`] stores one permit while no
    /// waiter is parked, so a broadcast between drain and wait still wakes
    /// the next wait (no lost wakeup, at most coalesced).
    pub fn tick_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    /// Allocate the next client id/label pair (`client-N` fallback).
    pub(super) fn alloc_client(&self, name: Option<&str>) -> (String, String) {
        let n = self.next_client.fetch_add(1, Ordering::Relaxed);
        let id = format!("client-{n}");
        let clean = name.map(str::trim).filter(|s| !s.is_empty());
        // The other devices show it.
        let label = clean
            .unwrap_or(&id)
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        (id, label)
    }

    /// Detach a client: roster update + auto-release of its strip locks +
    /// drop of its pending focus work (so a gone client's flood never
    /// starves the next focus). Idempotent; also runs on [`ClientHandle`]
    /// drop.
    pub(super) fn remove_client(&self, id: &str) {
        {
            let mut clients = self.clients.write().unwrap();
            let Some(entry) = clients.remove(id) else {
                return;
            };
            let revision = self.policy_revisions.write().unwrap().remove(id);
            self.recall_orders.leaves(id, entry.policy, revision);
            self.mix_drafts.revoke(id);
            self.live_edits.interrupt_client(id, true);
            self.shown.write().unwrap().remove(id);
        }
        self.revoke_signals(id);
        self.fx_preset_stops.revoke(id);
        self.processor_groups.revoke(id);
        self.local_groups.revoke(id);
        self.monitor_groups.lock().unwrap().revoke(id);
        self.gain_reviews.revoke(id);
        self.input_links.revoke(id);
        self.setup_actions.revoke(id);
        self.feedback_eq.lock().unwrap().revoke(id, true);
        self.prepared.revoke(id);
        self.save_prepared();
        // Drop can run after the runtime is gone; asynchronous cleanup is best effort.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let drv = self.active_drv();
            let owner = id.to_string();
            runtime.spawn(async move {
                let _ = drv.set_spectrum_target(&owner, None).await;
            });
        }
        self.focus_queue
            .write()
            .unwrap()
            .retain(|(_, _, _, owner)| owner != id);
        self.broadcast(self.clients_message());
        let released = {
            let mut locks = self.locks.write().unwrap();
            let before = locks.len();
            locks.retain(|&ch, l| {
                if l.holder == id {
                    self.feedback_eq.lock().unwrap().ownership_changed(ch);
                    return false;
                }
                true
            });
            locks.len() != before
        };
        if released {
            self.broadcast(self.locks_message_inner());
        }
    }

    /// A client that goes without a detach. What it turned on goes off at once
    /// where that is possible, or else with the watch.
    pub(super) fn drop_client(
        self: &Arc<Self>,
        id: &str,
        runtime: Option<&tokio::runtime::Handle>,
    ) {
        self.remove_client(id);
        if !self.signals_due() {
            return;
        }
        if let Some(runtime) = runtime
            .cloned()
            .or_else(|| tokio::runtime::Handle::try_current().ok())
        {
            let engine = Arc::clone(self);
            runtime.spawn(async move { engine.finish_due_signals().await });
        }
    }

    /// Drop entries whose mailbox is closed (receiver dropped without
    /// detach); the next roster broadcast carries the pruned count.
    pub(super) fn prune_closed(self: &Arc<Self>) {
        let dead: Vec<String> = self
            .clients
            .read()
            .unwrap()
            .iter()
            .filter(|(_, e)| e.mailbox.is_closed())
            .map(|(id, _)| id.clone())
            .collect();
        for id in dead {
            self.drop_client(&id, None);
        }
    }

    /// Record a mutation write for `writers` tracking (last 10 s).
    pub(super) fn note_write(&self, id: &str) {
        let now = Instant::now();
        if let Some(info) = self.clients.write().unwrap().get_mut(id) {
            info.last_write = Some(now);
        }
    }

    pub(super) fn policy_of(&self, id: &str) -> Policy {
        self.clients
            .read()
            .unwrap()
            .get(id)
            .map(|e| e.policy.clone())
            .or_else(|| self.recall_orders.kept(id).map(|(policy, _)| policy))
            // A detached writer must not regain privileges in a guarded callback.
            .unwrap_or_else(|| Policy::musician([]))
    }

    /// Current `clients` event (`count` + `writers` with a mutation in the
    /// last 10 s, sorted for deterministic snapshots).
    pub(super) fn clients_message(&self) -> Event {
        let clients = self.clients.read().unwrap();
        let now = Instant::now();
        let mut writers: Vec<String> = clients
            .iter()
            .filter(|(_, c)| {
                c.last_write
                    .is_some_and(|t| now.duration_since(t).as_secs() < 10)
            })
            .map(|(id, _)| id.clone())
            .collect();
        writers.sort();
        Event::Clients {
            count: clients.len(),
            writers,
        }
    }

    /// Drop expired holds. Returns true when anything was removed.
    pub(super) fn prune_expired_locks(&self) -> bool {
        let now = Instant::now();
        let mut locks = self.locks.write().unwrap();
        let before = locks.len();
        locks.retain(|&ch, l| {
            if now >= l.expires_at {
                self.feedback_eq.lock().unwrap().ownership_changed(ch);
                return false;
            }
            true
        });
        locks.len() != before
    }

    pub(super) fn lock_holder(&self, ch: u16) -> Option<String> {
        let locks = self.locks.read().unwrap();
        let entry = locks.get(&ch)?;
        if Instant::now() >= entry.expires_at {
            return None;
        }
        Some(entry.holder.clone())
    }

    /// Lock-rejection event when another client holds strip `ch`.
    pub(super) fn foreign_lock(&self, ch: u16, writer: &str) -> Option<Event> {
        self.lock_holder(ch)
            .filter(|holder| holder != writer)
            .map(|holder| Self::locked_error(ch, &holder))
    }

    /// Fail when another client holds strip `ch`.
    pub(super) fn ensure_unlocked(&self, ch: u16, writer: &str) -> anyhow::Result<()> {
        if let Some(holder) = self.lock_holder(ch) {
            anyhow::ensure!(holder == writer, "strip {ch} locked by {holder}");
        }
        Ok(())
    }

    /// A completed write: record client activity and extend its strip locks.
    pub(super) fn note_writer_activity(&self, writer: &str) {
        self.note_write(writer);
        self.touch_holder_locks(writer);
    }

    /// Refresh expiry on every non-expired hold owned by `writer`.
    pub(super) fn touch_holder_locks(&self, writer: &str) {
        let deadline = Instant::now() + self.lock_ttl;
        let now = Instant::now();
        let mut locks = self.locks.write().unwrap();
        for entry in locks.values_mut() {
            if entry.holder == writer && now < entry.expires_at {
                entry.expires_at = deadline;
            }
        }
    }

    /// Current `locks` event. Leave expired entries for the sweeper or
    /// command path to remove and broadcast; a snapshot must not consume an
    /// expiry silently before other clients are notified.
    pub(super) fn locks_message(&self) -> Event {
        self.locks_message_inner()
    }

    /// Build the `locks` event from the current table. Expired entries are
    /// skipped defensively even if pruning was skipped.
    pub(super) fn locks_message_inner(&self) -> Event {
        Self::live_locks(&self.locks.read().unwrap())
    }

    // Lock/unlock, detach, role changes, expiry and resync can all race.
    // Keep the read guard until enqueue, so a delayed event cannot put
    // an older owner back after a newer lock or release reached the UI.
    pub(super) fn publish_locks(&self, only: Option<&str>) {
        let clients = self.clients.read().unwrap();
        let locks = self.locks.read().unwrap();
        let shared = SharedEvent::new(Self::live_locks(&locks));
        let limited = Self::limited_locks(&locks, &clients);
        let limited =
            (!limited.is_empty()).then(|| SharedEvent::new(Event::LimitedLocks { chs: limited }));
        for (id, entry) in clients.iter() {
            if only.is_none_or(|target| target == id) {
                Self::push_to(entry, shared.clone());
                if let Some(limited) = limited.as_ref().filter(|_| entry.takes_locks()) {
                    Self::push_to(entry, limited.clone());
                }
            }
        }
        drop(locks);
        drop(clients);
        self.notify.notify_one();
    }

    /// The same locks after the access of a client changed.
    pub(super) fn publish_limited_locks(&self) {
        let clients = self.clients.read().unwrap();
        let locks = self.locks.read().unwrap();
        if locks.is_empty() {
            return;
        }
        let chs = Self::limited_locks(&locks, &clients);
        let shared = SharedEvent::new(Event::LimitedLocks { chs });
        for entry in clients.values().filter(|entry| entry.takes_locks()) {
            Self::push_to(entry, shared.clone());
        }
        drop(locks);
        drop(clients);
        self.notify.notify_one();
    }

    /// The list for a client that has just been attached, if there is one.
    pub(super) fn limited_locks_message(
        &self,
        entry: &ClientEntry,
        clients: &HashMap<String, ClientEntry>,
    ) -> Option<Event> {
        let chs = Self::limited_locks(&self.locks.read().unwrap(), clients);
        (entry.takes_locks() && !chs.is_empty()).then_some(Event::LimitedLocks { chs })
    }

    /// Strips whose lock belongs to a client without full access.
    fn limited_locks(
        locks: &HashMap<u16, StripLock>,
        clients: &HashMap<String, ClientEntry>,
    ) -> Vec<u16> {
        let now = Instant::now();
        let mut chs: Vec<u16> = locks
            .iter()
            .filter(|(_, lock)| now < lock.expires_at)
            .filter(|(_, lock)| clients.get(&lock.holder).is_none_or(|c| !c.takes_locks()))
            .map(|(ch, _)| *ch)
            .collect();
        chs.sort_unstable();
        chs
    }

    fn live_locks(locks: &HashMap<u16, StripLock>) -> Event {
        let now = Instant::now();
        let mut holds = std::collections::BTreeMap::new();
        let mut chs: Vec<u16> = locks.keys().copied().collect();
        chs.sort_unstable();
        for ch in chs {
            if let Some(entry) = locks.get(&ch) {
                if now < entry.expires_at {
                    holds.insert(ch.to_string(), entry.holder.clone());
                }
            }
        }
        Event::Locks { holds }
    }

    /// Denied-write error event (`locked_by` names the holder).
    pub(super) fn locked_error(ch: u16, holder: &str) -> Event {
        Event::Error {
            message: format!("strip {ch} locked by {holder}"),
            locked_by: Some(holder.to_string()),
            ch: Some(ch),
            request_id: None,
        }
    }
}
