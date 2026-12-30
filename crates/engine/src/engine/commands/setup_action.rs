//! Reviewed changes to setup the whole mixer shares. The provider decides
//! what an action does; the engine holds the review until it is applied once.
use super::mix_copy::ReviewedLocks;
use super::*;
use crate::protocol::SetupActionCommand;
use anyhow::{ensure, Context};
use openfader_core::setup_action::{PreparedSetup, SetupField, SetupReview};

const LIFETIME: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct SetupActions {
    lane: Mutex<()>,
    pending: std::sync::Mutex<HashMap<String, Pending>>,
}

impl SetupActions {
    pub(crate) fn revoke(&self, writer: &str) {
        self.pending.lock().unwrap().remove(writer);
    }
    pub(crate) fn expire(&self, epoch: u64) {
        self.pending
            .lock()
            .unwrap()
            .retain(|_, p| p.epoch == epoch && p.created.elapsed() < LIFETIME);
    }
}

struct Pending {
    id: String,
    request_id: String,
    driver: String,
    epoch: u64,
    action: String,
    created: Instant,
    revision: u64,
    locks: ReviewedLocks,
    review: Box<dyn PreparedSetup>,
}

#[derive(Default)]
struct Reply {
    message: String,
    fields: Vec<SetupField>,
    review: Option<SetupReview>,
    preview_id: Option<String>,
}

