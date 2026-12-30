//! X32/M32 capability projection into the shared engine contracts.
use super::*;
use openfader_proto_x32::routing as x32_routing;

/// The channels with a source of their own.
const SOURCED: &[&str] = &["ch", "auxin"];

fn mix_sends() -> send_mix::Sends {
    use openfader_proto_x32::sends;
    send_mix::Sends {
        parts: sends::mix_parts(),
        level: sends::LEVEL_DB,
        steps: sends::level_steps(),
        pan: sends::PAN,
        group_tap: sends::GROUP_TAP,
        sourced: SOURCED,
        layout: "x32-monitor-1",
    }
}

#[async_trait::async_trait]
impl input_groups::GroupedInputs for openfader_proto_x32::X32Driver {
    fn sourced(&self) -> &'static [&'static str] { SOURCED }
    fn level_steps(&self) -> Option<u16> { Some(openfader_proto_x32::FADER_STEPS) }
    fn level_db(&self, position: f32) -> anyhow::Result<f32> { openfader_proto_x32::fader_db(position) }
    fn level_position(&self, db: f32) -> anyhow::Result<f32> { openfader_proto_x32::fader_position(db) }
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

impl_dyn_driver!(openfader_proto_x32::X32Driver {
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
    fn renew_reports(&self) { Self::renew_reports(self); }
    fn rest_meters(&self, rest: bool) { Self::rest_meters(self, rest); }
    fn connection_ended(&self) -> bool { Self::connection_ended(self) }
    fn silent_for(&self) -> std::time::Duration { Self::silent_for(self) }
    async fn reported_sample_rate(&self) -> Option<u32> { self.observed_sample_rate().await.ok() }
    fn is_hardware(&self) -> bool { true }
    fn reports_can_get_lost(&self) -> bool { true }
    fn probe_table(&self) -> Option<&'static str> { Some("x32") }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        id.starts_with("x32-") || openfader_proto_x32::models::facts(model).is_some()
    }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_x32::models::facts(model).map_or_else(|| model.to_string(), |facts| facts.label.to_string())
    }
    fn display_name(&self, model: &str) -> String {
        openfader_proto_x32::models::display_name(model)
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_x32::models::ALL.iter();
        models.map(|facts| offline_model(DynDriver::display_name(self, facts.name), facts.name)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let name = openfader_proto_x32::models::facts(model)?.name;
        let model = offline_model(DynDriver::display_name(self, name), name);
        Some((model, Arc::new(Self::planned(name)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_x32::addrs::PORT)
    }

    fn param_numeric_default(&self, param: &str) -> Option<f32> { (param == "automix_weight").then_some(0.) }
    fn param_grid(&self, param: &str) -> Option<(u16, bool)> {
        openfader_proto_x32::threshold_steps(param).map(|steps| (steps, false))
    }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> { openfader_proto_x32::sends::level_detents(param) }

    // ---- Polling and readback proof ----
    fn param_readback_equivalent(&self, param: &str, read: &ParamValue, written: &ParamValue) -> Option<bool> {
        openfader_proto_x32::send_level_agrees(param, read, written)
            .or_else(|| openfader_proto_x32::threshold_agrees(param, read, written))
    }
    fn initial_read_timeout(&self) -> std::time::Duration { openfader_transport::session::CONNECT_BURST_TIMEOUT }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn needs_hydration(&self) -> bool { true }
    /// Every value is a read of its own here, so a slow network needs more
    /// of them under way. Not confirmed on a real mixer.
    fn load_inflight(&self) -> usize { self.load_window() }
    fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        openfader_proto_x32::X32Driver::param_section(self, strip, param)
    }
    async fn read_section(&self, section: &str) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        openfader_proto_x32::X32Driver::read_section(self, section).await
    }
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        if matches!(kind, StripKind::In) { &["solo"] } else { &[] }
    }

    // ---- Strips and parameter catalogue ----
    /// The mixer has each color twice, the second time in the text.
    fn swatch_inverted(&self, param: &str, value: f32) -> bool { param == "color" && value >= 8.0 }
    fn param_read_only(&self, param: &str) -> bool {
        // The source label derives from the routed input selector and is
        // not a patch write; the band count derives from the strip family;
        // the preamp state is a computed readout; automix gain is a live
        // meter value with no write leaf.
        matches!(
            param,
            "source" | "x32:eq_bands" | "x32:eq_type_count" | "x32:preamp_state" | "x32:automix_gain" | "gate_gr" | "comp_gr"
        )
    }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        let grouped = openfader_proto_x32::groups::is_group_param(param) && !self.has_output_groups();
        if !(grouped || param.starts_with("eq") || param.starts_with("hpf_") || param.starts_with("gate_") || param.starts_with("comp_")) {
            return None;
        }
        Some((0..MixerDriver::strip_count(self)).filter_map(|index| {
            let strip = StripId(index as u16);
            self.param_applicable(strip, param).ok().filter(|v| *v).map(|_| strip.0)
        }).collect())
    }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { Self::param_scopes() }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "gain" | "phantom") { &["source", "x32:preamp_state"] } else { &[] }
    }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] {
        if param == "source" { &["gain", "phantom"] } else { &[] }
    }
    async fn get_param_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if matches!(param, "gain" | "phantom") {
            self.preamp_display(strip, param).await
        } else {
            MixerDriver::get_param(self, strip, param).await
        }
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.set_guarded(strip, param, value, expected).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        if param == "link" {
            let ParamValue::Bool(linked) = value else { anyhow::bail!("x32: stereo link requires boolean") };
            anyhow::ensure!(expected.is_empty(), "x32: link writes carry no source context");
            return self.write_stereo_link_checked(strip, linked, check).await.map(|_| ());
        }
        if matches!(param, "gain" | "phantom") {
            return self.write_active_preamp_guarded_checked(strip, param, value, expected, check).await;
        }
        // Linked pairs share most of the desk control surface: authorize every
        // affected member before the write. Unreadable link state rejects
        // the write because the partner may also be affected.
        let members = MixerDriver::control_members(self, strip, param).await?;
        check(&members)?;
        self.set_guarded(strip, param, value, expected).await
    }

    // ---- Stereo links ----
    fn guarded_link_writes(&self) -> bool { true }

    // ---- Preamps and gain compensation ----
    fn guarded_preamp_writes(&self) -> bool { true }
    fn preamp_invalidation_fields(&self, source: bool) -> &'static [&'static str] {
        if source {
            &["source", "x32:preamp_state", "gain", "phantom"]
        } else {
            &["gain", "phantom"]
        }
    }
    // Channels 1..32 and aux inputs 1..8 share the routed physical
    // headamps. A global headamp/route push invalidates all forty consumers.
    fn preamp_invalidation_count(&self) -> usize { 40 }

    // ---- Channel processing ----
    /// Live automix gain alias behind `provider:automix_gain` (channels
    /// 1..8; honestly unavailable until the /meters/16 stream lands).
    fn automix_gain_param(&self) -> Option<&'static str> { Some("x32:automix_gain") }
    fn guarded_processor_targets(&self) -> Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>> {
        Some(guarded_processors(self, |strip, processor| self.guarded_processor_applicable(strip, processor)))
    }
    fn paired_preset_field(&self, field: &str) -> bool {
        openfader_proto_x32::X32Driver::paired_preset_field(self, field)
    }
    fn paired_channel_guard(&self) -> bool { true }
    fn processor_group_fields(&self) -> &'static [&'static str] { &["comp_thr", "gate_thr"] }
    async fn prepare_processor_input(self: Arc<Self>, strip: StripId, field: &str, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        Ok(Box::new(input_groups::review_threshold(self, strip, field, check).await?))
    }
    async fn paired_input_processor(
        &self,
        members: [StripId; 2],
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, Vec<openfader_core::ParamUpdate>)> {
        openfader_proto_x32::X32Driver::paired_input_processor(self, members, processor, write, expected, check).await
    }

    // ---- Sends and mixes ----
    fn guarded_send_writes(&self) -> bool { true }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        // Buses and matrices are mono (links pair them optionally); no
        // destination is marked stereo. Slots 17..22 are matrix
        // destinations on distinct canonical ids so one global slot
        // identity never means bus and matrix at once.
        let (key, label) = openfader_proto_x32::sends::send_destination(slot)?;
        Some(SendDestination { key, master_key: None, label, stereo: false, allow_self: false })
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

    // ---- Groups ----
    async fn set_mute_group_assign_checked(&self, ch: StripId, group: u8, member: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<Vec<ParamUpdate>>> {
        check(&[ch])?;
        MixerDriver::set_mute_group_assign(self, ch, group, member).await?;
        Ok(None)
    }
    fn group_assign_caps(&self) -> (bool, bool) { (true, false) }
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> { input_groups::profile(self) }
    async fn local_group_targets(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> { input_groups::targets(self, strips).await }
    async fn prepare_local_group(self: Arc<Self>, strips: &[StripId], check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(input_groups::review_levels(self, strips, check).await?))
    }
    /// The driver sends whole steps only, so the mixer never has to round.
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        Some(openfader_core::FaderGrid {
            intervals: openfader_proto_x32::FADER_STEPS,
            rounding: openfader_core::FaderRounding::Nearest,
        })
    }
    fn mix_draft_connection(&self) -> Option<u64> {
        openfader_core::mixer_name::NamedMixer::connected(self).map(|(generation, _)| generation)
    }
    /// Nothing counts the changes of a source. It is read again instead,
    /// before and after every change.
    fn mix_draft_revision(&self, strip: StripId) -> Option<u64> {
        input_groups::steps::is_input(self, strip).then_some(0)
    }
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
    fn monitor_page(&self) -> openfader_core::shared_controls::MonitorPage {
        openfader_proto_x32::console_controls::monitor_page()
    }
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        self.solo_bank_states(channels).await
    }
    fn live_solo_bank(&self) -> bool { true }
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("advertised") }
    async fn clear_solo(&self) -> anyhow::Result<()> { self.clear_solos().await }

    // ---- Input routing ----
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        openfader_proto_x32::routing::INPUT_SOURCE_GROUPS
            .iter()
            .map(|(key, label, count)| RoutingGroup { key, label, count: *count })
            .collect()
    }
    fn source_sockets(&self) -> BTreeMap<String, Vec<String>> {
        openfader_proto_x32::X32Driver::source_sockets(self)
    }
    fn routing_control(&self, _target: &str) -> &str { "source" }
    fn output_destination_ids(&self) -> Vec<String> {
        openfader_proto_x32::routing::all_route_ids(self.model_facts())
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
        let groups: Vec<RoutingGroupCaps> = self
            .routing_groups()
            .into_iter()
            .map(|g| RoutingGroupCaps {
                key: g.key.into(),
                label: g.label.into(),
                count: g.count,
                options: x32_routing::input_source_names(g.key, g.count),
                mode: false,
                unavailable: Vec::new(),
            })
            .collect();
        let topo = MixerDriver::topology(self);
        let mut destinations = Vec::new();
        // Channels 1..32 (strips 0..32) and aux inputs 1..8 (strips
        // 32..40): the only strips with a source leaf.
        for i in 0..40u16 {
            let key = openfader_core::strip_key_for_index(&topo, i as usize)
                .unwrap_or_else(|| format!("in/{:02}", i + 1));
            let label = if i < 32 {
                format!("Channel {}", i + 1)
            } else {
                format!("Aux in {}", i - 31)
            };
            destinations.push(RoutingDestinationCaps {
                output: false,
                id: format!("input/{key}"),
                key,
                strip: i,
                label,
                target: String::new(),
                clearable: true,
                source_groups: groups.clone(),
            });
        }
        let mut planes = vec![RoutingPlaneCaps { shared_sources: false, source_groups: Vec::new(),
            key: "input".into(),
            label: "Input source".into(),
            destinations,
            unavailable: None,
        }];
        // FX insert-source selectors (slots 1..4 × L/R = 8 routes):
        // canonical 1-based `Source {n}` identities (native `0` =
        // `Source 1` = `INS`); the words for `INS`, `MIX1..16` and
        // `M/C` ride the caps `options` list so the
        // shared `{Group} {index}` capture/recall path parses them
        // without a model branch.
        planes.push(RoutingPlaneCaps { shared_sources: false, source_groups: Vec::new(),
            key: "fx/source".into(),
            label: "FX source".into(),
            unavailable: None,
            destinations: openfader_proto_x32::routing::fx_source_ids()
                .into_iter()
                .map(|id| {
                    let slot: u8 = id["fx/source/".len()..][..2]
                        .parse()
                        .unwrap_or(1);
                    let side = &id[id.len() - 1..];
                    let side_label = if side == "l" { "L" } else { "R" };
                    RoutingDestinationCaps {
                        output: true,
                        id: id.clone(),
                        key: id.clone(),
                        strip: (u16::from(slot) - 1) * 2
                            + if side == "r" { 1 } else { 0 },
                        label: format!("FX {slot} {side_label} source"),
                        target: "fx/source".into(),
                        clearable: false,
                        source_groups: vec![RoutingGroupCaps {
                            key: "Source".into(),
                            label: "FX source".into(),
                            count: openfader_proto_x32::routing::FX_SOURCE_GROUPS
                                .iter()
                                .map(|(_, _, count)| *count)
                                .sum(),
                            options: openfader_proto_x32::addrs::FX_SOURCES
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            mode: false,
                            unavailable: Vec::new(),
                        }],
                    }
                })
                .collect(),
        });
        for bank in openfader_proto_x32::routing::BANK_PLANES {
            planes.push(RoutingPlaneCaps { shared_sources: false, source_groups: Vec::new(),
                key: bank.key.into(),
                label: bank.label.into(),
                unavailable: None,
                destinations: bank
                    .destinations
                    .iter()
                    .enumerate()
                    .map(|(slot, dest)| RoutingDestinationCaps {
                        output: true,
                        id: dest.id.into(),
                        key: dest.id.into(),
                        strip: slot as u16,
                        label: dest.label.into(),
                        target: dest.target.into(),
                        clearable: false,
                        source_groups: vec![RoutingGroupCaps {
                            key: dest.source_group().into(),
                            label: if dest.source_group() == "Mode" { "Routing mode" } else { "Bank source" }.into(),
                            count: dest.options.len(),
                            options: dest.options.iter().map(|s| s.trim().to_string()).collect(),
                            mode: dest.source_group() == "Mode",
                            unavailable: Vec::new(),
                        }],
                    })
                    .collect(),
            });
        }
        planes.extend(crate::drivers::routing::output_planes(
            openfader_proto_x32::routing::planes(),
        ));
        // Every model answers every route. Leave out the connectors this one
        // does not have.
        let model = self.model_facts();
        for plane in &mut planes {
            plane.unavailable = model.plane_unavailable(&plane.key).map(Into::into);
            plane.destinations.retain(|d| x32_routing::destination_fits(model, &d.id));
            for group in plane.destinations.iter_mut().filter(|d| d.output).flat_map(|d| &mut d.source_groups) {
                group.unavailable = x32_routing::missing_sources(model, &group.key, &group.options);
                // The connectors above are found by the short names.
                if matches!(group.key.as_str(), "Bank" | "Mode" | "Source") {
                    group.options = group.options.iter().map(|name| x32_routing::source_words(name)).collect();
                }
            }
        }
        planes.retain(|plane| plane.unavailable.is_some() || !plane.destinations.is_empty());
        planes
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        // One source selector per channel/aux strip; writing OFF clears it.
        vec![RoutingTarget { key: "", label: "Input source", clearable: true }]
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        anyhow::ensure!(target.is_empty(), "x32: unknown routing target {target:?}");
        self.input_source_routing(strip).await
    }
    async fn patch_target_set(&self, strip: StripId, target: &str, group: &str, index: u8) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "x32: unknown routing target {target:?}");
        let live = self.input_source_routing(strip).await?;
        let label = self
            .patch_input_source_guarded(strip, Some((group, index)), &live, &|| true)
            .await?;
        Ok(RoutingPatch { label: label.clone(), param: Some(("source", ParamValue::Text(label))) })
    }
    async fn patch_target_clear(&self, strip: StripId, target: &str) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "x32: unknown routing target {target:?}");
        let live = self.input_source_routing(strip).await?;
        let label = self
            .patch_input_source_guarded(strip, None, &live, &|| true)
            .await?;
        Ok(RoutingPatch { label: label.clone(), param: Some(("source", ParamValue::Text(label))) })
    }
    fn routing_param_ids(&self) -> &'static [&'static str] { &["source"] }
    fn routing_strip_kind(&self, kind: StripKind) -> bool {
        // Source selection exists on channels and aux inputs only; FX
        // returns carry no source leaf (the custom plane below lists ch +
        // auxin strips exactly, so no silent destination is advertised).
        matches!(kind, StripKind::In | StripKind::Ret)
    }

    // ---- Output routing and processing ----
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route_sync(id)
    }
    async fn read_output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        // On a poor network the regular reading may come too late.
        match self.output_route_sync(id) {
            Ok(route) => Ok(route),
            Err(_) => self.output_route_state(id).await,
        }
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context).await
    }

    // ---- FX ----
    async fn get_fx_param_with_type(&self, slot: u8, param: u8, effect: Option<u8>) -> anyhow::Result<f32> {
        self.read_fx_par_typed(slot, param, effect).await
    }
    fn fx_flavor(&self) -> FxFlavor { FxFlavor::Numbered }
    fn fx_slot_count(&self) -> usize { 8 }
    fn fx_return_strips(&self, slot: u8) -> Vec<String> {
        openfader_proto_x32::fx_return_strips(slot)
    }
    fn fx_control_target(&self, slot: u8) -> Option<String> {
        openfader_proto_x32::fx_target(slot)
    }
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        self.fx_return_levels()
            .into_iter()
            .filter_map(|(slot, level)| {
                let key = format!("{}/output", self.fx_control_target(slot)?);
                Some((slot, FxReturnMeter { key, label: format!("FX {slot} out"), level }))
            })
            .collect()
    }
    fn fx_insert_supported(&self) -> bool { false }
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let index = openfader_proto_x32::fx::fx_type_index(slot, fx_type)
            .ok_or_else(|| anyhow::anyhow!("x32: unknown FX type {fx_type:?} for slot {slot}"))?;
        self.set_fx_type_index(slot, index).await
    }
    async fn fx_type_index(&self, slot: u8) -> Option<u8> {
        self.get_fx_type_index(slot).await.ok()
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let param = parse_par_id(id)
            .ok_or_else(|| anyhow::anyhow!("{id:?} has no x32 mapping (use par01..par64)"))?;
        // Type-bound write against the live slot type: enum pars encode as
        // OSC ints, continuous pars as normalized floats, out-of-count pars
        // bail before any I/O.
        self.write_fx_par_checked(slot, param, value, None).await
    }
    async fn fx_apply_row(&self, slot: u8, fx_type: &str, on: bool, bypass: bool, params: &BTreeMap<String, f32>) -> anyhow::Result<()> {
        // The desk documents no per-slot on/bypass leaf, so requested
        // non-default states are rejected BEFORE any write; the engine's
        // honest placeholders (on, no bypass) pass through as no-ops.
        // Never silently ignore a requested state.
        anyhow::ensure!(
            on && !bypass,
            "x32: FX slot {slot} has no on/bypass leaf (requested on={on} bypass={bypass})"
        );
        let index = openfader_proto_x32::fx::fx_type_index(slot, fx_type)
            .ok_or_else(|| anyhow::anyhow!("x32: unknown FX type {fx_type:?} for slot {slot}"))?;
        let code = openfader_proto_x32::fx::fx_type_name(slot, index)
            .ok_or_else(|| anyhow::anyhow!("x32: FX type index {index} out of range for slot {slot}"))?;
        let count = openfader_proto_x32::fx::catalogue::param_count(code).ok_or_else(|| {
            anyhow::anyhow!("x32: {code} has no documented parameter count")
        })?;
        let mut values = Vec::with_capacity(params.len());
        for (id, value) in params {
            let param = parse_par_id(id)
                .ok_or_else(|| anyhow::anyhow!("x32: invalid FX parameter {id:?}"))?;
            anyhow::ensure!(
                (param as usize) < count,
                "x32: {id:?} unavailable for {code} ({count} documented params)"
            );
            // Encoded up front (bounds + range validated before any write);
            // the per-param write below re-verifies the live type.
            let arg = openfader_proto_x32::fx::wire::encode_fx_par(code, param + 1, *value)?;
            values.push((param, *value, arg));
        }
        if self.get_fx_type_index(slot).await? != index {
            self.set_fx_type_index(slot, index).await?;
        }
        // Every write takes several reads, so leave out what is already right.
        let reads = values
            .iter()
            .map(|(param, ..)| self.read_fx_par_typed(slot, *param, Some(index)));
        let live = futures::future::join_all(reads).await;
        let mut live = live.into_iter();
        values.retain(|(_, value, _)| !matches!(live.next(), Some(Ok(now)) if now == *value));
        // The recall sets all slots at the same time, and they share its limit.
        let at_once = (self.scene_strips_at_once() / self.fx_slot_count()).max(1);
        let total = values.len();
        let applied = std::sync::atomic::AtomicUsize::new(0);
        let mut writes = Vec::<Vec<crate::side_by_side::Step<'_>>>::with_capacity(total);
        for (param, value, arg) in values {
            let applied = &applied;
            let step: crate::side_by_side::Step<'_> = Box::pin(async move {
                self.write_fx_par_encoded(slot, param, code, index, value, arg).await?;
                applied.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            });
            writes.push(vec![step]);
        }
        let written = crate::side_by_side::side_by_side(writes, at_once).await;
        if let Err(error) = written {
            let applied = applied.into_inner();
            anyhow::bail!(
                "x32: FX slot {slot} {code} recall partial ({applied}/{total} params applied): {error:#}"
            );
        }
        Ok(())
    }
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        // Bare indices are slot-domain ambiguous (28 = GEQ on slots 1..4,
        // DRV on slots 5..8); shared paths must use `fx_type_name_for_slot`.
        // The full-catalogue read keeps legacy global-identity callers
        // (name-keyed maps) resolving every slot 5..8 effect.
        openfader_proto_x32::fx::fx_type_name(1, type_index)
            .or_else(|| openfader_proto_x32::fx::fx_type_name(5, type_index))
    }
    fn fx_type_param_count(&self, _type_index: u8) -> Option<usize> {
        // Bare indices are slot-domain ambiguous; shared paths must use
        // `fx_type_param_count_for_slot`. No global answer is offered.
        None
    }
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        openfader_proto_x32::fx::fx_type_index(1, fx_type)
            .or_else(|| openfader_proto_x32::fx::fx_type_index(5, fx_type))
    }
    fn fx_type_index_for_slot(&self, slot: u8, fx_type: &str) -> Option<u8> {
        openfader_proto_x32::fx::fx_type_index(slot, fx_type)
    }
    fn fx_type_name_for_slot(&self, slot: u8, type_index: u8) -> Option<&'static str> {
        openfader_proto_x32::fx::fx_type_name(slot, type_index)
    }
    fn fx_type_param_count_for_slot(&self, slot: u8, type_index: u8) -> Option<usize> {
        let code = openfader_proto_x32::fx::fx_type_name(slot, type_index)?;
        openfader_proto_x32::fx::catalogue::param_count(code)
    }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        use openfader_proto_x32::fx as xfx;
        let mut out = Vec::new();
        for (slot, table) in [(1u8, xfx::FX_TYPES_1_4), (5u8, xfx::FX_TYPES_5_8)] {
            for (position, name) in table.iter().enumerate() {
                // Full documented catalogue: actual counts, names, wire
                // types, ranges and options from the Effects Parameters
                // tables (no raw-`parNN`-only rows). A unit is empty where
                // it is not known. Defaults are neutral UI midpoints
                // (0.5 continuous, first option), never desk defaults.
                let effect = xfx::catalogue::effect_by_code(name);
                let count = effect
                    .and_then(|e| xfx::catalogue::param_count(e.code))
                    .unwrap_or(0);
                let mut params = Vec::with_capacity(count);
                for par in 1..=count as u8 {
                    let Some(info) = effect
                        .and_then(|e| xfx::catalogue::param_info(e.code, par))
                    else {
                        continue;
                    };
                    let label = xfx::words::param_words(name, par)
                        .unwrap_or_else(|| info.label.clone());
                    let choices = xfx::words::choice_words(info.options.unwrap_or(&[]))
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| crate::protocol::FxChoiceCaps {
                            value: if info.options.unwrap_or(&[]).len() > 1 {
                                i as f32 / (info.options.unwrap_or(&[]).len() - 1) as f32
                            } else {
                                0.0
                            },
                            label,
                        })
                        .collect();
                    let is_enum = info.kind == xfx::catalogue::FxParamKind::Enum;
                    params.push(crate::protocol::FxParamCaps {
                        bank: None,
                        choices,
                        position: None,
                        id: format!("par{par:02}"),
                        native_label: openfader_core::fx::words::native(&info.label, &label),
                        label,
                        unit: info.unit.into(),
                        min: info.min,
                        max: info.max,
                        default: if is_enum { 0.0 } else { 0.5 },
                        scale: if is_enum {
                            "enum".to_string()
                        } else if info.kind == xfx::catalogue::FxParamKind::Log {
                            "log".to_string()
                        } else {
                            "lin".to_string()
                        },
                        whole: false,
                    });
                }
                out.push(crate::protocol::FxTypeCaps {
                    // An effect that is in both tables has the number of the first.
                    number: Some(position as u32 + if slot == 1 { 0 } else { 100 }),
                    tap_target: xfx::catalogue::tap_target(name).map(|par| format!("par{par:02}")),
                    switches: effect.map_or_else(Vec::new, |e| {
                        let switches = xfx::catalogue::switches(e.code).into_iter();
                        switches.map(|par| format!("par{par:02}")).collect()
                    }),
                    slots: ((slot)..(slot + 4)).collect(),
                    id: (*name).to_string(),
                    label: effect.map_or((*name).to_string(), |e| e.full.to_string()),
                    params,
                });
            }
        }
        // Deduplicate names present in both tables (insertable effects),
        // merging their slot lists.
        let mut merged: Vec<crate::protocol::FxTypeCaps> = Vec::new();
        for caps in out {
            if let Some(existing) = merged.iter_mut().find(|e| e.id == caps.id) {
                existing.slots.extend(caps.slots);
                existing.slots.sort_unstable();
                existing.slots.dedup();
            } else {
                merged.push(caps);
            }
        }
        merged
    }

    // ---- Scenes ----
    async fn capture_param_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if !self.param_applicable(strip, param)? {
            return Ok(false);
        }
        if matches!(param, "gain" | "phantom") {
            self.preamp_capture_applicable(strip, param).await
        } else {
            Ok(true)
        }
    }
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::x32_scene_fit::fit(self, DynDriver::name(self), scene, scope, topo).await
    }
    fn scene_route_feeds_preamp(&self, target: &str) -> bool {
        target.is_empty() || x32_routing::feeds_channels(target)
    }
    fn scene_strip_context(&self, kind: StripKind) -> &'static [&'static str] {
        // Tells later whether the channel still plays the same.
        if kind == StripKind::In { &["source"] } else { &[] }
    }
    fn scene_reads_first(&self) -> bool { true }
    fn fades_scene_levels(&self) -> bool { true }
    fn scene_shared_preamp(&self, params: &std::collections::HashMap<String, serde_json::Value>) -> Option<i64> {
        crate::engine::providers::x32_scene_fit::saved_headamp(params)
    }
    /// A long round trip allows more of them, for the same number of packets
    /// per second.
    fn scene_strips_at_once(&self) -> usize { (self.load_window() / 2).clamp(8, 64) }
    fn scene_sources_together(&self) -> bool { true }
    fn scene_route_group<'a>(&self, target: &'a str) -> &'a str { x32_routing::route_group(target) }
    async fn scene_link_state(&self) -> anyhow::Result<Option<openfader_core::link_settings::SceneLinkState>> {
        self.read_scene_link_state().await.map(Some)
    }
    async fn mute_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        openfader_proto_x32::X32Driver::mute_members(self, strip).await
    }
    async fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        openfader_proto_x32::X32Driver::log_scene_writes(self, on).await
    }
    fn scene_links_moved(&self) -> bool { openfader_proto_x32::X32Driver::scene_links_moved(self) }
    fn param_assigns_to(&self, param: &str) -> Option<&'static str> {
        (param == "x32:mono_assign").then_some("mainm")
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param == "source" { return Some("source"); }
        if param == "x32:mono_assign" || param == "x32:mono_level" { return Some("sends_main"); }
        if param == "lr_assign" { return Some("sends_main"); }
        let rest = param.strip_prefix("send")?;
        let (number, _) = rest.split_once('_')?;
        match number.parse::<u16>().ok()? {
            1..=16 => Some("sends_bus"),
            17..=22 => Some("sends_matrix"),
            _ => None,
        }
    }

    // ---- Native library and files ----
    fn scene_file_codec(&self) -> Option<SceneFileCodec> {
        use openfader_proto_x32::scene_file as file;
        Some(SceneFileCodec {
            format: file::FORMAT, label: file::LABEL, extensions: file::EXTENSIONS,
            max_bytes: file::MAX_FILE_BYTES, inspect: file::inspect, preview: file::preview,
            transfers: &[],
        })
    }
    fn scene_file_capture_available(&self) -> bool {
        self.can_capture_scene_file()
    }
    async fn capture_scene_file(
        &self, check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<String> {
        self.capture_scene_text(check).await
    }

    // ---- Recording and soundcheck ----
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let inventory = self.recorder_inventory().await?;
        // Inputs go to the card before the trim. Other banks can be any tap.
        let capture_gains = inventory.capture_sources.iter()
            .map(|source| (source.ends_with(":preamp") || source.ends_with(":input")).then(|| vec!["trim"]))
            .collect();
        Ok(Some(RecorderDescriptor {
            interface_names: inventory.interface_names,
            capture_asio_driver: None,
            capture_channels: inventory.capture_channels, output_channels: inventory.output_channels,
            capture_sources: inventory.capture_sources,
            channel_names: inventory.channel_names,
            capture_strip_ids: inventory.capture_strip_ids,
            capture_gains,
            input_channel_names: inventory.input_channel_names,
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let plan = self.soundcheck_plan().await?;
        let profile = SoundcheckProfile {
            capture_channels: plan.inventory.capture_channels, output_channels: plan.inventory.output_channels,
            capture_sources: plan.inventory.capture_sources,
            output_mapping: plan.output_mapping,
            output_mask: plan.output_mask,
            snapshot_keys: plan.inventory.expected.keys().cloned().collect(),
            route_changes: plan.changes,
            driver_state: serde_json::json!({"expected": plan.inventory.expected}),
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
    fn dyn_gr(&self) -> bool { true }
    fn wants_meter_subscribe(&self) -> bool { true }
});
