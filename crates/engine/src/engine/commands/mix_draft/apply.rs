//! A compare never authorizes a document. Only explicitly selected,
//! conflict-free proposals may advance through the private provider plan.
use super::*;
use crate::{drivers::PreparedMixDraft, protocol::MixDraftField};
use anyhow::ensure;
use openfader_core::ParamUpdate;

const LIFETIME: Duration = Duration::from_secs(30);
const RUN: Duration = Duration::from_secs(20);
const REVIEW: &str = "Compare again";
const SELECT: &str = "Select complete input changes";

struct Proposal {
    key: String,
    strip: StripId,
    desired: Setting,
}

impl Proposal {
    fn matches(&self, field: &MixDraftField) -> bool {
        self.key == field.key && self.desired.control().field() == field.field
    }

    fn accepts(&self, receipt: &ParamUpdate, sent: Instant) -> bool {
        receipt.strip == self.strip
            && receipt.param == self.desired.control().field()
            && receipt.value == self.desired.parameter()
            && sent <= receipt.received_at
            && receipt.received_at <= Instant::now()
    }
}

pub(super) struct Review {
    id: String,
    created: Instant,
    capture: Arc<Capture>,
    proposals: Vec<Proposal>,
    stopped: Arc<AtomicBool>,
    ready: Option<Box<dyn PreparedMixDraft>>,
}

pub(super) async fn prepare(
    driver: Arc<dyn DynDriver>,
    capture: &Arc<Capture>,
    edits: &[Edit<'_>],
    rows: &HashMap<StripId, (Option<u64>, Row)>,
    check: openfader_core::mix_copy::Check<'_>,
) -> Option<Review> {
    let mut proposals = Vec::new();
    let mut inputs = Vec::new();
    let mut seen = HashSet::new();
    for edit in edits {
        let base = capture.rows[&edit.strip].as_ref().ok()?;
        let (revision, live) = &rows[&edit.strip];
        match edit.status(base, live.as_ref().ok()?) {
            "proposed" => {}
            "matched" | "unchanged" => continue,
            _ => return None,
        }
        if seen.insert(edit.strip) {
            if revision.is_none() || *revision != driver.mix_draft_revision(edit.strip) {
                return None;
            }
            inputs.push((edit.strip, base.clone()));
        }
        proposals.push(Proposal {
            key: edit.key.into(),
            strip: edit.strip,
            desired: edit.desired.clone(),
        });
    }
    if proposals.is_empty() {
        return None;
    }
    check().ok()?;
    let prepared = driver.prepare_mix_draft(&inputs, check).await.ok()?;
    check().ok()?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).ok()?;
    Some(Review {
        id: STANDARD.encode(nonce),
        created: Instant::now(),
        capture: capture.clone(),
        proposals,
        stopped: Arc::default(),
        ready: Some(prepared),
    })
}

impl Request {
    pub fn cancels(&self, active: &Self) -> bool {
        self.operation == "cancel"
            && active.operation == "apply"
            && !self.request_id.is_empty()
            && self.request_id.len() <= 128
            && self.edits.is_none()
            && self.rebase.is_none()
            && self.selection.is_none()
            && self.driver == active.driver
            && self.epoch == active.epoch
            && self.capture_id.is_some()
            && self.capture_id == active.capture_id
            && self.review_id.is_some()
            && self.review_id == active.review_id
    }
}

impl Review {
    pub(super) fn issue(&self, response: &mut Value) {
        response["review_id"] = json!(self.id);
        response["valid_for_ms"] =
            json!(LIFETIME.saturating_sub(self.created.elapsed()).as_millis());
    }

    fn matches(&self, req: &Request) -> bool {
        req.review_id.as_ref() == Some(&self.id)
            && req.capture_id.as_ref() == Some(&self.capture.id)
            && self.capture.profile.driver == req.driver
            && self.capture.profile.epoch == req.epoch
    }

