//! Client command arms.

use super::*;

impl Engine {
    pub(super) async fn apply_client(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Option<Event>> {
        match cmd {
            Cmd::SpectrumTarget {
                ch,
                request_id,
                epoch,
                spectrum_epoch,
                position,
                resume,
                solo_priority,
            } => {
                use openfader_core::rta::SpectrumAction;
                let driver = self.active_driver();
                let generation = self.connection_gen.load(Ordering::Acquire);
                let revision = self.client_policy_revision(writer);
                let recovery = self.control_recoveries.load(Ordering::Acquire);
                let current = || {
                    revision.is_some()
                        && self.client_policy_revision(writer) == revision
                        && self.active_driver() == driver
                        && self.connection_gen.load(Ordering::Acquire) == generation
                        && (ch.is_none() || (!self.reads_suspended.load(Ordering::Acquire)
                            && self.link.read().unwrap().state != "reconnecting"
                            && self.control_recoveries.load(Ordering::Acquire) == recovery))
                };
                let result = async {
                    anyhow::ensure!(
                        current()
                            && (epoch == Some(generation)
                                || (request_id.is_none() && epoch.is_none())),
                        "RTA session changed"
                    );
                    let drv = self.drv(&driver);
                    if let Some(ch) = ch {
                        anyhow::ensure!(
                            usize::from(ch) < drv.strip_count(),
                            "RTA strip out of range"
                        );
                        self.policy_of(writer).allow_channel()?;
                    }
                    let explicit = request_id.is_some() && ch.is_some() && epoch.is_some();
                    let action = match (solo_priority, resume, spectrum_epoch, position) {
                        (solo_priority, false, Some(epoch), None) if explicit => {
                            self.policy_of(writer).allow_master()?;
                            SpectrumAction::Retarget { epoch, solo_priority }
                        }
                        (true, resume, None, None) if explicit => {
                            self.policy_of(writer).allow_master()?;
                            SpectrumAction::SoloPriority { resume }
                        }
                        (false, false, None, None) => SpectrumAction::Follow,
                        (false, true, None, None) if explicit => {
                            self.policy_of(writer).allow_master()?;
                            SpectrumAction::Resume
                        }
                        (false, false, Some(expected), Some(label)) if explicit => {
                            self.policy_of(writer).allow_master()?;
                            SpectrumAction::Position(expected, label)
                        }
                        _ => anyhow::bail!("Invalid RTA request"),
                    };
                    let grants = Arc::downgrade(&self.policy_revisions);
                    let id = writer.to_owned();
                    let connection = self.connection_gen.clone();
                    let suspended = self.reads_suspended.clone();
                    let link = self.link.clone();
                    let recoveries = self.control_recoveries.clone();
                    // A driver may follow a solo change long after this command
                    // returned. Keep checking session health and ownership.
                    let authorize = Box::new(move || {
                        ch.is_none() || (connection.load(Ordering::Acquire) == generation
                            && !suspended.load(Ordering::Acquire)
                            && link.read().unwrap().state != "reconnecting"
                            && recoveries.load(Ordering::Acquire) == recovery
                            && grants.upgrade().is_some_and(|table| {
                                table.read().unwrap().get(&id).copied() == revision
                            }))
                    });
                    let selection = drv
                        .select_spectrum(writer, ch.map(StripId), action, authorize)
                        .await?;
                    anyhow::ensure!(current(), "RTA session changed");
                    Ok(selection.filter(|_| self.policy_of(writer).allow_master().is_ok()))
                }
                .await;
                let Some(request_id) = request_id else {
                    result?;
                    return Ok(None);
                };
                let (selection, message) = match result {
                    Ok(selection) => (selection, None),
                    Err(error) => (None, Some(error.to_string())),
                };
                Ok(Some(Event::SpectrumTargetResult {
                    request_id,
                    epoch: generation,
                    ch,
                    selection,
                    message,
                }))
            }
            Cmd::ReadFirst { mut fields } => {
                if self.reads_behind(writer) {
                    return Ok(None);
                }
                fields.retain(|field| field.len() <= 64);
                fields.truncate(16);
                *self.read_first.write().unwrap() = fields;
                Ok(None)
            }
            Cmd::Shown { mut chs } => {
                chs.truncate(poll_lanes::MOST_SHOWN);
                let clients = self.clients.read().unwrap();
                let mut shown = self.shown.write().unwrap();
                shown.retain(|client, _| clients.contains_key(client));
                if clients.contains_key(writer) {
                    shown.insert(writer.to_owned(), chs);
                }
                Ok(None)
            }
            Cmd::SelectStrip { key } => {
                // One who cannot change the mixer does not move the view of
                // those who can.
                self.policy_of(writer).allow_shared_change()?;
                self.resolve_focus_list(&[key.as_str().into()])?;
                self.broadcast_except(Event::StripSelected { key }, writer);
                Ok(None)
            }
            Cmd::Focus { ch, chs, fx } => {
                // Poll-priority hint: either `{"cmd":"focus","ch":N}` or
                // `{"cmd":"focus","chs":[...]}`. Entries may be indices or
                // stable strip keys (`ch/01`, …, `main`; `mix/..` accepted).
                // Valid channels move to the front of the poll queue
                // (re-read at the normal budget, then round-robin resumes);
                // unknown/out-of-range channels are ignored with an `error`
                // event, never a disconnect.
                let mut want: Vec<u16> = Vec::new();
                match (ch, chs) {
                    (_, Some(mut list)) => {
                        list.truncate(poll_lanes::MOST_SHOWN);
                        for ch in self.resolve_focus_list(&list)? {
                            if !want.contains(&ch) {
                                want.push(ch);
                            }
                        }
                    }
                    (Some(n), None) => want.push(n),
                    (None, None) => {
                        anyhow::bail!("focus needs \"ch\" (integer) or \"chs\" (array of integers)")
                    }
                }
                let nch = self.driver_strips(&self.active_driver());
                let valid: Vec<u16> = want
                    .iter()
                    .copied()
                    .filter(|c| (*c as usize) < nch)
                    .collect();
                let ignored: Vec<u16> = want
                    .iter()
                    .copied()
                    .filter(|c| (*c as usize) >= nch)
                    .collect();
                if valid.is_empty() {
                    anyhow::bail!("focus channel(s) out of range 0..{nch}");
                }
                let behind = self.reads_behind(writer);
                if let Some(slot) = fx.filter(|_| !behind) {
                    self.open_fx.store(slot, Ordering::Release);
                }
                // An effect opened. The channel behind it is the same, so its
                // settings are not read again.
                if behind {
                    if fx.is_none() {
                        self.focus_behind(writer, &valid);
                    }
                } else if fx.is_none() || self.visible.read().unwrap().first() != valid.first() {
                    self.request_focus(writer, &valid);
                }
                if ignored.is_empty() {
                    Ok(None)
                } else {
                    anyhow::bail!("focus ignored out-of-range channel(s): {ignored:?}")
                }
            }
            Cmd::Lock { ch, key } => {
                let _sync = self.sync_state.lock().unwrap();
                anyhow::ensure!(
                    !self.reads_suspended.load(Ordering::Acquire),
                    "Wait for the mixer before locking strips"
                );
                let ch = self.resolve_strip(ch, key.as_deref())?;
                {
                    // Keep authorization and insertion indivisible with
                    // replacement and detach, including a lock refresh.
                    let clients = self.clients.read().unwrap();
                    let client = clients
                        .get(writer)
                        .ok_or_else(|| anyhow::anyhow!("Client detached"))?;
                    client
                        .policy
                        .allow_direct_edit(StripId(ch), || self.active_drv().topology())?;
                    let mut locks = self.locks.write().unwrap();
                    let now = Instant::now();
                    let holder = locks
                        .get(&ch)
                        .filter(|lock| lock.expires_at > now)
                        .map(|lock| lock.holder.as_str());
                    if let Some(holder) = holder.filter(|holder| *holder != writer) {
                        // Full access takes over from a limited client.
                        if !client.takes_locks()
                            || clients.get(holder).is_some_and(|other| other.takes_locks())
                        {
                            return Ok(Some(Self::locked_error(ch, holder)));
                        }
                    }
                    if holder != Some(writer) {
                        self.feedback_eq.lock().unwrap().ownership_changed(ch);
                        self.layer_actions.lock().unwrap().ownership_changed(ch);
                        let mut acquisitions = self.lock_acquisitions.write().unwrap();
                        let revision = acquisitions.entry(ch).or_default();
                        *revision = revision.wrapping_add(1);
                    }
                    locks.insert(
                        ch,
                        StripLock {
                            holder: writer.to_string(),
                            expires_at: now + self.lock_ttl,
                        },
                    );
                }
                self.note_writer_activity(writer);
                out.push(self.locks_message());
                Ok(None)
            }
            Cmd::Unlock { ch, key } => {
                let _sync = self.sync_state.lock().unwrap();
                let ch = self.resolve_strip(ch, key.as_deref())?;
                {
                    let mut locks = self.locks.write().unwrap();
                    let Some(lock) = locks
                        .get(&ch)
                        .filter(|lock| lock.expires_at > Instant::now())
                    else {
                        return Ok(None);
                    };
                    if lock.holder != writer {
                        return Ok(Some(Self::locked_error(ch, &lock.holder)));
                    }
                    locks.remove(&ch);
                    self.feedback_eq.lock().unwrap().ownership_changed(ch);
                    self.layer_actions.lock().unwrap().ownership_changed(ch);
                }
                self.note_writer_activity(writer);
                out.push(self.locks_message());
                Ok(None)
            }
            // MR1 realtime negotiation: store the per-client binary-meter
            // preference and unicast the current value back (never
            // broadcast). Missing `binary_meters` just re-acks.
            // R2: `taps` works the same way for meter taps.
            Cmd::Hello {
                binary_meters,
                taps,
                meter_batches,
                strip_params,
                output_levels,
                destination_changes,
                binary_outputs,
                joined_params,
                quiet,
                spectrum,
                meters,
            } => {
                if let Some(v) = binary_meters {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.binary_meters = v;
                    }
                }
                if let Some(v) = taps {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.taps = v;
                    }
                }
                if let Some(v) = meter_batches {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.meter_batches = v;
                    }
                }
                if let Some(v) = strip_params {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.strip_params = v;
                    }
                }
                if let Some(v) = output_levels {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.output_levels = v;
                    }
                }
                if let Some(v) = joined_params {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.joined_params = v;
                    }
                }
                if let Some(v) = quiet {
                    let rested = self.all_quiet();
                    let before = self
                        .clients
                        .write()
                        .unwrap()
                        .get_mut(writer)
                        .map(|entry| std::mem::replace(&mut entry.quiet, v));
                    // It missed what is only sent when it changes.
                    if !v && before == Some(true) {
                        self.meters_wanted.fetch_add(1, Ordering::Relaxed);
                        // A mixer that reports nothing was hardly read while
                        // nobody looked, so its levels can be old as well.
                        if !self.notice_sleep()
                            && rested
                            && !self.active_drv().reports_changes()
                        {
                            self.read_levels_again();
                        }
                        self.looked_at.notify_waiters();
                    }
                }
                if let Some(v) = spectrum {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.spectrum = v;
                    }
                }
                if let Some(v) = meters {
                    let before = self
                        .clients
                        .write()
                        .unwrap()
                        .get_mut(writer)
                        .map(|entry| std::mem::replace(&mut entry.meters, v));
                    // It missed what is only sent when it changes.
                    if v && before == Some(false) {
                        self.meters_wanted.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(v) = binary_outputs {
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.binary_outputs = v;
                    }
                }
                if let Some(v) = destination_changes {
                    let before = self
                        .clients
                        .write()
                        .unwrap()
                        .get_mut(writer)
                        .map(|entry| std::mem::replace(&mut entry.destination_changes, v));
                    // Asked again: a change did not fit what the client has.
                    if v && before == Some(true) {
                        self.repeat_destination_controls(writer);
                    }
                }
                // Slim-caps completion (see `caps_slim_message`): attach
                // queues only the essentials lane so first paint never waits
                // for the ~30 KB catalogue. Every transport sends hello
                // right after subscribing, so the first hello unicasts the
                // full catalogue ahead of any detail UI; later hellos are
                // pure re-acks. Same frame shape as a param-drop caps
                // rebroadcast (idempotent replace for every consumer).
                if self
                    .clients
                    .read()
                    .unwrap()
                    .get(writer)
                    .is_some_and(|e| !e.caps_full)
                {
                    self.unicast(writer, self.caps_message());
                    if let Some(entry) = self.clients.write().unwrap().get_mut(writer) {
                        entry.caps_full = true;
                    }
                }
                self.publish_client_policy(writer);
                Ok(Some(Event::Hello {
                    binary_meters: self.client_binary_meters(writer),
                    taps: self.client_taps(writer),
                    meter_batches: self
                        .clients
                        .read()
                        .unwrap()
                        .get(writer)
                        .is_some_and(|e| e.meter_batches),
                    strip_params: self
                        .clients
                        .read()
                        .unwrap()
                        .get(writer)
                        .is_some_and(|e| e.strip_params),
                    output_levels: self
                        .clients
                        .read()
                        .unwrap()
                        .get(writer)
                        .is_some_and(|e| e.output_levels),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                }))
            }

            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
