//! Apply a reviewed tap to explicit contributors of a single monitor mix.
//! This shares copy's one-use review slot, master protection and Stop lane.
use super::*;
use crate::protocol::SendTapBatchCommand as Request;
use anyhow::{anyhow, ensure, Result};
use openfader_core::send_tap_batch::{Capabilities, Destination, Plan, Review, Selection};

pub(super) struct Pending {
    created: Instant,
    id: String,
    epoch: u64,
    policy_revision: u64,
    locks: ReviewedLocks,
    driver: String,
    selection: Selection,
    capabilities: Capabilities,
    review: Review,
    expected: receipts::Expected,
}

fn destination<'a>(caps: &'a Capabilities, key: &str, tap: u16) -> Result<&'a Destination> {
    let mut matches = caps.destinations.iter().filter(|d| d.key == key);
    let entry = matches
        .next()
        .ok_or_else(|| anyhow!("Tap destination unavailable"))?;
    ensure!(
        matches.next().is_none()
            && !entry.field.is_empty()
            && entry
                .choices
                .iter()
                .filter(|c| c.value == tap && !c.label.is_empty())
                .count()
                == 1,
        "Tap selection unavailable"
    );
    Ok(entry)
}

fn selection(req: &Request, caps: &Capabilities) -> Result<Selection> {
    let (Some(key), Some(strips), Some(tap)) = (&req.destination, &req.strips, req.tap) else {
        anyhow::bail!("Choose a destination, contributors and a tap");
    };
    destination(caps, key, tap)?;
    let mut seen = HashSet::new();
    ensure!(
        (1..=MAX_STRIPS).contains(&strips.len())
            && strips.len() <= caps.strips.len()
            && strips
                .iter()
                .all(|k| k.len() <= 128 && caps.strips.contains(k) && seen.insert(k)),
        "Choose distinct eligible contributors"
    );
    Ok(Selection {
        destination: key.clone(),
        strips: strips.clone(),
        tap,
    })
}

fn verify(selection: &Selection, caps: &Capabilities, plan: &Plan) -> Result<usize> {
    let dest = &plan.destination;
    ensure!(
        dest.key == selection.destination
            && dest.members.contains(&dest.key)
            && dest.muted.is_none() == caps.live
            && plan.tap == selection.tap
            && plan.rows.len() == selection.strips.len(),
        "Tap destination changed"
    );
    for key in &dest.members {
        destination(caps, key, plan.tap)?;
        ensure!(
            !selection.strips.contains(key),
            "Overlapping tap participants"
        );
    }
    for (key, row) in selection.strips.iter().zip(&plan.rows) {
        let mut seen = HashSet::new();
        ensure!(
            row.key == *key
                && row.members.contains(key)
                && row.before.tap.as_ref().is_some_and(|s| !s.is_empty())
                && (0.0..=1.0).contains(&row.before.normalized)
                && row.before.level_db.is_none_or(f32::is_finite)
                && row.before.pan.is_none_or(f32::is_finite)
                && row.blocked.is_none_or(|reason| !reason.is_empty()),
            "Invalid tap review"
        );
        if row.blocked.is_none() {
            for output in &dest.members {
                destination(caps, output, row.tap)?;
            }
        }
        for member in &row.members {
            ensure!(
                seen.insert(member)
                    && plan.rows.iter().any(|peer| peer.key == *member
                        && peer.members == row.members
                        && peer.tap == row.tap
                        && peer.blocked == row.blocked),
                "Incomplete tap scope"
            );
        }
    }
    let changes = plan.writes().count();
    ensure!(
        changes == 0 || caps.live || dest.muted == Some(true) || caps.destination_mute,
        "Mute the destination first"
    );
    Ok(changes)
}

impl Engine {
    fn tap_access(
        &self,
        writer: &str,
        selection: &Selection,
        caps: &Capabilities,
        plan: Option<&Plan>,
        locks: &ReviewedLocks,
    ) -> Result<()> {
        locks.monitor_link(self)?;
        let policy = self.policy_of(writer);
        let admit = |key: &str| -> Result<StripId> {
            let strip = StripId(self.resolve_strip(0, Some(key))?);
            ensure!(
                self.active_strip_key(strip.0).as_deref() == Some(key),
                "Tap participant changed"
            );
            policy.allow_strip(strip)?;
            locks.check(self, writer, strip, key)?;
            Ok(strip)
        };
        // Mixes that share the tap change with it.
        let mix = destination(caps, &selection.destination, selection.tap)?;
        for key in &mix.also {
            admit(key)?;
        }
        if let Some(plan) = plan {
            let will_mute = plan.destination.muted == Some(false) && plan.writes().next().is_some();
            for key in &plan.destination.members {
                let strip = admit(key)?;
                if will_mute {
                    allow_destination_mute(&policy, strip, || self.active_drv().topology())?;
                }
            }
            for row in &plan.rows {
                let strip = admit(&row.key)?;
                if row.changes(plan.tap) {
                    policy.allow_direct_edit(strip, || self.active_drv().topology())?;
                }
            }
        } else {
            admit(&selection.destination)?;
            for key in &selection.strips {
                admit(key)?;
            }
        }
        Ok(())
    }

