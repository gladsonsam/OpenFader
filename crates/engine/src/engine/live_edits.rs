//! Bind unreviewed surface edits to the desk the controller actually saw.

use super::*;

#[derive(Default)]
pub(super) struct LiveEdits {
    // Edits never queue for a new desk. Replacing the driver waits only for
    // already-running polls of those futures to exit, with no I/O under write.
    lane: tokio::sync::RwLock<()>,
    stop: Notify,
    pub(super) local_disconnect: AtomicU64,
    clients: std::sync::Mutex<HashMap<String, Binding>>,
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
    pub(super) async fn dispatch_live_edit(&self, writer: &str, cmd: Cmd, epoch: Option<u64>) {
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
                self.dispatch_cmd(writer, cmd, false).await;
            }
        };
        tokio::select! {
            biased;
            _ = &mut stop => deny("Mixer connection interrupted. Check the last change."),
            _ = client_stop => deny("Access interrupted. Check the last change."),
            () = work => {}
        }
    }
}
