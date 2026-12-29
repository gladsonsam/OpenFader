//! A mixer to prepare a show on while no mixer is connected.
//!
//! The strips, ranges, choices and effects are the ones the driver describes
//! for the chosen model. The values stay in memory: nothing here has a
//! connection, so nothing here can reach a mixer.
use super::*;
use openfader_core::params::{ParamKind, ParamPresentation};
use std::collections::HashSet;
use std::sync::Mutex;

/// A model that a driver can describe without a connection.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OfflineModel {
    /// The name the mixer reports about itself.
    pub id: String,
    pub label: String,
}

pub fn offline_model(label: String, id: &str) -> OfflineModel {
    OfflineModel {
        id: id.to_string(),
        label,
    }
}

/// One setting of one strip.
pub type OfflineKey = (u16, String);

/// An effect with the values that are known. The others have their default.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OfflineEffect {
    pub fx_type: String,
    pub params: BTreeMap<String, f32>,
}

/// The settings that are known. Everything else has its start value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfflineValues {
    pub params: BTreeMap<OfflineKey, ParamValue>,
    pub effects: BTreeMap<u8, OfflineEffect>,
}

/// What was taken from a mixer, and what was changed since.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfflineWork {
    pub taken: OfflineValues,
    pub edited: OfflineValues,
}

pub struct OfflineDesk {
    pub model: OfflineModel,
    plan: Arc<dyn DynDriver>,
    registry: ParamRegistry,
    families: Vec<StripFamily>,
    capabilities: &'static [&'static str],
    presentations: &'static [ParamPresentation],
    effects: Vec<crate::protocol::FxTypeCaps>,
    work: Mutex<OfflineWork>,
    /// Counts the edits, so that whoever stores them sees new ones.
    revision: tokio::sync::watch::Sender<u64>,
}

/// The settings that decide what another setting means, such as the loaded
/// model of a compressor.
pub fn deciding_params(drv: &dyn DynDriver, param: &str) -> HashSet<&'static str> {
    let mut ids = HashSet::new();
    for row in drv
        .param_presentations()
        .iter()
        .filter(|row| row.id == param)
    {
        if let Some(when) = &row.when {
            when.collect_ids(&mut ids);
        }
    }
    ids.remove(param);
    ids
}

/// The group a setting belongs to in a recall.
pub fn recall_group(drv: &dyn DynDriver, param: &str) -> &'static str {
    drv.param_recall_group(param)
        .unwrap_or_else(|| crate::engine::param_scope_group(param))
}

/// Settings that need the mixer itself, or that must never come from a desk
/// at home. Routing depends on what is plugged in, phantom power can damage
/// what is plugged in, and a stereo link changes a second strip.
fn needs_mixer(drv: &dyn DynDriver, def: &ParamDef) -> bool {
    matches!(def.id, "phantom" | "link" | "solo" | "source")
        || def.id.starts_with('_')
        || recall_group(drv, def.id) == "source"
        || (def.kind == ParamKind::Text && def.id != "name")
}

/// The same settings as one list that stays. Each model has one, however often
/// a desk is made for it.
fn shared_ids(ids: Vec<&'static str>) -> &'static [&'static str] {
    static LISTS: Mutex<Vec<&'static [&'static str]>> = Mutex::new(Vec::new());
    let mut lists = LISTS.lock().unwrap();
    if let Some(list) = lists.iter().copied().find(|list| *list == ids.as_slice()) {
        return list;
    }
    let list: &'static [&'static str] = Vec::leak(ids);
    lists.push(list);
    list
}

