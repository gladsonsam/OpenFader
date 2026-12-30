//! Take a show from the connected mixer, and put a prepared one on it.
//!
//! A comparison says what differs. Only rows of it are sent, by `send`, and
//! the answer tells of each one whether it arrived.
use super::send::{why, Board, Left, Run, Step, KEPT, SILENT};
use super::*;
use crate::drivers::deciding_params;
use anyhow::ensure;
use futures::future::{BoxFuture, FutureExt};
use futures::stream::{self, StreamExt};
use openfader_core::params::{ParamCondition, ParamDef, ParamKind};
use scene_recall::{RecallProgress, SceneRecallAccess};
use std::collections::BTreeSet;

const CHANGED: &str = "The mixer changed since the comparison. Compare again";
const GONE: &str = "This can no longer be undone";
const BUSY: &str = "The mixer is busy with another change. Try again in a moment";

/// How often it is told how far a send is.
const TELL: Duration = Duration::from_millis(150);

/// One setting of one strip of the connected mixer.
pub(super) type Place = (u16, &'static str);

pub(super) struct Ask<'a> {
    pub(super) writer: &'a str,
    pub(super) policy_revision: u64,
    pub(super) request_id: &'a str,
}

/// The value of one strip, before and after.
#[derive(Clone, Debug)]
pub(super) struct Leg {
    pub(super) strip: u16,
    pub(super) from: ParamValue,
    pub(super) to: ParamValue,
}

/// One setting. It has more than one strip where the mixer links them.
#[derive(Clone, Debug)]
pub(super) struct Row {
    pub(super) id: usize,
    pub(super) legs: Vec<Leg>,
    /// Every strip that changes with it, also without a value in the show.
    pub(super) members: Vec<u16>,
    key: String,
    /// The other members.
    with: Vec<String>,
    pub(super) param: &'static str,
    part: &'static str,
    /// The mixes that a send goes to.
    pub(super) into: Vec<String>,
    /// The rows that decide what this one means.
    pub(super) needs: Vec<usize>,
    /// What else decides about it, as it was on the mixer.
    pub(super) given: Vec<(&'static str, ParamValue)>,
}

#[derive(Clone, Debug)]
pub(super) struct EffectRow {
    pub(super) slot: u8,
    /// The strips that are heard through it.
    strips: Vec<String>,
    pub(super) from: OfflineEffect,
    pub(super) to: OfflineEffect,
}

/// A strip that is protected, and what else changes how it sounds.
struct Kept {
    key: String,
    /// The strip and the ones linked to it.
    strips: BTreeSet<u16>,
    /// The groups that hold it.
    groups: BTreeSet<u16>,
    /// The inputs it plays.
    sources: Vec<ParamValue>,
}

/// One comparison. What is put on the mixer comes from it, so that nothing
/// is written that nobody has seen.
pub(in crate::engine) struct Review {
    id: u64,
    epoch: u64,
    driver: String,
    model: String,
    rows: Vec<Row>,
    effects: Vec<EffectRow>,
}

/// What was on the mixer before a prepared show was put on it.
pub(in crate::engine) struct Undo {
    id: u64,
    epoch: u64,
    driver: String,
    model: String,
    rows: Vec<Row>,
    effects: Vec<EffectRow>,
}

fn number(value: &ParamValue) -> Option<f32> {
    match value {
        ParamValue::Float(value) => Some(*value),
        ParamValue::Bool(value) => Some(f32::from(u8::from(*value))),
        _ => None,
    }
}

fn holds(when: &ParamCondition, value: &dyn Fn(&str) -> Option<f32>) -> bool {
    match when {
        ParamCondition::Equals { id, value: wanted } => {
            value(id).is_some_and(|now| (now - wanted).abs() < 0.001)
        }
        ParamCondition::Range { id, min, max } => {
            value(id).is_some_and(|now| (*min..=*max).contains(&now))
        }
        ParamCondition::All { all } => all.iter().all(|part| holds(part, value)),
        ParamCondition::Any { any } => any.iter().any(|part| holds(part, value)),
    }
}

/// Which descriptions of a setting apply. Two mixers mean the same by it only
/// where these are the same.
fn meanings(drv: &dyn DynDriver, param: &str, value: &dyn Fn(&str) -> Option<f32>) -> Vec<bool> {
    let rows = drv
        .param_presentations()
        .iter()
        .filter(|row| row.id == param);
    rows.map(|row| row.when.as_ref().is_none_or(|when| holds(when, value)))
        .collect()
}

/// The part of a show a setting belongs to.
fn part_of(drv: &dyn DynDriver, kind: StripKind, param: &str) -> &'static str {
    let group = crate::drivers::recall_group(drv, param);
    let look = param == "name"
        || !drv.param_swatches(param).is_empty()
        || !drv.param_symbols(param).is_empty();
    match (kind, group) {
        (StripKind::Main, _) => "main",
        _ if look => "names",
        (_, "input") => "preamp",
        (_, group) if group.starts_with("sends_") && group != "sends_main" => "sends",
        (StripKind::In | StripKind::Ret, "eq" | "dyn") => "processing",
        (StripKind::In | StripKind::Ret, "fader_pan" | "mute" | "sends_main") => "levels",
        (StripKind::In | StripKind::Ret, _) => "other",
        _ => "mixes",
    }
}

/// What is never put on a mixer, whatever a file says.
fn never(drv: &dyn DynDriver, param: &str) -> bool {
    param == "phantom" || crate::drivers::recall_group(drv, param) == "source"
}

pub(super) fn agrees(
    drv: &dyn DynDriver,
    param: &str,
    read: &ParamValue,
    wanted: &ParamValue,
) -> bool {
    drv.param_readback_equivalent(param, read, wanted)
        .unwrap_or_else(|| refresh_agrees(&param_value_json(read), &param_value_json(wanted)))
}

/// Whether two numbers can be the same step of a control whose steps nobody
/// published. A wide range from a small start has steps that grow.
fn one_step(min: f32, max: f32, a: f32, b: f32) -> bool {
    if min > 0. && max / min >= 20. && a > 0. && b > 0. {
        return (a / b).ln().abs() <= 0.06;
    }
    (a - b).abs() <= (max - min).abs() * 0.0125
}

