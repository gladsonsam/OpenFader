//! Short-lived, per-client mix previews. Mixing remains possible while the
//! operator reviews a plan. Only read-only review accepts a saved mix.
mod locks;
mod receipts;
mod taps;
use super::*;
use crate::protocol::MixCopyCommand;
pub(super) use locks::ReviewedLocks;
pub(super) use receipts::Expected;
use openfader_core::mix_copy::{Capabilities, CopyProgress, Plan, Preset, Selection, Source};
use serde::Deserialize;

const PREVIEW_LIFETIME: Duration = Duration::from_secs(60);
const MAX_STRIPS: usize = 256;

#[derive(Default)]
pub(crate) struct MixCopies {
    copies: HashMap<String, Pending>,
    taps: HashMap<String, taps::Pending>,
}

struct Pending {
    created: Instant,
    id: String,
    epoch: u64,
    policy_revision: u64,
    locks: ReviewedLocks,
    driver: String,
    selection: Selection,
    capabilities: Capabilities,
    plan: Plan,
    expected: receipts::Expected,
}

fn selection(
    req: &MixCopyCommand,
    caps: &Capabilities,
    pending: Option<&Pending>,
) -> anyhow::Result<Selection> {
    let destination = req
        .destination
        .as_ref()
        .filter(|key| caps.destinations.contains(key))
        .ok_or_else(|| anyhow::anyhow!("Choose a monitor destination"))?;
    let source = match req.operation.as_str() {
        "capture_preset" => Source::Capture,
        "preview_preset" => {
            let value = req
                .preset
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Missing monitor preset"))?;
            let preset = Preset::deserialize(value)
                .map_err(|_| anyhow::anyhow!("Invalid monitor preset"))?;
            preset.validate(caps)?;
            Source::Saved(preset)
        }
        "apply" if pending.is_some_and(|p| matches!(p.selection.source, Source::Saved(_))) => {
            pending.unwrap().selection.source.clone()
        }
        "preview" | "apply" => {
            let key = req
                .source
                .as_ref()
                .filter(|key| *key != destination && caps.sources.contains(key))
                .ok_or_else(|| anyhow::anyhow!("Choose a different mix source"))?;
            Source::Live(key.clone())
        }
        _ => anyhow::bail!("Invalid mix operation"),
    };
    if source.live_key().is_none() {
        anyhow::ensure!(
            caps.preset_layout.is_some() && req.source.is_none() && req.strips.is_none(),
            "Preset requires the full monitor mix"
        );
    }
    let strips = req.strips.as_ref().unwrap_or(&caps.strips);
    let mut seen = HashSet::new();
    anyhow::ensure!(
        (1..=MAX_STRIPS).contains(&strips.len())
            && strips.len() <= caps.strips.len()
            && strips
                .iter()
                .all(|key| key.len() <= 128 && caps.strips.contains(key) && seen.insert(key)),
        "Choose distinct, supported strips"
    );
    Ok(Selection {
        source,
        destination: destination.clone(),
        strips: strips.clone(),
    })
}

