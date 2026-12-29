//! Fx operations.

use super::*;

/// Effects read at the same time, by drivers that read one as a whole.
const FX_SLOTS_AT_ONCE: usize = 2;

/// How often an effect that is read value by value is shown.
const FX_SHOW_EVERY: Duration = Duration::from_millis(150);

/// When the rack was last shown, and whether a newer value waits.
struct FxShown {
    at: Instant,
    waits: bool,
}

impl Engine {
    // ================= R2: FX =================

    /// `caps.fx` for the named driver: slot count + type tables (design
    /// racks carry the six design tables from `core::fx`; numbered
    /// desk-native racks carry their documented algorithms with labeled
    /// `parNN` params; rack-less drivers carry none, see README matrix).
    pub(super) fn fx_caps(&self, driver: &str) -> crate::protocol::FxCaps {
        let drv = self.drv(driver);
        let types = if drv.fx_flavor() == FxFlavor::Design {
            openfader_core::fx::FX_TYPES
                .iter()
                .map(|t| crate::protocol::FxTypeCaps {
                number: None,
                    tap_target: None,
                    switches: Vec::new(),
                    slots: Vec::new(),
                    id: t.id.to_string(),
                    label: t.label.to_string(),
                    params: t
                        .params
                        .iter()
                        .map(|p| crate::protocol::FxParamCaps {
                            bank: None,
                            position: None,
                            choices: Vec::new(),
                            id: p.id.to_string(),
                            label: p.label.to_string(),
                            native_label: None,
                            unit: p.unit.to_string(),
                            min: p.min,
                            max: p.max,
                            default: p.default,
                            scale: p.scale.to_string(),
                            whole: false,
                        })
                        .collect(),
                })
                .collect()
        } else if drv.fx_flavor() == FxFlavor::Numbered {
            drv.fx_type_caps()
        } else {
            Vec::new()
        };
        crate::protocol::FxCaps {
            slots: drv.fx_slot_count(),
            types,
            state_controls: drv.fx_flavor() == FxFlavor::Design,
            fixed_types: drv.fx_fixed_types(),
        }
    }

    /// Current `fx` event from the engine-side cache + return levels.
    pub(super) async fn fx_message(&self) -> Event {
        self.fx_message_cached()
    }

    pub(super) fn fx_message_cached(&self) -> Event {
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let drv = self.active_drv();
        let mut returns = drv.fx_return_meters();
        let suspended = self.reads_suspended.load(Ordering::Acquire);
        let slots = self
            .fx_cache
            .read()
            .unwrap()
            .iter()
            .map(|s| {
                let (ret_label, return_meter, level) = match returns.remove(&s.slot) {
                    Some(meter) => (meter.label, Some(meter.key), meter.level),
                    None => (String::new(), None, None),
                };
                let (fx_type, params, guard) = match drv.fx_edit_view(s.slot, epoch) {
                    Some(view) => (view.algorithm, view.params, Some(view.guard)),
                    None => (s.fx_type.clone(), s.params.clone(), None),
                };
                FxSlotState {
                    slot: s.slot,
                    guard,
                    fx_type,
                    on: s.on,
                    bypass: s.bypass,
                    ret_label,
                    return_meter,
                    control_target: drv.fx_control_target(s.slot),
                    level: level.filter(|v| !suspended && v.is_finite() && *v >= 0.0),
                    params,
                }
            })
            .collect();
        Event::Fx { slots }
    }

