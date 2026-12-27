//! Soundcraft Ui capability projection into the shared engine contracts.
use super::*;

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
        Some(openfader_proto_soundcraft_ui::params::applicable_strips(param, self.model_facts()))
    }
});
