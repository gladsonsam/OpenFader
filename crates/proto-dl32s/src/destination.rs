//! Aux destination metadata and source-bound native send-source tap writes.
use super::Dl32sDriver;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use openfader_transport::mackie::{
    MackieSession, MackieValueCache, REQUEST_TIMEOUT, VALUE_TYPE_PARAM,
};
use std::sync::atomic::Ordering;

// Each address was independently changed Pre Fader1 -> Pre DSP2 and restored.
// Other native tap values and the separate Use LR Mute flag remain unverified.
const AUX_SEND_SOURCE_ADDRESSES: [u32; 8] = [4434, 4524, 4614, 4704, 4794, 4884, 4974, 5064];
fn aux_tap_value(raw: u32) -> Option<DestinationValue> {
    matches!(raw, 1 | 2).then_some(DestinationValue {
        value: raw as f32,
        verified: true,
    })
}

#[derive(Debug, Default)]
pub(super) struct DestinationState {
    names: std::collections::BTreeMap<u16, String>,
    values: Option<MackieValueCache>,
    links: crate::output_links::OutputLinks,
}
impl DestinationState {
    pub(super) fn seed(&mut self, session: &MackieSession) {
        self.values = Some(session.value_cache());
        self.names = (1..=8)
            .filter_map(|n| {
                session
                    .name_slot_verified(49 + n)
                    .map(|name| (n as u16, name))
            })
            .collect();
    }
    pub(super) fn set_relationships(&mut self, links: crate::output_links::OutputLinks) {
        self.links = links;
    }
    pub(super) fn ingest(&mut self, _start: u32, _raws: &[u32]) {
        // Reads use the session-bound receive cache, including pending provenance
        // and observed-change revisions, rather than a delayed presentation copy.
    }
    pub(super) fn name(&mut self, slot: u32, name: &str) {
        if (50..=57).contains(&slot) {
            self.names.insert((slot - 49) as u16, name.into());
        }
    }
    pub(super) fn controls(&self, generation: u64) -> Vec<DestinationControl> {
        let mut rows = AUX_SEND_SOURCE_ADDRESSES.iter().enumerate().map(|(index, address)| {
            let slot = index as u16 + 1;
            let target = format!("bus/{slot:02}");
            let observed = self.values.as_ref().and_then(|v| v.verified(*address));
            let relationship = self.links.for_target(&target, generation);
            let ready = relationship.as_ref().is_some_and(|r| r.canonical_target(&target, "tap").is_some());
            DestinationControl {
                active_when: None, read_only: false, members: Vec::new(),
                revision: observed.as_ref().zip(relationship.as_ref()).map(|(v, r)| v.1.wrapping_add(r.revision)),
                generation: Some(generation), preset: false, target,
                target_label: format!("Aux {slot}"), target_name: self.names.get(&slot).filter(|n| !n.is_empty()).cloned(),
                send_slot: Some(slot), id: "tap".into(), surface: "send".into(),
                description: format!("Applies to every input feeding Aux {slot}. Changing this can alter that monitor mix."),
                label: "Send source".into(), gesture: None, tap_tempo: false,
                choices: vec![DestinationChoice { value: 2., label: "Pre DSP".into() }, DestinationChoice { value: 1., label: "Pre Fader".into() }],
                range: None, current: ready.then(|| observed.and_then(|v| aux_tap_value(v.0))).flatten(),
            }
        }).collect();
        self.links.project(&mut rows, generation, "tap");
        rows
    }
}

impl Dl32sDriver {
    pub(super) fn collect_destination_controls(&self) -> Vec<DestinationControl> {
        let generation = self.generation.load(Ordering::Acquire);
        let Ok(native) = self.native.lock() else {
            return Vec::new();
        };
        if native.generation != generation || !native.view.connected {
            return Vec::new();
        }
        let mut controls = native.destinations.controls(generation);
        native.fx.controls(&mut controls, generation);
        controls
    }

    pub(super) async fn write_aux_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<()> {
        let snapshot: Vec<_> = self
            .collect_destination_controls()
            .into_iter()
            .filter(|r| r.target == target && r.surface == "send")
            .collect();
        self.write_aux_control_checked(target, control, value, expected, &snapshot, &|| true)
            .await?;
        Ok(())
    }

