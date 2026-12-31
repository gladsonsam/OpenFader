//! DL32S capability projection into the shared engine contracts.
use super::*;

impl_dyn_driver!(openfader_proto_dl32s::Dl32sDriver {
    // ---- Identity and connection ----
    async fn diagnostics(&self, offset: usize, limit: usize) -> anyhow::Result<serde_json::Value> {
        self.read_diagnostics(offset, limit).await
    }
    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        let name = openfader_transport::mackie::identify(ip, budget).await.ok()?;
        Some(openfader_transport::discovery::DiscoveredDevice {
            driver: DynDriver::name(self),
            addr: SocketAddr::new(ip, openfader_transport::mackie::DEFAULT_PORT),
            model: "Mackie DL series".into(),
            raw: name,
        })
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        // No captured DL broadcast protocol yet. Search bounded directly
        // attached subnets with protocol identification, never an OUI guess.
        openfader_transport::discovery::discover_local(budget, |ip, wait| self.identify(ip, wait)).await
    }
    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String {
        if device.raw.trim().is_empty() { "Mackie DL mixer".into() } else { device.raw.clone() }
    }
    fn connection_ended(&self) -> bool {
        Self::connection_ended(self)
    }
    fn silent_for(&self) -> std::time::Duration {
        Self::silent_for(self)
    }
    async fn control_health(&self) -> anyhow::Result<()> {
        self.check_control_health().await
    }
    fn is_hardware(&self) -> bool {
        true
    }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        let m = model.to_lowercase();
        id.starts_with("dl32s-") || m.contains("dl32s") || m.contains("dl ")
    }

    async fn mute_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        MixerDriver::control_members(self, strip, "mute").await
    }

    // ---- Polling and readback proof ----
    /// DL32S `get_param` reads the same push cache its writes populate and
    /// the desk never echoes own writes: no readback can confirm a write.
    /// Post-write echoes stay `accepted` (see
    /// [`DynDriver::readback_confirms_writes`]).
    fn readback_confirms_writes(&self) -> bool {
        false
    }
    fn poll_inflight(&self) -> usize {
        // Mackie correlated request/response: no concurrency headroom.
        1
    }
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        if matches!(kind, StripKind::In) { &["solo"] } else { &[] }
    }

    // ---- Strips and parameter catalogue ----
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { openfader_proto_dl32s::strips::scopes() }

    // ---- Local scenes ----
    async fn capture_param_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        self.capture_applicable(strip, param).await
    }

    // ---- Parameter reads and writes ----
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        // A gain belongs to the preamp that the channel uses.
        if matches!(param, "gain" | "phantom") { &["source_a", "source_b", "source_select"] } else { &[] }
    }
    fn param_dependents(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "source_a" | "source_b" | "source_select") { &["gain", "phantom"] } else { &[] }
    }
    async fn get_param_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if matches!(param, "gain" | "phantom") { self.preamp_display(strip, param).await }
        else { MixerDriver::get_param(self, strip, param).await }
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.set_preamp_guarded(strip, param, value, expected).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str,
        value: ParamValue, expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        if param.starts_with("send") || param.strip_prefix("sub").is_some_and(|n| n.parse::<u16>().is_ok()) {
            // Native lane resolves and rechecks the actual source members and
            // stable output authority immediately before socket dispatch.
            for (id, wanted) in expected {
                anyhow::ensure!(self.get_param_display(strip, id).await? == *wanted,
                    "Input source changed; reopen the control");
            }
            self.input_set_param_guarded(strip, param, value, check).await
        } else {
            check(&[strip])?;
            self.set_preamp_guarded(strip, param, value, expected).await
        }
    }

    // ---- Sends and mixes ----
    fn guarded_send_writes(&self) -> bool { true }
    fn fades_scene_levels(&self) -> bool { true }
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        let canonical = self.canonical_output_send_field(field);
        if canonical == field { std::borrow::Cow::Borrowed(field) }
        else { std::borrow::Cow::Owned(canonical) }
    }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        send_destinations::legacy_send_destination(slot, 8, 4)
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if matches!(param, "source_a" | "source_b" | "source_select") { return Some("source"); }
        send_destinations::legacy_recall_group(param, 8, 4)
    }

    // ---- Groups ----
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, true)
    }
    /// Desk-proven mute-group master (see [`DynDriver::get_mute_group_verified`]):
    /// withholds own-write-pending masters so `read_param` can never launder
    /// our own write as poll proof. Display paths keep the inclusive getter.
    async fn get_mute_group_verified(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_verified(group as u32 + 1).await
    }
    /// Desk-proven mute-group assign (see [`DynDriver::get_mute_group_assign_verified`]).
    async fn get_mute_group_assign_verified(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_assign_verified(ch, group).await
    }

    // ---- Solo and monitoring ----
    async fn get_solo_verified(&self, strip: StripId) -> anyhow::Result<bool> {
        self.get_solo_verified(strip).await
    }
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        // Never turn a missing/pending word into a confirmed Solo OFF.
        let mut bank = Vec::with_capacity(channels);
        for ch in 0..channels as u16 {
            bank.push(self.get_solo_verified(StripId(ch)).await?);
        }
        Ok(bank)
    }
    fn live_solo_bank(&self) -> bool { true }
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("advertised") }

    // ---- Input routing ----
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        vec![RoutingGroup { key: "Mic", label: "Mic Pre", count: 32 },
             RoutingGroup { key: "USB", label: "USB", count: 32 },
             RoutingGroup { key: "Osc", label: "Oscillator", count: 1 }]
    }
    fn routing_control(&self, target: &str) -> &str {
        match target { "a" => "source_a", "b" => "source_b", _ => "source" }
    }
    fn output_destination_ids(&self) -> Vec<String> {
        // Every output exists on every model this driver serves.
        static IDS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        IDS.get_or_init(|| crate::drivers::routing::output_ids(DynDriver::routing_planes(self))).clone()
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let mut planes = routing::input_planes(self);
        planes.extend(routing::output_planes(openfader_proto_dl32s::output_routing::planes()));
        planes
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        vec![RoutingTarget { key: "a", label: "A", clearable: true },
             RoutingTarget { key: "b", label: "B", clearable: true }]
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        let raw = self.input_source_display(strip, target).await?;
        let (group, index) = match raw {
            0 => return Ok("-".to_string()),
            17000 => ("Osc", 1),
            v @ 1000..=1031 => ("Mic", v - 999),
            v @ 2000..=2031 => ("USB", v - 1999),
            _ => anyhow::bail!("dl32s: unlabelled source ID {raw}"),
        };
        Ok(format!("{group} {index}"))
    }
    async fn patch_target_set(&self, strip: StripId, target: &str, group: &str, index: u8) -> anyhow::Result<RoutingPatch> {
        let leaf = match target { "a" => "source_a", "b" => "source_b", _ => anyhow::bail!("dl32s: choose routing target A or B") };
        let raw = match (group, index) {
            ("Mic", 1..=32) => 999 + u32::from(index),
            ("USB", 1..=32) => 1999 + u32::from(index),
            ("Osc", 1) => 17000,
            _ => anyhow::bail!("dl32s: invalid source socket {group:?}/{index}"),
        };
        MixerDriver::set_param(self, strip, leaf, ParamValue::Float(raw as f32)).await?;
        Ok(RoutingPatch { label: format!("{group} {index}"), param: Some((leaf, ParamValue::Float(raw as f32))) })
    }
    async fn patch_target_clear(&self, strip: StripId, target: &str) -> anyhow::Result<RoutingPatch> {
        let leaf = match target { "a" => "source_a", "b" => "source_b", _ => anyhow::bail!("dl32s: choose routing target A or B") };
        MixerDriver::set_param(self, strip, leaf, ParamValue::Float(0.0)).await?;
        Ok(RoutingPatch { label: "-".to_string(), param: Some((leaf, ParamValue::Float(0.0))) })
    }
    fn routing_param_ids(&self) -> &'static [&'static str] { &["source_a", "source_b"] }
    fn routing_strip_kind(&self, kind: StripKind) -> bool { matches!(kind, StripKind::In | StripKind::Ret) }

    // ---- Output routing and processing ----
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context).await
    }

    // ---- Monitoring ----
    fn monitor_page(&self) -> openfader_core::shared_controls::MonitorPage {
        openfader_proto_dl32s::monitor_page()
    }

    // ---- Recording and soundcheck ----
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let mapping = self.recorder_capture_mapping().await?;
        Ok(Some(RecorderDescriptor {
            interface_names: vec!["DL32S".into()],
            // Mackie's USB driver v5.70.0 registers this ASIO display name
            // across its supported devices. Require the DL32S layout as well.
            capture_asio_driver: Some("Mackie ASIO Driver"),
            capture_channels: openfader_proto_dl32s::output_routing::USB_SEND_COUNT,
            output_channels: openfader_proto_dl32s::output_routing::USB_SEND_COUNT,
            channel_names: mapping.source_labels,
            capture_sources: mapping.capture_sources,
            capture_strip_ids: mapping.strip_ids,
            capture_gains: mapping.gains,
            input_channel_names: BTreeMap::new(),
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let p = openfader_proto_dl32s::Dl32sDriver::soundcheck_profile(self).await?;
        let profile = SoundcheckProfile { capture_channels: 32, output_channels: 32,
            capture_sources: p.capture_sources, output_mapping: p.output_mapping,
            output_mask: p.output_mask, route_changes: p.changes,
            snapshot_keys: p.keys, driver_state: p.state };
        profile.validate()?;
        Ok(Some(profile))
    }
    fn routes_inserts(&self) -> bool { true }
    async fn insert_route(&self, capture: usize, taken: &[usize]) -> anyhow::Result<InsertRoute> {
        let (output, changes, driver_state) = self.insert_plan(capture, taken).await?;
        Ok(InsertRoute { output, changes, driver_state })
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        self.soundcheck_route_read(key, state, check).await
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        self.soundcheck_route_write(key, state, expected, desired, check).await
    }
});