impl Engine {
    pub(super) async fn apply_setup_action(
        &self,
        req: SetupActionCommand,
        writer: &str,
        revision: u64,
    ) -> Event {
        let mut attempted = false;
        let mut reply = Reply::default();
        let result = self
            .run_setup_action(&req, writer, revision, &mut attempted, &mut reply)
            .await;
        if attempted {
            self.note_write(writer);
            self.touch_holder_locks(writer);
            if result.is_err() && self.connection_gen.load(Ordering::Acquire) == req.epoch {
                self.refresh_after_setup(&req.driver);
            }
        }
        let status = match result {
            Ok(status) => status,
            Err(e) => {
                reply.message = e.to_string();
                if attempted {
                    "uncertain"
                } else {
                    "refused"
                }
            }
        };
        Event::SetupActionResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            action: req.action,
            operation: req.operation,
            status: status.to_owned(),
            message: reply.message,
            fields: reply.fields,
            review: reply.review,
            preview_id: reply.preview_id,
        }
    }

    fn refresh_after_setup(&self, driver: &str) {
        self.routing_dirty.store(true, Ordering::Release);
        self.request_destination_refresh();
        for strip in 0..self.driver_strips(driver) as u16 {
            self.queue_strip_repair(strip);
        }
    }

    async fn run_setup_action(
        &self,
        req: &SetupActionCommand,
        writer: &str,
        revision: u64,
        attempted: &mut bool,
        reply: &mut Reply,
    ) -> anyhow::Result<&'static str> {
        ensure!(
            !req.request_id.is_empty()
                && [&req.request_id, &req.driver, &req.action]
                    .into_iter()
                    .chain(&req.preview_id)
                    .all(|text| text.len() <= 128)
                && req.values.len() <= 16
                && req
                    .values
                    .iter()
                    .all(|(k, v)| k.len() <= 64 && v.len() <= 256),
            "Invalid setup request"
        );
        let session = || {
            ensure!(
                self.client_policy_revision(writer) == Some(revision)
                    && self.active_driver() == req.driver
                    && self.connection_gen.load(Ordering::Acquire) == req.epoch
                    && !self.offline.read().unwrap().active
                    && !self.reads_suspended.load(Ordering::Acquire)
                    && self.hydrating.load(Ordering::Acquire) == 0
                    && self.link.read().unwrap().state == "connected",
                "Session changed or not ready"
            );
            Ok::<_, anyhow::Error>(())
        };
        session()?;
        let drv = self.drv(&req.driver);
        let action = drv
            .setup_actions()
            .into_iter()
            .find(|a| a.id == req.action)
            .context("Setup action unavailable")?;
        if let Some(reason) = action.unavailable {
            anyhow::bail!(reason);
        }
        let _busy = self
            .setup_actions
            .lane
            .try_lock()
            .context("Another setup change is busy")?;
        // Consume once even if a later check refuses or dispatch times out.
        let pending = self.setup_actions.pending.lock().unwrap().remove(writer);
        let pending = if req.operation == "apply" {
            let p = pending.context("Review the change again")?;
            ensure!(
                p.created.elapsed() < LIFETIME
                    && p.revision == revision
                    && p.epoch == req.epoch
                    && p.driver == req.driver
                    && p.action == req.action
                    && req.preview_id.as_ref() == Some(&p.id)
                    && req.values.is_empty()
                    && p.request_id != req.request_id,
                "Setup review changed. Review again."
            );
            Some(p)
        } else {
            // A key travels only with the confirmed change.
            ensure!(
                req.preview_id.is_none() && req.secret.is_none(),
                "Invalid setup request"
            );
            None
        };
        let (locks, created) = match &pending {
            Some(p) => (p.locks.clone(), p.created),
            None => (ReviewedLocks::capture(self), Instant::now()),
        };
        // Every action can reach any strip, so it needs the whole mixer.
        let topology = drv.topology();
        let roster = (0..drv.strip_count())
            .map(|index| {
                openfader_core::strip_key_for_index(&topology, index)
                    .and_then(|key| Some((StripId(u16::try_from(index).ok()?), key)))
            })
            .collect::<Option<Vec<_>>>()
            .context("Complete mixer scope unavailable")?;
        ensure!(!roster.is_empty(), "Complete mixer scope unavailable");
        let policy = self.policy_of(writer);
        let check = || -> anyhow::Result<()> {
            session()?;
            ensure!(created.elapsed() < LIFETIME, "Review the change again");
            policy.allow_master()?;
            policy.allow_master_fader(1.0)?;
            for (strip, key) in &roster {
                policy.allow_assign(*strip)?;
                policy.allow_rename(*strip)?;
                policy.allow_fader(*strip, 1.0)?;
                policy.allow_mute(*strip)?;
                locks.check(self, writer, *strip, key)?;
            }
            Ok(())
        };
        let allowed = || check().is_ok();
        check()?;
        match req.operation.as_str() {
            "read" => {
                reply.fields = drv.read_setup(&req.action).await?;
                check()?;
                Ok("read")
            }
            "preview" => {
                let review = drv
                    .clone()
                    .prepare_setup(&req.action, &req.values, &allowed)
                    .await?;
                check()?;
                let mut token = [0u8; 16];
                getrandom::fill(&mut token)
                    .map_err(|_| anyhow::anyhow!("Setup review unavailable"))?;
                let id = STANDARD.encode(token);
                reply.review = Some(review.review().clone());
                reply.preview_id = Some(id.clone());
                let mut sessions = self.setup_actions.pending.lock().unwrap();
                // Detach cannot be followed by a stale insert.
                session()?;
                sessions.insert(
                    writer.to_owned(),
                    Pending {
                        id,
                        request_id: req.request_id.clone(),
                        driver: req.driver.clone(),
                        epoch: req.epoch,
                        action: req.action.clone(),
                        created,
                        revision,
                        locks,
                        review,
                    },
                );
                Ok("preview")
            }
            "apply" => {
                let review = pending.context("Review the change again")?.review;
                let _lane = crate::engine::turn(&self.native_lane).await.context("Mixer is busy")?;
                check()?;
                let receipt = review
                    .apply(req.secret.clone(), &allowed, attempted)
                    .await?;
                ensure!(*attempted, "Setup change was not sent");
                reply.message = receipt.message;
                for read in receipt.updates {
                    self.apply_received(
                        read.strip.0,
                        &read.param,
                        &read.value,
                        read.received_at,
                        None,
                    );
                }
                if receipt.reread {
                    self.repair_dirty.store(true, Ordering::Release);
                    self.refresh_after_setup(&req.driver);
                }
                Ok(if receipt.confirmed {
                    "confirmed"
                } else {
                    "sent"
                })
            }
            _ => anyhow::bail!("Invalid setup operation"),
        }
    }
}
