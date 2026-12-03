//! Output DSP geometry inferred from the 2026-10-26 full raw baseline.
//!
//! Main native movement anchors and inferred family strides are documented in
//! the private output-processing notes. Readback provenance does not prove inferred mappings.
//! Input-like compressor and reversed four-band PEQ records recur in all 15
//! output strips. Main/Aux add 31 GEQ gains and HP/LP filters. Keep this map
//! separate from the hardware-proven input table. See the private output-processing notes.
use std::collections::BTreeMap;

use openfader_core::destinations::{
    DestinationChoice, DestinationCondition, DestinationControl, DestinationRange, DestinationValue,
};
use openfader_transport::mackie::MackieSession;

use crate::Dl32sDriver;
use std::sync::atomic::Ordering;

mod map;
mod readback;
use map::{specs, Bank, Spec};

#[derive(Debug, Default)]
struct Entry {
    current: Option<DestinationValue>,
    revision: u64,
}

#[derive(Debug, Default)]
pub(crate) struct OutputProcessingCache {
    parameters: BTreeMap<(Bank, u32), Entry>,
    modes: BTreeMap<u32, u32>,
    names: BTreeMap<u32, String>,
}

impl OutputProcessingCache {
    pub(crate) fn seed(&mut self, session: &MackieSession) {
        *self = Self::default();
        for spec in specs() {
            if let Some(address) = spec.mode {
                if let Some(raw) = session.cached_verified(address) {
                    self.modes.insert(address, raw);
                }
            }
            if let Some(slot) = spec.name_slot {
                if let Some(name) = session.name_slot_verified(slot) {
                    self.names.insert(slot, name);
                }
            }
            let current = spec
                .bank
                .verified(session, spec.address)
                .and_then(|raw| spec.decode(raw));
            self.parameters.insert(
                (spec.bank, spec.address),
                Entry {
                    current,
                    revision: 0,
                },
            );
        }
    }

    pub(crate) fn ingest(&mut self, value_type: u8, start: u32, raws: &[u32]) {
        let raw_at = |a: u32| {
            a.checked_sub(start)
                .and_then(|i| raws.get(i as usize))
                .copied()
        };
        let mut changed = std::collections::BTreeSet::new();
        for address in specs()
            .iter()
            .filter(|spec| spec.bank.value_type() == value_type)
            .filter_map(|spec| spec.mode)
        {
            if let Some(mode) = raw_at(address) {
                if self.modes.insert(address, mode) != Some(mode) {
                    changed.insert(address);
                }
            }
        }
        for spec in specs()
            .iter()
            .filter(|spec| spec.bank.value_type() == value_type)
        {
            let entry = self
                .parameters
                .entry((spec.bank, spec.address))
                .or_default();
            if spec.mode.is_some_and(|address| changed.contains(&address)) {
                entry.revision = entry.revision.wrapping_add(1);
                entry.current = None;
            }
            if let Some(raw) = raw_at(spec.address) {
                let current = spec.decode(raw);
                if entry.current != current {
                    entry.revision = entry.revision.wrapping_add(1);
                    entry.current = current;
                }
            }
        }
    }

    pub(crate) fn rename(&mut self, slot: u32, name: &str) {
        self.names.insert(slot, name.to_string());
    }

    fn ready(&self, spec: &Spec) -> bool {
        spec.mode
            .is_none_or(|address| self.modes.get(&address) == Some(&0))
    }

    pub(crate) fn controls(&self, generation: u64) -> Vec<DestinationControl> {
        specs()
            .iter()
            .map(|spec| DestinationControl {
                active_when: spec.dependency().map(|control| DestinationCondition {
                    control: control.into(),
                    values: vec![2.0],
                }),
                read_only: false,
                members: Vec::new(),
                generation: Some(generation),
                revision: self.parameters.get(&(spec.bank, spec.address)).map(|entry| entry.revision),
                preset: spec.bank != Bank::System && !spec.id.ends_with("_on"),
                target: spec.target.clone(),
                target_label: spec.target_label.clone(),
                target_name: spec
                    .name_slot
                    .and_then(|slot| self.names.get(&slot))
                    .filter(|name| !name.is_empty())
                    .cloned(),
                send_slot: None,
                surface: spec.surface.into(),
                id: spec.id.clone(),
                label: spec.label.clone(),
                gesture: None,
                tap_tempo: false,
                description: if spec.bank == Bank::System {
                    "Shared temperature compensation for alignment delays on all outputs. Changing this changes delay times while preserving speaker distances.".into()
                } else {
                    format!("Changes {} processing for everything feeding {}.",
                        spec.label.to_lowercase(), spec.target_label)
                },
                choices: spec
                    .choices
                    .iter()
                    .map(|(value, label)| DestinationChoice {
                        value: *value as f32,
                        label: (*label).into(),
                    })
                    .collect(),
                range: spec.choices.is_empty().then(|| DestinationRange {
                    min: spec.min,
                    max: spec.max,
                    unit: spec.unit.into(),
                    decimals: 2,
                    step: None,
                }),
                current: self
                    .ready(spec)
                    .then(|| {
                        self.parameters
                            .get(&(spec.bank, spec.address))
                            .and_then(|entry| entry.current.clone())
                    })
                    .flatten(),
            })
            .collect()
    }
}

