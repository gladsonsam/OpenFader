//! WING capability projection into the shared engine contracts.
use super::*;

/// The channels with a source of their own.
const SOURCED: &[&str] = &["ch", "aux"];

fn mix_sends() -> send_mix::Sends {
    use openfader_proto_wing::sends;
    send_mix::Sends {
        parts: sends::mix_parts(),
        level: sends::LEVEL_DB,
        steps: Vec::new(),
        pan: sends::PAN,
        group_tap: sends::GROUP_TAP,
        sourced: SOURCED,
        layout: "wing-monitor-1",
    }
}

#[async_trait::async_trait]
impl input_groups::GroupedInputs for openfader_proto_wing::WingDriver {
    fn sourced(&self) -> &'static [&'static str] { SOURCED }
    fn level_steps(&self) -> Option<u16> { None }
    fn draft_steps(&self) -> Option<u16> { Some(openfader_proto_wing::mapping::FADER_TENTHS) }
    fn level_db(&self, position: f32) -> anyhow::Result<f32> { openfader_proto_wing::mapping::fader_db(position) }
    fn level_position(&self, db: f32) -> anyhow::Result<f32> { openfader_proto_wing::mapping::fader_unit(db) }
    async fn grouped(&self, strip: StripId) -> anyhow::Result<bool> { self.in_any_group(strip).await }
    async fn source_witness(&self, strip: StripId) -> anyhow::Result<String> { self.source_level(strip).await }
    fn block_unchanged(&self, reviewed: &serde_json::Value) -> anyhow::Result<()> { self.processor_unchanged(reviewed) }
    async fn change_block(
        &self,
        strip: StripId,
        write: (&str, ParamValue),
        reviewed: &serde_json::Value,
        check: openfader_core::input_processors::RecallCheck<'_>,
        admit: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        let processor = input_groups::threshold_block(write.0)?;
        self.guarded_input_processor(strip, processor, Some(write), Some(reviewed), check, admit).await
    }
}

