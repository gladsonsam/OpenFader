//! Verified per-target cell blocks for XR18 output and setting controls:
//! push observation, hydration, descriptor rows and guarded single-cell
//! writes. Readback uses the existing OSC session and no page-owned ticker.
use super::*;
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationRange, DestinationValue,
};
use std::{
    collections::BTreeMap,
    sync::atomic::Ordering,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

pub(super) const TIMEOUT: Duration = Duration::from_millis(350);
#[derive(Clone, Default)]
pub(super) struct Cell {
    pub(super) value: Option<f32>,
    revision: u64,
    pub(super) observed: Option<Instant>,
    pub(super) pending: bool,
}
#[derive(Clone)]
pub(super) struct Block {
    pub(super) cells: Vec<Cell>,
}
#[derive(Default)]
pub(super) struct Cache {
    pub(super) generation: u64,
    serial: u64,
    pub(super) blocks: BTreeMap<String, Block>,
}
pub(super) type Shared = Arc<StdMutex<Cache>>;

/// One family of cell blocks: `(key, label, wire root)` targets, each with
/// `fields(root)` cells.
pub(super) struct BlockSpec {
    /// Cells allocated per block.
    pub(super) cells: usize,
    pub(super) targets: fn() -> Vec<(String, String, String)>,
    pub(super) fields: fn(&str) -> usize,
    pub(super) address: fn(&str, usize) -> String,
    pub(super) field_id: fn(usize) -> String,
    pub(super) decode: fn(&str, usize, &OscMessage) -> Option<f32>,
    /// Validated wire argument for a requested value.
    pub(super) encode: fn(&str, usize, f32) -> anyhow::Result<OscType>,
    /// Presentation of cell `index` for `(target, root)`.
    pub(super) row: fn(&str, &str, usize) -> Row,
    /// Subject of error messages.
    pub(super) noun: &'static str,
    /// Subject of unknown target/control errors.
    pub(super) unknown: &'static str,
    /// Writes share the bus dispatch lane and re-check access on send.
    pub(super) output: bool,
}

/// Per-cell presentation; identity, revision and value come from the cache.
pub(super) struct Row {
    pub(super) preset: bool,
    pub(super) members: Vec<String>,
    pub(super) surface: &'static str,
    pub(super) description: &'static str,
    pub(super) label: String,
    pub(super) choices: Vec<DestinationChoice>,
    pub(super) range: Option<DestinationRange>,
}

pub(super) fn choices(labels: &[&str]) -> Vec<DestinationChoice> {
    labels
        .iter()
        .enumerate()
        .map(|(i, label)| DestinationChoice {
            value: i as f32,
            label: (*label).into(),
        })
        .collect()
}

struct PendingGuard {
    cache: Shared,
    generation: u64,
    target: String,
    index: usize,
    session: Arc<OscSession>,
    active: Arc<std::sync::atomic::AtomicU64>,
    address: String,
}
impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut cache = self.cache.lock().unwrap();
        if cache.generation != self.generation {
            return;
        }
        if let Some(cell) = cache
            .blocks
            .get_mut(&self.target)
            .and_then(|b| b.cells.get_mut(self.index))
        {
            if cell.pending {
                cell.pending = false;
                cell.value = None;
                cell.observed = None;
                let session = self.session.clone();
                let active = self.active.clone();
                let generation = self.generation;
                let address = self.address.clone();
                tokio::spawn(async move {
                    if active.load(Ordering::Acquire) == generation {
                        let _ = session.query_timeout(&address, TIMEOUT).await;
                    }
                });
            }
        }
    }
}

pub(super) fn observe(
    spec: &BlockSpec,
    cache: &Shared,
    generation: u64,
    at: Instant,
    msg: &OscMessage,
) {
    let Some((target, root, index)) = (spec.targets)().into_iter().find_map(|(target, _, root)| {
        (0..(spec.fields)(&root))
            .find(|&i| (spec.address)(&root, i) == msg.addr)
            .map(|i| (target, root, i))
    }) else {
        return;
    };
    let value = (spec.decode)(&root, index, msg);
    let mut cache = cache.lock().unwrap();
    if cache.generation != generation {
        return;
    }
    let cell = &cache
        .blocks
        .entry(target.clone())
        .or_insert_with(|| Block {
            cells: vec![Cell::default(); spec.cells],
        })
        .cells[index];
    if cell.pending || cell.observed.is_some_and(|prior| prior > at) {
        return;
    }
    let changed = cell.value != value;
    if changed {
        cache.serial = cache.serial.wrapping_add(1);
    }
    let serial = cache.serial;
    let cell = &mut cache.blocks.get_mut(&target).unwrap().cells[index];
    if changed {
        cell.value = value;
        cell.revision = serial;
    }
    cell.observed = Some(at);
}
async fn hydrate(
    spec: &'static BlockSpec,
    session: Arc<OscSession>,
    active: Arc<std::sync::atomic::AtomicU64>,
    generation: u64,
) {
    for (_, _, root) in (spec.targets)() {
        for index in 0..(spec.fields)(&root) {
            if active.load(Ordering::Acquire) != generation {
                return;
            }
            let _ = session
                .query_timeout(&(spec.address)(&root, index), TIMEOUT)
                .await;
        }
    }
}

