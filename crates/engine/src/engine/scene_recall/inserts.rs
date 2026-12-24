//! Destination-backed insert recall has the same scope, revision and
//! readback rules as a local control. Raw strip writes cannot express them.
use super::*;
use openfader_core::destinations::DestinationControl;

impl Engine {
    pub(super) fn check_insert_members(
        &self,
        row: &DestinationControl,
        writer: &str,
    ) -> anyhow::Result<Vec<u16>> {
        anyhow::ensure!(!row.members.is_empty(), "Insert scope unavailable");
        let topology = self.active_drv().topology();
        let policy = self.policy_of(writer);
        if row.surface.starts_with("output_") {
            policy.allow_master()?;
        }
        row.members
            .iter()
            .map(|key| {
                let member = openfader_core::strip_index_for_key(&topology, key)
                    .and_then(|i| u16::try_from(i).ok())
                    .ok_or_else(|| anyhow::anyhow!("Insert scope unavailable"))?;
                policy.allow_strip(StripId(member))?;
                anyhow::ensure!(
                    self.lock_holder(member)
                        .is_none_or(|holder| holder == writer),
                    providers::Unfit("Another device has locked a channel or mix with an insert. Unlock it there first".into())
                );
                Ok(member)
            })
            .collect()
    }

    pub(super) async fn restore_scene_inserts(
        &self,
        driver: &str,
        writer: &str,
        moves: &[(DestinationControl, f32)],
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        if moves.is_empty() {
            return Ok(());
        }
        let drv = self.drv(driver);
        for (row, desired) in moves {
            check()?;
            let members = self.check_insert_members(row, writer)?;
            let current = row
                .current
                .as_ref()
                .filter(|v| v.verified)
                .ok_or_else(|| anyhow::anyhow!("Insert source unavailable"))?;
            let block: Vec<_> = drv
                .destination_controls()
                .into_iter()
                .filter(|r| r.target == row.target && r.surface == row.surface)
                .collect();
            anyhow::ensure!(block.contains(row), "Insert changed since scene review");
            let authorized = || check().is_ok() && self.check_insert_members(row, writer).is_ok();
            let receipt = drv
                .set_output_processor_guarded(
                    &row.target,
                    &row.id,
                    *desired,
                    current.value,
                    &block,
                    &authorized,
                )
                .await?
                .ok_or_else(|| anyhow::anyhow!("Insert result unconfirmed"))?;
            anyhow::ensure!(
                receipt.id == row.id
                    && receipt.target == row.target
                    && receipt.members == row.members
                    && receipt.generation == row.generation
                    && receipt.revision > row.revision
                    && receipt
                        .current
                        .is_some_and(|v| v.verified && v.value == *desired),
                "Insert changed during recall"
            );
            for member in members {
                self.evict_param_unless_fresh(StripId(member), &row.id, Instant::now());
            }
        }
        check()?;
        self.request_destination_refresh();
        Ok(())
    }
}