impl OfflineDesk {
    pub async fn new(
        model: OfflineModel,
        plan: Arc<dyn DynDriver>,
        work: OfflineWork,
    ) -> anyhow::Result<Self> {
        let registry = param_registry(plan.as_ref());
        let families = plan.topology();
        let mut deciding = HashSet::new();
        for when in plan.param_presentations().iter().filter_map(|row| row.when) {
            when.collect_ids(&mut deciding);
        }
        let mut ids = Vec::new();
        for &id in plan.capabilities() {
            let Some(def) = registry.find(id) else {
                continue;
            };
            // A setting whose text form needs the mixer has no use alone.
            let bound = plan.param_dependents(id).iter().any(|other| {
                registry
                    .find(other)
                    .is_some_and(|def| def.kind == ParamKind::Text && def.id != "name")
            });
            if needs_mixer(plan.as_ref(), def) || bound {
                continue;
            }
            if plan.param_read_only(id) && !deciding.contains(id) {
                let strip = strips_of(plan.as_ref(), &families, def).next();
                let Some(strip) = strip else { continue };
                if plan.get_param(strip, id).await.is_err() {
                    continue;
                }
            }
            ids.push(id);
        }
        anyhow::ensure!(!ids.is_empty(), "This mixer cannot be prepared offline");
        let effects = plan.fx_type_caps();
        Ok(Self {
            model,
            registry,
            families,
            capabilities: shared_ids(ids),
            presentations: plan.param_presentations(),
            effects,
            plan,
            work: Mutex::new(work),
            revision: tokio::sync::watch::channel(0).0,
        })
    }

    pub fn work(&self) -> OfflineWork {
        self.work.lock().unwrap().clone()
    }

    pub fn edits(&self) -> tokio::sync::watch::Receiver<u64> {
        self.revision.subscribe()
    }

    fn def(&self, strip: StripId, param: &str) -> anyhow::Result<(&ParamDef, &StripFamily)> {
        let param = &*self.plan.canonical_send_field(param);
        let family = self
            .families
            .iter()
            .find(|family| family.contains(usize::from(strip.0)))
            .ok_or_else(|| anyhow::anyhow!("This mixer does not have this strip"))?;
        let def = self
            .registry
            .find(param)
            .filter(|def| self.capabilities.contains(&def.id))
            .ok_or_else(|| anyhow::anyhow!("{param} is not available offline"))?;
        let listed = self
            .plan
            .param_applicable_strips(def.id)
            .is_none_or(|strips| strips.contains(&strip.0));
        anyhow::ensure!(
            listed && self.plan.param_applies_at(def, family, strip),
            "This strip has no {param}"
        );
        Ok((def, family))
    }

    /// The range of a setting on this kind of strip.
    fn range(&self, def: &ParamDef, family: &StripFamily) -> (f32, f32) {
        self.plan
            .param_kind_ranges()
            .iter()
            .find(|range| range.id == def.id && range.kind == family.kind)
            .map_or((def.min, def.max), |range| (range.min, range.max))
    }

    fn start(&self, def: &ParamDef, family: &StripFamily) -> ParamValue {
        let value = match self.plan.param_numeric_default(def.id) {
            Some(value) => ParamValue::Float(value),
            None => def.default.as_param_value(),
        };
        match value {
            ParamValue::Float(value) => {
                let (min, max) = self.range(def, family);
                ParamValue::Float(value.clamp(min, max.max(min)))
            }
            other => other,
        }
    }

    /// Whether a strip can have this value, as far as this model tells.
    fn check(&self, strip: StripId, param: &str, value: &ParamValue) -> anyhow::Result<&ParamDef> {
        let (def, family) = self.def(strip, param)?;
        anyhow::ensure!(
            !self.plan.param_read_only(def.id),
            "{param} cannot be changed"
        );
        self.registry.validate(def.id, value)?;
        if let ParamValue::Float(number) = value {
            let (min, max) = self.range(def, family);
            anyhow::ensure!(
                (min..=max).contains(number),
                "{param} {number} out of range {min}..={max}"
            );
        }
        if let (ParamValue::Text(text), Some(rules)) = (value, self.plan.param_text_rules(def.id))
        {
            anyhow::ensure!(
                rules.max_utf8_bytes.is_none_or(|max| text.len() <= max),
                "This name is too long for the {}",
                self.model.label
            );
        }
        Ok(def)
    }

