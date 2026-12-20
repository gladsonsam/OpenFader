//! Relative monitor moves are single-use captures, private to one writer.
//! Group names and membership are local to the client. The desk sees only
//! independently checked changes to the selected monitor's send levels.

mod main;
mod target;
use super::mix_copy::{Expected, ReviewedLocks};
use super::*;
use crate::protocol::MonitorGroupCommand;
use openfader_core::{
    mix_copy::Progress,
    monitor_group::{Capabilities, Capture, Selection, Step},
    StripKind,
};

const CAPTURE_LIFETIME: Duration = Duration::from_secs(60);
const MAX_STRIPS: usize = 256;

#[derive(Default)]
pub(crate) struct MonitorGroups {
    sends: HashMap<String, Vec<Pending>>,
    levels: HashMap<String, Vec<main::Permit>>,
}

struct Pending {
    created: Instant,
    id: String,
    epoch: u64,
    policy_revision: u64,
    driver: String,
    selection: Selection,
    capabilities: Capabilities,
    offsets_db: Vec<f32>,
    outputs: Vec<String>,
    off_db: Option<f32>,
    /// Taken before the first preflight. Retain the ID as a revocable
    /// permit, never an authorization to execute the move a second time.
    review: Option<Review>,
    interrupted: bool,
}

struct Review {
    target: Option<Box<dyn crate::drivers::PreparedTargetMix>>,
    capture: Capture,
    locks: ReviewedLocks,
    fields: Vec<&'static str>,
}

impl MonitorGroupCommand {
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.request_id.is_empty()
                && self.request_id.len() <= 128
                && !self.driver.is_empty()
                && self.driver.len() <= 128
                && self.operation.len() <= 16
                && self.destination.as_ref().is_none_or(|s| s.len() <= 128)
                && self
                    .capture_id
                    .as_ref()
                    .is_none_or(|s| !s.is_empty() && s.len() <= 128),
            "Invalid monitor group request"
        );
        Ok(())
    }

    fn cancel_parameters(&self) -> bool {
        self.capture_id.is_some()
            && self.destination.is_none()
            && self.strips.is_none()
            && self.offset_db.is_none()
            && self.tick.is_none()
    }

    /// A socket may signal a stop before dispatching the cancellation in
    /// sequence. It must refer to exactly this permit and pass validation.
    pub fn cancels(&self, active: &Self) -> bool {
        self.operation == "cancel"
            && active.operation == "move"
            && self.driver == active.driver
            && self.epoch == active.epoch
            && self.capture_id == active.capture_id
            && !self.request_id.is_empty()
            && self.request_id.len() <= 128
            && self.cancel_parameters()
    }
}

impl Pending {
    fn matches(&self, req: &MonitorGroupCommand) -> bool {
        self.epoch == req.epoch
            && self.driver == req.driver
            && req.capture_id.as_ref() == Some(&self.id)
    }
}

fn selection(req: &MonitorGroupCommand, caps: &Capabilities) -> anyhow::Result<Selection> {
    let (Some(destination), Some(strips)) = (&req.destination, &req.strips) else {
        anyhow::bail!("Choose a monitor and group members");
    };
    let mut seen = HashSet::new();
    anyhow::ensure!(
        caps.destinations.contains(destination)
            && (1..=MAX_STRIPS).contains(&strips.len())
            && strips.len() <= caps.strips.len()
            && strips
                .iter()
                .all(|key| { key.len() <= 128 && caps.strips.contains(key) && seen.insert(key) }),
        "Choose a supported monitor and distinct group members"
    );
    Ok(Selection {
        destination: destination.clone(),
        strips: strips.clone(),
    })
}

