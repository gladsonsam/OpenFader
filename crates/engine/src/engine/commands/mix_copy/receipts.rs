//! Map reviewed physical writes to their exact provider observations before
//! dispatch. An interrupted operation may report whole writes in any order.
use super::*;
use openfader_core::{
    access::send_field,
    mix_copy::Progress,
    monitor_group::{Capture, Step},
};

type Field = (String, String);

#[derive(PartialEq)]
pub(in super::super) struct Expected {
    // (strip, field) -> (controlling write, provider value)
    pub(super) observations: HashMap<Field, (Field, f32)>,
}

impl Expected {
    fn new(
        plan: &Plan,
        off_db: f32,
        field: impl Fn(&str, &str) -> anyhow::Result<String>,
    ) -> anyhow::Result<Self> {
        let members = &plan.destination.members;
        let leader = members
            .first()
            .ok_or_else(|| anyhow::anyhow!("Missing destination"))?;
        let mut observations = HashMap::new();
        let mut expect = |key: &str, id: &str, owner: Field, value: f32| {
            anyhow::ensure!(
                value.is_finite()
                    && !id.is_empty()
                    && observations
                        .insert((key.into(), id.into()), (owner, value))
                        .is_none(),
                "Ambiguous mix copy field"
            );
            Ok(())
        };
        for row in &plan.rows {
            for leaf in ["level", "on", "tap"] {
                if !row.changed(leaf) {
                    continue;
                }
                let value = match leaf {
                    "level" => Some(row.after.level_db.unwrap_or(off_db)),
                    "on" => row.after.on.map(|on| f32::from(u8::from(on))),
                    _ => row.after.tap_value.map(f32::from),
                };
                let value = value.ok_or_else(|| anyhow::anyhow!("Missing mix {leaf}"))?;
                let write = (row.level_scope()[0].clone(), field(leader, leaf)?);
                // The sides of a stereo mix can share one field.
                let mut ids: Vec<String> = Vec::new();
                for member in members {
                    let id = field(member, leaf)?;
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                for id in &ids {
                    expect(&row.key, id, write.clone(), value)?;
                }
            }
            if row.before.pan != row.after.pan {
                let pan = row
                    .after
                    .pan
                    .ok_or_else(|| anyhow::anyhow!("Missing mix pan"))?;
                let id = field(leader, "pan")?;
                expect(&row.key, &id, (row.key.clone(), id.clone()), pan)?;
            }
        }
        Ok(Self { observations })
    }

    pub(in super::super) fn main_level(keys: &[String], value: f32) -> anyhow::Result<Self> {
        let leader = keys.first().ok_or_else(|| anyhow::anyhow!("Missing Main input"))?;
        let owner = (leader.clone(), "fader".to_owned());
        let observations = keys
            .iter()
            .map(|key| ((key.clone(), "fader".to_owned()), (owner.clone(), value)))
            .collect::<HashMap<_, _>>();
        anyhow::ensure!(observations.len() == keys.len(), "Repeated Main input");
        Ok(Self { observations })
    }

    pub(in super::super) fn group(
        capture: &Capture,
        step: &Step,
        fields: &[&str],
    ) -> anyhow::Result<Self> {
        let leader = fields
            .first()
            .ok_or_else(|| anyhow::anyhow!("Missing monitor send"))?;
        let mut observations = HashMap::new();
        // The capture includes both linked legs. Off is never a relative target.
        for (member, target) in capture.members.iter().zip(&step.targets) {
            let Some(target) = target else { continue };
            let owner = (member.level_scope()[0].clone(), (*leader).to_owned());
            for &field in fields {
                anyhow::ensure!(
                    observations
                        .insert(
                            (member.key.clone(), field.to_owned()),
                            (owner.clone(), target.db)
                        )
                        .is_none(),
                    "Ambiguous monitor send"
                );
            }
        }
        anyhow::ensure!(!observations.is_empty(), "No monitor sends to adjust");
        Ok(Self { observations })
    }

    /// `mute` is `None` for a destination that stays open.
    pub(super) fn validate(
        &self,
        progress: &CopyProgress,
        started: Instant,
        complete: bool,
        mute: Option<bool>,
    ) -> anyhow::Result<()> {
        self.validate_sends(&progress.sends, started, complete)?;
        let Some(mute) = mute else {
            anyhow::ensure!(
                !progress.mute_attempted
                    && progress.destination_muted.is_none()
                    && progress.mute_observed.is_none(),
                "Unexpected change of the destination mute"
            );
            return Ok(());
        };
        let sends = &progress.sends;
        let interval = started..=Instant::now();
        anyhow::ensure!(
            (!progress.mute_attempted || mute)
                && (!complete && sends.attempted == 0 || progress.mute_attempted == mute)
                && if complete {
                    progress.destination_muted == Some(true)
                        && progress
                            .mute_observed
                            .is_some_and(|t| interval.contains(&t))
                } else {
                    progress.destination_muted.is_none() && progress.mute_observed.is_none()
                },
            "Destination mute unconfirmed"
        );
        Ok(())
    }

    pub(in super::super) fn validate_sends(
        &self,
        sends: &Progress,
        started: Instant,
        complete: bool,
    ) -> anyhow::Result<()> {
        let interval = started..=Instant::now();
        let mut remaining = self.observations.clone();
        let mut writes = HashSet::new();
        for read in &sends.readbacks {
            let Some((owner, value)) = remaining.remove(&(read.key.clone(), read.field.clone()))
            else {
                anyhow::bail!("Unexpected mix readback");
            };
            anyhow::ensure!(
                read.value == value && interval.contains(&read.started),
                "Mix readback changed"
            );
            writes.insert(owner);
        }
        // A linked level counts once, only when every input x output leg
        // agrees. Each independent pan counts once on its controller.
        anyhow::ensure!(
            writes.len() == sends.confirmed
                && remaining.values().all(|(owner, _)| !writes.contains(owner))
                && sends.attempted == writes.len() + usize::from(sends.pending.is_some())
                && sends
                    .pending
                    .as_ref()
                    .is_none_or(|p| remaining.get(p).is_some_and(|(owner, _)| owner == p))
                && (!complete || remaining.is_empty()),
            "Incomplete mix readback"
        );
        Ok(())
    }
}

impl Engine {
    fn mix_fields(
        &self,
        driver: &str,
        destinations: &[String],
    ) -> anyhow::Result<HashMap<(String, &'static str), &'static str>> {
        let provider = self.drv(driver);
        let dropped = self.param_dropped.read().unwrap();
        let mut fields = HashMap::new();
        for &id in provider.capabilities() {
            let Some(("send", slot, leaf @ "level")) = send_field(id) else {
                continue;
            };
            let Some(target) = provider.send_destination(slot) else {
                continue;
            };
            if !destinations.contains(&target.key)
                || dropped.contains(&(driver.to_owned(), id.to_owned()))
                || self.registry(driver).find(id).is_none()
            {
                continue;
            }
            anyhow::ensure!(
                fields.insert((target.key, leaf), id).is_none(),
                "Ambiguous mix destination"
            );
        }
        Ok(fields)
    }

    pub(in super::super) fn monitor_fields(
        &self,
        driver: &str,
        capture: &Capture,
        strips: &[StripId],
    ) -> anyhow::Result<Vec<&'static str>> {
        self.monitor_level_fields(driver, &capture.destination.members, strips)
    }