    /// The work without what a file can say but this model cannot have.
    /// Returns the places of what is left out.
    pub fn sound(&self, mut work: OfflineWork) -> (OfflineWork, Vec<OfflineKey>, Vec<u8>) {
        let mut keys = std::collections::BTreeSet::new();
        let mut slots = std::collections::BTreeSet::new();
        for values in [&mut work.taken, &mut work.edited] {
            values.params.retain(|(strip, id), value| {
                let strip = StripId(*strip);
                // A mixer can answer with a rounded end of the range.
                if let (ParamValue::Float(number), Ok((def, family))) =
                    (&mut *value, self.def(strip, id)) {
                    let (min, max) = self.range(def, family);
                    let end = number.clamp(min, max.max(min));
                    if (*number - end).abs() <= (max - min).abs() * 1e-3 {
                        *number = end;
                    }
                }
                // What only decides about others is known, but never sent.
                let kept = self.plan.param_read_only(id) && self.def(strip, id).is_ok()
                    || self.check(strip, id, value).is_ok();
                if !kept {
                    keys.insert((strip.0, id.clone()));
                }
                kept
            });
            values.effects.retain(|slot, effect| {
                let caps = self.effect_named(*slot, &effect.fx_type);
                let kept = caps.is_some_and(|caps| {
                    effect.params.iter().all(|(id, value)| {
                        (0. ..=1.).contains(value) && caps.params.iter().any(|param| param.id == *id)
                    })
                });
                if !kept {
                    slots.insert(*slot);
                }
                kept
            });
        }
        (work, keys.into_iter().collect(), slots.into_iter().collect())
    }

    /// What to call a strip and a setting of this model.
    pub fn strip_label(&self, strip: u16) -> Option<String> {
        let at = usize::from(strip);
        let family = self.families.iter().find(|family| family.contains(at))?;
        Some(match family.count {
            1 => family.name_prefix.to_string(),
            _ => format!("{} {}", family.name_prefix, at - family.first + 1),
        })
    }

    pub fn param_label(&self, param: &str) -> Option<String> {
        let own = self.plan.param_label_overrides();
        let own = own.into_iter().find(|(id, _)| *id == param);
        own.map(|(_, label)| label)
            .or_else(|| Some(self.registry.find(param)?.label.to_string()))
    }

    fn write(&self, strip: StripId, param: &str, value: ParamValue) -> anyhow::Result<()> {
        let def = self.check(strip, param, &value)?;
        let mut work = self.work.lock().unwrap();
        // The same switch under a second name moves with it.
        for &other in self.plan.param_dependents(def.id) {
            let same = self.plan.param_dependents(other).contains(&def.id)
                && self
                    .def(strip, other)
                    .is_ok_and(|(second, _)| second.kind == def.kind);
            if same {
                work.edited
                    .params
                    .insert((strip.0, other.to_string()), value.clone());
            }
        }
        work.edited
            .params
            .insert((strip.0, def.id.to_string()), value);
        drop(work);
        self.revision.send_modify(|revision| *revision += 1);
        Ok(())
    }

    /// Forget every change since the start or since the values were taken.
    pub fn replace(&self, work: OfflineWork) {
        *self.work.lock().unwrap() = work;
    }

    /// The driver that describes this model.
    pub fn plan(&self) -> &Arc<dyn DynDriver> {
        &self.plan
    }

    /// Every setting this desk has on every strip.
    pub fn settings(&self) -> Vec<(StripId, &'static str)> {
        let defs = self
            .capabilities
            .iter()
            .filter_map(|id| self.registry.find(id));
        defs.flat_map(|def| {
            strips_of(self.plan.as_ref(), &self.families, def).map(|strip| (strip, def.id))
        })
        .collect()
    }

    fn number(&self, strip: StripId, param: &str) -> anyhow::Result<f32> {
        match self.read(strip, param)? {
            ParamValue::Float(value) => Ok(value),
            _ => anyhow::bail!("{param} is not a number"),
        }
    }

    fn switch(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        match self.read(strip, param)? {
            ParamValue::Bool(value) => Ok(value),
            _ => anyhow::bail!("{param} is not a switch"),
        }
    }