    /// Rebuild the FX cache from the active driver (Design: full rack;
    /// numbered: live types + used params; elsewhere: honest placeholder
    /// rows, type unknown, no params).
    pub(super) async fn refresh_fx_cache(&self) {
        if self.active_drv().fx_flavor() == FxFlavor::Numbered {
            let generation = self.connection_gen.load(Ordering::Acquire);
            let drv = self.active_drv();
            let count = drv.fx_slot_count();
            {
                let mut cache = self.fx_cache.write().unwrap();
                for row in placeholder_rows(count) {
                    if !cache.iter().any(|existing| existing.slot == row.slot) {
                        cache.push(row);
                    }
                }
            }
            if drv.reads_fx_together() {
                return self.refresh_fx_together(drv.as_ref(), generation).await;
            }
            let mut left: Vec<u8> = (1..=count as u8).collect();
            while let Some(slot) = self.next_fx(&mut left, |slot| *slot) {
                if !self.read_numbered_fx(drv.as_ref(), generation, slot).await {
                    return;
                }
            }
            return;
        }
        let started = Instant::now();
        let generation = self.connection_gen.load(Ordering::Acquire);
        let rows = self.read_fx_rows().await;
        let sync = self.sync_state.lock().unwrap();
        if generation == self.connection_gen.load(Ordering::Acquire) && started >= sync.epoch {
            *self.fx_cache.write().unwrap() = rows;
        }
    }

    /// The effect to read next: the open one, then the others in order.
    fn next_fx<T>(&self, left: &mut Vec<T>, slot: impl Fn(&T) -> u8) -> Option<T> {
        let open = self.open_fx.load(Ordering::Acquire);
        let at = left.iter().position(|one| slot(one) == open).unwrap_or(0);
        (at < left.len()).then(|| left.remove(at))
    }

    /// The open effect, when the mixer has it and its values come from there.
    pub(super) fn open_numbered_fx(&self, drv: &dyn DynDriver) -> Option<u8> {
        let slot = self.open_fx.load(Ordering::Acquire);
        (drv.fx_flavor() == FxFlavor::Numbered
            && (1..=drv.fx_slot_count()).contains(&usize::from(slot)))
        .then_some(slot)
    }

    /// Read one effect ahead of the rest. The later pass over the rack does
    /// not read its values again.
    pub(super) async fn read_open_fx(&self, drv: &dyn DynDriver, generation: u64, slot: u8) {
        if !drv.reads_fx_together() {
            self.read_numbered_fx(drv, generation, slot).await;
            return;
        }
        let started = Instant::now();
        let Some(effect) = drv.fx_type_index(slot).await else {
            return;
        };
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        let shown = vec![(slot, "_fx_type".to_string(), f32::from(effect))];
        self.apply_fx_received(shown, started);
        self.read_fx_together(drv, generation, slot, effect).await;
    }

    /// Read one effect value by value. False when the rest has to wait: the
    /// connection changed, or a write goes first.
    async fn read_numbered_fx(&self, drv: &dyn DynDriver, generation: u64, slot: u8) -> bool {
        let mut shown = FxShown {
            at: Instant::now(),
            waits: false,
        };
        let done = self.read_fx_values(drv, generation, slot, &mut shown).await;
        if shown.waits && self.connection_gen.load(Ordering::Acquire) == generation {
            self.broadcast(self.fx_message_cached());
        }
        done
    }

    /// Take one value of an effect that is being read. A message holds the
    /// whole rack, so the values of [`FX_SHOW_EVERY`] share one.
    fn take_fx_value(&self, slot: u8, id: &str, value: f32, started: Instant, shown: &mut FxShown) {
        self.apply_received_inner(
            slot.into(),
            id,
            &ParamValue::Float(value),
            Instant::now(),
            Some(started),
            &mut |_, _| shown.waits = true,
        );
        if shown.waits && shown.at.elapsed() >= FX_SHOW_EVERY {
            *shown = FxShown {
                at: Instant::now(),
                waits: false,
            };
            self.broadcast(self.fx_message_cached());
        }
    }

