//! Bus and main PEQ/GEQ/TEQ selector and 31 graphic-EQ bands.
//! Readback uses the existing OSC session and no page-owned ticker.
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

mod bank;
mod scope;
use bank::{Sample, Witness};
use scope::{Output, Scope};

const FIELDS: usize = fx::GEQ_BANDS.len() + 1;
const POWER: usize = FIELDS; // EQ bypass guards the mode, exposed separately as eq_on.
const TIMEOUT: Duration = Duration::from_millis(350);
#[derive(Clone, Default)]
struct Cell {
    value: Option<f32>,
    revision: u64,
    observed: Option<Instant>,
    pending: bool,
}
impl Cell {
    fn verified(&self) -> Option<f32> {
        self.value.filter(|_| {
            !self.pending
                && self
                    .observed
                    .is_some_and(|at| at.elapsed() <= Duration::from_secs(5))
        })
    }
}
#[derive(Clone)]
struct Block {
    cells: [Cell; FIELDS + 1],
    scope: Option<(Scope, u64)>,
}
impl Default for Block {
    fn default() -> Self {
        Self {
            cells: std::array::from_fn(|_| Cell::default()),
            scope: None,
        }
    }
}
#[derive(Default)]
pub(super) struct Cache {
    generation: u64,
    serial: u64,
    blocks: BTreeMap<Output, Block>,
}
type Shared = Arc<StdMutex<Cache>>;

struct Pending<'a> {
    driver: &'a XAirDriver,
    generation: u64,
    scope: Scope,
    index: usize,
    confirmed: bool,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut cache = self.driver.output_geq.lock().unwrap();
        if cache.generation != self.generation {
            return;
        }
        for output in self.scope.members() {
            if let Some(block) = cache.blocks.get_mut(&output) {
                let cell = &mut block.cells[self.index];
                if cell.pending {
                    cell.pending = false;
                    // The keepalive's independent parent read recovers
                    // failed or cancelled edits, including timeouts.
                    if !self.confirmed {
                        cell.value = None;
                        cell.observed = None;
                    }
                }
            }
        }
    }
}

pub(super) fn band_label(band: &str) -> String {
    match band.split_once('k') {
        Some((whole, "")) => format!("{whole} kHz"),
        Some((whole, part)) => format!("{whole}.{part} kHz"),
        None => format!("{band} Hz"),
    }
}

pub(super) fn addresses() -> impl Iterator<Item = String> {
    Output::all().flat_map(|out| {
        let root = out.root();
        [format!("{root}/eq"), format!("{root}/geq")]
    })
}
fn address(root: &str, index: usize) -> String {
    if index == 0 {
        format!("{root}/eq/mode")
    } else {
        format!("{root}/geq/{}", fx::GEQ_BANDS[index - 1])
    }
}
fn field_id(index: usize) -> String {
    if index == 0 {
        "eq_mode".into()
    } else {
        format!("geq{index:02}_gain")
    }
}

fn observe(shared: &Shared, generation: u64, at: Instant, msg: &OscMessage) {
    let Some((target, fields)) = bank::decode(msg) else {
        return;
    };
    let mut cache = shared.lock().unwrap();
    if cache.generation != generation {
        return;
    }
    for (index, value) in fields {
        let cell = &cache.blocks.entry(target).or_default().cells[index];
        if cell.observed.is_some_and(|previous| previous > at) {
            continue;
        }
        let changed = cell.value != value;
        if changed {
            cache.serial = cache.serial.wrapping_add(1);
        }
        let serial = cache.serial;
        let cell = &mut cache.blocks.get_mut(&target).unwrap().cells[index];
        if changed {
            cell.revision = serial;
            cell.value = value;
        }
        cell.observed = Some(at);
    }
}