    fn read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let (def, family) = self.def(strip, param)?;
        let work = self.work.lock().unwrap();
        let key = (strip.0, def.id.to_string());
        Ok(work
            .edited
            .params
            .get(&key)
            .or_else(|| work.taken.params.get(&key))
            .cloned()
            .unwrap_or_else(|| self.start(def, family)))
    }

    /// The strip of a master, such as the first bus.
    fn master(&self, kind: StripKind, index: u8) -> anyhow::Result<StripId> {
        self.families
            .iter()
            .find(|family| family.kind == kind && usize::from(index) < family.count)
            .map(|family| StripId((family.first + usize::from(index)) as u16))
            .ok_or_else(|| anyhow::anyhow!("This mixer does not have this strip"))
    }

    fn slot_effects(&self, slot: u8) -> impl Iterator<Item = &crate::protocol::FxTypeCaps> {
        self.effects
            .iter()
            .filter(move |effect| effect.slots.is_empty() || effect.slots.contains(&slot))
    }

    /// What a slot holds, with every value of its effect.
    pub fn effect(&self, slot: u8) -> anyhow::Result<OfflineEffect> {
        let mut held = self.known_effect(slot)?;
        let caps = self.slot_effects(slot).find(|caps| caps.id == held.fx_type);
        for param in caps.into_iter().flat_map(|caps| &caps.params) {
            held.params.entry(param.id.clone()).or_insert(param.default);
        }
        Ok(held)
    }

    /// The same without the values that nobody took or set.
    pub fn known_effect(&self, slot: u8) -> anyhow::Result<OfflineEffect> {
        anyhow::ensure!(
            (1..=self.plan.fx_slot_count()).contains(&usize::from(slot)),
            "This mixer does not have effect {slot}"
        );
        let work = self.work.lock().unwrap();
        let taken = work.taken.effects.get(&slot);
        let edited = work.edited.effects.get(&slot);
        let wanted = edited.or(taken).map(|effect| effect.fx_type.as_str());
        let caps = self
            .slot_effects(slot)
            .find(|effect| Some(effect.id.as_str()) == wanted)
            .or_else(|| self.slot_effects(slot).next())
            .ok_or_else(|| anyhow::anyhow!("The effects of this mixer are not known"))?;
        let mut held = OfflineEffect {
            fx_type: caps.id.clone(),
            params: BTreeMap::new(),
        };
        for effect in [taken, edited].into_iter().flatten() {
            if effect.fx_type == caps.id {
                let values = effect.params.iter();
                held.params
                    .extend(values.map(|(id, value)| (id.clone(), *value)));
            }
        }
        Ok(held)
    }

    /// Change an effect, or one value of it.
    fn put_effect(&self, slot: u8, fx_type: &str, value: Option<(&str, f32)>) {
        let mut work = self.work.lock().unwrap();
        let effect = work.edited.effects.entry(slot).or_default();
        if effect.fx_type != fx_type || value.is_none() {
            *effect = OfflineEffect {
                fx_type: fx_type.to_string(),
                params: BTreeMap::new(),
            };
        }
        if let Some((id, value)) = value {
            effect.params.insert(id.to_string(), value);
        }
        drop(work);
        self.revision.send_modify(|revision| *revision += 1);
    }

    /// The effect a slot can hold under this name.
    pub fn effect_named(&self, slot: u8, fx_type: &str) -> Option<&crate::protocol::FxTypeCaps> {
        let index = self.plan.fx_type_index_for_slot(slot, fx_type)?;
        self.slot_effects(slot)
            .find(|caps| self.plan.fx_type_index_for_slot(slot, &caps.id) == Some(index))
    }
}

/// The settings of a driver with its own rows, ranges and strips.
pub fn param_registry(driver: &dyn DynDriver) -> ParamRegistry {
    let mut registry = ParamRegistry::canonical();
    registry.register(driver.param_defs());
    for (id, lo, hi) in driver.param_range_overrides() {
        registry.override_range(id, *lo, *hi);
    }
    for (id, scopes) in driver.scope_restrictions() {
        registry.restrict_scopes(id, scopes);
    }
    registry
}

fn strips_of<'a>(
    drv: &'a dyn DynDriver,
    families: &'a [StripFamily],
    def: &'a ParamDef,
) -> impl Iterator<Item = StripId> + 'a {
    let listed = drv.param_applicable_strips(def.id);
    families.iter().flat_map(move |family| {
        let listed = listed.clone();
        (family.first..family.first + family.count)
            .map(|strip| StripId(strip as u16))
            .filter(move |strip| {
                listed
                    .as_ref()
                    .is_none_or(|strips| strips.contains(&strip.0))
                    && drv.param_applies_at(def, family, *strip)
            })
    })
}

