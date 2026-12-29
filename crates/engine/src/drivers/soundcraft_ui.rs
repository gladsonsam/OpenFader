//! Soundcraft Ui capability projection into the shared engine contracts.
use super::*;
use openfader_proto_soundcraft_ui::effects;
use openfader_proto_soundcraft_ui::models::ModelFacts;

impl_dyn_driver!(openfader_proto_soundcraft_ui::SoundcraftUiDriver {
    // ---- Identity and connection ----
    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        Self::identify(ip, budget).await
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        Self::discover(budget).await
    }
    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String {
        Self::discovered_name(device)
    }
    async fn control_health(&self) -> anyhow::Result<()> {
        self.check_control_health().await
    }
    fn session_identity(&self) -> Option<openfader_core::MixerIdentity> { Self::session_identity(self) }
    async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> { Self::read_identity(self).await }
    fn can_be_checked(&self) -> bool { true }
    async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<openfader_transport::read_only::Traffic>> {
        Self::connect_read_only(self, addr).await
    }
    fn hold_writes(&self, hold: bool) { Self::hold_writes(self, hold); }
    fn connection_ended(&self) -> bool { Self::connection_ended(self) }
    fn silent_for(&self) -> std::time::Duration { Self::silent_for(self) }
    fn is_hardware(&self) -> bool { true }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        id.starts_with("soundcraft-ui-") || openfader_proto_soundcraft_ui::models::facts(model).is_some()
    }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_soundcraft_ui::models::facts(model)
            .map_or_else(|| model.to_string(), |facts| facts.label.to_string())
    }
    fn display_name(&self, model: &str) -> String {
        openfader_proto_soundcraft_ui::models::display_name(model)
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_soundcraft_ui::models::ALL.iter();
        models.map(|facts| offline_model(DynDriver::display_name(self, facts.name), facts.name)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let name = openfader_proto_soundcraft_ui::models::facts(model)?.name;
        let model = offline_model(DynDriver::display_name(self, name), name);
        Some((model, Arc::new(Self::planned(name)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_soundcraft_ui::PORT)
    }

    // ---- Polling and readback proof ----
    fn readback_confirms_writes(&self) -> bool { false }
    async fn written_value(&self, strip: StripId, param: &str) -> Option<ParamValue> {
        DynDriver::get_param(self, strip, param).await.ok()
    }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn needs_hydration(&self) -> bool { true }
    fn load_inflight(&self) -> usize { 64 }

    // ---- Strips and parameter catalogue ----
    fn main_mute_available(&self) -> bool { false }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        openfader_proto_soundcraft_ui::params::scope_restrictions(self.model_facts())
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_soundcraft_ui::params::extra_param_families(id, self.model_facts())
    }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        Some(self.applicable_strips(param))
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> {
        if param == "automix_weight" { return Some(0.0); }
        openfader_proto_soundcraft_ui::defaults::numeric_default(param, self.model_facts())
    }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> {
        if param == "gain" { self.gain_detents() } else { Vec::new() }
    }
    fn automix_gain_param(&self) -> Option<&'static str> { self.model_facts().automix.then_some("soundcraft-ui:automix_gain") }
    fn catalogue_revision(&self) -> u64 { self.patch_revision() }
    fn param_read_only(&self, param: &str) -> bool { matches!(param, "source" | "soundcraft-ui:automix_gain") }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        // The preamp that a strip reaches follows from its source.
        if matches!(param, "gain" | "phantom" | "soundcraft-ui:hiz") && self.model_facts().patched { &["source"] } else { &[] }
    }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] {
        if param == "source" { &["gain", "phantom", "soundcraft-ui:hiz"] } else { &[] }
    }
    fn input_params(&self) -> &'static [&'static str] { &["gain", "phantom", "soundcraft-ui:hiz"] }
    fn param_excludes(&self, param: &str) -> bool { matches!(param, "phantom" | "soundcraft-ui:hiz") }
    fn guarded_preamp_writes(&self) -> bool { true }
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::source_scene_fit::fit(self, scene, scope, topo).await
    }
    fn guarded_link_writes(&self) -> bool { true }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        if param == "link" {
            let ParamValue::Bool(linked) = value else { anyhow::bail!("soundcraft-ui: link requires a boolean") };
            return self.write_link(strip, linked, check);
        }
        check(&self.affected(strip, param))?;
        self.set_param_guarded(strip, param, value, expected).await
    }

    // ---- Sends ----
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        self.destination(slot).map(|to| SendDestination {
            key: to.key,
            master_key: to.master_key,
            label: to.label,
            stereo: to.stereo,
            allow_self: false,
        })
    }

    // ---- Groups ----
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let groups = 0..u16::from(self.model_facts().mute_groups);
        groups.flat_map(|n| [(n, "_mute_group"), (n, "_mute_group_name")]).collect()
    }
    fn group_assign_caps(&self) -> (bool, bool) { (true, true) }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy {
            mute_groups: true,
            dcas: self.model_facts().vca > 0,
            refresh_members: &[],
        }
    }
    fn mute_group_snapshot_supported(&self) -> bool { true }
    fn mute_group_snapshot_applies(&self, kind: StripKind) -> bool {
        openfader_proto_soundcraft_ui::groups::snapshot_applies(kind)
    }
    async fn snapshot_mute_group_mask(&self, strip: StripId) -> anyhow::Result<u32> {
        openfader_proto_soundcraft_ui::SoundcraftUiDriver::snapshot_mute_group_mask(self, strip)
    }
    async fn restore_mute_group_mask(&self, strip: StripId, mask: u32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_soundcraft_ui::SoundcraftUiDriver::restore_mute_group_mask(self, strip, mask, check)
    }
    async fn restore_mute_group_master(&self, group: u8, muted: bool, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_soundcraft_ui::SoundcraftUiDriver::restore_mute_group_master(self, group, muted, check)
    }

    // ---- Solo and meters ----
    fn essentials_extra_ids(&self, _kind: StripKind) -> &'static [&'static str] { &["solo"] }
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> { self.solos() }
    fn live_solo_bank(&self) -> bool { true }
    async fn clear_solo(&self) -> anyhow::Result<()> { self.clear_solos() }
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        let taps = self.meter_taps()?.into_iter();
        Some(taps.map(|tap| TapLevels {
            input: tap.before,
            post: tap.after,
            gr_gate_db: None,
            gr_comp_db: tap.reduction_db,
        }).collect())
    }
    fn fx_return_meters(&self) -> std::collections::BTreeMap<u8, FxReturnMeter> {
        let meter = |slot| FxReturnMeter {
            key: openfader_core::strip_key("fxret", u16::from(slot)),
            label: format!("FX Return {slot}"),
            level: None,
        };
        let levels = self.effect_levels().into_iter();
        levels.map(|(slot, level)| (slot, FxReturnMeter { level, ..meter(slot) })).collect()
    }

    // ---- Effects ----
    fn fx_flavor(&self) -> FxFlavor { FxFlavor::Numbered }
    fn fx_slot_count(&self) -> usize { usize::from(self.model_facts().fx) }
    fn fx_return_strips(&self, slot: u8) -> Vec<String> {
        vec![openfader_core::strip_key("fxret", u16::from(slot))]
    }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        effects::EFFECTS.iter().map(|effect| effect_caps(effect, self.model_facts())).collect()
    }
    fn fx_type_name(&self, index: u8) -> Option<&'static str> {
        effects::effect(index, None, self.model_facts()).map(|effect| effect.label)
    }
    fn fx_type_name_for_slot(&self, slot: u8, index: u8) -> Option<&'static str> {
        effects::effect(index, Some(slot), self.model_facts()).map(|effect| effect.label)
    }
    fn fx_type_param_count(&self, index: u8) -> Option<usize> {
        let facts = self.model_facts();
        effects::effect(index, None, facts).map(|effect| effect.settings(facts).count())
    }
    fn fx_type_index_of(&self, name: &str) -> Option<u8> { effects::index_of(name) }
    fn fx_type_index_for_slot(&self, slot: u8, name: &str) -> Option<u8> {
        let index = effects::index_of(name)?;
        effects::effect(index, Some(slot), self.model_facts()).map(|_| index)
    }
    async fn fx_type_index(&self, slot: u8) -> Option<u8> { self.effect_index(slot).ok() }
    async fn fx_set_type(&self, slot: u8, name: &str) -> anyhow::Result<()> {
        self.set_effect(slot, name)
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        self.set_effect_setting_by_id(slot, id, value)
    }
    async fn fx_apply_row(&self, slot: u8, fx_type: &str, _on: bool, _bypass: bool, params: &BTreeMap<String, f32>) -> anyhow::Result<()> {
        self.restore_effect(slot, fx_type, params)
    }

    // ---- Scenes ----
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param == "soundcraft-ui:hiz" { return Some("input"); }
        if param.starts_with("soundcraft-ui:deesser_") || param.starts_with("soundcraft-ui:comp_") { return Some("dyn"); }
        if param.starts_with("soundcraft-ui:lpf_") { return Some("eq"); }
        send_destinations::legacy_recall_group(param, 10, 4)
    }
});

fn effect_caps(effect: &effects::Effect, facts: &ModelFacts) -> crate::protocol::FxTypeCaps {
    let id = |place: Option<usize>| place.map(effects::setting_id);
    let params = effect.settings(facts).enumerate().map(|(place, setting)| {
        let last = setting.choices.len().saturating_sub(1) as f32;
        let choices = setting.choices.iter().enumerate();
        crate::protocol::FxParamCaps {
            bank: None,
            position: None,
            choices: choices
                .map(|(n, label)| crate::protocol::FxChoiceCaps {
                    value: n as f32 / last,
                    label: label.to_string(),
                })
                .collect(),
            id: effects::setting_id(place),
            label: setting.label.to_string(),
            native_label: setting.native.map(str::to_string),
            unit: setting.unit.to_string(),
            min: setting.min,
            max: setting.max,
            default: setting.default,
            scale: setting.scale.to_string(),
            whole: setting.whole,
        }
    });
    crate::protocol::FxTypeCaps {
        number: None,
        slots: effect.slots(facts).to_vec(),
        id: effect.id.to_string(),
        label: effect.label.to_string(),
        params: params.collect(),
        tap_target: id(effect.tap(facts)),
        switches: id(effect.switch(facts)).into_iter().collect(),
    }
}
