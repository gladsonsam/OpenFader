//! X Air/M Air capability projection into the shared engine contracts.
use super::*;
use crate::engine::providers::xair_returns;
use openfader_proto_xair::{input_routing::InputRoute, return_routing};

mod input_link;
mod prepared;

impl_dyn_driver!(openfader_proto_xair::XAirDriver {
    // ---- Identity and connection ----
    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        use openfader_transport::discovery::{probe_addr, PROBE_TABLE};
        let probes = PROBE_TABLE.iter().filter(|s| s.driver == DynDriver::name(self))
            .map(|s| probe_addr(s, ip, budget));
        // Firmware can answer one of the two questions only. Take the first
        // answer instead of waiting for the other until the budget is gone.
        let mut probes: futures::stream::FuturesUnordered<_> = probes.collect();
        while let Some(reply) = futures::StreamExt::next(&mut probes).await {
            if let Some(device) = reply.ok().and_then(|rows| rows.into_iter().next()) {
                return Some(device);
            }
        }
        None
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        openfader_transport::discovery::discover_xair(budget).await.unwrap_or_default()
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
    fn mixer_name_changes(&self) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        Some(self.subscribe_mixer_name_changes())
    }
    fn is_hardware(&self) -> bool {
        true
    }
    fn reports_can_get_lost(&self) -> bool {
        true
    }
    fn probe_table(&self) -> Option<&'static str> {
        Some("xair")
    }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        openfader_proto_xair::XAirDriver::claims_device(id, model)
    }
    fn display_name(&self, model: &str) -> String {
        format!("X-Air {model}")
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_xair::models::ALL.iter();
        models.map(|facts| offline_model(DynDriver::display_name(self, facts.name), facts.name)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let name = openfader_proto_xair::models::facts(model)?.name;
        let model = offline_model(DynDriver::display_name(self, name), name);
        Some((model, Arc::new(Self::planned(name)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_xair::addrs::PORT)
    }
    async fn lock_endpoint(&self, _addr: &str) -> String {
        self.connected_peer().await
    }

    fn setup_actions(&self) -> Vec<openfader_core::setup_action::SetupAction> {
        openfader_proto_xair::XAirDriver::setup_actions(self)
    }
    async fn read_setup(&self, action: &str) -> anyhow::Result<Vec<openfader_core::setup_action::SetupField>> {
        openfader_proto_xair::XAirDriver::read_setup(self, action).await
    }
    async fn prepare_setup(self: Arc<Self>, action: &str, values: &openfader_core::setup_action::Values, check: openfader_core::setup_action::Check<'_>) -> anyhow::Result<Box<dyn openfader_core::setup_action::PreparedSetup>> {
        openfader_proto_xair::XAirDriver::prepare_setup(self, action, values, check).await
    }

    // ---- Polling and readback proof ----
    fn initial_read_timeout(&self) -> std::time::Duration { openfader_transport::session::CONNECT_BURST_TIMEOUT }
    fn concurrent_initial_master_reads(&self) -> bool { true }
    fn needs_hydration(&self) -> bool {
        true
    }
    /// The session never has more than 16 reads unanswered, and scene files
    /// already read the mixer at that rate.
    fn load_inflight(&self) -> usize { 16 }
    fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        openfader_proto_xair::XAirDriver::param_section(self, strip, param)
    }
    async fn read_section(&self, section: &str) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        openfader_proto_xair::XAirDriver::read_section(self, section).await
    }
    fn poll_focus_limit(&self, inflight: usize) -> usize {
        inflight.saturating_sub(1).min(1)
    }
    fn prio_always_armed(&self) -> bool {
        true
    }
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        if matches!(kind, StripKind::In) {
            &["solo"]
        } else {
            &[]
        }
    }
    fn static_extra_rows(&self, topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let mut out = Vec::new();
        for group in 0..4 {
            out.push((group, "_mute_group"));
        }
        for fam in topo {
            if openfader_proto_xair::MEMBER_KINDS.contains(&fam.kind) {
                for strip in fam.first..fam.first + fam.count {
                    for id in ["_mg1", "_mg2", "_mg3", "_mg4"] {
                        out.push((strip as u16, id));
                    }
                }
            }
            if fam.kind == StripKind::In {
                for strip in fam.first..fam.first + fam.count {
                    out.push((strip as u16, "rtnsw"));
                }
            }
        }
        out
    }

    // ---- Strips and parameter catalogue ----
    fn param_read_only(&self, param: &str) -> bool {
        openfader_proto_xair::XAirDriver::param_read_only(self, param)
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::extra_param_families(self, id)
    }
    fn extra_param_strips(&self, id: &str) -> Vec<StripId> {
        openfader_proto_xair::XAirDriver::extra_param_strips(self, id)
    }
    fn swatch_inverted(&self, param: &str, value: f32) -> bool {
        self.strip_swatch_inverted(param, value)
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> {
        self.dynamics_default(param)
    }
    fn param_step(&self, param: &str) -> Option<f32> {
        openfader_proto_xair::XAirDriver::param_step(self, param)
    }
    fn param_grid(&self, param: &str) -> Option<(u16, bool)> {
        self.processor_grid(param)
    }
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        openfader_proto_xair::XAirDriver::fader_grid(self)
    }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> {
        self.send_detents(param)
    }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        Self::param_scopes()
    }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "gain" | "phantom") { &["source"] } else { &[] }
    }
    fn param_readback_equivalent(&self, id: &str, read: &ParamValue, written: &ParamValue) -> Option<bool> {
        self.readback_equivalent(id, read, written)
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.write_param_guarded(strip, param, value, expected).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        if self.route_guarded_params().contains(&param) {
            return self.write_return_trim_guarded(strip, value, expected, check).await;
        }
        self.write_param_guarded_checked(strip, param, value, expected, check).await
    }

    async fn recall_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        if matches!(param, "gain" | "phantom") {
            return self.write_scene_preamp(strip, param, value, expected, check).await;
        }
        self.set_param_guarded_checked(strip, param, value, expected, check).await
    }

    // ---- Levels, mutes and names ----
    fn main_level_profile(&self) -> Option<openfader_core::local_group::MainLevelProfile> {
        openfader_proto_xair::XAirDriver::main_level_profile(self)
    }
    async fn prepare_main_level(
        self: Arc<Self>,
        strips: &[StripId],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMainLevel>> {
        Ok(Box::new(self.review_main_level(strips, check).await?))
    }
    fn guarded_bus_writes(&self) -> bool { true }
    fn fades_scene_levels(&self) -> bool { true }

    // ---- Stereo links ----
    fn input_link_preview(&self) -> bool { self.supports_input_link_review() }
    async fn prepare_input_link(self: Arc<Self>, strip: StripId, linked: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Box<dyn PreparedInputLink>> {
        Ok(Box::new(self.review_input_link(strip, linked, check).await?))
    }
    fn linked_control(&self, param: &str) -> Option<openfader_core::params::LinkedControl> {
        openfader_proto_xair::XAirDriver::linked_control(self, param)
    }
    fn linked_edit_fields(&self, param: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::linked_edit_fields(self, param)
    }
    fn linked_edit_group(&self, param: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::linked_edit_group(self, param)
    }
    fn linked_readbacks(&self, strip: StripId, param: &str) -> Vec<(StripId, String)> {
        openfader_proto_xair::XAirDriver::linked_readbacks(self, strip, param)
    }
    fn current_control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Option<Vec<StripId>>> {
        self.current_output_control_members(strip, param).map(Some)
    }
    async fn renew_members(&self, controls: &[(StripId, &str)]) -> anyhow::Result<()> {
        self.renew_control_members(controls).await
    }
    fn capture_input_links_with_global(&self) -> bool { true }
    fn guarded_link_writes(&self) -> bool { true }

    // ---- Preamps and gain compensation ----
    fn gain_compensation_targets(&self) -> Vec<String> {
        openfader_proto_xair::XAirDriver::gain_compensation_targets(self)
    }
    fn gain_eligibility(&self) -> Option<GainEligibility> {
        Some(GainEligibility {
            field: "trim",
            source_field: "source",
            sources: self.gain_compensation_sources(),
            source_control: self.gain_compensation_control(),
            all_monitors: true,
        })
    }
    fn gain_alternatives(&self) -> Vec<GainEligibility> {
        vec![GainEligibility {
            field: "gain",
            source_field: "source",
            sources: self.gain_compensation_mics(),
            source_control: self.gain_compensation_control(),
            all_monitors: true,
        }]
    }
    async fn prepare_gain_compensation(
        self: Arc<Self>,
        strip: StripId,
        field: Option<&str>,
        all_monitors: bool,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedGainCompensation>> {
        Ok(Box::new(self.review_gain_compensation_field(strip, field, all_monitors, check).await?))
    }
    fn guarded_preamp_writes(&self) -> bool { true }
    fn validate_live_param_context(&self, param: &str, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.validate_gain_sync(param, expected)
    }
    fn live_preamp_guard(&self, param: &str) -> Option<&'static str> {
        if self.route_guarded_params().contains(&param) {
            return Some(return_routing::TRIM_SCOPE);
        }
        self.preamp_guard_field(param)
    }
    async fn write_live_gain(&self, strip: StripId, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<(std::time::Instant, ParamValue)>> {
        Self::write_live_gain(self, strip, value, expected, check).await
    }
    fn expire_preamp_guards(&self) {
        openfader_proto_xair::XAirDriver::expire_preamp_guards(self);
    }
    fn preamp_invalidation_fields(&self, source: bool) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::preamp_invalidation_fields(self, source)
    }
    fn preamp_invalidation_count(&self) -> usize {
        usize::from(openfader_proto_xair::addrs::INPUT_CHANNELS)
    }

    // ---- Channel processing ----
    fn guarded_processor_targets(&self) -> Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>> {
        Some(openfader_proto_xair::XAirDriver::guarded_processor_targets(self))
    }
    fn processor_group_fields(&self) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::processor_group_fields(self)
    }
    async fn prepare_processor_input(
        self: Arc<Self>,
        strip: StripId,
        field: &str,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        Ok(Box::new(self.review_processor_input(strip, field, check).await?))
    }
    fn automix_gain_param(&self) -> Option<&'static str> {
        self.known_model().then_some("xair:automix_gain")
    }
    fn paired_preset_field(&self, field: &str) -> bool {
        openfader_proto_xair::XAirDriver::paired_preset_field(self, field)
    }
    fn paired_channel_guard(&self) -> bool {
        MixerDriver::channel_processing_guard(self)
    }
    async fn paired_input_processor(
        &self,
        members: [StripId; 2],
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, Vec<openfader_core::ParamUpdate>)> {
        openfader_proto_xair::XAirDriver::paired_input_processor(self, members, processor, write, expected, check).await
    }
    fn feedback_eq_available(&self) -> bool {
        MixerDriver::input_processor_guard(self)
    }
    fn feedback_observation(&self, writer: &str) -> Option<openfader_core::AudioSpectrum> {
        self.feedback_measurement(writer)
    }
    fn feedback_gain(
        &self, strip: StripId, bounds: [f32; 2], capture: &serde_json::Value,
    ) -> anyhow::Result<openfader_core::input_processors::FeedbackGain> {
        Self::feedback_gain(self, strip, bounds, capture)
    }
    async fn feedback_gain_checked(
        &self,
        strip: StripId,
        gain: &openfader_core::input_processors::FeedbackGain,
        restore: bool,
        expected: &serde_json::Value,
        check: openfader_core::input_processors::RecallCheck<'_>,
        dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        Self::feedback_gain_checked(self, strip, gain, restore, expected, check, dispatch).await
    }
    async fn observed_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, std::time::Instant)> {
        self.guarded_processor(strip, processor, write, expected, check, None).await
    }

    // ---- Sends and mixes ----
    fn mix_copy_capabilities(&self) -> Option<openfader_core::mix_copy::Capabilities> {
        openfader_proto_xair::XAirDriver::mix_copy_capabilities(self)
    }
    async fn mix_copy_preview(&self, selection: &openfader_core::mix_copy::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::mix_copy::Plan> {
        openfader_proto_xair::XAirDriver::mix_copy_preview(self, selection, check).await
    }
    async fn mix_copy_apply(&self, selection: &openfader_core::mix_copy::Selection, plan: &openfader_core::mix_copy::Plan, mute_destination: bool, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::CopyProgress) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::mix_copy_apply(self, selection, plan, mute_destination, check, progress).await
    }
    fn send_tap_batch_capabilities(&self) -> Option<openfader_core::send_tap_batch::Capabilities> {
        openfader_proto_xair::XAirDriver::send_tap_batch_capabilities(self)
    }
    async fn send_tap_batch_preview(
        &self,
        selection: &openfader_core::send_tap_batch::Selection,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::send_tap_batch::Review> {
        openfader_proto_xair::XAirDriver::send_tap_batch_preview(self, selection, check).await
    }
    async fn send_tap_batch_apply(
        &self,
        selection: &openfader_core::send_tap_batch::Selection,
        review: &openfader_core::send_tap_batch::Review,
        mute_destination: bool,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::send_tap_batch_apply(self, selection, review, mute_destination, check, progress).await
    }
    fn target_mix_capabilities(&self) -> Option<(openfader_core::monitor_group::Capabilities, f32)> {
        openfader_proto_xair::XAirDriver::target_mix_capabilities(self)
    }
    fn target_mix_grid(&self) -> anyhow::Result<Vec<openfader_core::monitor_group::Target>> {
        openfader_proto_xair::XAirDriver::target_mix_grid(self)
    }
    async fn prepare_target_mix(
        self: Arc<Self>,
        selection: &openfader_core::monitor_group::Selection,
        check: openfader_core::mix_copy::Check<'_>,
        deadline: std::time::Instant,
    ) -> anyhow::Result<Box<dyn PreparedTargetMix>> {
        Ok(Box::new(self.review_target_mix(selection, check, deadline).await?))
    }
    fn monitor_group_capabilities(&self) -> Option<openfader_core::monitor_group::Capabilities> {
        openfader_proto_xair::XAirDriver::monitor_group_capabilities(self)
    }
    async fn monitor_group_capture(&self, selection: &openfader_core::monitor_group::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::monitor_group::Capture> {
        openfader_proto_xair::XAirDriver::monitor_group_capture(self, selection, check).await
    }
    async fn monitor_group_move(&self, selection: &openfader_core::monitor_group::Selection, capture: &openfader_core::monitor_group::Capture, step: &openfader_core::monitor_group::Step, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::Progress) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::monitor_group_move(self, selection, capture, step, check, progress).await
    }
    fn send_edit_fields(&self, param: &str) -> Option<&'static [&'static str]> {
        Self::send_edit_fields(self, param)
    }
    fn send_assignment(&self, field: &str, value: &ParamValue, expected: Option<&std::collections::BTreeMap<String, ParamValue>>) -> bool {
        Self::send_assignment(self, field, value, expected)
    }
    fn guarded_send_writes(&self) -> bool { true }
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        self.canonical_send_param(field)
    }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        use openfader_proto_xair::mix::{AUX_SENDS, FX_SENDS};
        let buses = u16::from(AUX_SENDS);
        let mut destination = send_destinations::legacy_send_destination(slot, buses, FX_SENDS.into())?;
        if slot <= buses {
            destination.label = format!("Bus {slot}");
        } else {
            destination.master_key = self.fx_send_master_key(slot);
        }
        Some(destination)
    }
    fn send_mode_control(&self, slot: u16) -> Option<(&'static str, i32, Option<&'static str>)> {
        self.fx_send_master_key(slot).map(|_| ("insert_mode", 0, Some("insert_sel")))
    }
    fn interactive_send_context(&self, strip: StripId, field: &str) -> anyhow::Result<Option<String>> {
        openfader_proto_xair::XAirDriver::interactive_send_context(self, strip, field)
    }

    // ---- Groups ----
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> {
        openfader_proto_xair::XAirDriver::local_group_profile(self)
    }
    async fn local_group_targets(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        openfader_proto_xair::XAirDriver::local_group_targets(self, strips).await
    }
    async fn local_group_pairs(&self, strips: &[StripId]) -> anyhow::Result<Vec<[StripId; 2]>> {
        openfader_proto_xair::XAirDriver::local_group_pairs(self, strips).await
    }
    async fn prepare_paired_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        pairs: &[[StripId; 2]],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(self.review_paired_local_group(strips, pairs, check).await?))
    }
    async fn prepare_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(self.review_local_group(strips, check).await?))
    }
    fn guarded_mute_group_writes(&self) -> bool { true }
    async fn set_guarded_mute_group(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.set_mute_group_checked(row, value, check).await
    }
    async fn set_mute_group_assign_checked(&self, ch: StripId, group: u8, member: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<Vec<ParamUpdate>>> {
        if self.known_model() {
            return self.set_verified_mute_membership(ch, group, member, check).await.map(Some);
        }
        openfader_proto_xair::XAirDriver::set_mute_group_assign_checked(self, ch, group, member, check).await?;
        Ok(None)
    }
    /// Mute-group membership rides the strip `{root}/grp/mute` bitmask
    /// (rig-verified XR18 FW 1.20, 2026-10-20, the driver serves
    /// `get/set_mute_group_assign`, so attach snapshots and the
    /// `MuteGroupAssign` command work). No subgroup leaf exists on X-Air
    /// (subgroups are a DL32S/sim concept), so subgroup assign stays
    /// honestly unsupported.
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, false)
    }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        if !self.known_model() {
            return GroupMutePolicy::default();
        }
        let (mute_groups, dcas) = self.group_mute_overlays();
        GroupMutePolicy {
            mute_groups,
            dcas,
            // Recheck on transitions even if a preference changed in flight.
            refresh_members: &openfader_proto_xair::MEMBER_KINDS,
        }
    }
    fn mute_group_snapshot_supported(&self) -> bool { true }
    fn mute_group_snapshot_applies(&self, kind: StripKind) -> bool {
        openfader_proto_xair::MEMBER_KINDS.contains(&kind)
    }
    async fn snapshot_mute_group_mask(&self, strip: StripId) -> anyhow::Result<u32> {
        openfader_proto_xair::XAirDriver::snapshot_mute_group_mask(self, strip).await
    }
    async fn restore_mute_group_mask(&self, strip: StripId, mask: u32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::restore_mute_group_mask(self, strip, mask, check).await
    }
    async fn restore_mute_group_master(&self, group: u8, muted: bool, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::restore_mute_group_master(self, group, muted, check).await
    }

    // ---- Solo and monitoring ----
    fn monitor_page(&self) -> openfader_core::shared_controls::MonitorPage {
        openfader_proto_xair::monitor_settings::monitor_page()
    }
    async fn set_guarded_solo(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        if row.surface == "exclusive_solo" {
            self.set_exclusive_solo_checked(row, value, writer, epoch, context).await
        } else {
            self.set_manual_solo_checked(row, value, writer, epoch, context).await
        }
    }
    async fn owned_key_listen(&self, writer: &str, epoch: u64) -> Option<openfader_core::destinations::DestinationControl> {
        openfader_proto_xair::XAirDriver::owned_key_listen(self, writer, epoch).await
    }
    async fn set_key_listen_guarded(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.set_key_listen_checked(row, value, writer, epoch, context).await
    }
    async fn set_solo_checked(&self, strip: StripId, soloed: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::set_solo_checked(self, strip, soloed, check).await
    }
    async fn solo_states(&self, _channels: usize) -> anyhow::Result<Vec<(StripId, bool)>> {
        openfader_proto_xair::XAirDriver::solo_states(self).await
    }
    fn live_solo_bank(&self) -> bool {
        true
    }
    // This client path never sends a naked clear or an unchecked strip
    // toggle, even while profile detection or the first bank read is pending.
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("guarded") }

    // ---- Input routing ----
    fn route_guarded_params(&self) -> &'static [&'static str] {
        if self.usb_audio() {
            &[openfader_proto_xair::input::RETURN_TRIM_ID]
        } else {
            &[]
        }
    }
    async fn scene_route_param_context(
        &self, strip: StripId, param: &str, changes: &[SceneRouteChange],
        desired: Option<&serde_json::Value>,
    ) -> anyhow::Result<BTreeMap<String, ParamValue>> {
        anyhow::ensure!(self.route_guarded_params().contains(&param), "unknown guarded source control");
        if let Some(value) = desired {
            let db = value.as_f64().ok_or_else(|| anyhow::anyhow!("invalid stereo return trim"))?;
            anyhow::ensure!(f64::from(db as f32) == db, "invalid stereo return trim precision");
            openfader_proto_xair::input::return_trim_to_wire(db as f32)?;
        }
        xair_returns::trim_context(self, strip, changes).await
    }
    fn patch_set(&self, _strip: StripId, _group: &str, _index: u8) -> anyhow::Result<String> {
        anyhow::bail!("xair: routing patch not supported (insrc is live-silent on FW 1.20)")
    }
    fn patch_clear(&self, _strip: StripId) -> anyhow::Result<()> {
        anyhow::bail!("xair: routing patch not supported (insrc is live-silent on FW 1.20)")
    }
    fn output_destination_ids(&self) -> Vec<String> {
        self.model_facts().map(openfader_proto_xair::output_routing::ids).unwrap_or_default()
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        // Keep both dormant banks and the active selector independently
        // addressable. Input rows are enabled only with guarded dispatch.
        use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
        let mut planes: Vec<_> = self.input_selectors().into_iter().map(|selector| {
            let plane = format!("input/{}", selector.target);
            let groups: Vec<_> = selector.groups.into_iter().map(|g| RoutingGroupCaps {
                key: g.key.into(), label: g.label.into(), count: g.count, options: g.options, mode: selector.mode, unavailable: Vec::new(),
            }).collect();
            let destinations = (0..openfader_proto_xair::addrs::INPUT_CHANNELS).map(|strip| {
                let key = format!("ch/{:02}", strip + 1);
                RoutingDestinationCaps {
                    output: false, id: format!("{plane}/{key}"), key, strip,
                    label: format!("Channel {}", strip + 1), target: selector.target.into(),
                    clearable: selector.clearable, source_groups: groups.clone(),
                }
            }).collect();
            RoutingPlaneCaps { shared_sources: false, source_groups: Vec::new(), key: plane, label: selector.label.into(), destinations, unavailable: None }
        }).collect();
        planes.extend(xair_returns::planes(self));
        planes.extend(crate::engine::providers::xair_routes::outputs(self));
        planes
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        if return_routing::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::source(self, strip, target).await;
        }
        self.input_route(strip).await?.pick(target)
    }
    fn input_patch_requires_guard(&self) -> bool { true }
    fn input_route_guard_matches(&self, target: &str, group: &str, index: u8, guard: &serde_json::Value) -> bool {
        if xair_returns::is_target(target) {
            return self.usb_audio() && xair_returns::guard_matches(target, group, index, guard);
        }
        InputRoute::guard_matches(target, group, index, guard)
    }
    async fn restore_coupled_inputs(
        &self,
        routes: &std::collections::BTreeMap<u16, Vec<SceneRouteChange>>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<u16>> {
        if self.known_model() {
            return crate::engine::providers::xair_routes::restore_inputs(self, routes, check).await;
        }
        Ok(Vec::new())
    }
    fn selector_change(&self, expected: crate::engine::selector_session::InputRouteSelectors, desired: crate::engine::selector_session::InputRouteSelectors) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        crate::engine::providers::xair_routes::selector_change(expected, desired)
    }
    async fn input_route_guard(&self, strip: StripId) -> anyhow::Result<Option<serde_json::Value>> {
        if return_routing::is_strip(strip) {
            return Ok(Some(return_routing::guard(strip, self.return_review(strip).await?)));
        }
        if self.known_model() {
            return Ok(Some(self.input_review(strip).await?.guard("bank")));
        }
        Ok(Some(self.input_route(strip).await?.to_json()))
    }
    async fn input_routes_bulk(&self) -> Option<std::collections::HashMap<(u16, String), (String, serde_json::Value)>> {
        if self.known_model() {
            let mut out = crate::engine::providers::xair_routes::reviewed_inputs(self).await;
            xair_returns::read_bulk(self, &mut out).await;
            return Some(out);
        }
        let reads = futures::future::join_all((0..openfader_proto_xair::addrs::INPUT_CHANNELS).map(|i| self.input_route(StripId(i)))).await;
        let mut out = std::collections::HashMap::new();
        for (i, result) in reads.into_iter().enumerate() {
            let Ok(route) = result else { continue };
            for (target, pick) in route.picks().into_iter().flatten() {
                out.insert((i as u16, target.into()), (pick, route.to_json()));
            }
        }
        xair_returns::read_bulk(self, &mut out).await;
        Some(out)
    }
    async fn patch_target_guarded(&self, strip: StripId, target: &str, source: Option<(&str, u8)>, guard: Option<&serde_json::Value>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<RoutingPatch> {
        let guard = guard.ok_or_else(|| anyhow::anyhow!("xair: input routing requires a captured route"))?;
        if return_routing::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::patch(self, strip, target, source, guard, check).await;
        }
        let expected = InputRoute::from_json(guard, "xair: invalid captured input route")?;
        let desired = expected.with_pick(target, source)?;
        if self.known_model() {
            self.write_input_review(strip, target, desired, guard, check).await?;
        } else {
            self.set_input_route_guarded(strip, expected, desired, check).await?;
        }
        Ok(RoutingPatch { label: desired.pick(target)?, param: None })
    }

    // ---- Output routing and processing ----
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context).await
    }

    // ---- FX ----
    fn guarded_insert_fields(&self) -> &'static [&'static str] {
        if self.known_model() { &["insert_on", "insert_sel"] } else { &[] }
    }
    /// Single-query param read with a known effect index (connect burst /
    /// poller fast path): skips the per-param `/fx/N/type` re-query.
    async fn get_fx_param_with_type(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        openfader_proto_xair::XAirDriver::get_fx_param_with_type(self, slot, param, effect).await
    }
    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::Numbered
    }
    fn fx_slot_count(&self) -> usize {
        usize::from(openfader_proto_xair::fx::SLOT_MAX)
    }
    fn fx_return_strips(&self, slot: u8) -> Vec<String> {
        self.fx_return_targets().filter(|(at, _)| *at == slot).map(|(_, key)| key).collect()
    }
    fn fx_control_target(&self, slot: u8) -> Option<String> {
        self.fx_slot_target(slot)
    }
    fn guarded_fx_parameters(&self) -> bool { self.known_model() }
    fn expire_fx_guards(&self) {
        openfader_proto_xair::XAirDriver::expire_fx_guards(self);
    }
    async fn repair_fx_slot(&self, slot: u8) -> bool {
        openfader_proto_xair::XAirDriver::repair_fx_slot(self, slot).await
    }
    fn fx_edit_view(&self, slot: u8, epoch: u64) -> Option<openfader_core::fx::edit::View> {
        self.fx_parameter_view(slot, epoch)
    }
    fn fx_edit_members(&self, slot: u8) -> Option<Vec<String>> {
        self.fx_parameter_members(slot)
    }
    async fn fx_edit(
        &self,
        edit: &openfader_core::fx::edit::Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        self.edit_fx_parameter(edit, check).await
    }
    async fn fx_preset_write(
        &self,
        edit: &openfader_core::fx::edit::Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        before_send: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        self.edit_fx_parameter_checked(edit, check, before_send).await
    }
    async fn fx_replace(
        &self,
        edit: &openfader_core::fx::edit::Replace,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<u64> {
        self.replace_fx_algorithm(edit, check).await
    }
    async fn load_fx_slot(
        &self,
        seen: &openfader_core::fx::edit::Slot,
        values: Option<&openfader_core::fx::FxPresetValues>,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::load_fx_slot(self, seen, values, check).await
    }
    fn fx_insert_supported(&self) -> bool { self.known_model() }
    async fn get_fx_insert(&self, slot: u8) -> anyhow::Result<bool> {
        openfader_proto_xair::XAirDriver::get_fx_insert(self, slot).await
    }
    async fn set_fx_insert(&self, slot: u8, enabled: bool) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::set_fx_insert(self, slot, enabled).await
    }
    /// Desk-native type select (`/fx/N/type`, rig-verified 2026-10-19):
    /// resolve the caps-advertised name (short code `id` like `HALL`/`VRM`
    /// or full display `label` like `Hall Reverb`, same `proto-xair`
    /// effect table behind `caps.fx`) to the firmware index, then write
    /// it. Unknown names bail locally, never hitting the desk.
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let index = DynDriver::fx_type_index_of(self, fx_type)
            .ok_or_else(|| anyhow::anyhow!("unknown fx type {fx_type:?}"))?;
        openfader_proto_xair::XAirDriver::set_fx_type(self, slot, index).await
    }
    /// Live effect-type read (`/fx/N/type`): the desk answers queries
    /// here with an int `0..=60`; unreadable slots stay `None` (honest
    /// placeholders, never guessed).
    async fn fx_type_index(&self, slot: u8) -> Option<u8> {
        self.get_fx_type(slot).await.ok()
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        // Numbered pars only (design ids have no verified mapping).
        let idx = parse_par_id(id).ok_or_else(|| {
            anyhow::anyhow!("{id:?} has no xair mapping (use par01..par64; UNVERIFIED-ON-RIG)")
        })?;
        self.set_fx_param_checked(slot, idx, value, None).await
    }
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        _on: bool,
        _bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        self.apply_fx_row(slot, fx_type, params).await
    }
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        openfader_proto_xair::fx::fx_effect_name(type_index)
    }
    fn fx_type_param_count(&self, type_index: u8) -> Option<usize> {
        openfader_proto_xair::fx::fx_param_count(type_index).map(|n| n as usize)
    }
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        openfader_proto_xair::fx::fx_effect_index(fx_type)
    }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        use openfader_proto_xair::fx as xfx;
        let mut out = Vec::new();
        for index in 0..=xfx::FX_TYPE_MAX {
            let Some(code) = xfx::fx_effect_name(index) else {
                continue;
            };
            let label = xfx::fx_effect_full_name(index).unwrap_or(code);
            let mut params = Vec::new();
            for par in 1..=xfx::PARAM_COUNT as u8 {
                let Some(def) = xfx::fx_param_def(index, par) else {
                    continue;
                };
                let Some(default) = xfx::fx_default_value(index, par) else {
                    continue;
                };
                let position = xfx::fx_position_def(index, par);
                let label = xfx::fx_param_words(index, par).expect("definition checked above");
                let native_label = xfx::fx_param_label(index, par)
                    .and_then(|name| openfader_core::fx::words::native(&name, &label));
                let options = def.options.unwrap_or(&[]);
                let choices: Vec<_> = xfx::fx_choice_words(options).into_iter().enumerate()
                    .map(|(i, label)| crate::protocol::FxChoiceCaps {
                        value: if options.len() > 1 { i as f32 / (options.len() - 1) as f32 } else { 0.0 },
                        label,
                    }).collect();
                params.push(crate::protocol::FxParamCaps {
                    bank: xfx::fx_editor_bank(index, par).map(str::to_owned),
                    choices,
                    position: position.map(|p| crate::protocol::FxPositionCaps {
                        steps: p.steps,
                        curve: if p.logarithmic { crate::protocol::FxPositionCurve::Log } else { crate::protocol::FxPositionCurve::Linear },
                        precision: p.precision,
                        format: p.format.map(str::to_owned),
                    }),
                    id: format!("par{par:02}"),
                    label,
                    native_label,
                    unit: position.and_then(|p| p.unit).unwrap_or(def.unit).to_string(),
                    min: position.map_or(0.0, |h| h.min),
                    max: position.map_or(1.0, |h| h.max),
                    default,
                    scale: if position.is_some() { "xair_positions" } else { "normalized" }.to_string(),
                    whole: false,
                });
            }
            let tap_target = xfx::fx_tap_target(index)
                .map(|target| target.par)
                .or_else(|| self.known_model().then(|| xfx::fx_tap_speed(index)).flatten())
                .map(|par| format!("par{par:02}"))
                .filter(|id| params.iter().any(|p| {
                    p.id == *id && p.choices.is_empty() && p.position.as_ref().is_some_and(|s| s.steps > 0)
                        && p.min.is_finite() && p.max.is_finite() && p.min > 0.0 && p.min < p.max
                }));
            out.push(crate::protocol::FxTypeCaps {
                number: self.known_model().then_some(u32::from(index)),
                tap_target,
                switches: xfx::fx_switches(index).into_iter()
                    .map(|par| format!("par{par:02}"))
                    .filter(|id| params.iter().any(|p| p.id == *id))
                    .collect(),
                    slots: Vec::new(),
                id: code.to_string(),
                label: label.to_string(),
                params,
            });
        }
        out
    }

    // ---- Layer actions and mix drafts ----
    fn mix_draft_connection(&self) -> Option<u64> {
        openfader_proto_xair::XAirDriver::mix_draft_connection(self)
    }
    fn mix_draft_revision(&self, strip: StripId) -> Option<u64> {
        openfader_proto_xair::XAirDriver::mix_draft_revision(self, strip)
    }
    async fn mix_draft_input(
        &self,
        strip: StripId,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> Result<openfader_core::layer_action::DraftInput, &'static str> {
        openfader_proto_xair::XAirDriver::mix_draft_input(self, strip, check).await
    }
    async fn prepare_mix_draft(
        self: Arc<Self>,
        rows: &[(StripId, openfader_core::layer_action::DraftInput)],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMixDraft>> {
        Ok(Box::new(self.review_mix_draft(rows, check).await?))
    }
    fn layer_actions_available(&self) -> bool {
        openfader_proto_xair::XAirDriver::layer_actions_available(self)
    }
    fn layer_action_target(&self, strip: StripId) -> bool {
        openfader_proto_xair::XAirDriver::layer_action_target(self, strip)
    }
    fn layer_level_presets(&self, strip: StripId) -> Vec<openfader_core::layer_action::Number> {
        openfader_proto_xair::XAirDriver::layer_level_presets(self, strip)
    }
    async fn independent_layer_inputs(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        openfader_proto_xair::XAirDriver::independent_layer_inputs(self, strips).await
    }
    fn scene_controls_available(&self) -> bool {
        openfader_proto_xair::XAirDriver::layer_actions_available(self)
    }
    fn layer_remap_available(&self) -> bool {
        openfader_proto_xair::XAirDriver::layer_actions_available(self)
    }
    async fn layer_remap_scope(&self, strip: StripId) -> anyhow::Result<openfader_core::layer_action::SceneInput> {
        openfader_proto_xair::XAirDriver::layer_remap_scope(self, strip).await
    }
    async fn layer_scene_links(&self, strips: &[StripId], saved: &openfader_core::link_settings::StereoLinkSettings) -> anyhow::Result<openfader_core::layer_action::SceneLinks> {
        openfader_proto_xair::XAirDriver::layer_scene_links(self, strips, saved).await
    }
    fn layer_scene_number(&self, field: openfader_core::layer_action::Control, value: f32) -> Option<openfader_core::layer_action::Number> {
        openfader_proto_xair::XAirDriver::layer_scene_number(self, field, value)
    }
    async fn layer_controls(&self, fields: &[openfader_core::layer_action::Control], strips: &[StripId], scene: Option<&[openfader_core::layer_action::SceneInput]>, step: Option<openfader_core::layer_action::Step<'_>>, check: openfader_core::layer_action::Check<'_>) -> anyhow::Result<Vec<openfader_core::layer_action::Readback>> {
        openfader_proto_xair::XAirDriver::layer_controls(self, fields, strips, scene, step, check).await
    }

    // ---- Scenes ----
    fn scene_membership_fields(&self) -> Option<&'static [&'static str]> {
        openfader_proto_xair::XAirDriver::scene_membership_fields(self)
    }
    async fn review_scene_memberships(
        &self,
        fields: &BTreeMap<(u16, String), bool>,
        mutes: &BTreeMap<u16, u32>,
        settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
    ) -> anyhow::Result<Box<dyn SceneMemberships + '_>> {
        Ok(Box::new(self.review_memberships(fields, mutes, settings, inputs).await?))
    }
    async fn review_scene_inserts(
        &self,
        requested: &BTreeMap<(u16, String), ParamValue>,
        settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
        rack: &[crate::engine::StoredFx],
    ) -> anyhow::Result<SceneInsertReview> {
        let mut slots = BTreeMap::new();
        for row in rack {
            let (effect, _) = openfader_proto_xair::scene_parameters(&row.fx_type, &row.params)?;
            let mode = row.insert.as_ref().filter(|i| i.provider == DynDriver::name(self)).map(|i| i.enabled);
            anyhow::ensure!(slots.insert(row.slot, (effect, mode)).is_none(), "Duplicate FX slot");
        }
        let (strips, rack) = self.review_scene_insert_block(requested, settings, inputs, &slots).await?;
        Ok(SceneInsertReview { strips, rack })
    }
    fn guarded_scene_fx(&self) -> bool {
        self.known_model()
    }
    async fn scene_link_state(&self) -> anyhow::Result<Option<openfader_core::link_settings::SceneLinkState>> {
        if !self.known_model() {
            return Ok(None);
        }
        self.read_scene_link_state().await.map(Some)
    }
    async fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::log_scene_writes(self, on).await
    }
    fn scene_links_moved(&self) -> bool {
        openfader_proto_xair::XAirDriver::scene_links_moved(self)
    }
    async fn scene_setting_taken(&self, strip: StripId, param: &str) -> bool {
        openfader_proto_xair::XAirDriver::scene_setting_taken(self, strip, param).await
    }
    async fn confirm_scene_writes(&self, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Vec<(Option<StripId>, String)>> {
        openfader_proto_xair::XAirDriver::confirm_scene_writes(self, check).await
    }
    async fn apply_reviewed_scene_fx(
        &self,
        row: &crate::engine::StoredFx,
        guard: &openfader_core::destinations::DestinationControl,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let (effect, values) = openfader_proto_xair::scene_parameters(&row.fx_type, &row.params)?;
        let mode = row.insert.as_ref().filter(|i| i.provider == DynDriver::name(self)).map(|i| i.enabled);
        self.apply_scene_fx(row.slot, effect, &values, mode, guard, check).await
    }
    fn scene_strip_context(&self, kind: StripKind) -> &'static [&'static str] {
        // USB and Off have no physical preamp, but their selector set must
        // still match a separately observed active source during capture.
        if self.known_model() && kind == StripKind::In { &["source"] } else { &[] }
    }
    async fn capture_param_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if matches!(param, "gain" | "phantom") { self.preamp_capture_applicable(strip, param).await } else { Ok(true) }
    }
    fn scene_param_inert(&self, params: &std::collections::HashMap<String, serde_json::Value>, param: &str) -> bool {
        self.saved_param_inert(param, |tap| params.get(tap).and_then(serde_json::Value::as_f64))
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        use openfader_proto_xair::mix::{AUX_SENDS, FX_SENDS};
        if param == openfader_proto_xair::input::RETURN_TRIM_ID { return Some("input"); }
        send_destinations::legacy_recall_group(param, AUX_SENDS.into(), FX_SENDS.into())
    }
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::xair_scene_fit::fit(self, DynDriver::name(self), scene, scope, topo).await
    }
    fn scene_input_routes(&self, routing: &[crate::engine::StoredRoute], strips: &[crate::engine::StoredStrip], topo: &[openfader_core::StripFamily]) -> anyhow::Result<Option<std::collections::BTreeMap<u16, Vec<SceneRouteChange>>>> {
        crate::engine::providers::xair_routes::scene_input_routes(self, routing, strips, topo)
    }
    fn scene_input_route_target(&self, target: &str) -> bool {
        matches!(target, "analog" | "usb" | "bank") || xair_returns::is_target(target)
    }

    // ---- Native library and files ----
    fn scene_file_codec(&self) -> Option<SceneFileCodec> {
        use openfader_proto_xair::scene_file as file;
        Some(SceneFileCodec {
            format: file::FORMAT, label: file::LABEL, extensions: file::EXTENSIONS,
            max_bytes: file::MAX_FILE_BYTES, inspect: file::inspect, preview: file::preview,
            transfers: &[SceneFileTransfer {
                source_format: file::channel::FORMAT, preview: file::transfer::to_scene,
            }],
        })
    }
    fn offline_scene_codecs(&self) -> &'static [SceneFileCodec] {
        use openfader_proto_xair::scene_file::{self as file, channel};
        &[SceneFileCodec {
            format: channel::FORMAT, label: channel::LABEL, extensions: channel::EXTENSIONS,
            max_bytes: file::MAX_FILE_BYTES, inspect: channel::inspect, preview: channel::preview,
            transfers: &[SceneFileTransfer {
                source_format: file::FORMAT, preview: file::transfer::to_preset,
            }],
        }]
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
        use openfader_proto_xair::soundcheck_profile::USB_CHANNELS;
        let inventory = self.recorder_inventory().await?;
        Ok(Some(RecorderDescriptor {
            interface_names: vec![inventory.interface_name],
            capture_asio_driver: None,
            capture_channels: USB_CHANNELS,
            output_channels: USB_CHANNELS,
            capture_sources: inventory.capture_sources,
            channel_names: vec![String::new(); usize::from(USB_CHANNELS)],
            capture_strip_ids: inventory.capture_strip_ids,
            // The trim belongs to the USB returns. Preamp signals pass none.
            capture_gains: vec![Some(Vec::new()); usize::from(USB_CHANNELS)],
            input_channel_names: BTreeMap::new(),
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        use openfader_proto_xair::soundcheck_profile::USB_CHANNELS;
        let plan = self.soundcheck_plan().await?;
        let profile = SoundcheckProfile {
            capture_channels: USB_CHANNELS, output_channels: USB_CHANNELS,
            capture_sources: plan.capture_sources, output_mapping: plan.output_mapping,
            output_mask: plan.output_mask, route_changes: plan.route_changes,
            snapshot_keys: plan.snapshot_keys, driver_state: plan.driver_state,
        };
        profile.validate()?;
        Ok(Some(profile))
    }
    async fn check_soundcheck_playback(&self, state: &mut serde_json::Value, fresh: bool) -> anyhow::Result<()> {
        self.verify_soundcheck_playback(state, fresh).await
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        openfader_proto_xair::XAirDriver::soundcheck_route_read(self, key, state, check).await
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        openfader_proto_xair::XAirDriver::soundcheck_route_write(self, key, state, expected, desired, check).await
    }
    async fn soundcheck_readback(&self) -> anyhow::Result<Option<serde_json::Value>> { Ok(Some(openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?)) }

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
    fn feedback_spectrum_eligible(&self, frame: &openfader_core::AudioSpectrum) -> bool {
        Self::feedback_spectrum_eligible(self, frame)
    }
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        let sample = self.fx_return_sample();
        self.fx_return_targets()
            .enumerate()
            .map(|(i, (slot, key))| {
                let label = format!("FX Return {slot}");
                let level = sample.map(|(_, pairs)| pairs[i][0].max(pairs[i][1]));
                (slot, FxReturnMeter { key, label, level })
            })
            .collect()
    }
    fn dyn_gr(&self) -> bool {
        true
    }
    fn wants_meter_subscribe(&self) -> bool {
        true
    }
});
