//! Take a show from the connected mixer, and put a prepared one on it.
//!
//! Writes go the way of a scene recall, with its guards. Every value is read
//! before and after, so the answer says what did not arrive.
use super::*;
use crate::drivers::deciding_params;
use anyhow::ensure;
use futures::future::{BoxFuture, FutureExt};
use futures::stream::{self, StreamExt};
use openfader_core::params::{ParamCondition, ParamKind};
use scene_recall::{Protected, RecallProgress, SceneRecallAccess};

const CHANGED: &str = "The mixer changed since the comparison. Compare again";
const MOVED: &str = "Changed on the mixer in the meantime";
const SILENT: &str = "The mixer did not answer";
const BUSY: &str = "The mixer is busy with another change. Try again in a moment";
/// How long a mixer may take to show a value it was sent.
const ARRIVES: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(150),
    Duration::from_millis(400),
    Duration::from_millis(900),
];

/// One setting of one strip of the connected mixer.
type Place = (u16, &'static str);

pub(super) struct Ask<'a> {
    pub(super) writer: &'a str,
    pub(super) policy_revision: u64,
    pub(super) request_id: &'a str,
}

#[derive(Clone, Debug)]
struct Row {
    id: usize,
    strip: u16,
    key: String,
    param: &'static str,
    part: &'static str,
    /// The mixes that a send goes to.
    into: Vec<String>,
    /// The rows that decide what this one means.
    needs: Vec<usize>,
    from: ParamValue,
    to: ParamValue,
}

#[derive(Clone, Debug)]
struct EffectRow {
    slot: u8,
    from: OfflineEffect,
    to: OfflineEffect,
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
    rows: Vec<Row>,
    effects: Vec<EffectRow>,
}

/// What a write left open.
#[derive(Default)]
struct Written {
    rows: Vec<(Row, String)>,
    effects: Vec<(EffectRow, String)>,
    locks: std::collections::BTreeSet<u16>,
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
    if kind == StripKind::Main && matches!(group, "fader_pan" | "mute") {
        return "main";
    }
    let look = param == "name"
        || !drv.param_swatches(param).is_empty()
        || !drv.param_symbols(param).is_empty();
    match group {
        _ if look => "names",
        "eq" | "dyn" => "processing",
        "fader_pan" | "mute" | "sends_main" => "levels",
        "input" => "preamp",
        _ if group.starts_with("sends_") => "sends",
        _ => "other",
    }
}

/// What is never put on a mixer, whatever a file says.
fn never(drv: &dyn DynDriver, param: &str) -> bool {
    param == "phantom" || crate::drivers::recall_group(drv, param) == "source"
}

