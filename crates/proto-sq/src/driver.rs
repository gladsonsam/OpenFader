//! `MixerDriver` adapter for the Allen & Heath SQ.

use crate::params::{self, ParamDef};
use crate::strips::{self, Family};
use crate::{law, SqDriver};
use anyhow::{anyhow, bail};
use openfader_core::{
    validate_fader, MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use tokio::sync::broadcast;

fn param_float(value: ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(value) => Ok(value),
        _ => bail!("sq: expected a number"),
    }
}

fn param_bool(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(value) => Ok(value),
        _ => bail!("sq: expected a switch"),
    }
}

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
        Some(self.updates.subscribe())
    }

    async fn connect(&self, addr: &str) -> anyhow::Result<()> {
        self.connect_access(addr, openfader_transport::read_only::Access::Full)
            .await
            .map(drop)
    }

    async fn disconnect(&self) -> anyhow::Result<()> {
        self.disconnect_session().await
    }

    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        Ok(live.info.clone())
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

    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        let value = validate_fader(value)?;
        self.param_write(strip, "fader", ParamValue::Float(value))
    }

    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        param_float(self.param_read(strip, "fader")?)
    }

    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.param_write(strip, "mute", ParamValue::Bool(muted))
    }

    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        param_bool(self.param_read(strip, "mute")?)
    }

    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Bus, bus)?;
        self.set_fader(strip, value).await
    }

    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        let strip = self.family_strip(Family::Bus, bus)?;
        self.get_fader(strip).await
    }

    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Bus, bus)?;
        self.set_mute(strip, muted).await
    }

    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        let strip = self.family_strip(Family::Bus, bus)?;
        self.get_mute(strip).await
    }

    async fn set_subgroup_fader(&self, group: u8, value: f32) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Grp, group)?;
        self.set_fader(strip, value).await
    }

    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32> {
        let strip = self.family_strip(Family::Grp, group)?;
        self.get_fader(strip).await
    }

    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Grp, group)?;
        self.set_mute(strip, muted).await
    }

    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool> {
        let strip = self.family_strip(Family::Grp, group)?;
        self.get_mute(strip).await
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

    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Main, 0)?;
        self.set_fader(strip, value).await
    }

    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        let strip = self.family_strip(Family::Main, 0)?;
        self.get_fader(strip).await
    }

    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Main, 0)?;
        self.set_mute(strip, muted).await
    }

    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        let strip = self.family_strip(Family::Main, 0)?;
        self.get_mute(strip).await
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

impl SqDriver {
    fn family_strip(&self, family: Family, index: u8) -> anyhow::Result<StripId> {
        let facts = self.model_facts();
        strips::strip_of(family, usize::from(index), facts)
            .ok_or_else(|| anyhow!("sq: {} {index} out of range", family.label()))
    }
}
