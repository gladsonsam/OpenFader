//! Capabilities operations.

use super::*;
use openfader_core::FaderRounding;

impl Engine {
    /// catalogue filtered by the driver's capabilities, `unsupported` the
    /// rest in catalogue order; `topology` + `meter_taps` are additive
    /// (old fields byte-identical). Both sides resolve through the
    /// driver's merged [`ParamRegistry`](params::ParamRegistry), so
    /// provider-contributed rows ride `caps` once the driver lists them in
    /// its capabilities.
    pub(super) fn caps_message(&self) -> Event {
        self.caps_message_filtered(false)
    }

    /// Slim `caps` for the attach snapshot: identical to
    /// [`caps_message`](Engine::caps_message) except `params` carries only
    /// the essentials lane (`fader`/`mute`/`name`/`pan`/`color`, the ids
    /// first paint and strip interaction resolve) instead of the ~180-row
    /// catalogue (~30 KB, three quarters of the snapshot). The full
    /// catalogue follows on the client's first `hello` (sent right after
    /// subscribe on every transport) as a unicast `caps` rebroadcast, the
    /// same frame shape as a param-drop caps update, which every consumer
    /// already applies idempotently, and `push_snapshot` (resume) keeps
    /// the full frame, so a resumed UI never downgrades its catalogue.
    pub(super) fn caps_slim_message(&self) -> Event {
        self.caps_message_filtered(true)
    }