impl Dl32sDriver {
    pub(crate) async fn write_output_processing(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<bool> {
        self.write_output_processing_guarded(target, control, value, expected, None)
            .await
    }

    pub(crate) async fn write_output_processing_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<bool> {
        let Some(spec) = specs()
            .iter()
            .find(|spec| spec.target == target && spec.id == control)
        else {
            return Ok(false);
        };
        anyhow::ensure!(
            spec.allows(value) && spec.allows(expected),
            "Output parameter outside documented range"
        );
        let generation = self.generation.load(Ordering::Acquire);
        let _output_write = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked above");
        anyhow::ensure!(session.is_alive(), "Output processing session unavailable");
        anyhow::ensure!(
            self.generation.load(Ordering::Acquire) == generation,
            "Output connection changed while waiting to write"
        );
        // Retain the dependency's exact revision across ACK and independent
        // readback, including Bell -> Shelf -> Bell peer/ABA transitions.
        let dependency = spec
            .dependency()
            .map(|id| {
                specs()
                    .iter()
                    .find(|row| row.target == target && row.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Output dependency unavailable"))
            })
            .transpose()?;
        let mut dependency_guard = None;
        let revision = {
            let mut native = self
                .native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?;
            anyhow::ensure!(
                native.generation == generation && native.view.connected,
                "Output connection changed"
            );
            if let Some(snapshot) = snapshot {
                let current = native.output_processing.controls(generation);
                let block: Vec<_> = current
                    .iter()
                    .filter(|row| row.target == target && row.surface == spec.surface)
                    .collect();
                anyhow::ensure!(
                    snapshot.len() == block.len()
                        && snapshot
                            .iter()
                            .all(|row| { row.revision.is_some() && block.contains(&row) }),
                    "Output processor changed; recall stopped before the next write"
                );
                anyhow::ensure!(
                    spec.bank != Bank::System && !spec.id.ends_with("_on"),
                    "Control cannot be recalled"
                );
            }
            let cache = &mut native.output_processing;
            if let Some(shape) = dependency {
                let rows = cache.controls(generation);
                let row = rows
                    .iter()
                    .find(|row| row.id == control && row.target == target)
                    .ok_or_else(|| anyhow::anyhow!("Output control unavailable"))?;
                anyhow::ensure!(
                    row.active_in(&rows) == Some(true)
                        && shape.bank.verified(session, shape.address) == Some(shape.raw(2.0)),
                    "Output control is inactive or its native shape changed"
                );
                dependency_guard = rows
                    .into_iter()
                    .find(|row| row.id == shape.id && row.target == target);
            }
            if let Some(snapshot) = snapshot {
                verify_native_siblings(session, snapshot, None)?;
            }
            anyhow::ensure!(
                cache.ready(spec)
                    && spec
                        .mode
                        .is_none_or(|a| session.cached_verified(a) == Some(0)),
                "Output processor changed; reopen the control"
            );
            let entry = cache
                .parameters
                .get_mut(&(spec.bank, spec.address))
                .ok_or_else(|| anyhow::anyhow!("Output value unavailable"))?;
            anyhow::ensure!(
                entry.current.as_ref().is_some_and(|v| v.value == expected),
                "Output value changed; reopen the control"
            );
            anyhow::ensure!(
                spec.bank.verified(session, spec.address) == Some(spec.raw(expected)),
                "Output value changed or native readback unavailable; reopen the control"
            );
            entry.current = None;
            entry.revision = entry.revision.wrapping_add(1);
            entry.revision
        };
        session
            .write_int(spec.address, spec.raw(value), spec.bank.value_type())
            .await?;
        let readback_revision = {
            let mut native = self
                .native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?;
            anyhow::ensure!(
                self.generation.load(Ordering::Acquire) == generation
                    && native.generation == generation
                    && native.view.connected,
                "Output connection changed while writing; result uncertain"
            );
            let cache = &mut native.output_processing;
            if let Some(shape) = &dependency_guard {
                anyhow::ensure!(
                    cache.controls(generation).contains(shape)
                        && dependency
                            .is_some_and(|spec| spec.bank.verified(session, spec.address)
                                == Some(spec.raw(2.0))),
                    "Output shape changed while writing; result uncertain"
                );
            }
            if let Some(snapshot) = snapshot {
                verify_native_siblings(session, snapshot, Some(control))?;
            }
            anyhow::ensure!(
                cache.ready(spec),
                "Output processor changed while writing; result uncertain"
            );
            if let Some(snapshot) = snapshot {
                let current = cache.controls(generation);
                anyhow::ensure!(
                    snapshot
                        .iter()
                        .filter(|row| row.id != control)
                        .all(|row| { current.contains(row) }),
                    "Output processor changed while writing; recall stopped, result uncertain"
                );
            }
            let entry = cache
                .parameters
                .get_mut(&(spec.bank, spec.address))
                .ok_or_else(|| anyhow::anyhow!("Output unavailable"))?;
            if entry.revision == revision {
                entry.revision = entry.revision.wrapping_add(1);
                entry.current = Some(DestinationValue {
                    value,
                    verified: false,
                });
            }
            if entry.current.as_ref().is_some_and(|value| value.verified) {
                // A desk push may beat the ACK, but only one transition from
                // our invalidated value belongs to this write. Do not adopt a
                // later revision after a peer/ABA shape or value transition.
                anyhow::ensure!(
                    entry.revision == revision.wrapping_add(1)
                        && entry.current.as_ref().is_some_and(|v| v.value == value),
                    "Output changed during acceptance; result uncertain"
                );
                entry.revision
            } else {
                anyhow::ensure!(
                    entry.revision == revision.wrapping_add(1),
                    "Output changed during acceptance; result uncertain"
                );
                entry.revision.wrapping_add(1)
            }
        };
        // Ordinary edits need the same independent evidence as recalls, so
        // their accepted siblings cannot later invalidate a recall snapshot
        // merely by becoming verified on its first bulk readback.
        // Release the session before waiting for native ingestion: bulk
        // pushes may require that same lock for routed-preamp refresh. Keep
        // output_write held through confirmation to serialize local edits.
        session.request_value_snapshot().await.map_err(|error| {
            anyhow::anyhow!(
                "Output write accepted; readback request failed: {error}. Result uncertain"
            )
        })?;
        drop(guard);
        self.confirm_output_write(spec, generation, readback_revision, value)
            .await?;
        let native = self
            .native
            .lock()
            .map_err(|_| anyhow::anyhow!("Output cache unavailable; result uncertain"))?;
        anyhow::ensure!(
            self.generation.load(Ordering::Acquire) == generation
                && native.generation == generation
                && native.view.connected,
            "Output connection changed during readback; result uncertain"
        );
        let current = native.output_processing.controls(generation);
        anyhow::ensure!(
            current.iter().any(|row| row.target == target
                && row.id == control
                && row.revision == Some(readback_revision)
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == value)),
            "Output changed again after readback; result uncertain"
        );
        if let Some(shape) = &dependency_guard {
            anyhow::ensure!(
                current.contains(shape),
                "Output shape changed during readback; result uncertain"
            );
        }
        if let Some(snapshot) = snapshot {
            anyhow::ensure!(
                snapshot
                    .iter()
                    .filter(|row| row.id != control)
                    .all(|row| current.contains(row)),
                "Output processor changed during readback; recall stopped, result uncertain"
            );
        }
        Ok(true)
    }
}

/// Compare every untouched actual word independently of the presentation cache.
/// Dormant conditional fields remain here: a peer must not change their state
/// unnoticed merely because the current shape does not use them.
fn verify_native_siblings(
    session: &MackieSession,
    snapshot: &[DestinationControl],
    written: Option<&str>,
) -> anyhow::Result<()> {
    for row in snapshot
        .iter()
        .filter(|row| Some(row.id.as_str()) != written)
    {
        let spec = specs()
            .iter()
            .find(|spec| spec.target == row.target && spec.id == row.id)
            .ok_or_else(|| anyhow::anyhow!("Unknown output guard field"))?;
        let current = row
            .current
            .as_ref()
            .filter(|value| value.verified)
            .ok_or_else(|| anyhow::anyhow!("Output guard value is unverified"))?;
        anyhow::ensure!(
            spec.bank.verified(session, spec.address) == Some(spec.raw(current.value)),
            "Output processor changed independently; recall stopped"
        );
    }
    Ok(())
}
