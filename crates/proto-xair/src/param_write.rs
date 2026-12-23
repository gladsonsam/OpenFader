//! Strip parameter command dispatch.
use super::*;

type SendCheck<'a> = dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync + 'a;

impl XAirDriver {
    /// Full param plane (see [`XAIR_CAPABILITIES`]). Strip roots come from
    /// [`strip_root`]: channels (`/ch/NN`) carry the whole set; FX returns
    /// (`/rtn/N`), buses and LR carry fader/mute/name/color plus the
    /// kind-scoped gate/comp/EQ sets; FX-send masters and DCAs carry
    /// fader/mute/name/color only (catalogue scopes). Every address/codec is
    /// confirmed against the owner XR18 (FW 1.20) — see
    /// XR18 baseline notes for the readback table.
    ///
    /// GR reads ride the param path (`gate_gr`/`comp_gr` serve dB reduction
    /// `>= 0` from the last `/meters/6` blob; no GR query address exists).
    /// `delay_on`/`delay_ms` (X32-only), `hpf_slope` (X32-only), `source`
    /// (input source selection not yet integrated), `icon` (no firmware leaf),
    /// per-channel `eq5_*`
    /// (channels/returns carry 4 bands; `eq5/6_*` ride buses + main),
    /// `aux7/8_*`, `send11..16_*` and all legacy `auxN_mute`/`fxN_mute` plus
    /// the v2 `send1..10_on` (the send block has no on/off leaf and
    /// `/ch/NN/mix/MM/on` is live-silent — baseline T7) stay unsupported.
    pub(super) async fn driver_set_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        self.driver_set_param_checked(strip, param, value, None, None)
            .await
    }

    pub async fn set_send_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.set_send_checked_at(strip, param, value, None, check)
            .await
    }

    pub async fn set_send_checked_at(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: Option<f32>,
        check: &SendCheck<'_>,
    ) -> anyhow::Result<()> {
        generic_send(param)?;
        anyhow::ensure!(
            expected.is_none() || cross_fx_send(strip.0, param).is_some(),
            "Unsupported FX send guard"
        );
        self.driver_set_param_checked(strip, param, value, Some(check), expected)
            .await
    }

    pub async fn set_bus_param_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: &SendCheck<'_>,
    ) -> anyhow::Result<()> {
        self.driver_set_param_checked(strip, param, value, Some(check), None)
            .await
    }

    /// One-argument write on the live session, re-authorized at dispatch.
    async fn send_authorized(
        &self,
        addr: &str,
        arg: OscType,
        authorize: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let guard = self.session().await?;
        guard
            .as_ref()
            .unwrap()
            .send_checked(addr, vec![arg], authorize)
            .await
    }

    async fn driver_set_param_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: Option<&SendCheck<'_>>,
        expected: Option<f32>,
    ) -> anyhow::Result<()> {
        if self.known_model() && param.starts_with("dca") {
            return self
                .write_verified_dca_membership(
                    strip,
                    param,
                    value,
                    None,
                    check.unwrap_or(&|_| Ok(())),
                )
                .await;
        }
        // Input link changes take the exclusive side in write_stereo_link_checked.
        let _dispatch = if param == "link" {
            None
        } else {
            Some(self.bus_dispatch.read().await)
        };
        let _processor = if openfader_core::input_processors::member("channel_processing", param) {
            Some(self.processor_lane.read().await)
        } else {
            None
        };
        self.dispatch_param(strip, param, value, check, expected)
            .await
    }

    /// Caller holds bus dispatch and the relevant processor lane. Recall
    /// keeps both across capture, this same native encoder and readback.
    pub(super) async fn dispatch_param(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        check: Option<&SendCheck<'_>>,
        expected: Option<f32>,
    ) -> anyhow::Result<()> {
        if let Ok((slot, "on")) = generic_send(param) {
            if (1..=10).contains(&slot) {
                anyhow::bail!("xair: send on/off is unsupported");
            }
        }
        let (kind, root) = strip_root(strip.0)?;
        if param == "automix_group" {
            anyhow::ensure!(
                kind == openfader_core::StripKind::In,
                "automix group is input-only"
            );
        }
        if openfader_core::params::find(param).is_some() {
            check_scope(param, kind, strip.0, self.known_model())?;
        }
        let ch = || self.check_channel(strip.0);
        let authorize = || {
            if let Some(check) = check {
                if kind == openfader_core::StripKind::Bus {
                    check(&self.current_output_control_members(strip, param)?)?;
                } else {
                    check(&[strip])?;
                }
            }
            Ok(())
        };
        // Exact native positions avoid reinterpretation by the desk when
        // a captured logarithmic value is encoded a second time. Continuous
        // direct clients still use the ordinary validated encoders below.
        if self.known_model() {
            if let (ParamValue::Float(v), Some(grid)) = (&value, processor_steps::scale(param)) {
                if let Some(raw) = grid.exact_wire(param, *v) {
                    let path = input_processors::address(strip, &root, param)?;
                    return self
                        .session()
                        .await?
                        .as_ref()
                        .unwrap()
                        .send_checked(&path, vec![OscType::Float(raw)], &authorize)
                        .await;
                }
            }
        }
        match (param, value) {
            ("fader", ParamValue::Float(v)) => self.set_fader(strip, v).await,
            ("mute", ParamValue::Bool(m)) => self.set_mute(strip, m).await,
            ("name", ParamValue::Text(n)) if check.is_some() => {
                if self.known_model() {
                    look::validate_name(&n)?;
                }
                self.send_authorized(&strip_config_name(&root), OscType::String(n), &authorize)
                    .await
            }
            ("name", ParamValue::Text(n)) => self.set_name(strip, &n).await,
            ("link", ParamValue::Bool(linked)) => {
                // Keep the low-level codec for standalone transports. Checked
                // callers must use the complete pair transaction.
                anyhow::ensure!(
                    check.is_none(),
                    "Review the stereo pair before changing its link"
                );
                self.write_stereo_link(strip, linked).await.map(|_| ())
            }
            ("pan", ParamValue::Float(pan)) => {
                let wire = mix::pan_to_wire(pan)?;
                let _input_lane = self.input_mix_lane(strip, kind).await?;
                self.send_authorized(&format!("{root}/mix/pan"), OscType::Float(wire), &authorize)
                    .await
            }
            ("lr_assign", ParamValue::Bool(assigned)) => {
                // No leaf on `/lr` (the `/lr/mix` container has no `lr`
                // field) — the scope check above already confines this to
                // channel/FX-return/bus strips.
                self.send_authorized(&mix::mix_lr(&root), codec::bool_arg(assigned), &authorize)
                    .await
            }
            ("color", ParamValue::Float(v)) => {
                let guard = self.session().await?;
                guard
                    .as_ref()
                    .unwrap()
                    .send_checked(
                        &look::strip_color(&root),
                        vec![look::color_to_arg(v)?],
                        &authorize,
                    )
                    .await
            }
            ("icon", ParamValue::Float(v)) => {
                let guard = self.session().await?;
                guard
                    .as_ref()
                    .unwrap()
                    .send_checked(
                        &look::strip_icon(&root),
                        vec![look::icon_to_arg(v)?],
                        &authorize,
                    )
                    .await
            }
            ("gate_on", ParamValue::Bool(on)) => {
                self.send_authorized(&format!("{root}/gate/on"), codec::bool_arg(on), &authorize)
                    .await
            }
            ("comp_on", ParamValue::Bool(on)) => {
                self.send_authorized(&format!("{root}/dyn/on"), codec::bool_arg(on), &authorize)
                    .await
            }
            ("eq_on", ParamValue::Bool(on)) => {
                self.send_authorized(&eq::eq_on_r(&root), codec::bool_arg(on), &authorize)
                    .await
            }
            (p, ParamValue::Float(v)) if p.starts_with("eq") => {
                let (band, leaf) = eq_leaf(p)?;
                check_eq_band(kind, band)?;
                let (addr, arg) = match leaf {
                    "gain" => (
                        eq::eq_gain_r(&root, band)?,
                        OscType::Float(eq::gain_db_to_wire(v)?),
                    ),
                    "freq" => (
                        eq::eq_freq_r(&root, band)?,
                        OscType::Float(eq::freq_hz_to_wire(v)?),
                    ),
                    "q" => (eq::eq_q_r(&root, band)?, OscType::Float(eq::q_to_wire(v)?)),
                    "type" => (eq::eq_type_r(&root, band)?, eq::eqtype_to_arg(v)?),
                    _ => anyhow::bail!("{}: unknown param {p:?}", self.name()),
                };
                self.send_authorized(&addr, arg, &authorize).await
            }
            (p, ParamValue::Float(v))
                if matches!(p, "gate_mode" | "gate_key_src" | "gate_filter_type") =>
            {
                let (addr, arg) = match p {
                    "gate_mode" => (
                        gate::gate_mode(&root),
                        gate::int_leaf_to_arg(v, gate::GATE_MODE_MIN, gate::GATE_MODE_MAX, "mode")?,
                    ),
                    "gate_key_src" => (
                        gate::gate_key_src(&root),
                        gate::int_leaf_to_arg(
                            v,
                            gate::GATE_KEY_SRC_MIN,
                            gate::GATE_KEY_SRC_MAX,
                            "keysrc",
                        )?,
                    ),
                    _ => (
                        gate::gate_filter_type(&root),
                        gate::int_leaf_to_arg(
                            v,
                            gate::GATE_FILTER_TYPE_MIN,
                            gate::GATE_FILTER_TYPE_MAX,
                            "filter type",
                        )?,
                    ),
                };
                self.send_authorized(&addr, arg, &authorize).await
            }
            ("gate_filter_on", ParamValue::Bool(on)) => {
                self.send_authorized(
                    &gate::gate_filter_on(&root),
                    codec::bool_arg(on),
                    &authorize,
                )
                .await
            }
            ("gate_filter_freq", ParamValue::Float(v)) => {
                let wire = gate::filter_hz_to_wire(v)?;
                self.send_authorized(
                    &gate::gate_filter_freq(&root),
                    OscType::Float(wire),
                    &authorize,
                )
                .await
            }
            (p, ParamValue::Float(v)) if p.starts_with("gate_") => {
                let addr = match p {
                    "gate_thr" => (
                        gate::gate_thr(&root),
                        gate::lin_to_wire(v, gate::GATE_THR_MIN_DB, gate::GATE_THR_MAX_DB, "thr")?,
                    ),
                    "gate_range" => (
                        gate::gate_range(&root),
                        gate::lin_to_wire(
                            v,
                            gate::GATE_RANGE_MIN_DB,
                            gate::GATE_RANGE_MAX_DB,
                            "range",
                        )?,
                    ),
                    "gate_att" => (
                        gate::gate_attack(&root),
                        gate::lin_to_wire(
                            v,
                            gate::GATE_ATT_MIN_MS,
                            gate::GATE_ATT_MAX_MS,
                            "attack",
                        )?,
                    ),
                    "gate_hold" => (
                        gate::gate_hold(&root),
                        gate::log_to_wire(
                            v,
                            gate::GATE_HOLD_MIN_MS,
                            gate::GATE_HOLD_MAX_MS,
                            "hold",
                        )?,
                    ),
                    "gate_rel" => (
                        gate::gate_release(&root),
                        gate::log_to_wire(
                            v,
                            gate::GATE_REL_MIN_MS,
                            gate::GATE_REL_MAX_MS,
                            "release",
                        )?,
                    ),
                    _ => anyhow::bail!("{}: unknown param {p:?}", self.name()),
                };
                self.send_authorized(&addr.0, OscType::Float(addr.1), &authorize)
                    .await
            }
            (p, ParamValue::Float(v))
                if matches!(
                    p,
                    "comp_thr"
                        | "comp_knee"
                        | "comp_makeup"
                        | "comp_att"
                        | "comp_hold"
                        | "comp_rel"
                        | "comp_mix"
                ) =>
            {
                let (addr, wire) = match p {
                    "comp_thr" => (
                        comp::comp_thr(&root),
                        comp::lin_to_wire(v, comp::COMP_THR_MIN_DB, comp::COMP_THR_MAX_DB, "thr")?,
                    ),
                    "comp_knee" => (comp::comp_knee(&root), comp::knee_to_wire(v)?),
                    "comp_makeup" => (
                        comp::comp_makeup(&root),
                        comp::lin_to_wire(
                            v,
                            comp::COMP_MAKEUP_MIN_DB,
                            comp::COMP_MAKEUP_MAX_DB,
                            "makeup",
                        )?,
                    ),
                    "comp_att" => (
                        comp::comp_attack(&root),
                        comp::lin_to_wire(
                            v,
                            comp::COMP_ATT_MIN_MS,
                            comp::COMP_ATT_MAX_MS,
                            "attack",
                        )?,
                    ),
                    "comp_hold" => (
                        comp::comp_hold(&root),
                        comp::log_to_wire(
                            v,
                            comp::COMP_HOLD_MIN_MS,
                            comp::COMP_HOLD_MAX_MS,
                            "hold",
                        )?,
                    ),
                    "comp_rel" => (
                        comp::comp_release(&root),
                        comp::log_to_wire(
                            v,
                            comp::COMP_REL_MIN_MS,
                            comp::COMP_REL_MAX_MS,
                            "release",
                        )?,
                    ),
                    _ => (
                        comp::comp_mix(&root),
                        comp::lin_to_wire(v, comp::COMP_MIX_MIN, comp::COMP_MIX_MAX, "mix")?,
                    ),
                };
                self.send_authorized(&addr, OscType::Float(wire), &authorize)
                    .await
            }
            ("comp_ratio", ParamValue::Float(v)) => {
                let idx = comp::ratio_to_index(v)?;
                self.send_authorized(&comp::comp_ratio(&root), OscType::Int(idx), &authorize)
                    .await
            }
            (p, ParamValue::Float(v))
                if matches!(
                    p,
                    "comp_mode" | "comp_det" | "comp_env" | "comp_key_src" | "comp_filter_type"
                ) =>
            {
                let (addr, arg) = match p {
                    "comp_mode" => (
                        comp::comp_mode(&root),
                        comp::int_leaf_to_arg(v, comp::COMP_MODE_MIN, comp::COMP_MODE_MAX, "mode")?,
                    ),
                    "comp_det" => (
                        comp::comp_det(&root),
                        comp::int_leaf_to_arg(v, comp::COMP_DET_MIN, comp::COMP_DET_MAX, "det")?,
                    ),
                    "comp_env" => (
                        comp::comp_env(&root),
                        comp::int_leaf_to_arg(v, comp::COMP_ENV_MIN, comp::COMP_ENV_MAX, "env")?,
                    ),
                    "comp_key_src" => (
                        comp::comp_key_src(&root),
                        comp::int_leaf_to_arg(v, 0, 22, "keysrc")?,
                    ),
                    _ => (
                        comp::comp_filter_type(&root),
                        comp::int_leaf_to_arg(v, 0, 8, "filter type")?,
                    ),
                };
                self.send_authorized(&addr, arg, &authorize).await
            }
            ("comp_auto", ParamValue::Bool(on)) => {
                self.send_authorized(&comp::comp_auto(&root), codec::bool_arg(on), &authorize)
                    .await
            }
            ("comp_filter_on", ParamValue::Bool(on)) => {
                self.send_authorized(
                    &comp::comp_filter_on(&root),
                    codec::bool_arg(on),
                    &authorize,
                )
                .await
            }
            ("comp_filter_freq", ParamValue::Float(v)) => {
                let wire = gate::filter_hz_to_wire(v)?;
                self.send_authorized(
                    &comp::comp_filter_freq(&root),
                    OscType::Float(wire),
                    &authorize,
                )
                .await
            }
            (p, ParamValue::Float(v)) if p.starts_with("aux") => {
                let n = aux_send(p)?;
                let ch = ch()?;
                let wire = mix::send_db_to_wire(v)?;
                let guard = self.session().await?;
                guard
                    .as_ref()
                    .unwrap()
                    .send(
                        &mix::send_level(ch, mix::aux_slot(n)?)?,
                        vec![OscType::Float(wire)],
                    )
                    .await
            }
            (p, ParamValue::Float(v)) if p.starts_with("fx") => {
                let n = fx_send(p)?;
                let ch = ch()?;
                let wire = mix::send_db_to_wire(v)?;
                let guard = self.session().await?;
                guard
                    .as_ref()
                    .unwrap()
                    .send(
                        &mix::send_level(ch, mix::fx_slot(n)?)?,
                        vec![OscType::Float(wire)],
                    )
                    .await
            }
            (p, value) if p.starts_with("send") => {
                let (slot, leaf) = generic_send(p)?;
                // Use the same scoped address as query and push, including /rtn/aux.
                let addr = sync_decode::address(strip.0, p)
                    .ok_or_else(|| anyhow::anyhow!("xair: unsupported send {p:?}"))?;
                let arg = match (leaf, value) {
                    ("level", ParamValue::Float(db)) => OscType::Float(mix::send_db_to_wire(db)?),
                    ("tap", ParamValue::Float(v)) => {
                        anyhow::ensure!(
                            slot <= mix::AUX_SENDS || v != mix::TAP_MAX as f32,
                            "FX sends cannot select subgroup mode"
                        );
                        mix::tap_to_arg(v)?
                    }
                    ("pan", ParamValue::Float(v)) => OscType::Float(mix::pan_to_wire(v)?),
                    ("grpon", ParamValue::Bool(on)) => codec::bool_arg(on),
                    _ => anyhow::bail!("{}: invalid value for {p:?}", self.name()),
                };
                if let Some((source, destination)) = cross_fx_send(strip.0, p) {
                    anyhow::ensure!(check.is_some(), "FX return sends require a guarded write");
                    let session = self.session().await?.as_ref().unwrap().clone();
                    return self
                        .send_fx_route(
                            &session,
                            fx_routes::Change::Cross {
                                source,
                                destination,
                                expected,
                            },
                            &addr,
                            arg,
                            &|| self.authorize_send(strip, slot.into(), check),
                        )
                        .await;
                }
                let guard = self.session().await?;
                guard
                    .as_ref()
                    .unwrap()
                    .send_checked(&addr, vec![arg], &|| {
                        // Cross-return reductions use their own live proof
                        // above, even when a slot is already inserted.
                        if slot > mix::AUX_SENDS && check.is_some() && self.known_model() {
                            self.fx_send_revision(slot - mix::AUX_SENDS)?;
                        }
                        self.authorize_send_field(strip, slot.into(), p, check)
                    })
                    .await
            }
            ("gain", ParamValue::Float(db)) => {
                let _ = db;
                anyhow::bail!("xair: preamp write requires captured active source")
            }
            ("phantom", ParamValue::Bool(on)) => {
                let _ = on;
                anyhow::bail!("xair: preamp write requires captured active source")
            }
            ("usbreturn", ParamValue::Float(_)) => {
                anyhow::bail!("xair: USB return requires guarded input routing")
            }
            (input::RETURN_TRIM_ID, _) => {
                anyhow::bail!("xair: USB return trim requires the current source and value")
            }
            ("trim", ParamValue::Float(db)) => {
                let ch = self.check_channel(strip.0)?;
                let wire = if self.known_model() {
                    input::return_trim_to_wire(db)?
                } else {
                    input::rtntrim_db_to_wire(db)?
                };
                self.send_authorized(&input::preamp_rtntrim(ch), OscType::Float(wire), &authorize)
                    .await
            }
            ("polarity", ParamValue::Bool(on)) => {
                let ch = self.check_channel(strip.0)?;
                self.send_authorized(&input::preamp_invert(ch), codec::bool_arg(on), &authorize)
                    .await
            }
            ("hpf_on", ParamValue::Bool(on)) => {
                let ch = self.check_channel(strip.0)?;
                self.send_authorized(&input::preamp_hpf_on(ch), codec::bool_arg(on), &authorize)
                    .await
            }
            ("hpf_freq", ParamValue::Float(hz)) => {
                let ch = self.check_channel(strip.0)?;
                let wire = input::hpf_hz_to_wire(hz)?;
                self.send_authorized(&input::preamp_hpf(ch), OscType::Float(wire), &authorize)
                    .await
            }
            ("automix_weight", ParamValue::Float(w)) => {
                // The API keeps the normalized wire value. The driver
                // publishes the corresponding engineering-unit display.
                let guard = self.session().await?;
                anyhow::ensure!(self.known_model(), "xair: automix weight unavailable");
                guard
                    .as_ref()
                    .unwrap()
                    .send_checked(
                        &automix::automix_weight(&root),
                        vec![OscType::Float(automix::weight_to_wire(w)?)],
                        &authorize,
                    )
                    .await
            }
            ("automix_on", ParamValue::Bool(on)) => {
                anyhow::ensure!(self.known_model(), "xair: automix unavailable");
                // No standalone leaf: read the container (keeping the
                // current weight) and rewrite it with the new enable bit.
                // Two queries, one write — the enable survives verbatim.
                let session = self.live_session().await?;
                let reply = session.query(&automix::automix(&root)).await?;
                let (group, w) = automix::automix_group_from_msg(&reply)?;
                let next = if on {
                    if group == 0 {
                        1
                    } else {
                        group
                    }
                } else {
                    0
                };
                session
                    .send(
                        &automix::automix(&root),
                        vec![OscType::Int(next), OscType::Float(w)],
                    )
                    .await
            }
            ("automix_group", ParamValue::Float(value)) => {
                anyhow::ensure!(
                    value.is_finite() && value.fract() == 0.0 && (0.0..=2.0).contains(&value),
                    "invalid automix group"
                );
                let guard = self.session().await?;
                anyhow::ensure!(self.known_model(), "xair: automix group unavailable");
                guard
                    .as_ref()
                    .unwrap()
                    .send_checked(
                        &automix::group_address(&root),
                        vec![OscType::Int(value as i32)],
                        &authorize,
                    )
                    .await
            }
            (p, ParamValue::Bool(member)) if p.starts_with("dca") => {
                anyhow::ensure!(!self.known_model(), "Use a reviewed DCA assignment");
                // Read-modify-write on the `{root}/grp/dca` bitmask (the
                // desk has no per-group leaf). Out-of-range groups and
                // upper bits never reach the desk (see `groups`).
                let group = dca_assign(p)?;
                // Two quick changes must not both start from the old mask.
                let _group = self.mute_group_write.lock().await;
                let guard = self.session().await?;
                let session = guard.as_ref().unwrap();
                let reply = session.query(&groups::grp_dca(&root)).await?;
                let mask = groups::mask_from_msg(&reply)?;
                let next = groups::mask_with(mask, group, member, "dca")?;
                session
                    .send_checked(
                        &groups::grp_dca(&root),
                        vec![OscType::Int(next)],
                        &authorize,
                    )
                    .await
            }
            ("insert_on", ParamValue::Bool(on)) => {
                // Insert bypass switch (`{root}/insert/on`, rig-verified
                // 2026-10-20). The scope check above already confined this
                // to channel/bus/main strips (returns/sends/masters have no
                // insert leaf — the desk is silent there).
                let session = self.session().await?.as_ref().unwrap().clone();
                self.send_fx_route(
                    &session,
                    fx_routes::Change::Insert(None),
                    &insert::insert_on(&root),
                    codec::bool_arg(on),
                    &authorize,
                )
                .await
            }
            ("insert_sel", ParamValue::Float(v)) => {
                // Insert select (`{root}/insert/sel`, raw int `0..=8`,
                // rig-verified 2026-10-20 — NOT 1..4 FX slots, so no slot
                // mapping is asserted). Same scoping as `insert_on`.
                let arg = insert::sel_to_arg(v)?;
                let session = self.session().await?.as_ref().unwrap().clone();
                self.send_fx_route(
                    &session,
                    fx_routes::Change::Insert(None),
                    &insert::insert_sel(&root),
                    arg,
                    &authorize,
                )
                .await
            }
            (p, _) => anyhow::bail!("{}: unknown param {p:?}", self.name()),
        }
    }
}

