//! `MixerDriver` adapter for the Allen & Heath Qu.

use crate::params::{self, ParamDef};
use crate::strips;
use crate::{law, QuDriver};
use openfader_core::{
    MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use openfader_transport::read_only::Access;
use tokio::sync::broadcast;

impl MixerDriver for QuDriver {
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        Some(openfader_core::FaderLaw::new(
            -60.0,
            |position| {
                let db = law::fader_db(position);
                Ok(db.is_finite().then_some(db))
            },
            law::db_to_position,
        ))
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        law::db_to_position(db)
    }

    fn name(&self) -> &'static str {
        "qu"
    }

    fn channel_count(&self) -> usize {
        usize::from(self.model_facts().inputs)
    }

    fn topology(&self) -> Vec<StripFamily> {
        strips::topology(self.model_facts())
    }

    fn stereo_pairs(&self) -> Vec<[u16; 2]> {
        crate::links::pairs(self)
    }

    async fn control_members(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<Vec<StripId>> {
        crate::links::control_members(self, strip, param)
    }

    async fn set_stereo_link(
        &self,
        source: StripId,
        linked: bool,
    ) -> anyhow::Result<Vec<(StripId, String, ParamValue)>> {
        crate::links::set_stereo_link(self, source, linked).await
    }

    fn strip_count(&self) -> usize {
        strips::strip_count(self.model_facts())
    }

    fn capabilities(&self) -> &'static [&'static str] {
        if self.pad().is_some_and(|pad| pad.ready()) {
            params::capabilities(self.model_facts())
        } else {
            params::capabilities_without_link(self.model_facts())
        }
    }

    fn param_defs(&self) -> &'static [ParamDef] {
        params::param_defs(self.model_facts())
    }

    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        params::range_overrides(self.model_facts())
    }

    fn param_kind_ranges(&self) -> &'static [openfader_core::params::ParamKindRange] {
        params::kind_ranges(self.model_facts())
    }

    fn param_presentations(&self) -> &'static [openfader_core::params::ParamPresentation] {
        params::presentations()
    }

    fn metered_strips(&self, family: &StripFamily) -> usize {
        crate::meters::metered_strips(family)
    }

    fn input_level(&self, family: &StripFamily) -> bool {
        crate::meters::input_level(family)
    }

    fn meter_taps(&self) -> &'static [&'static str] {
        crate::meters::TAPS
    }

    fn poll_meters(&self) -> MeterFrame {
        self.meter_frame()
    }

    async fn subscribe_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>> {
        self.listen_to_meters()
    }

    fn telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)> {
        self.metered_at().map(|at| (Some(at), Some(at)))
    }

    fn output_meter_targets(&self) -> Vec<String> {
        self.output_targets()
    }

    fn poll_output_meters(&self) -> Option<openfader_core::OutputMeterSnapshot> {
        Some(self.output_levels())
    }

    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        self.fx_read_param(slot, param, None)
    }

    fn poll_dynamics_meters(&self) -> Option<Vec<openfader_core::DynamicsMeterFrame>> {
        Some(self.compressor_levels())
    }

    fn dynamics_meter_channels(&self) -> Option<Vec<u16>> {
        Some(self.compressor_channels())
    }

    fn bus_count(&self) -> u8 {
        let facts = self.model_facts();
        (facts.mono_mixes + facts.stereo_mixes) as u8
    }

    fn subgroup_count(&self) -> u8 {
        self.model_facts().groups as u8
    }

    fn mute_group_count(&self) -> u8 {
        self.model_facts().mute_groups as u8
    }

    fn subscribe_updates(&self) -> Option<broadcast::Receiver<ParamUpdate>> {
        Some(self.session.updates.subscribe())
    }

    async fn connect(&self, addr: &str) -> anyhow::Result<()> {
        self.session.connect(addr, Access::Full).await.map(drop)
    }

    async fn disconnect(&self) -> anyhow::Result<()> {
        self.session.disconnect().await;
        Ok(())
    }

    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        self.session.info()
    }

    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.param_read(strip, param)
    }

    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        self.param_write(strip, param, value)
    }

    async fn set_subgroup_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        self.subgroup_assign_write(ch, group, member)
    }

    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.subgroup_assign_read(ch, group)
    }

    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl> {
        self.output_controls()
    }

    async fn set_destination_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>> {
        self.write_output_control(target, control, value, expected, Some(snapshot))?;
        Ok(None)
    }

    async fn set_destination_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<()> {
        self.write_output_control(target, control, value, expected, None)
    }

    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        self.mute_group_write(group, muted)
    }

    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.mute_group_read(group)
    }

    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        self.mute_group_name_read(group)
    }

    async fn set_mute_group_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        self.mute_group_assign_write(ch, group, member)
    }

    async fn get_mute_group_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.mute_group_assign_read(ch, group)
    }

    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()> {
        self.solo_write(strip, soloed)
    }

    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool> {
        self.solo_read(strip)
    }

    fn native_library(&self) -> Option<serde_json::Value> {
        Some(self.library_inventory())
    }

    async fn native_library_action(
        &self,
        action: &serde_json::Value,
        expected: &serde_json::Value,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        self.library_action(action, expected, check).await
    }
}
