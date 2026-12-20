//! An FX preset can only replace one explicitly advertised control at a
//! time. Read the complete bank and the insert owner matrix on both sides.
use super::*;
use anyhow::{ensure, Context, Result};
use openfader_core::fx::edit::{Edit, PresetStep, View};
use std::sync::Arc;

pub(super) struct Proof<'a> {
    edit: &'a Edit,
    step: &'a PresetStep,
    owners: fx_routes::ModeOwners,
    revision: u64,
}

impl<'a> Proof<'a> {
    pub(super) fn new(
        driver: &XAirDriver,
        session: &OscSession,
        edit: &'a Edit,
        step: &'a PresetStep,
    ) -> Result<Self> {
        let guard = &step.guard;
        ensure!(
            edit.paired.is_none()
                && edit.driver == guard.driver
                && edit.epoch == guard.epoch
                && edit.generation == guard.generation
                && edit.revision == guard.revision
                && guard.params.get(&edit.id) == Some(&edit.param_revision)
                && guard.preset_fields.contains(&edit.id)
                && step.expected.get(&edit.id) == Some(&edit.expected)
                && step.verify_only == (edit.value == edit.expected),
            "Invalid FX preset step."
        );
        let (revision, owners) = driver.insert_mode_owners(edit.generation, session)?;
        ensure!(
            guard.scope_revision.wrapping_add(revision) == step.mode_revision,
            "FX insert owners changed."
        );
        Ok(Self {
            edit,
            step,
            owners,
            revision,
        })
    }

    fn matches(&self, mut view: View, applied: bool) -> Result<()> {
        let edit = self.edit;
        if applied && !self.step.verify_only {
            // Undo only the expected one-revision transition in a local
            // observation. Every other key and value must match exactly.
            ensure!(
                view.params.insert(edit.id.clone(), edit.expected) == Some(edit.value)
                    && view
                        .guard
                        .params
                        .insert(edit.id.clone(), edit.param_revision)
                        == Some(edit.param_revision.wrapping_add(1)),
                "FX parameter changed during recall."
            );
        }
        ensure!(
            view.algorithm == edit.algorithm
                && view.guard == self.step.guard
                && view.params == self.step.expected,
            "FX settings changed. Review again."
        );
        Ok(())
    }

    pub(super) fn check(&self, driver: &XAirDriver, applied: bool) -> Result<()> {
        let edit = self.edit;
        self.owners.check()?;
        ensure!(
            driver.insert_assignment_revisions(edit.generation)?.1 == self.revision,
            "FX insert assignment changed."
        );
        {
            let cache = driver.fx_insert.lock().unwrap();
            let state = &cache.slots[usize::from(fx::check_slot(edit.slot)? - 1)];
            ensure!(
                !state.pending
                    && state.mode == Some(self.step.mode)
                    && state.mode_revision(self.revision) == self.step.mode_revision,
                "FX mode changed."
            );
        }
        self.matches(
            driver
                .fx_parameter_view(edit.slot, edit.epoch)
                .context("FX slot unavailable.")?,
            applied,
        )
    }

    pub(super) async fn confirm(
        &self,
        driver: &XAirDriver,
        session: &Arc<OscSession>,
        effect: u8,
        applied: bool,
    ) -> Result<()> {
        self.owners.confirm_scene(session).await?;
        let (view, end) = driver
            .read_fx_row(session, self.edit.slot, &self.step.guard, effect)
            .await?;
        driver
            .await_insert_owners(self.edit.generation, self.revision, end)
            .await?;
        self.matches(view, applied)?;
        self.check(driver, applied)
    }
}
