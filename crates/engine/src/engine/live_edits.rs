//! Bind unreviewed surface edits to the desk the controller actually saw.

use super::*;
use openfader_transport::edit::{EditWindow, EDIT_LIMIT};

#[derive(Default)]
pub(super) struct LiveEdits {
    // Edits never queue for a new desk. Replacing the driver waits only for
    // already-running polls of those futures to exit, with no I/O under write.
    lane: tokio::sync::RwLock<()>,
    stop: Notify,
    pub(super) local_disconnect: AtomicU64,
    clients: std::sync::Mutex<HashMap<String, Binding>>,
    controls: std::sync::Mutex<HashMap<(String, String), Arc<Control>>>,
}

/// The moves of one control by one client.
#[derive(Default)]
struct Control {
    newest: AtomicU64,
    // Held until the write of a move leaves.
    lane: tokio::sync::Mutex<()>,
}

struct Binding {
    // Older clients may control the original attachment. Pure simulation
    // sessions keep compatibility with existing local offline editing.
    legacy: bool,
    stop: Arc<Notify>,
}

impl LiveEdits {
    pub(super) fn attach(&self, id: &str, legacy: bool) {
        self.clients.lock().unwrap().insert(
            id.into(),
            Binding {
                legacy,
                stop: Arc::default(),
            },
        );
    }

    pub(super) fn expire_legacy(&self) {
        for client in self.clients.lock().unwrap().values_mut() {
            client.legacy = false;
        }
    }

    pub(super) fn interrupt_client(&self, id: &str, departing: bool) {
        let mut clients = self.clients.lock().unwrap();
        if let Some(client) = clients.get(id) {
            client.stop.notify_waiters();
        }
        if departing {
            clients.remove(id);
        }
    }

    pub(super) fn interrupt(&self) {
        self.stop.notify_waiters();
    }

    pub(super) async fn handoff(&self) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        // Enqueue the writer before waking readers. Tokio queues fairly,
        // so new try_read calls cannot slip in after the interrupt.
        let mut writer = std::pin::pin!(self.lane.write());
        if let std::task::Poll::Ready(guard) = futures::poll!(writer.as_mut()) {
            return guard;
        }
        self.interrupt();
        writer.await
    }
}

impl Engine {
    pub(super) async fn dispatch_live_edit(
        &self,
        writer: &str,
        cmd: Cmd,
        epoch: Option<u64>,
        made: Instant,
    ) {
        let deny = |message: &str| {
            self.unicast(
                writer,
                Event::Error {
                    message: message.into(),
                    locked_by: None,
                    ch: None,
                },
            );
        };
        // Register before acquiring the lane, including before a provider
        // waits on its session lock. A switch drops the whole edit future
        // and its guards before it can replace the socket or driver.
        let stop = self.live_edits.stop.notified();
        tokio::pin!(stop);
        stop.as_mut().enable();
        // A local draft comparison and its publication must see a single
        // editor state. Never queue it behind another edit or a handoff.
        let draft = matches!(cmd, Cmd::OfflinePush { .. } | Cmd::OfflineDiscard);
        if matches!(cmd, Cmd::OfflineDiscard) && epoch.is_none() {
            return deny("Offline review needs the current connection epoch.");
        }
        let preview = epoch.is_none() && matches!(cmd, Cmd::OfflinePush { confirm: true });
        let lane = if draft {
            self.live_edits
                .lane
                .try_write()
                .map(futures::future::Either::Left)
        } else {
            self.live_edits
                .lane
                .try_read()
                .map(futures::future::Either::Right)
        };
        let Ok(_active) = lane else {
            return deny(if draft {
                "Another edit is in progress. Review again."
            } else {
                "Mixer connection changing. Reopen the control."
            });
        };
        let recovering = self.link.read().unwrap().state == "reconnecting";
        // Explicit Disconnect leaves the local simulator editable. Keep
        // hardware and every in-progress handoff behind the suspension gate.
        let local = self.live_edits.local_disconnect.load(Ordering::Acquire)
            == self.connection_generation()
            && !self.active_drv().is_hardware();
        if recovering || (self.reads_suspended.load(Ordering::Acquire) && !local) {
            if recovering && cmd.expires() {
                return self.report_unsent(writer, &cmd, false);
            }
            return deny("Mixer not connected. Reopen the control.");
        }
        let (legacy, client_stop) = {
            let clients = self.live_edits.clients.lock().unwrap();
            let Some(client) = clients.get(writer) else {
                return;
            };
            (client.legacy, client.stop.clone().notified_owned())
        };
        if !epoch.map_or(legacy, |expected| self.connection_generation() == expected) {
            return deny("Mixer connection changed. Reopen the control.");
        }
        if !self.master_edit_ready(&cmd) {
            return deny("Waiting for a fresh master reading.");
        }
        let edit = cmd.expires().then(|| cmd.clone());
        let work = async {
            if preview {
                // Legacy sockets can inspect the exact local receipt. Without
                // an epoch they cannot consume a draft or broadcast a write.
                match self.offline_receipts(writer, false).await {
                    Ok(events) => {
                        for event in events {
                            self.unicast(writer, event);
                        }
                    }
                    Err(error) => deny(&error.to_string()),
                }
            } else {
                self.dispatch_expiring(writer, cmd, made).await;
            }
        };
        tokio::select! {
            biased;
            _ = &mut stop => match edit {
                Some(edit) if self.link.read().unwrap().state == "reconnecting" => {
                    self.report_unsent(writer, &edit, true);
                }
                _ => deny("Mixer connection interrupted. Check the last change."),
            },
            _ = client_stop => deny("Access interrupted. Check the last change."),
            () = work => {}
        }
    }

