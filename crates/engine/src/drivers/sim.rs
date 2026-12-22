//! Simulator projection into the shared engine contracts.
use super::*;
use openfader_core::soundcheck_selectors;

impl_dyn_driver!(openfader_sim::SimDriver {
    // ---- Identity and connection ----
    async fn reported_sample_rate(&self) -> Option<u32> { Some(crate::engine::DESK_SAMPLE_RATE) }
    fn probe_table(&self) -> Option<&'static str> {
        // The sim-backed relay has no desks of its own: probe with the
        // xair table, the only broadcast table so far.
        Some("xair")
    }

    // ---- Polling and readback proof ----
    fn retains_offline_edits(&self) -> bool { true }

    // ---- Strips and parameter catalogue ----
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { openfader_sim::strip_schema::scopes() }

    // ---- Sends and mixes ----
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        match slot {
            11 | 12 => send_destinations::legacy_send_destination(slot - 4, 8, 0),
            _ => send_destinations::legacy_send_destination(slot, 6, 4),
        }
    }
    fn send_access_master(&self, dest: &SendDestination) -> Option<String> {
        dest.key.strip_prefix("fx/").map(|index| format!("fxsnd/{index}"))
    }

    // ---- Groups ----
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, true)
    }
    /// In-memory bulk snapshots behind the engine's attach fast path
    /// (one lock each instead of ~1000 serial awaits; identical content).
    fn sub_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        Some(self.bulk_sub_assign())
    }
    fn mg_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        Some(self.bulk_mg_assign())
    }

    // ---- Solo and monitoring ----
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> {
        Some(self.bulk_solos())
    }
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("advertised") }

    // ---- Input routing ----
    fn patch_set(&self, strip: StripId, group: &str, index: u8) -> anyhow::Result<String> {
        self.set_patch(strip, group, index)
    }
    fn patch_clear(&self, strip: StripId) -> anyhow::Result<()> {
        self.clear_patch(strip)
    }
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        openfader_sim::SIM_PATCH_GROUPS
            .iter()
            .map(|(key, label, count)| RoutingGroup {
                key,
                label,
                count: *count,
            })
            .collect()
    }
    fn output_destination_ids(&self) -> Vec<String> {
        // Every output exists on every model this driver serves.
        static IDS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        IDS.get_or_init(|| crate::drivers::routing::output_ids(DynDriver::routing_planes(self))).clone()
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let mut planes = routing::input_planes(self);
        planes.extend(routing::output_planes(openfader_sim::output_routing::planes()));
        planes
    }
    fn selector_change(&self, expected: crate::engine::selector_session::InputRouteSelectors, desired: crate::engine::selector_session::InputRouteSelectors) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        crate::engine::providers::xair_routes::selector_change(expected, desired)
    }
    fn selector_pair_valid(&self, left: u16) -> bool { left < 16 && left.is_multiple_of(2) }
    async fn input_route_guard(&self, strip: StripId) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(Some(soundcheck_selectors::route_json(self.selector_read(strip.0)?)))
    }
    async fn patch_target_guarded(&self, strip: StripId, target: &str, source: Option<(&str, u8)>, guard: Option<&serde_json::Value>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<RoutingPatch> {
        let guard = guard.ok_or_else(|| anyhow::anyhow!("missing route guard"))?;
        let field = |name| -> anyhow::Result<i32> { Ok(i32::try_from(guard[name].as_i64().ok_or_else(|| anyhow::anyhow!("invalid route guard"))?)?) };
        let expected = [field("analog")?, field("usb")?, field("bank")?];
        let mut desired = expected;
        let (index, value) = match (target, source) {
            ("analog", None) => (0, 18),
            ("analog", Some(("Mic", n @ 1..=16))) => (0, i32::from(n) - 1),
            ("analog", Some(("Aux", n @ 1..=2))) => (0, i32::from(n) + 15),
            ("usb", Some(("USB", n @ 1..=18))) => (1, i32::from(n) - 1),
            ("bank", Some(("Bank", n @ 1..=2))) => (2, i32::from(n) - 1),
            _ => anyhow::bail!("invalid selector"),
        };
        desired[index] = value;
        self.selector_write(strip.0, expected, desired, check)?;
        Ok(RoutingPatch { label: value.to_string(), param: None })
    }
    fn source_bulk(&self) -> Option<std::collections::HashMap<u16, String>> {
        Some(self.bulk_sources())
    }
    fn routing_strip_kind(&self, kind: StripKind) -> bool { kind == StripKind::In || kind == openfader_sim::strip_schema::RETURN_KIND }

    // ---- Output routing and processing ----
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context)
    }

    // ---- FX ----
    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::Design
    }
    fn fx_slot_count(&self) -> usize {
        openfader_sim::SIM_FX_SLOTS
    }
    fn fx_snapshot(&self) -> Vec<FxSlotView> {
        self.fx_slots()
            .into_iter()
            .map(|s| FxSlotView {
                fx_type: s.fx_type,
                on: s.on,
                bypass: s.bypass,
                params: s.params,
            })
            .collect()
    }
    fn fx_get_type(&self, slot: u8) -> anyhow::Result<String> {
        self.get_fx_type(slot)
    }
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        self.set_fx_type(slot, fx_type)
    }
    fn fx_set_on(&self, slot: u8, on: bool) -> anyhow::Result<()> {
        self.set_fx_on(slot, on)
    }
    fn fx_set_bypass(&self, slot: u8, bypass: bool) -> anyhow::Result<()> {
        self.set_fx_bypass(slot, bypass)
    }
    fn fx_get_param_by_id(&self, slot: u8, id: &str) -> anyhow::Result<f32> {
        self.get_fx_param(slot, id)
    }
    fn fx_set_param_by_id(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        self.set_fx_param(slot, id, value)
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        self.set_fx_param(slot, id, value)
    }
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        on: bool,
        bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        // Type first (resets params to defaults), then values.
        let cur = self.get_fx_type(slot).unwrap_or_default();
        if cur != fx_type {
            self.set_fx_type(slot, fx_type)?;
        }
        self.set_fx_on(slot, on)?;
        self.set_fx_bypass(slot, bypass)?;
        let mut ids: Vec<&String> = params.keys().collect();
        ids.sort();
        for id in ids {
            self.set_fx_param(slot, id, params[id])?;
        }
        Ok(())
    }
    async fn fx_push(
        &self,
        strip: u8,
        param: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        match param {
            "type" => {
                let serde_json::Value::String(t) = value else {
                    anyhow::bail!("fx type push value must be a string")
                };
                self.set_fx_type(strip, t)
            }
            "on" => {
                let serde_json::Value::Bool(b) = value else {
                    anyhow::bail!("fx on push value must be a bool")
                };
                self.set_fx_on(strip, *b)
            }
            "bypass" => {
                let serde_json::Value::Bool(b) = value else {
                    anyhow::bail!("fx bypass push value must be a bool")
                };
                self.set_fx_bypass(strip, *b)
            }
            _ => {
                let serde_json::Value::Number(n) = value else {
                    anyhow::bail!("fx push value must be a number")
                };
                self.set_fx_param(strip, param, n.as_f64().unwrap_or(0.0) as f32)
            }
        }
    }

    // ---- Scenes ----
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if openfader_sim::strip_schema::bus_send(param) || param.starts_with("aux") {
            return Some("sends_bus");
        }
        if param.starts_with("fx") { return Some("sends_fx"); }
        None
    }

    // ---- Recording and soundcheck ----
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let profile = self.soundcheck_profile().await?.ok_or_else(|| anyhow::anyhow!("simulation profile unavailable"))?;
        let mut names = vec![String::new(); usize::from(profile.capture_channels)];
        for strip in MixerDriver::snapshot(self).await?.strips {
            if strip.id.0 < profile.capture_channels {
                let [analog, _, bank] = self.selector_read(strip.id.0)?;
                if bank == 0 {
                    if let Some(name) = names.get_mut(analog as usize) { *name = strip.name; }
                }
            }
        }
        Ok(Some(RecorderDescriptor {
            // Explicit simulation-only interface labels, including the existing
            // generic multichannel backend fixture; never a hardware fallback.
            interface_names: vec!["OpenFader simulation fixture".into(), "generic".into()],
            capture_asio_driver: None,
            capture_channels: profile.capture_channels,
            output_channels: profile.output_channels,
            capture_sources: profile.capture_sources.clone(),
            channel_names: names,
            capture_strip_ids: Vec::new(),
            input_channel_names: BTreeMap::new(),
        }))
    }
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let count = openfader_sim::SIM_TOPOLOGY.iter().find(|f| f.kind == StripKind::In)
            .ok_or_else(|| anyhow::anyhow!("missing simulator input topology"))?.count;
        let count = u16::try_from(count)?;
        let mut mask = vec![false; usize::from(count)];
        let mut changes = Vec::new();
        let mut keys = Vec::new();
        let mut expected = serde_json::Map::new();
        for channel in 0..count {
            let [analog, usb, bank] = self.selector_read(channel)?;
            if bank == 0 && (0..i32::from(count)).contains(&analog) {
                mask[analog as usize] = true;
                changes.push((format!("input/{channel}/usb"), analog));
                changes.push((format!("input/{channel}/bank"), 1));
                keys.extend(["analog", "usb", "bank"].map(|key| format!("input/{channel}/{key}")));
                expected.insert(channel.to_string(), soundcheck_selectors::route_json([analog, usb, bank]));
            }
        }
        let output_mapping = mask.iter().enumerate().map(|(lane, enabled)| enabled.then_some(lane)).collect();
        let profile = SoundcheckProfile { capture_channels: count, capture_sources: (0..count).map(|lane| format!("sim:physical/{lane}:raw")).collect(), output_mapping, output_channels: count, output_mask: mask, route_changes: changes, snapshot_keys: keys, driver_state: serde_json::json!({"expected": expected, "links": []}) };
        profile.validate()?;
        Ok(Some(profile))
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        let (channel, index) = soundcheck_selectors::parse_key(key, 32)?;
        check(&[StripId(channel)])?;
        let route = self.selector_read(channel)?;
        check(&[StripId(channel)])?;
        soundcheck_selectors::guard(state, channel, route)?;
        Ok(route[index])
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        let (channel, index) = soundcheck_selectors::parse_key(key, 32)?;
        check(&[StripId(channel)])?;
        let route = self.selector_read(channel)?;
        soundcheck_selectors::guard(state, channel, route)?;
        anyhow::ensure!(route[index] == expected, "routing conflict");
        let mut next = route; next[index] = desired;
        self.selector_write(channel, route, next, check)?;
        check(&[StripId(channel)])?;
        anyhow::ensure!(self.selector_read(channel)? == next, "selector readback mismatch");
        check(&[StripId(channel)])?;
        Ok(soundcheck_selectors::update(state, channel, next))
    }

    // ---- Meters and spectrum ----
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        let levels = MixerDriver::poll_meters(self).levels;
        let topology = MixerDriver::topology(self);
        (1..=openfader_sim::SIM_FX_SLOTS as u8)
            .filter_map(|slot| {
                // The design rack shares one bank of simulated returns.
                let pair = (usize::from(slot) - 1) % openfader_sim::SIM_RETS + 1;
                let key = openfader_core::strip_key("fxret", pair as u16);
                let index = openfader_core::strip_index_for_key(&topology, &key)?;
                let label = format!("Ret {}/{}", 2 * pair - 1, 2 * pair);
                let level = levels.get(index).copied();
                Some((slot, FxReturnMeter { key, label, level }))
            })
            .collect()
    }
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        Some(
            self.poll_taps()
                .into_iter()
                .map(|t| TapLevels {
                    input: t.input,
                    post: t.post,
                    gr_gate_db: t.gr_gate_db,
                    gr_comp_db: t.gr_comp_db,
                })
                .collect(),
        )
    }
    fn demo_spectrum(&self, ch: usize) -> Option<Vec<f32>> {
        Some(openfader_sim::SimDriver::demo_spectrum(self, ch))
    }
    fn gr_channel_count(&self) -> usize {
        MixerDriver::strip_count(self).min(crate::engine::GR_CHANNELS)
    }
});

