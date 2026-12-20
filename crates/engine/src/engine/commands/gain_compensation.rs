//! Explicit, one-use gain compensation. Listening to an engine event,
//! changing a scene or reconnecting can never trigger an adjustment.
mod levels;
use super::mix_copy::ReviewedLocks;
use super::*;
use crate::{drivers::PreparedGainCompensation, protocol::GainCompensationCommand as Request};
use anyhow::{ensure, Context, Result};
use openfader_core::gain_compensation::{Preview, Progress};

const LIFETIME: Duration = Duration::from_secs(45);

#[derive(Default)]
pub(crate) struct GainReviews(std::sync::Mutex<HashMap<String, Pending>>);

struct Pending {
    request: Request,
    owner: mpsc::WeakUnboundedSender<SharedEvent>,
    id: String,
    created: Instant,
    revision: u64,
    locks: ReviewedLocks,
    preview: Preview,
    review: Option<Box<dyn PreparedGainCompensation>>,
    interrupted: bool,
}

impl Request {
    pub fn cancels(&self, active: &Self) -> bool {
        self.operation == "cancel"
            && active.operation == "apply"
            && self.driver == active.driver
            && self.epoch == active.epoch
            && self.key == active.key
            && self.field == active.field
            && self.preview_id.is_some()
            && self.preview_id == active.preview_id
            && self.delta_db.is_none()
            && !self.request_id.is_empty()
            && self.request_id.len() <= 128
    }
}

impl Pending {
    fn matches(&self, req: &Request) -> bool {
        req.preview_id.as_ref() == Some(&self.id)
            && req.driver == self.request.driver
            && req.epoch == self.request.epoch
            && req.key == self.request.key
            && req.field == self.request.field
    }
}

impl GainReviews {
    pub(crate) fn revoke(&self, writer: &str) {
        self.0.lock().unwrap().remove(writer);
    }

    pub(crate) fn expire(&self, epoch: u64) {
        self.0
            .lock()
            .unwrap()
            .retain(|_, p| p.request.epoch == epoch && p.created.elapsed() < LIFETIME);
    }

    pub(super) fn interrupt(&self, writer: &str, req: &Request) {
        if let Some(p) = self
            .0
            .lock()
            .unwrap()
            .get_mut(writer)
            .filter(|p| p.matches(req))
        {
            p.interrupted = true;
        }
    }
}

