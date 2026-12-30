//! `MixerDriver` adapter for the Allen & Heath SQ.

use crate::params::{self, ParamDef};
use crate::strips;
use crate::{law, SqDriver};
use openfader_core::{
    MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use openfader_transport::read_only::Access;
use tokio::sync::broadcast;

impl MixerDriver for SqDriver {
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        Some(openfader_core::FaderLaw::new(
            -138.0,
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
        "sq"
    }

    fn channel_count(&self) -> usize {
        usize::from(self.model_facts().inputs)
    }

    fn topology(&self) -> Vec<StripFamily> {
        strips::topology(self.model_facts())
    }

    fn strip_count(&self) -> usize {
        strips::strip_count(self.model_facts())
    }

    fn capabilities(&self) -> &'static [&'static str] {
        params::capabilities(self.model_facts(), self.app_healthy())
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

    fn bus_count(&self) -> u8 {
        self.model_facts().mixes as u8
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

    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        self.mute_group_write(group, muted)
    }

    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.mute_group_read(group)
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

    fn poll_meters(&self) -> MeterFrame {
        MeterFrame::silent(self.channel_count())
    }

    fn metered_strips(&self, _family: &StripFamily) -> usize {
        0
    }

    fn input_level(&self, _family: &StripFamily) -> bool {
        false
    }

    fn meter_taps(&self) -> &'static [&'static str] {
        &[]
    }
}