/// A mixer rounds to its own steps, so a value that came near the wanted one,
/// and not nearer to the one before, did arrive.
pub(super) fn arrived(def: Option<&ParamDef>, leg: &Leg, read: &ParamValue) -> bool {
    let values = (number(&leg.from), number(read), number(&leg.to));
    let (Some(before), Some(read), Some(wanted)) = values else {
        return false;
    };
    def.is_some_and(|def| def.kind == ParamKind::Float && one_step(def.min, def.max, read, wanted))
        && (read - wanted).abs() <= (read - before).abs()
}

/// The same for a whole effect.
pub(super) fn effect_arrived(row: &EffectRow, now: &OfflineEffect) -> bool {
    now.fx_type == row.to.fx_type
        && row.to.params.iter().all(|(id, wanted)| {
            let before = row.from.params.get(id);
            let before = before.filter(|_| row.from.fx_type == row.to.fx_type);
            now.params.get(id).is_some_and(|read| {
                let off = (read - wanted).abs();
                same_position(*read, *wanted)
                    || off <= 0.0125 && before.is_none_or(|before| off <= (read - before).abs())
            })
        })
}

/// For each row the ones that decide what it means, and what decides about
/// those. Without them on the mixer the value would be another one.
fn needs_of(drv: &dyn DynDriver, rows: &[Row]) -> Vec<Vec<usize>> {
    let mut deciding = HashMap::new();
    let mut of_strip = HashMap::<Place, Vec<usize>>::new();
    for row in rows {
        for &strip in &row.members {
            of_strip.entry((strip, row.param)).or_default().push(row.id);
        }
    }
    rows.iter()
        .map(|row| {
            let mut found = vec![row.id];
            let mut next = 0;
            while let Some(&id) = found.get(next) {
                let ids = deciding
                    .entry(rows[id].param)
                    .or_insert_with(|| deciding_params(drv, rows[id].param));
                next += 1;
                for &param in ids.iter() {
                    for &strip in &row.members {
                        for other in of_strip.get(&(strip, param)).into_iter().flatten() {
                            if !found.contains(other) {
                                found.push(*other);
                            }
                        }
                    }
                }
            }
            found.remove(0);
            found.sort_unstable();
            found
        })
        .collect()
}

/// The values that turn a whole effect on and off, by its type.
type Switches = HashMap<String, Vec<String>>;

fn switches_of(drv: &dyn DynDriver) -> Switches {
    let caps = drv.fx_type_caps().into_iter();
    caps.map(|caps| (caps.id, caps.switches)).collect()
}

/// Whether an effect is heard, by the switches it has of its own.
fn heard(effect: &OfflineEffect, switches: &Switches) -> bool {
    let own = switches.get(&effect.fx_type).into_iter().flatten();
    let mut known = own.filter_map(|id| effect.params.get(id));
    known.clone().next().is_none() || known.any(|value| *value >= 0.5)
}

impl Engine {
    /// The connected mixer, for work on a prepared show.
    fn mixer_for_show(&self, epoch: u64) -> anyhow::Result<(String, Arc<dyn DynDriver>)> {
        let driver = self.active_driver();
        let drv = self.drv(&driver);
        ensure!(
            drv.is_hardware() && self.session_live(&driver, epoch),
            "Connect the mixer first"
        );
        ensure!(
            self.hydrating.load(Ordering::Acquire) == 0,
            "The mixer is still being read. Try again in a moment"
        );
        // The settings of a strip that nobody opened may still come, and one
        // that got lost waits for its next turn. Both are asked for here.
        Ok((driver, drv))
    }

    pub(super) async fn read_setting(
        &self,
        driver: &str,
        epoch: u64,
        (strip, id): Place,
        cached: bool,
    ) -> anyhow::Result<ParamValue> {
        let known = || {
            let cache = self.param_cache.read().unwrap();
            json_to_param_value(cache.get(&strip)?.get(id)?).ok()
        };
        if let Some(value) = cached.then(known).flatten() {
            return Ok(value);
        }
        let drv = self.drv(driver);
        let mut again = true;
        loop {
            ensure!(self.session_live(driver, epoch), CHANGED);
            match drv.get_param(StripId(strip), id).await {
                Ok(value) => {
                    self.note_read_ok(driver, strip, id);
                    return Ok(value);
                }
                Err(error) if again && is_timeout_error(&error) => again = false,
                Err(error) => return Err(error),
            }
        }
    }

    /// Read settings side by side, without holding up the mixer.
    pub(super) async fn read_settings(
        &self,
        driver: &str,
        epoch: u64,
        wanted: Vec<Place>,
        cached: bool,
    ) -> anyhow::Result<HashMap<Place, anyhow::Result<ParamValue>>> {
        let most = self.load_inflight(driver).max(1);
        let mut reads = Vec::<BoxFuture<'_, _>>::with_capacity(wanted.len());
        for place in wanted {
            let read = self.read_setting(driver, epoch, place, cached);
            reads.push(async move { (place, read.await) }.boxed());
        }
        let read = stream::iter(reads).buffer_unordered(most).collect().await;
        ensure!(
            self.session_live(driver, epoch),
            "The connection to the mixer changed"
        );
        Ok(read)
    }

    pub(super) async fn live_effect(
        &self,
        drv: &dyn DynDriver,
        desk: &OfflineDesk,
        slot: u8,
    ) -> anyhow::Result<OfflineEffect> {
        match self.read_effect(drv, desk, slot).await {
            Err(error) if is_timeout_error(&error) => self.read_effect(drv, desk, slot).await,
            read => read,
        }
    }

    /// The effect of a slot in the names an offline desk uses.
    async fn read_effect(
        &self,
        drv: &dyn DynDriver,
        desk: &OfflineDesk,
        slot: u8,
    ) -> anyhow::Result<OfflineEffect> {
        let index = drv
            .fx_type_index(slot)
            .await
            .ok_or_else(|| anyhow::anyhow!(SILENT))?;
        let native = drv.fx_type_name_for_slot(slot, index).unwrap_or_default();
        let caps = desk
            .effect_named(slot, native)
            .ok_or_else(|| anyhow::anyhow!("The mixer has an effect that is not known"))?;
        let mut params = BTreeMap::new();
        for param in &caps.params {
            let Some(place) = openfader_core::fx::parse_par_id(&param.id) else {
                continue;
            };
            let value = drv.get_fx_param_with_type(slot, place, Some(index)).await?;
            params.insert(param.id.clone(), value);
        }
        Ok(OfflineEffect {
            fx_type: caps.id.clone(),
            params,
        })
    }