fn verify_capture(
    selection: &Selection,
    caps: &Capabilities,
    capture: &Capture,
    off_db: Option<f32>,
) -> anyhow::Result<()> {
    if let Some(off) = off_db {
        target::validate(selection, caps, capture, off)?;
    }
    let destination = &capture.destination;
    let mut seen = HashSet::new();
    let valid_db = |db: f32| db.is_finite() && (caps.min_db..=caps.max_db).contains(&db);
    anyhow::ensure!(
        caps.min_db.is_finite()
            && caps.max_db.is_finite()
            && caps.min_db < caps.max_db
            && destination.key == selection.destination
            && destination.members.contains(&destination.key)
            && destination
                .members
                .iter()
                .all(|key| { caps.destinations.contains(key) && seen.insert(key) })
            && capture.members.len() == selection.strips.len()
            && capture
                .members
                .iter()
                .zip(&selection.strips)
                .all(|(m, key)| {
                    m.key == *key
                        && m.before.level_db.is_none_or(valid_db)
                        && (0.0..=1.0).contains(&m.before.normalized)
                }),
        "Inconsistent monitor group capture"
    );
    let mut shared = Vec::new();
    for (i, member) in capture.members.iter().enumerate() {
        if member.level_members.is_empty() {
            continue;
        }
        let mut seen = HashSet::new();
        anyhow::ensure!(
            caps.shared_levels
                && member.level_members.len() >= 2
                && member.level_members.contains(&member.key),
            "Invalid shared monitor level"
        );
        for key in &member.level_members {
            let j = selection
                .strips
                .iter()
                .position(|k| k == key)
                .ok_or_else(|| anyhow::anyhow!("Missing linked monitor member"))?;
            let peer = &capture.members[j];
            anyhow::ensure!(
                seen.insert(key)
                    && peer.level_members == member.level_members
                    && peer.before.level_db == member.before.level_db
                    && peer.before.normalized == member.before.normalized,
                "Inconsistent linked monitor levels"
            );
            if member.controls_level() && i != j {
                shared.push((i, j));
            }
        }
    }
    let mut previous = f32::NEG_INFINITY;
    for step in &capture.steps {
        anyhow::ensure!(
            step.offset_db.is_finite()
                && step.offset_db != 0.0
                && step.offset_db > previous
                && step.targets.len() == capture.members.len()
                && shared
                    .iter()
                    .all(|&(i, j)| step.targets[i] == step.targets[j])
                && step.targets.iter().any(Option::is_some)
                && step
                    .targets
                    .iter()
                    .zip(&capture.members)
                    .all(|(target, m)| {
                        match (target, m.before.level_db.or(off_db)) {
                            (None, None) => true,
                            (Some(target), Some(before)) => {
                                valid_db(target.db)
                                    && before + step.offset_db == target.db
                                    && target.db != before
                                    && (0.0..=1.0).contains(&target.normalized)
                                    && target.normalized != m.before.normalized
                                    && (target.normalized > m.before.normalized)
                                        == (step.offset_db > 0.0)
                            }
                            _ => false,
                        }
                    }),
            "Invalid relative monitor step"
        );
        previous = step.offset_db;
    }
    Ok(())
}

fn permitted(
    policy: &Policy,
    strips: &[StripId],
    step: &Step,
    position: impl Fn(f32) -> anyhow::Result<f32>,
) -> anyhow::Result<()> {
    for (&strip, target) in strips.iter().zip(&step.targets) {
        if let Some(target) = target {
            policy.allow_fader(strip, target.normalized)?;
            // Apply the same provider conversion and quantization ceiling as a direct send.
            let level = position(target.db)?;
            anyhow::ensure!((0.0..=1.0).contains(&level), "Unknown monitor level");
            policy.allow_fader(strip, level)?;
        }
    }
    Ok(())
}