    async fn read_fx_values(
        &self,
        drv: &dyn DynDriver,
        generation: u64,
        slot: u8,
        shown: &mut FxShown,
    ) -> bool {
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return false;
        }
        if self.writes_in_flight.load(Ordering::Relaxed) == 0 && drv.repair_fx_slot(slot).await {
            return true;
        }
        let started = Instant::now();
        let Some(effect) = drv.fx_type_index(slot).await else {
            return true;
        };
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return false;
        }
        self.take_fx_value(slot, "_fx_type", f32::from(effect), started, shown);
        let param_count = drv.fx_type_param_count_for_slot(slot, effect).unwrap_or(0);
        for index in 0..param_count {
            if self
                .fx_cache
                .read()
                .unwrap()
                .iter()
                .find(|r| r.slot == slot)
                .is_some_and(|r| r.params.contains_key(&format!("par{:02}", index + 1)))
            {
                continue;
            }
            if self.writes_in_flight.load(Ordering::Relaxed) != 0 {
                self.fx_refill_requested.store(true, Ordering::Release);
                return false;
            }
            let started = Instant::now();
            let result = drv
                .get_fx_param_with_type(slot, index as u8, Some(effect))
                .await;
            if self.connection_gen.load(Ordering::Acquire) != generation {
                return false;
            }
            if !self
                .fx_cache
                .read()
                .unwrap()
                .iter()
                .find(|r| r.slot == slot)
                .is_some_and(|r| drv.fx_type_index_for_slot(slot, &r.fx_type) == Some(effect))
            {
                break;
            }
            if let Ok(value) = result {
                self.take_fx_value(
                    slot,
                    &format!("_fx_par{:02}", index + 1),
                    value,
                    started,
                    shown,
                );
            }
        }
        true
    }

    /// First the types of the whole rack, then the values of each effect. The
    /// FX poll reads what gets lost.
    async fn refresh_fx_together(&self, drv: &dyn DynDriver, generation: u64) {
        use futures::StreamExt;
        if self.writes_in_flight.load(Ordering::Relaxed) != 0 {
            self.fx_refill_requested.store(true, Ordering::Release);
            return;
        }
        let slots = 1..=drv.fx_slot_count() as u8;
        let started = Instant::now();
        let mut types = Vec::new();
        for slot in slots.clone() {
            types.push(drv.fx_type_index(slot));
        }
        let types = futures::future::join_all(types).await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        let mut left: Vec<(u8, u8)> = slots
            .zip(types)
            .filter_map(|(slot, effect)| Some((slot, effect?)))
            .collect();
        let shown = left
            .iter()
            .map(|(slot, effect)| (*slot, "_fx_type".to_string(), f32::from(*effect)))
            .collect();
        self.apply_fx_received(shown, started);
        // Chosen when there is room for it, so an effect that opens meanwhile
        // is next.
        let reads = std::iter::from_fn(|| {
            let (slot, effect) = self.next_fx(&mut left, |(slot, _)| *slot)?;
            Some(self.read_fx_together(drv, generation, slot, effect))
        });
        futures::stream::iter(reads)
            .buffer_unordered(FX_SLOTS_AT_ONCE)
            .collect::<Vec<()>>()
            .await;
    }

    async fn read_fx_together(&self, drv: &dyn DynDriver, generation: u64, slot: u8, effect: u8) {
        // Whether the slot still holds this effect, and all of its values.
        let row = || {
            let cache = self.fx_cache.read().unwrap();
            let row = cache.iter().find(|r| r.slot == slot)?;
            (drv.fx_type_index_for_slot(slot, &row.fx_type) == Some(effect)).then(|| {
                let count = drv.fx_type_param_count_for_slot(slot, effect).unwrap_or(0);
                (1..=count).all(|n| row.params.contains_key(&format!("par{n:02}")))
            })
        };
        if self.connection_gen.load(Ordering::Acquire) != generation || row() != Some(false) {
            return;
        }
        // A write goes first. The rest of the rack follows it.
        if self.writes_in_flight.load(Ordering::Relaxed) != 0 {
            self.fx_refill_requested.store(true, Ordering::Release);
            return;
        }
        self.read_whole_fx(drv, generation, slot, effect).await;
    }

    /// Read every value of an effect, unless the slot gets another one meanwhile.
    async fn read_whole_fx(&self, drv: &dyn DynDriver, generation: u64, slot: u8, effect: u8) {
        let started = Instant::now();
        let Ok(values) = drv.read_fx_slot(slot, effect).await else {
            return;
        };
        if self.connection_gen.load(Ordering::Acquire) != generation
            || !self.holds_effect(drv, slot, effect)
        {
            return;
        }
        let values = values
            .into_iter()
            .map(|(index, value)| (slot, format!("_fx_par{:02}", index + 1), value))
            .collect();
        self.apply_fx_received(values, started);
    }

    fn holds_effect(&self, drv: &dyn DynDriver, slot: u8, effect: u8) -> bool {
        let cache = self.fx_cache.read().unwrap();
        let row = cache.iter().find(|r| r.slot == slot);
        row.is_some_and(|r| drv.fx_type_index_for_slot(slot, &r.fx_type) == Some(effect))
    }

    /// Connect-time FX seed: in-memory Design rows, honest placeholders
    /// otherwise. No FX wire reads precede levels/mutes/names/EQ; the
    /// deferred fill and FX poller supply types and params afterwards.
    pub(super) async fn seed_fx_cache(&self) {
        let started = Instant::now();
        let generation = self.connection_gen.load(Ordering::Acquire);
        let rows = self.read_fx_seed_rows().await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        let sync = self.sync_state.lock().unwrap();
        let mut cache = self.fx_cache.write().unwrap();
        if self.active_drv().fx_flavor() != FxFlavor::Numbered {
            *cache = rows;
            return;
        }
        for row in rows {
            if let Some(existing) = cache.iter_mut().find(|r| r.slot == row.slot) {
                if !sync
                    .received
                    .get(&(row.slot as u16, "_fx_type".into()))
                    .is_some_and(|(at, _)| *at > started)
                {
                    *existing = row;
                }
            } else {
                cache.push(row);
            }
        }
    }

    /// Seed rows without I/O: Design racks read memory; other racks keep
    /// placeholders until the deferred fill reads their actual state.
    pub(super) async fn read_fx_seed_rows(&self) -> Vec<FxSlotRt> {
        let drv = self.active_drv();
        if drv.fx_flavor() == FxFlavor::Design {
            return design_rows(drv.as_ref());
        }
        placeholder_rows(drv.fx_slot_count())
    }

    /// Synchronous FX cache rebuild for construction (the default driver
    /// is always sim here).
    pub(super) fn refresh_fx_cache_sync(&self) {
        *self.fx_cache.write().unwrap() = design_rows(self.drv("sim").as_ref());
    }

    /// Read FX rows from the active driver (design racks fully mirrored;
    /// the desk-native numbered rack reads the live type + used params per
    /// slot over the verified type + `parNN` path
    /// best-effort, unreadable slots stay honest placeholders; rack-less
    /// drivers keep placeholders).
    pub(super) async fn read_fx_rows(&self) -> Vec<FxSlotRt> {
        let drv = self.active_drv();
        if drv.fx_flavor() == FxFlavor::Design {
            return design_rows(drv.as_ref());
        }
        if drv.fx_flavor() == FxFlavor::Numbered {
            let mut rows = Vec::new();
            for slot in 1..=drv.fx_slot_count() as u8 {
                rows.push(self.read_numbered_slot(slot).await);
            }
            return rows;
        }
        // Rack-less drivers are not polled (no verified state
        // path, writes are fire-and-forget there). Placeholder rows stay
        // placeholders: never inherit sim-seeded rows (or any unverified
        // state) as `prev`, the UI renders " " honestly.
        placeholder_rows(drv.fx_slot_count())
    }

    /// Best-effort live read of one numbered-rack FX slot: type first
    /// (unknown on error), then each used param of the loaded effect
    /// (`parNN` keys). On/off has no verified leaf and stays at the honest
    /// placeholder (`on: true`, `bypass: false`) so the UI keeps the toggle
    /// hidden. The type query runs once per slot: param reads reuse the
    /// known effect index (single-query path), so a slot costs 1+N queries.
    pub(super) async fn read_numbered_slot(&self, slot: u8) -> FxSlotRt {
        let drv = self.active_drv();
        let index = drv.fx_type_index(slot).await;
        let name = index
            .and_then(|i| drv.fx_type_name_for_slot(slot, i))
            .unwrap_or("-")
            .to_string();
        let mut params = BTreeMap::new();
        if let Some(type_idx) = index {
            let used = drv
                .fx_type_param_count_for_slot(slot, type_idx)
                .unwrap_or(0);
            for i in 0..used as u8 {
                if let Ok(v) = drv.get_fx_param_with_type(slot, i, Some(type_idx)).await {
                    params.insert(format!("par{:02}", i + 1), v);
                }
            }
        }
        FxSlotRt {
            slot,
            fx_type: name,
            on: true,
            bypass: false,
            params,
        }
    }

    /// One FX poll read (round-robin over the design rack, or one live
    /// numbered-rack slot param per tick; silent unless a value changed).
    /// Other rack-less racks are not polled (no verified state path
    /// writes are fire-and-forget there).
    pub(super) async fn fx_refresh_one(&self) {
        let drv = self.active_drv();
        if drv.fx_flavor() == FxFlavor::Numbered {
            self.fx_refresh_one_numbered().await;
            return;
        }
        if drv.fx_flavor() != FxFlavor::Design {
            return;
        }
        let slots = drv.fx_snapshot();
        if slots.is_empty() {
            return;
        }
        let i = self.fx_cursor.fetch_add(1, Ordering::Relaxed) as usize % slots.len();
        let slot = &slots[i];
        let changed = {
            let mut cache = self.fx_cache.write().unwrap();
            let Some(row) = cache.iter_mut().find(|r| r.slot == (i + 1) as u8) else {
                return;
            };
            let fresh = param_vec_to_map(&slot.fx_type, &slot.params);
            let diff = row.fx_type != slot.fx_type
                || row.on != slot.on
                || row.bypass != slot.bypass
                || row.params != fresh;
            if diff {
                row.fx_type = slot.fx_type.clone();
                row.on = slot.on;
                row.bypass = slot.bypass;
                row.params = fresh;
            }
            diff
        };
        if changed {
            self.broadcast(self.fx_message().await);
        }
    }

    /// One numbered-rack poll tick: a single live read (type when the cached
    /// row is still a placeholder, else one rotating param of the loaded
    /// effect). While an effect is open, every other tick is for that one, and
    /// reads all of its values where the driver can. Broadcasts only on change.
    pub(super) async fn fx_refresh_one_numbered(&self) {
        let count = self.active_drv().fx_slot_count();
        if count == 0 {
            return;
        }
        let generation = self.connection_gen.load(Ordering::Acquire);
        let n = self.fx_cursor.fetch_add(1, Ordering::Relaxed) as usize;
        let drv = self.active_drv();
        let open = self.open_numbered_fx(drv.as_ref());
        let (slot, round) = match open {
            Some(slot) if n % 2 == 1 => (slot, n / 2),
            Some(_) => ((n / 2 % count) as u8 + 1, n / 2 / count),
            None => ((n % count) as u8 + 1, n / count),
        };
        if drv.repair_fx_slot(slot).await || self.connection_gen.load(Ordering::Acquire) != generation
        {
            return;
        }
        let started = Instant::now();
        let Some(effect) = drv.fx_type_index(slot).await else {
            return;
        };
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        self.apply_received(
            slot as u16,
            "_fx_type",
            &ParamValue::Float(effect as f32),
            Instant::now(),
            Some(started),
        );
        let used = drv.fx_type_param_count_for_slot(slot, effect).unwrap_or(0);
        if used == 0 {
            return;
        }
        if open == Some(slot) && drv.reads_fx_together() {
            return self.read_whole_fx(drv.as_ref(), generation, slot, effect).await;
        }
        let index = {
            let cache = self.fx_cache.read().unwrap();
            let Some(row) = cache.iter().find(|r| r.slot == slot) else {
                return;
            };
            (0..used)
                .find(|i| !row.params.contains_key(&format!("par{:02}", i + 1)))
                .map(|i| i as u8)
                .unwrap_or((round % used) as u8)
        };
        let started = Instant::now();
        if let Ok(value) = drv.get_fx_param_with_type(slot, index, Some(effect)).await {
            if self.connection_gen.load(Ordering::Acquire) == generation {
                // A type push received during the query invalidates this decode.
                if self.holds_effect(drv.as_ref(), slot, effect) {
                    self.apply_received(
                        slot as u16,
                        &format!("_fx_par{:02}", index + 1),
                        &ParamValue::Float(value),
                        Instant::now(),
                        Some(started),
                    );
                }
            }
        }
    }

    pub(super) fn validate_scene_fx(fx: &[StoredFx], drv: &dyn DynDriver) -> anyhow::Result<()> {
        for row in fx {
            if let Some(insert) = &row.insert {
                if insert.provider == drv.name() {
                    anyhow::ensure!(
                        drv.fx_insert_supported(),
                        "FX insert unavailable on {}",
                        drv.name()
                    );
                    anyhow::ensure!(
                        (1..=drv.fx_slot_count()).contains(&usize::from(row.slot)),
                        "invalid FX insert slot {}",
                        row.slot
                    );
                }
            }
        }
        Ok(())
    }

    /// Keep the preflight decision pinned through the rack phase. Never
    /// fall back to a raw writer if a provider loses its guarded profile.
    pub(super) async fn recall_fx(
        &self,
        fx: &[StoredFx],
        drv: &dyn DynDriver,
        review: &crate::drivers::SceneInsertReview,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        if review.rack.is_empty() && !drv.guarded_scene_fx() {
            let mut slots = Vec::<Vec<crate::side_by_side::Step<'_>>>::new();
            for row in fx {
                let step: crate::side_by_side::Step<'_> = Box::pin(async move {
                    check()?;
                    drv.fx_apply_row(row.slot, &row.fx_type, row.on, row.bypass, &row.params)
                        .await?;
                    check()?;
                    let insert = row.insert.as_ref();
                    if let Some(insert) = insert.filter(|insert| insert.provider == drv.name()) {
                        drv.set_fx_insert(row.slot, insert.enabled).await?;
                        check()?;
                    }
                    Ok(())
                });
                slots.push(vec![step]);
            }
            return crate::side_by_side::side_by_side(slots, drv.scene_strips_at_once()).await;
        }
        for row in fx {
            check()?;
            let guard = review
                .rack
                .get(&row.slot)
                .ok_or_else(|| anyhow::anyhow!("FX scene review unavailable"))?;
            drv.apply_reviewed_scene_fx(row, guard, check)
                .await
                .map_err(|error| {
                    anyhow::anyhow!(
                        "FX {} recall stopped. Mixer may be partly changed. {error}",
                        row.slot
                    )
                })?;
            check()?;
        }
        Ok(())
    }
}