impl XAirDriver {
    pub(super) fn authorize_send(
        &self,
        strip: StripId,
        slot: u16,
        check: Option<&SendCheck<'_>>,
    ) -> anyhow::Result<()> {
        self.authorize_send_field(strip, slot, "send", check)
    }

    fn authorize_send_field(
        &self,
        strip: StripId,
        slot: u16,
        field: &str,
        check: Option<&SendCheck<'_>>,
    ) -> anyhow::Result<()> {
        if slot > u16::from(mix::AUX_SENDS) {
            let Some(key) = self.fx_send_master_key(slot) else {
                anyhow::ensure!(
                    strip.0 < addrs::INPUT_CHANNELS && check.is_none(),
                    "FX send destination unavailable"
                );
                return Ok(());
            };
            if let Some(check) = check {
                let index = openfader_core::strip_index_for_key(&XAIR_TOPOLOGY, &key)
                    .ok_or_else(|| anyhow::anyhow!("missing FX send master {key}"))?;
                let mut members = self.stereo_control_members(strip, "send")?;
                members.push(StripId(u16::try_from(index)?));
                check(&members)?;
            }
            return Ok(());
        }
        let Some(check) = check else {
            return Ok(());
        };
        let topology = self.topology();
        let first = ((slot - 1) / 2) * 2 + 1;
        let mut buses = Vec::new();
        for n in first..=first + 1 {
            let key = openfader_core::strip_key("bus", n);
            let index = openfader_core::strip_index_for_key(&topology, &key)
                .ok_or_else(|| anyhow::anyhow!("missing bus strip {key}"))?;
            anyhow::ensure!(
                index < self.strip_count()
                    && index <= u16::MAX as usize
                    && strip_root(index as u16)?.1 == format!("/bus/{n}"),
                "invalid bus mapping {key}"
            );
            buses.push(StripId(index as u16));
        }
        let pair = usize::from((slot - 1) / 2);
        let unlinked = self
            .bus_link_pending
            .load(std::sync::atomic::Ordering::Acquire)
            & (1 << pair)
            == 0
            && self.bus_link_cache.lock().unwrap()[pair]
                .1
                .is_some_and(|(at, linked)| {
                    !linked && at.elapsed() <= std::time::Duration::from_secs(5)
                });
        let mut members = self.direct_control_members(strip, field)?;
        if unlinked {
            members.push(buses[usize::from((slot - 1) % 2)]);
        } else {
            members.extend(buses);
        }
        check(&members)
    }
}
