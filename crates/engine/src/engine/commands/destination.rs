//! Destination command arms.

use super::*;
use openfader_core::destinations::DestinationControl;
use serde::Deserialize;

/// Browser JSON encoders serialize whole-valued floats as integers. Preserve
/// exact descriptor comparison while accepting that representation change.
/// Large revision/generation integers must never be rounded through f64.
fn guard_value_matches(captured: &Value, current: &Value) -> bool {
    match (captured, current) {
        (Value::Number(a), Value::Number(b)) => {
            if a == b {
                return true;
            }
            let (integer, float) = if a.is_f64() && !b.is_f64() {
                (b, a)
            } else if b.is_f64() && !a.is_f64() {
                (a, b)
            } else {
                return false;
            };
            const MAX_EXACT: i64 = (1_i64 << 53) - 1;
            integer.as_i64().is_some_and(|n| {
                (-MAX_EXACT..=MAX_EXACT).contains(&n) && float.as_f64() == Some(n as f64)
            })
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| guard_value_matches(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|v| guard_value_matches(value, v)))
        }
        _ => captured == current,
    }
}

/// Surfaces whose writes always require the current configuration guard.
const GUARDED_SURFACES: &[&str] = &[
    "global",
    "solo",
    "exclusive_solo",
    "manual_solo",
    "mute_group",
    "solo_release",
    "solo_clear",
    "key_listen",
    "fx",
    "routing",
    "input_insert",
    "automix_settings",
    "bus_link",
    "link_policy",
    "usb_interface",
    "safe_levels",
    "clock_rate",
    "midi_setup",
    "mute_behavior",
];

impl Engine {
    async fn write_guarded_solo(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        policy_revision: u64,
    ) -> anyhow::Result<DestinationControl> {
        if value == 0.0 {
            self.confirm_mixer().await;
        }
        let driver = self.active_driver();
        let global = row.surface == "solo_clear";
        let check = || {
            epoch == self.connection_gen.load(Ordering::Acquire)
                && driver == self.active_driver()
                && !self.offline.read().unwrap().active
                && !self.reads_suspended.load(Ordering::Acquire)
                && self.hydrating.load(Ordering::Acquire) == 0
                // A visible meter stream can outlive the control connection.
                // Keep the independently verified release and clear paths.
                && (value == 0.0 || self.link.read().unwrap().state != "reconnecting")
                && (!global || self.policy_of(writer).allow_master().is_ok())
                && self.check_solo_scope(&row.members, writer).is_ok()
                && self.client_policy_revision(writer) == Some(policy_revision)
        };
        anyhow::ensure!(
            (global || row.members.contains(&row.target))
                && (value == 0.0 || (value == 1.0 && matches!(row.surface.as_str(), "manual_solo" | "exclusive_solo")))
                && row.current.as_ref().is_some_and(|v| v.verified && v.value == 1.0 - value)
                && check(),
            "Solo unavailable or locked."
        );
        self.drv(&driver)
            .set_guarded_solo(row, value, writer, epoch, &check)
            .await
    }

