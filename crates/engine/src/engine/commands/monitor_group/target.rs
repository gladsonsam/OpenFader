//! Absolute target-mix faders reuse monitor receipts, locks and Stop. A
//! monitor-group permit and distinct physical sends may coexist per client.
use super::*;
use anyhow::{ensure, Result};
use openfader_core::monitor_group::{TargetIdentity, TargetParam};

pub(super) const LIFETIME: Duration = Duration::from_secs(15);

impl Pending {
    pub(super) fn lifetime(&self) -> Duration {
        if self.off_db.is_some() {
            LIFETIME
        } else {
            CAPTURE_LIFETIME
        }
    }

    fn overlaps(&self, strips: &[String], outputs: &[String]) -> bool {
        self.selection.strips.iter().any(|s| strips.contains(s))
            && self.outputs.iter().any(|b| outputs.contains(b))
    }
}

impl MonitorGroups {
    pub(super) fn find(&mut self, writer: &str, req: &MonitorGroupCommand) -> Option<&mut Pending> {
        self.sends
            .get_mut(writer)?
            .iter_mut()
            .find(|p| p.matches(req))
    }

    pub(super) fn cancel(&mut self, writer: &str, req: &MonitorGroupCommand) -> Result<()> {
        if self.cancel_main(writer, req) {
            return Ok(());
        }
        let permits = self
            .sends
            .get_mut(writer)
            .ok_or_else(|| anyhow::anyhow!("No monitor capture"))?;
        let i = permits
            .iter()
            .position(|p| p.matches(req))
            .ok_or_else(|| anyhow::anyhow!("No matching monitor capture"))?;
        permits.swap_remove(i);
        Ok(())
    }

    /// Dropping the prepared sends stops any live change observers.
    pub(crate) fn revoke(&mut self, writer: &str) {
        self.sends.remove(writer);
        self.levels.remove(writer);
    }

    pub(crate) fn expire(&mut self, epoch: u64) {
        self.levels.retain(|_, permits| {
            permits.retain(|p| p.fresh(epoch));
            !permits.is_empty()
        });
        self.sends.retain(|_, permits| {
            permits.retain(|p| p.epoch == epoch && p.created.elapsed() < p.lifetime());
            !permits.is_empty()
        });
    }

    pub(super) fn start(&mut self, writer: &str, selection: &Selection, target: bool) {
        if let Some(permits) = self.sends.get_mut(writer) {
            permits.retain(|p| {
                if target {
                    p.off_db.is_none()
                        || !p.overlaps(
                            &selection.strips,
                            std::slice::from_ref(&selection.destination),
                        )
                } else {
                    p.off_db.is_some()
                }
            });
        }
    }

    pub(super) fn insert(&mut self, writer: &str, next: Pending) {
        let permits = self.sends.entry(writer.into()).or_default();
        if next.off_db.is_some() {
            // The same send can be selected by either output of a pair.
            permits.retain(|p| {
                p.off_db.is_none() || !p.overlaps(&next.selection.strips, &next.outputs)
            });
        }
        permits.push(next);
    }
}

pub(super) fn validate(
    selection: &Selection,
    caps: &Capabilities,
    capture: &Capture,
    off: f32,
) -> Result<()> {
    ensure!(
        off.is_finite()
            && (caps.min_db..=caps.max_db).contains(&off)
            && !capture.members.is_empty()
            && capture
                .members
                .iter()
                .all(|m| m.level_scope() == selection.strips && m.before.level_db != Some(off)),
        "Select one complete send"
    );
    let mut previous = None;
    for step in &capture.steps {
        let Some(Some(level)) = step.targets.first() else {
            anyhow::bail!("Missing target position");
        };
        ensure!(
            step.targets.iter().all(|v| v.as_ref() == Some(level))
                && previous.is_none_or(|p| p < level.normalized),
            "Inconsistent target positions"
        );
        previous = Some(level.normalized);
    }
    Ok(())
}

/// A client displays absolute positions and submits the exact permitted
/// offset. Off remains distinct from a finite dB value in the capture.
pub(super) fn descriptor(
    capture: &Capture,
    fields: &[&str],
    off: f32,
    offsets: &[f32],
    identity: TargetIdentity,
) -> Result<Value> {
    // Only return observations for the exact authorized sources and outputs.
    // A dependency is a witness, never another writable field.
    ensure!(
        identity
            .inputs
            .iter()
            .map(|r| &r.key)
            .eq(capture.members.iter().map(|m| &m.key))
            && identity
                .outputs
                .iter()
                .map(|r| &r.key)
                .eq(&capture.destination.members)
            && identity.inputs.iter().all(|r| {
                !r.source.is_empty()
                    && r.params.iter().all(|(id, value)| {
                        !id.is_empty()
                            && !fields.contains(&id.as_str())
                            && !matches!(value, TargetParam::Number(v) if !v.is_finite())
                    })
            })
            && identity
                .outputs
                .iter()
                .all(|r| (0.0..=1.0).contains(&r.position)),
        "Target identity unavailable"
    );
    let before = &capture.members[0].before;
    let choices = capture
        .steps
        .iter()
        .filter(|s| offsets.contains(&s.offset_db))
        .filter_map(|s| {
            let level = s.targets.first()?.as_ref()?;
            Some(json!({"position":level.normalized, "db":level.db,
                "silent":level.db == off, "offset_db":s.offset_db}))
        })
        .collect::<Vec<_>>();
    Ok(json!({"fields":fields, "off_db":off, "identity":identity,
        "before":{"position":before.normalized, "db":before.level_db.unwrap_or(off),
                  "silent":before.level_db.is_none()}, "choices":choices}))
}
