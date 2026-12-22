//! The rack's /fx/N/insert mode is independent of strip insert/on and
//! insert/sel. No strip selector value is derived from a rack slot.
use super::*;
mod load;
mod parameters;
mod preset;
mod replacement;
mod scene;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use std::{
    sync::{atomic::Ordering, Mutex as StdMutex},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_millis(350);
const FRESH: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Slot {
    parameters: parameters::Parameters,
    mode: Option<bool>,
    mode_at: Option<Instant>,
    effect: Option<u8>,
    effect_at: Option<Instant>,
    revision: u64,
    pending: bool,
}

impl Slot {
    // Both counters are monotonic within a session. Keep one revision for
    // the rack control and the send contexts that refer to this exact row.
    fn mode_revision(&self, owners: u64) -> u64 {
        self.revision.wrapping_add(owners)
    }

    fn invalidate(&mut self) {
        let floor = Some(Instant::now());
        self.parameters.reset();
        *self = Self {
            parameters: std::mem::take(&mut self.parameters),
            mode_at: floor,
            effect_at: floor,
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }

    fn fresh(&self) -> bool {
        self.mode.is_some()
            && self.effect.is_some()
            && self.mode_at.is_some_and(|at| at.elapsed() <= FRESH)
            && self.effect_at.is_some_and(|at| at.elapsed() <= FRESH)
    }
}

#[derive(Default)]
pub(super) struct Cache {
    pub generation: u64,
    slots: [Slot; fx::SLOT_MAX as usize],
    received: std::sync::Arc<tokio::sync::Notify>,
}

pub(super) fn parse_mode(args: &[OscType]) -> Option<bool> {
    match args {
        [OscType::Int(value @ 0..=1)] => Some(*value == 1),
        _ => None,
    }
}

pub(super) fn invalidate(cache: &StdMutex<Cache>, generation: u64) {
    let mut cache = cache.lock().unwrap();
    if cache.generation == generation {
        for slot in &mut cache.slots {
            slot.invalidate();
        }
        cache.received.notify_waiters();
    }
}

impl XAirDriver {
    /// The recovery fill rereads every bank. A queued second step must
    /// not inherit the previous review, even when the bank is unchanged.
    pub fn expire_fx_guards(&self) {
        if self.known_model() {
            let generation = self.connection_generation.load(Ordering::Acquire);
            invalidate(&self.fx_insert, generation);
            // Input and output insert approvals have an independent
            // revision. Re-read their selectors, bypasses and links using
            // the same read-only session that established control health.
            let (active, weak) = self.health_session.lock().unwrap().clone();
            if let Some(session) = weak.upgrade().filter(|_| generation == active) {
                self.refresh_output_misc(session, generation);
            }
        }
    }
}

/// Type and insert changes share a revision. A peer swapping algorithms
/// and then switching back still invalidates an open editor's guard.
pub(super) fn record(
    cache: &StdMutex<Cache>,
    msg: &OscMessage,
    at: Instant,
    generation: u64,
) -> bool {
    let Some(rest) = msg.addr.strip_prefix("/fx/") else {
        return false;
    };
    let (slot, leaf) = rest.split_once('/').unwrap_or((rest, ""));
    let Ok(slot @ fx::SLOT_MIN..=fx::SLOT_MAX) = slot.parse::<u8>() else {
        return false;
    };
    let mut cache = cache.lock().unwrap();
    if cache.generation != generation {
        return false;
    }
    let state = &mut cache.slots[usize::from(slot - 1)];
    if !matches!(leaf, "" | "type" | "insert") {
        return state
            .effect
            .is_some_and(|effect| state.parameters.observe(effect, leaf, &msg.args, at));
    }
    let mut changed = false;
    let mut initialized = false;
    if leaf != "type" && state.mode_at.is_none_or(|previous| at >= previous) {
        let mode = match (leaf, msg.args.as_slice()) {
            ("insert", args) => parse_mode(args),
            ("", [OscType::Int(_), arg]) => parse_mode(std::slice::from_ref(arg)),
            _ => None,
        };
        changed |= state.mode != mode;
        state.mode = mode;
        state.mode_at = Some(at);
    }
    if leaf != "insert" && state.effect_at.is_none_or(|previous| at >= previous) {
        let effect = fx::parse_fx_type(&msg.args).ok();
        let algorithm_changed = state.effect != effect;
        changed |= algorithm_changed;
        if algorithm_changed {
            state.parameters.reset();
        } else if let Some(effect) = effect {
            initialized = state.parameters.finish(effect);
        }
        state.effect = effect;
        state.effect_at = Some(at);
    }
    if changed {
        state.revision = state.revision.wrapping_add(1);
    }
    cache.received.notify_waiters();
    changed || initialized
}

/// An interrupted write must never leave the last known mode editable.
pub(super) struct Pending<'a> {
    cache: &'a StdMutex<Cache>,
    generation: u64,
    index: usize,
}

impl Pending<'_> {
    pub(super) async fn finish_raw(
        self,
        after: Instant,
        mode: bool,
        effect: u8,
    ) -> anyhow::Result<()> {
        await_slot(
            self.cache,
            self.generation,
            self.index,
            (after, mode),
            (after, effect),
            |state| {
                anyhow::ensure!(state.pending, "FX slot changed during readback");
                state.pending = false;
                Ok(())
            },
        )
        .await
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut cache = self.cache.lock().unwrap();
        if cache.generation == self.generation && cache.slots[self.index].pending {
            cache.slots[self.index].invalidate();
        }
    }
}

