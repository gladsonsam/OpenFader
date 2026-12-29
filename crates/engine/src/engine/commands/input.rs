//! Input command arms.

use super::*;
use openfader_core::access::{fader_level, send_field};

/// Send leaves that resolve through a provider send destination.
const SEND_LEAVES: [&str; 6] = ["level", "mute", "on", "tap", "pan", "grpon"];

/// `send{slot}_{leaf}` with a numeric slot.
fn send_slot(field: &str) -> Option<(u16, &str)> {
    let (slot, leaf) = field.strip_prefix("send")?.split_once('_')?;
    Some((slot.parse().ok()?, leaf))
}

/// Assignment-class fields gated by the assign grant.
fn is_assign_field(field: &str) -> bool {
    field == "lr_assign"
        || field.starts_with("dca")
        || field
            .strip_prefix("sub")
            .is_some_and(|n| n.parse::<u16>().is_ok())
}

impl Engine {
    // The immutable policy is captured after this revision. A grant change
    // (even revoke/regrant) invalidates that snapshot before a provider send.
    fn check_input_grant(&self, writer: &str, revision: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.client_policy_revision(writer) == Some(revision),
            "Strip access changed"
        );
        Ok(())
    }

    pub(super) fn guarded_input_control(&self, driver: &str, ch: u16, field: &str) -> bool {
        let drv = self.drv(driver);
        matches!(field, "fader" | "mute")
            && drv.linked_control(field).is_some()
            && drv.stereo_pairs().iter().any(|pair| pair.contains(&ch))
    }

    /// A mix master whose links the mixer driver checks before each write.
    pub(super) fn guarded_bus_master(&self, driver: &str, ch: u16) -> bool {
        self.drv(driver).guarded_bus_writes()
            && strip_is_kind(
                &self.driver_topology(driver),
                StripKind::Bus,
                usize::from(ch),
            )
    }

    async fn checked_strip_write(
        &self,
        driver: &str,
        epoch: u64,
        ch: u16,
        field: &str,
        value: ParamValue,
        (writer, policy, revision): (&str, &Policy, u64),
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(
            self.drv(driver).interactive_send_context(StripId(ch), field)?.is_none(),
            "Reopen the mix and use a reviewed Send master edit."
        );
        let input = self.guarded_input_control(driver, ch, field);
        if !input && !self.guarded_bus_master(driver, ch) {
            self.check_input_grant(writer, revision)?;
            return Ok(false);
        }
        let check = |members: &[StripId]| {
            anyhow::ensure!(self.session_live(driver, epoch), "mixer session changed");
            if !input {
                policy.allow_master()?;
            }
            for member in members {
                if input {
                    policy.allow_source(*member, || self.driver_topology(driver))?;
                }
                match (&value, field) {
                    (ParamValue::Float(v), "fader") => policy.allow_fader(*member, *v)?,
                    (_, "mute") => policy.allow_mute(*member)?,
                    _ => anyhow::bail!("unsupported strip write"),
                }
                anyhow::ensure!(
                    self.lock_holder(member.0)
                        .is_none_or(|holder| holder == writer),
                    "strip {} locked",
                    member.0
                );
            }
            self.check_input_grant(writer, revision)
        };
        self.drv(driver)
            .set_param_guarded_checked(StripId(ch), field, value.clone(), &BTreeMap::new(), &check)
            .await?;
        Ok(true)
    }

    /// Query only the provider's coupled leaves, concurrently with the
    /// addressed control. An unobserved peer receives no synthetic echo.
    pub(super) async fn refresh_input_control(
        &self,
        session: (&str, u64),
        ch: u16,
        field: &str,
        written: &Value,
    ) -> anyhow::Result<Option<Value>> {
        let current = || {
            session.0 == self.active_driver()
                && session.1 == self.connection_gen.load(Ordering::Acquire)
        };
        anyhow::ensure!(current(), "mixer session changed");
        let peers = self.drv(session.0).linked_readbacks(StripId(ch), field);
        self.settle_read(ch, field);
        for (member, id) in &peers {
            self.settle_read(member.0, id);
        }
        let shown = openfader_transport::edit::take_shown();
        let primary = async {
            match shown {
                Some((asked, level)) => {
                    let level = ParamValue::Float(level);
                    self.apply_received(ch, field, &level, Instant::now(), Some(asked));
                    Some(param_value_json(&level))
                }
                None => self.refresh_param(StripId(ch), field, written).await,
            }
        };
        // Reading a partner publishes its value where it changed.
        let (primary, _) = tokio::join!(
            primary,
            futures::future::join_all(
                peers
                    .iter()
                    .map(|(member, id)| { self.refresh_param(*member, id, written) })
            )
        );
        anyhow::ensure!(current(), "mixer session changed");
        Ok(primary)
    }

    /// Include the provider's destination strip and any linked partner. A
    /// virtual output without a strip in this topology has no strip lock.
    pub(in crate::engine) async fn send_master_members(
        &self,
        driver: &str,
        field: &str,
    ) -> anyhow::Result<Vec<StripId>> {
        let drv = self.drv(driver);
        let field = drv.canonical_send_field(field);
        let Some((family, slot, _)) = send_field(&field) else {
            return Ok(Vec::new());
        };
        let topology = self.driver_topology(driver);
        let (key, explicit) = match family {
            "aux" => (openfader_core::strip_key("bus", slot), false),
            "fx" => (openfader_core::strip_key("fxsnd", slot), false),
            _ => {
                let Some(dest) = drv.send_destination(slot) else {
                    return Ok(Vec::new());
                };
                match drv.send_access_master(&dest) {
                    Some(master) => (master, true),
                    None => (dest.key, false),
                }
            }
        };
        let Some(index) = openfader_core::strip_index_for_key(&topology, &key) else {
            anyhow::ensure!(!explicit, "missing send master {key}");
            return Ok(Vec::new());
        };
        let master = StripId(u16::try_from(index)?);
        let members = drv.control_members(master, "fader").await?;
        anyhow::ensure!(members.contains(&master), "incomplete send master scope");
        Ok(members)
    }

    /// Stable output scope is independent of whether outputs occupy strip slots.
    pub(in crate::engine) fn send_output_scope(
        &self,
        driver: &str,
        field: &str,
    ) -> anyhow::Result<
        Option<(
            String,
            Option<openfader_core::output_relationships::OutputRelationship>,
            String,
        )>,
    > {
        let drv = self.drv(driver);
        if let Some(group) = field
            .strip_prefix("sub")
            .and_then(|s| s.parse::<u16>().ok())
        {
            let target = openfader_core::strip_key("subgroup", group);
            let relationship = self.output_relationship_witness(driver, &target, "assignment")?;
            return Ok(Some((target, relationship, "assignment".into())));
        }
        let canonical = drv.canonical_send_field(field);
        let field = if send_slot(field).is_some() {
            field
        } else {
            &canonical
        };
        let Some((slot, suffix)) = send_slot(field).filter(|(_, leaf)| SEND_LEAVES.contains(leaf))
        else {
            return Ok(None);
        };
        let Some(destination) = drv.send_destination(slot) else {
            return Ok(None);
        };
        let family = if suffix == "tap" { "tap" } else { "send" };
        let relationship = self.output_relationship_witness(driver, &destination.key, family)?;
        Ok(Some((destination.key, relationship, family.into())))
    }

    pub(in crate::engine) fn check_send_output_scope(
        &self,
        driver: &str,
        scope: &Option<(
            String,
            Option<openfader_core::output_relationships::OutputRelationship>,
            String,
        )>,
        writer: &str,
    ) -> anyhow::Result<()> {
        if let Some((target, relationship, family)) = scope {
            self.check_output_relationship_witness(driver, target, family, relationship)?;
            if let Some(r) = relationship {
                // Linked native sends may affect both destinations. Legacy personal
                // mixes retain their existing strip policy when no relationship exists.
                if !self.policy_of(writer).feeds(&r.moved_with(target)) {
                    self.check_target_control_scope(&r.members, writer)?;
                }
            }
        }
        Ok(())
    }

    /// Strip fader (`Float`) or mute (`Bool`) write with lock, policy and
    /// output-relationship admission, followed by a confirmed-value echo.
    #[allow(clippy::too_many_arguments)]
    async fn apply_strip_master(
        &self,
        ch: u16,
        key: Option<String>,
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
        value: ParamValue,
        writer: &str,
        out: &mut Vec<Event>,
        (policy, policy_revision): (&Policy, u64),
    ) -> anyhow::Result<Option<Event>> {
        let (field, level, written) = match value {
            ParamValue::Float(v) => ("fader", openfader_core::validate_fader(v)?, json!(v)),
            ParamValue::Bool(muted) => ("mute", if muted { 1.0 } else { 0.0 }, json!(muted)),
            _ => anyhow::bail!("unsupported strip master control"),
        };
        let driver = self.active_driver();
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let allow = |strip: StripId| {
            policy.allow_source(strip, || self.driver_topology(&driver))?;
            match value {
                ParamValue::Float(v) => policy.allow_fader(strip, v),
                _ => policy.allow_mute(strip),
            }
        };
        let ch = self.resolve_strip(ch, key.as_deref())?;
        let target =
            openfader_core::strip_key_for_index(&self.driver_topology(&driver), usize::from(ch));
        let relationship = match target.as_deref() {
            Some(target) => self.output_relationship_witness(&driver, target, "master")?,
            None => None,
        };
        anyhow::ensure!(
            relationship == output_relationship,
            "Output relationship guard changed or missing"
        );
        allow(StripId(ch))?;
        if let Some(locked) = self.foreign_lock(ch, writer) {
            return Ok(Some(locked));
        }
        let members = self
            .active_drv()
            .control_members(StripId(ch), field)
            .await?;
        for &member in &members {
            allow(member)?;
            if let Some(locked) = self.foreign_lock(member.0, writer) {
                return Ok(Some(locked));
            }
        }
        let from = self.offline_from(StripId(ch), field).await;
        if field == "fader" {
            self.take_levels(&members).await;
            self.take_levels(&[StripId(ch)]).await;
        }
        if let ParamValue::Bool(muted) = value {
            self.press_mutes(&members, muted).await;
            self.press_mutes(&[StripId(ch)], muted).await;
        }
        let stable_handled = if relationship.is_some() {
            self.dispatch_output_master(
                target.as_deref().expect("relationship target"),
                field,
                level,
                writer,
                (&driver, epoch),
                &relationship,
            )
            .await?
        } else {
            false
        };
        if !stable_handled
            && !self
                .checked_strip_write(
                    &driver,
                    epoch,
                    ch,
                    field,
                    value.clone(),
                    (writer, policy, policy_revision),
                )
                .await?
        {
            match value {
                ParamValue::Float(v) => self.drv_set_fader(StripId(ch), v).await?,
                ParamValue::Bool(muted) => self.drv_set_mute(StripId(ch), muted).await?,
                _ => unreachable!(),
            }
        }
        if let Some(from) = from {
            self.offline_note(ch, field, from, written.clone()).await;
        }
        self.note_writer_activity(writer);
        // Confirmed-value echo (same as the `param` arm): the state frame
        // alone cannot confirm the write on drivers whose snapshot is empty
        // (xair), so re-read and broadcast what the desk reports, falling
        // back to the written value (including when the re-read races the
        // desk's apply lag, see `refresh_param`). The echo carries readback
        // provenance: `verified` when the desk confirmed it, `accepted` when
        // the write landed without readback proof (DL32S always: no echo,
        // no independent query).
        let (value, authority) = match self
            .refresh_input_control((&driver, epoch), ch, field, &written)
            .await?
        {
            Some(v) => (v, Some("verified".to_string())),
            None => {
                // A confirmed value reaches the main by itself.
                if self.master_strip(0, "_main_fader") == Some(ch) {
                    out.push(Event::Main {
                        fader: written.as_f64().map(|v| v as f32),
                        muted: written.as_bool(),
                    });
                }
                (written, Some("accepted".to_string()))
            }
        };
        out.push(Event::Param {
            ch,
            field: field.to_string(),
            value,
            by: Some(writer.to_string()),
            key: self.active_strip_key(ch),
            authority,
        });
        self.push_state_after_strip(ch, field, &members, writer, out)
            .await;
        Ok(None)
    }

    pub(super) async fn apply_input(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
        policy: &Policy,
        policy_revision: u64,
        expected: Option<BTreeMap<String, ParamValue>>,
    ) -> anyhow::Result<Option<Event>> {
        let check_grant = || self.check_input_grant(writer, policy_revision);
        match cmd {
            Cmd::InputProcessor {
                request_id,
                epoch,
                ch,
                key,
                partner,
                processor,
                field,
                value,
                guard,
            } => Ok(Some(
                self.apply_input_processor(
                    request_id, epoch, ch, key, partner, processor, field, value, guard, writer, out,
                )
                .await,
            )),
            Cmd::Fader {
                ch,
                value,
                key,
                output_relationship,
            } => {
                let value = ParamValue::Float(value);
                self.apply_strip_master(
                    ch,
                    key,
                    output_relationship,
                    value,
                    writer,
                    out,
                    (policy, policy_revision),
                )
                    .await
            }
            Cmd::Mute {
                ch,
                muted,
                key,
                output_relationship,
            } => {
                let value = ParamValue::Bool(muted);
                self.apply_strip_master(
                    ch,
                    key,
                    output_relationship,
                    value,
                    writer,
                    out,
                    (policy, policy_revision),
                )
                    .await
            }
            // LR main fader (all drivers via `get_main_fader`; `None` in
            // state when the driver has none). Not strip-locked: locks pin
            // per-channel strips.
            Cmd::MainFader { value } => {
                let value = openfader_core::validate_fader(value)?;
                policy.allow_main(value)?;
                let from = if self.offline.read().unwrap().active {
                    Some(
                        self.active_main_fader()
                            .await
                            .map(|v| json!(v))
                            .unwrap_or(Value::Null),
                    )
                } else {
                    None
                };
                check_grant()?;
                self.take_master(0, "_main_fader").await;
                self.drv_set_main(value).await?;
                if let Some(from) = from {
                    self.offline_note(u16::MAX, "main_fader", from, json!(value))
                        .await;
                }
                self.note_writer_activity(writer);
                // `main` echo (R2 display continuity): the inclusive getters
                // already carry own writes, so `state` + this frame keep a
                // new attach continuous. No fabrication: the fader IS the
                // submitted value, and `main` frames carry no `authority`
                // field, see the `param` event for verified values.
                self.push_state_with_by(writer, out).await;
                let muted = self.active_drv().get_main_mute().await.ok();
                out.push(Event::Main {
                    fader: Some(value),
                    muted,
                });
                Ok(None)
            }
            // R2 Main LR master mute (all drivers via `get_main_mute`;
            // unsupported drivers bail honestly). Master gate: the main
            // master is a shared mix like the bus masters.
            Cmd::MainMute { muted } => {
                policy.allow_master_mute()?;
                check_grant()?;
                self.press_master(0, "_main_mute", muted).await;
                self.active_drv().set_main_mute(muted).await?;
                self.note_writer_activity(writer);
                // `main` echo (same display-continuity rationale as above).
                let fader = self.active_drv().get_main_fader().await.ok();
                out.push(Event::Main {
                    fader,
                    muted: Some(muted),
                });
                self.push_state_with_by(writer, out).await;
                Ok(None)
            }
            // R2 per-strip solo (monitor bus only). Channel-scoped lock +
            // strip gate (no FOH impact, but a locked strip is someone's).
            Cmd::Solo { ch, soloed, key } => {
                // Pin the driver before linked-member discovery can await I/O.
                let driver = self.active_driver();
                let epoch = self.connection_gen.load(Ordering::Acquire);
                let drv = self.drv(&driver);
                anyhow::ensure!(
                    drv.clear_solo_scope() != Some("guarded"),
                    "Solo requires the current guarded switch"
                );
                let ch = self.resolve_strip(ch, key.as_deref())?;
                policy.allow_strip(StripId(ch))?;
                policy.allow_channel()?;
                if let Some(locked) = self.foreign_lock(ch, writer) {
                    return Ok(Some(locked));
                }
                for member in drv.control_members(StripId(ch), "solo").await? {
                    policy.allow_strip(member)?;
                    if let Some(locked) = self.foreign_lock(member.0, writer) {
                        return Ok(Some(locked));
                    }
                }
                let check = |members: &[StripId]| -> anyhow::Result<()> {
                    anyhow::ensure!(self.session_live(&driver, epoch), "mixer session changed");
                    let policy = self.policy_of(writer);
                    for member in members.iter().copied().chain(std::iter::once(StripId(ch))) {
                        policy.allow_direct_edit(member, || drv.topology())?;
                        anyhow::ensure!(
                            self.lock_holder(member.0)
                                .is_none_or(|holder| holder == writer),
                            "strip {} locked",
                            member.0
                        );
                    }
                    check_grant()
                };
                drv.set_solo_checked(StripId(ch), soloed, &check).await?;
                check(&[])?;
                self.note_writer_activity(writer);
                // Echo the commanded state (house pattern, same as mute:
                // the re-read races the desk's apply lag, so a disagreeing
                // read falls back to the written value instead of flashing
                // a phantom unsoloed. The write path itself is rig-verified:
                // `/-stat/solosw/NN` 1-based sets the bank bit, `/-action/
                // clearsolo` clears it, XR18 FW 1.20, 2026-10-18.)
                //
                // Cache alongside the echo (see `apply_inbound`): the poll
                // diff then stays quiet instead of re-emitting this state.
                if !drv.is_hardware() {
                    self.apply_inbound(ch, "solo", &ParamValue::Bool(soloed));
                }
                out.push(Event::Solo {
                    ch,
                    soloed,
                    key: openfader_core::strip_key_for_index(&drv.topology(), ch as usize),
                });
                Ok(None)
            }
            Cmd::Param {
                ch,
                field,
                value,
                key,
                output_relationship,
            } => {
                let driver = self.active_driver();
                let generation = self.connection_gen.load(Ordering::Acquire);
                let ch = self.resolve_strip(ch, key.as_deref())?;
                let send_scope = self.send_output_scope(&driver, &field)?;
                self.check_send_output_scope(&driver, &send_scope, writer)?;
                if let Some((_, relationship, _)) = &send_scope {
                    anyhow::ensure!(
                        relationship == &output_relationship,
                        "Output relationship guard changed or missing"
                    );
                } else {
                    anyhow::ensure!(
                        output_relationship.is_none(),
                        "Unexpected output relationship guard"
                    );
                }
                let field = self.drv(&driver).canonical_send_field(&field).into_owned();
                if let Some((target, Some(relationship), family)) = &send_scope {
                    let canonical = relationship
                        .canonical_target(target, family)
                        .ok_or_else(|| anyhow::anyhow!("Send authority unavailable"))?;
                    let resolved = self.send_output_scope(&driver, &field)?;
                    anyhow::ensure!(
                        resolved
                            .as_ref()
                            .is_some_and(|(key, _, _)| key == canonical),
                        "Canonical send field unavailable"
                    );
                }
                if let Some(fields) = expected.as_ref() {
                    self.drv(&driver).validate_live_param_context(&field, fields)?;
                }
                anyhow::ensure!(
                    !self.drv(&driver).guarded_insert_fields().contains(&field.as_str()),
                    "Insert changes require the current destination control."
                );
                let pv = match &value {
                    Value::Number(n) => ParamValue::Float(n.as_f64().unwrap_or(0.0) as f32),
                    Value::Bool(b) => ParamValue::Bool(*b),
                    Value::String(s) => ParamValue::Text(s.clone()),
                    _ => anyhow::bail!("param value must be number|bool|string"),
                };
                if let ParamValue::Float(value) = &pv {
                    let drv = self.drv(&driver);
                    if let Some(kind) = drv
                        .topology()
                        .iter()
                        .find(|family| family.contains(ch as usize))
                        .map(|family| family.kind)
                    {
                        if let Some(range) = drv
                            .param_kind_ranges()
                            .iter()
                            .find(|range| range.id == field && range.kind == kind)
                        {
                            anyhow::ensure!(
                                value.is_finite() && *value >= range.min && *value <= range.max,
                                "{field} outside strip range {}..={}",
                                range.min,
                                range.max
                            );
                        }
                    }
                }
                let send = send_field(&field).is_some();
                let mode = self.drv(&driver).interactive_send_context(StripId(ch), &field)?;
                let mut expected = expected;
                if let Some(mode) = &mode {
                    let fields = expected.as_mut().ok_or_else(|| {
                        anyhow::anyhow!("Reopen the mix and use a reviewed Send edit.")
                    })?;
                    anyhow::ensure!(
                        fields.remove("mode") == Some(ParamValue::Text(mode.clone()))
                            && fields.get("epoch") == Some(&ParamValue::Text(generation.to_string())),
                        "Send mode or effect changed. Reopen the mix."
                    );
                    if !send || self.drv(&driver).extra_param_strips(&field).contains(&StripId(ch)) {
                        fields.remove("epoch");
                        anyhow::ensure!(
                            if send {
                                fields.len() == 1 && fields.contains_key(&field)
                            } else {
                                fields.is_empty()
                            },
                            "Reopen this route to review the current control."
                        );
                    }
                }
                let assignment = send && self.drv(&driver).send_assignment(&field, &pv, expected.as_ref());
                if send && self.drv(&driver).send_edit_fields(&field).is_some() {
                    if let Some(fields) = expected.as_ref().filter(|fields| {
                        ["epoch", "members", "linked", "paired"].iter().any(|id| fields.contains_key(*id))
                    }) {
                        anyhow::ensure!(
                            fields.get("epoch") == Some(&ParamValue::Text(generation.to_string()))
                                && (fields.len() == 2 && fields.contains_key("members")
                                    || fields.len() == 3 && fields.contains_key("linked") && fields.contains_key("paired")),
                            "Send context changed. Reopen the control."
                        );
                    }
                }
                let send_topology = send.then(|| self.driver_topology(&driver));
                let assignment = assignment || self.drv(&driver).param_assigns_to(&field).is_some();
                let level = fader_level(&field, &pv)?;
                let authorize = |policy: &Policy, member: StripId| {
                    if !send || member.0 == ch {
                        policy.allow_source(member, || self.driver_topology(&driver))?;
                        if !send && field != "fader" {
                            policy.allow_channel()?;
                        }
                        if chooses_input(&field) {
                            policy.allow_patch()?;
                        }
                    } else if send_topology.as_ref().is_some_and(|topology| {
                        topology.iter().any(|family| {
                            family.kind == openfader_core::StripKind::Main
                                && family.contains(usize::from(member.0))
                        })
                    }) {
                        policy.allow_master()?;
                    }
                    if let Some(level) = level {
                        return policy.allow_fader(member, level);
                    }
                    if assignment {
                        return policy.allow_assign(member);
                    }
                    match field.as_str() {
                        "name" => policy.allow_rename(member),
                        "mute" => policy.allow_mute(member),
                        id if is_assign_field(id) => policy.allow_assign(member),
                        _ => policy.allow_strip(member),
                    }
                };
                authorize(policy, StripId(ch))?;
                if let Some(locked) = self.foreign_lock(ch, writer) {
                    return Ok(Some(locked));
                }
                if field == "link" {
                    anyhow::ensure!(
                        !self.active_drv().input_link_preview(),
                        "Review the stereo pair before changing its link"
                    );
                    let linked = match pv {
                        ParamValue::Bool(value) => value,
                        _ => anyhow::bail!("stereo link requires a boolean"),
                    };
                    let pair = self
                        .active_drv()
                        .stereo_pairs()
                        .into_iter()
                        .find(|pair| pair.contains(&ch))
                        .ok_or_else(|| {
                            anyhow::anyhow!("stereo pairing unavailable for this channel")
                        })?;
                    for member in pair {
                        // Linking can replace names, levels and assignments,
                        // so a strip-only grant is insufficient.
                        policy.allow_assign(StripId(member))?;
                        if linked {
                            policy.allow_rename(StripId(member))?;
                        }
                        if let Some(locked) = self.foreign_lock(member, writer) {
                            return Ok(Some(locked));
                        }
                    }
                    if linked && !self.drv(&driver).guarded_link_writes() {
                        let level = self.active_drv().get_fader(StripId(ch)).await?;
                        for member in pair {
                            policy.allow_fader(StripId(member), level)?;
                        }
                    }
                    let changes = if self.drv(&driver).guarded_link_writes() {
                        let check = |members: &[StripId]| -> anyhow::Result<()> {
                            anyhow::ensure!(
                                self.session_live(&driver, generation),
                                "mixer session changed"
                            );
                            anyhow::ensure!(
                                members == [StripId(pair[0]), StripId(pair[1])],
                                "stereo link topology changed"
                            );
                            for member in members {
                                policy.allow_strip(*member)?;
                                policy.allow_assign(*member)?;
                                if linked {
                                    policy.allow_rename(*member)?;
                                    policy.allow_fader(*member, 1.0)?;
                                }
                                anyhow::ensure!(
                                    self.lock_holder(member.0)
                                        .is_none_or(|holder| holder == writer),
                                    "strip {} locked",
                                    member.0
                                );
                            }
                            check_grant()
                        };
                        check(&[StripId(pair[0]), StripId(pair[1])])?;
                        self.drv(&driver)
                            .set_param_guarded_checked(
                                StripId(ch),
                                "link",
                                ParamValue::Bool(linked),
                                &BTreeMap::new(),
                                &check,
                            )
                            .await?;
                        pair.into_iter()
                            .map(|member| {
                                (
                                    StripId(member),
                                    "link".to_string(),
                                    ParamValue::Bool(linked),
                                )
                            })
                            .collect()
                    } else {
                        check_grant()?;
                        self.active_drv()
                            .set_stereo_link(StripId(ch), linked)
                            .await?
                    };
                    self.note_writer_activity(writer);
                    for (strip, field, value) in changes {
                        // As with ordinary writes, superseded desk evidence
                        // must not overwrite the accepted value in snapshots.
                        self.settle_read(strip.0, &field);
                        let _ = self
                            .refresh_param(strip, &field, &param_value_json(&value))
                            .await;
                        out.push(Event::Param {
                            ch: strip.0,
                            field,
                            value: param_value_json(&value),
                            by: Some(writer.to_string()),
                            key: self.active_strip_key(strip.0),
                            authority: Some("accepted".to_string()),
                        });
                    }
                    self.push_state_with_by(writer, out).await;
                    return Ok(None);
                }
                let live_preamp = self.drv(&driver).live_preamp_guard(&field);
                let live_gain = live_preamp.is_some() && field == "gain";
                let gain_locks = live_gain.then(|| super::mix_copy::ReviewedLocks::capture(self));
                if let Some(guard) = live_preamp {
                    anyhow::ensure!(
                        self.link.read().unwrap().state != "reconnecting",
                        "Preamp unavailable while reconnecting"
                    );
                    anyhow::ensure!(
                        expected.as_ref().is_some_and(|fields| {
                            fields.contains_key(guard) && fields.contains_key(&field)
                        }),
                        "Reopen the preamp control to capture its current scope and value"
                    );
                }
                let linked_edit = !self.drv(&driver).linked_edit_fields(&field).is_empty();
                let source_members = async {
                    if linked_edit {
                        anyhow::ensure!(
                            expected.as_ref().is_some_and(|fields| {
                                (fields.len() == 3
                                    || (fields.len() == 4 && fields.contains_key("coedit")
                                        && !self.drv(&driver).linked_edit_group(&field).is_empty()))
                                    && fields.get("epoch") == Some(&ParamValue::Text(generation.to_string()))
                                    && fields.contains_key("link")
                                    && fields.contains_key("members")
                            }),
                            "Reopen this control to capture the current participants"
                        );
                        // The provider checks the actual participants using fresh
                        // link policy and readback under the dispatch guard.
                        Ok(vec![StripId(ch)])
                    } else {
                        self.drv(&driver).control_members(StripId(ch), &field).await
                    }
                };
                // Two reads of the mixer that do not need each other.
                let (source_members, send_members) =
                    tokio::join!(source_members, self.send_master_members(&driver, &field));
                let source_members = source_members?;
                for &member in &source_members {
                    authorize(policy, member)?;
                    if let Some(locked) = self.foreign_lock(member.0, writer) {
                        return Ok(Some(locked));
                    }
                }
                let send_members = send_members?;
                self.check_send_output_scope(&driver, &send_scope, writer)?;
                let stable_send = send_scope.as_ref().is_some_and(|(_, r, _)| r.is_some());
                let guarded_send = send && self.drv(&driver).guarded_send_writes();
                anyhow::ensure!(
                    !guarded_send || !send_members.is_empty() || send_scope.is_some(),
                    "send destination unavailable"
                );
                // A destination without a strip is only open to who was given
                // it. One in a relationship was checked with its scope.
                if send
                    && send_members.is_empty()
                    && !stable_send
                    && !send_scope
                        .as_ref()
                        .is_some_and(|(key, ..)| policy.feeds(std::slice::from_ref(key)))
                {
                    policy.allow_master()?;
                }
                anyhow::ensure!(
                    self.session_live(&driver, generation),
                    "mixer session changed"
                );
                for member in &send_members {
                    authorize(policy, *member)?;
                    if let Some(locked) = self.foreign_lock(member.0, writer) {
                        return Ok(Some(locked));
                    }
                }
                let is_guarded_strip = mode.is_some()
                    || self.guarded_input_control(&driver, ch, &field)
                    || self.drv(&driver).guarded_bus_writes()
                        && strip_is_kind(
                            &self.driver_topology(&driver),
                            StripKind::Bus,
                            usize::from(ch),
                        );
                anyhow::ensure!(
                    !stable_send || self.drv(&driver).guarded_send_writes(),
                    "Guarded output send dispatch unavailable"
                );
                let mut gain_receipt = None;
                let from = self.offline_from(StripId(ch), &field).await;
                if field == "fader" {
                    self.take_levels(&source_members).await;
                    self.take_levels(&[StripId(ch)]).await;
                } else if matches!(pv, ParamValue::Float(_)) {
                    self.take_number(&source_members, &field).await;
                    self.take_number(&[StripId(ch)], &field).await;
                }
                if let ("mute", ParamValue::Bool(muted)) = (field.as_str(), &pv) {
                    self.press_mutes(&source_members, *muted).await;
                    self.press_mutes(&[StripId(ch)], *muted).await;
                }
                if expected.is_some() || send || stable_send || is_guarded_strip {
                    let empty = BTreeMap::new();
                    let expected = expected.as_ref().unwrap_or(&empty);
                    let drv = self.drv(&driver);
                    let sources = if send { source_members.as_slice() } else { &[] };
                    let check = |members: &[StripId]| -> anyhow::Result<()> {
                        anyhow::ensure!(
                            ((live_preamp.is_none() && !linked_edit && mode.is_none())
                                || self.link.read().unwrap().state != "reconnecting")
                                && self.session_live(&driver, generation),
                            "mixer session changed"
                        );
                        self.check_send_output_scope(&driver, &send_scope, writer)?;
                        if mode.is_some() {
                            anyhow::ensure!(
                                drv.interactive_send_context(StripId(ch), &field)? == mode,
                                "Send mode or effect changed. Reopen the mix."
                            );
                        }
                        // Always protect the source, including providers whose callback
                        // reports only additional linked members.
                        for member in members
                            .iter()
                            .chain(sources)
                            .chain(&send_members)
                            .chain(std::iter::once(&StripId(ch)))
                        {
                            authorize(policy, *member)?;
                            if let Some(locks) = &gain_locks {
                                let key = self.active_strip_key(member.0)
                                    .ok_or_else(|| anyhow::anyhow!("Gain member unavailable"))?;
                                locks.check(self, writer, *member, &key)?;
                            } else {
                                self.ensure_unlocked(member.0, writer)?;
                            }
                        }
                        check_grant()
                    };
                    if send {
                        check(&[StripId(ch)])?;
                    }
                    if live_gain {
                        gain_receipt = drv.write_live_gain(StripId(ch), pv.clone(), expected, &check).await?;
                        check(&[StripId(ch)])?;
                    } else if live_preamp.is_some() || linked_edit
                        || (self.drv(&driver).guarded_preamp_writes()
                        && matches!(field.as_str(), "gain" | "phantom"))
                        || guarded_send
                        || stable_send
                        || is_guarded_strip
                    {
                        drv.set_param_guarded_checked(
                            StripId(ch),
                            &field,
                            pv.clone(),
                            expected,
                            &check,
                        )
                        .await?;
                    } else if send && expected.is_empty() {
                        self.drv_set_param(StripId(ch), &field, pv).await?;
                    } else {
                        check_grant()?;
                        drv.set_param_guarded(StripId(ch), &field, pv, expected)
                            .await?;
                    }
                } else {
                    check_grant()?;
                    self.drv_set_param(StripId(ch), &field, pv).await?;
                }
                self.note_writer_activity(writer);
                // Confirmed-value echo: re-read the param just written and
                // broadcast what the driver reports (wire quantization may
                // shift it); fall back to the written value when the
                // re-read fails, or when it races the desk's apply lag
                // (see `refresh_param`), so the echo still lands. Provenance
                // rides along (`verified` on desk agreement, `accepted`
                // otherwise); frontends must not count `accepted` as recall
                // confirmation.
                let refreshed = if let Some((started, observed)) = gain_receipt {
                    // Do not re-resolve a physical head by channel after releasing
                    // the provider's guard. A later conflicting desk value wins.
                    anyhow::ensure!(
                        observed == json_to_param_value(&value)? && started <= Instant::now(),
                        "Gain receipt changed. Check the mixer."
                    );
                    self.apply_received(ch, &field, &observed, started, None);
                    let sync = self.sync_state.lock().unwrap();
                    let current = sync.received.get(&(ch, field.clone()));
                    let cache = self.param_cache.read().unwrap();
                    (started >= sync.epoch && current.is_some_and(|(time, _)| *time >= started))
                        .then(|| param_value_json(&observed))
                        .filter(|v| cache.get(&ch).and_then(|row| row.get(&field)) == Some(v))
                } else {
                    self.refresh_input_control((&driver, generation), ch, &field, &value)
                        .await?
                };
                if live_preamp.is_some() {
                    anyhow::ensure!(
                        refreshed.is_some()
                            && self.active_driver() == driver
                            && self.connection_gen.load(Ordering::Acquire) == generation,
                        "Preamp sent but the channel readback changed. Check the mixer."
                    );
                }
                if linked_edit {
                    anyhow::ensure!(
                        refreshed.is_some(),
                        "Edit sent but the control readback changed. Check the mixer."
                    );
                }
                let (value, authority) = match refreshed {
                    Some(v) => (v, Some("verified".to_string())),
                    None => {
                        let landed = match value.is_number() {
                            true => self.active_drv().written_value(StripId(ch), &field).await,
                            false => None,
                        };
                        let shown = landed.map_or(value, |landed| param_value_json(&landed));
                        (shown, Some("accepted".to_string()))
                    }
                };
                if let Some(from) = from {
                    self.offline_note(ch, &field, from, value.clone()).await;
                }
                out.push(Event::Param {
                    ch,
                    field: field.clone(),
                    value,
                    by: Some(writer.to_string()),
                    key: self.active_strip_key(ch),
                    authority,
                });
                self.project_param_dependents(ch, &field, writer, out).await;
                // The state holds names, faders and mutes only.
                if matches!(field.as_str(), "name" | "fader" | "mute") {
                    // Here a linked edit names its own strip only.
                    let members = if linked_edit { &[] } else { source_members.as_slice() };
                    self.push_state_after_strip(ch, &field, members, writer, out)
                        .await;
                }
                Ok(None)
            }
            Cmd::ParamGuarded { .. } => unreachable!("guarded parameter normalized above"),
            // R2 desk fire-and-forget action: clear all solos (monitoring-side
            // only). No desk echo, the desk ACKs by silence, so fan out
            // explicit unsoloed frames for every known-soloed strip and drop
            // them from the cache; otherwise the UI would stick on soloed.
            // (A surface clear arrives the same way, via `apply_inbound`
            // solosw broadcasts.)
            Cmd::ClearSolo => {
                let drv = self.active_drv();
                anyhow::ensure!(
                    drv.clear_solo_scope() != Some("guarded"),
                    "Clear all solos requires the reviewed bank"
                );
                if drv.clear_solo_scope() == Some("advertised") {
                    return self.clear_advertised_solos(writer, out).await;
                }
                let inputs_only = drv.clear_solo_scope() == Some("inputs");
                let count = if inputs_only {
                    drv.channel_count()
                } else {
                    drv.strip_count()
                };
                // Check the complete affected bank before the bulk provider write.
                for ch in 0..count as u16 {
                    policy.allow_direct_edit(StripId(ch), || drv.topology())?;
                    if let Some(locked) = self.foreign_lock(ch, writer) {
                        return Ok(Some(locked));
                    }
                }
                check_grant()?;
                // A solo that is pressed meanwhile is not cleared.
                let soloed: Vec<u16> = {
                    let cache = self.param_cache.read().unwrap();
                    let on = cache
                        .iter()
                        .filter(|(_, map)| map.get("solo") == Some(&json!(true)));
                    on.map(|(ch, _)| *ch).collect()
                };
                drv.clear_solo().await?;
                let cleared: Vec<u16> = {
                    let mut sync = self.sync_state.lock().unwrap();
                    let mut cache = self.param_cache.write().unwrap();
                    let mut cleared = Vec::new();
                    for (ch, map) in cache.iter_mut() {
                        if inputs_only && usize::from(*ch) >= count {
                            continue;
                        }
                        if soloed.contains(ch) && map.get("solo") == Some(&json!(true)) {
                            cleared.push(*ch);
                            map.remove("solo");
                            // Attach must not replay superseded Solo(true).
                            // The false echo below is display continuity,
                            // not a desk-verified replacement cache entry.
                            sync.typed.remove(&format!("{ch}/solo"));
                        }
                    }
                    cleared
                };
                for ch in cleared {
                    out.push(Event::Solo {
                        ch,
                        soloed: false,
                        key: self.active_strip_key(ch),
                    });
                }
                self.note_write(writer);
                Ok(None)
            }
            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
