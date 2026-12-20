//! A monitor group is a relative edit of one mix. No DCA, assignment,
//! mute, tap, pan, master, or main mix is written.

use super::*;
use openfader_core::monitor_group::{Capabilities, Capture, Selection, Step, Target};
use std::collections::BTreeMap;

mod target_mix;
pub use target_mix::TargetMixReview;
pub(super) use target_mix::TargetSource;

// The piecewise level(161) law has quarter-dB resolution in its finest
// region. Compare integer ticks so wire float noise cannot change ratios.
fn ticks(db: f32) -> anyhow::Result<i16> {
    let tick = (db * 4.0).round();
    anyhow::ensure!(
        (db * 4.0 - tick).abs() < 0.0001,
        "Unknown native send level"
    );
    Ok(tick as i16)
}

fn common_steps(members: &[Member]) -> anyhow::Result<Vec<Step>> {
    let baseline = members
        .iter()
        .map(|member| member.before.level_db.map(ticks).transpose())
        .collect::<anyhow::Result<Vec<_>>>()?;
    let Some(first) = baseline.iter().flatten().next() else {
        return Ok(Vec::new());
    };
    let mut grid = BTreeMap::new();
    // Zero is the silence sentinel. Never turn an audible send off.
    for index in 1..=SEND_INTERVALS as u16 {
        let wire = f32::from(index) / SEND_INTERVALS;
        grid.insert(ticks(mix::wire_to_send_db(wire)?)?, wire);
    }
    let mut steps = Vec::new();
    for candidate in grid.keys() {
        let delta = candidate - first;
        if delta == 0 {
            continue;
        }
        let targets = baseline
            .iter()
            .map(|level| {
                let Some(tick) = level else {
                    return Some(None);
                };
                let desired = tick + delta;
                Some(Some(Target {
                    db: f32::from(desired) / 4.0,
                    normalized: *grid.get(&desired)?,
                }))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(targets) = targets {
            steps.push(Step {
                offset_db: f32::from(delta) / 4.0,
                targets,
            });
        }
    }
    Ok(steps)
}

impl XAirDriver {
    pub fn monitor_group_capabilities(&self) -> Option<Capabilities> {
        let caps = self.mix_copy_capabilities()?;
        Some(Capabilities {
            destinations: caps.destinations,
            strips: caps.strips,
            min_db: caps.min_db,
            max_db: caps.max_db,
            shared_levels: true,
        })
    }

    async fn group_members(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        keys: &[String],
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Vec<Member>> {
        let mut members = Vec::with_capacity(keys.len());
        for key in keys {
            self.copy_ready(generation, check)?;
            let (mut member, _) = self.monitor_member(session, destination, key).await?;
            anyhow::ensure!(
                member.before.tap.as_deref() != Some(TAP_LABELS[mix::TAP_MAX as usize]),
                "{key} uses a subgroup tap"
            );
            if let Some(db) = member.before.level_db {
                member.before.level_db = Some(f32::from(ticks(db)?) / 4.0);
            }
            members.push(member);
        }
        if members.iter().any(|m| !m.level_members.is_empty()) {
            for member in &members {
                for key in &member.level_members {
                    let peer = members
                        .iter()
                        .find(|m| &m.key == key)
                        .ok_or_else(|| anyhow::anyhow!("Select both linked inputs"))?;
                    anyhow::ensure!(
                        member.level_members == peer.level_members
                            && member.before.normalized == peer.before.normalized,
                        "Linked inputs or levels disagree"
                    );
                }
            }
        }
        self.copy_ready(generation, check)?;
        Ok(members)
    }

    async fn group_snapshot(
        &self,
        session: &OscSession,
        selection: &Selection,
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Capture> {
        self.copy_ready(generation, check)?;
        let caps = self
            .monitor_group_capabilities()
            .ok_or_else(|| anyhow::anyhow!("Monitor groups unavailable"))?;
        let mut seen = HashSet::new();
        anyhow::ensure!(
            caps.destinations.contains(&selection.destination)
                && !selection.strips.is_empty()
                && selection.strips.len() <= caps.strips.len()
                && selection
                    .strips
                    .iter()
                    .all(|key| caps.strips.contains(key) && seen.insert(key)),
            "Invalid monitor group selection"
        );
        let destination = endpoint(session, &selection.destination).await?;
        let members = self
            .group_members(session, &destination, &selection.strips, generation, check)
            .await?;
        Ok(Capture {
            generation,
            destination,
            steps: common_steps(&members)?,
            members,
        })
    }

    pub async fn monitor_group_capture(
        &self,
        selection: &Selection,
        check: Check<'_>,
    ) -> anyhow::Result<Capture> {
        Ok(self.review_monitor(selection, check, false).await?.0)
    }

    async fn review_monitor(
        &self,
        selection: &Selection,
        check: Check<'_>,
        absolute: bool,
    ) -> anyhow::Result<(Capture, MixWatch)> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let capture = self
            .group_snapshot(&session, selection, generation, check)
            .await?;
        let mut watch = MixWatch::new(
            &session,
            None,
            &capture.destination,
            selection.strips.iter(),
            false,
        )?;
        if absolute {
            watch.bind_source(self, &session, &capture).await?;
        }
        anyhow::ensure!(
            self.group_snapshot(&session, selection, generation, check)
                .await?
                == capture,
            "Monitor group changed while reading"
        );
        watch.check()?;
        Ok((capture, watch))
    }

    pub async fn monitor_group_move(
        &self,
        selection: &Selection,
        capture: &Capture,
        step: &Step,
        check: Check<'_>,
        progress: &mut Progress,
    ) -> anyhow::Result<()> {
        self.move_monitor(selection, capture, step, check, progress, None)
            .await
    }

    async fn move_monitor(
        &self,
        selection: &Selection,
        capture: &Capture,
        step: &Step,
        check: Check<'_>,
        progress: &mut Progress,
        target: Option<MixWatch>,
    ) -> anyhow::Result<()> {
        let generation = capture.generation;
        let guard = self.monitor_guard(&selection.strips, check)?;
        let check: Check<'_> = &guard;
        let session = self.session().await?.as_ref().unwrap().clone();
        let destination = &capture.destination;
        let absolute = target.is_some();
        let mut watch = match target {
            Some(watch) => watch,
            None => MixWatch::new(&session, None, destination, selection.strips.iter(), false)?,
        };
        watch.check()?;
        // Recompute every native target before dispatch. A caller cannot
        // substitute arbitrary endpoints, offsets or individual strip levels.
        let mut now = self
            .group_snapshot(&session, selection, generation, check)
            .await?;
        if absolute {
            now.steps = target_mix::choices(&now.members, watch.target_source()?)?;
        }
        anyhow::ensure!(
            now == *capture && capture.steps.contains(step),
            "Group changed. Review again."
        );
        let dispatch = MonitorDispatch::new(self, &session, destination, generation, check)?;
        dispatch.check_pairing().await?;
        for member in &capture.members {
            dispatch
                .with_inputs(&member.level_members)?
                .preflight(&member.key)?;
        }
        watch.check()?;
        for (member, target) in capture.members.iter().zip(&step.targets) {
            let Some(target) = target else {
                continue;
            };
            if !member.controls_level() {
                continue;
            }
            let keys = member.level_scope();
            let mut group = keys
                .iter()
                .map(|key| {
                    capture
                        .members
                        .iter()
                        .find(|m| &m.key == key)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("Missing linked input {key}"))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let dispatch = dispatch.with_inputs(&member.level_members)?;
            let _dispatch = self.bus_dispatch.write().await;
            let _preamp = self.preamp_write.lock().await;
            // Hold the route lane across the single level write and all
            // readbacks. A busy graph is a refusal, never a queued move.
            let _routing = if watch.target_fx.is_some() {
                Some(
                    self.fx_route_write
                        .try_lock()
                        .map_err(|_| anyhow::anyhow!("FX routing busy"))?,
                )
            } else {
                None
            };
            self.copy_ready(generation, check)?;
            dispatch.check_pairing().await?;
            anyhow::ensure!(
                endpoint(&session, &destination.key).await? == *destination
                    && self
                        .group_members(&session, destination, keys, generation, check)
                        .await?
                        == group
                    && bus_members(&session, &destination.key).await? == destination.members,
                "Monitor or contribution changed on {}",
                member.key
            );
            if absolute {
                watch.confirm_source(self, &session).await?;
            }
            dispatch
                .send(
                    &member.key,
                    "level",
                    target.normalized,
                    &mut watch,
                    progress,
                )
                .await?;
            let previous = group.clone();
            for input in &mut group {
                input.before.normalized = target.normalized;
                input.before.level_db = (target.normalized != 0.0).then_some(target.db);
            }
            // A delayed previous sample can satisfy a query. Require two
            // consecutive fresh matches. Never resend or roll back a write.
            let mut old_seen = false;
            let mut matched = false;
            let (started, observed) = loop {
                self.copy_ready(generation, check)?;
                let started = std::time::Instant::now();
                let actual = self
                    .group_members(&session, destination, keys, generation, check)
                    .await?;
                if actual == group {
                    if matched {
                        break (started, actual);
                    }
                    matched = true;
                } else if !old_seen && actual == previous {
                    old_seen = true;
                    matched = false;
                } else {
                    anyhow::bail!("Unexpected monitor readback on {}", member.key);
                }
            };
            if absolute {
                watch.confirm_source(self, &session).await?;
                watch.check()?;
            }
            for input in observed {
                let value = match input.before.level_db {
                    Some(db) => db,
                    None if absolute && input.before.normalized == 0.0 => mix::SEND_MIN_DB,
                    None => anyhow::bail!("Missing monitor level"),
                };
                for bus in &destination.members {
                    progress.readbacks.push(Readback {
                        key: input.key.clone(),
                        field: format!("send{}_level", bus_slot(bus)?),
                        value,
                        started,
                    });
                }
            }
            progress.confirmed += 1;
            progress.pending = None;
            watch.check()?;
        }
        let mut expected = capture.members.clone();
        for (member, target) in expected.iter_mut().zip(&step.targets) {
            if let Some(target) = target {
                member.before.normalized = target.normalized;
                member.before.level_db = (target.normalized != 0.0).then_some(target.db);
            }
        }
        let observed = self
            .group_snapshot(&session, selection, generation, check)
            .await?;
        anyhow::ensure!(
            observed.destination == *destination && observed.members == expected,
            "Monitor group changed during final verification"
        );
        watch.check()
    }
}