async fn hydrate(
    session: Arc<OscSession>,
    active: Arc<std::sync::atomic::AtomicU64>,
    generation: u64,
) {
    for addr in addresses() {
        if active.load(Ordering::Acquire) != generation {
            return;
        }
        let _ = session.query_timeout(&addr, TIMEOUT).await;
    }
}
impl XAirDriver {
    pub(super) fn start_output_geq(&self, session: Arc<OscSession>, generation: u64) {
        if !self.known_model() {
            return;
        }
        let cache = self.output_geq.clone();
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
                            observe(&updates, generation, at, &msg);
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
                        tokio::spawn(async move { hydrate(session, active, generation).await });
                    }
                    Err(_) => break,
                }
            }
        });
        self.keep_task(task);
        self.refresh_output_geq(session, generation);
    }

    pub(super) fn refresh_output_geq(&self, session: Arc<OscSession>, generation: u64) {
        if !self.known_model() {
            return;
        }
        {
            let mut cache = self.output_geq.lock().unwrap();
            if cache.generation != generation {
                return;
            }
            cache.serial = cache.serial.wrapping_add(1);
            cache.blocks.clear();
        }
        let active = self.connection_generation.clone();
        let task = tokio::spawn(async move { hydrate(session, active, generation).await });
        self.keep_task(task);
    }

    pub(super) fn geq_controls(&self) -> Vec<DestinationControl> {
        self.geq_rows(None)
    }

    /// The rows of one output, or of all.
    fn geq_rows(&self, only: Option<&str>) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        if !self.connected.load(Ordering::Acquire) || !self.known_model() {
            return Vec::new();
        }
        let mut cache = self.output_geq.lock().unwrap();
        if cache.generation != generation {
            return Vec::new();
        }
        let mut controls = Vec::new();
        for out in Output::all() {
            let target = out.key();
            let scope = self.geq_scope(out);
            let previous = cache.blocks.entry(out).or_default().scope;
            if previous.map(|(s, _)| s) != scope {
                cache.serial = cache.serial.wrapping_add(1);
                let serial = cache.serial;
                cache.blocks.get_mut(&out).unwrap().scope = scope.map(|s| (s, serial));
            }
            if only.is_some_and(|only| only != target) {
                continue;
            }
            let label = out.label();
            let members = scope
                .map(|s| s.members().map(Output::key).collect::<Vec<_>>())
                .unwrap_or_else(|| vec![target.clone()]);
            let block = &cache.blocks[&out];
            let peer = scope.and_then(Scope::peer);
            let other = peer.and_then(|other| cache.blocks.get(&other));
            let mut scope_revision = block.scope.map_or(0, |(_, r)| r);
            let current_value = |i: usize| {
                let value = block.cells[i].verified()?;
                if scope.is_none() || (peer.is_some() && other?.cells[i].verified()? != value) {
                    return None;
                }
                Some(value)
            };
            // Include the peer and link-policy revisions in the *same*
            // descriptor the client sends back. A peer ABA invalidates a
            // stale block. A successful band edit advances only that band.
            let revision = |i: usize| {
                block.cells[i]
                    .revision
                    .max(other.map_or(0, |b| b.cells[i].revision))
            };
            scope_revision = scope_revision.max(revision(POWER));
            let power = current_value(POWER);
            for index in 0..FIELDS {
                let current =
                    power
                        .and_then(|_| current_value(index))
                        .map(|value| DestinationValue {
                            value,
                            verified: true,
                        });
                controls.push(DestinationControl {
                    active_when: None,
                    read_only: false,
                    revision: Some(revision(index).max(scope_revision)),
                    generation: Some(generation),
                    preset: true,
                    members: members.clone(),
                    target: target.clone(),
                    target_label: label.clone(),
                    target_name: None,
                    send_slot: None,
                    surface: "output_geq".into(),
                    description: "Changes processing for this mixer output.".into(),
                    id: field_id(index),
                    label: if index == 0 {
                        "EQ mode".into()
                    } else {
                        band_label(fx::GEQ_BANDS[index - 1])
                    },
                    tap_tempo: false,
                    switch: None,
                    gesture: None,
                    choices: if index == 0 {
                        ["Parametric", "Graphic", "Graphic (TruEQ)"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, label)| DestinationChoice {
                                value: i as f32,
                                label: label.into(),
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                    range: if index == 0 {
                        None
                    } else {
                        Some(DestinationRange {
                            min: -15.0,
                            max: 15.0,
                            unit: "dB".into(),
                            decimals: 1,
                            step: Some(0.5),
                        })
                    },
                    current,
                });
            }
        }
        controls
    }

    fn geq_block(&self, target: &str) -> Vec<DestinationControl> {
        self.geq_rows(Some(target))
    }

    pub(super) async fn read_output_geq_snapshot(
        &self,
        target: &str,
    ) -> anyhow::Result<Vec<DestinationControl>> {
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.output_geq_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let scope = self
            .geq_scope(Output::find(target)?)
            .ok_or_else(|| anyhow::anyhow!("Output EQ link unavailable"))?;
        self.check_geq_scope(generation, scope)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let witness = Witness::new(&session, scope);
        let values = Sample::read(&session, scope).await?.values()?;
        let last = Sample::read(&session, scope).await?;
        anyhow::ensure!(last.matches(&values), "Output EQ changed during capture");
        last.observed(&self.output_geq, generation).await?;
        self.check_geq_scope(generation, scope)?;
        let block = self.geq_block(target);
        anyhow::ensure!(matches(&block, &values), "Output EQ changed during capture");
        witness.check(&values, None)?;
        Ok(block)
    }

    pub(super) async fn set_geq_control(
        &self,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let output = Output::find(target)?;
        let index = (0..FIELDS)
            .find(|i| field_id(*i) == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown output EQ control"))?;
        let wire = if index == 0 {
            anyhow::ensure!(
                value.is_finite() && value.fract() == 0.0 && (0.0..=2.0).contains(&value),
                "Invalid EQ mode"
            );
            OscType::Int(value as i32)
        } else {
            anyhow::ensure!(
                value.is_finite()
                    && (-15.0..=15.0).contains(&value)
                    && (value * 2.0 - (value * 2.0).round()).abs() < 1e-4,
                "Graphic EQ gain must use 0.5 dB steps"
            );
            OscType::Float((value + 15.0) / 30.0)
        };

        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.output_geq_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let scope = self
            .geq_scope(output)
            .ok_or_else(|| anyhow::anyhow!("Output EQ link unavailable"))?;
        let authorized = || {
            self.check_geq_scope(generation, scope)?;
            anyhow::ensure!(check(), "Output EQ access changed");
            Ok::<_, anyhow::Error>(())
        };
        authorized()?;
        anyhow::ensure!(
            self.geq_block(target) == snapshot
                && snapshot.len() == FIELDS
                && snapshot[index]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Output EQ changed; reopen the control"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let witness = Witness::new(&session, scope);
        let before = Sample::read(&session, scope).await?.values()?;
        anyhow::ensure!(
            matches(snapshot, &before) && Sample::read(&session, scope).await?.matches(&before),
            "Output EQ changed before dispatch"
        );
        authorized()?;
        witness.check(&before, None)?;
        anyhow::ensure!(
            self.geq_block(target) == snapshot,
            "Output EQ changed; reopen the control"
        );
        if value == expected {
            return Ok(snapshot[index].clone());
        }

        let mut after = before;
        after[index] = value;
        let mut pending = Pending {
            driver: self,
            generation,
            scope,
            index,
            confirmed: false,
        };
        {
            let mut cache = self.output_geq.lock().unwrap();
            anyhow::ensure!(cache.generation == generation, "Output EQ session changed");
            for out in scope.members() {
                let block = cache
                    .blocks
                    .get_mut(&out)
                    .ok_or_else(|| anyhow::anyhow!("Output EQ unavailable"))?;
                anyhow::ensure!(
                    block
                        .cells
                        .iter()
                        .zip(before)
                        .all(|(cell, v)| cell.verified() == Some(v)),
                    "Output EQ changed"
                );
                block.cells[index].pending = true;
            }
        }
        let session_guard = self.session().await?;
        anyhow::ensure!(
            session_guard
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &session)),
            "Output EQ session changed"
        );
        session
            .send_checked(&address(&output.root(), index), vec![wire], &|| {
                authorized()?;
                witness.check(&before, None)
            })
            .await?;
        drop(session_guard);
        let confirmed = async {
            let first = Sample::read(&session, scope).await?;
            if !first.matches(&after) {
                // One member can echo the previous value. Never retry the write.
                tokio::time::sleep(Duration::from_millis(25)).await;
                anyhow::ensure!(
                    Sample::read(&session, scope).await?.matches(&after),
                    "Output EQ did not settle"
                );
            }
            let last = Sample::read(&session, scope).await?;
            anyhow::ensure!(last.matches(&after), "Output EQ peer readback changed");
            last.observed(&self.output_geq, generation).await?;
            authorized()?;
            witness.check(&before, Some(&after))?;
            pending.confirmed = true;
            drop(pending);
            let block = self.geq_block(target);
            anyhow::ensure!(
                matches(&block, &after)
                    && block
                        .iter()
                        .enumerate()
                        .all(|(i, c)| i == index || *c == snapshot[i]),
                "Output EQ changed during readback"
            );
            Ok::<_, anyhow::Error>(block[index].clone())
        }
        .await;
        confirmed
            .map_err(|e| anyhow::anyhow!("Output EQ sent but not confirmed. Check the mixer. {e}"))
    }
}

fn matches(block: &[DestinationControl], values: &bank::Values) -> bool {
    block.len() == FIELDS
        && block.iter().enumerate().all(|(i, c)| {
            c.current
                .as_ref()
                .is_some_and(|v| v.verified && v.value == values[i])
        })
}