    /// Run an edit so that it cannot reach the mixer long after `made`. Of
    /// the moves of one control that wait, only the newest is sent.
    pub(super) async fn dispatch_expiring(&self, writer: &str, cmd: Cmd, made: Instant) {
        if !cmd.expires() {
            return self.dispatch_cmd(writer, cmd, false).await;
        }
        let Some(key) = cmd.control_key() else {
            let window = EditWindow::new(made);
            let (applied, out) = window.run(self.apply_edit(writer, cmd.clone())).await;
            let failed = !matches!(applied.result, Ok(None));
            if window.not_sent() && applied.result.is_err() {
                return self.report_unsent(writer, &cmd, false);
            }
            if window.maybe_lost() && (applied.result.is_err() || !failed) {
                return self.report_unsent(writer, &cmd, true);
            }
            if failed && (window.not_sent() || window.maybe_lost()) {
                // The reply that names this request goes out as well.
                self.report_unsent(writer, &cmd, window.wrote());
            }
            return self.finish_cmd(writer, applied, out, false);
        };
        let key = (writer.to_string(), key);
        let control = self
            .live_edits
            .controls
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_default()
            .clone();
        let turn = control.newest.fetch_add(1, Ordering::AcqRel) + 1;
        let newest = || control.newest.load(Ordering::Acquire) == turn;
        let mut lane = Some(control.lane.lock().await);
        while newest() {
            let moves = control.clone();
            let window = EditWindow::new(made)
                .replaced_when(move || moves.newest.load(Ordering::Acquire) != turn);
            let work = window.run(self.apply_edit(writer, cmd.clone()));
            tokio::pin!(work);
            let (applied, out) = tokio::select! {
                biased;
                done = &mut work => done,
                () = window.left() => {
                    // Later moves need not wait for this one to be read back.
                    lane = None;
                    work.await
                }
            };
            let lost = window.maybe_lost();
            if !lost && !(window.not_sent() && applied.result.is_err()) {
                self.finish_cmd(writer, applied, out, false);
                break;
            }
            if !newest() {
                break;
            }
            if made.elapsed() >= EDIT_LIMIT || window.too_late() {
                self.report_unsent(writer, &cmd, lost);
                break;
            }
            // The gap was short: the newest value still goes out.
            if lane.is_none() {
                lane = Some(control.lane.lock().await);
            }
        }
        drop(lane);
        // `work` and its window are gone, so only live moves hold the control.
        let mut controls = self.live_edits.controls.lock().unwrap();
        // The map and this move hold the last two references.
        if Arc::strong_count(&control) == 2 {
            controls.remove(&key);
        }
    }

    /// A newer move of a control waits outside the engine. See
    /// [`Cmd::control_key`].
    pub fn note_newer_move(&self, writer: &str, control: String) {
        let controls = self.live_edits.controls.lock().unwrap();
        if let Some(control) = controls.get(&(writer.to_string(), control)) {
            control.newest.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Tell the client that its edit was dropped, and what the mixer had.
    fn report_unsent(&self, writer: &str, cmd: &Cmd, uncertain: bool) {
        let (name, ch, field) = cmd.edited();
        self.unicast(
            writer,
            Event::EditNotSent {
                cmd: name,
                ch,
                field: field.clone(),
                uncertain,
            },
        );
        if let Some(control) = self.group_write_field(cmd).or(ch.zip(field)) {
            let (ch, field) = control.clone();
            self.unsent.lock().unwrap().insert(control);
            let known = self
                .param_cache
                .read()
                .unwrap()
                .get(&ch)
                .and_then(|values| values.get(&field))
                .cloned();
            if let Some(value) = known.filter(|_| !field.starts_with('_')) {
                self.unicast(
                    writer,
                    Event::Param {
                        ch,
                        key: self.active_strip_key(ch),
                        field,
                        value,
                        by: None,
                        authority: None,
                    },
                );
            }
        }
    }

    /// The mixer answers again: read the controls whose edit was dropped.
    pub(super) fn read_unsent(&self) {
        let unsent = std::mem::take(&mut *self.unsent.lock().unwrap());
        for (ch, field) in unsent {
            self.settle_read(ch, &field);
        }
    }
}
