//! Allen & Heath dLive capability projection into the shared engine contracts.
use super::*;
use openfader_proto_dlive::{models, params};

impl_dyn_driver!(openfader_proto_dlive::DliveDriver {
    // ---- Identity and connection ----
    async fn control_health(&self) -> anyhow::Result<()> { self.session.check_health() }
    fn session_identity(&self) -> Option<openfader_core::MixerIdentity> { self.session.identity() }
    async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> {
        self.session.read_identity().await
    }
    fn can_be_checked(&self) -> bool { true }
    async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<openfader_transport::read_only::Traffic>> {
        self.session.connect(addr, openfader_transport::read_only::Access::ReadOnly).await
    }
    fn hold_writes(&self, hold: bool) { self.session.hold_writes(hold); }
    fn connection_ended(&self) -> bool { self.session.ended() }
    fn silent_for(&self) -> std::time::Duration { self.session.silent_for() }
    fn is_hardware(&self) -> bool { true }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        id.starts_with("dlive") || models::facts(model).is_some()
    }
    fn model_name(&self, model: &str) -> String {
        models::facts(model).map_or_else(|| model.to_string(), |facts| facts.label.to_string())
    }
    fn display_name(&self, model: &str) -> String { models::display_name(model) }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_dlive::PORT)
    }

    // ---- Polling and readback proof ----
    fn readback_confirms_writes(&self) -> bool { false }
    fn mutation_state_from_observations(&self) -> bool { true }
    fn needs_hydration(&self) -> bool { true }
    fn load_inflight(&self) -> usize { 64 }
    fn param_loads_later(&self, param: &str) -> bool { params::loads_later(param) }

    // ---- Strips and parameter catalogue ----
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] { params::families(id) }
    fn param_applicable_strips(&self, param: &str) -> Option<Vec<u16>> {
        Some(self.applicable_strips(param))
    }
    fn strip_place(&self, family: &StripFamily, offset: usize) -> Option<String> {
        Self::strip_place(self, family, offset)
    }
    fn catalogue_revision(&self) -> u64 { self.revision() }

    // ---- Sends ----
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        self.destination(slot).map(|to| SendDestination {
            key: to.key,
            master_key: None,
            label: to.label,
            stereo: to.stereo,
            allow_self: false,
        })
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if param == "lr_assign" {
            return Some("sends_main");
        }
        let (send, _) = param.strip_prefix("send")?.split_once('_')?;
        self.destination(send.parse().ok()?).map(|to| to.recall)
    }

    // ---- Groups ----
    fn static_extra_rows(&self, _topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        (0..u16::from(MixerDriver::mute_group_count(self))).map(|n| (n, "_mute_group")).collect()
    }
    fn group_assign_caps(&self) -> (bool, bool) { (false, true) }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy { mute_groups: true, dcas: true, refresh_members: &[] }
    }
});
