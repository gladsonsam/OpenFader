//! Offline command arms.

use super::*;

impl Engine {
    pub(super) async fn apply_offline(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
        policy: &Policy,
    ) -> anyhow::Result<Option<Event>> {
        policy.allow_shared_change()?;
        match cmd {
            Cmd::Offline { model, driver: Some(driver), fresh } => {
                anyhow::ensure!(self.known(&driver), "This mixer is not known");
                self.ensure_offline_empty()?;
                self.open_prepared(&driver, &model, fresh).await?;
                self.post_switch(writer, out, false).await?;
                Ok(None)
            }
            Cmd::Offline { model, driver: None, .. } => {
                if !self.known(&model) {
                    anyhow::bail!(
                        "unknown driver {model:?}; expected {}",
                        self.expected_drivers()
                    );
                }
                self.ensure_offline_empty()?;
                let editor = self.drv("sim");
                anyhow::ensure!(
                    editor.retains_offline_edits() && !editor.is_hardware(),
                    "Offline editor unavailable"
                );
                let lane = self.signal_lane().await;
                self.finish_signals(&lane).await;
                let handoff = self.live_edits.handoff().await;
                let routes = self
                    .routing_mutation
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("Routing is busy"))?;
                self.ensure_offline_empty()?;
                self.policy_of(writer).allow_shared_change()?;
                self.invalidate_connection();
                self.reads_suspended.store(false, Ordering::Release);
                // Not in the condition: that would hold the lock while the file
                // is written, and every reading of the mixer waits for it.
                let closed = self.offline_desk.write().unwrap().take();
                if let Some(desk) = closed {
                    self.keep_desk(&desk);
                }
                self.activate_driver(editor.name());
                self.start_offline_draft(&editor);
                *self.link.write().unwrap() = LinkState {
                    state: "offline".into(),
                    name: format!("Offline ({model})"),
                    ..Default::default()
                };
                drop(routes);
                drop(handoff);
                drop(lane);
                self.health_strikes.store(0, Ordering::Release);
                self.post_switch(writer, out, true).await?;
                Ok(None)
            }
            Cmd::OfflinePush { confirm } => {
                if !confirm {
                    anyhow::bail!("offline_push needs confirm:true");
                }
                policy.allow_recall()?;
                out.extend(self.offline_receipts(writer, true).await?);
                Ok(None)
            }
            Cmd::OfflineDiscard => {
                let mut off = self.offline.write().unwrap();
                if off.active {
                    off.changes.clear();
                } else {
                    *off = OfflineState::default();
                }
                drop(off);
                out.push(self.offline_diff_message());
                Ok(None)
            }

            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
