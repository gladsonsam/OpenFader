//! Explicit correlated provider libraries; never enter local/offline replay lanes.
use super::*;

mod slot_review;

#[derive(Default)]
pub(crate) struct NativeRequests {
    epoch: u64,
    blocked: bool,
    seen: HashSet<(String, String)>,
    cancelled: HashSet<(String, String)>,
    slot_review: Option<slot_review::Permit>,
}

impl Engine {
    pub(in crate::engine) fn retire_native_requests(&self, writer: &str) {
        // Client IDs are never reused. Detached clients cannot dispatch again;
        // retain replay protection for every live client without exhausting a
        // connection epoch through short-lived local automation clients.
        let mut requests = self.native_requests.lock().unwrap();
        requests.seen.retain(|(owner, _)| owner != writer);
        requests.cancelled.retain(|(owner, _)| owner != writer);
    }

    pub(super) async fn apply_lan(&self, cmd: Cmd, writer: &str) -> Event {
        let (request_id, driver, epoch, write) = match cmd {
            Cmd::LanRead {
                request_id,
                driver,
                epoch,
            } => (request_id, driver, epoch, None),
            Cmd::LanWrite {
                request_id,
                driver,
                epoch,
                expected,
                desired,
                apply_requested,
            } => (
                request_id,
                driver,
                epoch,
                Some((expected, desired, apply_requested)),
            ),
            _ => unreachable!(),
        };
        let operation = if write.is_some() { "write" } else { "read" };
        let result: anyhow::Result<Value> = async {
            anyhow::ensure!(
                !request_id.is_empty() && request_id.len() <= 128,
                "Invalid LAN request ID"
            );
            // Waiting for the shared native lane must not outlive this grant.
            let policy_revision = self
                .client_policy_revision(writer)
                .ok_or_else(|| anyhow::anyhow!("LAN client disconnected"))?;
            {
                let mut requests = self.native_requests.lock().unwrap();
                anyhow::ensure!(
                    epoch == self.connection_gen.load(Ordering::Acquire),
                    "LAN session changed"
                );
                if requests.epoch != epoch {
                    *requests = NativeRequests {
                        epoch,
                        ..Default::default()
                    };
                }
                anyhow::ensure!(
                    requests.seen.len() < 256
                        && requests.seen.insert((writer.into(), request_id.clone())),
                    "Duplicate or exhausted LAN request"
                );
            }
            let _lane = self.native_lane.lock().await;
            // Resolve only the registered, still-active driver after waiting.
            anyhow::ensure!(
                self.native_access(writer, &driver, epoch, &request_id, false)
                    && self.client_policy_revision(writer) == Some(policy_revision),
                "LAN session or access changed"
            );
            let drv = self.drv(&driver);
            let Some(capabilities) = drv.lan_capabilities() else {
                return Ok(serde_json::json!({"status":"unsupported"}));
            };
            let topology = drv.topology();
            let roster = (0..drv.strip_count())
                .map(|index| openfader_core::strip_key_for_index(&topology, index))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| anyhow::anyhow!("Complete mixer scope unavailable"))?;
            anyhow::ensure!(
                !roster.is_empty()
                    && roster.iter().enumerate().all(|(index, key)| {
                        openfader_core::strip_index_for_key(&topology, key) == Some(index)
                    }),
                "Complete mixer scope unavailable"
            );
            let check = || {
                if !self.native_access(writer, &driver, epoch, &request_id, false)
                    || drv.lan_capabilities() != Some(capabilities)
                {
                    return false;
                }
                let policy = self.policy_of(writer);
                if policy.allow_master().is_err() || policy.allow_master_fader(1.0).is_err() {
                    return false;
                }
                roster.iter().all(|key| {
                    openfader_core::strip_index_for_key(&topology, key).is_some_and(|index| {
                        let Ok(index) = u16::try_from(index) else {
                            return false;
                        };
                        let strip = StripId(index);
                        policy.allow_assign(strip).is_ok()
                            && policy.allow_rename(strip).is_ok()
                            && policy.allow_fader(strip, 1.0).is_ok()
                            && self
                                .lock_holder(index)
                                .is_none_or(|holder| holder == writer)
                    })
                }) && self.client_policy_revision(writer) == Some(policy_revision)
            };
            anyhow::ensure!(check(), "LAN session/access/locks changed");
            if let Some((expected, desired, apply_requested)) = write {
                anyhow::ensure!(
                    capabilities.guarded_modes.contains(&desired.mode)
                        && (!apply_requested || capabilities.apply),
                    "LAN operation unavailable"
                );
                desired.validate_change(&expected.stored)?;
                match drv
                    .write_lan(expected, desired, &check, apply_requested)
                    .await
                {
                    Ok(receipt) => {
                        Ok(serde_json::json!({"status":"stored_verified", "receipt":receipt}))
                    }
                    Err(error) => Ok(serde_json::json!({"status":"failed", "error":error})),
                }
            } else {
                let snapshot = drv.read_lan().await?;
                anyhow::ensure!(check(), "LAN session/access/locks changed");
                Ok(serde_json::json!({"status":"read", "snapshot":snapshot,
                    "capabilities":capabilities}))
            }
        }
        .await;
        let result = result.unwrap_or_else(|e| serde_json::json!({"status":"rejected", "message":e.to_string(), "possibly_staged":false}));
        Event::LanResult {
            request_id,
            driver,
            epoch,
            operation: operation.into(),
            result,
        }
    }

    /// Reserve a one-shot operation in the same session as its cancellation.
    pub(super) fn reserve_native_request(&self, writer: &str, epoch: u64, id: &str) -> bool {
        let mut requests = self.native_requests.lock().unwrap();
        if id.is_empty() || id.len() > 128 || epoch != self.connection_gen.load(Ordering::Acquire) {
            return false;
        }
        if requests.epoch != epoch {
            *requests = NativeRequests {
                epoch,
                ..Default::default()
            };
        }
        !requests.blocked
            && requests.seen.len() < 256
            && requests.seen.insert((writer.into(), id.into()))
    }

    pub(super) fn native_access(
        &self,
        writer: &str,
        driver: &str,
        epoch: u64,
        request: &str,
        write: bool,
    ) -> bool {
        let cancelled = {
            let requests = self.native_requests.lock().unwrap();
            requests.blocked
                || requests
                    .cancelled
                    .contains(&(writer.into(), request.into()))
        };
        if cancelled
            || !self.has_client(writer)
            || self.active_driver() != driver
            || self.connection_gen.load(Ordering::Acquire) != epoch
            || self.reads_suspended.load(Ordering::Acquire)
        {
            return false;
        }
        if !write {
            return true;
        }
        let policy = self.policy_of(writer);
        policy.allow_recall().is_ok()
            && policy.allow_main(1.).is_ok()
            && (0..self.driver_strips(driver) as u16).all(|ch| {
                policy.allow_strip(StripId(ch)).is_ok()
                    && self.lock_holder(ch).is_none_or(|owner| owner == writer)
            })
    }

    pub(super) async fn apply_native_library(&self, cmd: Cmd, writer: &str) -> Event {
        let Cmd::NativeLibrary {
            request_id,
            driver,
            epoch,
            action,
            expected,
        } = cmd
        else {
            unreachable!()
        };
        let operation = action["op"].as_str().unwrap_or("").to_string();
        let mut entered = false;
        let result: anyhow::Result<Value> = async {
            anyhow::ensure!(!request_id.is_empty() && request_id.len() <= 128, "Invalid native request ID");
            {
                let mut requests = self.native_requests.lock().unwrap();
                anyhow::ensure!(epoch == self.connection_gen.load(Ordering::Acquire), "Native session changed");
                if requests.epoch != epoch { *requests = NativeRequests {epoch, ..Default::default()}; }
                anyhow::ensure!(requests.seen.len() < 256, "Native request budget exhausted; reconnect before further requests");
                if !requests.seen.insert((writer.into(), request_id.clone())) {
                    return Ok(openfader_core::native_library::receipt("uncertain",
                        "Duplicate request was not replayed. The original may already have taken effect; inspect again.", Value::Null));
                }
            }
            let policy_revision = self.client_policy_revision(writer)
                .ok_or_else(|| anyhow::anyhow!("Native client unavailable"))?;
            let _lane = self.native_lane.lock().await;
            let write = !matches!(operation.as_str(), "inspect" | "refresh" | "read_show" | "export_file" | "inspect_file");
            let authorized = || self.native_access(writer, &driver, epoch, &request_id, write)
                && (!write || self.client_policy_revision(writer) == Some(policy_revision));
            anyhow::ensure!(authorized(), "Native session/access/locks changed");
            let drv = self.drv(&driver);
            let inventory = drv.native_library().ok_or_else(|| anyhow::anyhow!("Native library unsupported by this provider"))?;
            if operation == "inspect" {
                return Ok(openfader_core::native_library::receipt("confirmed", "Provider inventory inspected; completeness and authority are shown separately.", inventory));
            }
            anyhow::ensure!(inventory["connected"] == true, "Native provider disconnected");
            anyhow::ensure!(inventory["operations"].as_array().is_some_and(|ops| ops.iter().any(|v| v == &operation)), "Native operation unsupported");
            anyhow::ensure!(expected.as_ref() == Some(&inventory), "Native inventory changed; inspect again");
            let selection = slot_review::Selection::restricted(
                writer, &driver, epoch, policy_revision, &action, &inventory,
            )?;
            let (review, permit) = match selection {
                Some(slot) if operation == "review_slot" => (Some(slot), None),
                Some(slot) if write => {
                    let mut requests = self.native_requests.lock().unwrap();
                    (None, Some(slot.claim(&mut requests.slot_review)?))
                }
                _ => (None, None),
            };
            let check = || authorized() && permit.as_ref().is_none_or(slot_review::Permit::current);
            anyhow::ensure!(check(), "Native session/access/locks changed");
            entered = true;
            // Provider contract: Err is pre-mutation rejection. Once bytes
            // may have left, providers return an explicit uncertain receipt.
            let mut receipt = match drv.native_library_action(&action, &inventory, &check).await {
                Ok(receipt) => receipt,
                Err(error) => return Ok(openfader_core::native_library::receipt("rejected", error.to_string(), Value::Null)),
            };
            anyhow::ensure!(check(), "Native session/access/locks changed during operation; outcome uncertain");
            if let Some(selection) = review.filter(|_| receipt["status"] == "confirmed") {
                let permit = selection.issue(&mut receipt)?;
                let mut requests = self.native_requests.lock().unwrap();
                anyhow::ensure!(requests.epoch == epoch, "Native session changed");
                requests.slot_review = Some(permit);
            } else if operation == "refresh" || write {
                let mut requests = self.native_requests.lock().unwrap();
                if requests.epoch == epoch {
                    requests.slot_review = None;
                }
            }
            // Private slot review requires the same authority as the eventual
            // edit. It reads the mixer without claiming mixer write activity.
            if write && operation != "review_slot" { self.note_write(writer); }
            Ok(receipt)
        }.await;
        let result = match result {
            Ok(receipt) => receipt,
            Err(e) => openfader_core::native_library::receipt(
                if entered { "uncertain" } else { "rejected" },
                e.to_string(),
                Value::Null,
            ),
        };
        Event::NativeLibraryResult {
            request_id,
            driver,
            epoch,
            operation,
            result,
        }
    }

    pub(super) fn cancel_native_library(&self, writer: &str, request_id: String) {
        let mut requests = self.native_requests.lock().unwrap();
        // Bounded tombstones also reject a cancellation racing command admission.
        let epoch = self.connection_gen.load(Ordering::Acquire);
        if requests.epoch != epoch {
            *requests = NativeRequests {
                epoch,
                ..Default::default()
            };
        }
        if requests.cancelled.len() >= 256 {
            requests.blocked = true;
        } else if request_id.len() <= 128 {
            requests.cancelled.insert((writer.into(), request_id));
        }
    }
}