    fn select(&self, selection: &[MixDraftField]) -> Option<Vec<&Proposal>> {
        if selection.is_empty() || selection.len() > self.proposals.len() {
            return None;
        }
        let mut unique = HashSet::new();
        let mut chosen = Vec::new();
        for field in selection {
            let proposal = self.proposals.iter().find(|p| p.matches(field))?;
            if !unique.insert((proposal.strip, proposal.desired.control().field())) {
                return None;
            }
            chosen.push(proposal);
        }
        // Do not expose a pending fader with an isolated unmute or skip a
        // proposed protective mute. Other inputs may be left out explicitly.
        if self.proposals.iter().any(|p| {
            chosen.iter().any(|other| other.strip == p.strip)
                && !unique.contains(&(p.strip, p.desired.control().field()))
        }) {
            return None;
        }
        chosen.sort_by_key(|p| match p.desired {
            Setting::Mute(true) => 0,
            Setting::Fader(_) => 1,
            _ => 2,
        });
        Some(chosen)
    }
}

impl MixDrafts {
    pub(super) fn retire_unused_review(&self, writer: &str, request: Option<&Request>) {
        let mut reviews = self.reviews.lock().unwrap();
        // A claimed plan still needs its Stop handle and final receipts.
        if reviews
            .get(writer)
            .is_some_and(|r| r.ready.is_some() && request.is_none_or(|req| r.matches(req)))
        {
            reviews.remove(writer);
        }
    }

    pub(crate) fn expire(&self) {
        self.reviews.lock().unwrap().retain(|_, r| {
            r.created.elapsed()
                < if r.ready.is_some() {
                    LIFETIME
                } else {
                    LIFETIME + RUN
                }
        });
    }

    pub(in super::super) fn stop(&self, writer: &str, req: &Request) {
        if let Some(review) = self
            .reviews
            .lock()
            .unwrap()
            .get(writer)
            .filter(|r| r.matches(req))
        {
            review.stopped.store(true, Ordering::Release);
        }
    }
}

impl Engine {
    pub(in super::super) async fn apply_mix_draft(&self, req: Request, writer: &str, policy: u64) {
        let Some(mailbox) = self
            .clients
            .read()
            .unwrap()
            .get(writer)
            .map(|c| c.mailbox.downgrade())
        else {
            return;
        };
        let mut result = self.run_mix_draft(&req, writer, policy).await;
        let _sync = self.sync_state.lock().unwrap();
        let clients = self.clients.read().unwrap();
        let Some(client) = clients.get(writer) else {
            return;
        };
        if !mailbox
            .upgrade()
            .is_some_and(|m| m.same_channel(&client.mailbox))
        {
            return;
        }
        if result["verified"].as_u64().is_some_and(|n| n > 0)
            && (self.connection_generation() != req.epoch
                || self.active_driver() != req.driver
                || self.policy_revisions.read().unwrap().get(writer) != Some(&policy)
                || self.reads_suspended.load(Ordering::Acquire)
                || self.link.read().unwrap().state != "connected")
        {
            result = denied("unconfirmed", "Check mixer");
        }
        result["capture_id"] = json!(req.capture_id);
        result["review_id"] = json!(req.review_id);
        Self::push_to(
            client,
            SharedEvent::new(Event::MixDraftResult {
                request_id: req.request_id,
                driver: req.driver,
                epoch: req.epoch,
                operation: req.operation,
                result,
            }),
        );
        self.notify.notify_one();
    }

