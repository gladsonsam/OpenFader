//! `MixerDriver` adapter for the PreSonus StudioLive Series III.
use crate::params::{self, ParamDef, ParamKindRange, ParamPresentation, ParamSwatch};
use crate::strips::{self, Family};
use crate::{law, wire, StudioLiveDriver};
use anyhow::{anyhow, bail};
use openfader_core::params::ParamTextRules;
use openfader_core::{
    validate_fader, MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use tokio::sync::broadcast;

fn param_float(value: ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(value) => Ok(value),
        _ => bail!("studiolive: expected a number"),
    }
}

fn param_bool(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(value) => Ok(value),
        _ => bail!("studiolive: expected a switch"),
    }
}

fn param_text(value: ParamValue) -> anyhow::Result<String> {
    match value {
        ParamValue::Text(value) => Ok(value),
        _ => bail!("studiolive: invalid name"),
    }
}

impl MixerDriver for StudioLiveDriver {
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        Some(openfader_core::FaderLaw::new(
            law::FLOOR_DB,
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
        "studiolive"
    }

    fn channel_count(&self) -> usize {
        self.model_facts().counts.line
    }

    fn topology(&self) -> Vec<StripFamily> {
        strips::topology(&self.model_facts())
    }

    fn strip_count(&self) -> usize {
        strips::strip_count(&self.model_facts())
    }

    fn capabilities(&self) -> &'static [&'static str] {
        params::capabilities_for(&self.model_facts())
    }

    fn param_defs(&self) -> &'static [ParamDef] {
        params::param_defs()
    }

    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        params::range_overrides()
    }

    fn param_kind_ranges(&self) -> &'static [ParamKindRange] {
        params::kind_ranges()
    }

    fn param_presentations(&self) -> &'static [ParamPresentation] {
        params::presentations()
    }

    fn param_swatches(&self, param: &str) -> &'static [ParamSwatch] {
        params::swatches(param)
    }

    fn param_text_rules(&self, param: &str) -> Option<ParamTextRules> {
        (param == "name").then_some(ParamTextRules {
            max_utf8_bytes: Some(32),
            allow_empty: true,
            allow_edge_whitespace: true,
        })
    }

    fn bus_count(&self) -> u8 {
        self.model_facts().counts.aux as u8
    }

    fn subgroup_count(&self) -> u8 {
        self.model_facts().counts.sub as u8
    }

    fn mute_group_count(&self) -> u8 {
        crate::groups::MUTE_GROUPS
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
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        Ok(live.info.clone())
    }

    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let state = live.state();
        let (row, _) = params::lookup(param, strip, &facts)?;
        params::read(row, strip, &facts, &state.values)
    }

    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        if param == "name" {
            let ParamValue::Text(name) = &value else {
                bail!("studiolive: name requires text");
            };
            if !wire::valid_name(name) {
                bail!(
                    "studiolive: name may not contain control characters and has at most 32 bytes"
                );
            }
        }
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let (key, raw, flags) = {
            let state = live.state();
            let (row, _) = params::lookup(param, strip, &facts)?;
            let (key, raw) = params::encode_write(row, strip, &facts, &state.values, &value)?;
            let flags = params::write_flags(row, &key);
            (key, raw, flags)
        };
        live.write_value_with(&key, &raw, flags)
    }

    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        let value = validate_fader(value)?;
        self.set_param(strip, "fader", ParamValue::Float(value))
            .await
    }

    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        param_float(self.get_param(strip, "fader").await?)
    }

    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.set_param(strip, "mute", ParamValue::Bool(muted)).await
    }

    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        param_bool(self.get_param(strip, "mute").await?)
    }

    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()> {
        self.set_param(strip, "name", ParamValue::Text(name.to_string()))
            .await
    }

    async fn get_name(&self, strip: StripId) -> anyhow::Result<String> {
        param_text(self.get_param(strip, "name").await?)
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
        let strip = self.family_strip(Family::Sub, group)?;
        self.set_fader(strip, value).await
    }

    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32> {
        let strip = self.family_strip(Family::Sub, group)?;
        self.get_fader(strip).await
    }

    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let strip = self.family_strip(Family::Sub, group)?;
        self.set_mute(strip, muted).await
    }

    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool> {
        let strip = self.family_strip(Family::Sub, group)?;
        self.get_mute(strip).await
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
        self.write_mute_group(group, muted)
    }

    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.mute_group(group)
    }

    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        self.mute_group_name(group)
    }

    async fn set_subgroup_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let facts = self.model_facts();
        anyhow::ensure!(
            usize::from(group) < facts.counts.sub,
            "studiolive: subgroup {} out of range",
            u16::from(group) + 1
        );
        self.set_param(ch, &format!("_sg{}", u16::from(group) + 1), ParamValue::Bool(member))
            .await
    }

    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        let facts = self.model_facts();
        anyhow::ensure!(
            usize::from(group) < facts.counts.sub,
            "studiolive: subgroup {} out of range",
            u16::from(group) + 1
        );
        match self
            .get_param(ch, &format!("_sg{}", u16::from(group) + 1))
            .await?
        {
            ParamValue::Bool(member) => Ok(member),
            _ => anyhow::bail!("studiolive: invalid subgroup assignment"),
        }
    }

    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()> {
        self.write_solo(strip, soloed)
    }

    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool> {
        self.solo(strip)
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

    async fn subscribe_meters(&self) -> anyhow::Result<broadcast::Receiver<MeterFrame>> {
        self.listen_to_meters()
    }

    fn telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)> {
        self.meter_timestamps()
    }

    fn output_meter_targets(&self) -> Vec<String> {
        self.output_targets()
    }

    fn poll_output_meters(&self) -> Option<openfader_core::OutputMeterSnapshot> {
        Some(self.output_levels())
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

impl StudioLiveDriver {
    fn family_strip(&self, family: Family, index: u8) -> anyhow::Result<StripId> {
        let facts = self.model_facts();
        strips::strip_of(family, usize::from(index), &facts)
            .ok_or_else(|| anyhow!("studiolive: {} {index} out of range", family.label()))
    }

    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        let guard = self.link.read().unwrap();
        if let Some(live) = guard.as_ref() {
            let facts = live.facts();
            let state = live.state();
            params::applicable_strips(param, &facts, Some(&state.values))
        } else {
            params::applicable_strips(param, &self.planned, None)
        }
    }
}
