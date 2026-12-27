//! Desk-evidenced parameter cache ingestion and event reconciliation.

use super::*;

/// When a slot got another effect. Reading the same effect again is no change.
const FX_TYPE_CHANGED: &str = "_fx_type_changed";

/// The type or a value of an effect, sent as part of the whole rack.
fn is_fx_id(param: &str) -> bool {
    param == "_fx_type" || param.starts_with("_fx_par")
}

impl Engine {
    /// Retire all shared observations after an unscoped native control write.
    /// The provider may have changed any strip or FX model; no cached value
    /// remains proof until a subsequent read or desk push re-establishes it.
    /// This is a timestamp barrier, not a connection-generation change.
    pub(super) fn invalidate_after_native_attempt(&self, driver: &str, generation: u64) {
        let mut sync = self.sync_state.lock().unwrap();
        if self.connection_gen.load(Ordering::Acquire) != generation
            || self.active_driver() != driver
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return;
        }
        sync.epoch = Instant::now();
        sync.revision += 1;
        sync.typed.clear();
        // Clients drop their controls on this event and need all of them again.
        sync.destination_extras = None;
        let mut cache = self.param_cache.write().unwrap();
        let invalidated: Vec<(u16, Vec<String>)> = cache
            .iter()
            .filter_map(|(ch, values)| {
                let fields: Vec<String> = values.keys().cloned().collect();
                (!fields.is_empty()).then_some((*ch, fields))
            })
            .collect();
        cache.clear();
        drop(cache);
        let mut fx = self.fx_cache.write().unwrap();
        for row in fx.iter_mut() {
            row.fx_type = "-".to_string();
            row.params.clear();
        }
        drop(fx);
        self.broadcast(Event::NativeControlsInvalidated { epoch: generation });
        for (ch, fields) in invalidated {
            self.broadcast(Event::ParamInvalidated { ch, fields });
        }
        self.broadcast(self.fx_message_cached());
        self.repair_dirty.store(true, Ordering::Release);
        self.routing_dirty.store(true, Ordering::Release);
        self.fx_tick.store(0, Ordering::Release);
        self.fx_refill_requested.store(true, Ordering::Release);
        // Last, so whoever sees it also sees that the reads are still to come.
        self.reread.store(generation, Ordering::Release);
    }

    /// Tell the clients once everything was read again. They show the values of
    /// before until then.
    pub(super) fn finish_reread(&self, driver: &str) {
        if self.reread.load(Ordering::Acquire) == 0 {
            return;
        }
        let _sync = self.sync_state.lock().unwrap();
        let effects_wait = self.active_drv().fx_flavor() == FxFlavor::Numbered
            && (self.fx_refill_requested.load(Ordering::Acquire)
                || self.fx_refilling.load(Ordering::Acquire));
        if effects_wait
            || self.repair_dirty.load(Ordering::Acquire)
            || self.focus_queue.read().unwrap().iter().any(|(d, ..)| d == driver)
        {
            return;
        }
        let epoch = self.reread.swap(0, Ordering::AcqRel);
        if epoch == self.connection_gen.load(Ordering::Acquire) {
            self.broadcast(Event::NativeControlsRead { epoch });
        }
    }

    fn invalidate_preamp(&self, ch: u16, received: Instant, source: bool, keep_source: bool) {
        let candidates = self.active_drv().preamp_invalidation_fields(source);
        let mut fields = Vec::new();
        {
            let mut sync = self.sync_state.lock().unwrap();
            if received < sync.epoch {
                return;
            }
            let mut cache = self.param_cache.write().unwrap();
            for &field in candidates {
                if keep_source && field == "source" {
                    continue;
                }
                let field = field.to_string();
                let key = (ch, field.clone());
                if sync
                    .received
                    .get(&key)
                    .is_some_and(|(at, _)| *at > received)
                {
                    continue;
                }
                sync.revision += 1;
                let revision = sync.revision;
                // Advance the barrier even if there was no cached value: a
                // pre-invalidation query must not repopulate stale preamp data.
                sync.received.insert(key, (received, revision));
                if let Some(values) = cache.get_mut(&ch) {
                    values.remove(&field);
                }
                fields.push(field);
            }
        }
        if fields.is_empty() {
            return;
        }
        let driver = self.active_driver();
        {
            let mut failures = self.read_failures.write().unwrap();
            for field in &fields {
                failures.remove(&(driver.clone(), ch, field.clone()));
            }
        }
        {
            let mut queue = self.focus_queue.write().unwrap();
            // Promote an outstanding initial-fill read instead of leaving
            // this channel's new source behind an entire catalogue sweep.
            queue.retain(|(d, s, p, _)| d != &driver || *s != ch || !fields.contains(p));
            for field in fields.iter().rev() {
                queue.push_front((driver.clone(), ch, field.clone(), String::new()));
            }
        }
        self.broadcast(Event::ParamInvalidated { ch, fields });
    }
    // ================= R2: desk-broadcast ingest =================

    /// Apply one desk-originated update (broadcast ingest): same
    /// compare-and-broadcast as a poll read, minus the I/O.
    pub(super) fn apply_inbound(&self, ch: u16, param: &str, pv: &ParamValue) {
        self.apply_received(ch, param, pv, Instant::now(), None);
    }

    pub(super) fn apply_received(
        &self,
        ch: u16,
        param: &str,
        pv: &ParamValue,
        received: Instant,
        query_started: Option<Instant>,
    ) {
        self.apply_received_inner(ch, param, pv, received, query_started, &mut |ch, param| {
            if is_fx_id(param) {
                return self.broadcast(self.fx_message_cached());
            }
            // Desk-evidenced by construction (poll read or desk push
            // `apply_received` is never called with a write fallback): every
            // emitted key is explicitly marked `verified` (see `authority`).
            // Absent/unknown is NEVER verified, the field is optional only
            // for backward compatibility with old frames.
            let authority = [(param.to_string(), "verified".to_string())];
            self.broadcast(Event::Params {
                ch,
                values: [(param.to_string(), param_value_json(pv))].into(),
                key: self.active_strip_key(ch),
                authority: Some(authority.into()),
            });
        });
    }

    /// Apply desk updates in order, then publish the changed values of each
    /// strip as one event.
    pub(super) fn apply_inbound_batch(
        &self,
        driver: &str,
        updates: Vec<openfader_core::ParamUpdate>,
    ) {
        let generation = self.connection_gen.load(Ordering::Acquire);
        let mut changed = BTreeMap::<u16, HashSet<String>>::new();
        let mut fx_changed = false;
        for update in updates {
            if self.active_driver() != driver || self.reads_suspended.load(Ordering::Acquire) {
                continue;
            }
            if self.earlier_step(update.strip.0, &update.param, &update.value) {
                continue;
            }
            self.apply_received_inner(
                update.strip.0,
                &update.param,
                &update.value,
                update.received_at,
                None,
                &mut |strip, param| {
                    if is_fx_id(param) {
                        fx_changed = true;
                    } else {
                        changed.entry(strip).or_default().insert(param.to_string());
                    }
                },
            );
        }
        if fx_changed {
            self.broadcast(self.fx_message_cached());
        }
        if !changed.is_empty() {
            self.publish_params(generation, &changed);
        }
    }

    /// Apply effect values `(slot, id, value)` that were read at the same time,
    /// and show them in one message.
    pub(super) fn apply_fx_received(&self, values: Vec<(u8, String, f32)>, started: Instant) {
        let received = Instant::now();
        let mut changed = false;
        for (slot, id, value) in values {
            self.apply_received_inner(
                slot.into(),
                &id,
                &ParamValue::Float(value),
                received,
                Some(started),
                &mut |_, _| changed = true,
            );
        }
        if changed {
            self.broadcast(self.fx_message_cached());
        }
    }

    /// Initial-fill batches defer only generic parameter delivery. Cache
    /// authority, invalidations and typed/group events retain the normal path.
    pub(super) fn apply_initial_received(
        &self,
        ch: u16,
        param: &str,
        pv: &ParamValue,
        received: Instant,
        query_started: Instant,
    ) {
        self.apply_received_inner(ch, param, pv, received, Some(query_started), &mut |_, _| {});
    }

    pub(super) fn apply_received_inner(
        &self,
        ch: u16,
        param: &str,
        pv: &ParamValue,
        received: Instant,
        query_started: Option<Instant>,
        publish: &mut dyn FnMut(u16, &str),
    ) {
        if param.starts_with("_node/") {
            return;
        }
        if param == "_fx_dirty" {
            self.fx_tick.store(0, Ordering::Release);
            return;
        }
        if param == "_fx_editor" {
            // This provider publishes the values and the edit revisions as
            // one observation, including invalidation without a value change.
            if self.active_drv().guarded_fx_parameters() {
                self.broadcast(self.fx_message_cached());
            }
            return;
        }
        if param == "_routing_dirty" {
            self.routing_dirty.store(true, Ordering::Release);
            return;
        }
        if param == "_preamp_dirty" || param == "_preamp_routes_dirty" {
            let count = self.active_drv().preamp_invalidation_count();
            if count == 0 {
                return;
            }
            if ch == u16::MAX {
                let visible = self.visible.read().unwrap().clone();
                let mut strips = (0..count.min(u16::MAX as usize) as u16).collect::<Vec<_>>();
                strips.sort_by_key(|s| visible.iter().position(|v| v == s).unwrap_or(usize::MAX));
                for strip in strips.into_iter().rev() {
                    self.invalidate_preamp(strip, received, param == "_preamp_routes_dirty", false);
                }
            } else if usize::from(ch) < count {
                self.invalidate_preamp(ch, received, param == "_preamp_routes_dirty", false);
            }
            return;
        }
        if param == "_sync_dirty" {
            if let ParamValue::Text(suffix) = pv {
                let container = suffix
                    .rsplit_once('/')
                    .map(|(parent, _)| parent)
                    .unwrap_or(suffix);
                let container = if [
                    "config", "preamp", "gate", "dyn", "eq", "mix", "grp", "insert", "automix",
                ]
                .contains(&suffix.as_str())
                    || suffix.ends_with("/filter")
                    || suffix
                        .rsplit('/')
                        .next()
                        .is_some_and(|n| n.parse::<u8>().is_ok())
                {
                    suffix.as_str()
                } else {
                    container
                };
                let id = format!("_node/{container}");
                let driver = self.active_driver();
                let mut queue = self.focus_queue.write().unwrap();
                if !queue
                    .iter()
                    .any(|(d, s, p, _)| d == &driver && *s == ch && p == &id)
                {
                    queue.push_front((driver, ch, id, String::new()));
                }
                return;
            }
            if ch == u16::MAX {
                self.repair_dirty.store(true, Ordering::Release);
            } else {
                self.queue_strip_repair(ch);
            }
            return;
        }
        let mut sync = self.sync_state.lock().unwrap();
        if received < sync.epoch || query_started.is_some_and(|started| started < sync.epoch) {
            return;
        }
        let (ch, param) = sync.master_recovery.as_ref()
            .and_then(|masters| masters.canonical(ch, param))
            .unwrap_or((ch, param));
        let key = (ch, param.to_string());
        if let Some((last, _)) = sync.received.get(&key) {
            if *last > query_started.unwrap_or(received) {
                return;
            }
        }
        // The mixer reports its own changes in order. Only a read can be late.
        if query_started.is_some_and(|started| {
            sync.unconfirmed.get(&key).is_some_and(|written| *written > started)
        }) {
            return;
        }
        self.note_level_report(ch, param, pv, received, query_started);
        self.note_mute_report(ch, param, pv, received, query_started);
        let mut master = None;
        if let Some(masters) = &mut sync.master_recovery {
            match masters.observe(ch, param, pv, received, query_started) {
                Err(()) => return,
                Ok(Some((index, id))) => master = self.group_update_event(index, &id, pv),
                Ok(None) => {}
            }
        }
        sync.revision += 1;
        let revision = sync.revision;
        sync.received.insert(key, (received, revision));
        // Internal provider IDs bridge already-existing typed library events.
        if is_fx_id(param) {
            let ParamValue::Float(value) = pv else {
                return;
            };
            let slot = ch as u8;
            let mut cache = self.fx_cache.write().unwrap();
            let Some(row) = cache.iter_mut().find(|r| r.slot == slot) else {
                return;
            };
            let changed = if param == "_fx_type" {
                let name = self
                    .active_drv()
                    .fx_type_name_for_slot(slot, *value as u8)
                    .unwrap_or("-")
                    .to_string();
                if row.fx_type != name {
                    row.fx_type = name;
                    row.params.clear();
                    let changed = (ch, FX_TYPE_CHANGED.to_string());
                    sync.received.insert(changed, (received, revision));
                    self.fx_refill_requested.store(true, Ordering::Release);
                    true
                } else {
                    false
                }
            } else {
                let type_changed = sync
                    .received
                    .get(&(ch, FX_TYPE_CHANGED.to_string()))
                    .map(|(at, _)| *at);
                // It belongs to the effect that was there before.
                if type_changed.is_some_and(|at| at > received) {
                    return;
                }
                let name = param.trim_start_matches("_fx_").to_string();
                if row.params.get(&name) == Some(value) {
                    false
                } else {
                    row.params.insert(name, *value);
                    true
                }
            };
            drop(cache);
            if changed && !self.active_drv().guarded_fx_parameters() {
                publish(ch, param);
            }
            return;
        }
        let v = param_value_json(pv);
        // A stale query must not invalidate a newer route. Once admitted,
        // retain this source and invalidate only its dependent observations.
        let source_changed = param == "source"
            && self.active_drv().preamp_invalidation_count() > 0
            && self.param_cache.read().unwrap().get(&ch)
                .and_then(|values| values.get("source"))
                .is_some_and(|old| *old != v);
        let (changed, known) = {
            let mut cache = self.param_cache.write().unwrap();
            let known = cache.get(&ch).is_some_and(|values| values.contains_key(param));
            (cache_store(&mut cache, ch, param, v), known)
        };
        if changed && known && self.active_drv().change_parts() > 0 {
            sync.moved.insert((ch, param.to_string()), Instant::now());
        }
        if changed && self.active_drv().routing_param_ids().contains(&param) {
            self.routing_dirty.store(true, Ordering::Release);
        }
        let event = self.group_update_event(ch, param, pv);
        if let Some(event) = event {
            let known = sync
                .typed
                .insert(format!("{ch}/{param}"), event.clone())
                .is_some();
            if changed {
                if known || matches!(pv, ParamValue::Bool(true)) {
                    self.refresh_group_mutes(ch, param, false);
                }
                self.broadcast(event);
            }
            return;
        }
        if changed {
            publish(ch, param);
        }
        if source_changed {
            drop(sync);
            self.invalidate_preamp(ch, received, true, true);
            return;
        }
        // Main/bus library mirrors must follow exactly the same canonical cache.
        if matches!(param, "fader" | "mute") {
            let cache = self.param_cache.read().unwrap();
            let values = cache.get(&ch);
            let pair = values
                .and_then(|v| Some((v.get("fader")?.as_f64()? as f32, v.get("mute")?.as_bool()?)));
            // After an unconfirmed write the other value of the main is unknown.
            if changed && pair.is_none() && master.is_none()
                && self.master_strip(0, "_main_fader") == Some(ch)
            {
                let known = |id: &str| values.and_then(|v| v.get(id));
                self.broadcast(Event::Main {
                    fader: known("fader").and_then(|v| v.as_f64()).map(|v| v as f32),
                    muted: known("mute").and_then(|v| v.as_bool()),
                });
            }
            // A master may recover one field at a time. Replay the partial
            // reading, too, for an attach racing the recovery barrier.
            if let Some(event) = master {
                sync.typed.insert(format!("master/{ch}/{param}"), event.clone());
                if changed && pair.is_none() {
                    self.broadcast(event);
                }
            }
            if let Some((fader, muted)) = pair {
                let topo = self.driver_topology(&self.active_driver());
                if let Some(fam) = topo
                    .iter()
                    .find(|f| (f.first..f.first + f.count).contains(&(ch as usize)))
                {
                    let event = match fam.kind {
                        openfader_core::StripKind::Main if ch as usize == fam.first => {
                            Some(Event::Main {
                                fader: Some(fader),
                                muted: Some(muted),
                            })
                        }
                        openfader_core::StripKind::Bus => Some(Event::Bus {
                            bus: (ch as usize - fam.first) as u8,
                            fader,
                            muted,
                            key: self.active_strip_key(ch),
                        }),
                        _ => None,
                    };
                    if let Some(event) = event {
                        sync.typed.insert(format!("master/{ch}"), event.clone());
                        if changed {
                            self.broadcast(event);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn broadcast_reconciled(&self, event: Event, sync: &SyncState, started: Instant) {
        if let Some(event) = self.reconcile_event(event, sync, started) {
            self.broadcast(event);
        }
    }

    pub(super) fn reconcile_event(
        &self,
        mut event: Event,
        sync: &SyncState,
        started: Instant,
    ) -> Option<Event> {
        // Initial and command snapshots may have sampled a label before a
        // verified peer rename. Publish the current identity under the barrier.
        match event {
            Event::Link { .. } => return Some(self.link_message_cached()),
            Event::Devices { .. } => return Some(self.devices_message()),
            _ => {}
        }
        let cache = self.param_cache.read().unwrap();
        let fresh = |ch: u16, id: &str| {
            sync.received
                .get(&(ch, id.to_string()))
                .filter(|(at, _)| *at >= started)
                .and_then(|_| cache.get(&ch)?.get(id))
                .cloned()
        };
        self.reconcile_group_event(&mut event, &fresh);
        match &mut event {
            Event::State {
                strips, main_fader, ..
            } => {
                for row in strips {
                    if let Some(v) = fresh(row.ch, "fader").and_then(|v| v.as_f64()) {
                        row.fader = v as f32;
                    }
                    if let Some(v) = fresh(row.ch, "mute").and_then(|v| v.as_bool()) {
                        row.muted = v;
                    }
                    if let Some(Value::String(v)) = fresh(row.ch, "name") {
                        row.name = v;
                    }
                }
                if let Some(fam) = self
                    .driver_topology(&self.active_driver())
                    .iter()
                    .find(|f| f.kind == openfader_core::StripKind::Main)
                {
                    if let Some(v) = fresh(fam.first as u16, "fader").and_then(|v| v.as_f64()) {
                        *main_fader = Some(v as f32);
                    }
                }
            }
            Event::Param {
                ch,
                field,
                value,
                authority,
                ..
            } => {
                // A genuinely newer desk read (poll/push landing between
                // the echo and this reconcile) replaces the value, and the
                // provenance with it: the value is now desk-evidenced.
                if let Some(v) = fresh(*ch, field) {
                    *value = v;
                    *authority = Some("verified".to_string());
                }
            }
            Event::Solo { ch, soloed, .. } => {
                if let Some(v) = fresh(*ch, "solo").and_then(|v| v.as_bool()) {
                    *soloed = v;
                }
            }
            Event::Main { fader, muted } => {
                if let Some(fam) = self
                    .driver_topology(&self.active_driver())
                    .iter()
                    .find(|f| f.kind == openfader_core::StripKind::Main)
                {
                    if let Some(v) = fresh(fam.first as u16, "fader").and_then(|v| v.as_f64()) {
                        *fader = Some(v as f32);
                    }
                    if let Some(v) = fresh(fam.first as u16, "mute").and_then(|v| v.as_bool()) {
                        *muted = Some(v);
                    }
                }
            }
            Event::Bus {
                bus, fader, muted, ..
            } => {
                if let Some(fam) = self
                    .driver_topology(&self.active_driver())
                    .iter()
                    .find(|f| f.kind == openfader_core::StripKind::Bus)
                {
                    let ch = fam.first as u16 + *bus as u16;
                    if let Some(v) = fresh(ch, "fader").and_then(|v| v.as_f64()) {
                        *fader = v as f32;
                    }
                    if let Some(v) = fresh(ch, "mute").and_then(|v| v.as_bool()) {
                        *muted = v;
                    }
                }
            }
            Event::MuteGroupName { group, name } => {
                if let Some(Value::String(v)) = fresh(*group as u16, "_mute_group_name") {
                    *name = v;
                }
            }
            Event::MuteGroup { group, muted, .. } => {
                if let Some(v) = fresh(*group as u16, "_mute_group").and_then(|v| v.as_bool()) {
                    *muted = v;
                }
            }
            Event::MuteGroupAssign {
                ch, group, member, ..
            } => {
                if let Some(v) = fresh(*ch, &format!("_mg{}", *group + 1)).and_then(|v| v.as_bool())
                {
                    *member = v;
                }
            }
            Event::Fx { .. } => {
                drop(cache);
                return Some(self.fx_message_cached());
            }
            _ => {}
        }
        if sync.master_recovery.as_ref().is_some_and(|m| !m.filter(&mut event, started)) {
            return None;
        }
        Some(event)
    }
}

/// Compare-and-store one poll read; true when the value is new or
/// changed (i.e. a `params` frame is due).
pub(super) fn cache_store(
    cache: &mut HashMap<u16, HashMap<String, Value>>,
    ch: u16,
    id: &str,
    v: Value,
) -> bool {
    let entry = cache.entry(ch).or_default();
    match entry.get(id) {
        Some(old) if old == &v => false,
        _ => {
            entry.insert(id.to_string(), v);
            true
        }
    }
}

/// Post-write re-read/write agreement (see `refresh_param`): floats agree
/// within the desk's ~10-bit quantization step (2e-3 covers the measured
/// 1e-3 readback epsilon plus f32 noise), bools/text must match exactly.
/// A disagreeing re-read is the desk's stale pre-image, not a rejection.
pub(super) fn refresh_agrees(read: &Value, written: &Value) -> bool {
    match (read, written) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() <= 2e-3,
            _ => false,
        },
        _ => read == written,
    }
}
