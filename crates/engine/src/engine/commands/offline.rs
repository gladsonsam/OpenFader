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
            Cmd::Offline { model } => {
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
                self.finish_signals(None).await;
                let mut lease = self.key_listen.lock().await;
                self.finish_key_listen(&mut lease, None).await;
                let handoff = self.live_edits.handoff().await;
                let routes = self
                    .routing_mutation
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("Routing is busy"))?;
                self.ensure_offline_empty()?;
                self.policy_of(writer).allow_shared_change()?;
                self.invalidate_connection();
                self.reads_suspended.store(false, Ordering::Release);
                self.activate_driver(editor.name());
                self.start_offline_draft(&editor);
                *self.link.write().unwrap() = LinkState {
                    state: "offline".into(),
                    name: format!("Offline ({model})"),
                    ..Default::default()
                };
                drop(routes);
                drop(handoff);
                drop(lease);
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
