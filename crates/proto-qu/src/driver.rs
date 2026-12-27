//! `MixerDriver` adapter for the Allen & Heath Qu.

use crate::params::{self, ParamDef};
use crate::strips::{self, Family};
use crate::{law, QuDriver};
use anyhow::{anyhow, bail, ensure};
use openfader_core::{
    validate_fader, MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use tokio::sync::broadcast;

fn param_float(value: ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(value) => Ok(value),
        _ => bail!("qu: expected a number"),
    }
}

fn param_bool(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(value) => Ok(value),
        _ => bail!("qu: expected a switch"),
    }
}

fn param_text(value: ParamValue) -> anyhow::Result<String> {
    match value {
        ParamValue::Text(value) => Ok(value),
        _ => bail!("qu: invalid name"),
    }
}

impl MixerDriver for QuDriver {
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

    fn strip_count(&self) -> usize {
        strips::strip_count(self.model_facts())
    }

    fn capabilities(&self) -> &'static [&'static str] {
        params::capabilities(self.model_facts())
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
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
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

    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()> {
        self.param_write(strip, "name", ParamValue::Text(name.to_string()))
    }

    async fn get_name(&self, strip: StripId) -> anyhow::Result<String> {
        param_text(self.param_read(strip, "name")?)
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
        let value = validate_fader(value)?;
        self.main_write("fader", &ParamValue::Float(value), "_main_fader")
    }

    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        param_float(self.main_read("fader")?)
    }

    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()> {
        self.main_write("mute", &ParamValue::Bool(muted), "_main_mute")
    }

    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        param_bool(self.main_read("mute")?)
    }

    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl> {
        self.output_controls()
    }

    async fn set_output_processor_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>> {
        ensure!(context(), "Output processor context changed");
        self.write_output_control(target, control, value, expected, Some(snapshot))?;
        ensure!(
            context(),
            "Output processor result uncertain: context changed"
        );
        Ok(None)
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

    fn native_snapshots(&self) -> Option<openfader_core::NativeSnapshots> {
        Some(self.library_snapshots())
    }
}

impl QuDriver {
    fn family_strip(&self, family: Family, index: u8) -> anyhow::Result<StripId> {
        let facts = self.model_facts();
        strips::strip_of(family, usize::from(index), facts)
            .ok_or_else(|| anyhow!("qu: {} {index} out of range", family.label()))
    }

    fn main_read(&self, id: &str) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let row = params::row_by_id(id)
            .ok_or_else(|| anyhow!("qu: {id} is not available"))?;
        let state = live.state();
        params::read_row(row, strips::MAIN_CH, &state)
    }

    fn main_write(
        &self,
        id: &str,
        value: &ParamValue,
        written: &'static str,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let row = params::row_by_id(id)
            .ok_or_else(|| anyhow!("qu: {id} is not available"))?;
        params::write_row(
            row,
            strips::MAIN_CH,
            value,
            live,
            &self.updates,
            Some((StripId(0), written)),
        )
    }
}