impl Engine {
    /// Stop only this writer's current reviewed transaction. The adapter
    /// continues polling it so verified partial results are still published.
    /// A group cancel retains its normal ordered acknowledgement.
    pub fn interrupt_monitor_write(&self, writer: &str, active: &Cmd) {
        match active {
            Cmd::LocalLibraryRecall(req)
                if req.epoch == self.connection_gen.load(Ordering::Acquire)
                    && !req.request_id.is_empty()
                    && req.request_id.len() <= 128 =>
            {
                self.cancel_native_library(writer, req.request_id.clone());
            }
            Cmd::MixCopy(req)
                if req.operation == "apply"
                    && req.epoch == self.connection_gen.load(Ordering::Acquire)
                    && !req.request_id.is_empty()
                    && req.request_id.len() <= 128 =>
            {
                self.cancel_native_library(writer, req.request_id.clone());
            }
            Cmd::SendTapBatch(req)
                if req.operation == "apply"
                    && req.epoch == self.connection_gen.load(Ordering::Acquire)
                    && !req.request_id.is_empty()
                    && req.request_id.len() <= 128 =>
            {
                self.cancel_native_library(writer, req.request_id.clone());
            }
            Cmd::FxParamGuarded(req) => {
                if let Some(key) = crate::protocol::FxPresetCancel::for_write(req) {
                    self.stop_fx_preset(writer, key);
                }
            }
            Cmd::ProcessorGroup(req) if req.operation == "apply" => {
                self.processor_groups.interrupt(writer, req);
            }
            Cmd::LocalGroup(req) if req.writes() => {
                self.local_groups.interrupt(writer, req);
            }
            Cmd::MixDraft(req) if req.operation == "apply" => {
                self.mix_drafts.stop(writer, req);
            }
            Cmd::GainCompensation(req) if req.operation == "apply" => {
                self.gain_reviews.interrupt(writer, req);
            }
            Cmd::MonitorGroup(req) if req.operation == "move" => {
                let mut groups = self.monitor_groups.lock().unwrap();
                if req.tick.is_some() {
                    groups.stop_main(writer, req);
                } else if let Some(p) = groups.find(writer, req) {
                    p.interrupted = true;
                }
            }
            _ => {}
        }
    }

    fn monitor_session(&self, req: &MonitorGroupCommand, writer: &str) -> anyhow::Result<()> {
        self.mix_session(&req.driver, req.epoch, writer)
    }

    fn monitor_access(
        &self,
        req: &MonitorGroupCommand,
        writer: &str,
        selection: &Selection,
        capture: Option<&Capture>,
        locks: &ReviewedLocks,
    ) -> anyhow::Result<Vec<StripId>> {
        self.monitor_session(req, writer)?;
        locks.monitor_link(self)?;
        let topology = self.driver_topology(&req.driver);
        let policy = self.policy_of(writer);
        let admit = |key: &str, destination: bool| -> anyhow::Result<StripId> {
            let index = openfader_core::strip_index_for_key(&topology, key)
                .ok_or_else(|| anyhow::anyhow!("Missing monitor participant {key}"))?;
            let kind = topology.iter().find(|f| f.contains(index)).map(|f| f.kind);
            anyhow::ensure!(
                openfader_core::strip_key_for_index(&topology, index).as_deref() == Some(key)
                    && if destination {
                        kind == Some(StripKind::Bus)
                    } else {
                        matches!(kind, Some(StripKind::In | StripKind::Ret))
                    },
                "Unsupported monitor participant {key}"
            );
            let strip = StripId(u16::try_from(index)?);
            policy.allow_strip(strip)?;
            locks.check(self, writer, strip, key)?;
            Ok(strip)
        };
        if let Some(capture) = capture {
            for bus in &capture.destination.members {
                admit(bus, true)?;
            }
        } else {
            admit(&selection.destination, true)?;
        }
        selection
            .strips
            .iter()
            .map(|key| admit(key, false))
            .collect()
    }

