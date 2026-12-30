//! Allen & Heath Qu capability projection into the shared engine contracts.
use super::*;
use openfader_proto_qu::input::SOURCES;

const SOURCE: &str = "Source";

impl_dyn_driver!(openfader_proto_qu::QuDriver {
    // ---- Identity and connection ----
    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        Self::identify(self, ip, budget).await
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        Self::discover(self, budget).await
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
        id.starts_with("qu-") || openfader_proto_qu::models::facts(model).is_some()
    }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_qu::models::facts(model)
            .map_or_else(|| model.to_string(), |facts| facts.label.to_string())
    }
    fn display_name(&self, model: &str) -> String {
        openfader_proto_qu::models::display_name(model)
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_qu::models::ALL.iter();
        models.map(|facts| offline_model(DynDriver::display_name(self, facts.name), facts.name)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let name = openfader_proto_qu::models::facts(model)?.name;
        let model = offline_model(DynDriver::display_name(self, name), name);
        Some((model, Arc::new(Self::planned(name)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_qu::PORT)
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
    fn main_mute_available(&self) -> bool { true }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        openfader_proto_qu::params::scope_restrictions(self.model_facts())
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_qu::params::extra_param_families(id, self.model_facts())
    }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        Some(self.applicable_strips(param))
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> {
        openfader_proto_qu::input::numeric_default(param)
    }
    fn catalogue_revision(&self) -> u64 { self.patch_revision() }
    fn param_read_only(&self, param: &str) -> bool { param == "source" }
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        Some(openfader_core::FaderGrid {
            intervals: 127,
            rounding: openfader_core::FaderRounding::Nearest,
        })
    }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> {
        if param == "comp_ratio" {
            openfader_proto_qu::law::ratio_detents()
        } else {
            Vec::new()
        }
    }

    fn strip_place(&self, family: &StripFamily, offset: usize) -> Option<String> {
        openfader_proto_qu::strips::place(family.key, offset, self.model_facts())
    }

    // ---- Input routing ----
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        vec![RoutingGroup { key: SOURCE, label: SOURCE, count: SOURCES.len() }]
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        vec![RoutingTarget { key: "", label: "Input", clearable: false }]
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let mut planes = routing::input_planes(self);
        for group in planes.iter_mut().flat_map(|plane| &mut plane.destinations).flat_map(|to| &mut to.source_groups) {
            group.options = SOURCES.map(String::from).to_vec();
        }
        planes
    }
    async fn routing_source(&self, strip: StripId, _target: &str) -> anyhow::Result<String> {
        Ok(format!("{SOURCE} {}", self.input_source(strip)?))
    }
    fn patch_set(&self, strip: StripId, _group: &str, index: u8) -> anyhow::Result<String> {
        self.set_input_source(strip, usize::from(index))?;
        Ok(format!("{SOURCE} {index}"))
    }
    fn routing_param_ids(&self) -> &'static [&'static str] { &["source"] }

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

    // ---- Scenes ----
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param == "qu:pad" { return Some("input"); }
        if param == "lr_assign" { return Some("sends_main"); }
        if param.starts_with("send12_") || param.starts_with("send13_") { return Some("sends_matrix"); }
        if ["send14_", "send15_", "send16_", "send17_"].iter().any(|head| param.starts_with(head)) {
            return Some("sends_bus");
        }
        send_destinations::legacy_recall_group(param, 7, 4)
    }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "gain" | "phantom" | "qu:pad") {
            &["source"]
        } else {
            &[]
        }
    }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] {
        if param == "source" {
            &["gain", "phantom", "qu:pad"]
        } else {
            &[]
        }
    }
    fn input_params(&self) -> &'static [&'static str] { &["gain", "phantom", "qu:pad"] }
    fn guarded_preamp_writes(&self) -> bool { true }
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::source_scene_fit::fit(self, scene, scope, topo).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        check(&[strip])?;
        self.set_param_guarded(strip, param, value, expected).await
    }

    // ---- Groups ----
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let groups = 0..self.model_facts().mute_groups;
        groups.flat_map(|n| [(n, "_mute_group"), (n, "_mute_group_name")]).collect()
    }
    fn group_assign_caps(&self) -> (bool, bool) { (true, self.model_facts().groups > 0) }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy {
            mute_groups: true,
            dcas: true,
            refresh_members: &[],
        }
    }
    fn mute_group_snapshot_supported(&self) -> bool { true }
    fn mute_group_snapshot_applies(&self, kind: StripKind) -> bool {
        openfader_proto_qu::groups::snapshot_applies(kind)
    }
    async fn snapshot_mute_group_mask(&self, strip: StripId) -> anyhow::Result<u32> {
        openfader_proto_qu::QuDriver::snapshot_mute_group_mask(self, strip)
    }
    async fn restore_mute_group_mask(&self, strip: StripId, mask: u32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_qu::QuDriver::restore_mute_group_mask(self, strip, mask, check)
    }
    async fn restore_mute_group_master(&self, group: u8, muted: bool, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_qu::QuDriver::restore_mute_group_master(self, group, muted, check)
    }

    // ---- Solo ----
    fn essentials_extra_ids(&self, _kind: StripKind) -> &'static [&'static str] { &["solo"] }
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> { self.solos() }
    fn live_solo_bank(&self) -> bool { true }
    async fn clear_solo(&self) -> anyhow::Result<()> { self.clear_solos() }

    // ---- FX ----
    fn fx_flavor(&self) -> FxFlavor {
        if openfader_proto_qu::QuDriver::fx_available(self) { FxFlavor::Numbered } else { FxFlavor::None }
    }
    fn fx_slot_count(&self) -> usize {
        openfader_proto_qu::QuDriver::fx_slot_count(self)
    }
    fn fx_fixed_types(&self) -> bool {
        !openfader_proto_qu::QuDriver::fx_available(self)
    }
    fn fx_return_strips(&self, slot: u8) -> Vec<String> {
        if openfader_proto_qu::QuDriver::fx_available(self) {
            vec![openfader_core::strip_key("fxret", u16::from(slot))]
        } else {
            Vec::new()
        }
    }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        if !openfader_proto_qu::QuDriver::fx_available(self) {
            return Vec::new();
        }
        openfader_proto_qu::effects::caps()
            .into_iter()
            .map(|effect| {
                let params = effect
                    .params
                    .into_iter()
                    .map(|param| {
                        let count = param.choices.len();
                        let choices = param
                            .choices
                            .into_iter()
                            .enumerate()
                            .map(|(index, label)| crate::protocol::FxChoiceCaps {
                                value: if count > 1 { index as f32 / (count - 1) as f32 } else { 0.0 },
                                label,
                            })
                            .collect();
                        crate::protocol::FxParamCaps {
                            bank: None,
                            position: None,
                            choices,
                            id: param.id,
                            label: param.label.to_string(),
                            native_label: None,
                            unit: param.unit,
                            min: param.min,
                            max: param.max,
                            default: param.default,
                            scale: param.scale.to_string(),
                            whole: param.whole,
                        }
                    })
                    .collect();
                crate::protocol::FxTypeCaps {
                    number: Some(effect.number),
                    slots: Vec::new(),
                    id: effect.id,
                    label: effect.label,
                    params,
                    tap_target: None,
                    switches: Vec::new(),
                }
            })
            .collect()
    }
    fn fx_type_name(&self, index: u8) -> Option<&'static str> {
        Some(openfader_proto_qu::effects::name(index))
    }
    fn fx_type_index_of(&self, name: &str) -> Option<u8> {
        openfader_proto_qu::effects::index(name)
    }
    fn fx_type_name_for_slot(&self, _slot: u8, index: u8) -> Option<&'static str> {
        Some(openfader_proto_qu::effects::name(index))
    }
    fn fx_type_index_for_slot(&self, _slot: u8, name: &str) -> Option<u8> {
        openfader_proto_qu::effects::index(name)
    }
    fn fx_type_param_count(&self, index: u8) -> Option<usize> {
        Some(openfader_proto_qu::effects::param_count(index))
    }
    fn fx_type_param_count_for_slot(&self, slot: u8, index: u8) -> Option<usize> {
        Some(openfader_proto_qu::effects::param_count_for_slot(slot, index))
    }
    async fn fx_type_index(&self, slot: u8) -> Option<u8> {
        openfader_proto_qu::QuDriver::fx_type_at(self, slot)
    }
    async fn get_fx_param_with_type(&self, slot: u8, param: u8, effect: Option<u8>) -> anyhow::Result<f32> {
        openfader_proto_qu::QuDriver::fx_read_param(self, slot, param, effect)
    }
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        openfader_proto_qu::QuDriver::fx_set_type(self, slot, fx_type).await
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        openfader_proto_qu::QuDriver::fx_write_param(self, slot, id, value).await
    }

    // ---- Meters ----
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        let taps = self.meter_taps()?.into_iter();
        Some(taps.map(|tap| TapLevels {
            input: tap.before,
            post: tap.after,
            gr_gate_db: tap.gate_reduction_db,
            gr_comp_db: tap.comp_reduction_db,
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
});
