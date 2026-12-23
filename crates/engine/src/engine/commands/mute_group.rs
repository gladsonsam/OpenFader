//! A group's master and all strips that it can mute or open are one edit.
use super::*;
use openfader_core::destinations::DestinationControl;

impl Engine {
    pub(super) async fn write_guarded_mute_group(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        policy_revision: u64,
    ) -> anyhow::Result<DestinationControl> {
        let id = self.active_driver();
        let driver = self.drv(&id);
        let topology = driver.topology();
        let members = row
            .members
            .iter()
            .map(|key| {
                let index = openfader_core::strip_index_for_key(&topology, key)
                    .ok_or_else(|| anyhow::anyhow!("Unknown mute group member"))?;
                anyhow::ensure!(index < driver.strip_count(), "Unknown mute group member");
                Ok(StripId(u16::try_from(index)?))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let check = || {
            let policy = self.policy_of(writer);
            epoch == self.connection_gen.load(Ordering::Acquire)
                && id == self.active_driver()
                && !self.offline.read().unwrap().active
                && !self.reads_suspended.load(Ordering::Acquire)
                && self.hydrating.load(Ordering::Acquire) == 0
                && policy.allow_master_mute().is_ok()
                && members.iter().all(|&strip| {
                    policy.allow_mute(strip).is_ok()
                        && self
                            .lock_holder(strip.0)
                            .is_none_or(|holder| holder == writer)
                })
                && self.client_policy_revision(writer) == Some(policy_revision)
        };
        anyhow::ensure!(
            row.current
                .as_ref()
                .is_some_and(|v| v.verified && v.value != value)
                && check(),
            "Mute group unavailable or member locked."
        );
        let number = row.target.strip_prefix("mgroup/");
        let number = number.and_then(|n| n.parse::<u16>().ok());
        if let Some(group) = number.and_then(|n| n.checked_sub(1)) {
            self.press_group(group, value != 0.0).await;
        }
        driver.set_guarded_mute_group(row, value, &check).await
    }
}
