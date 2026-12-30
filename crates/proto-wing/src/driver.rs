//! MixerDriver adapter; domain operations live in sibling modules.
use crate::{
    catalogue::{capabilities, ranges, SWATCHES, SWATCHES_18},
    control::{boolean, number},
    delay,
    groups::{self, group_assignment, tag_mapping},
    mapping::{self, mapping, root, Mapping, WireKind, STRIPS, TOPOLOGY},
    presentation,
    shared_reads::RENEW,
    source, WingDriver,
};
use anyhow::{ensure, Context};
use openfader_core::{
    params::{ParamDef, ParamTextRules},
    ChannelStrip, MeterFrame, MixerDriver, MixerInfo, MixerSnapshot, ParamUpdate, ParamValue,
    StripFamily, StripId,
};
use rosc::OscType;
use std::time::Instant;
use tokio::sync::broadcast;

impl MixerDriver for WingDriver {
    fn input_processor_guard(&self) -> bool {
        true
    }
    fn channel_processing_guard(&self) -> bool {
        true
    }
    async fn input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        self.guarded_input_processor(strip, processor, write, expected, check, &|| Ok(()))
            .await
    }
    async fn mixer_name(
        &self,
        action: &openfader_core::mixer_name::Action,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> openfader_core::mixer_name::Receipt {
        let receipt = openfader_core::mixer_name::act(self, action, authorize).await;
        if let openfader_core::mixer_name::Receipt::Verified { snapshot, .. } = &receipt {
            if let Some(link) = self.link.write().unwrap().as_mut() {
                link.info.name.clone_from(&snapshot.name);
            }
        }
        receipt
    }
    fn lan_capabilities(&self) -> Option<openfader_core::lan::LanCapabilities> {
        self.lan_settings()
    }
    async fn read_lan(&self) -> anyhow::Result<openfader_core::lan::LanSnapshot> {
        self.read_lan_settings().await
    }
    async fn snapshot_history(
        &self,
        cursor: Option<&openfader_core::snapshot_history::SnapshotCursor>,
    ) -> openfader_core::snapshot_history::SnapshotHistoryBatch {
        self.snapshot_log.read(cursor)
    }
    async fn subscribe_snapshot_history(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.snapshot_log.subscribe()
    }
    fn native_library(&self) -> Option<serde_json::Value> {
        Some(self.show_inventory())
    }
    async fn native_library_action(
        &self,
        action: &serde_json::Value,
        expected: &serde_json::Value,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        self.show_library_action(action, expected, check).await
    }
    fn legacy_native_processor_required(
        &self,
        field: &str,
        value: &ParamValue,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorDomain>> {
        use openfader_core::native_processor::NativeProcessorDomain as D;
        let (domain, options) = match field {
            "gate_mode" => (D::Gate, mapping::GATE_MODELS),
            "comp_mode" => (D::Dynamics, mapping::COMP_MODELS),
            "eq_mode" => (D::Eq, mapping::EQ_MODELS),
            _ => return Ok(None),
        };
        let ParamValue::Float(index) = value else {
            anyhow::bail!("WING: invalid saved processor model")
        };
        ensure!(
            index.is_finite()
                && *index >= 0.
                && index.fract() == 0.
                && (*index as usize) < options.len(),
            "WING: invalid saved processor model"
        );
        Ok((*index != 0.).then_some(domain))
    }
    async fn revalidate_captured_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.revalidate_processors(snapshot, check).await
    }
    async fn capture_native_processors(
        &self,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorSnapshot>> {
        self.capture_processors(check).await.map(Some)
    }
    fn validate_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
    ) -> anyhow::Result<()> {
        crate::processors::validate_native_processor_snapshot(snapshot)
    }
    async fn preflight_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.preflight_processors(snapshot, check).await
    }
    async fn recall_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()> {
        self.recall_processors(snapshot, check).await
    }
    fn console_controls_capability(
        &self,
    ) -> openfader_core::console_controls::ConsoleControlsCapability {
        openfader_core::console_controls::ConsoleControlsCapability {
            self_contained: false,
            available: true,
            unavailable_reason: None,
        }
    }
    async fn console_controls_node(
        &self,
        path: &str,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode> {
        self.browse_node(path).await
    }
    async fn console_control_write(
        &self,
        request: &openfader_core::console_controls::ConsoleControlWrite,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult> {
        self.write_console_control(request, check).await
    }
    fn fader_law(&self) -> Option<openfader_core::FaderLaw> {
        Some(openfader_core::FaderLaw::new(
            -144.0,
            |position| {
                if position <= 0.0 {
                    return Ok(None);
                }
                crate::mapping::fader_db(position).map(Some)
            },
            |db| {
                if !db.is_finite() {
                    return Ok(if db.is_sign_negative() { 0.0 } else { 1.0 });
                }
                if db <= -144.0 {
                    return Ok(0.0);
                }
                crate::mapping::fader_unit(db)
            },
        ))
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32> {
        crate::mapping::fader_unit(db)
    }
    fn name(&self) -> &'static str {
        "wing"
    }
    fn channel_count(&self) -> usize {
        40
    }
    fn strip_count(&self) -> usize {
        STRIPS
    }
    fn poll_spectrum(&self) -> Vec<openfader_core::AudioSpectrum> {
        self.rta.frames()
    }
    async fn set_spectrum_target(&self, owner: &str, strip: Option<StripId>) -> anyhow::Result<()> {
        let follow = openfader_core::rta::SpectrumAction::Follow;
        self.select_spectrum(owner, strip, follow, Box::new(|| true))
            .await
            .map(drop)
    }
    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl> {
        let mut rows = self.key_listen_controls();
        rows.extend(self.shared.controls());
        rows.extend(self.inserts.controls());
        rows
    }
    async fn set_fx_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.write_effect_insert(target, control, value, expected, snapshot, context)
            .await
    }
    async fn set_destination_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>> {
        self.write_shared(target, control, value, expected, snapshot)
            .await
            .map(Some)
    }
    fn topology(&self) -> Vec<StripFamily> {
        TOPOLOGY.to_vec()
    }
    fn bus_count(&self) -> u8 {
        16
    }
    fn mute_group_count(&self) -> u8 {
        8
    }
    fn capabilities(&self) -> &'static [&'static str] {
        if self.has_legacy_dynamics_selectors() {
            capabilities()
        } else {
            crate::catalogue::capabilities_without_legacy_dynamics_selectors()
        }
    }
    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)] {
        ranges()
    }
    fn param_kind_ranges(&self) -> &'static [openfader_core::params::ParamKindRange] {
        use openfader_core::{params::ParamKindRange, StripKind};
        const SHORT_HOLD: &[ParamKindRange] = &[ParamKindRange {
            id: "gate_hold",
            kind: StripKind::In,
            min: 1.,
            max: 200.,
        }];
        // Later firmware holds the gate longer.
        if self.has_legacy_dynamics_selectors() {
            SHORT_HOLD
        } else {
            &[]
        }
    }
    fn param_defs(&self) -> &'static [ParamDef] {
        presentation::defs()
    }
    fn param_presentations(&self) -> &'static [openfader_core::params::ParamPresentation] {
        presentation::presentations()
    }
    fn param_swatches(&self, param: &str) -> &'static [openfader_core::params::ParamSwatch] {
        if param == "color" {
            if self
                .link
                .read()
                .unwrap()
                .as_ref()
                .is_some_and(|link| link.color_count >= 18)
            {
                &SWATCHES_18
            } else {
                &SWATCHES
            }
        } else {
            &[]
        }
    }
    fn param_symbols(
        &self,
        param: &str,
    ) -> &'static [openfader_core::params::ParamSymbol] {
        if param == "icon" {
            crate::catalogue::ICON_SYMBOLS
        } else {
            &[]
        }
    }
    fn param_text_rules(&self, param: &str) -> Option<ParamTextRules> {
        (param == "name").then_some(ParamTextRules {
            max_utf8_bytes: Some(16),
            allow_empty: true,
            allow_edge_whitespace: true,
        })
    }
    fn param_numeric_display(&self, param: &str) -> Option<(f32, f32, &'static str)> {
        let (min, max) = crate::inserts::WEIGHT_DB;
        (param == crate::inserts::WEIGHT).then_some((min, max, "dB"))
    }
    fn meter_taps(&self) -> &'static [&'static str] {
        &["in", "post", "gr_gate", "gr_comp"]
    }
    fn metered_strips(&self, family: &StripFamily) -> usize {
        crate::meters::metered_strips(family)
    }
    /// The first two words of a channel are its input, see `WingLevel::input`.
    fn input_level(&self, family: &StripFamily) -> bool {
        use openfader_core::StripKind;
        matches!(family.kind, StripKind::In | StripKind::Ret)
    }
    fn poll_meters(&self) -> MeterFrame {
        self.meter_sample()
            .map(|s| MeterFrame {
                levels: s.levels.iter().map(|v| v.input).collect(),
            })
            .unwrap_or_else(|| MeterFrame { levels: Vec::new() })
    }
    fn subscribe_updates(&self) -> Option<broadcast::Receiver<ParamUpdate>> {
        Some(self.updates.subscribe())
    }
    fn telemetry_timestamps(&self) -> Option<(Option<Instant>, Option<Instant>)> {
        let at = self.meter_sample().map(|s| s.received);
        Some((at, at))
    }
    async fn control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>> {
        if matches!(param, "gain" | "phantom") {
            return self.preamp_members(strip).await;
        }
        Ok(vec![strip])
    }
    async fn connect(&self, addr: &str) -> anyhow::Result<()> {
        self.connect_session(addr, openfader_transport::read_only::Access::Full)
            .await
            .map(drop)
    }
    async fn refresh_streams(&self) -> anyhow::Result<()> {
        self.refresh_meter_streams().await
    }
    async fn disconnect(&self) -> anyhow::Result<()> {
        self.disconnect_session().await
    }
    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if param == source::MODE {
            return self.source_mode_value(strip).await.map(ParamValue::Text);
        }
        if source::is_label(param) {
            return self.source_label(strip, param).await.map(ParamValue::Text);
        }
        if param == source::WRITABLE {
            return self.source_mode_writable(strip).await.map(ParamValue::Bool);
        }

        if param == delay::STATE || param == delay::VALUE {
            let state = self.delay_state(strip).await?;
            return Ok(ParamValue::Text(if param == delay::STATE {
                state.json()
            } else {
                state.tagged_value()
            }));
        }

        if let Some(gate) = crate::sidechain::listen(param) {
            return self
                .read_key_listen(strip, gate)
                .await
                .map(ParamValue::Bool);
        }
        if param == "wing:eq_bands" {
            self.session()?;
            let (_, kind) = root(strip)?;
            ensure!(
                kind != openfader_core::StripKind::Dca,
                "WING: DCA has no EQ"
            );
            return Ok(ParamValue::Float(if mapping::OUTPUTS.contains(&kind) {
                8.
            } else {
                6.
            }));
        }
        if param == "wing:eq_types" {
            self.session()?;
            let (_, kind) = root(strip)?;
            ensure!(
                kind != openfader_core::StripKind::Dca,
                "WING: DCA has no EQ"
            );
            return Ok(ParamValue::Float(mapping::outer_types(kind) as f32));
        }
        if let Some((kind, group)) = group_assignment(param) {
            let tags = self.read(&tag_mapping(strip)?).await?;
            let ParamValue::Text(tags) = tags else {
                unreachable!()
            };
            return groups::member(&tags, kind, group).map(ParamValue::Bool);
        }
        if param == "source" {
            let selected = self.read(&mapping(strip, "source_select")?).await?;
            return self
                .routing_source(
                    strip,
                    if selected == ParamValue::Float(1.) {
                        "alt"
                    } else {
                        "main"
                    },
                )
                .await
                .map(ParamValue::Text);
        }
        if param == "source_a" {
            return self.source_id(strip, "main").await.map(ParamValue::Float);
        }
        if param == "source_b" {
            return self.source_id(strip, "alt").await.map(ParamValue::Float);
        }
        let m = if matches!(param, "gain" | "phantom") {
            self.preamp_mapping(strip, param).await?
        } else if let Some(shown) = mapping::shown(strip, param) {
            shown
        } else {
            mapping(strip, param)?
        };
        if let Some(age) = self.model_age(&self.session()?, strip, &m)? {
            // An edit reads back what it wrote, and the next move of the
            // control waits for that. The model was just read, so the value is
            // enough, or it leaves together with the next look at the model. The
            // read after the gesture looks at the model before and after.
            if age <= RENEW {
                return self.read(&m).await;
            }
            let (value, model) = futures::join!(self.read(&m), self.check_model(strip, &m));
            model?;
            return value;
        }
        self.check_model(strip, &m).await?;
        let value = self.read(&m).await?;
        self.check_model(strip, &m).await?;
        Ok(value)
    }
    async fn set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        self.set_guarded(strip, param, value, &Default::default())
            .await
    }
    async fn set_fader(&self, strip: StripId, v: f32) -> anyhow::Result<()> {
        self.set_param(strip, "fader", ParamValue::Float(v)).await
    }
    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        number(self.get_param(strip, "fader").await?)
    }
    async fn set_mute(&self, strip: StripId, v: bool) -> anyhow::Result<()> {
        self.set_param(strip, "mute", ParamValue::Bool(v)).await
    }
    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool> {
        boolean(self.get_param(strip, "mute").await?)
    }
    async fn set_name(&self, strip: StripId, v: &str) -> anyhow::Result<()> {
        self.set_param(strip, "name", ParamValue::Text(v.into()))
            .await
    }
    async fn get_name(&self, strip: StripId) -> anyhow::Result<String> {
        if let ParamValue::Text(v) = self.get_param(strip, "name").await? {
            Ok(v)
        } else {
            anyhow::bail!("invalid WING name")
        }
    }
    async fn set_solo(&self, strip: StripId, v: bool) -> anyhow::Result<()> {
        self.set_param(strip, "solo", ParamValue::Bool(v)).await
    }
    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool> {
        boolean(self.get_param(strip, "solo").await?)
    }
    async fn set_bus_fader(&self, bus: u8, v: f32) -> anyhow::Result<()> {
        ensure!(bus < 16, "bus out of range");
        self.set_fader(StripId(48 + bus as u16), v).await
    }
    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32> {
        ensure!(bus < 16, "bus out of range");
        self.get_fader(StripId(48 + bus as u16)).await
    }
    async fn set_bus_mute(&self, bus: u8, v: bool) -> anyhow::Result<()> {
        ensure!(bus < 16, "bus out of range");
        self.set_mute(StripId(48 + bus as u16), v).await
    }
    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool> {
        ensure!(bus < 16, "bus out of range");
        self.get_mute(StripId(48 + bus as u16)).await
    }
    async fn set_main_fader(&self, v: f32) -> anyhow::Result<()> {
        self.set_fader(StripId(64), v).await
    }
    async fn get_main_fader(&self) -> anyhow::Result<f32> {
        self.get_fader(StripId(64)).await
    }
    async fn set_main_mute(&self, v: bool) -> anyhow::Result<()> {
        self.set_mute(StripId(64), v).await
    }
    async fn get_main_mute(&self) -> anyhow::Result<bool> {
        self.get_mute(StripId(64)).await
    }
    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32> {
        self.read_fx(slot, param, None).await
    }
    async fn set_fx_param(&self, slot: u8, param: u8, value: f32) -> anyhow::Result<()> {
        self.write_fx(slot, param, value).await
    }
    async fn get_mute_group_assign(&self, strip: StripId, group: u8) -> anyhow::Result<bool> {
        ensure!(group < 8, "WING: mute group out of range");
        boolean(self.get_param(strip, &format!("_mg{}", group + 1)).await?)
    }
    async fn set_mute_group_assign(
        &self,
        strip: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        ensure!(group < 8, "WING: mute group out of range");
        self.set_param(
            strip,
            &format!("_mg{}", group + 1),
            ParamValue::Bool(member),
        )
        .await
    }
    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        ensure!(group < 8, "mute group out of range");
        let name = self
            .read(&Mapping {
                path: format!("/mgrp/{}/name", group + 1),
                kind: WireKind::Text(16),
                model: None,
            })
            .await?;
        let ParamValue::Text(name) = name else {
            unreachable!()
        };
        // The console fills in this one itself. It is no name.
        Ok(if name == format!("MGRP.{}", group + 1) {
            String::new()
        } else {
            name
        })
    }
    async fn set_mute_group(&self, group: u8, v: bool) -> anyhow::Result<()> {
        ensure!(group < 8, "mute group out of range");
        self.ensure_writable()?;
        self.session()?
            .send(
                &format!("/mgrp/{}/mute", group + 1),
                vec![OscType::Int(i32::from(v))],
            )
            .await
    }
    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool> {
        ensure!(group < 8, "mute group out of range");
        boolean(
            self.read(&Mapping {
                path: format!("/mgrp/{}/mute", group + 1),
                kind: WireKind::Bool,
                model: None,
            })
            .await?,
        )
    }
    async fn query_info(&self) -> anyhow::Result<MixerInfo> {
        self.link
            .read()
            .unwrap()
            .as_ref()
            .map(|l| l.info.clone())
            .context("WING: not connected")
    }
    async fn snapshot(&self) -> anyhow::Result<MixerSnapshot> {
        let strips = (0..STRIPS as u16).map(|i| async move {
            let id = StripId(i);
            let pan = async {
                match i < 76 {
                    true => number(self.get_param(id, "pan").await?),
                    false => Ok(0.),
                }
            };
            let (name, fader, mute, pan) = futures::try_join!(
                self.get_name(id),
                self.get_fader(id),
                self.get_mute(id),
                pan
            )?;
            Ok::<_, anyhow::Error>(ChannelStrip {
                id,
                name,
                fader,
                mute,
                pan,
            })
        });
        let strips = futures::future::try_join_all(strips).await?;
        Ok(MixerSnapshot { strips })
    }
    async fn recall(&self, snapshot: &MixerSnapshot) -> anyhow::Result<()> {
        // Validate all rows before emitting the first mutation.
        for row in &snapshot.strips {
            mapping(row.id, "fader")?.encode(ParamValue::Float(row.fader))?;
            mapping(row.id, "name")?.encode(ParamValue::Text(row.name.clone()))?;
            if row.id.0 < 76 {
                mapping(row.id, "pan")?.encode(ParamValue::Float(row.pan))?;
            }
        }
        for row in &snapshot.strips {
            if !self.follows_source(row.id).await? {
                self.set_name(row.id, &row.name).await?;
            }
            self.set_fader(row.id, row.fader).await?;
            self.set_mute(row.id, row.mute).await?;
            if row.id.0 < 76 {
                self.set_param(row.id, "pan", ParamValue::Float(row.pan))
                    .await?;
            }
        }
        Ok(())
    }
}
