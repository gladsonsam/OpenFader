//! A saved document is editable offline, never an authority for comparison.
//! Only this client on this uninterrupted live connection can retrieve the
//! original observations. Only a fresh comparison can issue a one-use review.
mod apply;
mod reference;
use super::mix_copy::ReviewedLocks;
use super::*;
use crate::protocol::{MixDraftCommand as Request, MixDraftEdit};
use openfader_core::{
    layer_action::{Control, DraftInput, Setting},
    strip_index_for_key, strip_key_for_index, StripFamily, StripKind,
};

type Row = Result<DraftInput, &'static str>;
const EXPIRED: &str = "Pull again";
const CHANGED: &str = "Input changed";
const LOCKED: &str = "Input locked or changed";
const INVALID: &str = "Invalid draft";
const MAX_INPUTS: usize = 256;
const HISTORY: usize = 8;

#[derive(Default)]
pub(crate) struct MixDrafts {
    reading: Mutex<()>,
    interruptions: AtomicU64,
    saved: std::sync::Mutex<HashMap<String, VecDeque<Arc<Capture>>>>,
    reviews: std::sync::Mutex<HashMap<String, apply::Review>>,
}

impl MixDrafts {
    pub(crate) fn revoke(&self, writer: &str) {
        self.saved.lock().unwrap().remove(writer);
        self.reviews.lock().unwrap().remove(writer);
    }

    /// A control-health outage can recover without changing the engine epoch.
    pub(crate) fn interrupt(&self) {
        self.interruptions.fetch_add(1, Ordering::AcqRel);
        self.saved.lock().unwrap().clear();
        self.reviews.lock().unwrap().clear();
    }
}

#[derive(PartialEq)]
struct Profile {
    driver: String,
    epoch: u64,
    connection: u64,
    interruptions: u64,
    policy: u64,
    topology: Vec<StripFamily>,
    intervals: u16,
    scale_bits: u32,
    targets: Vec<(String, StripId)>,
}

impl Profile {
    fn read(
        driver: &dyn DynDriver,
        req: &Request,
        interruptions: u64,
        policy: u64,
    ) -> Option<Self> {
        let connection = driver.mix_draft_connection()?;
        let (intervals, scale) = driver.fader_quantization()?;
        let topology = driver.topology();
        let mut targets = Vec::new();
        if intervals == 0
            || !(f32::from(intervals)..(f32::from(intervals) + 1.)).contains(&scale)
            || !driver.layer_actions_available()
        {
            return None;
        }
        for family in topology
            .iter()
            .filter(|family| family.kind == StripKind::In)
        {
            if family.count > MAX_INPUTS - targets.len() {
                return None;
            }
            for i in family.first..family.first.checked_add(family.count)? {
                let key = strip_key_for_index(&topology, i)?;
                let strip = StripId(u16::try_from(i).ok()?);
                if strip_index_for_key(&topology, &key) != Some(i)
                    || targets.iter().any(|(k, _)| k == &key)
                    || !driver.layer_action_target(strip)
                {
                    return None;
                }
                targets.push((key, strip));
            }
        }
        (!targets.is_empty()).then(|| Self {
            driver: req.driver.clone(),
            epoch: req.epoch,
            connection,
            interruptions,
            policy,
            topology,
            intervals,
            scale_bits: scale.to_bits(),
            targets,
        })
    }
}

struct Capture {
    id: String,
    owner: mpsc::WeakUnboundedSender<SharedEvent>,
    profile: Profile,
    locks: ReviewedLocks,
    rows: HashMap<StripId, Row>,
}

struct Edit<'a> {
    key: &'a str,
    strip: StripId,
    desired: Setting,
}

impl<'a> Edit<'a> {
    fn decode(edit: &'a MixDraftEdit, profile: &Profile, driver: &dyn DynDriver) -> Option<Self> {
        let &(_, strip) = profile.targets.iter().find(|(key, _)| *key == edit.key)?;
        let desired = match edit.field.as_str() {
            "mute" => Setting::Mute(edit.value.as_bool()?),
            "fader" => {
                let raw = edit.value.as_f64()?;
                if !(0.0..=1.0).contains(&raw) || (raw > 0.0 && raw as f32 == 0.0) {
                    return None;
                }
                Setting::Fader(driver.layer_scene_number(Control::Fader, raw as f32)?)
            }
            _ => return None,
        };
        Some(Self {
            key: &edit.key,
            strip,
            desired,
        })
    }

