//! PreSonus StudioLive capability projection into the shared engine contracts.
use super::*;

impl_dyn_driver!(openfader_proto_studiolive::StudioLiveDriver {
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
        id.starts_with("studiolive-")
            || openfader_proto_studiolive::models::facts(model).is_some()
            || openfader_proto_studiolive::models::is_studio_live(model)
    }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_studiolive::models::model_name(model)
    }
    fn display_name(&self, model: &str) -> String {
        openfader_proto_studiolive::models::display_name(model)
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        openfader_proto_studiolive::models::offline_models()
            .map(|model| offline_model(DynDriver::display_name(self, model.name), model.name))
            .collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let facts = openfader_proto_studiolive::models::offline_facts(model)?;
        let id = facts.name;
        let model = offline_model(DynDriver::display_name(self, &id), &id);
        Some((model, Arc::new(Self::planned(&id)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_studiolive::PORT)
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
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param == "lr_assign" {
            return Some("sends_main");
        }
        if param == openfader_proto_studiolive::dynamics::LIMITER_ON
            || param == openfader_proto_studiolive::dynamics::LIMITER_THR
        {
            return Some("dyn");
        }
        let (head, _) = param.split_once('_')?;
        let slot = head.strip_prefix("send")?.parse::<u16>().ok()?;
        let aux = self.model_facts().counts.aux as u16;
        if slot >= 1 && slot <= aux {
            Some("sends_bus")
        } else if slot > aux && slot <= aux + openfader_proto_studiolive::sends::FX_SENDS {
            Some("sends_fx")
        } else {
            None
        }
    }

    // ---- Polling and readback proof ----
    fn readback_confirms_writes(&self) -> bool { false }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn needs_hydration(&self) -> bool { true }
    fn load_inflight(&self) -> usize { 64 }

    // ---- Strips and parameter catalogue ----
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        openfader_proto_studiolive::params::scope_restrictions()
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_studiolive::params::extra_param_families(id)
    }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        Some(self.applicable_strips(param))
    }
    fn param_read_only(&self, param: &str) -> bool {
        matches!(param, "source" | "link")
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> {
        match param {
            "comp_knee" => Some(0.0),
            "gate_range" => Some(60.0),
            _ => None,
        }
    }

    // ---- Preamp safety ----
    fn input_params(&self) -> &'static [&'static str] { &["gain", "phantom"] }
    fn guarded_preamp_writes(&self) -> bool { true }

    // ---- Groups ----
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let groups = 0..u16::from(openfader_proto_studiolive::groups::MUTE_GROUPS);
        groups
            .flat_map(|n| [(n, "_mute_group"), (n, "_mute_group_name")])
            .collect()
    }
    fn group_assign_caps(&self) -> (bool, bool) { (false, true) }
    fn sub_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        self.sub_assign_bulk()
    }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy {
            mute_groups: true,
            dcas: self.model_facts().counts.dcas > 0,
            refresh_members: &[],
        }
    }

    // ---- Solo and meters ----
    fn essentials_extra_ids(&self, _kind: StripKind) -> &'static [&'static str] { &["solo"] }
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> { self.solos() }
    fn live_solo_bank(&self) -> bool { true }
    async fn clear_solo(&self) -> anyhow::Result<()> { self.clear_solos() }
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        let taps = self.meter_readings()?;
        Some(taps.into_iter().map(|tap| TapLevels {
            input: tap.before,
            post: tap.after,
            gr_gate_db: tap.gate_reduction_db,
            gr_comp_db: tap.comp_reduction_db,
        }).collect())
    }
});