#[cfg(test)]
mod soundcheck_driver_tests {
    use super::*;

    #[tokio::test]
    async fn sim_channel_31_transaction_rejects_stale_state() {
        let sim = openfader_sim::SimDriver::new();
        let driver: &dyn DynDriver = &sim;
        let check = |_: &[StripId]| Ok(());
        let profile = driver.soundcheck_profile().await.unwrap().unwrap();
        assert_eq!(profile.capture_channels, 32);
        assert_eq!(
            driver
                .soundcheck_route_read("input/31/usb", &profile.driver_state, &check)
                .await
                .unwrap(),
            31
        );
        let state = driver
            .soundcheck_route_write("input/31/usb", &profile.driver_state, 31, 5, &check)
            .await
            .unwrap();
        assert!(driver
            .soundcheck_route_write("input/31/bank", &profile.driver_state, 0, 1, &check)
            .await
            .is_err());
        let state = driver
            .soundcheck_route_write("input/31/bank", &state, 0, 1, &check)
            .await
            .unwrap();
        assert_eq!(
            driver
                .soundcheck_route_read("input/31/bank", &state, &check)
                .await
                .unwrap(),
            1
        );
        assert!(driver
            .soundcheck_route_write("input/31/usb", &serde_json::Value::Null, 31, 0, &check)
            .await
            .is_err());
    }
}