    fn value(&self, input: &DraftInput) -> Setting {
        match self.desired.control() {
            Control::Mute => Setting::Mute(input.mute),
            _ => Setting::Fader(input.fader.clone()),
        }
    }

    fn status(&self, base: &DraftInput, live: &DraftInput) -> &'static str {
        if base.identity != live.identity || base.source != live.source || base.name != live.name {
            "blocked"
        } else if self.desired == self.value(base) {
            "unchanged"
        } else if self.desired == self.value(live) {
            "matched"
        } else if base.fader != live.fader || base.mute != live.mute {
            // An unmute can expose a different level. A changed mute can
            // also make a proposed level immediately audible.
            "conflict"
        } else {
            "proposed"
        }
    }

    fn compare(&self, original: &Row, observed: &Row) -> Value {
        let field = self.desired.control();
        let read = |input: &DraftInput| self.value(input);
        let mut row = json!({"key": self.key, "field": field, "desired": self.desired,
            "status":"blocked", "baseline":original.as_ref().ok().map(read)});
        let (base, live) = match (original, observed) {
            (Err(reason), _) | (_, Err(reason)) => {
                row["reason"] = json!(reason);
                return row;
            }
            (Ok(base), Ok(live)) => (base, live),
        };
        let status = self.status(base, live);
        if status == "blocked" {
            row["reason"] = json!(CHANGED);
        } else {
            row["live"] = json!(read(live));
            row["status"] = json!(status);
        }
        row
    }
}

enum Plan<'a> {
    Pull,
    Compare(Arc<Capture>, Vec<Edit<'a>>),
}

impl Plan<'_> {
    fn selected(&self, strip: StripId) -> bool {
        match self {
            Self::Pull => true,
            Self::Compare(_, edits) => edits.iter().any(|e| e.strip == strip),
        }
    }
}

fn denied(status: &str, message: &str) -> Value {
    json!({"status":status,"message":message})
}