impl_dyn_driver!(openfader_proto_wing::WingDriver {
    // ---- Identity and connection ----
    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        Self::identify(ip, budget).await
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        Self::discover(budget).await
    }
    fn mixer_name_changes(&self) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        Some(self.subscribe_mixer_name_changes())
    }
    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String { Self::discovered_name(device) }
    async fn control_health(&self) -> anyhow::Result<()> { self.check_control_health().await }
    fn session_identity(&self) -> Option<openfader_core::MixerIdentity> { Self::session_identity(self) }
    async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> { Self::read_identity(self).await }
    fn can_be_checked(&self) -> bool { true }
    async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<openfader_transport::read_only::Traffic>> {
        Self::connect_read_only(self, addr).await
    }
    fn hold_writes(&self, hold: bool) { Self::hold_writes(self, hold); }
    fn rest_meters(&self, rest: bool) { Self::rest_meters(self, rest); }
    fn connection_ended(&self) -> bool { Self::connection_ended(self) }
    fn silent_for(&self) -> std::time::Duration { Self::silent_for(self) }
    fn is_hardware(&self) -> bool { true }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_wing::models::facts(model).map_or_else(|| model.to_string(), |facts| facts.name.to_string())
    }
    fn display_name(&self, model: &str) -> String { format!("Behringer {}", DynDriver::model_name(self, model)) }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_wing::models::ALL.iter();
        models.map(|(id, facts)| offline_model(format!("Behringer {}", facts.name), id)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let mut models = DynDriver::offline_models(self).into_iter();
        let model = models.find(|known| known.id.eq_ignore_ascii_case(model))?;
        let plan = Self::planned(&model.id)?;
        Some((model, Arc::new(plan)))
    }

    // ---- Polling and readback proof ----
    fn needs_hydration(&self) -> bool { true }
    // A fader moved on the surface is still read over OSC; the native change
    // report only hints which part to read sooner. Keep most of each tick for
    // faders and mutes even while the long parameter queue drains.
    fn poll_inflight(&self) -> usize { 16 }
    fn load_inflight(&self) -> usize { self.load_window() }
    fn param_section(&self, strip: StripId, param: &str) -> Option<String> { Self::param_section(self, strip, param) }
    async fn read_section(&self, section: &str) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> { Self::read_section(self, section).await }
    fn param_loads_later(&self, param: &str) -> bool { openfader_proto_wing::loads_later(param) }
    fn poll_focus_limit(&self, inflight: usize) -> usize { (inflight / 3).max(1) }
    fn poll_visible_take(&self, rest: usize) -> usize { (rest / 6).max(1).min(rest) }
    fn poll_shown_take(&self, rest: usize) -> usize { (rest / 3).max(1).min(rest) }
    // The open channel has to follow the console all the time, and the rest
    // must come around within minutes. Neither adds to the reads per tick.
    fn prio_always_armed(&self) -> bool { true }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn poll_bg_share(&self, _inflight: usize, _tick: u64, remaining: usize) -> usize { remaining.min(1) }
    fn change_parts(&self) -> usize { Self::change_parts(self) }
    fn take_change_hints(&self) -> (u64, Vec<usize>, bool) { Self::take_push_hints(self) }
    async fn changed_settings(&self, part: usize) -> anyhow::Result<Vec<(StripId, Option<&'static str>)>> { Self::changed_settings(self, part).await }
    fn unseen_params(&self) -> &'static [&'static str] { &openfader_proto_wing::KEY_LISTENS }
    fn unsearched_parts(&self) -> usize { self.output_ids().len() }
    async fn read_unsearched(&self, part: usize) -> anyhow::Result<()> {
        let id = self.output_ids().get(part).cloned().ok_or_else(|| anyhow::anyhow!("WING: no such output"))?;
        self.read_output(&id).await.map(drop)
    }
    fn essentials_extra_ids(&self, _kind: StripKind) -> &'static [&'static str] { &["solo"] }
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> { (0..8).flat_map(|n| [(n, "_mute_group"), (n, "_mute_group_name")]).collect() }

    // ---- Strips and parameter catalogue ----
    fn param_read_only(&self, param: &str) -> bool {
        openfader_proto_wing::key_listen_of(param).is_some() || matches!(param, "wing:input_mode" | "wing:source_mode_writable" | "wing:delay_state" | "source" | "wing:eq_bands" | "wing:eq_types" | openfader_proto_wing::mapping::GATE_LOADED | openfader_proto_wing::mapping::COMP_LOADED | "eq2_type" | "eq3_type" | "eq4_type" | "eq5_type" | "eq7_type")
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> { (param == "automix_weight").then_some(0.) }
    fn param_step(&self, param: &str) -> Option<f32> { (param == "automix_weight").then_some(openfader_proto_wing::AUTOMIX_WEIGHT_STEP) }
    fn param_steps_while(&self, param: &str) -> Vec<openfader_core::params::ParamSteps> {
        if param == "gain" { self.gain_steps() } else { Vec::new() }
    }
    fn extra_param_strips(&self, id: &str) -> Vec<StripId> { Self::extra_param_strips(self, id) }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> { Self::applicable_strips(self, param) }
    fn catalogue_revision(&self) -> u64 { Self::catalogue_revision(self) }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { Self::param_scopes() }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "gain" | "phantom") { &["source_a", "source_b", "source_select"] } else { &[] }
    }
    fn input_params(&self) -> &'static [&'static str] {
        &["gain", "phantom", "wing:source_mode", "wing:source_name", "wing:source_color", "wing:source_mute"]
    }
    fn param_readback_equivalent(&self, param: &str, read: &ParamValue, written: &ParamValue) -> Option<bool> {
        if param == "wing:source_mode" {
            return Some(match (read,written) {
                (ParamValue::Text(a),ParamValue::Text(b)) => openfader_proto_wing::source::tagged_agree(a,b),
                _ => false,
            });
        }
        if param != "wing:delay_value" { return None; }
        Some(match (read, written) {
            (ParamValue::Text(a), ParamValue::Text(b)) => openfader_proto_wing::delay::tagged_agree(a, b),
            _ => false,
        })
    }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] { match param {
        "wing:filter_model" => &["wing:filter_tilt", "wing:filter_low", "wing:filter_high", "wing:filter_ap1_freq", "wing:filter_ap2_freq", "wing:filter_ap2_q"],
        "wing:delay_unit" => &["wing:delay_value", "wing:delay_state"],
        "wing:delay_value" | "delay_on" => &["wing:delay_state"],
        "source_select" | "source_a" | "source_b" | "wing:source_auto" => &["source_select", "source", "gain", "phantom", "wing:source_mode", "wing:source_mode_writable", "wing:input_mode", "wing:source_name", "wing:source_color", "wing:source_mute", "name", "color"],
        "wing:source_link" => &["name", "color"], "name" => &["wing:source_link", "color"], "color" => &["wing:source_link", "name"],
        "wing:source_name" => &["name"], "wing:source_color" => &["color"],
        "wing:source_mode" => &["wing:input_mode", "wing:source_mode_writable"],
        "lr_assign" => &["send25_on"], "send25_on" => &["lr_assign"], _ => &[],
    } }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> { self.set_guarded(strip, param, value, expected).await }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        if matches!(param, "gain" | "phantom") {
            return self.set_preamp_checked(strip, param, value, expected, check).await;
        }
        check(&[strip])?;
        self.set_guarded(strip, param, value, expected).await
    }
    fn guarded_preamp_writes(&self) -> bool { true }

    // ---- Sends and mixes ----
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        let (family, index, prefix) = openfader_proto_wing::sends::target(slot)?;
        let topology = MixerDriver::topology(self);
        let local = index - topology.iter().find(|f| f.key == family)?.first + 1;
        Some(SendDestination {
            master_key: None,
            key: openfader_core::strip_key_for_index(&topology, index)?,
            label: format!("{prefix} {local}"), stereo: true, allow_self: false,
        })
    }
    fn mix_copy_capabilities(&self) -> Option<openfader_core::mix_copy::Capabilities> {
        Some(send_mix::copy_capabilities(self, mix_sends()))
    }
    async fn mix_copy_preview(&self, selection: &openfader_core::mix_copy::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::mix_copy::Plan> {
        send_mix::copy_preview(self, &mix_sends(), selection, check).await
    }
    async fn mix_copy_apply(&self, selection: &openfader_core::mix_copy::Selection, plan: &openfader_core::mix_copy::Plan, _mute_destination: bool, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::CopyProgress) -> anyhow::Result<()> {
        send_mix::copy_apply(self, &mix_sends(), selection, plan, check, progress).await
    }
    fn send_tap_batch_capabilities(&self) -> Option<openfader_core::send_tap_batch::Capabilities> {
        send_mix::tap_capabilities(self, mix_sends())
    }
    async fn send_tap_batch_preview(&self, selection: &openfader_core::send_tap_batch::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::send_tap_batch::Review> {
        send_mix::tap_preview(self, &mix_sends(), selection, check).await
    }
    async fn send_tap_batch_apply(&self, selection: &openfader_core::send_tap_batch::Selection, review: &openfader_core::send_tap_batch::Review, _mute_destination: bool, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::CopyProgress) -> anyhow::Result<()> {
        send_mix::tap_apply(self, &mix_sends(), selection, &review.plan, check, progress).await
    }
    fn target_mix_capabilities(&self) -> Option<(openfader_core::monitor_group::Capabilities, f32)> {
        Some(send_mix::target_capabilities(self, mix_sends()))
    }
    fn target_mix_grid(&self) -> anyhow::Result<Vec<openfader_core::monitor_group::Target>> {
        send_mix::target_grid(self, &mix_sends())
    }
    fn target_mix_any_level(&self) -> bool { true }
    async fn prepare_target_mix(self: Arc<Self>, selection: &openfader_core::monitor_group::Selection, check: openfader_core::mix_copy::Check<'_>, _deadline: std::time::Instant) -> anyhow::Result<Box<dyn PreparedTargetMix>> {
        Ok(Box::new(send_mix::review_target(self, mix_sends(), selection, check).await?))
    }
    fn monitor_group_capabilities(&self) -> Option<openfader_core::monitor_group::Capabilities> {
        Some(send_mix::group_capabilities(self, mix_sends()))
    }
    async fn monitor_group_capture(&self, selection: &openfader_core::monitor_group::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::monitor_group::Capture> {
        send_mix::group_capture(self, &mix_sends(), selection, check).await
    }
    async fn monitor_group_move(&self, selection: &openfader_core::monitor_group::Selection, capture: &openfader_core::monitor_group::Capture, step: &openfader_core::monitor_group::Step, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::Progress) -> anyhow::Result<()> {
        send_mix::group_move(self, &mix_sends(), selection, capture, step, check, progress).await
    }

    // ---- Channel processing ----
    fn guarded_processor_targets(&self) -> Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>> {
        Some(guarded_processors(self, |strip, processor| self.guarded_processor_applicable(strip, processor)))
    }

    fn processor_group_fields(&self) -> &'static [&'static str] { &["comp_thr", "gate_thr"] }
    async fn prepare_processor_input(self: Arc<Self>, strip: StripId, field: &str, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        Ok(Box::new(input_groups::review_threshold(self, strip, field, check).await?))
    }
    /// The mixer keeps thresholds in steps of half a dB.
    fn processor_group_step(&self, field: &str) -> Option<f32> {
        DynDriver::processor_group_fields(self).contains(&field).then_some(0.5)
    }

    // ---- Groups ----
    fn group_assign_caps(&self) -> (bool, bool) { (true, false) }
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> { input_groups::profile(self) }
    async fn local_group_targets(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> { input_groups::targets(self, strips).await }
    async fn prepare_local_group(self: Arc<Self>, strips: &[StripId], check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(input_groups::review_levels(self, strips, check).await?))
    }
    fn mix_draft_connection(&self) -> Option<u64> {
        openfader_core::mixer_name::NamedMixer::connected(self).map(|(generation, _)| generation)
    }
    /// Nothing counts the changes of a source. It is read again instead,
    /// before and after every change.
    fn mix_draft_revision(&self, strip: StripId) -> Option<u64> {
        input_groups::steps::is_input(self, strip).then_some(0)
    }
    /// A tenth of a dB each. The faders themselves take any level.
    fn mix_draft_grid(&self) -> Option<openfader_core::FaderGrid> {
        Some(openfader_core::FaderGrid {
            intervals: openfader_proto_wing::mapping::FADER_TENTHS,
            rounding: openfader_core::FaderRounding::Nearest,
        })
    }
    fn mix_draft_level(&self, value: f32) -> Option<openfader_core::layer_action::Number> { input_groups::draft::step(self, value) }
    async fn mix_draft_input(&self, strip: StripId, check: openfader_core::mix_copy::Check<'_>) -> Result<openfader_core::layer_action::DraftInput, &'static str> {
        check().map_err(|_| "Input changed")?;
        let input = input_groups::draft::input(self, strip).await?;
        check().map_err(|_| "Input changed")?;
        Ok(input)
    }
    async fn prepare_mix_draft(self: Arc<Self>, rows: &[(StripId, openfader_core::layer_action::DraftInput)], check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<Box<dyn PreparedMixDraft>> {
        Ok(Box::new(input_groups::draft::review(self, rows, check).await?))
    }
    fn layer_actions_available(&self) -> bool { true }
    fn layer_action_target(&self, strip: StripId) -> bool { input_groups::steps::is_input(self, strip) }
    fn scene_controls_available(&self) -> bool { true }
    fn scene_controls_by_name(&self) -> bool { true }
    fn layer_remap_available(&self) -> bool { true }
    async fn layer_remap_scope(&self, _strip: StripId) -> anyhow::Result<openfader_core::layer_action::SceneInput> {
        Ok(input_groups::steps::scene_input())
    }
    fn layer_scene_number(&self, field: openfader_core::layer_action::Control, value: f32) -> Option<openfader_core::layer_action::Number> { input_groups::steps::saved(self, field, value) }
    fn layer_level_presets(&self, strip: StripId) -> Vec<openfader_core::layer_action::Number> { input_groups::steps::levels(self, strip) }
    async fn layer_controls(&self, fields: &[openfader_core::layer_action::Control], strips: &[StripId], scene: Option<&[openfader_core::layer_action::SceneInput]>, step: Option<openfader_core::layer_action::Step<'_>>, check: openfader_core::layer_action::Check<'_>) -> anyhow::Result<Vec<openfader_core::layer_action::Readback>> {
        input_groups::steps::controls(self, fields, strips, scene, step, check).await
    }
    async fn independent_layer_inputs(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> { input_groups::unlinked(self, strips).await }

    // ---- Solo and monitoring ----
    fn monitor_page(&self) -> openfader_core::shared_controls::MonitorPage { openfader_proto_wing::monitor_page() }
    fn control_changes_strips(&self, target: &str) -> bool { openfader_proto_wing::WingDriver::shared_changes_channels(target) }
    fn live_solo_bank(&self) -> bool { true }
    async fn clear_solo(&self) -> anyhow::Result<()> { self.clear_solos().await }
    async fn owned_key_listen(&self, writer: &str, epoch: u64) -> Option<openfader_core::destinations::DestinationControl> {
        Self::owned_key_listen(self, writer, epoch).await
    }
    async fn set_key_listen_guarded(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.set_key_listen(row, value, writer, epoch, context).await
    }

    // ---- Input routing ----
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        self.source_groups().into_iter()
            .map(|(key, label, count)| RoutingGroup { key, label, count: count as usize })
            .collect()
    }
    fn canonical_routing_target<'a>(&self, target: &'a str) -> &'a str {
        if target.is_empty() { "main" } else { target }
    }
    fn routing_control(&self, _target: &str) -> &str { "source_select" }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        vec![RoutingTarget { key: "main", label: "Main input", clearable: true }, RoutingTarget { key: "alt", label: "Alternate input", clearable: true }]
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> { Self::routing_source(self, strip, target).await }
    async fn patch_target_set(&self, strip: StripId, target: &str, group: &str, index: u8) -> anyhow::Result<RoutingPatch> {
        let label = self.patch(strip, target, group, index).await?;
        Ok(RoutingPatch { param: Some(self.patched_source(target, &label)?), label })
    }
    async fn patch_target_clear(&self, strip: StripId, target: &str) -> anyhow::Result<RoutingPatch> {
        let label = self.patch(strip, target, "OFF", 0).await?;
        Ok(RoutingPatch { param: Some(self.patched_source(target, &label)?), label })
    }
    fn routing_param_ids(&self) -> &'static [&'static str] { &["source_select"] }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let named = |mut groups: Vec<crate::protocol::RoutingGroupCaps>| {
            for group in &mut groups {
                group.options = openfader_proto_wing::side_names(&group.key, &group.label, group.count);
            }
            groups
        };
        let mut planes = crate::drivers::routing::input_planes(self);
        for plane in &mut planes {
            plane.source_groups = plane.destinations.first().map_or_else(Vec::new, |d| named(d.source_groups.clone()));
        }
        let outputs = crate::drivers::routing::output_planes(self.output_planes());
        planes.extend(outputs.into_iter().map(|mut plane| {
            // Every output of a group can play the same sources.
            plane.shared_sources = true;
            for destination in &mut plane.destinations {
                destination.source_groups = named(std::mem::take(&mut destination.source_groups));
            }
            plane
        }));
        planes
    }

    // ---- Output routing ----
    fn output_destination_ids(&self) -> Vec<String> { self.output_ids() }
    async fn refresh_output_routes(&self) -> anyhow::Result<bool> { self.refresh_outputs().await.map(|()| true) }
    async fn read_output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> { self.read_output(id).await }
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> { Self::output_route(self, id) }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        Self::set_output_route(self, id, source, expected, context).await
    }
    fn routing_strip_kind(&self, kind: StripKind) -> bool { matches!(kind, StripKind::In | StripKind::Ret) }

    // ---- FX ----
    async fn get_fx_param_with_type(&self, slot: u8, param: u8, effect: Option<u8>) -> anyhow::Result<f32> { self.read_fx(slot, param, effect).await }
    fn reads_fx_together(&self) -> bool { true }
    async fn read_fx_slot(&self, slot: u8, effect: u8) -> anyhow::Result<Vec<(u8, f32)>> { Self::read_fx_slot(self, slot, effect).await }
    fn fx_flavor(&self) -> FxFlavor { FxFlavor::Numbered }
    fn fx_slot_count(&self) -> usize { 16 }
    async fn fx_set_type(&self, slot: u8, model: &str) -> anyhow::Result<()> { self.set_fx_model(slot, model).await }
    async fn fx_type_index(&self, slot: u8) -> Option<u8> { self.fx_model(slot).await.ok() }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let param = parse_par_id(id).ok_or_else(|| anyhow::anyhow!("WING: invalid FX parameter id"))?;
        MixerDriver::set_fx_param(self, slot, param, value).await
    }
    async fn fx_apply_row(&self, slot: u8, model: &str, on: bool, bypass: bool, params: &BTreeMap<String, f32>) -> anyhow::Result<()> {
        anyhow::ensure!(on && !bypass, "WING: FX slot {slot} has no independent on/bypass control");
        let index = self.fx_type_index_of(model).ok_or_else(|| anyhow::anyhow!("WING: unknown FX model"))?;
        let defs = openfader_proto_wing::fx::MODELS[index as usize].params;
        let mut values = Vec::new();
        for (id, value) in params {
            let p = parse_par_id(id).ok_or_else(|| anyhow::anyhow!("WING: invalid FX parameter id"))?;
            defs.get(p as usize).ok_or_else(|| anyhow::anyhow!("WING: invalid FX parameter"))?.encode(*value)?;
            values.push((p as usize, *value));
        }
        self.recall_fx(slot, index, &values)
            .await
            .map_err(|error| anyhow::anyhow!("FX slot {slot} recall may be partial: {error:#}"))
    }
    fn fx_type_name(&self, index: u8) -> Option<&'static str> { openfader_proto_wing::fx::MODELS.get(index as usize).map(|m| m.id) }
    fn fx_type_param_count(&self, index: u8) -> Option<usize> { openfader_proto_wing::fx::MODELS.get(index as usize).map(|m| m.params.len()) }
    fn fx_type_index_of(&self, name: &str) -> Option<u8> { openfader_proto_wing::fx::MODELS.iter().position(|m| m.id == name || m.label == name || m.title() == name).map(|i| i as u8) }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        // Stored presets hold the number, so the order of the models must stay.
        openfader_proto_wing::fx::MODELS.iter().enumerate().map(|(number, model)| crate::protocol::FxTypeCaps {
            number: Some(number as u32),
            tap_target: model.tap_target().map(|index| format!("par{:02}", index + 1)),
            // Its effects only have switches for their sections.
            switches: Vec::new(),
            id: model.id.into(), label: model.title(), slots: (1..=if model.premium { 8 } else { 16 }).collect(),
            params: model.params.iter().enumerate().map(|(index, p)| crate::protocol::FxParamCaps {
                bank: None,
                            position: None,
                id: format!("par{:02}", index+1), label: p.words(), unit: p.unit_symbol().into(), min: p.min, max: p.max,
                native_label: openfader_core::fx::words::native(p.label, &p.words()),
                default: 0., scale: p.scale().into(), whole: p.is_whole(),
                choices: p.choice_words().into_iter().enumerate().map(|(i, label)| crate::protocol::FxChoiceCaps {
                    value: if i == 0 { 0. } else { i as f32 / (p.choice_labels().len() - 1) as f32 }, label,
                }).collect(),
            }).collect(),
        }).collect()
    }

    // ---- Scenes ----
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::wing_scene_fit::fit(self, scene, scope, topo).await
    }
    fn scene_strip_context(&self, kind: StripKind) -> &'static [&'static str] {
        // Tells later whether the channel still plays the same.
        if kind == StripKind::In { &["source"] } else { &[] }
    }
    fn scene_reads_first(&self) -> bool { true }
    fn fades_scene_levels(&self) -> bool { true }
    fn reports_changes(&self) -> bool { false }
    fn scene_strips_at_once(&self) -> usize { self.blocks_at_once() }
    async fn scene_link_state(&self) -> anyhow::Result<Option<openfader_core::link_settings::SceneLinkState>> {
        Ok(Some(openfader_proto_wing::WingDriver::scene_link_state(self)))
    }
    async fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        openfader_proto_wing::WingDriver::log_scene_writes(self, on)
    }
    async fn confirm_scene_writes(&self, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Vec<(Option<StripId>, String)>> {
        openfader_proto_wing::WingDriver::confirm_scene_writes(self, check).await
    }
    async fn capture_param_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        self.capture_applicable(strip, param).await
    }
    async fn capture_param_override(&self, strip: StripId, param: &str) -> Option<anyhow::Result<ParamValue>> {
        if param == "wing:source_mode" { Some(self.source_mode_capture(strip).await.map(ParamValue::Text)) }
        else if param == "color" { Some(MixerDriver::get_param(self, strip, param).await) }
        else { None }
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param.starts_with("wing:source_") || param == "wing:input_mode" { return Some("source"); }
        if param == "wing:input_balance" { return Some("input"); }
        if param == "wing:width" { return Some("fader_pan"); }
        if param.starts_with("wing:hcf_") || param.starts_with("wing:filter_") { return Some("eq"); }
        if param.starts_with("wing:delay_") { return Some("input"); }
        if matches!(param, "source_a" | "source_b" | "source_select") {
            return Some("source");
        }
        if param == "lr_assign" { return Some("sends_main"); }
        if let Some(rest) = param.strip_prefix("eq") {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && rest[digits..].starts_with('_') { return Some("eq"); }
        }
        let rest = param.strip_prefix("send")?;
        let (number, _) = rest.split_once('_')?;
        match number.parse::<u16>().ok()? {
            1..=16 => Some("sends_bus"),
            17..=24 => Some("sends_matrix"),
            25..=28 => Some("sends_main"),
            _ => None,
        }
    }

    // ---- Recording and soundcheck ----
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let inventory = self.recorder_inventory().await?;
        Ok(Some(RecorderDescriptor {
            interface_names: vec!["WING".into()],
            capture_asio_driver: None,
            capture_channels: inventory.channels, output_channels: inventory.channels,
            capture_sources: inventory.capture_sources,
            channel_names: inventory.channel_names,
            capture_strip_ids: inventory.capture_strip_ids,
            // Sources go to USB before the trim of a channel.
            capture_gains: vec![Some(vec!["trim"]); usize::from(inventory.channels)],
            input_channel_names: inventory.input_channel_names,
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let plan = self.soundcheck_plan().await?;
        let profile = SoundcheckProfile {
            capture_channels: plan.inventory.channels, output_channels: plan.inventory.channels,
            capture_sources: plan.inventory.capture_sources,
            output_mapping: plan.output_mapping,
            output_mask: plan.output_mask,
            snapshot_keys: plan.inventory.expected.keys().cloned().collect(),
            route_changes: plan.changes,
            driver_state: serde_json::json!({"expected": plan.inventory.expected, "dependencies": plan.dependencies}),
        };
        profile.validate()?;
        Ok(Some(profile))
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        self.soundcheck_read(key, state, check).await
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        self.soundcheck_write(key, state, expected, desired, check).await
    }

    // ---- Meters and spectrum ----
    async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: openfader_core::rta::SpectrumAction,
        authorize: openfader_core::rta::SpectrumAuthorization,
    ) -> anyhow::Result<Option<openfader_core::rta::SpectrumSelection>> {
        Self::select_spectrum(self, owner, strip, action, authorize).await
    }
    /// The search for feedback has not been tried on this analyzer.
    fn feedback_spectrum_eligible(&self, _frame: &openfader_core::AudioSpectrum) -> bool { false }
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        self.meter_sample().map(|s| {
            let strips = s.levels.into_iter().enumerate();
            strips.map(|(strip, v)| {
                let reduction = self.gain_reduction_db(StripId(strip as u16), &v);
                let [gate, comp] = reduction.map_or([None; 2], |db| db.map(Some));
                TapLevels { input: v.input, post: v.post, gr_gate_db: gate, gr_comp_db: comp }
            }).collect()
        })
    }
});
