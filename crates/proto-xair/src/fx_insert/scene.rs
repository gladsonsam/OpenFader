//! Recall uses the projected strip ownership from scene review. Refresh
//! the slot before the row, after an algorithm change and before switching
//! mode, without accepting a replacement guard from a peer.
use super::*;
use anyhow::{ensure, Context, Result};

impl XAirDriver {
    pub async fn apply_scene_fx(
        &self,
        slot: u8,
        effect: u8,
        params: &[(u8, f32)],
        requested_mode: Option<bool>,
        guard: &DestinationControl,
        check: &(dyn Fn() -> Result<()> + Send + Sync),
    ) -> Result<()> {
        let generation = guard.generation.context("FX review unavailable")?;
        let index = usize::from(fx::check_slot(slot)? - 1);
        let inserted = guard
            .current
            .as_ref()
            .filter(|v| v.verified)
            .context("FX mode unavailable")?
            .value
            == 1.;
        let switching = requested_mode.is_some_and(|mode| mode != inserted);
        ensure!(
            self.fx_slot_target(slot).as_deref() == Some(&guard.target)
                && guard.id == "insert_mode"
                && guard.choices.len() == 2,
            "FX review unavailable"
        );
        let mut row = guard.clone();
        let lane = self.fx_slot_write.lock().await;
        let assignments = self.output_misc_write.lock().await;
        check()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let (owners_revision, owners) = self.insert_mode_owners(generation, &session)?;
        if switching {
            owners.ensure_vacant(slot)?;
        }
        let authorize = |expected: &DestinationControl| {
            check()?;
            owners.check()?;
            ensure!(
                self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation
                    && self.insert_assignment_revisions(generation)?.1 == owners_revision,
                "FX insert owners changed during recall"
            );
            let cache = self.fx_insert.lock().unwrap();
            let state = &cache.slots[index];
            ensure!(
                cache.generation == generation
                    && !state.pending
                    && state.fresh()
                    && state.mode == Some(inserted)
                    && Some(state.mode_revision(owners_revision)) == expected.revision,
                "FX slot changed during recall"
            );
            Ok::<_, anyhow::Error>(())
        };
        // An old review may outlive the ordinary display freshness window.
        // Reconfirm the values and insist on the original revisions.
        let observed = self.confirm_fx_slot(&session, slot, &row, inserted).await?;
        self.await_insert_owners(generation, owners_revision, observed)
            .await?;
        ensure!(
            self.fx_insert_controls().contains(&row),
            "FX assignments changed since scene review"
        );
        owners.confirm_scene(&session).await?;
        authorize(&row)?;
        let loaded = self.fx_insert.lock().unwrap().slots[index]
            .effect
            .context("FX type unavailable")?;
        if loaded != effect {
            self.send_fx_route(
                &session,
                fx_routes::Change::ReviewedSlot {
                    slot,
                    effect: loaded,
                    inserted,
                    owners: &owners,
                },
                &fx::fx_type(slot)?,
                fx::fx_type_to_arg(effect)?,
                &|| authorize(&row),
            )
            .await?;
            row.target_name = fx::fx_effect_name(effect).map(str::to_owned);
            row.revision = row.revision.map(|r| r.wrapping_add(1));
            let observed = self.confirm_fx_slot(&session, slot, &row, inserted).await?;
            self.await_insert_owners(generation, owners_revision, observed)
                .await?;
            owners.confirm_scene(&session).await?;
            authorize(&row)?;
        }
        for &(param, value) in params {
            let path = fx::fx_param(slot, param)?;
            let def = fx::fx_param_def(effect, param + 1).context("FX parameter unavailable")?;
            let arg =
                Self::fx_parameter_arg(effect, param + 1, fx::check_value(value)?, Some(def))?;
            let decode = |args: &[OscType]| {
                parameters::decode(effect, param + 1, args).context("Invalid FX parameter readback")
            };
            let wanted = decode(std::slice::from_ref(&arg))?;
            let prior = decode(&session.query_timeout(&path, TIMEOUT).await?.args)?;
            authorize(&row)?;
            if prior == wanted {
                continue;
            }
            // The DSP can take time to reload. Check the owners and mode
            // again before each changed value, including at the socket.
            owners.confirm(&session).await?;
            self.confirm_fx_slot(&session, slot, &row, inserted).await?;
            let pinned = self.session().await?;
            ensure!(
                pinned
                    .as_ref()
                    .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
                "FX session changed"
            );
            session
                .send_checked(&path, vec![arg], &|| authorize(&row))
                .await?;
            drop(pinned);
            let applied = decode(&session.query_timeout(&path, TIMEOUT).await?.args)?;
            ensure!(applied == wanted, "FX parameter unconfirmed at {path}");
            authorize(&row)?;
        }
        owners.confirm_scene(&session).await?;
        let observed = self.confirm_fx_slot(&session, slot, &row, inserted).await?;
        self.await_insert_owners(generation, owners_revision, observed)
            .await?;
        authorize(&row)?;
        drop(assignments);
        drop(lane);
        if switching {
            // The checked writer reacquires both lanes and compares the
            // complete row again, including the projected owner revision.
            self.set_fx_insert_checked(
                &row.target,
                &row.id,
                f32::from(!inserted),
                f32::from(inserted),
                std::slice::from_ref(&row),
                &|| check().is_ok(),
            )
            .await?;
        }
        check()
    }
}