    pub(super) async fn take_from_mixer(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        replace: bool,
    ) -> anyhow::Result<Value> {
        let (driver, drv) = self.mixer_for_show(epoch)?;
        let info = drv.query_info().await?;
        let (model, plan) = drv
            .offline_model(&info.model)
            .ok_or_else(|| anyhow::anyhow!("This mixer cannot be prepared offline"))?;
        let topology = plan.topology();
        let done = self.prepared_work(&driver, &model.id, &topology);
        let edits = done.edited.params.len() + done.edited.effects.len();
        if done != OfflineWork::default() && !replace {
            return Ok(json!({
                "ok": true, "taken": false, "edits": edits,
                "driver": driver, "model": model.id, "label": model.label,
            }));
        }
        let desk = OfflineDesk::new(model.clone(), plan, OfflineWork::default()).await?;
        let live = self.driver_capabilities(&driver);
        let settings: Vec<_> = desk
            .settings()
            .into_iter()
            .filter(|(_, id)| live.contains(id))
            .map(|(strip, id)| (strip.0, id))
            .collect();
        let mut taken = OfflineValues::default();
        let mut missing = 0;
        for ((strip, id), value) in self.read_settings(&driver, epoch, settings, true).await? {
            match value {
                Ok(value) => {
                    taken.params.insert((strip, id.to_string()), value);
                }
                Err(_) => missing += 1,
            }
        }
        for slot in 1..=drv.fx_slot_count() as u8 {
            match self.live_effect(drv.as_ref(), &desk, slot).await {
                Ok(effect) => {
                    taken.effects.insert(slot, effect);
                }
                Err(_) => missing += 1,
            }
        }
        ensure!(
            self.session_live(&driver, epoch),
            "The connection to the mixer changed"
        );
        ensure!(self.has_client(ask.writer), "The mixer client left");
        ensure!(!taken.params.is_empty(), SILENT);
        let values = taken.params.len() + taken.effects.len();
        let work = OfflineWork {
            taken,
            edited: OfflineValues::default(),
        };
        self.keep_work(&driver, &model.id, &work, &topology)?;
        Ok(json!({
            "ok": true, "taken": true, "values": values, "missing": missing,
            "driver": driver, "model": model.id, "label": model.label,
        }))
    }