/// Descriptor rows for every target on `generation`.
pub(super) fn block_rows(
    spec: &BlockSpec,
    cache: &Cache,
    generation: u64,
) -> Vec<DestinationControl> {
    let mut controls = Vec::new();
    for (target, label, root) in (spec.targets)() {
        let block = cache.blocks.get(&target);
        for index in 0..(spec.fields)(&root) {
            let cell = block.map(|b| &b.cells[index]);
            let row = (spec.row)(&target, &root, index);
            controls.push(DestinationControl {
                active_when: None,
                read_only: false,
                revision: Some(cell.map_or(0, |c| c.revision)),
                generation: Some(generation),
                preset: row.preset,
                members: row.members,
                target: target.clone(),
                target_label: label.clone(),
                target_name: None,
                send_slot: None,
                surface: row.surface.into(),
                description: row.description.into(),
                id: (spec.field_id)(index),
                label: row.label,
                tap_tempo: false,
                gesture: None,
                choices: row.choices,
                range: row.range,
                current: cell
                    .filter(|c| !c.pending)
                    .and_then(|c| c.value)
                    .map(|value| DestinationValue {
                        value,
                        verified: true,
                    }),
            });
        }
    }
    controls
}

impl XAirDriver {
    pub(super) fn start_blocks(
        &self,
        spec: &'static BlockSpec,
        cache: &Shared,
        session: Arc<OscSession>,
        generation: u64,
    ) {
        *cache.lock().unwrap() = Cache {
            generation,
            serial: 0,
            blocks: BTreeMap::new(),
        };
        let mut rx = session.subscribe_received_updates();
        let active = self.connection_generation.clone();
        let since = self.receive_since.clone();
        let updates = cache.clone();
        let recovery_session = session.clone();
        let recovery_active = active.clone();
        let task = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok((at, msg)) => {
                        if active.load(Ordering::Acquire) != generation {
                            break;
                        }
                        if at >= *since.lock().unwrap() {
                            observe(spec, &updates, generation, at, &msg);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        {
                            let mut cache = updates.lock().unwrap();
                            if cache.generation != generation {
                                break;
                            }
                            cache.serial = cache.serial.wrapping_add(1);
                            cache.blocks.clear();
                        }
                        let session = recovery_session.clone();
                        let active = recovery_active.clone();
                        tokio::spawn(
                            async move { hydrate(spec, session, active, generation).await },
                        );
                    }
                    Err(_) => break,
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        self.refresh_blocks(spec, cache, session, generation);
    }

    pub(super) fn refresh_blocks(
        &self,
        spec: &'static BlockSpec,
        cache: &Shared,
        session: Arc<OscSession>,
        generation: u64,
    ) {
        {
            let mut cache = cache.lock().unwrap();
            if cache.generation != generation {
                return;
            }
            cache.serial = cache.serial.wrapping_add(1);
            cache.blocks.clear();
        }
        let active = self.connection_generation.clone();
        let task = tokio::spawn(async move { hydrate(spec, session, active, generation).await });
        self.tasks.lock().unwrap().push(task);
    }

    pub(super) fn block_controls(
        &self,
        spec: &BlockSpec,
        cache: &Shared,
    ) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        if !self.connected.load(Ordering::Acquire) {
            return Vec::new();
        }
        let cache = cache.lock().unwrap();
        if cache.generation != generation {
            return Vec::new();
        }
        block_rows(spec, &cache, generation)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn set_block_control(
        &self,
        spec: &BlockSpec,
        cache: &Shared,
        lane: &Mutex<()>,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let (noun, unknown) = (spec.noun, spec.unknown);
        let (_, _, root) = (spec.targets)()
            .into_iter()
            .find(|(key, _, _)| key == target)
            .ok_or_else(|| anyhow::anyhow!("Unknown {unknown} target"))?;
        let fields = (spec.fields)(&root);
        let index = (0..fields)
            .find(|i| (spec.field_id)(*i) == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown {unknown} control"))?;
        let wire = (spec.encode)(&root, index, value)?;
        let address = (spec.address)(&root, index);
        let _dispatch = if spec.output {
            Some(self.bus_dispatch.read().await)
        } else {
            None
        };
        let _lane = lane.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let block = || {
            self.block_controls(spec, cache)
                .into_iter()
                .filter(|c| c.target == target)
                .collect::<Vec<_>>()
        };
        anyhow::ensure!(
            check() && block() == snapshot,
            "{noun} changed; reopen the control"
        );
        let _selected = snapshot
            .get(index)
            .filter(|c| {
                c.id == id
                    && c.current
                        .as_ref()
                        .is_some_and(|v| v.verified && v.value == expected)
            })
            .ok_or_else(|| anyhow::anyhow!("{noun} value unavailable or changed"))?;
        anyhow::ensure!(
            snapshot.len() == fields
                && snapshot
                    .iter()
                    .all(|c| c.current.as_ref().is_some_and(|v| v.verified)),
            "Wait for complete output EQ readback"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        for (i, row) in snapshot.iter().enumerate() {
            anyhow::ensure!(
                check() && self.connection_generation.load(Ordering::Acquire) == generation,
                "{noun} session changed"
            );
            let reply = session
                .query_timeout(&(spec.address)(&root, i), TIMEOUT)
                .await?;
            anyhow::ensure!(
                (spec.decode)(&root, i, &reply) == row.current.as_ref().map(|v| v.value),
                "{noun} changed; reopen the control"
            );
        }
        anyhow::ensure!(
            check()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && block() == snapshot,
            "{noun} changed; reopen the control"
        );
        {
            let mut cache = cache.lock().unwrap();
            anyhow::ensure!(cache.generation == generation, "{noun} session changed");
            let current = cache
                .blocks
                .get(target)
                .ok_or_else(|| anyhow::anyhow!("{noun} unavailable"))?;
            anyhow::ensure!(
                current
                    .cells
                    .iter()
                    .zip(snapshot)
                    .all(|(cell, row)| !cell.pending
                        && Some(cell.revision) == row.revision
                        && cell.value == row.current.as_ref().map(|v| v.value)),
                "{noun} changed"
            );
            cache.serial = cache.serial.wrapping_add(1);
            let serial = cache.serial;
            let cell = &mut cache.blocks.get_mut(target).unwrap().cells[index];
            cell.pending = true;
            cell.value = None;
            cell.revision = serial;
        }
        let _pending = PendingGuard {
            cache: cache.clone(),
            generation,
            target: target.into(),
            index,
            session: session.clone(),
            active: self.connection_generation.clone(),
            address: address.clone(),
        };
        let session_guard = self.session().await?;
        anyhow::ensure!(
            check()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && session_guard
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &session)),
            "{noun} session changed"
        );
        let sent = if spec.output {
            session
                .send_checked(&address, vec![wire], &|| {
                    anyhow::ensure!(
                        check() && self.connection_generation.load(Ordering::Acquire) == generation,
                        "Output processor session changed"
                    );
                    Ok(())
                })
                .await
        } else {
            session.send(&address, vec![wire]).await
        };
        if let Err(error) = sent {
            anyhow::bail!("{noun} command delivery uncertain: {error}");
        }
        drop(session_guard);
        for _ in 0..8 {
            tokio::time::sleep(Duration::from_millis(40)).await;
            anyhow::ensure!(
                check() && self.connection_generation.load(Ordering::Acquire) == generation,
                "{noun} result uncertain: session changed"
            );
            if let Ok(reply) = session.query_timeout(&address, TIMEOUT).await {
                if (spec.decode)(&root, index, &reply) == Some(value) {
                    let mut cache = cache.lock().unwrap();
                    anyhow::ensure!(
                        cache.generation == generation,
                        "{noun} result uncertain: session changed"
                    );
                    let cell = &mut cache
                        .blocks
                        .get_mut(target)
                        .ok_or_else(|| anyhow::anyhow!("{noun} result uncertain"))?
                        .cells[index];
                    cell.value = Some(value);
                    cell.pending = false;
                    cell.observed = Some(Instant::now());
                    drop(cache);
                    let current = block();
                    anyhow::ensure!(
                        current.len() == fields
                            && current
                                .iter()
                                .enumerate()
                                .all(|(i, row)| i == index || *row == snapshot[i]),
                        "{noun} result uncertain: another setting changed"
                    );
                    return current
                        .into_iter()
                        .nth(index)
                        .ok_or_else(|| anyhow::anyhow!("{noun} result uncertain"));
                }
            }
        }
        anyhow::bail!("{noun} result uncertain: mixer readback did not match")
    }
}
