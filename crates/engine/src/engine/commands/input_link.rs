//! A stereo pair is a shared edit. The provider determines what the desk
//! will copy, and must revalidate that exact review before a single write.
use super::mix_copy::ReviewedLocks;
use super::*;
use crate::{drivers::PreparedInputLink, protocol::InputLinkCommand};
use anyhow::{ensure, Context};

const LIFETIME: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct InputLinks {
    lane: Mutex<()>,
    pending: std::sync::Mutex<HashMap<String, Pending>>,
}

impl InputLinks {
    pub(crate) fn revoke(&self, writer: &str) {
        self.pending.lock().unwrap().remove(writer);
    }
    pub(crate) fn expire(&self, epoch: u64) {
        self.pending
            .lock()
            .unwrap()
            .retain(|_, p| p.request.epoch == epoch && p.created.elapsed() < LIFETIME);
    }
}

struct Pending {
    request: InputLinkCommand,
    id: String,
    created: Instant,
    revision: u64,
    locks: ReviewedLocks,
    review: Box<dyn PreparedInputLink>,
}

impl Engine {
    pub(super) async fn apply_input_link(
        &self,
        req: InputLinkCommand,
        writer: &str,
        revision: u64,
        out: &mut Vec<Event>,
    ) -> Event {
        let mut attempted = false;
        let mut members = Vec::new();
        let mut changes = Vec::new();
        let mut preview_id = None;
        let mut pair = Vec::new();
        let result: anyhow::Result<&str> = async {
            ensure!(
                !req.request_id.is_empty()
                    && req.request_id.len() <= 128
                    && req.key.len() <= 128
                    && req.driver.len() <= 128
                    && req.operation.len() <= 16
                    && req.preview_id.as_ref().is_none_or(|id| id.len() <= 128),
                "Invalid pair request"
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
            ensure!(drv.input_link_preview(), "Stereo pair review unavailable");
            let strip = self.resolve_strip(0, Some(&req.key))?;
            ensure!(
                self.active_strip_key(strip).as_deref() == Some(&req.key),
                "Invalid input key"
            );
            let ids = drv
                .stereo_pairs()
                .into_iter()
                .find(|ids| ids.contains(&strip))
                .context("Input has no stereo pair")?;
            ensure!(ids[0] != ids[1], "Invalid stereo pair");
            pair = ids.map(StripId).to_vec();
            let _busy = self
                .input_links
                .lane
                .try_lock()
                .context("Another pair is busy")?;
            // Consume once even if a later check refuses or dispatch times out.
            // Never hold the pending map while waiting on the network.
            let pending = self.input_links.pending.lock().unwrap().remove(writer);
            let (locks, created) = match req.operation.as_str() {
                "preview" if req.preview_id.is_none() => {
                    (ReviewedLocks::capture(self), Instant::now())
                }
                "apply" => {
                    let p = pending.as_ref().context("Review the pair again")?;
                    ensure!(
                        p.created.elapsed() < LIFETIME
                            && p.revision == revision
                            && p.request.epoch == req.epoch
                            && req.preview_id.as_ref() == Some(&p.id)
                            && p.request.driver == req.driver
                            && p.request.key == req.key
                            && p.request.linked == req.linked
                            && p.request.request_id != req.request_id,
                        "Pair review changed"
                    );
                    (p.locks.clone(), p.created)
                }
                _ => anyhow::bail!("Invalid pair operation"),
            };
            let policy = self.policy_of(writer);
            let keys = pair
                .iter()
                .map(|id| self.active_strip_key(id.0).context("Missing input"))
                .collect::<anyhow::Result<Vec<_>>>()?;
            let check = |actual: &[StripId]| {
                session()?;
                ensure!(
                    created.elapsed() < LIFETIME
                        && actual == pair
                        && drv.input_link_preview()
                        && drv.stereo_pairs().contains(&ids),
                    "Review the pair again"
                );
                for (&member, key) in pair.iter().zip(&keys) {
                    ensure!(
                        self.active_strip_key(member.0).as_ref() == Some(key),
                        "Input identity changed"
                    );
                    policy.allow_direct_edit(member, || self.driver_topology(&req.driver))?;
                    policy.allow_assign(member)?;
                    if req.linked {
                        policy.allow_rename(member)?;
                        policy.allow_fader(member, 1.0)?;
                        policy.allow_mute(member)?;
                    }
                    locks.check(self, writer, member, key)?;
                }
                Ok(())
            };
            check(&pair)?;
            members = keys.clone();
            if req.operation == "preview" {
                let review = drv
                    .clone()
                    .prepare_input_link(StripId(strip), req.linked, &check)
                    .await?;
                check(review.members())?;
                changes = review.changes();
                ensure!(
                    changes.iter().all(|c| members.contains(&c.key)
                        && !c.field.is_empty()
                        && !c.label.is_empty()),
                    "Invalid pair preview"
                );
                let mut token = [0u8; 16];
                getrandom::fill(&mut token)
                    .map_err(|_| anyhow::anyhow!("Pair review unavailable"))?;
                let id = STANDARD.encode(token);
                preview_id = Some(id.clone());
                let mut sessions = self.input_links.pending.lock().unwrap();
                // A client may detach during the last read. Check after taking
                // the map lock so detach cannot be followed by a stale insert.
                session()?;
                sessions.insert(
                    writer.to_owned(),
                    Pending {
                        id,
                        request: req.clone(),
                        created,
                        revision,
                        locks,
                        review,
                    },
                );
                return Ok("preview");
            }
            let review = pending.context("Review the pair again")?.review;
            let _lane = crate::engine::turn(&self.native_lane).await.context("Mixer is busy")?;
            check(review.members())?;
            changes = review.changes();
            let reads = review.apply(&check, &mut attempted).await?;
            check(&pair)?;
            ensure!(
                attempted
                    && pair.iter().all(|id| reads.iter().any(|r| r.strip == *id
                        && r.param == "link"
                        && r.value == ParamValue::Bool(req.linked)))
                    && reads.iter().all(|r| pair.contains(&r.strip)),
                "Check both inputs"
            );
            for read in reads {
                self.apply_received(
                    read.strip.0,
                    &read.param,
                    &read.value,
                    read.received_at,
                    None,
                );
                // apply_received publishes canonical values and typed groups.
                // Attribute the link itself explicitly to this writer.
                if read.param != "link" {
                    continue;
                }
                out.push(Event::Param {
                    ch: read.strip.0,
                    field: read.param,
                    value: param_value_json(&read.value),
                    by: Some(writer.into()),
                    key: self.active_strip_key(read.strip.0),
                    authority: Some("verified".into()),
                });
            }
            Ok("confirmed")
        }
        .await;
        if attempted {
            self.note_write(writer);
            self.touch_holder_locks(writer);
            if self.connection_gen.load(Ordering::Acquire) == req.epoch {
                self.routing_dirty.store(true, Ordering::Release);
                for member in pair {
                    self.queue_strip_repair(member.0);
                }
            }
        }
        let (status, message) = match result {
            Ok(status) => (status, String::new()),
            Err(e) => (
                if attempted { "uncertain" } else { "refused" },
                e.to_string(),
            ),
        };
        Event::InputLinkResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            key: req.key,
            linked: req.linked,
            operation: req.operation,
            status: status.to_owned(),
            message,
            members,
            changes,
            preview_id,
        }
    }
}
