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
use openfader_transport::mackie::{MackieSession, MackieValueCache};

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
    links: crate::output_links::OutputLinks,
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

    pub(super) fn matches_readback(&self, values: &MackieValueCache, members: &[String]) -> bool {
        specs()
            .iter()
            .filter(|s| members.contains(&s.target))
            .all(|spec| {
                values.verified(spec.address).is_some_and(|word| {
                    self.parameters
                        .get(&(spec.bank, spec.address))
                        .is_some_and(|entry| entry.current == spec.decode(word.0))
                }) && spec.mode.is_none_or(|mode| {
                    values
                        .verified(mode)
                        .is_some_and(|word| self.modes.get(&mode) == Some(&word.0))
                }) && spec.name_slot.is_none_or(|slot| {
                    values
                        .verified_names(&[slot])
                        .is_some_and(|names| self.names.get(&slot) == Some(&names[0].0))
                })
            })
    }

    pub(super) fn set_relationships(&mut self, links: crate::output_links::OutputLinks) {
        self.links = links;
    }

    fn link_revision(&self, target: &str) -> Option<u64> {
        let Some(relationship) = self.links.for_target(target, 0) else {
            return Some(0);
        };
        (relationship.state
            != openfader_core::output_relationships::OutputRelationshipState::Unknown)
            .then_some(relationship.revision)
    }

    pub(crate) fn controls(&self, generation: u64) -> Vec<DestinationControl> {
        let mut rows: Vec<_> = specs()
            .iter()
            .map(|spec| DestinationControl {
                active_when: spec.dependency().map(|control| DestinationCondition {
                    control: control.into(),
                    values: vec![2.0],
                }),
                read_only: false,
                members: Vec::new(),
                generation: Some(generation),
                revision: self.parameters.get(&(spec.bank, spec.address)).and_then(|entry|
                    self.link_revision(&spec.target).map(|link| entry.revision.wrapping_add(link))),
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
                current: (self.link_revision(&spec.target).is_some() && self.ready(spec))
                    .then(|| {
                        self.parameters
                            .get(&(spec.bank, spec.address))
                            .and_then(|entry| entry.current.clone())
                    }).flatten(),
            })
            .collect();
        self.links.project(&mut rows, generation, "processing");
        rows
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
        self.write_output_processing_checked(target, control, value, expected, snapshot, &|| true)
            .await
    }

    pub(crate) async fn write_output_processing_checked(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(context(), "Output processor context changed");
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
        anyhow::ensure!(
            context() && session.is_alive(),
            "Output processing session unavailable or context changed"
        );
        let witness = NativeWitness::capture(session, spec)?;
        let values = session.value_cache();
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
        let (revision, dispatch_rows) = {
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
                    spec.bank != Bank::System,
                    "Shared system output control is unavailable in this guarded path"
                );
            }
            let relationship = native.output_links.for_target(target, generation);
            if let Some(relationship) = relationship {
                anyhow::ensure!(
                    relationship.canonical_target(target, "processing") == Some(target),
                    "Output processing target changed; reopen the canonical output"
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
            let revision = entry.revision;
            let rows = cache
                .controls(generation)
                .into_iter()
                .filter(|row| row.target == target && row.surface == spec.surface)
                .collect::<Vec<_>>();
            (revision, rows)
        };
        session
            .write_int_guarded(
                spec.address,
                spec.raw(value),
                spec.bank.value_type(),
                &|| {
                    if !context()
                        || !session.is_alive()
                        || self.generation.load(Ordering::Acquire) != generation
                        || !witness.matches_dispatch(session)
                    {
                        return false;
                    }
                    self.native.lock().is_ok_and(|native| {
                        native.generation == generation
                            && native.view.connected
                            && native
                                .output_processing
                                .controls(generation)
                                .into_iter()
                                .filter(|row| row.target == target && row.surface == spec.surface)
                                .collect::<Vec<_>>()
                                == dispatch_rows
                    })
                },
            )
            .await?;
        witness.verify_siblings(&values, spec)?;
        // Engine authority can inspect provider relationships and re-enter
        // native metadata. Never invoke it while holding the native mutex.
        anyhow::ensure!(
            context(),
            "Output context changed while writing; result uncertain"
        );
        let readback_revision = {
            let mut native = self
                .native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?;
            anyhow::ensure!(
                session.is_alive()
                    && self.generation.load(Ordering::Acquire) == generation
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
        witness.refresh(session).await.map_err(|error| {
            anyhow::anyhow!(
                "Output write accepted; readback request failed: {error}. Result uncertain"
            )
        })?;
        let originating = std::sync::Arc::clone(session);
        drop(guard);
        let readback_revision = readback_revision.wrapping_add(
            self.native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?
                .output_processing
                .link_revision(target)
                .ok_or_else(|| anyhow::anyhow!("Output link unavailable; result uncertain"))?,
        );
        self.confirm_output_write(
            readback::ReadbackExpectation {
                spec,
                generation,
                revision: readback_revision,
                value,
            },
            &values,
            &originating,
            &witness,
            context,
        )
        .await?;
        anyhow::ensure!(
            context(),
            "Output context changed during readback; result uncertain"
        );
        let native = self
            .native
            .lock()
            .map_err(|_| anyhow::anyhow!("Output cache unavailable; result uncertain"))?;
        anyhow::ensure!(
            originating.is_alive()
                && self.generation.load(Ordering::Acquire) == generation
                && native.generation == generation
                && native.view.connected,
            "Output connection changed during readback; result uncertain"
        );
        witness.verify_siblings(&values, spec)?;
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
        drop(native);
        anyhow::ensure!(
            context(),
            "Output context changed after readback; result uncertain"
        );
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

/// Complete known native DSP words for provider copy/readback recipes.
/// Non-editable fixed band types and mode words remain part of the witness.
pub(super) fn native_parameter_addresses(target: &str) -> std::collections::BTreeSet<u32> {
    let mut addresses = std::collections::BTreeSet::new();
    for row in specs()
        .iter()
        .filter(|row| row.target == target && row.bank == Bank::Parameter)
    {
        addresses.insert(row.address);
        if let Some(mode) = row.mode {
            addresses.insert(mode);
        }
        if matches!(row.id.as_str(), "eq2_gain" | "eq3_gain") {
            addresses.insert(row.address - 1);
        }
    }
    addresses
}

/// Pair metadata stays native. Main is intrinsically LR and has no link words.
fn pair_addresses(target: &str) -> Option<[u32; 2]> {
    crate::output_links::pairs()
        .iter()
        .find(|pair| pair.members.iter().any(|m| m == target))
        .map(|pair| pair.flags)
}

/// Full actual block, including dormant shelf Q, modes and both link flags.
/// Receipt sequences are exact at dispatch; same-value later pushes may refresh
/// untouched words, but their observed-change revisions must never advance.
struct NativeWitness {
    addresses: Vec<u32>,
    observed: Vec<(u32, u64, u64)>,
    system: Vec<(u32, u32)>,
}

impl NativeWitness {
    fn capture(session: &MackieSession, spec: &Spec) -> anyhow::Result<Self> {
        let mut addresses = std::collections::BTreeSet::new();
        let mut system = Vec::new();
        for row in specs()
            .iter()
            .filter(|row| row.target == spec.target && row.surface == spec.surface)
        {
            match row.bank {
                Bank::Parameter => {
                    addresses.insert(row.address);
                }
                Bank::System => system.push((
                    row.address,
                    row.bank
                        .verified(session, row.address)
                        .ok_or_else(|| anyhow::anyhow!("Output system word unavailable"))?,
                )),
            }
            if let Some(mode) = row.mode {
                addresses.insert(mode);
            }
            // Middle-band shape words are fixed native fields omitted from
            // editable descriptors, but remain part of the actual PEQ block.
            if matches!(row.id.as_str(), "eq2_gain" | "eq3_gain") {
                addresses.insert(row.address - 1);
            }
        }
        if let Some(pair) = crate::output_links::pairs()
            .iter()
            .find(|p| p.members.contains(&spec.target))
        {
            addresses.extend(pair.relationship_addresses());
        }
        let addresses: Vec<_> = addresses.into_iter().collect();
        let observed = session.verified_value_snapshot(&addresses).ok_or_else(|| {
            anyhow::anyhow!("Waiting for complete output processor and link readback")
        })?;
        if let Some(links) = pair_addresses(&spec.target) {
            anyhow::ensure!(
                links.iter().all(|a| addresses
                    .iter()
                    .position(|v| v == a)
                    .is_some_and(|i| observed[i].0 <= 1)),
                "Output link flags unavailable"
            );
        }
        Ok(Self {
            addresses,
            observed,
            system,
        })
    }

    async fn refresh(&self, session: &MackieSession) -> anyhow::Result<()> {
        crate::native_refresh::parameters(session, &self.addresses).await?;
        crate::native_refresh::globals(
            session,
            &self.system.iter().map(|row| row.0).collect::<Vec<_>>(),
        )
        .await
    }

    fn matches_dispatch(&self, session: &MackieSession) -> bool {
        session.verified_value_snapshot(&self.addresses).as_ref() == Some(&self.observed)
            && self
                .system
                .iter()
                .all(|(a, raw)| session.cached_type2_verified(*a) == Some(*raw))
    }

    fn verify_siblings(&self, values: &MackieValueCache, spec: &Spec) -> anyhow::Result<()> {
        let addresses: Vec<_> = self
            .addresses
            .iter()
            .copied()
            .filter(|a| spec.bank != Bank::Parameter || *a != spec.address)
            .collect();
        let current = values.verified_snapshot(&addresses).ok_or_else(|| {
            anyhow::anyhow!("Output sibling or link readback unavailable; result uncertain")
        })?;
        anyhow::ensure!(
            addresses.iter().zip(current).all(|(a, now)| {
                let old = self.observed[self
                    .addresses
                    .iter()
                    .position(|v| v == a)
                    .expect("witness address")];
                now.0 == old.0 && now.1 == old.1
            }),
            "Output sibling or link changed; result uncertain"
        );
        Ok(())
    }

    fn verify_written(
        &self,
        values: &MackieValueCache,
        spec: &Spec,
        value: f32,
    ) -> anyhow::Result<bool> {
        if spec.bank != Bank::Parameter {
            return Ok(true);
        }
        let i = self
            .addresses
            .iter()
            .position(|a| *a == spec.address)
            .expect("written witness");
        let old = self.observed[i];
        let Some(now) = values.verified(spec.address) else {
            return Ok(false);
        };
        let revision = old.1.wrapping_add(u64::from(old.0 != spec.raw(value)));
        anyhow::ensure!(
            now.1 <= revision,
            "Output native word changed again; result uncertain"
        );
        if now.2 <= old.2 {
            return Ok(false);
        }
        anyhow::ensure!(
            now.0 == spec.raw(value) && now.1 == revision,
            "Output fresh native readback differs; result uncertain"
        );
        Ok(true)
    }
}
