//! Processing command arms.

use super::*;

mod preset_stop;
pub(crate) use preset_stop::FxPresetStops;

impl Engine {
    /// Active driver for an FX command, after the slot range check.
    fn fx_slot_driver(&self, slot: u8) -> anyhow::Result<(String, Arc<dyn DynDriver>)> {
        let driver = self.active_driver();
        let drv = self.drv(&driver);
        let max = drv.fx_slot_count();
        if slot == 0 || (slot as usize) > max {
            anyhow::bail!("fx slot {slot} out of range 1..={max} on {driver}");
        }
        Ok((driver, drv))
    }

    async fn finish_fx_write(
        &self,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Option<Event>> {
        self.note_writer_activity(writer);
        out.push(self.fx_message().await);
        Ok(None)
    }

    async fn finish_patch_write(
        &self,
        strip: u16,
        target: &str,
        from: Value,
        to: Value,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Option<Event>> {
        let key = if target.is_empty() {
            "patch".to_string()
        } else {
            format!("patch/{target}")
        };
        self.offline_note(strip, &key, from, to).await;
        self.note_writer_activity(writer);
        out.push(self.routing_message().await);
        Ok(None)
    }

    fn fx_edit_check<'a>(
        &'a self,
        writer: &'a str,
        request_id: &str,
        slot: u8,
        name: &'a str,
        epoch: u64,
        preset: bool,
    ) -> anyhow::Result<impl Fn() -> anyhow::Result<()> + Send + Sync + 'a> {
        anyhow::ensure!(
            !request_id.is_empty() && request_id.len() <= 128,
            "Invalid FX request ID."
        );
        let driver = self.active_drv();
        let policy_revision = self.client_policy_revision(writer)
            .ok_or_else(|| anyhow::anyhow!("FX client disconnected."))?;
        let members = driver
            .fx_edit_members(slot)
            .ok_or_else(|| anyhow::anyhow!("FX slot unavailable."))?;
        let locks = preset.then(|| super::mix_copy::ReviewedLocks::capture(self));
        let started = std::time::Instant::now();
        let check = move || {
            self.policy_of(writer).allow_recall()?;
            if preset {
                {
                    let sync = self.sync_state.lock().unwrap();
                    anyhow::ensure!(self.link.read().unwrap().state == "connected"
                        && self.hydrating.load(Ordering::Acquire) == 0
                        && sync.master_recovery.as_ref().is_none_or(|r| started >= r.since),
                        "FX preset connection changed.");
                }
                anyhow::ensure!(started.elapsed() < std::time::Duration::from_secs(6)
                    && driver.fx_edit_members(slot).as_ref() == Some(&members),
                    "FX preset review expired.");
            }
            anyhow::ensure!(
                self.client_policy_revision(writer) == Some(policy_revision)
                    && self.active_driver() == name
                    && driver.name() == name
                    && self.connection_gen.load(Ordering::Acquire) == epoch
                    && !self.reads_suspended.load(Ordering::Acquire)
                    && !self.offline.read().unwrap().active
                    && driver.guarded_fx_parameters(),
                "FX connection changed."
            );
            self.check_control_scope(&members, writer, locks.as_ref())
                .map_err(|_| anyhow::anyhow!("FX controls locked or restricted."))
        };
        check()?;
        Ok(check)
    }

    /// A preset or reset of a numbered slot. `target` names its return.
    pub(super) async fn load_fx_slot(
        &self,
        writer: &str,
        request_id: &str,
        epoch: u64,
        target: &str,
        seen: &openfader_core::fx::edit::Slot,
        values: Option<&openfader_core::fx::FxPresetValues>,
    ) -> anyhow::Result<()> {
        let guard = &seen.guard;
        let driver = self.active_drv();
        anyhow::ensure!(
            guard.slot == Some(seen.slot)
                && guard.epoch == epoch
                && driver.fx_control_target(seen.slot).as_deref() == Some(target),
            "FX slot changed. Reopen presets."
        );
        let check =
            self.fx_edit_check(writer, request_id, seen.slot, &guard.driver, epoch, false)?;
        driver.load_fx_slot(seen, values, &check).await?;
        self.note_writer_activity(writer);
        Ok(())
    }