fn verify_plan(selection: &Selection, caps: &Capabilities, plan: &Plan) -> anyhow::Result<usize> {
    let dest = &plan.destination;
    let source_stereo = match (&selection.source, &plan.source) {
        (Source::Live(key), Some(mix)) => {
            anyhow::ensure!(
                key == &mix.key
                    && mix.members.contains(key)
                    && mix
                        .members
                        .iter()
                        .all(|k| caps.sources.contains(k) && !dest.members.contains(k)),
                "Source mix changed or overlaps"
            );
            mix.stereo
        }
        (Source::Capture, None) => {
            anyhow::ensure!(
                plan.rows.iter().all(|row| row.before == row.after),
                "Capture cannot change a send"
            );
            dest.stereo
        }
        (Source::Saved(preset), None) => {
            anyhow::ensure!(
                preset.is_made_by(caps, plan)?,
                "Preset no longer matches the monitor layout"
            );
            preset.stereo
        }
        _ => anyhow::bail!("Unexpected monitor source"),
    };
    anyhow::ensure!(
        caps.off_db.is_finite()
            && dest.key == selection.destination
            && dest.members.contains(&dest.key)
            && dest.members.iter().all(|k| caps.destinations.contains(k))
            && dest.members.iter().collect::<HashSet<_>>().len() == dest.members.len()
            && plan.rows.len() == selection.strips.len(),
        "Mix membership changed"
    );
    anyhow::ensure!(
        dest.muted.is_none() == (caps.live || matches!(selection.source, Source::Capture)),
        "Unexpected destination mute state"
    );
    // A mix that stays open also takes the switches and taps of a saved one.
    let whole = match selection.source {
        Source::Live(_) => true,
        Source::Saved(_) => caps.live,
        Source::Capture => false,
    };
    let parts = caps
        .parts_of(&dest.members[0])
        .ok_or_else(|| anyhow::anyhow!("Unknown sends of this mix"))?;
    // A copy cannot change what these sends do not have, or what they share
    // with a mix that takes no part.
    let tap_free = whole
        && parts.tap.is_some()
        && parts.tap_with.iter().all(|key| dest.members.contains(key));
    let on_free = whole && parts.on.is_some();
    let mut changes = 0;
    for (key, row) in selection.strips.iter().zip(&plan.rows) {
        let after = &row.after;
        anyhow::ensure!(
            key == &row.key
                && (after.tap_value == row.before.tap_value) == (after.tap == row.before.tap)
                && (after.tap == row.before.tap || tap_free && after.tap.is_some())
                && (after.on == row.before.on || on_free && after.on.is_some())
                && after.subgroup == row.before.subgroup
                && after
                    .level_db
                    .is_none_or(|db| db.is_finite() && (caps.min_db..=caps.max_db).contains(&db))
                && (0.0..=1.0).contains(&after.normalized)
                && (after.pan == row.before.pan
                    || (source_stereo
                        && dest.stereo
                        && after.pan.is_some_and(|pan| pan.is_finite()
                            && caps
                                .pan_range
                                .is_some_and(|[lo, hi]| (lo..=hi).contains(&pan))))),
            "Invalid mix-copy contribution for {key}"
        );
        if !row.level_members.is_empty() {
            let mut seen = HashSet::new();
            anyhow::ensure!(
                row.level_members.len() >= 2
                    && row.level_members.contains(key)
                    && row.level_members.iter().all(|member| {
                        seen.insert(member)
                            && plan.rows.iter().any(|peer| {
                                &peer.key == member
                                    && peer.level_members == row.level_members
                                    && peer.before.level_db == row.before.level_db
                                    && peer.before.normalized == row.before.normalized
                                    && peer.before.on == row.before.on
                                    && peer.before.tap_value == row.before.tap_value
                                    && peer.after.on == after.on
                                    && peer.after.tap_value == after.tap_value
                                    && peer.after.level_db == after.level_db
                                    && peer.after.normalized == after.normalized
                            })
                    }),
                "Invalid shared level for {key}"
            );
        }
        changes += row.writes();
    }
    anyhow::ensure!(
        changes == 0 || caps.live || dest.muted == Some(true) || caps.destination_mute,
        "Mute the destination first"
    );
    Ok(changes)
}

/// Whether the review said what happens to the destination: a mix that stays
/// open is never muted, and any other is muted first or was already.
fn ready_to_change(live: bool, muted: Option<bool>, mute: bool) -> bool {
    if live {
        muted.is_none() && !mute
    } else {
        muted == Some(!mute)
    }
}

/// A copy may close an open destination only for a writer who could do so.
fn allow_destination_mute(
    policy: &Policy,
    strip: StripId,
    topology: impl FnOnce() -> Vec<openfader_core::StripFamily>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        policy.allow_master_mute().is_ok()
            && policy.allow_direct_edit(strip, topology).is_ok()
            && policy.allow_mute(strip).is_ok(),
        "Mute the destination first"
    );
    Ok(())
}

impl Engine {
    // A departing writer loses authority immediately. A read-only repair for
    // the remaining clients still belongs to the same live mixer session.
    pub(super) fn monitor_reads_ready(&self, driver: &str, epoch: u64) -> bool {
        self.active_driver() == driver
            && self.connection_gen.load(Ordering::Acquire) == epoch
            && !self.offline.read().unwrap().active
            && !self.reads_suspended.load(Ordering::Acquire)
            && self.hydrating.load(Ordering::Acquire) == 0
    }

