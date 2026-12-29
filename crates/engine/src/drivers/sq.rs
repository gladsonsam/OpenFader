//! Allen & Heath SQ capability projection into the shared engine contracts.
use super::*;

impl_dyn_driver!(openfader_proto_sq::SqDriver {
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
        id.starts_with("sq-")
            || openfader_proto_sq::models::is_unknown_model(model)
            || openfader_proto_sq::models::facts(model).is_some()
    }
    fn model_name(&self, model: &str) -> String {
        openfader_proto_sq::models::facts(model)
            .map_or_else(|| model.to_string(), |facts| facts.label.to_string())
    }
    fn display_name(&self, model: &str) -> String {
        openfader_proto_sq::models::display_name(model)
    }
    fn offline_models(&self) -> Vec<OfflineModel> {
        let models = openfader_proto_sq::models::ALL.iter();
        models.map(|facts| offline_model(DynDriver::display_name(self, facts.name), facts.name)).collect()
    }
    fn offline_model(&self, model: &str) -> Option<(OfflineModel, Arc<dyn DynDriver>)> {
        let name = openfader_proto_sq::models::facts(model)?.name;
        let model = offline_model(DynDriver::display_name(self, name), name);
        Some((model, Arc::new(Self::planned(name)?)))
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_sq::PORT)
    }

    // ---- Polling and readback proof ----
    fn readback_confirms_writes(&self) -> bool { false }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn needs_hydration(&self) -> bool { true }
    fn load_inflight(&self) -> usize { 64 }
    fn param_loads_later(&self, param: &str) -> bool {
        openfader_proto_sq::params::loads_later(param)
    }

    // ---- Strips and parameter catalogue ----
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        openfader_proto_sq::params::scope_restrictions(self.model_facts())
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_sq::params::extra_param_families(id, self.model_facts())
    }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        Some(self.applicable_strips(param))
    }
    fn strip_place(&self, family: &StripFamily, offset: usize) -> Option<String> {
        openfader_proto_sq::strips::place(family.key, offset, self.model_facts())
    }
    fn catalogue_revision(&self) -> u64 { self.state_revision() }
    fn param_read_only(&self, param: &str) -> bool {
        openfader_proto_sq::params::read_only(param)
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
        let (head, _) = param.split_once('_')?;
        let slot = head.strip_prefix("send")?.parse::<u16>().ok()?;
        let facts = self.model_facts();
        if (1..=facts.mixes).contains(&slot) {
            Some("sends_bus")
        } else if (facts.mixes + 1..=facts.mixes + facts.fx_sends).contains(&slot) {
            Some("sends_fx")
        } else if (facts.mixes + facts.fx_sends + 1
            ..=facts.mixes + facts.fx_sends + facts.matrices)
            .contains(&slot)
        {
            Some("sends_matrix")
        } else {
            None
        }
    }

    // ---- Groups ----
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let groups = 0..self.model_facts().mute_groups;
        groups.map(|n| (n, "_mute_group")).collect()
    }
    fn group_assign_caps(&self) -> (bool, bool) { (false, self.model_facts().groups > 0) }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy {
            mute_groups: true,
            dcas: self.model_facts().dcas > 0,
            refresh_members: &[],
        }
    }
});
