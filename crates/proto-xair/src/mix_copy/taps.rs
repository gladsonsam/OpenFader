//! Regular monitor tap points only. FX paths have separate feedback and
//! insert ownership. Subgroup mode can activate a stored assignment.
use super::*;
use anyhow::{anyhow, ensure, Result};
use openfader_core::send_tap_batch::{
    Capabilities, Choice, Destination, Plan, Review, Row, Selection,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// The single-send writer acquires its normal lanes, validates the full
/// coupled set, then runs this additional guard just before dispatch.
pub(crate) struct TapAdmission<'a> {
    driver: &'a XAirDriver,
    session: &'a OscSession,
    destination: &'a Endpoint,
    rows: &'a [Row],
    watch: &'a MixWatch,
    progress: &'a mut Progress,
    generation: u64,
    check: Check<'a>,
}

impl TapAdmission<'_> {
    pub(crate) async fn verify(&self) -> Result<()> {
        let keys = &self.rows[0].members;
        self.driver.copy_ready(self.generation, self.check)?;
        ensure!(
            self.driver
                .tap_rows(
                    self.session,
                    self.destination,
                    keys,
                    self.generation,
                    self.check
                )
                .await?
                == self.rows,
            "Send source or tap changed"
        );
        ensure!(
            copy_destination(self.session, &self.destination.key).await? == *self.destination,
            "Destination changed during tap adjustment"
        );
        self.watch.confirm_muted(self.session).await
    }

    pub(crate) fn start(&mut self, field: &str) {
        self.progress.attempted += 1;
        self.progress.pending = Some((self.rows[0].key.clone(), field.to_owned()));
    }
}

fn validate_rows(rows: &[Row]) -> Result<()> {
    for row in rows {
        for key in &row.members {
            let peer = rows
                .iter()
                .find(|peer| peer.key == *key)
                .ok_or_else(|| anyhow!("Select both linked inputs"))?;
            ensure!(
                peer.members == row.members
                    && peer.tap == row.tap
                    && peer.before.normalized == row.before.normalized
                    && peer.before.subgroup == row.before.subgroup,
                "Linked send settings differ"
            );
        }
    }
    Ok(())
}

/// Feed the existing guarded writer the exact native leaves for every
/// member. The peer may have a separate pan, which remains untouched.
fn displayed(rows: &[Row], destination: &Endpoint) -> Result<BTreeMap<String, ParamValue>> {
    let mut cells = BTreeMap::new();
    for row in rows {
        let mut values = BTreeMap::new();
        for member in &destination.members {
            let slot = bus_slot(member)?;
            let db = mix::wire_to_send_db(row.before.normalized)?;
            values.insert(format!("send{slot}_level"), json!(db));
            values.insert(format!("send{slot}_tap"), json!(row.tap));
            values.insert(format!("send{slot}_grpon"), json!(row.before.subgroup));
        }
        cells.insert(strip_id(&row.key)?.0, values);
    }
    Ok(BTreeMap::from([(
        "members".into(),
        ParamValue::Text(serde_json::to_string(&cells)?),
    )]))
}

fn change(row: &mut Row, tap: u16) {
    row.tap = tap;
    row.before.tap = Some(TAP_LABELS[usize::from(tap)].to_owned());
    row.before.tap_value = Some(tap);
}

/// Raw membership and meter renewals can fill a broadcast buffer during
/// a human review. Drain it as events arrive, retaining the first conflict.
/// The apply path takes a final synchronous sample under the same lock.
fn hold_review(session: &OscSession, watch: MixWatch) -> impl Fn() -> Result<()> + Send + Sync {
    let mut signals = session.subscribe_updates();
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(watch)));
    let weak = std::sync::Arc::downgrade(&held);
    tokio::spawn(async move {
        let _ = tokio::time::timeout(Duration::from_secs(60), async {
            while signals.recv().await.is_ok() {
                let Some(held) = weak.upgrade() else { return };
                let mut guard = held.lock().unwrap();
                if guard.as_ref().is_none_or(|w| w.check().is_err()) {
                    *guard = None;
                    return;
                }
            }
        })
        .await;
        if let Some(held) = weak.upgrade() {
            *held.lock().unwrap() = None;
        }
    });
    move || {
        held.lock()
            .unwrap()
            .as_ref()
            .ok_or_else(|| anyhow!("Send taps changed. Review again."))?
            .check()
    }
}