impl MixerDriver for OfflineDesk {
    fn name(&self) -> &'static str {
        self.plan.name()
    }
    fn channel_count(&self) -> usize {
        self.plan.channel_count()
    }
    fn strip_count(&self) -> usize {
        self.plan.strip_count()
    }
    fn topology(&self) -> Vec<StripFamily> {
        self.families.clone()
    }
    fn connected_inputs(&self) -> Option<usize> {
        self.plan.connected_inputs()
    }
    /// Nothing plays here, so there is nothing to show on a meter.
    fn metered_strips(&self, _family: &StripFamily) -> usize {
        0
    }
    fn meter_taps(&self) -> &'static [&'static str] {
        &[]
    }
    fn poll_meters(&self) -> MeterFrame {
        MeterFrame { levels: Vec::new() }
    }
    fn capabilities(&self) -> &'static [&'static str] {
        self.capabilities
    }
    fn param_defs(&self) -> &'static [ParamDef] {
        self.plan.param_defs()
    }
    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        self.plan.param_range_overrides()
    }
    fn param_kind_ranges(&self) -> &'static [openfader_core::params::ParamKindRange] {
        self.plan.param_kind_ranges()
    }
    fn param_presentations(&self) -> &'static [ParamPresentation] {
        self.presentations
    }
    fn param_label_overrides(&self) -> Vec<(&'static str, String)> {
        self.plan.param_label_overrides()
    }
    fn param_swatches(&self, param: &str) -> &'static [openfader_core::params::ParamSwatch] {
        self.plan.param_swatches(param)
    }
    fn param_symbols(&self, param: &str) -> &'static [openfader_core::params::ParamSymbol] {
        self.plan.param_symbols(param)
    }
    fn param_text_rules(&self, param: &str) -> Option<openfader_core::params::ParamTextRules> {
        self.plan.param_text_rules(param)
    }
    fn param_numeric_display(&self, param: &str) -> Option<(f32, f32, &'static str)> {
        self.plan.param_numeric_display(param)
    }
    fn bus_count(&self) -> u8 {
        self.plan.bus_count()
    }
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        self.plan.fader_law()
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        self.plan.send_level_position(db)
    }
    async fn connect(&self, _addr: &str) -> anyhow::Result<()> {
        Ok(())
    }
    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        Ok(MixerInfo {
            name: self.model.label.clone(),
            model: self.model.id.clone(),
            firmware: String::new(),
            addr: String::new(),
        })
    }
    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        self.write(strip, param, value)
    }
    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if self.plan.param_read_only(param) {
            self.def(strip, param)?;
            if let Ok(value) = self.plan.get_param(strip, param).await {
                return Ok(value);
            }
        }
        self.read(strip, param)
    }
    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.write(strip, "fader", ParamValue::Float(value))
    }
    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        self.number(strip, "fader")
    }
    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.write(strip, "mute", ParamValue::Bool(muted))
    }
    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        self.switch(strip, "mute")
    }
    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()> {
        self.write(strip, "name", ParamValue::Text(name.to_string()))
    }
    async fn get_name(&self, strip: StripId) -> anyhow::Result<String> {
        match self.read(strip, "name")? {
            ParamValue::Text(name) => Ok(name),
            _ => anyhow::bail!("This strip has no name"),
        }
    }
    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()> {
        MixerDriver::set_fader(self, self.master(StripKind::Bus, bus)?, value).await
    }
    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        self.number(self.master(StripKind::Bus, bus)?, "fader")
    }
    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()> {
        MixerDriver::set_mute(self, self.master(StripKind::Bus, bus)?, muted).await
    }
    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        self.switch(self.master(StripKind::Bus, bus)?, "mute")
    }
    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        MixerDriver::set_fader(self, self.master(StripKind::Main, 0)?, value).await
    }
    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        self.number(self.master(StripKind::Main, 0)?, "fader")
    }
    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        MixerDriver::set_mute(self, self.master(StripKind::Main, 0)?, muted).await
    }
    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        self.switch(self.master(StripKind::Main, 0)?, "mute")
    }
    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        self.effect(slot)?
            .params
            .get(&format!("par{:02}", param + 1))
            .copied()
            .ok_or_else(|| anyhow::anyhow!("This effect has no value {}", param + 1))
    }
}

