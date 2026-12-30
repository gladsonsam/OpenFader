//! `MixerDriver` adapter for the Soundcraft Ui.
use crate::params::{self, ParamDef};
use crate::stereo;
use crate::strips::{self, Family};
use crate::wire::{self, Value};
use crate::{law, SoundcraftUiDriver};
use anyhow::{anyhow, bail};
use openfader_core::{
    validate_fader, MeterFrame, MixerDriver, MixerInfo, ParamUpdate, ParamValue, StripFamily,
    StripId,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use tokio::sync::broadcast;

fn param_float(value: ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(value) => Ok(value),
        _ => bail!("soundcraft-ui: expected number"),
    }
}

fn param_bool(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(value) => Ok(value),
        _ => bail!("soundcraft-ui: expected a switch"),
    }
}

impl MixerDriver for SoundcraftUiDriver {
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        Some(openfader_core::FaderLaw::new(
            -120.0,
            |position| {
                let db = law::fader_db(position);
                Ok(db.is_finite().then_some(db))
            },
            |db| {
                if db <= -120.0 || (!db.is_finite() && db.is_sign_negative()) {
                    return Ok(0.0);
                }
                law::db_to_position(db)
            },
        ))
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        law::db_to_position(db)
    }

    fn name(&self) -> &'static str {
        "soundcraft-ui"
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
        crate::sends::presentations(self.model_facts())
    }

    fn param_numeric_display(&self, param: &str) -> Option<(f32, f32, &'static str)> {
        (param == "automix_weight").then_some((-12.0, 12.0, "dB"))
    }

    fn mute_group_count(&self) -> u8 {
        self.model_facts().mute_groups
    }

    fn bus_count(&self) -> u8 {
        self.model_facts().aux as u8
    }

    fn subgroup_count(&self) -> u8 {
        self.model_facts().subs as u8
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
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        Ok(live.info.clone())
    }

    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        if param == "soundcraft-ui:automix_gain" {
            if !live.facts.automix {
                bail!("soundcraft-ui: automix is unavailable on this model");
            }
            let Some((Family::Ch, index)) = strips::resolve(strip, live.facts) else {
                bail!("soundcraft-ui: automix gain is only for inputs");
            };
            return live
                .meters
                .automix_gain(index)
                .map(ParamValue::Float)
                .ok_or_else(|| anyhow!("soundcraft-ui: automix gain not reported"));
        }
        let state = live.state();
        let (row, _) = params::lookup(param, strip, live.facts, &state)?;
        params::read(row, strip, live.facts, &state)
    }

    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        if param == "name" {
            let ParamValue::Text(name) = &value else {
                bail!("soundcraft-ui: name requires text");
            };
            if !wire::valid_name(name) {
                bail!("soundcraft-ui: name may not contain ^ or a control character and has at most 20 characters");
            }
        }
        if param == "soundcraft-ui:automix_gain" {
            bail!("soundcraft-ui: automix gain is read only");
        }
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        if param == "automix_group" {
            if let ParamValue::Float(group) = &value {
                let state = live.state();
                crate::automix::check_group_limit(strip, *group, live.facts, &state)?;
            }
        }
        let writes = {
            let state = live.state();
            let (row, own) = params::lookup(param, strip, live.facts, &state)?;
            let on = matches!(value, ParamValue::Bool(true));
            let mut writes = Vec::new();
            for (strip, row) in stereo::targets(row, strip, live.facts, &state) {
                let key = params::wire_key(row, row.suffix, strip, live.facts, &state)?;
                if row.at_socket {
                    let root = key.trim_end_matches(row.suffix).trim_end_matches('.');
                    crate::input::check_preamp(row.id, root, on, &state)?;
                }
                let current = state.get(&key);
                let current = current
                    .ok_or_else(|| anyhow!("soundcraft-ui: {key} not reported by the mixer"))?;
                let tells_more = key != own || row.is_shared() || row.second.is_some();
                if let Some(second) = row.second {
                    let second_key =
                        params::wire_key(row, second, strip, live.facts, &state)?;
                    if !state.contains_key(&second_key) {
                        bail!("soundcraft-ui: {second_key} not reported by the mixer");
                    }
                    let (raw, other) = row
                        .codec
                        .encode_pair(&value)
                        .map_err(|error| error.context(format!("soundcraft-ui: {param}")))?;
                    writes.push((key, raw, tells_more));
                    writes.push((second_key, other, false));
                } else {
                    let raw = row
                        .codec
                        .encode_over(&value, current)
                        .map_err(|error| error.context(format!("soundcraft-ui: {param}")))?;
                    let companion =
                        row.companion.filter(|_| on).and_then(|(suffix, wanted)| {
                            let key = strips::key(strip, suffix, live.facts)?;
                            let wanted = Value::Number(if wanted { 1.0 } else { 0.0 });
                            (state.get(&key) != Some(&wanted)).then_some((key, wanted, false))
                        });
                    writes.push((key, raw, tells_more));
                    writes.extend(companion);
                }
            }
            writes
        };
        for (key, raw, _) in &writes {
            live.write_value(key, raw)?;
        }
        for (key, ..) in writes.iter().filter(|(.., tells_more)| *tells_more) {
            self.announce(live, key, Some((strip, param)));
        }
        Ok(())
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
        match self.get_param(strip, "name").await? {
            ParamValue::Text(value) => Ok(value),
            _ => bail!("soundcraft-ui: invalid name"),
        }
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

    fn stereo_pairs(&self) -> Vec<[u16; 2]> {
        self.link_pairs()
    }

    async fn control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>> {
        Ok(self.affected(strip, param))
    }

    async fn set_subgroup_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let param = format!("_sg{}", group + 1);
        self.set_param(ch, &param, ParamValue::Bool(member)).await
    }

    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        param_bool(self.get_param(ch, &format!("_sg{}", group + 1)).await?)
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

    async fn set_mute_group_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let param = format!("_mg{}", group + 1);
        self.set_param(ch, &param, ParamValue::Bool(member)).await
    }

    async fn get_mute_group_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        param_bool(self.get_param(ch, &format!("_mg{}", group + 1)).await?)
    }

    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()> {
        let value = validate_fader(value)?;
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        live.write_value("m.mix", &Value::Number(f64::from(value)))
    }

    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        match live.get("m.mix") {
            Some(Value::Number(value)) if value.is_finite() => Ok(value as f32),
            Some(_) => bail!("soundcraft-ui: m.mix is not a number"),
            None => bail!("soundcraft-ui: m.mix not reported"),
        }
    }

    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl> {
        let mut controls = self.output_controls();
        controls.extend(self.automix_controls());
        controls.extend(self.rta_controls());
        controls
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
        anyhow::ensure!(context(), "Output processor context changed");
        self.write_output_control(target, control, value, expected, Some(snapshot))?;
        anyhow::ensure!(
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

    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()> {
        for strip in self.affected(strip, "solo") {
            self.write_solo(strip, soloed)?;
        }
        Ok(())
    }

    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool> {
        self.solo(strip)
    }

    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        self.effect_setting(slot, param)
    }

    async fn set_fx_param(&self, slot: u8, param: u8, value: f32) -> anyhow::Result<()> {
        self.set_effect_setting(slot, param, value)
    }

    fn poll_spectrum(&self) -> Vec<openfader_core::AudioSpectrum> {
        self.spectrum_frames()
    }

    async fn set_spectrum_target(
        &self,
        owner: &str,
        strip: Option<StripId>,
    ) -> anyhow::Result<()> {
        self.follow_spectrum(owner, strip)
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

    fn console_controls_capability(&self) -> openfader_core::console_controls::ConsoleControlsCapability {
        openfader_core::console_controls::ConsoleControlsCapability {
            available: true,
            ..Default::default()
        }
    }

    async fn console_controls_node(
        &self,
        path: &str,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode> {
        self.console_node(path)
    }

    async fn console_control_write(
        &self,
        request: &openfader_core::console_controls::ConsoleControlWrite,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult> {
        self.console_write(request, check).await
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

impl SoundcraftUiDriver {
    fn family_strip(&self, family: Family, index: u8) -> anyhow::Result<StripId> {
        let facts = self.model_facts();
        strips::strip_of(family, usize::from(index), facts)
            .ok_or_else(|| anyhow!("soundcraft-ui: {} {index} out of range", family.label()))
    }
}

impl SoundcraftUiDriver {
    pub fn applicable_strips(&self, param: &str) -> Vec<u16> {
        let guard = self.link.read().unwrap();
        let state = guard.as_ref().map(|live| live.state());
        params::applicable_strips(param, self.model_facts(), state.as_deref())
    }

    /// Another number when an input plays something else or two strips are linked.
    pub fn patch_revision(&self) -> u64 {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return 0;
        };
        let state = live.state();
        let mut hasher = DefaultHasher::new();
        for index in 0..live.facts.inputs {
            if let Some(Value::Text(source)) = state.get(&format!("i.{index}.src")) {
                source.hash(&mut hasher);
            }
        }
        for strip in (0..strips::strip_count(live.facts) as u16).map(StripId) {
            stereo::partner(strip, live.facts, &state).hash(&mut hasher);
        }
        for bus in 0..usize::from(live.facts.aux) {
            crate::sends::is_matrix(bus, &state).hash(&mut hasher);
        }
        hasher.finish()
    }
}