impl XAirDriver {
    pub fn send_tap_batch_capabilities(&self) -> Option<Capabilities> {
        let caps = self.mix_copy_capabilities()?;
        let choices = presentations::BUS_TAPS
            .iter()
            .filter(|p| p.value < mix::TAP_MAX as f32)
            .map(|p| Choice {
                value: p.value as u16,
                label: p.label.into(),
            })
            .collect::<Vec<_>>();
        let destinations = caps
            .destinations
            .into_iter()
            .map(|key| {
                let slot = bus_slot(&key).ok()?;
                Some(Destination {
                    key,
                    field: format!("send{slot}_tap"),
                    choices: choices.clone(),
                    also: vec![],
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Capabilities {
            destinations,
            strips: caps.strips,
            destination_mute: caps.destination_mute,
            live: false,
        })
    }

    async fn tap_rows(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        keys: &[String],
        generation: u64,
        check: Check<'_>,
    ) -> Result<Vec<Row>> {
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            self.copy_ready(generation, check)?;
            let (member, tap) = self.monitor_member(session, destination, key).await?;
            rows.push(Row {
                key: member.key,
                name: member.name,
                muted: member.muted,
                members: if member.level_members.is_empty() {
                    vec![key.clone()]
                } else {
                    member.level_members
                },
                before: member.before,
                tap,
                blocked: (i32::from(tap) == mix::TAP_MAX).then_some("Subgroup"),
                identity: member.identity,
            });
        }
        validate_rows(&rows)?;
        self.copy_ready(generation, check)?;
        Ok(rows)
    }

    async fn tap_snapshot(
        &self,
        session: &OscSession,
        selection: &Selection,
        generation: u64,
        check: Check<'_>,
    ) -> Result<Plan> {
        self.copy_ready(generation, check)?;
        let caps = self
            .send_tap_batch_capabilities()
            .ok_or_else(|| anyhow!("Send taps unavailable"))?;
        let mut seen = HashSet::new();
        ensure!(
            !selection.strips.is_empty()
                && selection.strips.len() <= caps.strips.len()
                && selection
                    .strips
                    .iter()
                    .all(|key| caps.strips.contains(key) && seen.insert(key))
                && caps
                    .destinations
                    .iter()
                    .any(|d| d.key == selection.destination
                        && d.choices.iter().any(|choice| choice.value == selection.tap)),
            "Unsupported tap or selection"
        );
        let destination = copy_destination(session, &selection.destination).await?;
        let rows = self
            .tap_rows(session, &destination, &selection.strips, generation, check)
            .await?;
        Ok(Plan {
            destination,
            tap: selection.tap,
            rows,
            generation,
        })
    }

    pub async fn send_tap_batch_preview(
        &self,
        selection: &Selection,
        check: Check<'_>,
    ) -> Result<Review> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let plan = self
            .tap_snapshot(&session, selection, generation, check)
            .await?;
        let watch = MixWatch::new(
            &session,
            None,
            &plan.destination,
            selection.strips.iter(),
            false,
        )?;
        ensure!(
            self.tap_snapshot(&session, selection, generation, check)
                .await?
                == plan,
            "Send taps changed during review"
        );
        watch.check()?;
        Ok(Review {
            plan,
            unchanged: Box::new(hold_review(&session, watch)),
        })
    }

    pub async fn send_tap_batch_apply(
        &self,
        selection: &Selection,
        review: &Review,
        mute_destination: bool,
        check: Check<'_>,
        progress: &mut CopyProgress,
    ) -> Result<()> {
        let plan = &review.plan;
        ensure!(
            plan.destination.muted == Some(!mute_destination) && plan.writes().next().is_some(),
            "Review the destination mute before changing taps"
        );
        let generation = plan.generation;
        let guard = self.monitor_guard(&selection.strips, check)?;
        let check: Check<'_> = &guard;
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut watch = MixWatch::new(
            &session,
            None,
            &plan.destination,
            selection.strips.iter(),
            mute_destination && plan.destination.members.len() > 1,
        )?;
        (review.unchanged)()?;
        ensure!(
            self.tap_snapshot(&session, selection, generation, check)
                .await?
                == *plan,
            "Tap review changed"
        );
        let dispatch = MonitorDispatch::new(self, &session, &plan.destination, generation, check)?;
        dispatch.check_pairing().await?;
        let for_row = |row: &Row| {
            dispatch.with_inputs(if row.members.len() > 1 {
                &row.members
            } else {
                &[]
            })
        };
        for row in plan.writes() {
            for_row(row)?.preflight(&row.key)?;
        }
        watch.check()?;
        let mut expected = plan.clone();
        expected.destination.muted = Some(true);
        dispatch
            .protect(None, &expected.destination, &mut watch, progress)
            .await?;
        let target = &expected.destination;
        let field = format!("send{}_tap", bus_slot(&target.members[0])?);
        for row in plan.writes() {
            self.copy_ready(generation, check)?;
            watch.check()?;
            let step = for_row(row)?;
            step.check_pairing().await?;
            let strip = strip_id(&row.key)?;
            let mut group = row
                .members
                .iter()
                .map(|key| {
                    plan.rows
                        .iter()
                        .find(|r| r.key == *key)
                        .cloned()
                        .ok_or_else(|| anyhow!("Missing tap member"))
                })
                .collect::<Result<Vec<_>>>()?;
            let before = displayed(&group, target)?;
            for key in &row.members {
                let (_, root) = strip_root(strip_id(key)?.0)?;
                for leg in &target.members {
                    watch
                        .expected_ints
                        .insert(mix::send_tap(&root, bus_slot(leg)?)?, i32::from(plan.tap));
                }
            }
            let authorize = |members: &[StripId]| {
                step.admit(strip, members)?;
                watch.check()
            };
            let mut admission = TapAdmission {
                driver: self,
                session: &session,
                destination: target,
                rows: &group,
                watch: &watch,
                progress: &mut progress.sends,
                generation,
                check,
            };
            self.write_reviewed_send(
                strip,
                &field,
                ParamValue::Float(f32::from(plan.tap)),
                &before,
                &authorize,
                Some(&mut admission),
            )
            .await?;
            for member in &mut group {
                change(member, plan.tap);
            }
            // The guarded single-send writer verified the native leaves.
            // Also verify the original route, coupled members and pan.
            let started = Instant::now();
            ensure!(
                self.tap_rows(&session, target, &row.members, generation, check)
                    .await?
                    == group,
                "Tap readback changed"
            );
            watch.confirm_muted(&session).await?;
            for input in &group {
                for leg in &target.members {
                    progress.sends.readbacks.push(Readback {
                        key: input.key.clone(),
                        field: format!("send{}_tap", bus_slot(leg)?),
                        value: f32::from(input.tap),
                        started,
                    });
                }
            }
            progress.sends.confirmed += 1;
            progress.sends.pending = None;
        }
        for row in &mut expected.rows {
            if row.changes(plan.tap) {
                change(row, plan.tap);
            }
        }
        ensure!(
            self.tap_snapshot(&session, selection, generation, check)
                .await?
                == expected,
            "Send taps changed during final verification"
        );
        let started = Instant::now();
        watch.confirm_muted(&session).await?;
        self.copy_ready(generation, check)?;
        progress.mute_observed = Some(started);
        progress.destination_muted = Some(true);
        Ok(())
    }
}