/// Design-rack rows mirrored from the driver's in-memory rack.
fn design_rows(drv: &dyn DynDriver) -> Vec<FxSlotRt> {
    drv.fx_snapshot()
        .iter()
        .enumerate()
        .map(|(i, s)| FxSlotRt {
            slot: (i + 1) as u8,
            fx_type: s.fx_type.clone(),
            on: s.on,
            bypass: s.bypass,
            params: param_vec_to_map(&s.fx_type, &s.params),
        })
        .collect()
}

/// Honest placeholder rows for slots whose state has not been read.
fn placeholder_rows(count: usize) -> Vec<FxSlotRt> {
    (1..=count as u8)
        .map(|slot| FxSlotRt {
            slot,
            fx_type: "-".to_string(),
            on: true,
            bypass: false,
            params: Default::default(),
        })
        .collect()
}

/// Map a sim slot's positional param vector onto design param ids.
pub(super) fn param_vec_to_map(fx_type: &str, values: &[f32]) -> BTreeMap<String, f32> {
    match openfader_core::fx::fx_type_meta(fx_type) {
        Some(meta) => meta
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    p.id.to_string(),
                    values.get(i).copied().unwrap_or(p.default),
                )
            })
            .collect(),
        None => values
            .iter()
            .enumerate()
            .map(|(i, v)| (format!("p{i}"), *v))
            .collect(),
    }
}
