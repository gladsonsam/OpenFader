//! Console identity is an immediate operation scoped to the connected writer.
use super::*;
use openfader_core::mixer_name::{Action, Receipt};

impl Engine {
    pub(super) async fn apply_mixer_name(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Event {
        let Cmd::MixerName {
            request_id,
            driver,
            writer: requester,
            epoch,
            action,
        } = cmd
        else {
            unreachable!()
        };
        let write = matches!(action, Action::Rename { .. });
        let interrupted = || {
            if write {
                Receipt::Uncertain
            } else {
                Receipt::Rejected
            }
        };
        let receipt = async {
            if requester != writer {
                return Receipt::Rejected;
            }
            if !self.reserve_native_request(writer, epoch, &request_id) {
                // A duplicate write could already have been dispatched.
                return interrupted();
            }
            let Ok(_lane) = crate::engine::turn(&self.native_lane).await else {
                return Receipt::Rejected;
            };
            let current = || {
                self.native_access(writer, &driver, epoch, &request_id, false)
                    && self.link.read().unwrap().state == "connected"
            };
            if !current() {
                return Receipt::Rejected;
            }
            let drv = self.drv(&driver);
            let count = drv.strip_count();
            let check = || {
                if !current() || count == 0 || drv.strip_count() != count {
                    return false;
                }
                let policy = self.policy_of(writer);
                policy.allow_master_fader(1.0).is_ok()
                    && (0..count).all(|index| {
                        let Ok(index) = u16::try_from(index) else {
                            return false;
                        };
                        let strip = StripId(index);
                        policy.allow_assign(strip).is_ok()
                            && policy.allow_rename(strip).is_ok()
                            && policy.allow_fader(strip, 1.0).is_ok()
                            && self.lock_holder(index).is_none_or(|owner| owner == writer)
                    })
            };
            if !check() {
                return Receipt::Rejected;
            }
            let captured = self.link.read().unwrap().clone();
            let result = drv.mixer_name(&action, &check).await;
            let Receipt::Verified {
                snapshot, model, ..
            } = &result
            else {
                return result;
            };
            // A late readback cannot relabel a replacement link or a saved alias.
            let _sync = self.sync_state.lock().unwrap();
            if !check() {
                return interrupted();
            }
            if let Action::Rename { expected, name } = &action {
                if expected.generation != snapshot.generation || *name != snapshot.name {
                    return Receipt::Uncertain;
                }
                self.note_write(writer);
            }
            if !self.accept_mixer_name(&captured, &driver, model, &snapshot.name, out) {
                return interrupted();
            }
            result
        }
        .await;
        Event::MixerNameResult {
            request_id,
            driver,
            epoch,
            operation: if write { "rename" } else { "read" }.into(),
            result: serde_json::json!(receipt),
        }
    }
}