impl XAirDriver {
    pub(super) fn pending_raw_mode(
        &self,
        slot: u8,
        generation: u64,
    ) -> anyhow::Result<Pending<'_>> {
        let index = usize::from(fx::check_slot(slot)? - 1);
        let mut cache = self.fx_insert.lock().unwrap();
        anyhow::ensure!(
            cache.generation == generation && !cache.slots[index].pending,
            "FX slot changed before dispatch"
        );
        cache.slots[index].pending = true;
        Ok(Pending {
            cache: &self.fx_insert,
            generation,
            index,
        })
    }

    // Ordinary contributions are editable only while their destination is
    // positively in Send mode. Reuse the rack's ordered observation, including
    // its revision, without a network round trip on a fader gesture.
    pub(super) fn fx_send_revision(&self, slot: u8) -> anyhow::Result<u64> {
        Ok(self.fx_send_state(slot)?.0)
    }

    pub(super) fn fx_send_state(&self, slot: u8) -> anyhow::Result<(u64, u8)> {
        let index = usize::from(fx::check_slot(slot)? - 1);
        let generation = self.connection_generation.load(Ordering::Acquire);
        let (_, owners) = self.insert_assignment_revisions(generation)?;
        let cache = self.fx_insert.lock().unwrap();
        let state = &cache.slots[index];
        anyhow::ensure!(
            self.connected.load(Ordering::Acquire)
                && cache.generation == generation
                && generation == self.connection_generation.load(Ordering::Acquire)
                && !state.pending
                && state.fresh()
                && state.mode == Some(false),
            "FX {slot} Send mode unconfirmed"
        );
        let effect = state
            .effect
            .ok_or_else(|| anyhow::anyhow!("FX type unknown"))?;
        Ok((state.mode_revision(owners), effect))
    }

    /// Unlike ordinary sends, a confirmed cross send can always be lowered
    /// when one end is inserted. Pin both rows, without requiring Send mode.
    pub(super) fn cross_send_context(&self, source: u8, target: u8) -> anyhow::Result<String> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let (assignments, owners) = self.insert_assignment_revisions(generation)?;
        let cache = self.fx_insert.lock().unwrap();
        anyhow::ensure!(
            self.connected.load(Ordering::Acquire) && cache.generation == generation,
            "FX routing session changed"
        );
        let row = |slot| {
            let key = self
                .fx_slot_target(slot)
                .ok_or_else(|| anyhow::anyhow!("FX destination unavailable"))?;
            let state = &cache.slots[usize::from(slot - 1)];
            anyhow::ensure!(
                !state.pending && state.fresh(),
                "FX {slot} mode unconfirmed"
            );
            Ok::<_, anyhow::Error>((key, state.mode_revision(owners)))
        };
        let (from, left) = row(source)?;
        let (to, right) = row(target)?;
        Ok(serde_json::to_string(&(
            from,
            to,
            generation,
            left,
            right,
            assignments,
        ))?)
    }

    pub fn fx_slot_target(&self, slot: u8) -> Option<String> {
        (self.known_model() && fx::check_slot(slot).is_ok())
            .then(|| openfader_core::strip_key("fx", slot.into()))
    }

    pub(super) fn fx_insert_controls(&self) -> Vec<DestinationControl> {
        if !self.known_model() || !self.connected.load(Ordering::Acquire) {
            return Vec::new();
        }
        let generation = self.connection_generation.load(Ordering::Acquire);
        let Some((owners_revision, assignments)) = self.insert_owners(generation) else {
            return Vec::new();
        };
        let cache = self.fx_insert.lock().unwrap();
        if cache.generation != generation {
            return Vec::new();
        }
        // A mode change can activate any insert. Keep the conservative scope
        // independent from the display list of currently assigned strips.
        let owners: Vec<_> = XAIR_TOPOLOGY
            .iter()
            .filter(|f| {
                matches!(
                    f.kind,
                    openfader_core::StripKind::In
                        | openfader_core::StripKind::Bus
                        | openfader_core::StripKind::Main
                )
            })
            .flat_map(|f| f.first..f.first + f.count)
            .filter_map(|i| openfader_core::strip_key_for_index(&XAIR_TOPOLOGY, i))
            .collect();
        (fx::SLOT_MIN..=fx::SLOT_MAX)
            .filter_map(|slot| {
                let state = &cache.slots[usize::from(slot - 1)];
                let mut members = owners.clone();
                members.push(openfader_core::strip_key("fxret", slot.into()));
                Some(DestinationControl {
                    active_when: None,
                    read_only: false,
                    revision: Some(state.mode_revision(owners_revision)),
                    generation: Some(generation),
                    preset: false,
                    members,
                    target: self.fx_slot_target(slot)?,
                    target_label: format!("FX {slot}"),
                    target_name: state.effect.and_then(fx::fx_effect_name).map(str::to_owned),
                    send_slot: None,
                    surface: "fx".into(),
                    description: assignments
                        .as_ref()
                        .map(|rows| rows[usize::from(slot - 1)].clone())
                        .unwrap_or_else(|| "Insert assignments unavailable".into()),
                    id: "insert_mode".into(),
                    label: "Mode".into(),
                    tap_tempo: false,
                    switch: None,
                    gesture: None,
                    // Keep a verified mode readable by send controls while
                    // incomplete owner data prevents a rack transition.
                    choices: [false, true]
                        .into_iter()
                        .filter(|&mode| {
                            assignments.is_some() || state.mode.is_none_or(|m| m == mode)
                        })
                        .map(|mode| DestinationChoice {
                            value: f32::from(mode),
                            label: if mode { "Insert" } else { "Send" }.into(),
                        })
                        .collect(),
                    range: None,
                    current: state
                        .mode
                        .filter(|_| !state.pending && state.fresh())
                        .map(|mode| DestinationValue {
                            value: f32::from(mode),
                            verified: true,
                        }),
                })
            })
            .collect()
    }

    /// The slot controls after reading every slot again. The periodic refresh
    /// alone can be lost for longer than its evidence lasts.
    pub(super) async fn fresh_fx_insert_controls(
        &self,
        session: &OscSession,
    ) -> anyhow::Result<Vec<DestinationControl>> {
        let slots = fx::SLOT_MIN..=fx::SLOT_MAX;
        let paths = slots
            .flat_map(|slot| [fx::fx_type(slot), fx::fx_insert(slot)])
            .collect::<anyhow::Result<Vec<_>>>()?;
        session.query_all(&paths, TIMEOUT).await?;
        let received = self.fx_insert.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                if self.fx_insert.lock().unwrap().slots.iter().all(Slot::fresh) {
                    return self.fx_insert_controls();
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("FX mode unconfirmed"))
    }

    /// Use the algorithm query as a barrier before reading the mode. Wait for
    /// the ordered receive loop to process both replies so a direct query
    /// cannot jump past a peer's intervening change and its reversal.
    pub(super) async fn confirm_fx_slot(
        &self,
        session: &OscSession,
        slot: u8,
        row: &DestinationControl,
        mode: bool,
    ) -> anyhow::Result<Instant> {
        let (type_path, mode_path) = (fx::fx_type(slot)?, fx::fx_insert(slot)?);
        let ((effect_at, effect), (mode_at, reply)) = tokio::try_join!(
            session.query_received_timeout(&type_path, TIMEOUT),
            session.query_received_timeout(&mode_path, TIMEOUT)
        )?;
        let effect = fx::parse_fx_type(&effect.args)?;
        anyhow::ensure!(
            fx::fx_effect_name(effect) == row.target_name.as_deref(),
            "FX algorithm changed"
        );
        anyhow::ensure!(
            parse_mode(&reply.args) == Some(mode),
            "FX insert mode did not match the requested state"
        );
        await_slot(
            &self.fx_insert,
            row.generation
                .ok_or_else(|| anyhow::anyhow!("FX session unavailable"))?,
            usize::from(slot - 1),
            (mode_at, mode),
            (effect_at, effect),
            |_| Ok(()),
        )
        .await?;
        Ok(mode_at)
    }

    pub(super) async fn set_fx_insert_checked(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let slot = (fx::SLOT_MIN..=fx::SLOT_MAX)
            .find(|&s| self.fx_slot_target(s).as_deref() == Some(target))
            .ok_or_else(|| anyhow::anyhow!("FX slot unavailable"))?;
        let index = usize::from(slot - 1);
        let [row] = snapshot else {
            anyhow::bail!("FX insert mode needs a complete slot guard");
        };
        anyhow::ensure!(
            control == "insert_mode"
                && row.choices.len() == 2
                && matches!(value, 0.0 | 1.0)
                && value != expected
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Invalid or unavailable FX insert mode"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.fx_slot_write.lock().await;
        let _assignments = self.output_misc_write.lock().await;
        let valid = || {
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        let current = || {
            self.fx_insert_controls()
                .into_iter()
                .find(|r| r.target == target)
        };
        anyhow::ensure!(
            valid() && current().as_ref() == Some(row),
            "FX slot or access changed. Reopen the control."
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let (owners_revision, owners) = self.insert_mode_owners(generation, &session)?;
        let owners_current = || {
            owners.check()?;
            anyhow::ensure!(
                self.insert_assignment_revisions(generation)?.1 == owners_revision,
                "Insert assignments changed. Reopen the control."
            );
            Ok::<_, anyhow::Error>(())
        };
        let mode = fx::fx_insert(slot)?;
        let observed = self
            .confirm_fx_slot(&session, slot, row, expected == 1.0)
            .await?;
        self.await_insert_owners(generation, owners_revision, observed)
            .await?;
        anyhow::ensure!(
            valid() && current().as_ref() == Some(row),
            "FX slot changed. Reopen the control."
        );
        owners_current()?;
        let effect = {
            let mut cache = self.fx_insert.lock().unwrap();
            let state = &cache.slots[index];
            anyhow::ensure!(
                cache.generation == generation
                    && Some(state.mode_revision(owners_revision)) == row.revision
                    && !state.pending
                    && state.fresh(),
                "FX insert mode changed"
            );
            let effect = state
                .effect
                .ok_or_else(|| anyhow::anyhow!("FX type unknown"))?;
            cache.slots[index].pending = true;
            effect
        };
        let _pending = Pending {
            cache: &self.fx_insert,
            generation,
            index,
        };
        let session_guard = self.session().await?;
        anyhow::ensure!(
            session_guard
                .as_ref()
                .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
            "FX slot session changed"
        );
        drop(session_guard);
        self.send_fx_route(
            &session,
            fx_routes::Change::ReviewedSlot {
                slot,
                effect,
                inserted: expected == 1.0,
                owners: &owners,
            },
            &mode,
            codec::bool_arg(value == 1.0),
            &|| {
                anyhow::ensure!(valid(), "FX slot session or access changed");
                owners_current()?;
                let cache = self.fx_insert.lock().unwrap();
                let state = &cache.slots[index];
                anyhow::ensure!(
                    cache.generation == generation
                        && Some(state.mode_revision(owners_revision)) == row.revision
                        && state.pending
                        && state.fresh(),
                    "FX slot changed before dispatch"
                );
                Ok(())
            },
        )
        .await?;
        async {
            owners.confirm(&session).await?;
            let observed = self
                .confirm_fx_slot(&session, slot, row, value == 1.0)
                .await?;
            self.await_insert_owners(generation, owners_revision, observed)
                .await?;
            owners_current()
        }
        .await
        .map_err(|e| anyhow::anyhow!("FX insert mode result uncertain. {e}"))?;
        anyhow::ensure!(valid(), "FX session changed. Result uncertain.");
        let mut cache = self.fx_insert.lock().unwrap();
        anyhow::ensure!(
            cache.generation == generation,
            "FX session changed. Result uncertain."
        );
        let state = &mut cache.slots[index];
        anyhow::ensure!(
            state.pending
                && state.fresh()
                && state.mode == Some(value == 1.0)
                && state.effect == Some(effect)
                && row.revision.map(|r| r.wrapping_add(1))
                    == Some(state.mode_revision(owners_revision)),
            "FX mode or algorithm changed during readback. Result uncertain."
        );
        state.pending = false;
        let mut receipt = row.clone();
        receipt.revision = Some(state.mode_revision(owners_revision));
        receipt.current = state.mode.map(|mode| DestinationValue {
            value: f32::from(mode),
            verified: true,
        });
        Ok(receipt)
    }
}

async fn await_slot(
    cache: &StdMutex<Cache>,
    generation: u64,
    index: usize,
    (mode_at, mode): (Instant, bool),
    (effect_at, effect): (Instant, u8),
    finish: impl FnOnce(&mut Slot) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let received = cache.lock().unwrap().received.clone();
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let next = received.notified();
            {
                let mut cache = cache.lock().unwrap();
                anyhow::ensure!(cache.generation == generation, "FX session changed");
                let state = &mut cache.slots[index];
                if state.mode_at.is_some_and(|at| at >= mode_at)
                    && state.effect_at.is_some_and(|at| at >= effect_at)
                {
                    anyhow::ensure!(
                        state.mode == Some(mode) && state.effect == Some(effect),
                        "FX slot changed during readback"
                    );
                    return finish(state);
                }
            }
            next.await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("FX observations are incomplete"))?
}
