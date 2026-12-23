//! Contribution copies. Read individual leaves on the original session.
//! A bus pair shares a level write, but only its odd member has a pan leaf.
//! A stereo return is a single strip, unlike two linked input strips.
mod dispatch;
mod monitor_group;
pub use monitor_group::TargetMixReview;
mod presets;
mod protection;
mod reads;
use openfader_core::mix_copy::Source as MixSource;
use presets::Origin;
mod taps;
mod watch;
use reads::*;
pub(crate) use taps::TapAdmission;
use watch::MixWatch;

use super::*;
use dispatch::MonitorDispatch;
use openfader_core::{
    mix_copy::{
        Capabilities, Check, Contribution, CopyProgress, Endpoint, Plan, Progress, Readback, Row,
        Selection, SendParts,
    },
    monitor_group::Member,
    strip_index_for_key, strip_key_for_index, StripKind,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::{sync::atomic::Ordering, time::Duration};

pub(super) const SEND_INTERVALS: f32 = 160.0; // firmware level(161)
pub(crate) const TAP_LABELS: [&str; 6] = [
    "Input",
    "Pre EQ",
    "Post EQ",
    "Pre fader",
    "Post fader",
    "Subgroup",
];

// Firmware 1.20 couples send levels even with Fader/Mute linking off.
// LR faders follow that policy. Never choose one side's gain
// for the other or implicitly include a strip outside the selection.
fn reconcile_levels(rows: &mut [Row], enabled: bool) -> anyhow::Result<()> {
    fn skip(row: &mut Row, reason: &'static str) {
        row.level_members.clear();
        row.after = row.before.clone();
        row.quantized = false;
        if row.omissions.is_empty() {
            row.omissions.push(reason);
        }
    }

    for i in 0..rows.len() {
        let a = &rows[i];
        let Some(peer) = a.level_members.iter().find(|key| *key != &a.key) else {
            continue;
        };
        let Some(j) = rows.iter().position(|row| &row.key == peer) else {
            skip(&mut rows[i], "Select both linked inputs");
            continue;
        };
        let b = &rows[j];
        anyhow::ensure!(
            a.level_members == b.level_members,
            "Input pairing changed while reading"
        );
        if j < i {
            continue;
        }
        let reason = if !enabled {
            "Fader/Mute link is off"
        } else if !a.omissions.is_empty() || !b.omissions.is_empty() {
            "Linked partner unavailable"
        } else if a.source.normalized != b.source.normalized
            || a.before.normalized != b.before.normalized
            || a.after.normalized != b.after.normalized
            || a.before.tap_value != b.before.tap_value
            || a.after.tap_value != b.after.tap_value
        {
            "Linked input levels differ"
        } else {
            continue;
        };
        skip(&mut rows[i], reason);
        skip(&mut rows[j], reason);
    }
    Ok(())
}

impl XAirDriver {
    pub fn mix_copy_capabilities(&self) -> Option<Capabilities> {
        if !self.connected.load(Ordering::Acquire) || !self.known_model() {
            return None;
        }
        let mut caps = Capabilities {
            sources: vec![],
            destinations: vec![],
            strips: vec![],
            min_db: mix::SEND_MIN_DB,
            max_db: mix::SEND_MAX_DB,
            off_db: mix::wire_to_send_db(0.0).ok()?,
            destination_mute: true,
            preset_layout: Some(presets::LAYOUT),
            // A send is only closed by its level here, so the destination
            // has to be muted for the time of a copy.
            live: false,
            parts: vec![],
            pan_range: Some([mix::PAN_MIN, mix::PAN_MAX]),
        };
        for family in XAIR_TOPOLOGY {
            for index in family.first..family.end() {
                let key = strip_key_for_index(&XAIR_TOPOLOGY, index)?;
                match family.kind {
                    StripKind::Main => caps.sources.push(key),
                    StripKind::Bus => {
                        let slot = bus_slot(&key).ok()?;
                        caps.parts.push(SendParts {
                            key: key.clone(),
                            level: format!("send{slot}_level"),
                            on: None,
                            pan: (slot % 2 == 1).then(|| format!("send{slot}_pan")),
                            tap: Some(format!("send{slot}_tap")),
                            tap_with: vec![],
                        });
                        caps.sources.push(key.clone());
                        caps.destinations.push(key);
                    }
                    StripKind::In | StripKind::Ret => caps.strips.push(key),
                    _ => {}
                }
            }
        }
        Some(caps)
    }

    // Matched selector reads can reveal a repatch and its reversal without
    // producing any unsolicited push. Keep the observed revision private
    // alongside the exact selector values in every reviewed contribution.
    fn monitor_route_revision(&self, strip: StripId) -> u64 {
        match self.preamp_scope.routes.get(usize::from(strip.0)) {
            Some(revision) => revision.load(Ordering::Acquire),
            None => self.return_reviews.lock().unwrap().selector_revision(strip),
        }
    }

    // Re-reading the plan checks the original revisions. Also pin all selected
    // members throughout execution, including previously verified rows, so
    // the next write cannot slip through after another owner took a send.
    fn monitor_guard<'a>(
        &'a self,
        keys: &[String],
        check: Check<'a>,
    ) -> anyhow::Result<impl Fn() -> anyhow::Result<()> + Send + Sync + 'a> {
        let pins = keys
            .iter()
            .map(|key| {
                let strip = strip_id(key)?;
                Ok((strip, self.monitor_route_revision(strip)))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(move || {
            check()?;
            anyhow::ensure!(
                pins.iter()
                    .all(|&(strip, rev)| self.monitor_route_revision(strip) == rev),
                "Monitor input changed. Review again."
            );
            Ok(())
        })
    }

    async fn monitor_member(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<(Member, u16)> {
        let (member, tap, _) = self.monitor_sample(session, destination, key).await?;
        Ok((member, tap))
    }

    async fn monitor_sample(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<(Member, u16, String)> {
        let strip = strip_id(key)?;
        let (kind, root) = strip_root(strip.0)?;
        let revision = self.monitor_route_revision(strip);
        let (route, linked, logical) = match kind {
            StripKind::In => {
                let (r, linked) =
                    tokio::try_join!(self.input_route(strip), self.read_stereo_link(strip))?;
                (
                    json!([r.analog, r.usb, r.bank]),
                    linked,
                    r.active_label(self.model_facts()),
                )
            }
            StripKind::Ret => {
                let r = self.return_route(strip).await?;
                let active = if r.bank == 0 {
                    "Local".to_owned()
                } else {
                    format!("USB pair {}", r.usb_pair + 1)
                };
                (json!([r.usb_pair, r.bank]), false, active)
            }
            _ => anyhow::bail!("Unsupported contribution {key}"),
        };
        let (name, on, (before, tap)) = tokio::try_join!(
            name(session, &root),
            switch(session, strip_mix_on(&root)),
            monitor(session, &root, destination)
        )?;
        let mut level_members = Vec::new();
        if linked {
            let (pair, _) = assignments::channel_link_address(strip)?;
            for index in [pair * 2, pair * 2 + 1] {
                level_members.push(
                    strip_key_for_index(&XAIR_TOPOLOGY, index)
                        .ok_or_else(|| anyhow::anyhow!("Missing stereo input"))?,
                );
            }
        }
        Ok((
            Member {
                level_members,
                key: key.to_owned(),
                name,
                muted: !on,
                before,
                identity: json!([route, linked, revision]),
            },
            tap,
            logical,
        ))
    }

    async fn copy_row(
        &self,
        session: &OscSession,
        source: &Endpoint,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<Row> {
        let (member, _) = self.monitor_member(session, destination, key).await?;
        let (_, root) = strip_root(strip_id(key)?.0)?;
        let before = member.before;
        let (from, assigned) = if source.key == "main" {
            let (level, pan, assigned) = tokio::try_join!(
                unit(session, strip_mix_fader(&root)),
                unit(session, format!("{root}/mix/pan")),
                switch(session, mix::mix_lr(&root))
            )?;
            (
                Contribution {
                    level_db: db(level)?,
                    normalized: level,
                    pan: Some(mix::wire_to_pan(pan)?),
                    tap: None,
                    tap_value: None,
                    on: None,
                    subgroup: None,
                },
                assigned,
            )
        } else {
            (monitor(session, &root, source).await?.0, true)
        };
        let mut after = before.clone();
        let mut omissions = vec![];
        let subgroup = Some(TAP_LABELS[mix::TAP_MAX as usize]);
        if !assigned {
            omissions.push("Not assigned to LR");
        }
        if from.tap.as_deref() == subgroup {
            omissions.push("Source uses subgroup mode");
        }
        if before.tap.as_deref() == subgroup {
            omissions.push("Destination uses subgroup mode");
        }
        let mut quantized = false;
        if omissions.is_empty() {
            // The fine LR fader and the bus send share the same law, but
            // differ in resolution. Never silently turn a finite signal off.
            let wire = (from.normalized * SEND_INTERVALS).round() / SEND_INTERVALS;
            if wire == 0.0 && from.normalized != 0.0 {
                omissions.push("Below the first audible send step");
            } else {
                after.normalized = wire;
                after.level_db = db(wire)?;
                quantized = wire != from.normalized;
                if source.stereo && destination.stereo {
                    after.pan = from.pan;
                }
                if from.tap_value.is_some() {
                    after.tap = from.tap.clone();
                    after.tap_value = from.tap_value;
                }
            }
        }
        Ok(Row {
            key: member.key,
            level_members: member.level_members,
            name: member.name,
            muted: member.muted,
            source: from,
            before,
            after,
            quantized,
            omissions,
            route: None,
            identity: json!([member.identity, assigned]),
        })
    }

    async fn copy_rows(
        &self,
        session: &OscSession,
        origin: Origin<'_>,
        destination: &Endpoint,
        keys: &[String],
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Vec<Row>> {
        let source = match origin {
            Origin::Live(mix) => mix,
            Origin::Capture | Origin::Saved(_) => {
                let saved = if let Origin::Saved(preset) = origin {
                    Some(preset)
                } else {
                    None
                };
                return self
                    .preset_rows(session, saved, destination, keys, generation, check)
                    .await;
            }
        };
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            self.copy_ready(generation, check)?;
            rows.push(self.copy_row(session, source, destination, key).await?);
        }
        if rows.iter().any(|row| !row.level_members.is_empty()) {
            let linked =
                source.key != "main" || switch(session, "/config/linkcfg/fdrmute".into()).await?;
            reconcile_levels(&mut rows, linked)?;
        }
        // This is informational. It does not prevent a level copy.
        if source.stereo != destination.stereo {
            for row in rows.iter_mut().filter(|row| row.omissions.is_empty()) {
                row.omissions.push("Pan requires two stereo mixes");
            }
        }
        self.copy_ready(generation, check)?;
        Ok(rows)
    }

    fn copy_ready(&self, generation: u64, check: Check<'_>) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.known_model()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.bus_link_pending.load(Ordering::Acquire) == 0,
            "Mixer session or bus links changed"
        );
        check()
    }

    async fn copy_capture(
        &self,
        session: &OscSession,
        selection: &Selection,
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Plan> {
        self.copy_ready(generation, check)?;
        let caps = self
            .mix_copy_capabilities()
            .ok_or_else(|| anyhow::anyhow!("Mix copy unavailable"))?;
        let mut unique = std::collections::HashSet::new();
        anyhow::ensure!(
            caps.destinations.contains(&selection.destination)
                && !selection.strips.is_empty()
                && selection.strips.len() <= caps.strips.len()
                && selection
                    .strips
                    .iter()
                    .all(|k| caps.strips.contains(k) && unique.insert(k)),
            "Invalid mix selection"
        );
        let source = match &selection.source {
            MixSource::Live(key) => {
                anyhow::ensure!(caps.sources.contains(key), "Invalid mix source");
                Some(endpoint(session, key).await?)
            }
            MixSource::Capture | MixSource::Saved(_) => {
                anyhow::ensure!(selection.strips == caps.strips, "Incomplete monitor preset");
                if let MixSource::Saved(saved) = &selection.source {
                    saved.validate(&caps)?;
                }
                None
            }
        };
        let destination = if matches!(selection.source, MixSource::Capture) {
            endpoint(session, &selection.destination).await?
        } else {
            copy_destination(session, &selection.destination).await?
        };
        anyhow::ensure!(
            source.as_ref().is_none_or(|mix| {
                !destination
                    .members
                    .iter()
                    .any(|key| mix.members.contains(key))
            }),
            "Choose different mixes"
        );
        let rows = self
            .copy_rows(
                session,
                Origin::new(&selection.source, source.as_ref())?,
                &destination,
                &selection.strips,
                generation,
                check,
            )
            .await?;
        Ok(Plan {
            source,
            destination,
            rows,
            generation,
        })
    }

    pub async fn mix_copy_preview(
        &self,
        selection: &Selection,
        check: Check<'_>,
    ) -> anyhow::Result<Plan> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let plan = self
            .copy_capture(&session, selection, generation, check)
            .await?;
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == plan,
            "Mix changed while reading. Preview again."
        );
        Ok(plan)
    }

    pub async fn mix_copy_apply(
        &self,
        selection: &Selection,
        plan: &Plan,
        mute_destination: bool,
        check: Check<'_>,
        outcome: &mut CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(selection.source, MixSource::Capture)
                && plan.rows.iter().any(|r| r.writes() > 0)
                && plan.destination.muted == Some(!mute_destination),
            "Review the destination mute before copying"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let generation = plan.generation;
        let guard = self.monitor_guard(&selection.strips, check)?;
        let check: Check<'_> = &guard;
        let source = plan.source.as_ref();
        let origin = Origin::new(&selection.source, source)?;
        let mut watch = MixWatch::new(
            &session,
            source,
            &plan.destination,
            plan.rows.iter().map(|row| &row.key),
            mute_destination && plan.destination.members.len() > 1
                || source.is_some_and(|mix| mix.key == "main")
                    && plan.rows.iter().any(|row| !row.level_members.is_empty()),
        )?;
        // Complete preflight before the first write. A client cannot supply
        // arbitrary target levels, even via a malformed or incomplete plan.
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == *plan,
            "Mix changed since preview. Preview again."
        );
        let leader = &plan.destination.members[0];
        let dispatch = MonitorDispatch::new(self, &session, &plan.destination, generation, check)?;
        dispatch.check_pairing().await?;
        for row in plan.rows.iter().filter(|row| row.changes() > 0) {
            dispatch
                .with_inputs(&row.level_members)?
                .preflight(&row.key)?;
        }
        watch.check()?;
        let mut expected = plan.clone();
        expected.destination.muted = Some(true);
        dispatch
            .protect(source, &expected.destination, &mut watch, outcome)
            .await?;
        let progress = &mut outcome.sends;
        for row in plan.rows.iter().filter(|r| r.level_scope()[0] == r.key) {
            let keys = row.level_scope();
            let mut group = keys
                .iter()
                .map(|key| {
                    plan.rows
                        .iter()
                        .find(|r| &r.key == key)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("Missing linked input {key}"))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let dispatch = dispatch.with_inputs(&row.level_members)?;
            // Tap and pan both inputs before raising their shared level. When
            // attenuating, lower the shared level first.
            let mut edits = Vec::new();
            let level_changed = row.before.level_db != row.after.level_db;
            let raising = row.after.normalized > row.before.normalized;
            if level_changed && !raising {
                edits.push((0, "level"));
            }
            if row.changed("tap") {
                edits.push((0, "tap"));
            }
            for (index, input) in group.iter().enumerate() {
                if input.before.pan != input.after.pan {
                    edits.push((index, "pan"));
                }
            }
            if level_changed && raising {
                edits.push((0, "level"));
            }
            for (index, leaf) in edits {
                let row = &group[index];
                // Hold the same lanes as link and route writes only around
                // this field. Re-read after acquiring, even on a second field.
                let _dispatch = self.bus_dispatch.write().await;
                let _preamp = self.preamp_write.lock().await;
                self.copy_ready(generation, check)?;
                if let Some(live) = source {
                    anyhow::ensure!(
                        endpoint(&session, &live.key).await? == *live,
                        "Source mix or master changed"
                    );
                }
                let destination = &expected.destination;
                dispatch.check_pairing().await?;
                anyhow::ensure!(
                    self.copy_rows(&session, origin, destination, keys, generation, check)
                        .await?
                        == group,
                    "Contribution changed on {}",
                    row.key
                );
                // Do not let two previously independent buses become the
                // same mix between the level capture and dispatch.
                anyhow::ensure!(
                    match source {
                        Some(live) if live.key != "main" =>
                            bus_members(&session, &live.key).await? == live.members,
                        _ => true,
                    } && copy_destination(&session, &destination.key).await? == *destination,
                    "Mix pairing, destination mute or master changed before dispatch"
                );
                let wire = if leaf == "level" {
                    row.after.normalized
                } else if leaf == "tap" {
                    let tap = row.after.tap_value;
                    f32::from(tap.ok_or_else(|| anyhow::anyhow!("Missing tap"))?)
                } else {
                    let pan = row
                        .after
                        .pan
                        .ok_or_else(|| anyhow::anyhow!("Missing stereo pan"))?;
                    if source.is_none() {
                        presets::pan_wire(pan)?
                    } else {
                        mix::pan_to_wire(pan)?
                    }
                };

                // The row checks can wait behind other reads. Sample each local
                // master again immediately before the socket admission check.
                watch.confirm_muted(&session).await?;
                dispatch
                    .send(&row.key, leaf, wire, &mut watch, progress)
                    .await?;
                let prior = group.clone();
                if leaf == "level" {
                    for input in &mut group {
                        input.before.level_db = input.after.level_db;
                        input.before.normalized = input.after.normalized;
                    }
                } else if leaf == "tap" {
                    for input in &mut group {
                        input.before.tap = input.after.tap.clone();
                        input.before.tap_value = input.after.tap_value;
                    }
                } else {
                    group[index].before.pan = group[index].after.pan;
                }
                // A single delayed old echo can satisfy a query. Require two
                // complete desired samples without ever retrying the write.
                let mut old_seen = false;
                let mut matched = false;
                let (observed, started) = loop {
                    self.copy_ready(generation, check)?;
                    let started = std::time::Instant::now();
                    let actual = self
                        .copy_rows(&session, origin, destination, keys, generation, check)
                        .await?;
                    if actual == group {
                        if matched {
                            break (actual, started);
                        }
                        matched = true;
                    } else if !old_seen && actual == prior {
                        old_seen = true;
                        matched = false;
                    } else {
                        anyhow::bail!("Unexpected readback on {}. Check the mixer.", keys[index]);
                    }
                };
                for (i, input) in observed.iter().enumerate() {
                    for member in &destination.members {
                        if leaf == "pan" && (i != index || member != leader) {
                            continue;
                        }
                        progress.readbacks.push(Readback {
                            key: input.key.clone(),
                            field: format!("send{}_{leaf}", bus_slot(member)?),
                            started,
                            value: match leaf {
                                "level" => mix::wire_to_send_db(input.before.normalized)?,
                                "tap" => wire,
                                _ => input
                                    .before
                                    .pan
                                    .ok_or_else(|| anyhow::anyhow!("Pan readback missing"))?,
                            },
                        });
                    }
                }
                progress.confirmed += 1;
                progress.pending = None;
                watch.check()?;
            }
        }
        // Include skipped and unchanged rows, the source mix and its routing,
        // masters and coupling. A mismatch never triggers a corrective write.
        for row in &mut expected.rows {
            if row.before.level_db != row.after.level_db {
                row.before.normalized = row.after.normalized;
                row.before.level_db = row.after.level_db;
            }
            row.before.pan = row.after.pan;
            row.before.tap = row.after.tap.clone();
            row.before.tap_value = row.after.tap_value;
        }
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == expected,
            "Mix changed during final verification. Check the mixer."
        );
        let started = std::time::Instant::now();
        watch.confirm_muted(&session).await?;
        self.copy_ready(generation, check)?;
        outcome.mute_observed = Some(started);
        outcome.destination_muted = Some(true);
        Ok(())
    }
}
