//! A type change destroys the current slot's settings. Compare the complete
//! registered parameter row before dispatch and verify the new row after it.
use super::*;
use openfader_core::fx::edit::{Replace, View};
use std::collections::BTreeMap;

pub(super) fn effect(name: &str) -> anyhow::Result<u8> {
    (fx::FX_TYPE_MIN..=fx::FX_TYPE_MAX)
        .find(|i| fx::fx_effect_name(*i) == Some(name))
        .ok_or_else(|| anyhow::anyhow!("Unknown FX algorithm."))
}

impl XAirDriver {
    async fn read_fx_replacement(
        &self,
        session: &OscSession,
        edit: &Replace,
        kind: u8,
    ) -> anyhow::Result<View> {
        self.read_fx_row(session, edit.slot, &edit.guard, kind)
            .await
            .map(|(view, _)| view)
    }

    pub(super) async fn read_fx_row(
        &self,
        session: &OscSession,
        number: u8,
        guard: &openfader_core::fx::edit::Guard,
        kind: u8,
    ) -> anyhow::Result<(View, Instant)> {
        let root = format!("/fx/{}", number);
        let (_, row) = session
            .query_received_timeout(&format!("{root}/par"), TIMEOUT)
            .await?;
        let (end, slot) = session.query_received_timeout(&root, TIMEOUT).await?;
        anyhow::ensure!(
            matches!(slot.args.as_slice(), [OscType::Int(index), OscType::Int(0 | 1)]
                if *index == i32::from(kind)),
            "FX algorithm or mode changed."
        );
        let values: BTreeMap<_, _> = parameters::image(kind, &row.args)
            .ok_or_else(|| anyhow::anyhow!("FX parameter layout changed."))?
            .into_iter()
            .enumerate()
            .map(|(i, value)| (format!("par{:02}", i + 1), value))
            .collect();

        // The parent reply is an ordered barrier for all 64 observations.
        // Comparing just the direct query misses a peer edit and its reversal.
        let received = self.fx_insert.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let notified = received.notified();
                let ready = {
                    let cache = self.fx_insert.lock().unwrap();
                    anyhow::ensure!(cache.generation == guard.generation, "FX session changed.");
                    let state = &cache.slots[usize::from(number - 1)];
                    state.effect_at.is_some_and(|at| at >= end)
                        && state.mode_at.is_some_and(|at| at >= end)
                };
                if ready {
                    let view = self
                        .fx_parameter_view(number, guard.epoch)
                        .ok_or_else(|| anyhow::anyhow!("FX slot unavailable."))?;
                    anyhow::ensure!(
                        view.guard.generation == guard.generation
                            && Some(view.algorithm.as_str()) == fx::fx_effect_name(kind)
                            && view.params == values,
                        "FX slot changed during readback."
                    );
                    return Ok((view, end));
                }
                notified.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("FX readback incomplete."))?
    }

    pub async fn replace_fx_algorithm(
        &self,
        edit: &Replace,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<u64> {
        let address = fx::fx_type(edit.slot)?;
        let before = effect(&edit.algorithm)?;
        let next = effect(&edit.next)?;
        anyhow::ensure!(next != before, "FX algorithm is already selected.");
        let _lane = self.fx_slot_write.lock().await;
        let matches = |view: &View| {
            anyhow::ensure!(
                view.algorithm == edit.algorithm
                    && view.guard == edit.guard
                    && view.params == edit.expected,
                "FX slot changed. Reopen the picker."
            );
            Ok::<_, anyhow::Error>(())
        };
        let authorize = || {
            check()?;
            let view = self
                .fx_parameter_view(edit.slot, edit.guard.epoch)
                .ok_or_else(|| anyhow::anyhow!("FX slot unavailable."))?;
            matches(&view)
        };
        authorize()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        matches(&self.read_fx_replacement(&session, edit, before).await?)?;
        // Preserve the same route proof as an insert change. Recheck access
        // and every parameter revision at the actual socket write.
        self.send_fx_route(
            &session,
            fx_routes::Change::Slot(edit.slot),
            &address,
            fx::fx_type_to_arg(next)?,
            &authorize,
        )
        .await?;
        async {
            let applied = self.read_fx_replacement(&session, edit, next).await?;
            anyhow::ensure!(
                applied.guard.revision == edit.guard.revision.wrapping_add(1)
                    && applied.guard.scope_revision == edit.guard.scope_revision.wrapping_add(1)
                    && applied == self.read_fx_replacement(&session, edit, next).await?,
                "FX slot changed during replacement."
            );
            check()?;
            Ok::<_, anyhow::Error>(applied.guard.revision)
        }
        .await
        .map_err(|e| anyhow::anyhow!("FX type result uncertain. {e}"))
    }
}