    /// Shared `caps` builder: `slim` selects the essentials-only `params`
    /// (see [`caps_slim_message`](Engine::caps_slim_message)); every other
    /// field is identical in both shapes.
    pub(super) fn caps_message_filtered(&self, slim: bool) -> Event {
        let driver = self.active_driver();
        let supported = self.driver_capabilities(&driver);
        let reg = self.registry(&driver);
        let dropped = self.param_dropped.read().unwrap();
        let live: Vec<&&str> = supported
            .iter()
            .filter(|id| !dropped.contains(&(driver.clone(), id.to_string())))
            .filter(|id| !slim || is_essentials_id(id))
            .collect();
        let presentations = self.drv(&driver).param_presentations();
        let labels = self.drv(&driver).param_label_overrides();
        let params: Vec<ParamDef> = live
            .iter()
            .filter_map(|id| reg.find(id).map(|def| {
                let mut frame = param_def_frame(def, self.drv(&driver).param_scope_tags(def));
                if let Some(value) = self.drv(&driver).param_numeric_default(def.id) {
                    if reg.validate(def.id, &ParamValue::Float(value)).is_ok() {
                        frame.default = json!(value);
                    }
                }
                if let Some((_, label)) = labels.iter().find(|(id, label)| *id == def.id && !label.is_empty()) {
                    frame.label.clone_from(label);
                }
                let swatches = self.drv(&driver).param_swatches(def.id);
                let symbols = self.drv(&driver).param_symbols(def.id);
                let text = self.drv(&driver).param_text_rules(def.id);
                frame.presentations = presentations.iter().filter(|p| p.id == def.id).map(|p| {
                    json!({
                        "when": p.when.map(presentation_condition_frame),
                        "hidden": p.hidden,
                        "curve": p.curve,
                        "limiter_value": p.limiter_value,
                        "value_labels": p.value_labels.iter().map(|c| json!({"value": c.value, "label": c.label})).collect::<Vec<_>>(),
                        "choices": p.choices.iter().map(|c| json!({"value": c.value, "label": c.label})).collect::<Vec<_>>()
                    })
                }).collect();
                // This parameter-scoped descriptor narrows applicability to exact strip keys.
                if let Some(indices) = self.drv(&driver).param_applicable_strips(def.id) {
                    let topology = self.driver_topology(&driver);
                    let keys: Vec<_> = indices.into_iter().filter_map(|index|
                        openfader_core::strip_key_for_index(&topology, index as usize)).collect();
                    frame.presentations.insert(0, json!({"applicable_strip_keys": keys}));
                }
                let kind_ranges: Vec<_> = self.drv(&driver).param_kind_ranges().iter()
                    .filter(|range| range.id == def.id && range.min.is_finite() && range.max.is_finite() && range.min < range.max)
                    .map(|range| json!({"kind": range.kind.as_str(), "min": range.min, "max": range.max}))
                    .collect();
                if !kind_ranges.is_empty() {
                    frame.presentations.insert(0, json!({"kind_ranges": kind_ranges}));
                }
                if let Some(slot) = def.id.strip_prefix("send").and_then(|id| id.strip_suffix("_level")).and_then(|id| id.parse::<u16>().ok()) {
                    if let Some(destination) = self.drv(&driver).send_destination(slot) {
                        let mut destination = json!(destination);
                        if let Some((id, active, assignment)) = self.drv(&driver).send_mode_control(slot) {
                            destination["mode_control"] = json!({ "id": id, "active": active, "assignment": assignment });
                        }
                        frame.presentations.insert(0, json!({ "destination": destination }));
                    }
                }
                let linked_control = self.drv(&driver).linked_control(def.id);
                let paired_preset = self.drv(&driver).paired_preset_field(def.id);
                if linked_control.is_some() || paired_preset {
                    let mut row = json!({});
                    if let Some(control) = linked_control {
                        row["linked_control"] = json!(control);
                    }
                    if paired_preset {
                        row["paired_preset"] = json!(true);
                        if self.drv(&driver).paired_channel_guard() {
                            row["paired_channel"] = json!(true);
                        }
                    }
                    let fields = self.drv(&driver).linked_edit_fields(def.id);
                    if !fields.is_empty() {
                        row["linked_fields"] = json!(fields);
                        let group = self.drv(&driver).linked_edit_group(def.id);
                        if !group.is_empty() {
                            row["linked_group"] = json!(group);
                        }
                    }
                    if let Some(required) = self.drv(&driver).send_edit_fields(def.id) {
                        row["send_fields"] = json!(required);
                    }
                    frame.presentations.insert(0, row);
                }
                if let Some(key) = self.drv(&driver).param_assigns_to(def.id) {
                    frame.presentations.insert(0, json!({ "assigns_to": key }));
                }
                if let Some(group) = self.drv(&driver).param_recall_group(def.id) {
                    frame.presentations.insert(0, json!({ "recall_group": group }));
                }
                let detents = self.drv(&driver).param_detents(def.id);
                if !detents.is_empty() {
                    let runs: Vec<_> = detents.into_iter().map(|(end, intervals)| {
                        json!({ "end": end, "intervals": intervals })
                    }).collect();
                    frame.presentations.insert(0, json!({ "detents": runs }));
                }
                if def.id == "fader" {
                    let drv = self.drv(&driver);
                    let steps = drv.fader_grid();
                    let own = drv.mix_draft_grid().filter(|_| drv.mix_draft_connection().is_some());
                    for (name, grid) in [
                        ("fader_quantization", steps),
                        // Only where a draft has steps of its own.
                        ("draft_quantization", own.filter(|_| own != steps)),
                    ] {
                        let Some(grid) = grid.filter(|g| g.valid()) else {
                            continue;
                        };
                        let rule = match grid.rounding {
                            FaderRounding::Truncate(scale) => json!({
                                "intervals": grid.intervals, "truncate_scale": scale
                            }),
                            FaderRounding::Nearest => json!({
                                "intervals": grid.intervals, "nearest": true
                            }),
                        };
                        frame.presentations.insert(0, json!({ name: rule }));
                    }
                }
                if let Some((intervals, logarithmic)) = self.drv(&driver).param_grid(def.id) {
                    if intervals > 0 && def.max > def.min && (!logarithmic || def.min > 0.) {
                        frame.presentations.insert(0, json!({ "grid": { "intervals": intervals, "log": logarithmic } }));
                    }
                }
                if let Some(step) = self.drv(&driver).processor_group_step(def.id) {
                    if step.is_finite() && step > 0.0 && step <= def.max - def.min {
                        frame.presentations.insert(0, json!({ "group_step": step }));
                    }
                }
                if let Some(step) = self.drv(&driver).param_step(def.id) {
                    if step.is_finite() && step > 0.0 && step <= def.max - def.min {
                        frame.presentations.insert(0, json!({ "step": step }));
                    }
                }
                for row in self.drv(&driver).param_steps_while(def.id) {
                    let inside = def.min <= row.min && row.min < row.max && row.max <= def.max;
                    if inside && row.step > 0.0 && row.step <= row.max - row.min {
                        frame.presentations.push(json!({
                            "when": presentation_condition_frame(row.when),
                            "range": { "min": row.min, "max": row.max },
                            "step": row.step,
                        }));
                    }
                }
                if let Some((min, max, unit)) = self.drv(&driver).param_numeric_display(def.id) {
                    if min.is_finite() && max.is_finite() && min < max {
                        frame.presentations.insert(0, json!({ "numeric_display": {
                            "min": min, "max": max, "unit": unit,
                        }}));
                    }
                }
                if !swatches.is_empty() {
                    frame.presentations.insert(0, json!({
                        "swatches": swatches.iter().map(|s| {
                            let mut row = json!({
                                "value": s.value, "label": s.label, "rgb": s.rgb,
                            });
                            if self.drv(&driver).swatch_inverted(def.id, s.value) {
                                row["inverted"] = json!(true);
                            }
                            row
                        }).collect::<Vec<_>>()
                    }));
                }
                if !symbols.is_empty() {
                    frame.presentations.insert(0, json!({
                        "symbols": symbols.iter().map(|s| json!({
                            "value": s.value, "label": s.label, "symbol": s.symbol,
                        })).collect::<Vec<_>>()
                    }));
                }
                if let Some(text) = text {
                    frame.presentations.insert(0, json!({
                        "text": { "max_utf8_bytes": text.max_utf8_bytes,
                            "allow_empty": text.allow_empty,
                            "allow_edge_whitespace": text.allow_edge_whitespace }
                    }));
                }
                frame
            }))
            .collect();
        let mut unsupported: Vec<String> = reg
            .iter()
            .map(|d| d.id.to_string())
            .filter(|id| {
                !supported.contains(&id.as_str()) || dropped.contains(&(driver.clone(), id.clone()))
            })
            .collect();
        unsupported.sort();
        let topo_fams = self.driver_topology(&driver);
        let connected = self.drv(&driver).connected_inputs();
        let topology = topo_fams
            .iter()
            .map(|f| crate::protocol::TopologyFamily {
                key: f.key.to_string(),
                kind: f.kind.as_str().to_string(),
                label: f.label.to_string(),
                first: f.first,
                count: f.count,
                name_prefix: f.name_prefix.to_string(),
                color_default: f.color_default,
                params_scope: self.drv(&driver).family_scope_tags(f),
                strip_keys: (f.first..f.first + f.count)
                    .filter_map(|i| openfader_core::strip_key_for_index(&topo_fams, i))
                    .collect(),
                strip_places: (0..f.count)
                    .map_while(|i| self.drv(&driver).strip_place(f, i))
                    .collect(),
                connected: connected
                    .filter(|n| f.kind == openfader_core::StripKind::In && *n < f.count),
                metered: Some(self.drv(&driver).metered_strips(f)).filter(|n| *n < f.count),
                input_level: self.drv(&driver).input_level(f),
            })
            .collect();
        Event::Caps {
            factory_processor_presets: self.drv(&driver).factory_processor_presets(),
            guarded_processor_targets: self.drv(&driver).guarded_processor_targets(),
            input_link_preview: self.drv(&driver).input_link_preview(),
            setup_actions: self.drv(&driver).setup_actions(),
            input_processor_guard: self.drv(&driver).input_processor_guard(),
            channel_processing_guard: self.drv(&driver).channel_processing_guard(),
            driver: driver.clone(),
            params,
            unsupported,
            topology,
            stereo_pairs: self.drv(&driver).stereo_pairs(),
            meter_taps: self.driver_meter_taps(&driver),
            dynamics_meters: self.drv(&driver).poll_dynamics_meters().is_some(),
            dynamics_meter_channels: self.drv(&driver).dynamics_meter_channels(),
            console_controls: self
                .drv(&driver)
                .console_controls_capability()
                .available,
            monitor_page: Some(self.drv(&driver).monitor_page()).filter(|page| !page.is_empty()),
            shown_first: self.drv(&driver).poll_shown_take(1) > 0,
            functions: self.optional_functions(&driver),
            fx: self.fx_caps(&driver),
            routing: self.routing_caps(&driver),
            groups: self.groups_caps(&driver),
            files: self.files_caps(&driver),
            native_snapshots: self.native_caps(&driver),
            fader_law: self.drv(&driver).fader_law().map(|law| crate::protocol::FaderLawCaps {
                lowest_db: law.lowest_db(),
                off_position: 0.0,
            }),
        }
    }