    pub(super) fn mix_session(&self, driver: &str, epoch: u64, writer: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.has_client(writer) && self.monitor_reads_ready(driver, epoch),
            "Monitor session changed or not ready"
        );
        Ok(())
    }

    fn mix_access(
        &self,
        req: &MixCopyCommand,
        writer: &str,
        selection: &Selection,
        plan: Option<&Plan>,
        locks: &ReviewedLocks,
    ) -> anyhow::Result<()> {
        self.mix_session(&req.driver, req.epoch, writer)?;
        locks.monitor_link(self)?;
        let topology = self.driver_topology(&req.driver);
        let policy = self.policy_of(writer);
        let member = |key: &str| -> anyhow::Result<StripId> {
            let index = openfader_core::strip_index_for_key(&topology, key)
                .ok_or_else(|| anyhow::anyhow!("Missing mix member {key}"))?;
            anyhow::ensure!(
                openfader_core::strip_key_for_index(&topology, index).as_deref() == Some(key),
                "Mix member identity changed"
            );
            let strip = StripId(u16::try_from(index)?);
            policy.allow_strip(strip)?;
            if topology
                .iter()
                .any(|f| f.contains(index) && f.kind == openfader_core::StripKind::Main)
            {
                policy.allow_master()?;
            }
            locks.check(self, writer, strip, key)?;
            Ok(strip)
        };
        if let Some(plan) = plan {
            for key in plan.source.iter().flat_map(|mix| &mix.members) {
                member(key)?;
            }
            let will_mute = plan.destination.muted == Some(false)
                && plan.rows.iter().any(|row| row.writes() > 0);
            for key in &plan.destination.members {
                let strip = member(key)?;
                if will_mute {
                    allow_destination_mute(&policy, strip, || topology.clone())?;
                }
            }
            for row in &plan.rows {
                let strip = member(&row.key)?;
                if row.changes() > 0 {
                    policy.allow_source(strip, || topology.clone())?;
                }
                // Where a send is taken from is a setting of the channel.
                if row.changed("tap") {
                    policy.allow_direct_edit(strip, || topology.clone())?;
                }
            }
        } else {
            if let Some(key) = selection.source.live_key() {
                member(key)?;
            }
            member(&selection.destination)?;
            for key in &selection.strips {
                member(key)?;
            }
        }
        Ok(())
    }

    pub(super) async fn apply_mix_copy(
        &self,
        req: MixCopyCommand,
        writer: &str,
        _out: &mut Vec<Event>,
    ) -> Event {
        let mut progress = CopyProgress::default();
        let mut attempted = false;
        let result: anyhow::Result<Value> = async {
            anyhow::ensure!(!req.request_id.is_empty() && req.request_id.len() <= 128
                && req.driver.len() <= 128 && req.operation.len() <= 16
                && req.source.iter().chain(&req.destination).all(|key| key.len() <= 128)
                && req.preview_id.as_ref().is_none_or(|id| id.len() <= 128),
                "Invalid mix copy request");
            anyhow::ensure!(req.operation == "apply" || req.mute_destination.is_none(),
                "Mute approval is only valid when applying a reviewed copy");
            anyhow::ensure!(req.operation == "preview_preset" || req.preset.is_none(),
                "A preset is only accepted for review");
            self.mix_session(&req.driver, req.epoch, writer)?;
            let driver = self.drv(&req.driver);
            let Some(caps) = driver.mix_copy_capabilities() else {
                return Ok(json!({"status":"unsupported", "message":"Mix copy unavailable on this connection"}));
            };
            if req.operation == "inspect" {
                anyhow::ensure!(req.source.is_none() && req.destination.is_none() && req.strips.is_none() && req.preview_id.is_none(), "Unexpected mix selection");
                return Ok(json!({"status":"available", "capabilities":caps}));
            }
            if matches!(req.operation.as_str(), "capture_preset" | "preview_preset") && caps.preset_layout.is_none() {
                return Ok(json!({"status":"unsupported", "message":"Monitor presets unavailable"}));
            }
            let mut sessions = self.mix_copies.try_lock().map_err(|_| anyhow::anyhow!("Mix copy already in progress"))?;
            sessions.taps.remove(writer);
            sessions.copies.retain(|client, p| p.epoch == req.epoch && p.created.elapsed() < PREVIEW_LIFETIME && self.has_client(client));
            let pending = sessions.copies.remove(writer);
            // A preset apply has no live source. Check its single-use review
            // before interpreting an expired request as a live copy.
            let locks = if req.operation == "apply" {
                pending.as_ref().ok_or_else(|| anyhow::anyhow!("Preview expired or already used"))?.locks.clone()
            } else {
                ReviewedLocks::capture(self)
            };
            let selection = selection(&req, &caps, pending.as_ref())?;
            let policy_revision = self.client_policy_revision(writer)
                .ok_or_else(|| anyhow::anyhow!("Mix copy client disconnected"))?;
            let access = |plan: Option<&Plan>| -> anyhow::Result<()> {
                self.mix_access(&req, writer, &selection, plan, &locks)?;
                anyhow::ensure!(
                    self.client_policy_revision(writer) == Some(policy_revision),
                    "Mix copy access changed. Review again."
                );
                Ok(())
            };
            access(None)?;
            match req.operation.as_str() {
                "preview" | "capture_preset" | "preview_preset" if req.preview_id.is_none() => {
                    let check = || access(None);
                    let plan = driver.mix_copy_preview(&selection, &check).await?;
                    let changes = verify_plan(&selection, &caps, &plan)?;
                    let expected = self.mix_expected(&req.driver, &plan, &caps)?;
                    access(Some(&plan))?;
                    anyhow::ensure!(driver.mix_copy_capabilities().as_ref() == Some(&caps),
                        "Monitor layout changed while reading");
                    if matches!(selection.source, Source::Capture) {
                        let preset = Preset::from_plan(&caps, &plan)?;
                        anyhow::ensure!(serde_json::to_vec(&preset)?.len() <= 124 * 1024, "Monitor preset too large");
                        return Ok(json!({"status":"captured","destination":plan.destination,"preset":preset}));
                    }
                    let id = if changes == 0 {
                        None
                    } else {
                        let mut bytes = [0u8; 16];
                        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Cannot create mix preview"))?;
                        Some(STANDARD.encode(bytes))
                    };
                    let preview = json!({"status":"preview","preview_id":id,"changes":changes,"plan":plan});
                    if let Some(id) = id {
                        sessions.copies.insert(writer.to_owned(), Pending { created: Instant::now(), id, epoch: req.epoch,
                            policy_revision, locks, driver: req.driver.clone(), selection, capabilities:caps, plan, expected });
                    }
                    Ok(preview)
                }
                "apply" => {
                    let pending = pending.ok_or_else(|| anyhow::anyhow!("Preview expired or already used"))?;
                    anyhow::ensure!(pending.policy_revision == policy_revision,
                        "Mix copy access changed. Review again.");
                    anyhow::ensure!(req.preview_id.as_ref() == Some(&pending.id)
                        && pending.driver == req.driver && pending.selection == selection && pending.capabilities == caps,
                        "Preview no longer matches this mix");
                    let plan = &pending.plan;
                    let changes = verify_plan(&selection, &caps, plan)?;
                    let current_fields = || -> anyhow::Result<()> {
                        anyhow::ensure!(driver.mix_copy_capabilities().as_ref() == Some(&caps)
                            && pending.expected == self.mix_expected(&req.driver, plan, &caps)?,
                            "Mix fields changed. Review again.");
                        Ok(())
                    };
                    current_fields()?;
                    let mute_destination = req.mute_destination.unwrap_or(false);
                    anyhow::ensure!(changes > 0 && ready_to_change(caps.live, plan.destination.muted, mute_destination),
                        "Review the destination mute before copying");
                    anyhow::ensure!(self.reserve_native_request(writer, req.epoch, &req.request_id),
                        "Duplicate mix copy request or session changed");
                    let check = || {
                        // The same cancellation path as other native operations
                        // can interrupt a multi-strip apply between dispatches.
                        anyhow::ensure!(self.native_access(writer, &req.driver, req.epoch, &req.request_id, false),
                            "Mix copy interrupted. Check the mixer.");
                        access(Some(plan))
                    };
                    check()?;
                    let _lane = crate::engine::turn(&self.native_lane).await.map_err(|_| anyhow::anyhow!("Another mixer operation is active"))?;
                    let started = Instant::now();
                    let outcome = driver.mix_copy_apply(&selection, plan, mute_destination, &check, &mut progress).await;
                    // A malformed response claiming success or containing reads
                    // without an attempt counter must not imply nothing happened.
                    attempted = outcome.is_ok() || progress.mute_attempted || progress.sends.attempted > 0
                        || progress.sends.confirmed > 0 || !progress.sends.readbacks.is_empty()
                        || progress.sends.pending.is_some() || progress.mute_observed.is_some();
                    // A stopped copy may still have confirmed whole writes.
                    // Validate *all* evidence before changing even one cache key.
                    let evidence = (|| -> anyhow::Result<()> {
                        access(Some(plan))?;
                        current_fields()?;
                        pending.expected.validate(&progress, started, outcome.is_ok(), (!caps.live).then_some(mute_destination))?;
                        self.publish_batch(&plan.destination.members, &progress)
                    })();
                    if evidence.is_err() {
                        progress.sends.confirmed = 0;
                        progress.sends.readbacks.clear();
                        progress.sends.pending = None;
                    }
                    let result = evidence.and(outcome).and_then(|()| check());
                    if attempted && result.is_err() && self.monitor_reads_ready(&req.driver, req.epoch) {
                        self.repair_batch(&req.driver, &plan.destination.members, &pending.expected);
                    }
                    result?;
                    Ok(json!({"status":"verified","progress":progress}))
                }
                _ => anyhow::bail!("Invalid mix copy operation or preview ID"),
            }
        }.await;
        if attempted {
            self.note_write(writer);
            self.touch_holder_locks(writer);
        }
        let result = result.unwrap_or_else(|error| {
            progress.destination_muted = None;
            let status = if !attempted { "rejected" } else { "uncertain" };
            json!({"status":status,"message":error.to_string(),"progress":progress})
        });
        Event::MixCopyResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