fn agrees(drv: &dyn DynDriver, param: &str, read: &ParamValue, wanted: &ParamValue) -> bool {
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
fn arrived(
    def: Option<&openfader_core::params::ParamDef>,
    before: f32,
    read: f32,
    wanted: f32,
) -> bool {
    def.is_some_and(|def| def.kind == ParamKind::Float && one_step(def.min, def.max, read, wanted))
        && (read - wanted).abs() <= (read - before).abs()
}

fn why(error: &anyhow::Error) -> String {
    if is_timeout_error(error) {
        SILENT.into()
    } else {
        error.to_string()
    }
}

/// For each row the ones that decide what it means, and what decides about
/// those. Without them on the mixer the value would be another one.
fn needs_of(drv: &dyn DynDriver, rows: &[Row]) -> Vec<Vec<usize>> {
    let mut deciding = HashMap::new();
    rows.iter()
        .map(|row| {
            let mut found = vec![row.id];
            let mut next = 0;
            while let Some(&id) = found.get(next) {
                let ids = deciding
                    .entry(rows[id].param)
                    .or_insert_with(|| deciding_params(drv, rows[id].param));
                next += 1;
                if ids.is_empty() {
                    continue;
                }
                for other in rows {
                    if other.strip == row.strip
                        && ids.contains(other.param)
                        && !found.contains(&other.id)
                    {
                        found.push(other.id);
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

    async fn read_setting(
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
    async fn read_settings(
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

    async fn live_effect(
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
            .ok_or_else(|| anyhow::anyhow!("The mixer did not answer"))?;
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
        if edits > 0 && !replace {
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
        ensure!(!taken.params.is_empty(), "The mixer did not answer");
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
    ) -> anyhow::Result<Value> {
        let (driver, drv) = self.mixer_for_show(epoch)?;
        let (model, plan) = drv
            .offline_model(model)
            .ok_or_else(|| anyhow::anyhow!("This show is for another mixer"))?;
        let from = plan.topology();
        let work = self.prepared_work(&driver, &model.id, &from);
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
        let desk = OfflineDesk::new(model.clone(), plan, work.clone()).await?;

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
        let mut lacks = BTreeMap::<String, HashSet<String>>::new();
        let mut plan_rows = Vec::new();
        for ((strip, id), value) in &wanted.params {
            let Some(key) = openfader_core::strip_key_for_index(&from, usize::from(*strip)) else {
                continue;
            };
            let place = openfader_core::strip_index_for_key(&to, &key)
                .and_then(|index| Some((index, to.iter().find(|family| family.contains(index))?)));
            let Some((index, family)) = place else {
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
                if let Ok(value) = desk.get_param(StripId(strip), id).await {
                    here.extend(number(&value).map(|value| (id, value)));
                }
                // One that goes along has the value of the show by then.
                let goes = wanted.params.get(&(strip, id.to_string())).and_then(number);
                let live = read
                    .get(&(index, id))
                    .and_then(|read| number(read.as_ref().ok()?));
                // One that was not read does not go.
                let then = live.map(|live| goes.unwrap_or(live));
                there.extend(then.map(|value| (id, value)));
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
            rows.push(Row {
                id: 0,
                strip: index,
                key,
                param: id,
                part,
                into,
                needs: Vec::new(),
                from: now.clone(),
                to: value,
            });
        }
        rows.sort_by(|a, b| {
            (a.strip, safe_order_key(a.param)).cmp(&(b.strip, safe_order_key(b.param)))
        });
        for (id, row) in rows.iter_mut().enumerate() {
            row.id = id;
        }
        let needs = needs_of(drv.as_ref(), &rows);
        for (row, needs) in rows.iter_mut().zip(needs) {
            row.needs = needs;
        }

        let caps = drv.fx_type_caps().into_iter();
        let switches: Switches = caps.map(|caps| (caps.id, caps.switches)).collect();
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

        let label = |slot: u8, id: &str| {
            desk.effect_named(slot, id)
                .map_or(id, |caps| caps.label.as_str())
                .to_string()
        };
        let shown_rows: Vec<_> = rows
            .iter()
            .map(|row| {
                json!({
                    "id": row.id, "part": row.part, "ch": row.strip, "key": row.key,
                    "param": row.param, "into": row.into, "needs": row.needs,
                    "from": param_value_json(&row.from), "to": param_value_json(&row.to),
                })
            })
            .collect();
        let shown_effects: Vec<_> = effects
            .iter()
            .map(|row| {
                let changed = row
                    .to
                    .params
                    .iter()
                    .filter(|(id, value)| {
                        row.from.fx_type != row.to.fx_type
                            || row
                                .from
                                .params
                                .get(*id)
                                .is_none_or(|now| !same_position(*now, **value))
                    })
                    .count();
                let on = heard(&row.to, &switches);
                let switched = on != heard(&row.from, &switches);
                json!({
                    "slot": row.slot, "from": label(row.slot, &row.from.fx_type),
                    "to": label(row.slot, &row.to.fx_type), "values": changed,
                    "on": switched.then_some(on),
                })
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
        *self.prepared.review.lock().unwrap() = Some(review);
        Ok(json!({
            "ok": true, "review": id, "driver": driver, "model": model.id, "label": model.label,
            "rows": shown_rows, "effects": shown_effects, "lacks": lacks, "same": same,
        }))
    }

    fn next_prepared_id(&self) -> u64 {
        self.prepared.sequence.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(super) async fn put_prepared(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        review: u64,
        (rows, slots): (&[usize], &[u8]),
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Value> {
        self.policy_of(ask.writer).allow_recall()?;
        let (driver, _) = self.mixer_for_show(epoch)?;
        let reviewed = self.prepared.review.lock().unwrap().clone();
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
        let (mut result, done) = self
            .write_reviewed(ask, epoch, &driver, (rows, effects), true, out)
            .await?;
        // Another comparison starts from what the mixer holds now.
        *self.prepared.review.lock().unwrap() = None;
        self.settle_work(&driver, &reviewed.model, &done);
        let undo = Undo {
            id: review,
            epoch,
            driver: driver.clone(),
            rows: done.rows.iter().map(Row::turned).collect(),
            effects: done.effects.iter().map(EffectRow::turned).collect(),
        };
        let undoes = !undo.rows.is_empty() || !undo.effects.is_empty();
        *self.prepared.undo.lock().unwrap() = undoes.then(|| Arc::new(undo));
        result["undo"] = json!(undoes);
        result["review"] = json!(review);
        Ok(result)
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
            .ok_or_else(|| anyhow::anyhow!("This can no longer be undone"))?;
        let work = (undo.rows.clone(), undo.effects.clone());
        let (result, _) = self
            .write_reviewed(ask, epoch, &driver, work, false, out)
            .await?;
        *self.prepared.undo.lock().unwrap() = None;
        Ok(result)
    }

    /// Keep what the mixer made of the values, with its own steps. The next
    /// comparison would show each rounding as a difference otherwise.
    fn settle_work(&self, driver: &str, model: &str, done: &Done) {
        let Some((model, plan)) = self.real_drv(driver).offline_model(model) else {
            return;
        };
        let topology = plan.topology();
        let mut work = self.prepared_work(driver, &model.id, &topology);
        for row in &done.rows {
            let index = openfader_core::strip_index_for_key(&topology, &row.key);
            let key = index.map(|index| (index as u16, row.param.to_string()));
            if let Some(value) = key.and_then(|key| work.edited.params.get_mut(&key)) {
                *value = row.to.clone();
            }
        }
        for row in &done.effects {
            if let Some(effect) = work.edited.effects.get_mut(&row.slot) {
                for (id, value) in &mut effect.params {
                    if let Some(now) = row.to.params.get(id) {
                        *value = *now;
                    }
                }
            }
        }
        if let Err(error) = self.keep_work(driver, &model.id, &work, &topology) {
            openfader_core::diagnostic!("engine: a prepared show was not saved: {error}");
        }
    }

    /// Write rows that still are as reviewed, and read all of them back. If
    /// one is not, `strict` refuses all of it, and otherwise it stays out.
    /// Returns the answer, and what the mixer holds now of what arrived.
    async fn write_reviewed(
        &self,
        ask: &Ask<'_>,
        epoch: u64,
        driver: &str,
        (mut rows, mut effects): (Vec<Row>, Vec<EffectRow>),
        strict: bool,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<(Value, Done)> {
        ensure!(
            self.reserve_native_request(ask.writer, epoch, ask.request_id),
            "This was already sent. Check the mixer"
        );
        let _native = self
            .native_lane
            .try_lock()
            .map_err(|_| anyhow::anyhow!(BUSY))?;
        let _routing = self
            .routing_mutation
            .try_lock()
            .map_err(|_| anyhow::anyhow!(BUSY))?;
        let drv = self.drv(driver);
        let topology = self.driver_topology(driver);
        let (desk_model, plan) = drv
            .offline_model(&drv.query_info().await?.model)
            .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
        let desk = OfflineDesk::new(desk_model, plan, OfflineWork::default()).await?;

        // Nobody has seen another value than the reviewed one replaced.
        let places = rows.iter().map(Row::place).collect();
        let now = self.read_settings(driver, epoch, places, false).await?;
        let mut moved = Vec::new();
        for row in &rows {
            let same = match &now[&(row.strip, row.param)] {
                Ok(now) => agrees(drv.as_ref(), row.param, now, &row.from),
                Err(error) => anyhow::bail!("{}. Nothing was changed", why(error)),
            };
            ensure!(same || !strict, CHANGED);
            if !same {
                moved.push(row.missing(Some(MOVED)));
            }
        }
        rows.retain(|row| {
            let now = now[&(row.strip, row.param)].as_ref();
            now.is_ok_and(|now| agrees(drv.as_ref(), row.param, now, &row.from))
        });
        let mut still = Vec::new();
        for row in effects {
            let now = self.live_effect(drv.as_ref(), &desk, row.slot).await?;
            let same = same_effect(&now, &row.from);
            ensure!(same || !strict, CHANGED);
            match same {
                true => still.push(row),
                false => moved.push(row.missing(Some(MOVED))),
            }
        }
        effects = still;

        let access = SceneRecallAccess {
            writer: ask.writer,
            policy_revision: ask.policy_revision,
            generation: epoch,
            driver: driver.to_string(),
        };
        let active = || self.native_access(ask.writer, driver, epoch, ask.request_id, false);
        let progress = RecallProgress {
            active: &active,
            dispatch: AtomicBool::new(false),
        };
        let mut open = Written::default();
        // Levels come last, so that nothing gets loud before it is set up.
        let level = |row: &Row| {
            matches!(
                crate::drivers::recall_group(drv.as_ref(), row.param),
                "fader_pan" | "mute"
            )
        };
        let (levels, others): (Vec<_>, Vec<_>) = rows.iter().cloned().partition(level);
        let steps = [(others, effects.clone()), (levels, Vec::new())];
        let mut stopped = None;
        for (rows, effects) in steps {
            let sent = self
                .write_apart(&access, &progress, &topology, rows, effects, &mut open, out)
                .await;
            if let Err(error) = sent {
                stopped = Some(why(&error));
                break;
            }
        }
        let wrote = progress.dispatch.load(Ordering::Acquire);
        if wrote {
            self.note_write(ask.writer);
        }
        if !self.session_live(driver, epoch) {
            self.repair_dirty.store(true, Ordering::Release);
            anyhow::bail!(
                "The connection to the mixer changed. Check the mixer, then compare again"
            );
        }

        // The values read back tell more than the ones that were sent.
        let sent: HashSet<_> = rows.iter().map(|row| (row.strip, row.param)).collect();
        out.retain(|event| {
            !matches!(event, Event::Param { ch, field, .. } if sent.contains(&(*ch, field.as_str())))
        });
        let (done, mut missing) = self
            .what_arrived(
                driver,
                epoch,
                &desk,
                (rows, effects),
                &open,
                stopped.as_deref(),
            )
            .await?;
        missing.append(&mut moved);
        self.touch_holder_locks(ask.writer);
        let count = done.rows.len() + done.effects.len();
        Ok((
            json!({
                "ok": true, "arrived": count, "missing": missing,
                "overrode_locks": open.locks, "message": stopped,
            }),
            done,
        ))
    }

    /// Send everything at once. Where the mixer refuses, look for the values
    /// it refuses in halves, so that one of them does not keep back the rest.
    #[allow(clippy::too_many_arguments)]
    async fn write_apart(
        &self,
        access: &SceneRecallAccess<'_>,
        progress: &RecallProgress<'_>,
        topology: &[StripFamily],
        rows: Vec<Row>,
        effects: Vec<EffectRow>,
        open: &mut Written,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<()> {
        let drv = self.drv(&access.driver);
        let mut waiting = vec![(rows, effects)];
        while let Some((mut rows, mut effects)) = waiting.pop() {
            if rows.is_empty() && effects.is_empty() {
                continue;
            }
            let sent = async {
                let (scene, scope) = recall_of(drv.as_ref(), &rows, &effects, topology).await?;
                let only = Protected::within(Some(&scope));
                self.recall_transaction(&scene, 0, &only, access, out, Some(progress))
                    .await
            };
            let error = match sent.await {
                Ok(done) => {
                    open.locks.extend(done.locks);
                    continue;
                }
                Err(error) => error,
            };
            self.check_scene_recall(access)?;
            ensure!((progress.active)(), "Stopped");
            if is_timeout_error(&error) && drv.control_health().await.is_err() {
                return Err(error);
            }
            if rows.len() + effects.len() == 1 {
                let reason = why(&error);
                open.rows
                    .extend(rows.pop().map(|row| (row, reason.clone())));
                open.effects.extend(effects.pop().map(|row| (row, reason)));
            } else if effects.is_empty() {
                let second = rows.split_off(rows.len() / 2);
                waiting.push((second, Vec::new()));
                waiting.push((rows, Vec::new()));
            } else {
                for effect in effects.into_iter().rev() {
                    waiting.push((Vec::new(), vec![effect]));
                }
                waiting.push((rows, Vec::new()));
            }
        }
        Ok(())
    }

    async fn what_arrived(
        &self,
        driver: &str,
        epoch: u64,
        desk: &OfflineDesk,
        (rows, effects): (Vec<Row>, Vec<EffectRow>),
        open: &Written,
        stopped: Option<&str>,
    ) -> anyhow::Result<(Done, Vec<Value>)> {
        let drv = self.drv(driver);
        let registry = self.registry(driver);
        let mut done = Done::default();
        let mut waiting = rows;
        let mut unread = HashSet::new();
        for pause in ARRIVES {
            if waiting.is_empty() {
                break;
            }
            tokio::time::sleep(pause).await;
            let started = Instant::now();
            let places = waiting.iter().map(Row::place).collect();
            let now = self.read_settings(driver, epoch, places, false).await?;
            waiting.retain(|row| {
                let Ok(read) = &now[&(row.strip, row.param)] else {
                    unread.insert(row.id);
                    return true;
                };
                unread.remove(&row.id);
                self.apply_received(row.strip, row.param, read, Instant::now(), Some(started));
                let near = || {
                    let (before, read) = (number(&row.from)?, number(read)?);
                    Some(arrived(
                        registry.find(row.param),
                        before,
                        read,
                        number(&row.to)?,
                    ))
                };
                if !agrees(drv.as_ref(), row.param, read, &row.to) && near() != Some(true) {
                    return true;
                }
                done.rows.push(Row {
                    to: read.clone(),
                    ..row.clone()
                });
                false
            });
        }
        done.rows.sort_by_key(|row| row.id);
        let mut missing: Vec<_> = waiting
            .iter()
            .map(|row| {
                let refused = open.rows.iter().find(|(open, _)| open.id == row.id);
                let reason = refused.map(|(_, reason)| reason.as_str()).or(stopped);
                row.missing(reason.or(unread.contains(&row.id).then_some(SILENT)))
            })
            .collect();
        for row in effects {
            let now = self.live_effect(drv.as_ref(), desk, row.slot).await.ok();
            let held = now.filter(|now| {
                now.fx_type == row.to.fx_type
                    && row.to.params.iter().all(|(id, wanted)| {
                        let read = now.params.get(id).copied();
                        let before = row.from.params.get(id).copied();
                        let before = before.filter(|_| row.from.fx_type == row.to.fx_type);
                        read.is_some_and(|read| {
                            same_position(read, *wanted)
                                || ((read - wanted).abs() <= 0.0125
                                    && before.is_none_or(|before| {
                                        (read - wanted).abs() <= (read - before).abs()
                                    }))
                        })
                    })
            });
            if let Some(now) = held {
                done.effects.push(EffectRow { to: now, ..row });
                continue;
            }
            let refused = open.effects.iter().find(|(open, _)| open.slot == row.slot);
            let reason = refused.map(|(_, reason)| reason.as_str()).or(stopped);
            missing.push(row.missing(reason));
        }
        Ok((done, missing))
    }
}

/// What arrived, with the values the mixer made of it.
#[derive(Default)]
struct Done {
    rows: Vec<Row>,
    effects: Vec<EffectRow>,
}

impl Row {
    fn place(&self) -> Place {
        (self.strip, self.param)
    }

    fn turned(&self) -> Self {
        Self {
            from: self.to.clone(),
            to: self.from.clone(),
            ..self.clone()
        }
    }

    fn missing(&self, reason: Option<&str>) -> Value {
        json!({
            "ch": self.strip, "key": self.key, "param": self.param,
            "to": param_value_json(&self.to), "reason": reason,
        })
    }
}

impl EffectRow {
    fn turned(&self) -> Self {
        Self {
            slot: self.slot,
            from: self.to.clone(),
            to: self.from.clone(),
        }
    }

    fn missing(&self, reason: Option<&str>) -> Value {
        json!({"slot": self.slot, "reason": reason})
    }
}

/// An id that only a desk without a mixer shows, instead of another one.
fn desk_only(desk: &OfflineDesk, id: &str) -> bool {
    desk.plan().param_read_only(id)
}

fn same_position(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2e-3
}

fn same_effect(a: &OfflineEffect, b: &OfflineEffect) -> bool {
    a.fx_type == b.fx_type
        && b.params.iter().all(|(id, value)| {
            a.params
                .get(id)
                .is_some_and(|held| same_position(*held, *value))
        })
}

/// A recall of these rows and nothing else.
async fn recall_of(
    drv: &dyn DynDriver,
    rows: &[Row],
    effects: &[EffectRow],
    topology: &[StripFamily],
) -> anyhow::Result<(StoredScene, RecallScope)> {
    let mut strips = Vec::<StoredStrip>::new();
    let mut groups = std::collections::BTreeSet::new();
    for row in rows {
        groups.insert(crate::drivers::recall_group(drv, row.param).to_string());
        let held = strips.iter().position(|strip| strip.strip == row.strip);
        let place = match held {
            Some(place) => place,
            None => {
                // A recall of levels sets both, so the other one stays as it is.
                let strip = StripId(row.strip);
                strips.push(StoredStrip {
                    strip: row.strip,
                    key: openfader_core::strip_key_for_index(topology, usize::from(row.strip)),
                    name: String::new(),
                    fader: drv.get_fader(strip).await?,
                    mute: drv.get_mute(strip).await?,
                    params: HashMap::new(),
                });
                strips.len() - 1
            }
        };
        let strip = &mut strips[place];
        match (row.param, &row.to) {
            ("fader", ParamValue::Float(value)) => strip.fader = *value,
            ("mute", ParamValue::Bool(value)) => strip.mute = *value,
            (id, value) => {
                strip.params.insert(id.to_string(), param_value_json(value));
            }
        }
        // Which preamp this gain belongs to, as it is now. Not in the scope,
        // so it is compared and not written.
        for context in drv.param_write_context(row.param) {
            if !strip.params.contains_key(*context) {
                let value = drv.get_param(StripId(row.strip), context).await?;
                strip
                    .params
                    .insert(context.to_string(), param_value_json(&value));
            }
        }
    }
    let scope = RecallScope {
        strips: Some(strips.iter().map(|strip| strip.strip).collect()),
        strip_keys: None,
        groups: Some(groups.into_iter().collect()),
        globals: Some(match effects.is_empty() {
            true => Vec::new(),
            false => vec!["fx".to_string()],
        }),
    };
    // These mixers have no on or bypass for a slot, only a switch among the
    // values of some effects and the inserts of the strips. What does not
    // differ is not sent, so both stay as they are on the mixer.
    let differs = |row: &EffectRow, id: &str, value: f32| {
        let held = row.from.params.get(id);
        row.from.fx_type != row.to.fx_type || held.is_none_or(|held| !same_position(*held, value))
    };
    let fx = effects.iter().map(|row| StoredFx {
        slot: row.slot,
        fx_type: row.to.fx_type.clone(),
        on: true,
        bypass: false,
        params: row
            .to
            .params
            .iter()
            .filter(|(id, value)| differs(row, id, **value))
            .map(|(id, value)| (id.clone(), *value))
            .collect(),
        insert: None,
    });
    let scene = StoredScene {
        number: 0,
        name: String::new(),
        saved_at: now_unix(),
        main_fader: None,
        strips,
        fx: fx.collect(),
        routing: Vec::new(),
        mute_groups: None,
        automix: None,
        output_taps: None,
        monitor: None,
        rta: None,
        output_eq: None,
        link_settings: None,
        native_processors: None,
    };
    Ok((scene, scope))
}