    pub(super) async fn compare_prepared(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        model: &str,
        whole: bool,
        protected: &[String],
    ) -> anyhow::Result<Value> {
        let (driver, drv) = self.mixer_for_show(epoch)?;
        let (model, plan) = drv
            .offline_model(model)
            .ok_or_else(|| anyhow::anyhow!("This prepared show is for another mixer"))?;
        let from = plan.topology();
        let work = self.prepared_work(&driver, &model.id, &from);
        let desk = OfflineDesk::new(model.clone(), plan, OfflineWork::default()).await?;
        let mut lacks = BTreeMap::<String, HashSet<String>>::new();
        let mut names = BTreeMap::<String, String>::new();
        let (work, wrong, wrong_slots) = desk.sound(work);
        for (strip, _) in wrong {
            let key = openfader_core::strip_key_for_index(&from, usize::from(strip));
            let key = key.unwrap_or_else(|| strip.to_string());
            lacks.entry("value".into()).or_default().insert(key);
        }
        for slot in wrong_slots {
            let places = lacks.entry("effect_value".into()).or_default();
            places.insert(slot.to_string());
        }
        desk.replace(work.clone());
        let mut wanted = if whole {
            work.taken.clone()
        } else {
            OfflineValues::default()
        };
        for (key, value) in &work.edited.params {
            // A change that was taken back is none.
            if work.taken.params.get(key) != Some(value) {
                wanted.params.insert(key.clone(), value.clone());
            }
        }

        // A setting means what the ones that decide about it say, so those
        // are compared too, but never with a start value.
        let live_caps = self.driver_capabilities(&driver);
        let offline_caps = desk.capabilities();
        let mut deciding = HashMap::<String, HashSet<&'static str>>::new();
        for (strip, id) in wanted.params.keys().cloned().collect::<Vec<_>>() {
            let ids = deciding
                .entry(id.clone())
                .or_insert_with(|| deciding_params(drv.as_ref(), &id));
            for &decides in ids.iter() {
                if !offline_caps.contains(&decides) || drv.param_read_only(decides) {
                    continue;
                }
                let key = (strip, decides.to_string());
                let known = work.edited.params.get(&key);
                if let Some(value) = known.or(work.taken.params.get(&key)) {
                    wanted.params.entry(key).or_insert(value.clone());
                }
            }
        }

        let to = self.driver_topology(&driver);
        let registry = self.registry(&driver);
        let mut plan_rows = Vec::new();
        for ((strip, id), value) in &wanted.params {
            let Some(key) = openfader_core::strip_key_for_index(&from, usize::from(*strip)) else {
                continue;
            };
            let place = openfader_core::strip_index_for_key(&to, &key)
                .and_then(|index| Some((index, to.iter().find(|family| family.contains(index))?)));
            let Some((index, family)) = place else {
                if let Some(label) = desk.strip_label(*strip) {
                    names.insert(key.clone(), label);
                }
                lacks.entry("strip".into()).or_default().insert(key);
                continue;
            };
            let found = live_caps.iter().find(|known| *known == id).copied();
            let applies = found.zip(registry.find(id)).filter(|(_, def)| {
                !drv.param_read_only(id)
                    && drv.param_applies_at(def, family, StripId(index as u16))
                    && drv
                        .param_applicable_strips(id)
                        .is_none_or(|strips| strips.contains(&(index as u16)))
            });
            let Some((id, _)) = applies else {
                if !desk_only(&desk, id) {
                    names.extend(desk.param_label(id).map(|label| (id.clone(), label)));
                    lacks.entry(format!("param:{id}")).or_default().insert(key);
                }
                continue;
            };
            if !never(drv.as_ref(), id) {
                plan_rows.push((*strip, index as u16, key, id, family.kind, value.clone()));
            }
        }

        let mut reads = HashSet::new();
        for (_, strip, _, id, ..) in &plan_rows {
            reads.insert((*strip, *id));
            for &decides in deciding.get(*id).into_iter().flatten() {
                if live_caps.contains(&decides) {
                    reads.insert((*strip, decides));
                }
            }
        }
        // A few are read again, many come from what is known already.
        let reads = reads.into_iter().collect();
        let read = self.read_settings(&driver, epoch, reads, whole).await?;

        let shown: HashMap<Place, ParamValue> = plan_rows
            .iter()
            .map(|(_, strip, _, id, _, value)| ((*strip, *id), value.clone()))
            .collect();

        let mut rows = Vec::new();
        let mut same = 0;
        let mut mixes = HashMap::<&'static str, Option<Vec<String>>>::new();
        for (strip, index, key, id, kind, value) in plan_rows {
            let Some(Ok(now)) = read.get(&(index, id)) else {
                lacks.entry("unread".into()).or_default().insert(key);
                continue;
            };
            let decides: Vec<_> = deciding.get(id).into_iter().flatten().copied().collect();
            let mut here = HashMap::new();
            let mut there = HashMap::new();
            for id in decides {
                // One that goes along has the value of the show by then.
                let goes = wanted.params.get(&(strip, id.to_string())).and_then(number);
                let live = read
                    .get(&(index, id))
                    .and_then(|read| number(read.as_ref().ok()?));
                // One that was not read does not go.
                let then = live.map(|live| goes.unwrap_or(live));
                there.extend(then.map(|value| (id, value)));
                // A desk at home does not know what an input plays. The gain
                // is for the source of the mixer, which has to stay the same
                // until the write.
                let known = if never(drv.as_ref(), id) {
                    then
                } else {
                    let value = desk.get_param(StripId(strip), id).await.ok();
                    value.as_ref().and_then(number)
                };
                here.extend(known.map(|value| (id, value)));
            }
            let meant = meanings(drv.as_ref(), id, &|id| here.get(id).copied());
            if meant != meanings(drv.as_ref(), id, &|id| there.get(id).copied()) {
                lacks.entry("model".into()).or_default().insert(key);
                continue;
            }
            if agrees(drv.as_ref(), id, now, &value) {
                same += 1;
                continue;
            }
            let part = part_of(drv.as_ref(), kind, id);
            if part == "sends" && !mixes.contains_key(id) {
                let members = self.send_master_members(&driver, id).await.ok();
                let keys = members.map(|members| {
                    members
                        .into_iter()
                        .filter_map(|mix| openfader_core::strip_key_for_index(&to, mix.0.into()))
                        .collect()
                });
                mixes.insert(id, keys);
            }
            let Some(into) = mixes.get(id).cloned().unwrap_or_else(|| Some(Vec::new())) else {
                lacks.entry("unread".into()).or_default().insert(key);
                continue;
            };
            let decides = deciding.get(id).into_iter().flatten();
            let given = decides.filter_map(|id| {
                let value = read.get(&(index, *id))?.as_ref().ok()?;
                Some((*id, value.clone()))
            });
            rows.push(Row {
                id: 0,
                members: vec![index],
                key,
                with: Vec::new(),
                param: id,
                part,
                into,
                needs: Vec::new(),
                given: given.collect(),
                legs: vec![Leg {
                    strip: index,
                    from: now.clone(),
                    to: value,
                }],
            });
        }
        let mut rows = self
            .with_basis(&driver, epoch, rows, &live_caps, &mut lacks)
            .await?;
        rows = self.pair_up(&driver, rows, &shown, &mut lacks).await;
        rows.sort_by(|a, b| {
            (a.strip(), safe_order_key(a.param)).cmp(&(b.strip(), safe_order_key(b.param)))
        });
        for (id, row) in rows.iter_mut().enumerate() {
            row.id = id;
        }
        let needs = needs_of(drv.as_ref(), &rows);
        for (row, needs) in rows.iter_mut().zip(needs) {
            row.needs = needs;
        }
        // What is a row of its own is looked at as one.
        let places: HashSet<_> = rows.iter().flat_map(Row::places).collect();
        for row in &mut rows {
            let strip = row.strip();
            row.given.retain(|(id, _)| !places.contains(&(strip, *id)));
        }

        let switches = switches_of(drv.as_ref());
        let mut effects = Vec::new();
        let mut slots: HashSet<u8> = work.edited.effects.keys().copied().collect();
        if whole {
            slots.extend(work.taken.effects.keys());
        }
        let mut slots: Vec<_> = slots.into_iter().collect();
        slots.sort_unstable();
        for slot in slots {
            if usize::from(slot) > drv.fx_slot_count() {
                lacks
                    .entry("effect".into())
                    .or_default()
                    .insert(slot.to_string());
                continue;
            }
            let Ok(now) = self.live_effect(drv.as_ref(), &desk, slot).await else {
                lacks
                    .entry("effect_unread".into())
                    .or_default()
                    .insert(slot.to_string());
                continue;
            };
            let mut to = desk.known_effect(slot)?;
            let edited = work.edited.effects.get(&slot);
            let edited = edited.filter(|effect| effect.fx_type == to.fx_type);
            let changed = edited
                .map(|effect| effect.params.clone())
                .unwrap_or_default();
            // One that is off on the mixer stays off, unless its switch itself
            // was changed at home.
            let was_heard = heard(&now, &switches);
            let same_type = to.fx_type == now.fx_type;
            for id in switches.get(&to.fx_type).into_iter().flatten() {
                if changed.contains_key(id) {
                    continue;
                }
                let held = now.params.get(id).filter(|_| same_type);
                let off = (!same_type && !was_heard).then_some(&0.);
                if let Some(value) = held.or(off) {
                    to.params.insert(id.clone(), *value);
                }
            }
            if same_type {
                // The same effect: only what was changed at home, or taken.
                let mut params = now.params.clone();
                params.extend(if whole { to.params } else { changed });
                to.params = params;
            }
            if same_effect(&now, &to) {
                same += 1;
            } else {
                effects.push(EffectRow {
                    slot,
                    strips: effect_strips(drv.as_ref(), slot),
                    from: now,
                    to,
                });
            }
        }
        ensure!(
            self.session_live(&driver, epoch),
            "The connection to the mixer changed"
        );
        ensure!(self.has_client(ask.writer), "The mixer client left");
        let kept = self.kept_strips(&driver, epoch, protected).await?;

        let shown_rows: Vec<_> = rows
            .iter()
            .map(|row| {
                let reaches = kept_by(&kept, |held| held.reached_by(drv.as_ref(), row, &to));
                row.shown(&reaches)
            })
            .collect();
        let shown_effects: Vec<_> = effects
            .iter()
            .map(|row| {
                let reaches = kept_by(&kept, |held| held.heard_through(row, &to));
                row.shown(&desk, &switches, &reaches)
            })
            .collect();
        let lacks: BTreeMap<_, Vec<_>> = lacks
            .into_iter()
            .map(|(what, places)| {
                let mut places: Vec<_> = places.into_iter().collect();
                places.sort();
                (what, places)
            })
            .collect();
        let review = Arc::new(Review {
            id: self.next_prepared_id(),
            epoch,
            driver: driver.clone(),
            model: model.id.clone(),
            rows,
            effects,
        });
        let id = review.id;
        self.prepared.keep_review(ask.writer, review);
        Ok(json!({
            "ok": true, "review": id, "driver": driver, "model": model.id, "label": model.label,
            "rows": shown_rows, "effects": shown_effects, "lacks": lacks, "names": names, "same": same,
        }))
    }