    /// A single physical write may span several inputs and output legs.
    /// Resolve every field against the active provider before authorizing it.
    fn tap_expected(
        &self,
        driver: &str,
        caps: &Capabilities,
        plan: &Plan,
    ) -> Result<receipts::Expected> {
        let provider = self.drv(driver);
        let dropped = self.param_dropped.read().unwrap();
        let mut fields = Vec::new();
        for key in &plan.destination.members {
            let entry = destination(caps, key, plan.tap)?;
            let field = &entry.field;
            let Some(("send", slot, "tap")) = openfader_core::access::send_field(field) else {
                anyhow::bail!("Invalid tap field");
            };
            ensure!(
                provider.capabilities().contains(&field.as_str())
                    && provider.send_destination(slot).is_some_and(|target| {
                        target.key == *key || entry.also.contains(&target.key)
                    })
                    && !dropped.contains(&(driver.to_owned(), field.clone()))
                    && self.registry(driver).find(field).is_some(),
                "Tap field unavailable"
            );
            // The sides of a stereo mix can share one field.
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        let lead = fields.first().ok_or_else(|| anyhow!("Missing tap field"))?;
        let mut observations = HashMap::new();
        for row in plan.writes() {
            let owner = (row.key.clone(), (*lead).clone());
            for key in &row.members {
                for &field in &fields {
                    ensure!(
                        observations
                            .insert(
                                (key.clone(), field.clone()),
                                (owner.clone(), f32::from(plan.tap))
                            )
                            .is_none(),
                        "Duplicate tap scope"
                    );
                }
            }
        }
        Ok(receipts::Expected { observations })
    }

    async fn run_tap_batch(
        &self,
        req: &Request,
        writer: &str,
        progress: &mut CopyProgress,
        attempted: &mut bool,
    ) -> Result<Value> {
        ensure!(
            !req.request_id.is_empty()
                && req.request_id.len() <= 128
                && req.driver.len() <= 128
                && req.destination.as_ref().is_none_or(|k| k.len() <= 128)
                && req
                    .preview_id
                    .as_ref()
                    .is_none_or(|id| !id.is_empty() && id.len() <= 128)
                && (req.operation == "apply"
                    || (req.preview_id.is_none() && req.mute_destination.is_none())),
            "Invalid send tap request"
        );
        let session = || self.mix_session(&req.driver, req.epoch, writer);
        session()?;
        let driver = self.drv(&req.driver);
        let Some(caps) = driver.send_tap_batch_capabilities() else {
            return Ok(json!({"status":"unsupported","message":"Batch send taps unavailable"}));
        };
        if req.operation == "inspect" {
            ensure!(
                req.destination.is_none() && req.strips.is_none() && req.tap.is_none(),
                "Unexpected tap selection"
            );
            return Ok(json!({"status":"available","capabilities":caps}));
        }
        let mut sessions = self
            .mix_copies
            .try_lock()
            .map_err(|_| anyhow!("Another monitor operation is active"))?;
        sessions.copies.remove(writer);
        sessions.taps.retain(|client, p| {
            p.epoch == req.epoch
                && p.created.elapsed() < PREVIEW_LIFETIME
                && self.has_client(client)
        });
        let pending = sessions.taps.remove(writer);
        let selection = selection(req, &caps)?;
        let revision = self
            .client_policy_revision(writer)
            .ok_or_else(|| anyhow!("Client disconnected"))?;
        let locks = if req.operation == "apply" {
            pending
                .as_ref()
                .ok_or_else(|| anyhow!("Review expired or already used"))?
                .locks
                .clone()
        } else {
            ReviewedLocks::capture(self)
        };
        let access = |plan: Option<&Plan>| -> Result<()> {
            session()?;
            self.tap_access(writer, &selection, &caps, plan, &locks)?;
            ensure!(
                self.client_policy_revision(writer) == Some(revision),
                "Tap access changed"
            );
            Ok(())
        };
        access(None)?;
        match req.operation.as_str() {
            "preview" => {
                let review = driver
                    .send_tap_batch_preview(&selection, &|| access(None))
                    .await?;
                let changes = verify(&selection, &caps, &review.plan)?;
                let expected = self.tap_expected(&req.driver, &caps, &review.plan)?;
                access(Some(&review.plan))?;
                let id = if changes == 0 {
                    None
                } else {
                    let mut bytes = [0u8; 16];
                    getrandom::fill(&mut bytes).map_err(|_| anyhow!("Cannot create tap review"))?;
                    Some(STANDARD.encode(bytes))
                };
                let result = json!({"status":"preview","changes":changes,"preview_id":id,"plan":review.plan});
                if let Some(id) = id {
                    sessions.taps.insert(
                        writer.to_owned(),
                        Pending {
                            created: Instant::now(),
                            id,
                            epoch: req.epoch,
                            policy_revision: revision,
                            locks,
                            driver: req.driver.clone(),
                            selection,
                            capabilities: caps,
                            review,
                            expected,
                        },
                    );
                }
                Ok(result)
            }
            "apply" => {
                let pending = pending.ok_or_else(|| anyhow!("Tap review expired"))?;
                ensure!(
                    req.preview_id.as_ref() == Some(&pending.id)
                        && pending.selection == selection
                        && pending.policy_revision == revision
                        && pending.driver == req.driver
                        && pending.capabilities == caps,
                    "Tap review no longer matches"
                );
                let plan = &pending.review.plan;
                let changes = verify(&selection, &caps, plan)?;
                let current_fields = || -> Result<()> {
                    ensure!(
                        driver.send_tap_batch_capabilities().as_ref() == Some(&caps)
                            && pending.expected == self.tap_expected(&req.driver, &caps, plan)?,
                        "Tap fields changed. Review again."
                    );
                    Ok(())
                };
                current_fields()?;
                let mute = req.mute_destination.unwrap_or(false);
                ensure!(
                    changes > 0 && ready_to_change(caps.live, plan.destination.muted, mute),
                    "Review the destination mute first"
                );
                ensure!(
                    self.reserve_native_request(writer, req.epoch, &req.request_id),
                    "Duplicate or interrupted tap request"
                );
                let check = || {
                    ensure!(
                        self.native_access(writer, &req.driver, req.epoch, &req.request_id, false),
                        "Tap adjustment stopped"
                    );
                    access(Some(plan))
                };
                check()?;
                let _lane = self
                    .native_lane
                    .try_lock()
                    .map_err(|_| anyhow!("Another mixer operation is active"))?;
                let started = Instant::now();
                let outcome = driver
                    .send_tap_batch_apply(&selection, &pending.review, mute, &check, progress)
                    .await;
                *attempted = outcome.is_ok()
                    || progress.mute_attempted
                    || progress.sends.attempted > 0
                    || progress.sends.confirmed > 0
                    || !progress.sends.readbacks.is_empty()
                    || progress.sends.pending.is_some()
                    || progress.mute_observed.is_some();
                let evidence = (|| -> Result<()> {
                    access(Some(plan))?;
                    current_fields()?;
                    pending.expected.validate(
                        progress,
                        started,
                        outcome.is_ok(),
                        (!caps.live).then_some(mute),
                    )?;
                    self.publish_batch(&plan.destination.members, progress)
                })();
                if evidence.is_err() {
                    progress.sends.confirmed = 0;
                    progress.sends.readbacks.clear();
                    progress.sends.pending = None;
                }
                let result = evidence.and(outcome).and_then(|()| check());
                if *attempted && result.is_err() && self.monitor_reads_ready(&req.driver, req.epoch) {
                    self.repair_batch(&req.driver, &plan.destination.members, &pending.expected);
                }
                result?;
                Ok(json!({"status":"verified","progress":progress}))
            }
            _ => anyhow::bail!("Unknown send tap operation"),
        }
    }

    pub(in super::super) async fn apply_send_tap_batch(&self, req: Request, writer: &str) -> Event {
        let mut progress = CopyProgress::default();
        let mut attempted = false;
        let outcome = self
            .run_tap_batch(&req, writer, &mut progress, &mut attempted)
            .await;
        if attempted {
            self.note_write(writer);
            self.touch_holder_locks(writer);
        }
        let result = outcome.unwrap_or_else(|error| {
            progress.destination_muted = None;
            let status = if attempted { "uncertain" } else { "rejected" };
            json!({"status":status, "message":error.to_string(), "progress":progress})
        });
        Event::SendTapBatchResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