    /// The optional functions the driver implements for this mixer. `None` while
    /// the mixer is away: drivers know their functions from its identity.
    fn optional_functions(&self, driver: &str) -> Option<Vec<String>> {
        let drv = self.drv(driver);
        if drv.is_hardware() && self.link.read().unwrap().state != "connected" {
            return None;
        }
        let copy = drv.mix_copy_capabilities();
        let functions = [
            ("mix_copy", copy.is_some()),
            (
                "monitor_presets",
                copy.is_some_and(|caps| caps.preset_layout.is_some()),
            ),
            ("send_taps", drv.send_tap_batch_capabilities().is_some()),
            ("monitor_groups", drv.monitor_group_capabilities().is_some()),
            ("fixed_mix_levels", drv.target_mix_capabilities().is_some()),
            ("local_groups", drv.local_group_profile().is_some()),
            (
                "shared_groups",
                self.data_dir.is_some() && drv.local_group_profile().is_some(),
            ),
            // Those of every mix, changed one at a time.
            (
                "shared_mix_groups",
                self.data_dir.is_some()
                    && (drv.local_group_profile().is_some()
                        || drv.monitor_group_capabilities().is_some()),
            ),
            ("mix_draft", drv.mix_draft_connection().is_some()),
            ("layer_actions", drv.layer_actions_available()),
            ("scene_controls", drv.scene_controls_available()),
            ("mixer_name", drv.mixer_name_changes().is_some()),
            ("stored_lan", drv.lan_capabilities().is_some()),
            ("mixer_check", drv.can_be_checked()),
            ("main_mute", drv.main_mute_available()),
            ("scene_fade", drv.follows_hands()),
            ("level_fade", drv.follows_hands()),
            ("prepared_shows", !drv.offline_models().is_empty()),
        ]
        .into_iter()
        .filter(|(_, present)| *present)
        .map(|(name, _)| name.to_string())
        .collect();
        Some(functions)
    }