    pub(in super::super) fn monitor_level_fields(
        &self,
        driver: &str,
        destinations: &[String],
        strips: &[StripId],
    ) -> anyhow::Result<Vec<&'static str>> {
        let fields = self.mix_fields(driver, destinations)?;
        let topology = self.driver_topology(driver);
        let provider = self.drv(driver);
        let registry = self.registry(driver);
        destinations
            .iter()
            .map(|key| {
                let id = *fields
                    .get(&(key.clone(), "level"))
                    .ok_or_else(|| anyhow::anyhow!("Missing monitor send on {key}"))?;
                let def = registry
                    .find(id)
                    .ok_or_else(|| anyhow::anyhow!("Missing monitor field"))?;
                anyhow::ensure!(
                    strips.iter().all(|&strip| topology
                        .iter()
                        .find(|family| family.contains(strip.0.into()))
                        .is_some_and(|family| provider.param_applies_at(def, family, strip))),
                    "Monitor send unavailable on a group member"
                );
                Ok(id)
            })
            .collect()
    }

    pub(super) fn mix_expected(
        &self,
        driver: &str,
        plan: &Plan,
        caps: &Capabilities,
    ) -> anyhow::Result<Expected> {
        let provider = self.drv(driver);
        let dropped = self.param_dropped.read().unwrap();
        let registry = self.registry(driver);
        Expected::new(plan, caps.off_db, |key, leaf| {
            let field = caps.parts_of(key).and_then(|parts| parts.field(leaf));
            let field = field.filter(|id| {
                provider.capabilities().contains(id)
                    && registry.find(id).is_some()
                    && !dropped.contains(&(driver.to_owned(), (*id).to_owned()))
            });
            field
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("Missing mix {leaf} on {key}"))
        })
    }

    pub(super) fn publish_batch(
        &self,
        destinations: &[String],
        progress: &CopyProgress,
    ) -> anyhow::Result<()> {
        self.publish_sends(&progress.sends, destinations, progress.mute_observed)
    }

    pub(in super::super) fn publish_sends(
        &self,
        sends: &Progress,
        destinations: &[String],
        mute_observed: Option<Instant>,
    ) -> anyhow::Result<()> {
        let mut values = Vec::new();
        if let Some(started) = mute_observed {
            for key in destinations {
                values.push((
                    self.resolve_strip(0, Some(key))?,
                    "mute",
                    ParamValue::Bool(true),
                    started,
                ));
            }
        }
        for read in &sends.readbacks {
            let value = match send_field(&read.field) {
                Some((_, _, "on")) => ParamValue::Bool(read.value != 0.),
                _ => ParamValue::Float(read.value),
            };
            values.push((
                self.resolve_strip(0, Some(&read.key))?,
                read.field.as_str(),
                value,
                read.started,
            ));
        }
        // Only the cache may publish authority. It suppresses stale events
        // and publishes accepted desk changes as verified Params.
        for (ch, id, value, started) in &values {
            self.apply_received(*ch, id, value, *started, None);
        }
        // An intervening desk event may agree. A different value, missing
        // evidence or an epoch change must also veto the direct result.
        let driver = self.active_drv();
        let agrees = |id: &str, now: &Value, value: &ParamValue| {
            let same = now == &param_value_json(value);
            same || now.as_f64().is_some_and(|now| {
                let now = ParamValue::Float(now as f32);
                driver.param_readback_equivalent(id, &now, value) == Some(true)
            })
        };
        let sync = self.sync_state.lock().unwrap();
        let cache = self.param_cache.read().unwrap();
        anyhow::ensure!(
            values.iter().all(|(ch, id, value, started)| {
                *started >= sync.epoch
                    && sync
                        .received
                        .get(&(*ch, (*id).to_owned()))
                        .is_some_and(|(time, _)| time >= started)
                    && cache
                        .get(ch)
                        .and_then(|row| row.get(*id))
                        .is_some_and(|now| agrees(id, now, value))
            }),
            "Mix changed during verification"
        );
        Ok(())
    }

    pub(in super::super) fn repair_batch(
        &self,
        driver: &str,
        destinations: &[String],
        expected: &Expected,
    ) {
        // Reconcile only the reviewed controls. Never queue a field taken
        // from an invalid response, or reissue the original writes.
        let keys = destinations.iter().map(|key| (key, "mute")).chain(
            expected
                .observations
                .keys()
                .map(|(key, id)| (key, id.as_str())),
        );
        let fields = keys
            .filter_map(|(key, id)| self.resolve_strip(0, Some(key)).ok().map(|ch| (ch, id)))
            .collect::<Vec<_>>();
        let mut queue = self.focus_queue.write().unwrap();
        for (ch, id) in fields {
            if !queue
                .iter()
                .any(|(d, strip, field, _)| d == driver && *strip == ch && field == id)
            {
                queue.push_back((driver.to_owned(), ch, id.to_owned(), String::new()));
            }
        }
    }
}