    async fn run_mix_draft(&self, req: &Request, writer: &str, policy: u64) -> Value {
        if req.request_id.is_empty()
            || req.request_id.len() > 128
            || req.edits.is_some()
            || req.rebase.is_some()
            || req.driver.len() > 128
            || req
                .review_id
                .as_ref()
                .is_none_or(|id| id.is_empty() || id.len() > 128)
            || req
                .capture_id
                .as_ref()
                .is_none_or(|id| id.is_empty() || id.len() > 128)
        {
            return denied("rejected", INVALID);
        }
        if req.operation == "cancel" {
            if req.selection.is_some() {
                return denied("rejected", INVALID);
            }
            let mut pending = self.mix_drafts.reviews.lock().unwrap();
            if pending.get(writer).is_none_or(|r| !r.matches(req)) {
                return denied("expired", REVIEW);
            }
            let review = pending.remove(writer).unwrap();
            review.stopped.store(true, Ordering::Release);
            return json!({"status":"cancelled"});
        }
        let Ok(_lane) = self.mix_drafts.reading.try_lock() else {
            self.mix_drafts.retire_unused_review(writer, Some(req));
            return denied("rejected", "Mixer busy");
        };
        // Take the provider once before validating the proposed selection.
        // The retained cancellation handle also covers a WebSocket Stop
        // delivered before the apply future is first polled.
        let mut review = {
            let mut pending = self.mix_drafts.reviews.lock().unwrap();
            let Some(r) = pending
                .get_mut(writer)
                .filter(|r| r.matches(req) && r.ready.is_some() && r.created.elapsed() < LIFETIME)
            else {
                return denied("expired", REVIEW);
            };
            Review {
                id: r.id.clone(),
                created: r.created,
                capture: r.capture.clone(),
                proposals: std::mem::take(&mut r.proposals),
                stopped: r.stopped.clone(),
                ready: r.ready.take(),
            }
        };
        let prepared = review.ready.take().unwrap();
        let result = match review.select(req.selection.as_deref().unwrap_or_default()) {
            None => denied("rejected", SELECT),
            Some(chosen) => {
                self.run_selected_draft(writer, policy, &review, prepared, &chosen)
                    .await
            }
        };
        let mut pending = self.mix_drafts.reviews.lock().unwrap();
        if pending
            .get(writer)
            .is_some_and(|r| r.matches(req) && !r.stopped.load(Ordering::Acquire))
        {
            pending.remove(writer);
        }
        result
    }