    async fn write_key_listen(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        policy_revision: u64,
    ) -> anyhow::Result<DestinationControl> {
        if value == 0.0 {
            self.confirm_mixer().await;
        }
        let driver_id = self.active_driver();
        let check = || {
            epoch == self.connection_gen.load(Ordering::Acquire)
                && driver_id == self.active_driver()
                && !self.reads_suspended.load(Ordering::Acquire)
                && (value == 0.0 || (!self.offline.read().unwrap().active
                    && self.hydrating.load(Ordering::Acquire) == 0
                    && self.link.read().unwrap().state != "reconnecting"))
                && self.policy_of(writer).allow_master().is_ok()
                && self.check_solo_scope(&row.members, writer).is_ok()
                && self.client_policy_revision(writer) == Some(policy_revision)
        };
        anyhow::ensure!(
            row.surface == "key_listen"
                && row.members.contains(&row.target)
                && row.revision.is_some()
                && row.generation.is_some()
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == 1.0 - value)
                && matches!(value, 0.0 | 1.0)
                && check(),
            "Key listen unavailable or locked."
        );
        self.drv(&driver_id)
            .set_key_listen_guarded(row, value, writer, epoch, &check)
            .await
    }

    /// Hold the lane until the client is removed or the epoch advances. An
    /// in-flight press must finish first. A shared session can be closed by
    /// another client, but release still requires the actual owner's grant,
    /// an uninterrupted selector revision and fresh independent readback.
    pub(in crate::engine) async fn finish_key_listen(
        &self,
        lease: &mut Option<(u64, String)>,
        departing: Option<&str>,
    ) {
        let Some((epoch, writer)) = lease.as_ref() else {
            return;
        };
        if departing.is_some_and(|id| id != writer) {
            return;
        }
        if *epoch == self.connection_gen.load(Ordering::Acquire) {
            self.release_owned_key_listen(writer, *epoch).await;
        }
        *lease = None;
    }

    async fn release_owned_key_listen(&self, writer: &str, epoch: u64) {
        let Some(policy_revision) = self.client_policy_revision(writer) else {
            return;
        };
        let Some(row) = self.active_drv().owned_key_listen(writer, epoch).await else {
            return;
        };
        let _write = WriteGuard::new(&self.writes_in_flight, &self.writes_begun);
        if let Err(error) = self
            .write_key_listen(&row, 0.0, writer, epoch, policy_revision)
            .await
        {
            self.unicast(
                writer,
                Event::Error {
                    message: format!("Check key listen on the mixer. {error}"),
                    locked_by: None,
                    ch: None,
                },
            );
        }
        self.request_destination_refresh();
    }

    // A provider with a bus strip family exposes the same masters through
    // strip commands. Admit both the target and known linked members before
    // using the native master write. Providers without that family retain
    // their native master-only behavior.
    async fn admit_bus_strip(
        &self,
        bus: u8,
        field: &str,
        value: Option<f32>,
        writer: &str,
        driver_id: &str,
        epoch: u64,
    ) -> anyhow::Result<Option<Event>> {
        let driver = self.drv(driver_id);
        let topology = driver.topology();
        let key = openfader_core::strip_key("bus", u16::from(bus) + 1);
        let mut members = Vec::new();
        if topology
            .iter()
            .any(|f| f.kind == openfader_core::StripKind::Bus)
        {
            let index = openfader_core::strip_index_for_key(&topology, &key)
                .filter(|&i| i < driver.strip_count() && i <= u16::MAX as usize)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "bus {bus} out of range or strip key {key:?} unavailable on {driver_id}"
                    )
                })?;
            let target = StripId(index as u16);
            members.push(target);
            members.extend(driver.control_members(target, field).await?);
        }
        anyhow::ensure!(
            self.session_live(driver_id, epoch),
            "Destination connection changed; reopen the control."
        );
        let policy = self.policy_of(writer);
        if !members.is_empty() || !policy.owns_destinations(std::slice::from_ref(&key)) {
            policy.allow_mix_master(&members, value)?;
        }
        for member in members {
            if let Some(locked) = self.foreign_lock(member.0, writer) {
                return Ok(Some(locked));
            }
        }
        Ok(None)
    }

    async fn dispatch_bus_master(
        &self,
        bus: u8,
        field: &str,
        value: ParamValue,
        (writer, policy_revision): (&str, u64),
        driver_id: &str,
        epoch: u64,
    ) -> anyhow::Result<()> {
        let driver = self.drv(driver_id);
        let policy_current = || self.client_policy_revision(writer) == Some(policy_revision);
        anyhow::ensure!(policy_current(), "Bus master access changed");
        if !driver.guarded_bus_writes() {
            return match (field, value) {
                ("fader", ParamValue::Float(value)) => driver.set_bus_fader(bus, value).await,
                ("mute", ParamValue::Bool(muted)) => driver.set_bus_mute(bus, muted).await,
                _ => anyhow::bail!("unsupported bus master control"),
            };
        }
        let key = openfader_core::strip_key("bus", u16::from(bus) + 1);
        let index = openfader_core::strip_index_for_key(&driver.topology(), &key)
            .ok_or_else(|| anyhow::anyhow!("bus {bus} out of range"))?;
        let strip = StripId(u16::try_from(index)?);
        let desired = value.clone();
        let check = |members: &[StripId]| -> anyhow::Result<()> {
            anyhow::ensure!(self.session_live(driver_id, epoch), "mixer session changed");
            let policy = self.policy_of(writer);
            let level = match &desired {
                ParamValue::Float(value) => Some(*value),
                ParamValue::Bool(_) => None,
                _ => anyhow::bail!("unsupported bus master control"),
            };
            let buses: Vec<_> = std::iter::once(strip).chain(members.iter().copied()).collect();
            policy.allow_mix_master(&buses, level)?;
            for member in &buses {
                self.ensure_unlocked(member.0, writer)?;
            }
            anyhow::ensure!(policy_current(), "Bus master access changed");
            Ok(())
        };
        driver
            .set_param_guarded_checked(strip, field, value, &BTreeMap::new(), &check)
            .await
    }

    /// Active session plus the current master relationship of `target`,
    /// which must still match the one the client captured.
    fn admit_master_relationship(
        &self,
        target: &str,
        captured: &Option<openfader_core::output_relationships::OutputRelationship>,
    ) -> anyhow::Result<(
        String,
        u64,
        Option<openfader_core::output_relationships::OutputRelationship>,
    )> {
        let driver_id = self.active_driver();
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let relationship = self.output_relationship_witness(&driver_id, target, "master")?;
        anyhow::ensure!(
            relationship == *captured,
            "Output relationship guard changed or missing"
        );
        Ok((driver_id, epoch, relationship))
    }

    /// The strips of `targets`, or none when one of them has no strip.
    fn mix_buses(&self, targets: &[String]) -> Vec<StripId> {
        let topology = self.active_drv().topology();
        targets
            .iter()
            .map(|key| {
                openfader_core::strip_index_for_key(&topology, key)
                    .and_then(|index| u16::try_from(index).ok())
                    .map(StripId)
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// Whether all of `targets` are own mixes, with strips or without.
    fn owns_outputs(&self, policy: &Policy, targets: &[String]) -> bool {
        policy.owns_mixes(&self.mix_buses(targets)) || policy.owns_destinations(targets)
    }

    pub(super) async fn dispatch_output_master(
        &self,
        target: &str,
        field: &str,
        value: f32,
        writer: &str,
        session: (&str, u64),
        relationship: &Option<openfader_core::output_relationships::OutputRelationship>,
    ) -> anyhow::Result<bool> {
        let (driver_id, epoch) = session;
        let members = relationship
            .as_ref()
            .map(|r| r.members.clone())
            .unwrap_or_else(|| vec![target.to_owned()]);
        let moved = relationship
            .as_ref()
            .map_or_else(|| members.clone(), |r| r.moved_with(target));
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(self.session_live(driver_id, epoch), "Mixer session changed");
            self.check_output_relationship_witness(driver_id, target, "master", relationship)?;
            let policy = self.policy_of(writer);
            if self.owns_outputs(&policy, &moved) {
                for bus in &self.mix_buses(&moved) {
                    self.ensure_unlocked(bus.0, writer)?;
                }
                return Ok(());
            }
            if field == "fader" {
                policy.allow_master_fader(value)?;
            } else {
                policy.allow_master_mute()?;
            }
            self.check_target_control_scope(&members, writer)
        };
        check()?;
        let handled = self
            .drv(driver_id)
            .set_output_master_guarded(target, field, value, relationship.as_ref(), &|| {
                check().is_ok()
            })
            .await?;
        anyhow::ensure!(
            handled || relationship.is_none(),
            "Guarded output master dispatch unavailable"
        );
        check()?;
        Ok(handled)
    }

    async fn admit_assignment_members(
        &self,
        ch: u16,
        writer: &str,
    ) -> anyhow::Result<Option<Event>> {
        let id = self.active_driver();
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let driver = self.drv(&id);
        let members = driver.control_members(StripId(ch), "assign").await?;
        anyhow::ensure!(
            self.session_live(&id, epoch),
            "Destination connection changed; reopen the control."
        );
        let policy = self.policy_of(writer);
        for member in std::iter::once(StripId(ch)).chain(members) {
            policy.allow_assign(member)?;
            if let Some(locked) = self.foreign_lock(member.0, writer) {
                return Ok(Some(locked));
            }
        }
        Ok(None)
    }

    pub(super) async fn apply_destination(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
        policy: &Policy,
    ) -> anyhow::Result<Option<Event>> {
        match cmd {
            cmd @ (Cmd::FxReset { .. } | Cmd::FxPreset { .. }) => {
                let (request_id, epoch, target, guard, values) = match cmd {
                    Cmd::FxReset {
                        request_id,
                        epoch,
                        target,
                        guard,
                    } => (request_id, epoch, target, guard, None),
                    Cmd::FxPreset {
                        request_id,
                        epoch,
                        target,
                        guard,
                        values,
                    } => (request_id, epoch, target, guard, Some(values)),
                    _ => unreachable!(),
                };
                let slot = match guard.as_slice() {
                    [only] => openfader_core::fx::edit::Slot::deserialize(only).ok(),
                    _ => None,
                };
                let plain = match guard.as_slice() {
                    [only] => openfader_core::fx::edit::PlainSlot::deserialize(only).ok(),
                    _ => None,
                };
                let result: anyhow::Result<()> = async {
                    if let Some(seen) = &plain {
                        return self
                            .load_plain_fx_slot(writer, &request_id, epoch, seen, values.as_ref())
                            .await;
                    }
                    if let Some(seen) = &slot {
                        return self
                            .load_fx_slot(writer, &request_id, epoch, &target, seen, values.as_ref())
                            .await;
                    }
                    anyhow::ensure!(
                        !request_id.is_empty() && request_id.len() <= 128,
                        "Invalid FX request ID"
                    );
                    let driver_id = self.active_driver();
                    let driver = self.drv(&driver_id);
                    let context = || {
                        self.has_client(writer)
                            && self.session_live(&driver_id, epoch)
                            && self.policy_of(writer).allow_master().is_ok()
                            && self
                                .check_solo_scope(std::slice::from_ref(&target), writer)
                                .is_ok()
                    };
                    anyhow::ensure!(context(), "FX access or connection changed");
                    let block: Vec<_> = driver
                        .destination_controls()
                        .into_iter()
                        .filter(|r| r.target == target && r.surface == "fx")
                        .collect();
                    let serialized = Self::destination_rows(&block);
                    anyhow::ensure!(
                        !block.is_empty()
                            && block.iter().any(|r| r.id == "algorithm" && r.preset)
                            && guard.len() <= 64
                            && guard.len() == serialized.len()
                            && guard
                                .iter()
                                .zip(&serialized)
                                .all(|(a, b)| guard_value_matches(a, b)),
                        "FX preset source changed or unavailable; reopen presets"
                    );
                    if let Some(values) = values {
                        driver
                            .apply_fx_preset_guarded(&target, &values, &block, &context)
                            .await?;
                    } else {
                        anyhow::ensure!(
                            driver.fx_reset_targets().contains(&target),
                            "Verified native FX reset unavailable for this source algorithm"
                        );
                        driver.reset_fx_guarded(&target, &block, &context).await?;
                    }
                    anyhow::ensure!(
                        context(),
                        "FX access or connection changed; result uncertain"
                    );
                    self.note_writer_activity(writer);
                    Ok(())
                }
                .await;
                if slot.is_some() || plain.is_some() {
                    out.push(self.fx_message_cached());
                }
                self.request_destination_refresh();
                Ok(Some(Event::FxPresetResult {
                    request_id,
                    epoch,
                    accepted: result.is_ok(),
                    message: result.err().map(|e| e.to_string()),
                }))
            }
            // R2 mix-bus masters (0-based `bus` over `0..bus_count()`).
            Cmd::DestinationParam {
                request_id,
                target,
                control,
                value,
                expected,
                epoch,
                guard,
                output_relationship,
            } => {
                let mut applied = None;
                let result: anyhow::Result<()> = async {
                    anyhow::ensure!(
                        !request_id.is_empty() && request_id.len() <= 128,
                        "Invalid destination request ID."
                    );
                    anyhow::ensure!(
                        !self.reads_suspended.load(Ordering::Acquire)
                            && epoch == self.connection_gen.load(Ordering::Acquire),
                        "Destination connection changed; reopen the control."
                    );
                    anyhow::ensure!(
                        value.is_finite() && expected.is_finite(),
                        "Destination values must be finite."
                    );
                    // Regranting the same role cannot revive an in-flight edit.
                    let policy_revision = self.client_policy_revision(writer)
                        .ok_or_else(|| anyhow::anyhow!("Destination client disconnected."))?;
                    let policy_current = || self.client_policy_revision(writer) == Some(policy_revision);
                    let driver = self.active_drv();
                    let controls = driver.destination_controls();
                    let row = controls
                        .iter()
                        .find(|row| row.target == target && row.id == control)
                        .ok_or_else(|| anyhow::anyhow!("Destination control unavailable."))?;
                    anyhow::ensure!(
                        row.active_in(&controls) == Some(true),
                        "Destination control is inactive or its dependency is unavailable."
                    );
                    anyhow::ensure!(!row.read_only, "Destination control is read-only.");
                    let destination_family = if row.surface == "output_link" {
                        None
                    } else if row.surface.starts_with("output_") {
                        Some("processing")
                    } else if row.send_slot.is_some() {
                        Some("tap")
                    } else {
                        None
                    };
                    if let Some(family) = destination_family {
                        self.check_output_relationship_witness(
                            &self.active_driver(),
                            &target,
                            family,
                            &output_relationship,
                        )?;
                    } else {
                        anyhow::ensure!(
                            output_relationship.is_none(),
                            "Unexpected output relationship guard"
                        );
                    }
                    if !matches!(
                        row.surface.as_str(),
                        "solo"
                            | "exclusive_solo"
                            | "manual_solo"
                            | "solo_release"
                            | "input_insert"
                    ) {
                        policy.allow_master()?;
                    }
                    anyhow::ensure!(
                        row.allows_value(value),
                        "Destination value is not advertised."
                    );
                    anyhow::ensure!(
                        row.current
                            .as_ref()
                            .is_some_and(|current| current.value == expected),
                        "Destination changed; reopen the control."
                    );
                    let shared_surface = GUARDED_SURFACES.contains(&row.surface.as_str());
                    anyhow::ensure!(
                        (!shared_surface
                            && !(row.surface == "send" && control == "tap")
                            && !row.surface.starts_with("output_")
                            && row.gesture.is_none())
                            || guard.is_some(),
                        "Shared control requires the current configuration guard."
                    );
                    if let Some(guard) = guard {
                        let block: Vec<_> = controls
                            .iter()
                            .filter(|r| r.target == target && r.surface == row.surface)
                            .cloned()
                            .collect();
                        let serialized = Self::destination_rows(&block);
                        anyhow::ensure!(
                            (row.preset
                                || shared_surface
                                || row.surface.starts_with("output_")
                                || (row.surface == "send" && control == "tap")
                                || row.gesture.is_some())
                                && row.revision.is_some()
                                && row.generation.is_some()
                                && !guard.is_empty()
                                && guard.len() <= 64
                                && guard.len() == serialized.len()
                                && guard
                                    .iter()
                                    .zip(&serialized)
                                    .all(|(a, b)| guard_value_matches(a, b)),
                            "Shared control changed; reopen the control."
                        );
                        let driver_id = self.active_driver();
                        let receipt = if row.surface == "mute_group" {
                            let result = self.write_guarded_mute_group(
                                row, value, writer, epoch, policy_revision,
                            ).await;
                            if result.is_err() && epoch == self.connection_gen.load(Ordering::Acquire) {
                                self.request_destination_refresh();
                            }
                            Some(result?)
                        } else if row.surface == "key_listen" {
                            let mut lease = self.key_listen.lock().await;
                            let result = self.write_key_listen(
                                row, value, writer, epoch, policy_revision,
                            ).await;
                            if result.is_ok() {
                                *lease = (value == 1.0).then(|| (epoch, writer.to_owned()));
                            } else if epoch == self.connection_gen.load(Ordering::Acquire) {
                                self.request_destination_refresh();
                            }
                            Some(result?)
                        } else if matches!(row.surface.as_str(), "exclusive_solo" | "manual_solo" | "solo_release" | "solo_clear") {
                            let result = self.write_guarded_solo(
                                row, value, writer, epoch, policy_revision,
                            ).await;
                            if result.is_err() && epoch == self.connection_gen.load(Ordering::Acquire) {
                                // A verified release can precede an interrupted activation.
                                self.request_destination_refresh();
                            }
                            Some(result?)
                        } else if row.surface == "output_link" {
                            let relationships = driver.output_relationships();
                            let relationship = relationships
                                .iter()
                                .find(|r| r.members.contains(&target))
                                .ok_or_else(|| {
                                    anyhow::anyhow!("Output relationship unavailable")
                                })?;
                            anyhow::ensure!(
                                relationship.members == row.members
                                    && relationship.members.len() == 2
                                    && relationship.members[0] != relationship.members[1],
                                "Output link scope changed"
                            );
                            let check = || -> anyhow::Result<()> {
                                anyhow::ensure!(
                                    self.session_live(&driver_id, epoch),
                                    "Output link session changed"
                                );
                                let current = driver.output_relationships();
                                anyhow::ensure!(
                                    current.len() == relationships.len()
                                        && current.iter().zip(&relationships).all(
                                            |(now, before)| {
                                                if before.id == relationship.id {
                                                    now.id == before.id
                                                        && now.generation == before.generation
                                                        && now.members == before.members
                                                } else {
                                                    now == before
                                                }
                                            }
                                        ),
                                    "Output link identity or another pair changed"
                                );
                                self.policy_of(writer).allow_master_fader(1.0)?;
                                self.check_target_control_scope(&row.members, writer)?;
                                // Linking can copy sends, assignments and dormant data.
                                for ch in 0..driver.strip_count() as u16 {
                                    let policy = self.policy_of(writer);
                                    policy.allow_assign(StripId(ch))?;
                                    policy.allow_rename(StripId(ch))?;
                                    policy.allow_fader(StripId(ch), 1.0)?;
                                    anyhow::ensure!(
                                        self.lock_holder(ch).is_none_or(|h| h == writer),
                                        "Output link shared scope locked"
                                    );
                                }
                                Ok(())
                            };
                            anyhow::ensure!(
                                relationships == driver.output_relationships(),
                                "Output link changed before dispatch"
                            );
                            check()?;
                            Some(
                                driver
                                    .set_output_link_guarded(
                                        &target,
                                        &control,
                                        value,
                                        expected,
                                        &block,
                                        &|| check().is_ok(),
                                    )
                                    .await?,
                            )
                        } else if matches!(row.surface.as_str(), "solo" | "input_insert") {
                            self.check_solo_scope(&row.members, writer)?;
                            let context = || {
                                self.session_live(&driver_id, epoch)
                                    && self.check_solo_scope(&row.members, writer).is_ok()
                                    && policy_current()
                            };
                            if row.surface == "solo" {
                                Some(
                                    driver
                                        .set_target_solo(
                                            &target, &control, value, expected, &block, &context,
                                        )
                                        .await?,
                                )
                            } else {
                                driver
                                    .set_output_processor_guarded(
                                        &target, &control, value, expected, &block, &context,
                                    )
                                    .await?
                            }
                        } else if matches!(
                            row.surface.as_str(),
                            "bus_link"
                                | "link_policy"
                                | "usb_interface"
                                | "safe_levels"
                                | "midi_setup"
                                | "mute_behavior"
                                | "clock_rate"
                        ) {
                            anyhow::ensure!(
                                row.surface != "bus_link"
                                    || !driver.setup_actions().iter().any(|action| {
                                        action.id == "bus_link" && action.unavailable.is_none()
                                    }),
                                "Review the bus link first"
                            );
                            let topology = driver.topology();
                            let members = row
                                .members
                                .iter()
                                .map(|key| {
                                    let index = openfader_core::strip_index_for_key(&topology, key)
                                        .ok_or_else(|| {
                                            anyhow::anyhow!("Shared mixer scope unavailable")
                                        })?;
                                    anyhow::ensure!(
                                        row.surface != "bus_link"
                                            || strip_is_kind(&topology, StripKind::Bus, index),
                                        "Bus link member is not a bus"
                                    );
                                    Ok(StripId(u16::try_from(index)?))
                                })
                                .collect::<anyhow::Result<Vec<_>>>()?;
                            if row.surface != "bus_link" {
                                let roster = (0..driver.strip_count())
                                    .map(|index| {
                                        openfader_core::strip_key_for_index(&topology, index)
                                    })
                                    .collect::<Option<Vec<_>>>()
                                    .ok_or_else(|| {
                                        anyhow::anyhow!("Shared mixer scope unavailable")
                                    })?;
                                anyhow::ensure!(
                                    !roster.is_empty() && row.members == roster,
                                    "Complete mixer scope required"
                                );
                            } else {
                                anyhow::ensure!(
                                    members.len() == 2 && members[0] != members[1],
                                    "Shared mixer scope unavailable"
                                );
                            }
                            let check = || -> anyhow::Result<()> {
                                anyhow::ensure!(
                                    self.session_live(&driver_id, epoch),
                                    "Shared mixer session changed"
                                );
                                if row.surface == "clock_rate" && value != expected {
                                    let main = topology
                                        .iter()
                                        .find(|family| {
                                            family.kind == openfader_core::StripKind::Main
                                        })
                                        .ok_or_else(|| {
                                            anyhow::anyhow!("Main LR state unavailable")
                                        })?;
                                    anyhow::ensure!(
                                        self.param_cache
                                            .read()
                                            .unwrap()
                                            .get(&(main.first as u16))
                                            .and_then(|params| params.get("mute"))
                                            .and_then(Value::as_bool)
                                            == Some(true),
                                        "Mute Main LR before changing clock rate"
                                    );
                                }
                                let policy = self.policy_of(writer);
                                if row.surface == "clock_rate" {
                                    policy.allow_master_mute()?;
                                }
                                // Shared device reconfiguration affects the full mixer.
                                // Require full-range mixer access at dispatch.
                                policy.allow_master_fader(1.0)?;
                                for member in &members {
                                    policy.allow_assign(*member)?;
                                    policy.allow_rename(*member)?;
                                    policy.allow_fader(*member, 1.0)?;
                                    anyhow::ensure!(
                                        self.lock_holder(member.0)
                                            .is_none_or(|holder| holder == writer),
                                        "Shared mixer member locked"
                                    );
                                }
                                anyhow::ensure!(policy_current(), "Shared mixer access changed");
                                Ok(())
                            };
                            check()?;
                            driver
                                .set_output_processor_guarded(
                                    &target,
                                    &control,
                                    value,
                                    expected,
                                    &block,
                                    &|| check().is_ok(),
                                )
                                .await?
                        } else if row.surface == "send" && control == "tap" {
                            let relationship =
                                self.output_relationship_witness(&driver_id, &target, "tap")?;
                            let members = relationship
                                .as_ref()
                                .map(|r| r.members.clone())
                                .unwrap_or_else(|| row.members.clone());
                            let check = || -> anyhow::Result<()> {
                                anyhow::ensure!(
                                    self.session_live(&driver_id, epoch),
                                    "Output tap session changed"
                                );
                                self.check_output_relationship_witness(
                                    &driver_id,
                                    &target,
                                    "tap",
                                    &relationship,
                                )?;
                                self.policy_of(writer).allow_master()?;
                                self.check_target_control_scope(&members, writer)
                            };
                            check()?;
                            driver
                                .set_output_processor_guarded(
                                    &target,
                                    &control,
                                    value,
                                    expected,
                                    &block,
                                    &|| check().is_ok(),
                                )
                                .await?
                        } else if row.surface.starts_with("output_")
                            || row.surface == "automix_settings"
                        {
                            let mut members = row.members.clone();
                            let topology = driver.topology();
                            for key in &row.members {
                                if let Some(index) =
                                    openfader_core::strip_index_for_key(&topology, key)
                                {
                                    for member in driver
                                        .control_members(StripId(index as u16), &control)
                                        .await?
                                    {
                                        if let Some(key) = openfader_core::strip_key_for_index(
                                            &topology,
                                            member.0 as usize,
                                        ) {
                                            if !members.contains(&key) {
                                                members.push(key);
                                            }
                                        }
                                    }
                                }
                            }
                            anyhow::ensure!(
                                self.session_live(&driver_id, epoch),
                                "Destination connection changed; reopen the control."
                            );
                            if !members.is_empty() {
                                self.check_solo_scope(&members, writer)?;
                            }
                            let context = || {
                                self.session_live(&driver_id, epoch)
                                    && self.policy_of(writer).allow_master().is_ok()
                                    && destination_family.is_none_or(|family| {
                                        self.check_output_relationship_witness(
                                            &driver_id,
                                            &target,
                                            family,
                                            &output_relationship,
                                        )
                                        .is_ok()
                                    })
                                    && (|| -> anyhow::Result<()> {
                                        let mut current = Vec::new();
                                        for key in &row.members {
                                            let Some(index) =
                                                openfader_core::strip_index_for_key(&topology, key)
                                            else {
                                                current.push(key.clone());
                                                continue;
                                            };
                                            match driver.current_control_members(
                                                StripId(index as u16),
                                                &control,
                                            )? {
                                                Some(companions) => {
                                                    for member in companions {
                                                        let key =
                                                            openfader_core::strip_key_for_index(
                                                                &topology,
                                                                member.0 as usize,
                                                            )
                                                            .ok_or_else(|| {
                                                                anyhow::anyhow!(
                                                                    "Missing control member"
                                                                )
                                                            })?;
                                                        if !current.contains(&key) {
                                                            current.push(key);
                                                        }
                                                    }
                                                }
                                                None => {
                                                    return self.check_solo_scope(&members, writer)
                                                }
                                            }
                                        }
                                        if current.is_empty() {
                                            // Global controls have no strip members;
                                            // master policy was checked above.
                                            Ok(())
                                        } else {
                                            self.check_solo_scope(&current, writer)
                                        }
                                    })()
                                    .is_ok()
                                    && policy_current()
                            };
                            driver
                                .set_output_processor_guarded(
                                    &target, &control, value, expected, &block, &context,
                                )
                                .await?
                        } else if row.surface == "routing" {
                            let context = || {
                                self.session_live(&driver_id, epoch)
                                    && self.policy_of(writer).allow_master().is_ok()
                                    && policy_current()
                            };
                            Some(
                                driver
                                    .set_routing_control_guarded(
                                        &target, &control, value, expected, &block, &context,
                                    )
                                    .await?,
                            )
                        } else if row.surface == "fx" {
                            // Slot changes can affect a provider-declared set
                            // of insert owners as well as the send and return.
                            let mut members = row.members.clone();
                            if !members.contains(&target) {
                                members.push(target.clone());
                            }
                            self.check_solo_scope(&members, writer)?;
                            let context = || {
                                self.session_live(&driver_id, epoch)
                                    && self.policy_of(writer).allow_master().is_ok()
                                    && self.check_solo_scope(&members, writer).is_ok()
                                    && policy_current()
                            };
                            Some(
                                driver
                                    .set_fx_control_guarded(
                                        &target, &control, value, expected, &block, &context,
                                    )
                                    .await?,
                            )
                        } else if super::signal::is_signal(row) {
                            self.write_signal(
                                driver.as_ref(),
                                row,
                                (value, expected),
                                &block,
                                (writer, policy_revision),
                            )
                            .await?
                        } else {
                            anyhow::ensure!(policy_current(), "Destination access changed");
                            driver
                                .set_destination_control_guarded(
                                    &target, &control, value, expected, &block,
                                )
                                .await?
                        };
                        if let Some(receipt) = receipt {
                            anyhow::ensure!(
                                receipt.target == target
                                    && receipt.id == control
                                    && receipt.surface == row.surface
                                    && receipt.gesture == row.gesture
                                    && receipt.revision != row.revision
                                    && receipt
                                        .current
                                        .as_ref()
                                        .is_some_and(|v| v.verified && v.value == value)
                                    && receipt.revision.is_some()
                                    && receipt.generation == row.generation,
                                "Invalid guarded-write receipt; result uncertain"
                            );
                            applied = Self::destination_rows(&[receipt]).into_iter().next();
                        }
                        anyhow::ensure!(
                            row.gesture.is_none() || applied.is_some(),
                            "Gesture write lacks independent receipt; result uncertain"
                        );
                    } else {
                        anyhow::ensure!(policy_current(), "Destination access changed");
                        driver
                            .set_destination_control(&target, &control, value, expected)
                            .await?;
                    }
                    anyhow::ensure!(
                        epoch == self.connection_gen.load(Ordering::Acquire),
                        "Destination connection changed while writing; result uncertain."
                    );
                    self.note_writer_activity(writer);
                    self.request_destination_refresh();
                    anyhow::ensure!(
                        policy_current(),
                        "Destination access changed during write; result uncertain."
                    );
                    Ok(())
                }
                .await;
                let accepted = result.is_ok();
                let mut message = result.err().map(|error| error.to_string());
                if accepted
                    && self.active_drv().destination_controls().iter().any(|row| {
                        row.target == target
                            && row.id == control
                            && row
                                .current
                                .as_ref()
                                .is_some_and(|current| current.verified && current.value != value)
                    })
                {
                    message = Some(
                        "Command accepted, but the latest mixer value differs. Reopen the control."
                            .to_string(),
                    );
                }
                Ok(Some(Event::DestinationControlResult {
                    applied: if accepted { applied } else { None },
                    request_id,
                    epoch,
                    accepted,
                    message,
                }))
            }
            Cmd::BusFader {
                bus,
                value,
                output_relationship,
            } => {
                let value = openfader_core::validate_fader(value)?;
                let policy_revision = self.client_policy_revision(writer)
                    .ok_or_else(|| anyhow::anyhow!("Bus master client disconnected"))?;
                // Preserve the sibling for read failures. As in
                // `refresh_param`, a disagreeing immediate read can be the
                // desk's pre-write value; echo the submitted value instead.
                // This bus display frame does not establish verified proof.
                let target = openfader_core::strip_key("bus", u16::from(bus) + 1);
                if !self.owns_outputs(policy, std::slice::from_ref(&target)) {
                    policy.allow_master_fader(value)?;
                }
                let (driver_id, epoch, relationship) =
                    self.admit_master_relationship(&target, &output_relationship)?;
                let driver = self.drv(&driver_id);
                let muted = driver.get_bus_mute(bus).await.ok();
                if let Some(error) = self
                    .admit_bus_strip(bus, "fader", Some(value), writer, &driver_id, epoch)
                    .await?
                {
                    return Ok(Some(error));
                }
                if !self
                    .dispatch_output_master(
                        &target,
                        "fader",
                        value,
                        writer,
                        (&driver_id, epoch),
                        &relationship,
                    )
                    .await?
                {
                    self.dispatch_bus_master(
                        bus,
                        "fader",
                        ParamValue::Float(value),
                        (writer, policy_revision),
                        &driver_id,
                        epoch,
                    )
                    .await?;
                }
                self.note_writer_activity(writer);
                out.push(match (self.bus_message(bus).await, muted) {
                    (Ok(mut m), _) => {
                        match &mut m {
                            Event::Bus { fader, .. }
                                if !driver.param_readback_equivalent(
                                    "fader", &ParamValue::Float(*fader), &ParamValue::Float(value)
                                ).unwrap_or_else(|| refresh_agrees(&json!(*fader), &json!(value))) =>
                            {
                                *fader = value;
                            }
                            _ => {}
                        }
                        m
                    }
                    (Err(_), Some(muted)) => Event::Bus {
                        bus,
                        fader: value,
                        muted,
                        key: bus_event_key(bus),
                    },
                    (Err(e), None) => return Err(e),
                });
                Ok(None)
            }
            Cmd::BusMute {
                bus,
                muted,
                output_relationship,
            } => {
                let policy_revision = self.client_policy_revision(writer)
                    .ok_or_else(|| anyhow::anyhow!("Bus master client disconnected"))?;
                let target = openfader_core::strip_key("bus", u16::from(bus) + 1);
                if !self.owns_outputs(policy, std::slice::from_ref(&target)) {
                    policy.allow_master_mute()?;
                }
                let (driver_id, epoch, relationship) =
                    self.admit_master_relationship(&target, &output_relationship)?;
                let driver = self.drv(&driver_id);
                let fader = driver.get_bus_fader(bus).await.ok();
                if let Some(error) = self
                    .admit_bus_strip(bus, "mute", None, writer, &driver_id, epoch)
                    .await?
                {
                    return Ok(Some(error));
                }
                if !self
                    .dispatch_output_master(
                        &target,
                        "mute",
                        if muted { 1.0 } else { 0.0 },
                        writer,
                        (&driver_id, epoch),
                        &relationship,
                    )
                    .await?
                {
                    self.dispatch_bus_master(
                        bus,
                        "mute",
                        ParamValue::Bool(muted),
                        (writer, policy_revision),
                        &driver_id,
                        epoch,
                    )
                    .await?;
                }
                self.note_writer_activity(writer);
                out.push(match (self.bus_message(bus).await, fader) {
                    (Ok(mut m), _) => {
                        // Bool agreement is exact; retain the accepted
                        // write on a stale read, without caching it as proof.
                        if let Event::Bus { muted: read, .. } = &mut m {
                            *read = muted;
                        }
                        m
                    }
                    (Err(_), Some(fader)) => Event::Bus {
                        bus,
                        fader,
                        muted,
                        key: bus_event_key(bus),
                    },
                    (Err(e), None) => return Err(e),
                });
                Ok(None)
            }
            // R2 subgroup masters (0-based `group` over `0..subgroup_count()`).
            Cmd::SubgroupFader {
                group,
                value,
                output_relationship,
            } => {
                let value = openfader_core::validate_fader(value)?;
                policy.allow_master_fader(value)?;
                let target = openfader_core::strip_key("subgroup", u16::from(group) + 1);
                let (driver_id, epoch, relationship) =
                    self.admit_master_relationship(&target, &output_relationship)?;
                let muted = self.active_drv().get_subgroup_mute(group).await.ok();
                if !self
                    .dispatch_output_master(
                        &target,
                        "fader",
                        value,
                        writer,
                        (&driver_id, epoch),
                        &relationship,
                    )
                    .await?
                {
                    self.drv(&driver_id)
                        .set_subgroup_fader(group, value)
                        .await?;
                }
                self.note_writer_activity(writer);
                out.push(match (self.subgroup_message(group).await, muted) {
                    (Ok(m), _) => m,
                    (Err(_), Some(muted)) => Event::Subgroup {
                        group,
                        fader: value,
                        muted,
                        key: subgroup_event_key(group),
                    },
                    (Err(e), None) => return Err(e),
                });
                Ok(None)
            }
            Cmd::SubgroupMute {
                group,
                muted,
                output_relationship,
            } => {
                policy.allow_master_mute()?;
                let target = openfader_core::strip_key("subgroup", u16::from(group) + 1);
                let (driver_id, epoch, relationship) =
                    self.admit_master_relationship(&target, &output_relationship)?;
                let fader = self.active_drv().get_subgroup_fader(group).await.ok();
                if !self
                    .dispatch_output_master(
                        &target,
                        "mute",
                        if muted { 1.0 } else { 0.0 },
                        writer,
                        (&driver_id, epoch),
                        &relationship,
                    )
                    .await?
                {
                    self.drv(&driver_id).set_subgroup_mute(group, muted).await?;
                }
                self.note_writer_activity(writer);
                out.push(match (self.subgroup_message(group).await, fader) {
                    (Ok(m), _) => m,
                    (Err(_), Some(fader)) => Event::Subgroup {
                        group,
                        fader,
                        muted,
                        key: subgroup_event_key(group),
                    },
                    (Err(e), None) => return Err(e),
                });
                Ok(None)
            }
            // R2 group membership (channel-scoped lock + master gate).
            Cmd::SubgroupAssign {
                ch,
                group,
                member,
                key,
                output_relationship,
            } => {
                let driver_id = self.active_driver();
                let epoch = self.connection_gen.load(Ordering::Acquire);
                let ch = self.resolve_strip(ch, key.as_deref())?;
                let target = openfader_core::strip_key("subgroup", u16::from(group) + 1);
                let relationship =
                    self.output_relationship_witness(&driver_id, &target, "assignment")?;
                anyhow::ensure!(
                    relationship == output_relationship,
                    "Output relationship guard changed or missing"
                );
                if let Some(error) = self.admit_assignment_members(ch, writer).await? {
                    return Ok(Some(error));
                }
                let driver = self.drv(&driver_id);
                if let Some(relationship) = &relationship {
                    anyhow::ensure!(
                        driver.guarded_send_writes(),
                        "Checked assignment dispatch unavailable"
                    );
                    let check = |members: &[StripId]| -> anyhow::Result<()> {
                        anyhow::ensure!(
                            self.session_live(&driver_id, epoch),
                            "Assignment session changed"
                        );
                        self.check_output_relationship_witness(
                            &driver_id,
                            &target,
                            "assignment",
                            &Some(relationship.clone()),
                        )?;
                        self.check_target_control_scope(&relationship.members, writer)?;
                        for source in members.iter().chain(std::iter::once(&StripId(ch))) {
                            self.policy_of(writer).allow_assign(*source)?;
                            anyhow::ensure!(
                                self.lock_holder(source.0).is_none_or(|h| h == writer),
                                "Assignment source locked"
                            );
                        }
                        Ok(())
                    };
                    check(&[StripId(ch)])?;
                    driver
                        .set_param_guarded_checked(
                            StripId(ch),
                            &format!("sub{}", u16::from(group) + 1),
                            ParamValue::Bool(member),
                            &BTreeMap::new(),
                            &check,
                        )
                        .await?;
                } else {
                    anyhow::ensure!(
                        self.session_live(&driver_id, epoch),
                        "Assignment session changed"
                    );
                    driver
                        .set_subgroup_assign(StripId(ch), group, member)
                        .await?;
                }
                self.note_writer_activity(writer);
                out.push(Event::SubgroupAssign {
                    ch,
                    group,
                    member,
                    key: self.active_strip_key(ch),
                });
                Ok(None)
            }
            Cmd::MuteGroup { group, muted } => {
                policy.allow_master_mute()?;
                let driver = self.active_drv();
                anyhow::ensure!(
                    !driver.guarded_mute_group_writes(),
                    "Mute group requires a current member guard."
                );
                driver.set_mute_group(group, muted).await?;
                self.note_writer_activity(writer);
                // Display-continuity echo: the inclusive getter already
                // carries own writes, so fall back to the submitted value
                // only when nothing was ever pushed (no fabrication: this IS
                // the submitted value, and these frames carry no `authority`
                // field, see the `param` event).
                let muted = self
                    .active_drv()
                    .get_mute_group(group)
                    .await
                    .unwrap_or(muted);
                out.push(Event::MuteGroup {
                    group,
                    muted,
                    key: mute_group_event_key(group),
                });
                Ok(None)
            }
            Cmd::MuteGroupAssign {
                ch,
                group,
                member,
                key,
            } => {
                let id = self.active_driver();
                let epoch = self.connection_gen.load(Ordering::Acquire);
                let policy_revision = self.client_policy_revision(writer)
                    .ok_or_else(|| anyhow::anyhow!("Mute group client disconnected."))?;
                let ch = self.resolve_strip(ch, key.as_deref())?;
                if let Some(error) = self.admit_assignment_members(ch, writer).await? {
                    return Ok(Some(error));
                }
                let driver = self.drv(&id);
                let check = |members: &[StripId]| -> anyhow::Result<()> {
                    anyhow::ensure!(self.session_live(&id, epoch), "mixer session changed");
                    let policy = self.policy_of(writer);
                    for member in std::iter::once(&StripId(ch)).chain(members) {
                        policy.allow_assign(*member)?;
                        self.ensure_unlocked(member.0, writer)?;
                    }
                    anyhow::ensure!(
                        self.client_policy_revision(writer) == Some(policy_revision),
                        "Mute group access changed"
                    );
                    Ok(())
                };
                check(&[])?;
                let observed = driver
                    .set_mute_group_assign_checked(StripId(ch), group, member, &check)
                    .await?;
                self.note_writer_activity(writer);
                if let Some(updates) = observed {
                    // Receipt time orders the preimage, the confirmed change
                    // and any later surface edit without synthesizing a peer.
                    for update in updates {
                        self.apply_received(
                            update.strip.0,
                            &update.param,
                            &update.value,
                            update.received_at,
                            None,
                        );
                    }
                    self.request_destination_refresh();
                } else {
                    out.push(Event::MuteGroupAssign {
                        ch,
                        group,
                        member,
                        key: self.active_strip_key(ch),
                    });
                }
                Ok(None)
            }

            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