    // ================= R2: devices / link / info =================

    /// This client's meter-tap preference (set by `hello {"taps":true}`).
    pub fn client_taps(&self, id: &str) -> bool {
        self.clients.read().unwrap().get(id).is_some_and(|e| e.taps)
    }

    /// True while any connected client negotiated meter taps.
    pub(super) fn any_taps_client(&self) -> bool {
        let clients = self.clients.read().unwrap();
        clients.values().any(|e| e.taps && !e.quiet && e.meters)
    }

    /// Changes when a client joins or wants meters again. It needs every
    /// current value then, not only the next change.
    pub(super) fn meter_audience(&self) -> u64 {
        self.next_client.load(Ordering::Relaxed) + self.meters_wanted.load(Ordering::Relaxed)
    }

    /// Whether there are clients and nobody looks at any of them.
    pub(super) fn all_quiet(&self) -> bool {
        let clients = self.clients.read().unwrap();
        !clients.is_empty() && clients.values().all(|e| e.quiet)
    }

    /// While nobody looks, the loops that keep up with the mixer take a longer
    /// pause here. It ends at once when somebody looks again.
    pub(super) async fn rest_unseen(&self) {
        const REST: Duration = Duration::from_millis(500);
        let looked = self.looked_at.notified();
        tokio::pin!(looked);
        // First, so that nobody comes between the look and the pause.
        looked.as_mut().enable();
        if self.all_quiet() {
            let _ = tokio::time::timeout(REST, looked).await;
        }
    }

    /// Max concurrent poller queries for one tick (config override or
    /// per-driver default; clamped to 1..=16). Unknown providers use one query.
    pub fn max_inflight(&self, driver: &str) -> usize {
        let Some(registered) = self.drivers.get(driver) else {
            return 1;
        };
        self.poll_inflight
            .unwrap_or_else(|| registered.driver.poll_inflight())
            .clamp(1, 16)
    }

    /// Reads in flight while a mixer loads after connecting.
    pub(super) fn load_inflight(&self, driver: &str) -> usize {
        self.poll_inflight
            .unwrap_or_else(|| self.drv(driver).load_inflight())
            .clamp(1, 2048)
    }

    /// Adaptive effective inflight: halves while the batch-RTT EMA exceeds
    /// the poll tick (the desk is saturated, back off instead of piling
    /// on), otherwise the configured max.
    pub fn effective_inflight(&self, driver: &str) -> usize {
        let max = self.max_inflight(driver);
        let ema_us = self.rtt_ema_us.load(Ordering::Relaxed);
        let tick_us = self.poll_interval.as_micros() as u64;
        if tick_us > 0 && ema_us > tick_us {
            (max / 2).max(1)
        } else {
            max
        }
    }
}

/// Serialize provider conditions without coupling the core catalogue to JSON.
pub(super) fn presentation_condition_frame(condition: params::ParamCondition) -> Value {
    use params::ParamCondition::*;
    match condition {
        Equals { id, value } => json!({"id": id, "value": value}),
        Range { id, min, max } => json!({"id": id, "min": min, "max": max}),
        All { all } => {
            json!({"all": all.iter().copied().map(presentation_condition_frame).collect::<Vec<_>>()})
        }
        Any { any } => {
            json!({"any": any.iter().copied().map(presentation_condition_frame).collect::<Vec<_>>()})
        }
    }
}

/// One `caps` catalogue entry.
pub(super) fn param_def_frame(def: &params::ParamDef, scopes: Vec<String>) -> ParamDef {
    use params::ParamKind;
    let (min, max) = match def.kind {
        ParamKind::Float | ParamKind::Enum => (json!(def.min), json!(def.max)),
        ParamKind::Bool | ParamKind::Text => (Value::Null, Value::Null),
    };
    ParamDef {
        id: def.id.to_string(),
        kind: def.kind.as_str().to_string(),
        scope: def.scope.as_str().to_string(),
        scopes,
        min,
        max,
        unit: def.unit.to_string(),
        default: param_value_json(&def.default.as_param_value()),
        label: def.label.to_string(),
        presentations: Vec::new(),
    }
}