    fn next_prepared_id(&self) -> u64 {
        self.prepared.sequence.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Note what else a value depends on, such as the input behind a gain.
    async fn with_basis(
        &self,
        driver: &str,
        epoch: u64,
        rows: Vec<Row>,
        caps: &[&'static str],
        lacks: &mut BTreeMap<String, HashSet<String>>,
    ) -> anyhow::Result<Vec<Row>> {
        let drv = self.drv(driver);
        let source = caps.iter().copied().find(|id| *id == "source");
        let basis = |param: &str| -> Vec<&'static str> {
            let mut ids = drv.param_write_context(param).to_vec();
            if drv.input_params().contains(&param) {
                ids.extend(source.filter(|id| !ids.contains(id)));
            }
            ids
        };
        let places: HashSet<Place> = rows
            .iter()
            .flat_map(|row| {
                let strip = row.strip();
                basis(row.param).into_iter().map(move |id| (strip, id))
            })
            .collect();
        let places = places.into_iter().collect();
        let read = self.read_settings(driver, epoch, places, false).await?;
        let mut known = Vec::with_capacity(rows.len());
        for mut row in rows {
            let strip = row.strip();
            let ids = basis(row.param);
            let values = ids
                .iter()
                .map(|id| Some((*id, read[&(strip, *id)].as_ref().ok()?.clone())));
            match values.collect::<Option<Vec<_>>>() {
                Some(values) => {
                    row.given.extend(values);
                    known.push(row);
                }
                None => {
                    lacks.entry("unread".into()).or_default().insert(row.key);
                }
            }
        }
        Ok(known)
    }

    /// Make one row of what the mixer changes together. Where the show has
    /// different values for the strips of a pair, neither of them is sent.
    async fn pair_up(
        &self,
        driver: &str,
        rows: Vec<Row>,
        shown: &HashMap<Place, ParamValue>,
        lacks: &mut BTreeMap<String, HashSet<String>>,
    ) -> Vec<Row> {
        let drv = self.drv(driver);
        let topology = self.driver_topology(driver);
        let places = rows.iter().map(|row| (row.strip(), row.param)).collect();
        let mut members = self.members_of(driver, places).await;
        let mut paired = Vec::<Row>::with_capacity(rows.len());
        let mut held = HashMap::<Place, usize>::new();
        let mut apart = Vec::<Place>::new();
        for mut row in rows {
            let place = (row.strip(), row.param);
            let Some(Ok(strips)) = members.remove(&place) else {
                lacks.entry("unread".into()).or_default().insert(row.key);
                apart.push(place);
                continue;
            };
            // Both values come from the show, so one between two steps of the
            // mixer is the same as itself too.
            let to = &row.legs[0].to;
            let two = strips.iter().any(|strip| {
                let other = shown.get(&(*strip, row.param));
                other.is_some_and(|other| {
                    other != to && !agrees(drv.as_ref(), row.param, other, to)
                })
            });
            if two {
                let what = format!("pair:{}", row.param);
                lacks.entry(what).or_default().insert(row.key);
                apart.push(place);
                continue;
            }
            if let Some(&first) = held.get(&place) {
                paired[first].legs.append(&mut row.legs);
                continue;
            }
            held.extend(
                strips
                    .iter()
                    .map(|strip| ((*strip, row.param), paired.len())),
            );
            let others = strips.iter().filter(|strip| **strip != place.0);
            row.with = others
                .filter_map(|strip| {
                    openfader_core::strip_key_for_index(&topology, usize::from(*strip))
                })
                .collect();
            row.members = strips;
            paired.push(row);
        }
        // What belongs to a value that stays behind stays as well.
        while !apart.is_empty() {
            let gone = std::mem::take(&mut apart);
            paired.retain(|row| {
                let ids = deciding_params(drv.as_ref(), row.param);
                let decides = |(strip, id): &Place| row.members.contains(strip) && ids.contains(id);
                if !gone.iter().any(decides) {
                    return true;
                }
                apart.extend(row.places());
                lacks
                    .entry("model".into())
                    .or_default()
                    .insert(row.key.clone());
                false
            });
        }
        paired
    }

    /// What changes how each of the protected strips sounds. Fails when the
    /// mixer does not tell, so that nothing is sent on a guess.
    async fn kept_strips(
        &self,
        driver: &str,
        epoch: u64,
        keys: &[String],
    ) -> anyhow::Result<Vec<Kept>> {
        let topology = self.driver_topology(driver);
        let known = keys.iter().filter_map(|key| {
            let strip = openfader_core::strip_index_for_key(&topology, key)?;
            Some((key.clone(), strip as u16))
        });
        let known: Vec<_> = known.collect();
        if known.is_empty() {
            return Ok(Vec::new());
        }
        let unsure = || anyhow::anyhow!("The protected channels could not be read. Try again");
        let places = known
            .iter()
            .flat_map(|(_, strip)| [(*strip, "fader"), (*strip, "mute")]);
        let mut kept: Vec<_> = known
            .iter()
            .map(|(key, strip)| Kept {
                key: key.clone(),
                strips: BTreeSet::from([*strip]),
                groups: BTreeSet::new(),
                sources: Vec::new(),
            })
            .collect();
        let members = self.members_of(driver, places.collect()).await;
        for ((strip, _), members) in members {
            let members = members.map_err(|_| unsure())?;
            for held in &mut kept {
                if known
                    .iter()
                    .any(|(key, own)| *own == strip && *key == held.key)
                {
                    held.strips.extend(&members);
                }
            }
        }

        let drv = self.drv(driver);
        let registry = self.registry(driver);
        let caps = self.driver_capabilities(driver);
        let telling = caps
            .iter()
            .copied()
            .filter(|id| *id == "source" || group_of(id).is_some());
        let telling: Vec<_> = telling.collect();
        let strips: BTreeSet<_> = kept.iter().flat_map(|held| held.strips.clone()).collect();
        let mut places = Vec::new();
        for &strip in &strips {
            let family = topology.iter().find(|family| family.contains(strip.into()));
            for &id in &telling {
                let applies = family.zip(registry.find(id)).is_some_and(|(family, def)| {
                    drv.param_applies_at(def, family, StripId(strip))
                        && drv
                            .param_applicable_strips(id)
                            .is_none_or(|strips| strips.contains(&strip))
                });
                if applies {
                    places.push((strip, id));
                }
            }
        }
        for ((strip, id), value) in self.read_settings(driver, epoch, places, false).await? {
            let value = value.map_err(|_| unsure())?;
            for held in kept.iter_mut().filter(|held| held.strips.contains(&strip)) {
                match (group_of(id), &value) {
                    (Some(group), ParamValue::Bool(true)) => {
                        let key = openfader_core::strip_key("dca", group);
                        let index = openfader_core::strip_index_for_key(&topology, &key);
                        held.groups.extend(index.map(|index| index as u16));
                    }
                    (None, ParamValue::Text(text)) if !text.is_empty() => {
                        held.sources.push(value.clone());
                    }
                    _ => {}
                }
            }
        }
        Ok(kept)
    }

    pub(super) async fn put_prepared(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        review: u64,
        (rows, slots): (&[usize], &[u8]),
        protected: &[String],
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Value> {
        self.policy_of(ask.writer).allow_recall()?;
        let (driver, drv) = self.mixer_for_show(epoch)?;
        let reviewed = {
            let reviews = self.prepared.reviews.lock().unwrap();
            reviews.get(ask.writer).cloned()
        };
        let reviewed = reviewed
            .filter(|held| held.id == review && held.epoch == epoch && held.driver == driver)
            .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
        let chosen: HashSet<_> = rows.iter().copied().collect();
        let slots: HashSet<_> = slots.iter().copied().collect();
        let rows = reviewed.rows.iter().filter(|row| chosen.contains(&row.id));
        let rows: Vec<_> = rows.cloned().collect();
        let effects = reviewed.effects.iter();
        let effects = effects.filter(|row| slots.contains(&row.slot));
        let effects: Vec<_> = effects.cloned().collect();
        ensure!(
            rows.len() == chosen.len() && effects.len() == slots.len(),
            CHANGED
        );
        ensure!(
            !rows.is_empty() || !effects.is_empty(),
            "Nothing was chosen"
        );
        // Nothing goes along that was not asked for.
        for row in &rows {
            let missing = row.needs.iter().find(|id| !chosen.contains(*id));
            ensure!(
                missing.is_none(),
                "{} of {} needs {} too",
                row.param,
                row.key,
                missing.map_or("", |id| reviewed.rows[*id].param)
            );
        }
        // The app leaves these out too. This holds whatever it sends.
        let topology = self.driver_topology(&driver);
        let kept = self.kept_strips(&driver, epoch, protected).await?;
        let mut board = Board::default();
        for row in &rows {
            if kept
                .iter()
                .any(|held| held.reached_by(drv.as_ref(), row, &topology))
            {
                board.left.insert(row.id, Left::new(KEPT));
            }
        }
        for row in &effects {
            if kept.iter().any(|held| held.heard_through(row, &topology)) {
                board.effects_left.insert(row.slot, Left::new(KEPT));
            }
        }
        let (mut result, board) = self
            .send_reviewed(ask, epoch, &driver, (&rows, &effects), board, out)
            .await?;
        // Another comparison starts from what the mixer holds now.
        self.prepared.revoke(ask.writer);
        self.settle_work(&driver, &reviewed.model, (&rows, &effects), &board);
        let sent = rows.iter().filter(|row| board.sent.contains(&row.id));
        let changed = effects
            .iter()
            .filter(|row| board.effects_sent.contains(&row.slot));
        let undo = Undo {
            id: review,
            epoch,
            driver: driver.clone(),
            model: reviewed.model.clone(),
            rows: sent
                .map(|row| row.turned(board.done.get(&row.id)))
                .collect(),
            effects: changed
                .map(|row| row.turned(board.effects_done.get(&row.slot)))
                .collect(),
        };
        let undoes = !undo.rows.is_empty() || !undo.effects.is_empty();
        *self.prepared.undo.lock().unwrap() = undoes.then(|| Arc::new(undo));
        result["undo"] = json!(undoes && self.session_live(&driver, epoch));
        result["review"] = json!(review);
        Ok(result)
    }

    /// What the last send replaced, as somebody would see it come back.
    pub(super) async fn undoable(&self, epoch: u64) -> anyhow::Result<Value> {
        let (driver, drv) = self.mixer_for_show(epoch)?;
        let undo = self.prepared.undo.lock().unwrap().clone();
        let undo = undo
            .filter(|held| held.epoch == epoch && held.driver == driver)
            .ok_or_else(|| anyhow::anyhow!(GONE))?;
        let (model, plan) = drv
            .offline_model(&undo.model)
            .ok_or_else(|| anyhow::anyhow!(GONE))?;
        let label = model.label.clone();
        let desk = OfflineDesk::new(model, plan, OfflineWork::default()).await?;
        let switches = switches_of(drv.as_ref());
        let rows: Vec<_> = undo.rows.iter().map(|row| row.shown(&[])).collect();
        let effects = undo.effects.iter();
        let effects: Vec<_> = effects
            .map(|row| row.shown(&desk, &switches, &[]))
            .collect();
        Ok(json!({
            "ok": true, "review": undo.id, "driver": driver, "model": undo.model, "label": label,
            "rows": rows, "effects": effects, "lacks": {}, "names": {}, "same": 0,
        }))
    }

    pub(super) async fn undo_prepared(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        review: u64,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Value> {
        self.policy_of(ask.writer).allow_recall()?;
        let (driver, _) = self.mixer_for_show(epoch)?;
        let undo = self.prepared.undo.lock().unwrap().clone();
        let undo = undo
            .filter(|held| held.id == review && held.epoch == epoch && held.driver == driver)
            .ok_or_else(|| anyhow::anyhow!(GONE))?;
        let work = (&undo.rows[..], &undo.effects[..]);
        let (mut result, board) = self
            .send_reviewed(ask, epoch, &driver, work, Board::default(), out)
            .await?;
        // What was not reached, because somebody stopped it, can still be
        // undone.
        let rows = undo.rows.iter().filter(|row| !board.settled(row));
        let effects = undo
            .effects
            .iter()
            .filter(|row| !board.effect_settled(row.slot));
        let rest = Undo {
            id: undo.id,
            epoch,
            driver: driver.clone(),
            model: undo.model.clone(),
            rows: rows.cloned().collect(),
            effects: effects.cloned().collect(),
        };
        let more = !rest.rows.is_empty() || !rest.effects.is_empty();
        *self.prepared.undo.lock().unwrap() = more.then(|| Arc::new(rest));
        result["undo"] = json!(more && self.session_live(&driver, epoch));
        result["review"] = json!(review);
        Ok(result)
    }

    /// Keep what the mixer made of the values, with its own steps. The next
    /// comparison would show each rounding as a difference otherwise.
    fn settle_work(
        &self,
        driver: &str,
        model: &str,
        (rows, effects): (&[Row], &[EffectRow]),
        board: &Board,
    ) {
        let Some((model, plan)) = self.real_drv(driver).offline_model(model) else {
            return;
        };
        let live = self.driver_topology(driver);
        let topology = plan.topology();
        let mut work = self.prepared_work(driver, &model.id, &topology);
        for row in rows {
            let held = board.done.get(&row.id).into_iter().flatten();
            for (leg, now) in row.legs.iter().zip(held) {
                let key = openfader_core::strip_key_for_index(&live, leg.strip.into());
                let index =
                    key.and_then(|key| openfader_core::strip_index_for_key(&topology, &key));
                let key = index.map(|index| (index as u16, row.param.to_string()));
                if let Some(value) = key.and_then(|key| work.edited.params.get_mut(&key)) {
                    *value = now.clone();
                }
            }
        }
        for row in effects {
            let now = board.effects_done.get(&row.slot);
            if let Some((now, effect)) = now.zip(work.edited.effects.get_mut(&row.slot)) {
                for (id, value) in &mut effect.params {
                    if let Some(now) = now.params.get(id) {
                        *value = *now;
                    }
                }
            }
        }
        self.keep_or_tell(driver, &model.id, &work, &topology);
    }

    /// Send these rows, what makes it quieter first. Fails only as long as
    /// nothing was sent. `board` has what is left out from the start.
    async fn send_reviewed(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        driver: &str,
        (rows, effects): (&[Row], &[EffectRow]),
        board: Board,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<(Value, Board)> {
        ensure!(
            self.reserve_native_request(ask.writer, epoch, ask.request_id),
            "This was already sent. Check the mixer"
        );
        let _native = crate::engine::turn(&self.native_lane)
            .await
            .map_err(|_| anyhow::anyhow!(BUSY))?;
        let _routing = crate::engine::turn(&self.routing_mutation)
            .await
            .map_err(|_| anyhow::anyhow!(BUSY))?;
        let drv = self.drv(driver);
        let desk = if effects.is_empty() {
            None
        } else {
            let (model, plan) = drv
                .offline_model(&drv.query_info().await?.model)
                .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
            Some(OfflineDesk::new(model, plan, OfflineWork::default()).await?)
        };
        // Levels that still move from a recall would take the ones sent here.
        self.end_glide().await;

        let access = SceneRecallAccess {
            writer: ask.writer,
            policy_revision: ask.policy_revision,
            generation: epoch,
            driver: driver.to_string(),
        };
        let active = || {
            self.native_access(ask.writer, driver, epoch, ask.request_id, false)
                && !self.prepared.leaving()
        };
        let progress = RecallProgress {
            active: &active,
            dispatch: AtomicBool::new(false),
        };
        let run = Run::new(self, &access, &progress, board);
        let steps = super::send::steps_of(drv.as_ref(), rows);
        let work = async {
            self.send_rows(&run, rows, &steps, |step| step <= Step::Settings)
                .await;
            if let Some(desk) = &desk {
                self.send_effects(&run, desk, effects, out).await;
            }
            self.send_rows(&run, rows, &steps, |step| step > Step::Settings)
                .await;
        };
        let total = rows.len() + effects.len();
        let tell = async {
            let mut told = None;
            loop {
                let done = run.board.lock().unwrap().touched(rows, effects);
                if told.replace(done) != Some(done) {
                    let request_id = ask.request_id.to_string();
                    let event = Event::PrepareProgress {
                        request_id,
                        done,
                        total,
                    };
                    self.unicast(ask.writer, event);
                }
                tokio::time::sleep(TELL).await;
            }
        };
        tokio::select! {
            biased;
            () = work => {}
            () = tell => {}
        }

        let stopped = run.check(self).err().map(|error| why(&error));
        if progress.dispatch.load(Ordering::Acquire) {
            self.note_write(ask.writer);
            self.touch_holder_locks(ask.writer);
        }
        if !self.session_live(driver, epoch) {
            self.repair_dirty.store(true, Ordering::Release);
        }
        let board = std::mem::take(&mut *run.board.lock().unwrap());
        let unsettled = rows.iter().any(|row| !board.settled(row))
            || effects.iter().any(|row| !board.effect_settled(row.slot));
        // A lost connection is told even where each row has its reason.
        let lost = run.silent() || !self.session_live(driver, epoch);
        let missing: Vec<_> = rows
            .iter()
            .filter(|row| !board.done.contains_key(&row.id))
            .map(|row| {
                let left = board.left.get(&row.id);
                let because = left.and_then(|left| left.because);
                let because = because.and_then(|id| rows.iter().find(|row| row.id == id));
                json!({
                    "id": row.id, "ch": row.strip(), "key": row.key, "with": row.with,
                    "param": row.param, "to": param_value_json(&row.legs[0].to),
                    "reason": reason(left, board.sent.contains(&row.id)),
                    "because": because.map(|row| json!({"key": row.key, "param": row.param})),
                    "sent": board.sent.contains(&row.id),
                    "untried": left.is_none() && !board.sent.contains(&row.id),
                })
            })
            .chain(
                effects
                    .iter()
                    .filter(|row| !board.effects_done.contains_key(&row.slot))
                    .map(|row| {
                        let sent = board.effects_sent.contains(&row.slot);
                        let left = board.effects_left.get(&row.slot);
                        json!({
                            "slot": row.slot, "reason": reason(left, sent), "sent": sent,
                            "untried": left.is_none() && !sent,
                        })
                    }),
            )
            .collect();
        let tells = unsettled || lost && !missing.is_empty();
        let result = json!({
            "ok": true, "total": total,
            "arrived": board.done.len() + board.effects_done.len(),
            "missing": missing, "overrode_locks": board.locks,
            "message": stopped.filter(|_| tells),
        });
        Ok((result, board))
    }
}

fn reason(left: Option<&Left>, sent: bool) -> String {
    match left {
        Some(left) => left.reason.clone(),
        None if sent => "Sent, but not checked".into(),
        None => "Not sent".into(),
    }
}

/// The number of the group that this setting assigns a strip to.
fn group_of(param: &str) -> Option<u16> {
    param
        .strip_prefix("dca")?
        .strip_suffix("_assign")?
        .parse()
        .ok()
}

/// The strips that are heard through an effect: the ones that hold it as an
/// insert, and the ones that bring it back.
fn effect_strips(drv: &dyn DynDriver, slot: u8) -> Vec<String> {
    let target = openfader_core::strip_key("fx", slot.into());
    let mut strips: BTreeSet<_> = drv.fx_return_strips(slot).into_iter().collect();
    for control in drv.destination_controls() {
        if control.surface == openfader_core::effect_inserts::SURFACE && control.target == target {
            strips.extend(control.members);
        }
    }
    strips.into_iter().collect()
}

fn kept_by(kept: &[Kept], reaches: impl Fn(&Kept) -> bool) -> Vec<&str> {
    let reached = kept.iter().filter(|held| reaches(held));
    reached.map(|held| held.key.as_str()).collect()
}

impl Kept {
    fn has(&self, keys: &[String], topology: &[StripFamily]) -> bool {
        keys.iter().any(|key| {
            openfader_core::strip_index_for_key(topology, key)
                .is_some_and(|index| self.strips.contains(&(index as u16)))
        })
    }

    /// Whether this row changes how the strip sounds, or how it looks.
    fn reached_by(&self, drv: &dyn DynDriver, row: &Row, topology: &[StripFamily]) -> bool {
        let own = |strips: &BTreeSet<u16>| row.members.iter().any(|strip| strips.contains(strip));
        let shared = drv.input_params().contains(&row.param)
            && row
                .given
                .iter()
                .any(|(id, source)| *id == "source" && self.sources.contains(source));
        own(&self.strips)
            || matches!(row.param, "fader" | "mute") && own(&self.groups)
            || self.has(&row.into, topology)
            || shared
    }

    fn heard_through(&self, row: &EffectRow, topology: &[StripFamily]) -> bool {
        self.has(&row.strips, topology)
    }
}

impl Row {
    pub(super) fn strip(&self) -> u16 {
        self.legs[0].strip
    }

    pub(super) fn places(&self) -> impl Iterator<Item = Place> + '_ {
        self.legs.iter().map(|leg| (leg.strip, self.param))
    }

    /// For the app. `reaches` names the protected strips it changes.
    fn shown(&self, reaches: &[&str]) -> Value {
        json!({
            "id": self.id, "part": self.part, "ch": self.strip(), "key": self.key,
            "with": self.with, "param": self.param, "into": self.into,
            "needs": self.needs, "from": param_value_json(&self.legs[0].from),
            "to": param_value_json(&self.legs[0].to), "reaches": reaches,
        })
    }

    /// The way back. `held` is what the mixer made of the values.
    fn turned(&self, held: Option<&Vec<ParamValue>>) -> Self {
        let legs = self.legs.iter().enumerate();
        let legs = legs.map(|(index, leg)| {
            let now = held.and_then(|held| held.get(index)).unwrap_or(&leg.to);
            Leg {
                strip: leg.strip,
                from: now.clone(),
                to: leg.from.clone(),
            }
        });
        Self {
            legs: legs.collect(),
            ..self.clone()
        }
    }
}

impl Undo {
    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }
}

impl EffectRow {
    /// For the app, with the names of its effects.
    fn shown(&self, desk: &OfflineDesk, switches: &Switches, reaches: &[&str]) -> Value {
        let label = |id: &str| {
            desk.effect_named(self.slot, id)
                .map_or(id, |caps| caps.label.as_str())
                .to_string()
        };
        let another = self.from.fx_type != self.to.fx_type;
        let changed = self.to.params.iter().filter(|(id, value)| {
            let now = self.from.params.get(*id);
            another || now.is_none_or(|now| !same_position(*now, **value))
        });
        let on = heard(&self.to, switches);
        let switched = on != heard(&self.from, switches);
        json!({
            "slot": self.slot, "from": label(&self.from.fx_type),
            "to": label(&self.to.fx_type), "values": changed.count(),
            "on": switched.then_some(on), "strips": self.strips, "reaches": reaches,
        })
    }

    fn turned(&self, held: Option<&OfflineEffect>) -> Self {
        Self {
            from: held.unwrap_or(&self.to).clone(),
            to: self.from.clone(),
            ..self.clone()
        }
    }
}

/// An id that only a desk without a mixer shows, instead of another one.
fn desk_only(desk: &OfflineDesk, id: &str) -> bool {
    desk.plan().param_read_only(id)
}

pub(super) fn same_position(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2e-3
}

pub(super) fn same_effect(a: &OfflineEffect, b: &OfflineEffect) -> bool {
    a.fx_type == b.fx_type
        && b.params.iter().all(|(id, value)| {
            a.params
                .get(id)
                .is_some_and(|held| same_position(*held, *value))
        })
}
