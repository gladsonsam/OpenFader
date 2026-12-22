//! X Air/M Air capability projection into the shared engine contracts.
use super::{selectors::*, *};
use crate::engine::providers::xair_returns;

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
    fn mixer_name_changes(&self) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        Some(self.subscribe_mixer_name_changes())
    }
    fn is_hardware(&self) -> bool {
        true
    }
    fn probe_table(&self) -> Option<&'static str> {
        Some("xair")
    }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        let m = model.to_lowercase();
        id.starts_with("xair-") || m.contains("x-air")
            || openfader_proto_xair::models::facts(model).is_some()
    }
    fn display_name(&self, model: &str) -> String {
        format!("X-Air {model}")
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_xair::addrs::PORT)
    }
    async fn lock_endpoint(&self, _addr: &str) -> String {
        self.connected_peer().await
    }

    // ---- Polling and readback proof ----
    fn initial_read_timeout(&self) -> std::time::Duration { openfader_transport::session::CONNECT_BURST_TIMEOUT }
    fn concurrent_initial_master_reads(&self) -> bool { true }
    fn needs_hydration(&self) -> bool {
        true
    }
    fn poll_focus_limit(&self, inflight: usize) -> usize {
        inflight.saturating_sub(1).min(1)
    }
    fn poll_visible_take(&self, rest: usize) -> usize {
        rest.min(1)
    }
    fn poll_bg_share(&self, inflight: usize, tick: u64, remaining: usize) -> usize {
        if inflight > 1 || tick.is_multiple_of(inflight.max(2) as u64) {
            1.min(remaining)
        } else {
            0
        }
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
            if matches!(
                fam.kind,
                StripKind::In | StripKind::Ret | StripKind::Bus | StripKind::FxSnd
            ) {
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
        // The bool loses the distinction between groups X and Y; snapshots
        // capture and restore the group enum instead. The source label is
        // derived from multiple desk fields and is not a routing write.
        // Older scenes hold USB trims for mixers without USB audio.
        if self.known_model() && !self.usb_audio()
            && matches!(param, "trim" | openfader_proto_xair::input::RETURN_TRIM_ID) {
            return true;
        }
        // FX sends have no subgroup. The desk answers, but there is nothing to restore.
        if self.known_model() && matches!(param, "send7_grpon" | "send8_grpon" | "send9_grpon" | "send10_grpon") {
            return true;
        }
        matches!(param, "automix_on" | "source" | "xair:automix_gain" | "xair:preamp_state" | "xair:input_stage" | "usbreturn")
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
        use openfader_proto_xair::input::{RETURN_TRIM_ID, RETURN_TRIM_STEP_DB};
        if !self.known_model() {
            return None;
        }
        match param {
            RETURN_TRIM_ID | "trim" => Some(RETURN_TRIM_STEP_DB),
            "gain" => Some(openfader_proto_xair::headamp::GAIN_STEP_DB),
            "automix_weight" => Some(openfader_proto_xair::automix::AUTOMIX_WEIGHT_STEP),
            _ => None,
        }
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
        match (read, written) {
            (ParamValue::Float(a), ParamValue::Float(b)) => self.strip_fader_matches(id, *a, *b)
                .or_else(|| self.strip_pan_matches(id, *a, *b))
                .or_else(|| self.send_level_matches(id, *a, *b))
                .or_else(|| self.processor_matches(id, *a, *b)),
            _ => None,
        }
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        anyhow::ensure!(param != "link", "Review the stereo pair before changing its link");
        if matches!(param, "gain" | "phantom") {
            return self.write_active_preamp_guarded(strip, param, value, expected).await;
        }
        xair_expect(self, strip, expected, "Input source changed; reopen the control.").await?;
        MixerDriver::set_param(self, strip, param, value).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        anyhow::ensure!(param != "link", "Review the stereo pair before changing its link");
        if matches!(param, "gain" | "phantom") {
            return self.write_active_preamp_guarded_checked(strip, param, value, expected, check).await;
        }
        if self.route_guarded_params().contains(&param) {
            return xair_returns::write_trim(self, strip, value, expected, check).await;
        }
        if self.input_stage_guard(param).is_some() {
            return self.write_input_stage_checked(strip, param, value, expected, check).await;
        }
        // A scene has no reviewed view of a bus pair. Its write below still
        // checks every member.
        let recalled = expected.is_empty() && self.current_bus_control_members(strip)?.is_some();
        if !recalled && !self.linked_edit_fields(param).is_empty() {
            return self.write_linked_edit_checked(strip, param, value, expected, check).await;
        }
        if matches!(param, "fader" | "mute") && (self.current_bus_control_members(strip)?.is_some()
            || self.fx_master_slot(strip).is_some()
            || (self.known_model() && strip.0 < openfader_proto_xair::addrs::INPUT_CHANNELS)) {
            for (id, wanted) in expected {
                anyhow::ensure!(MixerDriver::get_param(self, strip, id).await? == *wanted, "Control changed; reopen the control.");
            }
            return self.set_surface_checked(strip, param, value, check).await;
        }
        if self.current_bus_control_members(strip)?.is_some() {
            xair_expect(self, strip, expected, "Control changed; reopen the control.").await?;
            return self.set_bus_param_checked(strip, param, value, check).await;
        }
        if param.starts_with("send") {
            let explicit = self.extra_param_strips(param).contains(&strip);
            if self.known_model() && !explicit {
                let fields = self.send_edit_fields(param);
                anyhow::ensure!(fields.is_some() || !param.ends_with("_grpon"), "No subgroup on this send");
                if fields.is_some_and(|f| !f.is_empty() || expected.contains_key("epoch")
                    || param.ends_with("_pan")) {
                    return self.write_send_edit_checked(strip, param, value, expected, check).await;
                }
            }
            let mut prior = None;
            for (id, wanted) in expected {
                if id == param && explicit {
                    let ParamValue::Float(value) = wanted else {
                        anyhow::bail!("Expected a numeric send value");
                    };
                    prior = Some(*value);
                    continue;
                }
                anyhow::ensure!(MixerDriver::get_param(self, strip, id).await? == *wanted, "Input source changed; reopen the control.");
            }
            return self.set_send_checked_at(strip, param, value, prior, check).await;
        }
        check(&[strip])?;
        self.set_param_guarded(strip, param, value, expected).await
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
        if matches!(param, "gain" | "phantom") {
            return self.known_model().then_some("xair:preamp_state");
        }
        if self.route_guarded_params().contains(&param) {
            return Some(xair_returns::TRIM_SCOPE);
        }
        self.input_stage_guard(param)
    }
    async fn write_live_gain(&self, strip: StripId, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<(std::time::Instant, ParamValue)>> {
        Self::write_live_gain(self, strip, value, expected, check).await
    }
    fn expire_preamp_guards(&self) {
        openfader_proto_xair::XAirDriver::expire_preamp_guards(self);
    }
    fn preamp_invalidation_fields(&self, source: bool) -> &'static [&'static str] {
        if self.known_model() {
            if source {
                return &["source", "xair:preamp_state", "xair:input_stage", "gain", "phantom", "usbreturn"];
            }
            return &["gain", "phantom", "xair:preamp_state"];
        }
        if source { &["source", "xair:preamp_state", "gain", "phantom"] } else { &["gain", "phantom"] }
    }
    fn preamp_invalidation_count(&self) -> usize { 16 }

    // ---- Channel processing ----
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
            refresh_members: &[StripKind::In, StripKind::Ret, StripKind::Bus, StripKind::FxSnd],
        }
    }
    fn mute_group_snapshot_supported(&self) -> bool { true }
    fn mute_group_snapshot_applies(&self, kind: StripKind) -> bool {
        matches!(kind, StripKind::In | StripKind::Ret | StripKind::Bus | StripKind::FxSnd)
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
    /// Live solo bank in one query (connect-burst fan-out): 1 query, not 16.
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        let _ = channels;
        openfader_proto_xair::XAirDriver::solo_bank(self).await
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
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        // Keep both dormant banks and the active selector independently
        // addressable. Input rows are enabled only with guarded dispatch.
        use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
        // The group keys are stored in scenes. Only the labels follow the model.
        use openfader_proto_xair::input::source_label;
        let model = self.model_facts();
        let names = |sources: std::ops::Range<i32>| -> Vec<String> {
            sources.map(|n| source_label(model, 0, n)).collect()
        };
        let sockets = model.map_or(16, |m| usize::from(m.inputs));
        let mic = if model.is_some_and(|m| m.mic_preamps < m.inputs) { "Input" } else { "Mic" };
        let aux = if model.is_some_and(|m| !m.aux_input()) { "USB player" } else { "Aux" };
        let mut selectors = vec![("analog", "Analog", true, vec![("Mic", mic, sockets), ("Aux", aux, 2)])];
        if !self.known_model() || self.usb_audio() {
            selectors.push(("usb", "USB return", false, vec![("USB", "USB", 18)]));
            selectors.push(("bank", "Input mode", false, vec![("Bank", "Input mode", 2)]));
        }
        let mut input = Vec::new();
        for (target, label, clearable, groups) in selectors {
            let plane = format!("input/{target}");
            let destinations = (0..16_u16).map(|strip| {
                let key = format!("ch/{:02}", strip + 1);
                RoutingDestinationCaps { output: false, id: format!("{plane}/{key}"), key, strip, label: format!("Channel {}", strip + 1), target: target.into(), clearable,
                    source_groups: groups.iter().map(|(key, label, count)| RoutingGroupCaps { key: (*key).into(), label: (*label).into(), count: *count,
                        options: match *key {
                            "Bank" => vec!["Analog".into(), "USB".into()],
                            "Mic" if model.is_some() => names(0..*count as i32),
                            "Aux" => names(16..18),
                            _ => Vec::new(),
                        },
                        mode: target == "bank",
                    }).collect() }
            }).collect();
            input.push(RoutingPlaneCaps { key: plane, label: label.into(), destinations });
        }
        input.extend(xair_returns::planes(self));
        input.extend(crate::engine::providers::xair_routes::outputs(self));
        input
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        if xair_returns::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::source(self, strip, target).await;
        }
        let route = self.input_route(strip).await?;
        match target {
            "analog" => xair_analog_label(route.analog).ok_or_else(|| anyhow::anyhow!("xair: invalid analog source")),
            "usb" => Ok(format!("USB {}", route.usb + 1)),
            "bank" => Ok(format!("Bank {}", route.bank + 1)),
            _ => anyhow::bail!("xair: invalid input routing target"),
        }
    }
    fn input_patch_requires_guard(&self) -> bool { true }
    fn input_route_guard_matches(&self, target: &str, group: &str, index: u8, guard: &serde_json::Value) -> bool {
        if xair_returns::is_target(target) {
            return self.usb_audio() && xair_returns::guard_matches(target, group, index, guard);
        }
        let value = match target {
            "analog" => guard.get("analog").and_then(serde_json::Value::as_i64).map(|n| match n {
                0..=15 => ("Mic", n + 1), 16..=17 => ("Aux", n - 15), 18 => ("", 0), _ => ("?", -1),
            }),
            "usb" => guard.get("usb").and_then(serde_json::Value::as_i64).map(|n| ("USB", n + 1)),
            "bank" => guard.get("bank").and_then(serde_json::Value::as_i64).map(|n| ("Bank", n + 1)),
            _ => None,
        };
        value == Some((group, i64::from(index)))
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
    fn selector_pair_valid(&self, left: u16) -> bool { left < 16 && left.is_multiple_of(2) }
    async fn input_route_guard(&self, strip: StripId) -> anyhow::Result<Option<serde_json::Value>> {
        if xair_returns::is_strip(strip) {
            return Ok(Some(xair_returns::guard(strip, self.return_review(strip).await?)));
        }
        if self.known_model() {
            return Ok(Some(self.input_review(strip).await?.guard("bank")));
        }
        Ok(Some(xair_route_json(&self.input_route(strip).await?)))
    }
    async fn input_routes_bulk(&self) -> Option<std::collections::HashMap<(u16, String), (String, serde_json::Value)>> {
        if self.known_model() {
            let mut out = crate::engine::providers::xair_routes::reviewed_inputs(self).await;
            xair_returns::read_bulk(self, &mut out).await;
            return Some(out);
        }
        let reads = futures::future::join_all((0..16_u16).map(|i| self.input_route(StripId(i)))).await;
        let mut out = std::collections::HashMap::new();
        for (i, result) in reads.into_iter().enumerate() {
            let Ok(route) = result else { continue };
            let guard = xair_route_json(&route);
            let Some(analog) = xair_analog_label(route.analog) else { continue };
            out.insert((i as u16, "analog".into()), (analog, guard.clone()));
            out.insert((i as u16, "usb".into()), (format!("USB {}", route.usb + 1), guard.clone()));
            out.insert((i as u16, "bank".into()), (format!("Bank {}", route.bank + 1), guard));
        }
        xair_returns::read_bulk(self, &mut out).await;
        Some(out)
    }
    async fn patch_target_guarded(&self, strip: StripId, target: &str, source: Option<(&str, u8)>, guard: Option<&serde_json::Value>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<RoutingPatch> {
        let guard = guard.ok_or_else(|| anyhow::anyhow!("xair: input routing requires a captured route"))?;
        if xair_returns::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::patch(self, strip, target, source, guard, check).await;
        }
        let expected = xair_route_from_json(guard, "xair: invalid captured input route")?;
        let mut desired = expected;
        let label = match (target, source) {
            ("analog", None) => { desired.analog = 18; "-".to_string() },
            ("analog", Some(("Mic", n @ 1..=16))) => { desired.analog = i32::from(n) - 1; format!("Mic {n}") },
            ("analog", Some(("Aux", n @ 1..=2))) => { desired.analog = i32::from(n) + 15; format!("Aux {n}") },
            ("usb", Some(("USB", n @ 1..=18))) => { desired.usb = i32::from(n) - 1; format!("USB {n}") },
            ("bank", Some(("Bank", n @ 1..=2))) => { desired.bank = i32::from(n) - 1; format!("Bank {n}") },
            _ => anyhow::bail!("xair: invalid input route"),
        };
        if self.known_model() {
            self.write_input_review(strip, target, desired, guard, check).await?;
        } else {
            self.set_input_route_guarded(strip, expected, desired, check).await?;
        }
        Ok(RoutingPatch { label, param: None })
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
        let (effect, values) = xair_scene_parameters(self, fx_type, params)?;
        if self.get_fx_type(slot).await? != effect {
            self.set_fx_type(slot, effect).await?;
            let mut confirmed = false;
            for _ in 0..20 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if self.get_fx_type(slot).await? == effect {
                    confirmed = true;
                    break;
                }
            }
            anyhow::ensure!(confirmed, "xair: FX {slot} type change unconfirmed; parameters were not sent");
        }
        for (idx, value) in values {
            self.set_fx_param_checked(slot, idx, value, Some(effect)).await?;
        }
        Ok(())
    }
    async fn fx_push(
        &self,
        strip: u8,
        param: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let Some(idx) = parse_par_id(param) else {
            anyhow::bail!("fx push id {param:?} has no xair mapping")
        };
        let serde_json::Value::Number(n) = value else {
            anyhow::bail!("fx push value must be a number")
        };
        let value = n.as_f64().ok_or_else(|| anyhow::anyhow!("invalid FX push value"))? as f32;
        self.set_fx_param_checked(strip, idx, value, None).await
    }
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        openfader_proto_xair::fx::fx_effect_name(type_index)
    }
    fn fx_type_param_count(&self, type_index: u8) -> Option<usize> {
        openfader_proto_xair::fx::fx_param_count(type_index).map(|n| n as usize)
    }
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        (0..=openfader_proto_xair::fx::FX_TYPE_MAX).find(|&index| {
            openfader_proto_xair::fx::fx_effect_name(index) == Some(fx_type)
                || openfader_proto_xair::fx::fx_effect_full_name(index) == Some(fx_type)
        })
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
                let mut label = position.and_then(|p| p.registered_label).unwrap_or(def.label).to_string();
                if let Some(bank) = def.bank {
                    if position.is_none() || !label.ends_with(bank) {
                        label.push(' ');
                        label.push_str(bank);
                    }
                }
                if def.inferred && position.is_none() {
                    label.push('?');
                }
                let options = def.options.unwrap_or(&[]);
                let choices: Vec<_> = options.iter().enumerate()
                    .map(|(i, label)| crate::protocol::FxChoiceCaps {
                        value: if options.len() > 1 { i as f32 / (options.len() - 1) as f32 } else { 0.0 },
                        label: (*label).to_string(),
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
                    unit: position.and_then(|p| p.unit).unwrap_or(def.unit).to_string(),
                    min: position.map_or(0.0, |h| h.min),
                    max: position.map_or(1.0, |h| h.max),
                    default,
                    scale: if position.is_some() { "xair_positions" } else { "normalized" }.to_string(),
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
                tap_target,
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
            let (effect, _) = xair_scene_parameters(self, &row.fx_type, &row.params)?;
            let mode = row.insert.as_ref().filter(|i| i.provider == DynDriver::name(self)).map(|i| i.enabled);
            anyhow::ensure!(slots.insert(row.slot, (effect, mode)).is_none(), "Duplicate FX slot");
        }
        let (strips, rack) = self.review_scene_insert_block(requested, settings, inputs, &slots).await?;
        Ok(SceneInsertReview { strips, rack })
    }
    fn guarded_scene_fx(&self) -> bool {
        self.known_model()
    }
    async fn apply_reviewed_scene_fx(
        &self,
        row: &crate::engine::StoredFx,
        guard: &openfader_core::destinations::DestinationControl,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let (effect, values) = xair_scene_parameters(self, &row.fx_type, &row.params)?;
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
        if self.send_pan_inert(param) {
            return true;
        }
        // The subgroup switch works only while the send tap is Sub Group.
        param.strip_suffix("_grpon").is_some_and(|send| {
            params.get(&format!("{send}_tap")).and_then(serde_json::Value::as_f64)
                != Some(f64::from(openfader_proto_xair::mix::TAP_MAX))
        })
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        (param == openfader_proto_xair::input::RETURN_TRIM_ID).then_some("input")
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
        let readback = openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?;
        let mut tracks: Vec<Vec<u16>> = vec![Vec::new(); 18];
        for (strip, route) in readback["inputs"].as_array().unwrap().iter().enumerate() {
            if route["bank"] == 0 {
                for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                    if send["source"] == route["analog"] && send["tap"] == 0 { tracks[track].push(strip as u16); }
                }
            }
        }
        if readback["aux_bank"] == 0 {
            for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                if send["tap"] == 0 && matches!(send["source"].as_i64(), Some(16 | 17)) { tracks[track].push(35); }
            }
        }
        for ids in &mut tracks { ids.sort_unstable(); }
        Ok(Some(RecorderDescriptor {
            // The provider checks the actual reported model before using this layout.
            interface_names: vec![readback["model"].as_str().unwrap().into()],
            capture_asio_driver: None,
            capture_channels: 18,
            output_channels: 18,
            capture_sources: readback["sends"].as_array().unwrap().iter().map(|s| format!("xair/{}/usb-send/source/{}/tap/{}", readback["model"].as_str().unwrap(), s["source"].as_i64().unwrap(), s["tap"].as_i64().unwrap())).collect(),
            channel_names: vec![String::new(); tracks.len()],
            capture_strip_ids: tracks,
            input_channel_names: BTreeMap::new(),
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let readback = openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?;
        let (preflight, mut driver_state) = openfader_proto_xair::soundcheck_profile::playback_preflight(&readback)?;
        self.require_soundcheck_isolation(&driver_state)?;
        driver_state["sends"] = readback["sends"].clone();
        driver_state["aux"] = serde_json::json!([readback["aux_usb_pair"], readback["aux_bank"]]);
        let profile = SoundcheckProfile { capture_channels: 18, output_channels: 18,
            capture_sources: readback["sends"].as_array().unwrap().iter().map(|s| format!("xair/{}/usb-send/source/{}/tap/0", readback["model"].as_str().unwrap(), s["source"].as_i64().unwrap())).collect(),
            output_mapping: preflight.output_mapping,
            output_mask: preflight.output_mask.to_vec(), route_changes: preflight.plan, snapshot_keys: preflight.keys, driver_state };
        profile.validate()?;
        Ok(Some(profile))
    }
    async fn check_soundcheck_playback(&self, state: &mut serde_json::Value, fresh: bool) -> anyhow::Result<()> {
        self.verify_soundcheck_playback(state, fresh).await
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        if let Some(rest) = key.strip_prefix("usb_send/") {
            let (slot, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("Invalid USB capture key"))?;
            let slot: usize = slot.parse()?;
            check(&[])?;
            let value = self.soundcheck_usb_selector(slot, field).await?;
            if !state.is_null() { anyhow::ensure!(state["sends"][slot][field].as_i64() == Some(i64::from(value)), "USB capture routing changed"); }
            check(&[])?;
            return Ok(value);
        }
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field { "usb_pair" => 0, "bank" => 1, _ => anyhow::bail!("Unknown aux selector") };
            check(&[StripId(35)])?;
            let route = self.soundcheck_aux_route().await?;
            check(&[StripId(35)])?;
            if !state.is_null() { anyhow::ensure!(state["aux"] == serde_json::json!(route), "Aux routing changed"); }
            return Ok(route[index]);
        }
        if key.starts_with("return/") {
            check(&[])?;
            let value = self.soundcheck_return_read(key, state).await?;
            check(&[])?;
            return Ok(value);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(left < 16 && left.is_multiple_of(2), "invalid pair");
            let members = [StripId(left), StripId(left + 1)];
            check(&members)?;
            let linked = matches!(MixerDriver::get_param(self, members[0], "link").await?, ParamValue::Bool(true));
            check(&members)?;
            if !state.is_null() { anyhow::ensure!(state["links"][usize::from(left / 2)].as_bool() == Some(linked), "input link changed"); }
            if field == "link" { return Ok(i32::from(linked)); }
            anyhow::ensure!(field == "bank" && linked, "input pair link changed");
            let a = self.input_route(members[0]).await?; check(&members)?;
            let b = self.input_route(members[1]).await?; check(&members)?;
            soundcheck_guard(state, left, [a.analog,a.usb,a.bank])?;
            soundcheck_guard(state, left + 1, [b.analog,b.usb,b.bank])?;
            anyhow::ensure!(a.bank == b.bank, "unequal pair banks");
            return Ok(a.bank);
        }
        let (channel,index) = soundcheck_key(key, 18)?;
        check(&[StripId(channel)])?;
        let route = self.input_route(StripId(channel)).await?;
        check(&[StripId(channel)])?;
        let route = [route.analog,route.usb,route.bank];
        soundcheck_guard(state, channel, route)?;
        Ok(route[index])
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        check(&[])?;
        self.guard_soundcheck_dependencies(state).await?;
        check(&[])?;
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field { "usb_pair" => 0, "bank" => 1, _ => anyhow::bail!("Unknown aux selector") };
            check(&[StripId(35)])?;
            let route = self.soundcheck_aux_route().await?;
            anyhow::ensure!((state.is_null() || state["aux"] == serde_json::json!(route)) && route[index] == expected, "Aux routing conflict");
            let actual = self.soundcheck_aux_write(route, index, desired, check).await?;
            let mut next = state.clone();
            if !next.is_null() { next["aux"] = serde_json::json!(actual); }
            return Ok(next);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(field == "bank" && left < 16 && left.is_multiple_of(2), "invalid pair");
            anyhow::ensure!(DynDriver::soundcheck_route_read(self, key, state, check).await? == expected, "routing conflict");
            let members = [StripId(left), StripId(left + 1)];
            let a = self.input_route(members[0]).await?; check(&members)?;
            let b = self.input_route(members[1]).await?; check(&members)?;
            soundcheck_guard(state, left, [a.analog,a.usb,a.bank])?;
            soundcheck_guard(state, left + 1, [b.analog,b.usb,b.bank])?;
            anyhow::ensure!(a.bank == expected && b.bank == expected, "routing conflict");
            let guarded = |ids: &[StripId]| {
                check(ids)?;
                if !state.is_null() && desired == 1 {
                    self.require_soundcheck_isolation(state)?;
                }
                Ok(())
            };
            self.set_linked_input_bank_guarded(members[0], [a,b], desired, &guarded).await?;
            check(&members)?;
            let updated = soundcheck_update(state, left, [a.analog,a.usb,desired]);
            return Ok(soundcheck_update(&updated, left + 1, [b.analog,b.usb,desired]));
        }
        let (channel,index) = soundcheck_key(key, 18)?;
        let member = StripId(channel); check(&[member])?;
        anyhow::ensure!(state.is_null() || state["live"][channel.to_string()].is_null(),
            "Reserved live USB inputs cannot be changed by playback");
        let route = self.input_route(member).await?; check(&[member])?;
        let values = [route.analog,route.usb,route.bank];
        soundcheck_guard(state, channel, values)?;
        anyhow::ensure!(values[index] == expected, "routing conflict");
        let mut next = route;
        match index { 0 => next.analog = desired, 1 => next.usb = desired, _ => next.bank = desired };
        let guarded = |ids: &[StripId]| {
            check(ids)?;
            // Closing playback must remain possible after an observed
            // reversal. Recovery uses the journal's physical values.
            if !state.is_null() && ((index == 2 && desired == 1) || (index == 1 && desired == route.analog)) {
                self.require_soundcheck_isolation(state)?;
            }
            Ok(())
        };
        self.set_input_route_guarded(member, route, next, &guarded).await?;
        check(&[member])?;
        let actual = self.input_route(member).await?; check(&[member])?;
        anyhow::ensure!(actual == next, "selector readback mismatch");
        Ok(soundcheck_update(state, channel, [next.analog,next.usb,next.bank]))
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

fn xair_scene_parameters(
    driver: &openfader_proto_xair::XAirDriver,
    fx_type: &str,
    params: &BTreeMap<String, f32>,
) -> anyhow::Result<(u8, Vec<(u8, f32)>)> {
    let effect = DynDriver::fx_type_index_of(driver, fx_type)
        .ok_or_else(|| anyhow::anyhow!("xair: unknown FX type {fx_type:?}"))?;
    let mut values = BTreeMap::new();
    for (id, value) in params {
        let idx =
            parse_par_id(id).ok_or_else(|| anyhow::anyhow!("xair: invalid FX parameter {id:?}"))?;
        openfader_proto_xair::fx::check_value(*value)?;
        anyhow::ensure!(
            openfader_proto_xair::fx::fx_param_def(effect, idx + 1).is_some(),
            "xair: {id} unavailable for {fx_type}"
        );
        anyhow::ensure!(
            values.insert(idx, *value).is_none(),
            "Duplicate FX parameter"
        );
    }
    Ok((effect, values.into_iter().collect()))
}

fn xair_route_json(route: &openfader_proto_xair::input_routing::InputRoute) -> serde_json::Value {
    route_json([route.analog, route.usb, route.bank])
}

fn xair_route_from_json(
    value: &serde_json::Value,
    error: &str,
) -> anyhow::Result<openfader_proto_xair::input_routing::InputRoute> {
    let field = |key: &str| -> anyhow::Result<i32> {
        Ok(i32::try_from(
            value[key]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("{error}"))?,
        )?)
    };
    Ok(openfader_proto_xair::input_routing::InputRoute {
        analog: field("analog")?,
        usb: field("usb")?,
        bank: field("bank")?,
    })
}

/// X-Air analog selector label (`0..=15` mic, `16..=17` aux, `18` off).
fn xair_analog_label(analog: i32) -> Option<String> {
    match analog {
        0..=15 => Some(format!("Mic {}", analog + 1)),
        16..=17 => Some(format!("Aux {}", analog - 15)),
        18 => Some("-".to_string()),
        _ => None,
    }
}

/// Reject a write when any stored companion field no longer matches the desk.
async fn xair_expect(
    driver: &openfader_proto_xair::XAirDriver,
    strip: StripId,
    expected: &BTreeMap<String, ParamValue>,
    message: &str,
) -> anyhow::Result<()> {
    for (id, wanted) in expected {
        anyhow::ensure!(
            MixerDriver::get_param(driver, strip, id).await? == *wanted,
            "{message}"
        );
    }
    Ok(())
}