impl Engine {
    pub(super) async fn inspect_mix_draft(&self, req: Request, writer: &str, policy: u64) {
        let Some(mailbox) = self
            .clients
            .read()
            .unwrap()
            .get(writer)
            .map(|c| c.mailbox.downgrade())
        else {
            return;
        };
        let driver = self.active_drv();
        let interruptions = self.mix_drafts.interruptions.load(Ordering::Acquire);
        let capabilities = req.operation == "capabilities";
        let current = |client: &ClientEntry| {
            client.policy.allow_shared_change().is_ok()
                && self.policy_revisions.read().unwrap().get(writer) == Some(&policy)
                && self.active_driver() == req.driver
                && self.connection_generation() == req.epoch
                && (capabilities || self.hydrating.load(Ordering::Acquire) == 0)
                && !self.reads_suspended.load(Ordering::Acquire)
                && self.mix_drafts.interruptions.load(Ordering::Acquire) == interruptions
                && !self.offline.read().unwrap().active
                && mailbox
                    .upgrade()
                    .is_some_and(|m| !m.is_closed() && m.same_channel(&client.mailbox))
        };
        let allowed = || {
            self.clients
                .read()
                .unwrap()
                .get(writer)
                .is_some_and(current)
                && self.link.read().unwrap().state == "connected"
        };
        let profile = || Profile::read(driver.as_ref(), &req, interruptions, policy);
        // One bounded bank read across all editors. Never wait behind another
        // pull, take a live edit lock or publish these samples to the cache.
        let lane = (!capabilities).then(|| self.mix_drafts.reading.try_lock());
        let result = async {
            // Starting a replacement review retires the displayed approval
            // even when another writer is occupying the read lane.
            if !capabilities {
                self.mix_drafts.retire_unused_review(writer, None);
            }
            if (req.operation == "rebase") != req.rebase.is_some()
                || req.review_id.is_some()
                || req.selection.is_some()
                || req.request_id.is_empty()
                || req.request_id.len() > 128
                || req.driver.len() > 128
                || req.operation.len() > 20
                || req
                    .capture_id
                    .as_ref()
                    .is_some_and(|id| id.is_empty() || id.len() > 128)
            {
                return Err(INVALID);
            }
            if !allowed() {
                return Err(EXPIRED);
            }
            let profile = profile().ok_or("Mix drafts unavailable")?;
            let plan = match (req.operation.as_str(), &req.capture_id, &req.edits) {
                ("capabilities", None, None) => return Ok((profile, None)),
                ("pull", None, None) => Plan::Pull,
                ("rebase", None, None) => {
                    let previous = req.rebase.as_deref().ok_or(INVALID)?;
                    reference::validate(previous, &profile, driver.as_ref())?;
                    Plan::Pull
                }
                ("compare", Some(id), Some(edits))
                    if !edits.is_empty() && edits.len() <= profile.targets.len() * 2 =>
                {
                    let capture = self
                        .mix_drafts
                        .saved
                        .lock()
                        .unwrap()
                        .get(writer)
                        .and_then(|list| {
                            list.iter().find(|c| {
                                c.id == *id
                                    && c.profile == profile
                                    && c.owner
                                        .upgrade()
                                        .zip(mailbox.upgrade())
                                        .is_some_and(|(a, b)| a.same_channel(&b))
                            })
                        })
                        .cloned()
                        .ok_or(EXPIRED)?;
                    let mut seen = HashSet::new();
                    let edits = edits
                        .iter()
                        .map(|e| {
                            if !seen.insert((&e.key, &e.field)) {
                                return Err(INVALID);
                            }
                            Edit::decode(e, &profile, driver.as_ref()).ok_or(INVALID)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Plan::Compare(capture, edits)
                }
                _ => return Err(INVALID),
            };
            if lane.as_ref().is_some_and(Result::is_err) {
                return Err("Draft read busy");
            }
            let locks = ReviewedLocks::capture(self);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
            let mut rows = HashMap::new();
            for (key, strip) in &profile.targets {
                let strip = *strip;
                if !plan.selected(strip) {
                    continue;
                }
                if !allowed() || driver.mix_draft_connection() != Some(profile.connection) {
                    return Err(EXPIRED);
                }
                let revision = driver.mix_draft_revision(strip);
                let check = || {
                    anyhow::ensure!(
                        allowed() && driver.mix_draft_connection() == Some(profile.connection),
                        EXPIRED
                    );
                    locks.check(self, writer, strip, key)
                };
                let blocked = match &plan {
                    Plan::Compare(capture, _) => capture.rows[&strip].as_ref().err().copied(),
                    Plan::Pull => None,
                };
                let row = if let Some(reason) = blocked {
                    Err(reason)
                } else if locks.check(self, writer, strip, key).is_err() {
                    Err(LOCKED)
                } else if revision.is_none() || tokio::time::Instant::now() >= deadline {
                    Err("Input unavailable")
                } else {
                    tokio::time::timeout_at(deadline, driver.mix_draft_input(strip, &check))
                        .await
                        .unwrap_or(Err("Read timed out"))
                };
                rows.insert(strip, (revision, row));
            }
            let review = match &plan {
                Plan::Pull => None,
                Plan::Compare(capture, edits) => {
                    let check = || {
                        anyhow::ensure!(
                            allowed() && driver.mix_draft_connection() == Some(profile.connection),
                            EXPIRED
                        );
                        for edit in edits {
                            capture.locks.check(self, writer, edit.strip, edit.key)?;
                            locks.check(self, writer, edit.strip, edit.key)?;
                        }
                        Ok(())
                    };
                    tokio::time::timeout_at(
                        deadline,
                        apply::prepare(driver.clone(), capture, edits, &rows, &check),
                    )
                    .await
                    .ok()
                    .flatten()
                }
            };
            Ok((profile, Some((plan, locks, rows, review))))
        }
        .await;

        // Bind publication, retention and the access check to the same client
        // and epoch. Never send a late capture to a replacement mailbox.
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
        let link = self.link.read().unwrap();
        let result = if !current(client) || link.state != "connected" {
            denied(
                if capabilities {
                    "unavailable"
                } else {
                    "expired"
                },
                EXPIRED,
            )
        } else {
            match result {
                Err(reason) => denied(
                    if capabilities {
                        "unavailable"
                    } else if reason == EXPIRED {
                        "expired"
                    } else {
                        "rejected"
                    },
                    reason,
                ),
                Ok((initial, _)) if profile().as_ref() != Some(&initial) => {
                    denied("expired", EXPIRED)
                }
                Ok((profile, None)) => {
                    json!({"status":"available","fader_intervals":profile.intervals,
                    "truncate_scale_bits":profile.scale_bits, "rebase_version":reference::VERSION,
                    "targets": profile.targets.iter().map(|(key,_)|key).collect::<Vec<_>>()})
                }
                Ok((profile, Some((plan, locks, mut rows, review)))) => {
                    let mut checked = HashMap::new();
                    for (key, strip) in &profile.targets {
                        let Some((revision, row)) = rows.remove(strip) else {
                            continue;
                        };
                        let row = if locks.check(self, writer, *strip, key).is_err()
                            || matches!(&plan, Plan::Compare(capture, _) if capture.locks.check(self, writer, *strip, key).is_err())
                        {
                            Err(LOCKED)
                        } else if revision != driver.mix_draft_revision(*strip) {
                            Err(CHANGED)
                        } else {
                            row
                        };
                        checked.insert(*strip, row);
                    }
                    match plan {
                        Plan::Pull => {
                            let differences = req.rebase.as_deref()
                                .map(|old| reference::compare(old, &profile, &checked))
                                .transpose();
                            match differences {
                                Err(conflicts) => conflicts,
                                Ok(diff) => {
                                    let mut next = self.save_mix_draft(writer, mailbox, profile, locks, checked);
                                    if let Some(diff) = diff {
                                        next["rebase"] = json!(diff);
                                    }
                                    next
                                }
                            }
                        }
                        Plan::Compare(capture, edits) => {
                            let rows = edits
                                .iter()
                                .map(|e| e.compare(&capture.rows[&e.strip], &checked[&e.strip]))
                                .collect::<Vec<_>>();
                            let safe = rows.iter().all(|r| {
                                matches!(
                                    r["status"].as_str(),
                                    Some("proposed" | "matched" | "unchanged")
                                )
                            });
                            let proposals = rows.iter().any(|r| r["status"] == "proposed");
                            let mut response = json!({"status":"compared","capture_id":capture.id,
                                "fader_intervals":profile.intervals,"rows":rows});
                            if safe && proposals {
                                if let Some(review) = review {
                                    review.issue(&mut response);
                                    self.mix_drafts
                                        .reviews
                                        .lock()
                                        .unwrap()
                                        .insert(writer.to_owned(), review);
                                } else {
                                    response["message"] =
                                        json!("Check input paths and compare again");
                                }
                            }
                            response
                        }
                    }
                }
            }
        };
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

    fn save_mix_draft(
        &self,
        writer: &str,
        owner: mpsc::WeakUnboundedSender<SharedEvent>,
        profile: Profile,
        locks: ReviewedLocks,
        rows: HashMap<StripId, Row>,
    ) -> Value {
        let mut response = json!({"fader_intervals":profile.intervals,
            "truncate_scale_bits":profile.scale_bits,"rebase_version":reference::VERSION,
            "rows":profile.targets.iter().map(|(key, strip)| {
            match &rows[strip] {
                Err(reason) => json!({"key":key, "blocked":reason}),
                Ok(input) => json!({"key":key,"name":input.name,"source":input.source,
                    "source_witness":input.source_witness,"fader":input.fader,"mute":input.mute}),
            }
        }).collect::<Vec<_>>()});
        if rows.values().all(Result::is_err) {
            response["status"] = json!("unavailable");
            response["message"] = json!("No independent inputs");
            return response;
        }
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            return denied("rejected", "Pull unavailable");
        }
        let id = STANDARD.encode(bytes);
        response["status"] = json!("captured");
        response["capture_id"] = json!(id);
        let mut saved = self.mix_drafts.saved.lock().unwrap();
        let history = saved.entry(writer.to_owned()).or_default();
        history.push_back(Arc::new(Capture {
            id,
            owner,
            profile,
            locks,
            rows,
        }));
        while history.len() > HISTORY {
            history.pop_front();
        }
        response
    }
}