impl Engine {
    pub(super) async fn apply_gain_compensation(
        &self,
        req: Request,
        writer: &str,
        revision: u64,
    ) -> Event {
        let mut progress = Progress::default();
        let mut reliable = true;
        let mut plan = None;
        let result: Result<Value> = async {
            ensure!(
                !req.request_id.is_empty()
                    && req.request_id.len() <= 128
                    && req.driver.len() <= 128
                    && req.operation.len() <= 20
                    && req
                        .field
                        .as_ref()
                        .is_none_or(|s| !s.is_empty() && s.len() <= 128)
                    && req.key.as_ref().is_none_or(|k| k.len() <= 128)
                    && req.preview_id.as_ref().is_none_or(|id| id.len() <= 128),
                "Invalid gain review"
            );
            let owner = self
                .clients
                .read()
                .unwrap()
                .get(writer)
                .map(|c| c.mailbox.downgrade())
                .context("Client changed")?;
            let own = |other: &mpsc::WeakUnboundedSender<SharedEvent>| {
                owner
                    .upgrade()
                    .zip(other.upgrade())
                    .is_some_and(|(a, b)| !a.is_closed() && a.same_channel(&b))
            };
            let session = || -> Result<()> {
                // Re-attaching the same client name may restart its policy
                // revision. Bind the review to the original mailbox too.
                let current_owner = self.clients.read().unwrap().get(writer).is_some_and(|c| {
                    owner
                        .upgrade()
                        .is_some_and(|m| !m.is_closed() && m.same_channel(&c.mailbox))
                        && self.policy_revisions.read().unwrap().get(writer) == Some(&revision)
                });
                ensure!(
                    current_owner && self.active_driver() == req.driver
                        && self.connection_gen.load(Ordering::Acquire) == req.epoch
                        // Capability discovery uses provider metadata only.
                        // Preview and apply still require completed hydration.
                        && (req.operation == "capabilities"
                            || self.hydrating.load(Ordering::Acquire) == 0)
                        && !self.reads_suspended.load(Ordering::Acquire)
                        && !self.offline.read().unwrap().active
                        && self.link.read().unwrap().state == "connected",
                    "Session or access changed"
                );
                Ok(())
            };
            session()?;
            let driver = self.drv(&req.driver);
            let policy = self.policy_of(writer);
            let resolve = |key: &str| -> Result<StripId> {
                let index = self.resolve_strip(0, Some(key))?;
                ensure!(
                    self.active_strip_key(index).as_deref() == Some(key),
                    "Strip changed"
                );
                policy.allow_strip(StripId(index))?;
                Ok(StripId(index))
            };
            let targets = driver.gain_compensation_targets();
            let available = |e: &crate::drivers::GainEligibility| {
                let dropped = self.param_dropped.read().unwrap();
                [e.field, e.source_field].iter().all(|&id| {
                    !id.is_empty()
                        && driver.capabilities().contains(&id)
                        && !dropped.contains(&(req.driver.clone(), id.to_owned()))
                })
            };
            if req.operation == "capabilities"
                && req.field.is_none()
                && req.all_monitors.is_none()
                && req.key.is_none()
                && req.preview_id.is_none()
                && req.delta_db.is_none()
            {
                let eligible: Vec<_> = targets
                    .iter()
                    .filter(|key| {
                        resolve(key).is_ok_and(|strip| {
                            policy
                                .allow_direct_edit(strip, || driver.topology())
                                .is_ok()
                        })
                    })
                    .collect();
                if eligible.is_empty() {
                    return Ok(json!({"status":"unavailable","targets":eligible,
                        "message":"Gain compensation unavailable"}));
                }
                let alternatives = if policy.allow_shared_change().is_ok() {
                    driver
                        .gain_alternatives()
                        .into_iter()
                        .filter(available)
                        .collect()
                } else {
                    Vec::new()
                };
                session()?;
                return Ok(json!({
                    "status":"available", "targets":eligible,
                    "eligibility":driver.gain_eligibility(), "alternatives":alternatives,
                }));
            }
            let key = req.key.as_deref().context("Select an input")?;
            ensure!(
                targets.iter().any(|k| k == key),
                "Gain compensation unavailable"
            );
            let strip = resolve(key)?;
            if req.operation == "cancel" && req.delta_db.is_none() {
                let mut pending = self.gain_reviews.0.lock().unwrap();
                ensure!(
                    pending
                        .get(writer)
                        .is_some_and(|p| p.matches(&req) && own(&p.owner)),
                    "Review expired"
                );
                pending.remove(writer);
                return Ok(json!({"status":"cancelled"}));
            }
            let alternative = req
                .field
                .as_deref()
                .map(|field| {
                    policy.allow_shared_change()?;
                    driver
                        .gain_alternatives()
                        .into_iter()
                        .find(|e| e.field == field)
                        .context("Input control unavailable")
                })
                .transpose()?;
            let _lane = self.native_lane.try_lock().context("Mixer busy")?;
            let access = |locks: &ReviewedLocks, preview: Option<&Preview>| -> Result<()> {
                session()?;
                ensure!(resolve(key)? == strip, "Input changed");
                ensure!(
                    alternative.as_ref().is_none_or(available),
                    "Input control unavailable"
                );
                policy.allow_direct_edit(strip, || driver.topology())?;
                locks.check(self, writer, strip, key)?;
                if let Some(p) = preview {
                    for monitor in p.monitors() {
                        for bus in &monitor.members {
                            locks.check(self, writer, resolve(bus)?, bus)?;
                        }
                        policy.allow_fader(strip, driver.send_level_position(monitor.send_db)?)?;
                    }
                    let dropped = self.param_dropped.read().unwrap();
                    ensure!(
                        std::iter::once(&p.field)
                            .chain(p.monitors().flat_map(|m| &m.send_fields))
                            .all(|id| !dropped.contains(&(req.driver.clone(), id.clone()))),
                        "Gain control unavailable"
                    );
                }
                Ok(())
            };
            if req.operation == "preview" && req.preview_id.is_none() && req.delta_db.is_none() {
                self.gain_reviews.revoke(writer);
                let locks = ReviewedLocks::capture(self);
                let created = Instant::now();
                let check = || access(&locks, None);
                check()?;
                let review = driver
                    .clone()
                    .prepare_gain_compensation(
                        strip,
                        req.field.as_deref(),
                        req.all_monitors == Some(true),
                        &check,
                    )
                    .await?;
                let mut preview = review.preview().clone();
                self.gain_fields(&req, strip, &preview)?;
                access(&locks, Some(&preview))?;
                let levels = preview.monitors().map(|m| m.send_db).collect::<Vec<_>>();
                preview.deltas_db.retain(|delta| {
                    delta.is_finite()
                        && *delta != 0.0
                        && (preview.trim_db + delta).is_finite()
                        && levels.iter().all(|db| {
                            driver
                                .send_level_position(db - delta)
                                .is_ok_and(|level| policy.allow_fader(strip, level).is_ok())
                        })
                });
                ensure!(!preview.deltas_db.is_empty(), "No permitted monitor step");
                let mut bytes = [0u8; 16];
                getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Cannot issue review"))?;
                let id = STANDARD.encode(bytes);
                let valid_for = LIFETIME
                    .checked_sub(created.elapsed())
                    .context("Review expired")?;
                let response = json!({"status":"preview","preview_id":id,"preview":preview,
                    "valid_for_ms":valid_for.as_millis()});
                let mut pending = self.gain_reviews.0.lock().unwrap();
                session()?;
                pending.insert(
                    writer.to_owned(),
                    Pending {
                        request: req.clone(),
                        owner: owner.clone(),
                        id,
                        created,
                        revision,
                        locks,
                        preview,
                        review: Some(review),
                        interrupted: false,
                    },
                );
                return Ok(response);
            }
            ensure!(req.operation == "apply", "Invalid gain operation");
            let (review, locks, preview, delta) = {
                let mut pending = self.gain_reviews.0.lock().unwrap();
                let p = pending
                    .get_mut(writer)
                    .filter(|p| p.matches(&req) && own(&p.owner))
                    .context("Review expired")?;
                let review = p.review.take().context("Review already used")?;
                ensure!(
                    !p.interrupted
                        && p.revision == revision
                        && p.request.all_monitors == req.all_monitors
                        && p.created.elapsed() < LIFETIME,
                    "Review changed or expired"
                );
                let delta = p
                    .preview
                    .deltas_db
                    .iter()
                    .copied()
                    .find(|v| Some(f64::from(*v)) == req.delta_db)
                    .context("Choose a reviewed step")?;
                (review, p.locks.clone(), p.preview.clone(), delta)
            };
            self.gain_fields(&req, strip, &preview)?;
            let check = || -> Result<()> {
                access(&locks, Some(&preview))?;
                for monitor in preview.monitors() {
                    policy
                        .allow_fader(strip, driver.send_level_position(monitor.send_db - delta)?)?;
                }
                ensure!(
                    self.gain_reviews
                        .0
                        .lock()
                        .unwrap()
                        .get(writer)
                        .is_some_and(|p| p.matches(&req)
                            && own(&p.owner)
                            && !p.interrupted
                            && p.created.elapsed() < LIFETIME
                            && p.review.is_none()),
                    "Gain move interrupted"
                );
                Ok(())
            };
            check()?;
            plan = Some(preview.clone());
            let started = Instant::now();
            let outcome = review.apply(delta, &check, &mut progress).await;
            if progress.attempted > 0 {
                self.note_write(writer);
                self.touch_holder_locks(writer);
                if self.connection_gen.load(Ordering::Acquire) == req.epoch {
                    self.queue_strip_repair(strip.0);
                }
            }
            reliable = false;
            let reads = levels::verified(
                &preview,
                key,
                delta,
                &mut progress,
                started,
                outcome.is_ok(),
            )?;
            // A physical source can be repatched after its first receipt.
            // Repair an interrupted group without publishing earlier levels
            // as current values for a potentially different source.
            if alternative.is_some() && outcome.is_ok() {
                check()?;
            }
            if !reads.readbacks.is_empty() && (alternative.is_none() || outcome.is_ok()) {
                ensure!(
                    self.connection_gen.load(Ordering::Acquire) == req.epoch
                        && self.active_driver() == req.driver,
                    "Mixer changed"
                );
                self.publish_sends(&reads, &[], None)?;
            }
            reliable = true;
            outcome?;
            check()?;
            Ok(json!({"status":"confirmed","preview":preview,"delta_db":delta,"progress":progress}))
        }
        .await;
        // A late Stop cannot claim to cancel an already completed move.
        // Keep a read-ahead interrupt until its ordered acknowledgement.
        if req.operation == "apply" {
            let mut pending = self.gain_reviews.0.lock().unwrap();
            if pending
                .get(writer)
                .is_some_and(|p| p.matches(&req) && p.review.is_none() && !p.interrupted)
            {
                pending.remove(writer);
            }
        }
        let result = result.unwrap_or_else(|error| {
            // Never attest to an untrusted or superseded observation.
            if !reliable {
                return json!({"status":"uncertain","message":"Verify mixer levels",
                    "preview":plan,"delta_db":req.delta_db,"progress":null});
            }
            let status = if progress.attempted == 0 {
                "refused"
            } else if progress.pending.is_some() {
                "uncertain"
            } else {
                "interrupted"
            };
            json!({"status":status, "message":error.to_string(), "preview":plan,
                "delta_db":req.delta_db, "progress":progress})
        });
        Event::GainCompensationResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            key: req.key,
            operation: req.operation,
            result,
        }
    }
}