    pub(super) async fn write_aux_control_checked(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let slot = (1..=8)
            .find(|n| target == format!("bus/{n:02}"))
            .ok_or_else(|| anyhow::anyhow!("Unverified destination control"))?;
        anyhow::ensure!(
            control == "tap" && matches!(value, 1. | 2.) && matches!(expected, 1. | 2.),
            "Unverified destination tap value"
        );
        let generation = self.generation.load(Ordering::Acquire);
        let _write = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = guard.as_ref().expect("checked session");
        let address = AUX_SEND_SOURCE_ADDRESSES[slot - 1];
        let pair = crate::output_links::pairs()
            .iter()
            .find(|p| p.members.iter().any(|m| m == target))
            .ok_or_else(|| anyhow::anyhow!("Destination pair unavailable"))?;
        let relation_addresses = pair.relationship_addresses();
        let addresses: Vec<_> = std::iter::once(address)
            .chain(relation_addresses.iter().copied())
            .collect();
        let values = session.value_cache();
        let before = values
            .verified_snapshot(&addresses)
            .ok_or_else(|| anyhow::anyhow!("Destination tap/link readback unavailable"))?;
        anyhow::ensure!(
            before[0].0 == expected as u32,
            "Destination tap changed; reopen control"
        );
        let valid = || {
            context()
                && session.is_alive()
                && self.generation.load(Ordering::Acquire) == generation
                && values.verified_snapshot(&addresses).as_ref() == Some(&before)
                && self.native.lock().is_ok_and(|n| {
                    n.generation == generation
                        && n.view.connected
                        && n.output_links
                            .for_target(target, generation)
                            .is_some_and(|r| r.canonical_target(target, "tap") == Some(target))
                        && n.destinations
                            .controls(generation)
                            .into_iter()
                            .filter(|r| r.target == target)
                            .collect::<Vec<_>>()
                            == snapshot
                })
        };
        anyhow::ensure!(
            valid(),
            "Destination tap relationship, policy or configuration changed"
        );
        session
            .write_int_guarded(address, value as u32, VALUE_TYPE_PARAM, &valid)
            .await?;
        let baseline = values.receipt_sequences().0;
        crate::native_refresh::parameters(session, &addresses)
            .await
            .map_err(|e| {
                anyhow::anyhow!("Destination tap accepted; refresh failed: {e}; result uncertain")
            })?;
        let originating = std::sync::Arc::clone(session);
        drop(guard);
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        loop {
            anyhow::ensure!(
                context()
                    && originating.is_alive()
                    && self.generation.load(Ordering::Acquire) == generation,
                "Destination tap context changed; result uncertain"
            );
            let flags = values
                .verified_snapshot(&pair.flags)
                .ok_or_else(|| anyhow::anyhow!("Destination link unavailable; result uncertain"))?;
            anyhow::ensure!(
                flags
                    .iter()
                    .zip(&before[1..])
                    .all(|(now, old)| now.0 == old.0 && now.1 == old.1),
                "Destination link changed; result uncertain"
            );
            if let Some(now) = values.verified(address) {
                let revision = before[0]
                    .1
                    .wrapping_add(u64::from(before[0].0 != value as u32));
                anyhow::ensure!(
                    now.1 <= revision,
                    "Destination tap changed again; result uncertain"
                );
                if now.2 > baseline {
                    anyhow::ensure!(
                        now.0 == value as u32 && now.1 == revision,
                        "Destination tap fresh readback differs; result uncertain"
                    );
                    let native = self
                        .native
                        .lock()
                        .map_err(|_| anyhow::anyhow!("Destination unavailable"))?;
                    anyhow::ensure!(
                        native.generation == generation && native.view.connected,
                        "Destination connection changed; result uncertain"
                    );
                    let receipt = native
                        .destinations
                        .controls(generation)
                        .into_iter()
                        .find(|r| r.target == target)
                        .ok_or_else(|| anyhow::anyhow!("Destination tap receipt unavailable"))?;
                    anyhow::ensure!(
                        receipt.revision
                            == snapshot
                                .first()
                                .and_then(|row| row.revision)
                                .map(|r| r.wrapping_add(u64::from(before[0].0 != value as u32))),
                        "Destination tap relationship changed; result uncertain"
                    );
                    anyhow::ensure!(
                        receipt
                            .current
                            .as_ref()
                            .is_some_and(|v| v.verified && v.value == value),
                        "Destination tap relationship changed; result uncertain"
                    );
                    drop(native);
                    anyhow::ensure!(
                        context(),
                        "Destination tap context changed after readback; result uncertain"
                    );
                    return Ok(receipt);
                }
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "Destination tap accepted without independent readback; result uncertain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}