    fn take_monitor_capture(
        &self,
        writer: &str,
        req: &MonitorGroupCommand,
        selection: &Selection,
        caps: &Capabilities,
        off_db: Option<f32>,
        policy_revision: u64,
    ) -> anyhow::Result<Review> {
        let mut groups = self.monitor_groups.lock().unwrap();
        let pending = groups
            .find(writer, req)
            .ok_or_else(|| anyhow::anyhow!("Monitor capture changed or expired"))?;
        let review = pending
            .review
            .take()
            .ok_or_else(|| anyhow::anyhow!("Monitor capture already used"))?;
        anyhow::ensure!(!pending.interrupted, "Monitor move interrupted");
        anyhow::ensure!(
            pending.created.elapsed() < pending.lifetime(),
            "Review expired."
        );
        anyhow::ensure!(
            pending.policy_revision == policy_revision,
            "Monitor access changed. Review again."
        );
        anyhow::ensure!(
            pending.selection == *selection
                && pending.capabilities == *caps
                && pending.off_db == off_db
                && req
                    .offset_db
                    .is_some_and(|db| db != 0.0 && pending.offsets_db.contains(&db)),
            "Group changed. Review again."
        );
        Ok(review)
    }

    async fn run_monitor_group(
        &self,
        req: &MonitorGroupCommand,
        writer: &str,
        progress: &mut Progress,
        attempted: &mut bool,
    ) -> anyhow::Result<Value> {
        req.validate()?;
        if req.operation == "cancel" {
            anyhow::ensure!(
                req.cancel_parameters(),
                "Unexpected cancellation parameters"
            );
            self.monitor_groups.lock().unwrap().cancel(writer, req)?;
            return Ok(json!({"status":"revoked"}));
        }
        self.monitor_session(req, writer)?;
        let driver = self.drv(&req.driver);
        let reviewed_at = match req.operation.as_str() {
            "target_inspect" | "target_capture" => Some(Instant::now()),
            "move" => self
                .monitor_groups
                .lock()
                .unwrap()
                .find(writer, req)
                .filter(|p| p.off_db.is_some())
                .map(|p| p.created),
            _ => None,
        };
        let target = reviewed_at.is_some();
        // A control outage can recover without replacing the session.
        // Reads and gestures that crossed that barrier need a fresh review.
        let healthy = || {
            reviewed_at.is_none_or(|started| {
                let sync = self.sync_state.lock().unwrap();
                self.link.read().unwrap().state == "connected"
                    && sync
                        .master_recovery
                        .as_ref()
                        .is_none_or(|m| started >= m.since)
            })
        };
        anyhow::ensure!(healthy(), "Target mix changed. Review again.");
        let profile = || {
            if target {
                driver
                    .target_mix_capabilities()
                    .map(|(caps, off)| (caps, Some(off)))
            } else {
                driver.monitor_group_capabilities().map(|caps| (caps, None))
            }
        };
        let Some((caps, off_db)) = profile() else {
            return Ok(
                json!({"status":"unsupported","message":"Monitor groups unavailable on this connection"}),
            );
        };
        if matches!(req.operation.as_str(), "inspect" | "target_inspect") {
            anyhow::ensure!(
                req.destination.is_none()
                    && req.strips.is_none()
                    && req.capture_id.is_none()
                    && req.offset_db.is_none(),
                "Unexpected monitor selection"
            );
            if let Some(off) = off_db {
                let grid = driver.target_mix_grid()?;
                anyhow::ensure!(
                    (2..=4097).contains(&grid.len())
                        && grid[0].db == off
                        && grid[0].normalized == 0.0
                        && grid.iter().all(|p| p.db.is_finite()
                            && (0.0..=1.0).contains(&p.normalized))
                        && grid.windows(2).all(|p| p[0].db < p[1].db
                            && p[0].normalized < p[1].normalized),
                    "Send positions unavailable"
                );
                let levels: Vec<_> = grid.iter().map(|p| [p.normalized, p.db]).collect();
                let mut reply = json!({"status":"available","capabilities":caps,
                    "off_db":off,"levels":levels});
                if let Some(main) = self.main_level_profile(driver.as_ref()) {
                    reply["main"] = json!(main);
                }
                return Ok(reply);
            }
            return Ok(json!({"status":"available","capabilities":caps}));
        }
        let current_profile = || profile().is_some_and(|(c, off)| c == caps && off == off_db);
        let selection = selection(req, &caps)?;
        let policy_revision = self
            .client_policy_revision(writer)
            .ok_or_else(|| anyhow::anyhow!("Monitor client disconnected"))?;
        let check_policy = || -> anyhow::Result<()> {
            anyhow::ensure!(
                self.client_policy_revision(writer) == Some(policy_revision) && healthy(),
                "Monitor access changed. Review again."
            );
            Ok(())
        };
        let lane = || {
            self.native_lane
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another mixer operation is active"))
        };
        match req.operation.as_str() {
            "capture" | "target_capture" if req.capture_id.is_none() && req.offset_db.is_none() => {
                let _lane = lane()?;
                let started = reviewed_at.unwrap_or_else(Instant::now);
                {
                    let mut groups = self.monitor_groups.lock().unwrap();
                    groups.expire(req.epoch);
                    groups.start(writer, &selection, target);
                }
                let locks = ReviewedLocks::capture(self);
                let check = || {
                    self.monitor_access(req, writer, &selection, None, &locks)?;
                    check_policy()
                };
                check()?;
                let prepared = if target {
                    Some(
                        driver
                            .clone()
                            .prepare_target_mix(&selection, &check, started + target::LIFETIME)
                            .await?,
                    )
                } else {
                    None
                };
                let capture = match &prepared {
                    Some(t) => t.capture().clone(),
                    None => driver.monitor_group_capture(&selection, &check).await?,
                };
                verify_capture(&selection, &caps, &capture, off_db)?;
                anyhow::ensure!(current_profile(), "Monitor layout changed while reading");
                let strips =
                    self.monitor_access(req, writer, &selection, Some(&capture), &locks)?;
                let fields = self.monitor_fields(&req.driver, &capture, &strips)?;
                let policy = self.policy_of(writer);
                let mut offsets = vec![0.0];
                offsets.extend(
                    capture
                        .steps
                        .iter()
                        .filter(|step| {
                            permitted(&policy, &strips, step, |db| driver.send_level_position(db))
                                .is_ok()
                        })
                        .map(|step| step.offset_db),
                );
                offsets.sort_by(f32::total_cmp);
                check_policy()?;
                let id = if offsets.len() > 1 {
                    let mut bytes = [0u8; 16];
                    getrandom::fill(&mut bytes)
                        .map_err(|_| anyhow::anyhow!("Cannot issue monitor capture"))?;
                    Some(STANDARD.encode(bytes))
                } else {
                    None
                };
                let message =
                    if !target && capture.members.iter().all(|m| m.before.level_db.is_none()) {
                        Some("All selected sends are silent")
                    } else if id.is_none() {
                        Some("No common level change is available")
                    } else {
                        None
                    };
                let mut response = json!({
                    "status":"captured", "capture_id":id, "capture":capture,
                    "valid_for_ms":CAPTURE_LIFETIME.as_millis(),
                    "offsets_db":offsets, "message":message,
                });
                if let Some(off) = off_db {
                    let remaining = target::LIFETIME
                        .checked_sub(started.elapsed())
                        .ok_or_else(|| anyhow::anyhow!("Target review expired"))?;
                    response["valid_for_ms"] = json!(remaining.as_millis());
                    let review = prepared
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Target review unavailable"))?;
                    response["target"] =
                        target::descriptor(&capture, &fields, off, &offsets, review.identity()?)?;
                }
                if let Some(id) = id {
                    // Detach or role replacement changes this revision before
                    // revoking the permits. Keep the read guard until insertion
                    // so a late capture cannot repopulate a departed client.
                    let revisions = self.policy_revisions.read().unwrap();
                    anyhow::ensure!(
                        revisions.get(writer) == Some(&policy_revision),
                        "Monitor access changed. Review again."
                    );
                    self.monitor_groups.lock().unwrap().insert(
                        writer,
                        Pending {
                            created: if target { started } else { Instant::now() },
                            outputs: capture.destination.members.clone(),
                            off_db,
                            id,
                            epoch: req.epoch,
                            policy_revision,
                            driver: req.driver.clone(),
                            selection,
                            capabilities: caps,
                            offsets_db: offsets,
                            review: Some(Review {
                                target: prepared,
                                capture,
                                locks,
                                fields,
                            }),
                            interrupted: false,
                        },
                    );
                }
                Ok(response)
            }
            "move" => {
                let Review {
                    target: prepared,
                    capture,
                    locks,
                    fields,
                } = self.take_monitor_capture(
                    writer,
                    req,
                    &selection,
                    &caps,
                    off_db,
                    policy_revision,
                )?;
                let step = capture
                    .steps
                    .iter()
                    .find(|step| Some(step.offset_db) == req.offset_db)
                    .ok_or_else(|| anyhow::anyhow!("Choose a supported nonzero group offset"))?;
                let expected = Expected::group(&capture, step, &fields)?;
                let _lane = lane()?;
                let access =
                    || -> anyhow::Result<Vec<StripId>> {
                        let strips =
                            self.monitor_access(req, writer, &selection, Some(&capture), &locks)?;
                        permitted(&self.policy_of(writer), &strips, step, |db| {
                            driver.send_level_position(db)
                        })?;
                        check_policy()?;
                        // The provider may withdraw a send while an earlier one
                        // is being read back. Do not dispatch another write then.
                        let dropped = self.param_dropped.read().unwrap();
                        anyhow::ensure!(
                            !dropped.iter().any(|(driver, id)| driver == &req.driver
                                && fields.contains(&id.as_str())),
                            "Monitor send unavailable. Review again."
                        );
                        Ok(strips)
                    };
                let current = || -> anyhow::Result<()> {
                    let strips = access()?;
                    anyhow::ensure!(
                        current_profile()
                            && self.monitor_fields(&req.driver, &capture, &strips)? == fields,
                        "Monitor fields changed. Review again."
                    );
                    Ok(())
                };
                current()?;
                let check = || {
                    access()?;
                    anyhow::ensure!(
                        self.monitor_groups
                            .lock()
                            .unwrap()
                            .find(writer, req)
                            .is_some_and(|p| !p.interrupted
                                && p.review.is_none()
                                && (!target || p.created.elapsed() < p.lifetime())),
                        "Monitor move interrupted"
                    );
                    Ok(())
                };
                check()?;
                let started = Instant::now();
                let outcome = match prepared {
                    Some(t) => t.apply(step, &check, progress).await,
                    None => {
                        driver
                            .monitor_group_move(&selection, &capture, step, &check, progress)
                            .await
                    }
                };
                *attempted = outcome.is_ok()
                    || progress.attempted > 0
                    || progress.confirmed > 0
                    || !progress.readbacks.is_empty()
                    || progress.pending.is_some();
                // Stop may leave whole verified writes. Validate the entire batch,
                // including every linked leg, before publishing any observation.
                let evidence = (|| -> anyhow::Result<()> {
                    current()?;
                    expected.validate_sends(progress, started, outcome.is_ok())?;
                    self.publish_sends(progress, &[], None)
                })();
                if evidence.is_err() {
                    progress.confirmed = 0;
                    progress.pending = None;
                    progress.readbacks.clear();
                }
                let result = evidence.and(outcome).and_then(|()| check());
                if *attempted && result.is_err() && self.monitor_reads_ready(&req.driver, req.epoch) {
                    self.repair_batch(&req.driver, &[], &expected);
                }
                result?;
                Ok(json!({"status":"verified", "progress":progress}))
            }
            _ => anyhow::bail!("Invalid monitor group operation"),
        }
    }

    pub(super) async fn apply_monitor_group(
        &self,
        req: MonitorGroupCommand,
        writer: &str,
    ) -> Event {
        let mut attempted = false;
        let mut progress = Progress::default();
        let result = self
            .run_monitor_group(&req, writer, &mut progress, &mut attempted)
            .await;
        if attempted {
            self.note_write(writer);
            self.touch_holder_locks(writer);
        }
        let result = result.unwrap_or_else(|error| {
            let status = if attempted { "uncertain" } else { "rejected" };
            json!({"status":status, "message":error.to_string(), "progress":progress})
        });
        Event::MonitorGroupResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