    /// A stored preset for a numbered slot without revisions. The driver
    /// confirms every value, as it does when a scene is recalled.
    pub(super) async fn load_plain_fx_slot(
        &self,
        writer: &str,
        request_id: &str,
        epoch: u64,
        seen: &openfader_core::fx::edit::PlainSlot,
        values: Option<&openfader_core::fx::FxPresetValues>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !request_id.is_empty() && request_id.len() <= 128,
            "Invalid FX request ID."
        );
        let (driver_id, driver) = self.fx_slot_driver(seen.slot)?;
        let policy_revision = self.client_policy_revision(writer)
            .ok_or_else(|| anyhow::anyhow!("FX client disconnected."))?;
        let check = || -> anyhow::Result<()> {
            self.policy_of(writer).allow_recall()?;
            anyhow::ensure!(
                self.client_policy_revision(writer) == Some(policy_revision)
                    && self.session_live(&driver_id, epoch)
                    && !self.offline.read().unwrap().active,
                "FX connection changed."
            );
            Ok(())
        };
        check()?;
        anyhow::ensure!(
            !driver.guarded_fx_parameters(),
            "FX presets require a current slot guard."
        );
        let values = values.ok_or_else(|| {
            anyhow::anyhow!("The default values of this effect are not known.")
        })?;
        let effect = driver
            .fx_type_caps()
            .into_iter()
            .find(|effect| effect.number == Some(values.algorithm))
            .ok_or_else(|| anyhow::anyhow!("This mixer does not have the stored effect."))?;
        anyhow::ensure!(
            effect.slots.is_empty() || effect.slots.contains(&seen.slot),
            "{} is not available in FX slot {}.",
            effect.label,
            seen.slot
        );
        anyhow::ensure!(
            !effect.params.is_empty()
                && effect.params.len() == values.parameters.len()
                && effect.params.iter().all(|param| {
                    values
                        .parameters
                        .get(&param.id)
                        .is_some_and(|value| (0.0..=1.0).contains(value))
                }),
            "Preset does not match this effect."
        );
        let index = driver
            .fx_type_index_for_slot(seen.slot, &effect.id)
            .ok_or_else(|| anyhow::anyhow!("This mixer does not have the stored effect."))?;
        let seen_now = self.fx_cache.read().unwrap().iter().any(|row| {
            row.slot == seen.slot && row.fx_type == seen.algorithm && row.params == seen.expected
        });
        let loaded = driver.fx_type_index(seen.slot).await;
        anyhow::ensure!(
            seen_now
                && loaded.and_then(|index| driver.fx_type_name_for_slot(seen.slot, index))
                    == Some(seen.algorithm.as_str()),
            "FX slot changed. Reopen presets."
        );
        check()?;
        let result = driver
            .fx_apply_row(seen.slot, &effect.id, true, false, &values.parameters)
            .await;
        check()?;
        if let Err(error) = result {
            // Part of it may have arrived, so read the slot again.
            if let Some(row) = self
                .fx_cache
                .write()
                .unwrap()
                .iter_mut()
                .find(|row| row.slot == seen.slot)
            {
                row.params.clear();
            }
            self.fx_refill_requested.store(true, Ordering::Release);
            return Err(error);
        }
        let now = std::time::Instant::now();
        let row = u16::from(seen.slot);
        self.apply_received(row, "_fx_type", &ParamValue::Float(f32::from(index)), now, None);
        for (id, value) in &values.parameters {
            self.apply_received(
                row,
                &format!("_fx_{id}"),
                &ParamValue::Float(*value),
                std::time::Instant::now(),
                None,
            );
        }
        self.note_writer_activity(writer);
        Ok(())
    }

    pub(super) async fn apply_processing(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
        policy: &Policy,
        routing_context: Option<(String, u64, String, Option<Value>)>,
    ) -> anyhow::Result<Option<Event>> {
        match cmd {
            Cmd::FxSetTypeGuarded(edit) => {
                let result = async {
                    anyhow::ensure!(
                        !self.active_drv().fx_fixed_types(),
                        "Effect types are fixed on this mixer."
                    );
                    anyhow::ensure!(edit.guard.slot == Some(edit.slot), "FX slot changed.");
                    let check = self.fx_edit_check(
                        writer, &edit.request_id, edit.slot, &edit.guard.driver, edit.guard.epoch, false,
                    )?;
                    self.active_drv().fx_replace(&edit, &check).await
                }.await;
                if result.is_ok() {
                    self.note_writer_activity(writer);
                }
                out.push(self.fx_message_cached());
                Ok(Some(Event::FxTypeResult {
                    request_id: edit.request_id,
                    applied: result.is_ok().then_some(edit.next),
                    revision: result.as_ref().ok().copied(),
                    message: result.err().map(|e| e.to_string()),
                }))
            }
            Cmd::FxSetType { slot, fx_type } => {
                policy.allow_recall()?;
                let (driver, drv) = self.fx_slot_driver(slot)?;
                anyhow::ensure!(
                    !drv.guarded_fx_parameters(),
                    "FX replacement requires a current slot guard."
                );
                anyhow::ensure!(
                    !drv.fx_fixed_types(),
                    "Effect types are fixed on this mixer."
                );
                let fx_type = fx_type.trim().to_string();
                if drv.fx_flavor() == FxFlavor::Design {
                    openfader_core::fx::fx_type_meta(&fx_type)
                        .ok_or_else(|| anyhow::anyhow!("unknown fx type {fx_type:?}"))?;
                } else if drv.fx_flavor() == FxFlavor::Numbered {
                    // Desk-native rack: names come from the desk type
                    // table behind `caps.fx`, the short code (`id`, e.g.
                    // `HALL`) or the full display name (`label`, e.g.
                    // `Hall Reverb`); the UI sends the code. Unknown here
                    // means unknown there.
                    if drv.fx_type_index_of(&fx_type).is_none() {
                        anyhow::bail!("unknown fx type {fx_type:?}");
                    }
                } else {
                    anyhow::bail!(
                        "{driver}: fx type select not supported (no verified mapping; UNVERIFIED-ON-RIG)"
                    );
                }
                let from = drv.fx_get_type(slot).unwrap_or_default();
                drv.fx_set_type(slot, &fx_type).await?;
                self.offline_note(slot as u16, "fx/type", json!(from), json!(fx_type.clone()))
                    .await;
                self.refresh_fx_cache().await;
                self.finish_fx_write(writer, out).await
            }
            Cmd::FxParamGuarded(edit) => {
                let stopped = std::sync::atomic::AtomicBool::new(false);
                let result = async {
                    let check = self.fx_edit_check(
                        writer, &edit.request_id, edit.slot, &edit.driver, edit.epoch, edit.preset.is_some(),
                    )?;
                    let driver = self.active_drv();
                    if let Some(step) = &edit.preset {
                        let before = driver.fx_edit_view(edit.slot, edit.epoch)
                            .ok_or_else(|| anyhow::anyhow!("FX preset unavailable."))?;
                        anyhow::ensure!(step.guard.slot == Some(edit.slot)
                            && before.algorithm == edit.algorithm
                            && before.guard == step.guard && before.params == step.expected
                            && before.guard.preset_fields.contains(&edit.id)
                            && edit.paired.is_none()
                            && step.verify_only == (edit.expected == edit.value),
                            "FX preset or slot changed.");
                    }
                    let stop = if edit.preset.is_some() {
                        let roster = self.clients.read().unwrap();
                        anyhow::ensure!(roster.contains_key(writer), "FX client disconnected.");
                        self.fx_preset_stops.start(writer, &edit)?
                    } else {
                        None
                    };
                    if let Some(stop) = stop {
                        let before_send = || {
                            if stop.load(Ordering::Acquire) {
                                stopped.store(true, Ordering::Release);
                                anyhow::bail!("FX preset stopped.");
                            }
                            Ok(())
                        };
                        before_send()?;
                        driver.fx_preset_write(&edit, &check, &before_send).await
                    } else {
                        driver.fx_edit(&edit, &check).await
                    }
                }.await;
                if result.is_ok() && edit.preset.as_ref().is_none_or(|s| !s.verify_only) {
                    self.note_writer_activity(writer);
                }
                out.push(self.fx_message_cached());
                Ok(Some(Event::FxParamResult {
                    request_id: edit.request_id,
                    applied: result.as_ref().ok().map(|v| v.value),
                    param_revision: result.as_ref().ok().map(|v| v.param_revision),
                    paired_revision: result.as_ref().ok().and_then(|v| v.paired_revision),
                    stopped: stopped.into_inner(),
                    message: result.err().map(|e| e.to_string()),
                }))
            }
            Cmd::FxParam { slot, id, value } => {
                policy.allow_recall()?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    anyhow::bail!("fx param {value} out of range 0.0..=1.0");
                }
                let (_, drv) = self.fx_slot_driver(slot)?;
                anyhow::ensure!(
                    !drv.guarded_fx_parameters(),
                    "FX parameters require a current slot guard."
                );
                if drv.fx_flavor() == FxFlavor::Design {
                    let from = drv
                        .fx_get_param_by_id(slot, &id)
                        .map(|v| json!(v))
                        .unwrap_or(Value::Null);
                    drv.fx_set_param_by_id(slot, &id, value)?;
                    self.offline_note(slot as u16, &format!("fx/{id}"), from, json!(value))
                        .await;
                    self.refresh_fx_cache().await;
                } else {
                    let generation = self.connection_gen.load(Ordering::Acquire);
                    drv.fx_set_param(slot, &id, value).await?;
                    // The driver has read it back. The poll takes a while to
                    // come around, and until then the old value would show.
                    let shown = self.fx_cache.read().unwrap().iter()
                        .any(|row| row.slot == slot && row.params.contains_key(&id));
                    if shown && self.connection_gen.load(Ordering::Acquire) == generation {
                        self.apply_received(
                            u16::from(slot),
                            &format!("_fx_{id}"),
                            &ParamValue::Float(value),
                            std::time::Instant::now(),
                            None,
                        );
                    }
                }
                self.finish_fx_write(writer, out).await
            }
            Cmd::FxBypass { slot, bypass } => {
                policy.allow_recall()?;
                let (driver, drv) = self.fx_slot_driver(slot)?;
                if drv.fx_flavor() != FxFlavor::Design {
                    anyhow::bail!(
                        "{driver}: fx bypass not supported (no verified mapping; UNVERIFIED-ON-RIG)"
                    );
                }
                let from = self
                    .fx_cache
                    .read()
                    .unwrap()
                    .iter()
                    .find(|r| r.slot == slot)
                    .map(|r| r.bypass)
                    .unwrap_or(!bypass);
                drv.fx_set_bypass(slot, bypass)?;
                self.offline_note(slot as u16, "fx/bypass", json!(from), json!(bypass))
                    .await;
                self.refresh_fx_cache().await;
                self.finish_fx_write(writer, out).await
            }
            Cmd::FxOn { slot, on } => {
                policy.allow_recall()?;
                let (driver, drv) = self.fx_slot_driver(slot)?;
                if drv.fx_flavor() != FxFlavor::Design {
                    anyhow::bail!(
                        "{driver}: fx on/off not supported (no verified mapping; UNVERIFIED-ON-RIG)"
                    );
                }
                let from = self
                    .fx_cache
                    .read()
                    .unwrap()
                    .iter()
                    .find(|r| r.slot == slot)
                    .map(|r| r.on)
                    .unwrap_or(!on);
                drv.fx_set_on(slot, on)?;
                self.offline_note(slot as u16, "fx/on", json!(from), json!(on))
                    .await;
                self.refresh_fx_cache().await;
                self.finish_fx_write(writer, out).await
            }
            Cmd::PatchSet {
                strip,
                group,
                index,
                key,
                target,
            } => {
                let strip = self.resolve_strip(strip, key.as_deref())?;
                policy.allow_strip(StripId(strip))?;
                policy.allow_patch()?;
                if let Some(locked) = self.foreign_lock(strip, writer) {
                    return Ok(Some(locked));
                }
                let policy_revision = self
                    .guard_routing_write(strip, &target, Some((&group, index)), writer)
                    .await?;
                let drv = self.active_drv();
                let from = drv
                    .routing_source(StripId(strip), &target)
                    .await
                    .map(Value::String)
                    .unwrap_or(Value::Null);
                self.validate_routing_context(&routing_context, &from, writer, policy_revision)?;
                let patch = if drv.input_patch_requires_guard() {
                    self.patch_input_guarded(
                        strip,
                        &target,
                        Some((&group, index)),
                        &routing_context,
                        writer,
                        policy_revision,
                    )
                    .await?
                } else {
                    drv.patch_target_set(StripId(strip), &target, &group, index)
                        .await?
                };
                self.project_routing_patch(strip, writer, &patch, out).await;
                self.finish_patch_write(strip, &target, from, json!(patch.label), writer, out)
                    .await
            }
            Cmd::PatchClear { strip, key, target } => {
                let strip = self.resolve_strip(strip, key.as_deref())?;
                policy.allow_strip(StripId(strip))?;
                policy.allow_patch()?;
                if let Some(locked) = self.foreign_lock(strip, writer) {
                    return Ok(Some(locked));
                }
                let policy_revision = self
                    .guard_routing_write(strip, &target, None, writer)
                    .await?;
                let drv = self.active_drv();
                let from = drv
                    .routing_source(StripId(strip), &target)
                    .await
                    .map(Value::String)
                    .unwrap_or(Value::Null);
                self.validate_routing_context(&routing_context, &from, writer, policy_revision)?;
                let patch = if drv.input_patch_requires_guard() {
                    self.patch_input_guarded(
                        strip,
                        &target,
                        None,
                        &routing_context,
                        writer,
                        policy_revision,
                    )
                    .await?
                } else {
                    drv.patch_target_clear(StripId(strip), &target).await?
                };
                self.project_routing_patch(strip, writer, &patch, out).await;
                self.finish_patch_write(strip, &target, from, json!("-"), writer, out)
                    .await
            }
            // R2 desk file transfer (drivers with a file plane natively,
            // honestly unsupported elsewhere).
            Cmd::FileDownload { filename } => {
                let filename = check_filename(&filename)?;
                let bytes = self.active_drv().download_file(&filename).await?;
                self.note_write(writer);
                out.push(Event::File {
                    filename,
                    size: bytes.len(),
                    file_type: 0,
                    data: Some(STANDARD.encode(&bytes)),
                });
                Ok(None)
            }
            Cmd::FileUpload {
                filename,
                data,
                file_type,
            } => {
                policy.allow_upload()?;
                let filename = check_filename(&filename)?;
                let bytes = STANDARD
                    .decode(data.trim())
                    .map_err(|e| anyhow::anyhow!("invalid base64 data: {e}"))?;
                if bytes.len() > FILE_MAX_BYTES {
                    anyhow::bail!(
                        "file {filename:?} too large ({} > {FILE_MAX_BYTES} bytes)",
                        bytes.len()
                    );
                }
                self.active_drv()
                    .upload_file(&filename, &bytes, file_type)
                    .await?;
                self.note_write(writer);
                out.push(Event::File {
                    filename,
                    size: bytes.len(),
                    file_type,
                    data: None,
                });
                Ok(None)
            }

            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