    async fn run_selected_draft(
        &self,
        writer: &str,
        policy: u64,
        review: &Review,
        mut provider: Box<dyn PreparedMixDraft>,
        chosen: &[&Proposal],
    ) -> Value {
        let started = Instant::now();
        let original = &review.capture.profile;
        let driver = self.active_drv();
        let current = || -> anyhow::Result<()> {
            ensure!(
                started.elapsed() < RUN
                    && self.mix_drafts.interruptions.load(Ordering::Acquire)
                        == original.interruptions
                    && self.connection_generation() == original.epoch
                    && self.active_driver() == original.driver
                    && driver.mix_draft_connection() == Some(original.connection)
                    && self.hydrating.load(Ordering::Acquire) == 0
                    && !self.reads_suspended.load(Ordering::Acquire)
                    && !self.offline.read().unwrap().active
                    && self.link.read().unwrap().state == "connected",
                REVIEW
            );
            let clients = self.clients.read().unwrap();
            let client = clients.get(writer).ok_or_else(|| anyhow::anyhow!(REVIEW))?;
            ensure!(
                !client.mailbox.is_closed()
                    && review
                        .capture
                        .owner
                        .upgrade()
                        .is_some_and(|m| m.same_channel(&client.mailbox))
                    && policy == original.policy
                    && self.policy_revisions.read().unwrap().get(writer) == Some(&policy),
                REVIEW
            );
            client.policy.allow_shared_change()?;
            for proposal in chosen {
                review
                    .capture
                    .locks
                    .check(self, writer, proposal.strip, &proposal.key)?;
                match &proposal.desired {
                    Setting::Fader(f) => client.policy.allow_fader(proposal.strip, f.value)?,
                    Setting::Mute(_) => client.policy.allow_mute(proposal.strip)?,
                    _ => anyhow::bail!(INVALID),
                }
            }
            Ok(())
        };
        let mut rows = chosen
            .iter()
            .map(|p| json!({"key":p.key,"field":p.desired.control(),"status":"pending"}))
            .collect::<Vec<_>>();
        let mut receipts = Vec::new();
        let mut status = "applied";
        let deadline = tokio::time::Instant::from_std(started + RUN);
        for (index, proposal) in chosen.iter().enumerate() {
            let sent = std::sync::OnceLock::new();
            let guard = |sending| {
                if sending {
                    ensure!(
                        self.draft_receipts_current(&receipts)
                            && driver.topology() == original.topology
                            && driver
                                .mix_draft_grid()
                                .is_some_and(|g| {
                                    g.intervals == original.intervals
                                        && g.scale_bits() == original.scale_bits
                                })
                            && self.active_strip_key(proposal.strip.0).as_ref()
                                == Some(&proposal.key),
                        REVIEW
                    );
                }
                // The cache barrier can wait behind another publisher. Recheck
                // session, Stop and ownership after that wait at dispatch.
                current()?;
                // Stop closes admission. Once a datagram has been issued,
                // keep checking ownership, access and its independent reply.
                ensure!(
                    sent.get().is_some() || !review.stopped.load(Ordering::Acquire),
                    REVIEW
                );
                ensure!(!sending || sent.set(Instant::now()).is_ok(), REVIEW);
                Ok(())
            };
            let receipt = if guard(false).is_ok() {
                tokio::time::timeout_at(
                    deadline,
                    provider.step(
                        proposal.strip,
                        &proposal.desired,
                        index + 1 == chosen.len(),
                        &guard,
                    ),
                )
                .await
                .ok()
                .and_then(Result::ok)
            } else {
                None
            };
            let Some(&dispatched) = sent.get() else {
                status = if review.stopped.load(Ordering::Acquire) {
                    "cancelled"
                } else if !receipts.is_empty() {
                    "partial"
                } else if current().is_err() {
                    "expired"
                } else {
                    "rejected"
                };
                rows[index]["status"] = json!("blocked");
                rows[index]["reason"] = json!(REVIEW);
                break;
            };
            self.note_write(writer);
            self.touch_holder_locks(writer);
            let valid = receipt.filter(|r| {
                proposal.accepts(r, dispatched)
                    && self.connection_generation() == original.epoch
                    && driver.mix_draft_connection() == Some(original.connection)
            });
            if let Some(receipt) = valid {
                self.apply_received(
                    receipt.strip.0,
                    &receipt.param,
                    &receipt.value,
                    receipt.received_at,
                    None,
                );
                receipts.push(receipt);
            }
            if receipts.len() != index + 1
                || !self.draft_receipts_current(&receipts)
                || current().is_err()
            {
                status = "unconfirmed";
                rows[index]["status"] = json!("unconfirmed");
                rows[index]["reason"] = json!("Check mixer");
                if self.connection_generation() == original.epoch {
                    self.queue_strip_repair(proposal.strip.0);
                }
                break;
            }
            rows[index]["status"] = json!("verified");
            if index + 1 < chosen.len() && review.stopped.load(Ordering::Acquire) {
                status = "cancelled";
                break;
            }
        }
        // A remote move may have superseded an earlier step while the driver
        // was checking a later participant. Keep its outcome conservative.
        for (row, receipt) in rows.iter_mut().zip(&receipts) {
            if row["status"] == "verified"
                && !self.draft_receipts_current(std::slice::from_ref(receipt))
            {
                row["status"] = json!("unconfirmed");
                row["reason"] = json!("Check mixer");
                status = "unconfirmed";
                if self.connection_generation() == original.epoch {
                    self.queue_strip_repair(receipt.strip.0);
                }
            }
        }
        let verified = rows.iter().filter(|r| r["status"] == "verified").count();
        let mut result = json!({"status":status,"rows":rows,"verified":verified});
        if verified < chosen.len() {
            result["message"] = json!(if status == "unconfirmed" {
                "Check mixer"
            } else {
                REVIEW
            });
        }
        result
    }

    fn draft_receipts_current(&self, receipts: &[ParamUpdate]) -> bool {
        let grid = self.active_drv().mix_draft_grid();
        // A mixer without steps returns a level with a tiny error.
        let same = |cached: &Value, sent: &ParamValue| {
            let step = |value: f64| grid.map(|grid| grid.readback(value as f32));
            match (cached.as_f64(), sent) {
                (Some(cached), ParamValue::Float(sent)) if grid.is_some() => {
                    step(cached) == step(f64::from(*sent))
                }
                _ => *cached == param_value_json(sent),
            }
        };
        let sync = self.sync_state.lock().unwrap();
        let cache = self.param_cache.read().unwrap();
        receipts.iter().all(|r| {
            r.received_at >= sync.epoch
                && sync
                    .received
                    .get(&(r.strip.0, r.param.clone()))
                    .is_some_and(|(at, _)| *at >= r.received_at)
                && cache
                    .get(&r.strip.0)
                    .and_then(|row| row.get(&r.param))
                    .is_some_and(|cached| same(cached, &r.value))
        })
    }
}