impl_dyn_driver!(OfflineDesk {
    // ---- Identity and connection ----
    fn model_name(&self, model: &str) -> String { self.plan.model_name(model) }
    fn display_name(&self, _model: &str) -> String { self.model.label.clone() }

    // ---- Polling and readback proof ----
    fn needs_hydration(&self) -> bool { true }
    fn load_inflight(&self) -> usize { 16 }

    // ---- Strips and parameter catalogue ----
    fn param_read_only(&self, param: &str) -> bool { self.plan.param_read_only(param) }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] { self.plan.extra_param_families(id) }
    fn extra_param_strips(&self, id: &str) -> Vec<StripId> { self.plan.extra_param_strips(id) }
    fn input_params(&self) -> &'static [&'static str] { self.plan.input_params() }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> { self.plan.param_applicable_strips(param) }
    fn param_applies(&self, def: &ParamDef, family: &StripFamily) -> bool { self.plan.param_applies(def, family) }
    fn param_applies_at(&self, def: &ParamDef, family: &StripFamily, strip: StripId) -> bool {
        self.plan.param_applies_at(def, family, strip)
    }
    fn swatch_inverted(&self, param: &str, value: f32) -> bool { self.plan.swatch_inverted(param, value) }
    fn param_numeric_default(&self, param: &str) -> Option<f32> { self.plan.param_numeric_default(param) }
    fn param_step(&self, param: &str) -> Option<f32> { self.plan.param_step(param) }
    fn param_steps_while(&self, param: &str) -> Vec<openfader_core::params::ParamSteps> { self.plan.param_steps_while(param) }
    fn param_grid(&self, param: &str) -> Option<(u16, bool)> { self.plan.param_grid(param) }
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> { self.plan.fader_grid() }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> { self.plan.param_detents(param) }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { self.plan.scope_restrictions() }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] { self.plan.param_dependents(param) }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> { self.plan.param_recall_group(param) }

    // ---- Sends and mixes ----
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        self.plan.canonical_send_field(field)
    }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> { self.plan.send_destination(slot) }

    // ---- FX ----
    fn fx_flavor(&self) -> FxFlavor { self.plan.fx_flavor() }
    fn fx_slot_count(&self) -> usize { self.plan.fx_slot_count() }
    fn fx_return_strips(&self, slot: u8) -> Vec<String> { self.plan.fx_return_strips(slot) }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        // The key that takes an effect out needs the strips it is used on.
        self.effects.iter().cloned().map(|mut effect| {
            effect.switches.clear();
            effect.tap_target = None;
            effect
        }).collect()
    }
    fn fx_type_name(&self, index: u8) -> Option<&'static str> { self.plan.fx_type_name(index) }
    fn fx_type_param_count(&self, index: u8) -> Option<usize> { self.plan.fx_type_param_count(index) }
    fn fx_type_index_of(&self, name: &str) -> Option<u8> { self.plan.fx_type_index_of(name) }
    fn fx_type_index_for_slot(&self, slot: u8, name: &str) -> Option<u8> { self.plan.fx_type_index_for_slot(slot, name) }
    fn fx_type_name_for_slot(&self, slot: u8, index: u8) -> Option<&'static str> { self.plan.fx_type_name_for_slot(slot, index) }
    fn fx_type_param_count_for_slot(&self, slot: u8, index: u8) -> Option<usize> { self.plan.fx_type_param_count_for_slot(slot, index) }
    async fn fx_type_index(&self, slot: u8) -> Option<u8> {
        self.plan.fx_type_index_for_slot(slot, &self.effect(slot).ok()?.fx_type)
    }
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let caps = self
            .effect_named(slot, fx_type)
            .ok_or_else(|| anyhow::anyhow!("Effect {slot} cannot hold {fx_type}"))?;
        self.put_effect(slot, &caps.id, None);
        Ok(())
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        anyhow::ensure!((0.0..=1.0).contains(&value), "Effect value out of range");
        let effect = self.effect(slot)?;
        anyhow::ensure!(effect.params.contains_key(id), "This effect has no {id}");
        self.put_effect(slot, &effect.fx_type, Some((id, value)));
        Ok(())
    }
});
