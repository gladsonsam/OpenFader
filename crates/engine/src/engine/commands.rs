//! Command entry, connection serialization, write guard, and publication barrier.

use super::*;

mod client;
mod console_controls;
pub(crate) use console_controls::ConsoleRequests;
mod connection;
mod destination;
mod input;
mod input_processor;
mod library;
mod native_library;
mod solo;
pub(crate) use native_library::NativeRequests;
mod offline;
mod output_routing;
mod processing;

fn is_routing_mutation(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::RoutePatch { .. }
        | Cmd::PatchSet { .. }
        | Cmd::PatchClear { .. }
        | Cmd::RecallScene { .. }
        | Cmd::SceneRecall { .. } => true,
        Cmd::ConsoleControlSet { .. } => true,
        Cmd::Param { field, .. } | Cmd::ParamGuarded { field, .. } => {
            matches!(
                field.as_str(),
                "source"
                    | "source_a"
                    | "source_b"
                    | "source_select"
                    | "inputsource"
                    | "usbreturn"
                    | "bank"
            )
        }
        Cmd::InputProcessor {
            processor,
            field,
            value,
            ..
        } => {
            value.is_some()
                && (matches!(
                    processor.as_str(),
                    "source"
                        | "source_a"
                        | "source_b"
                        | "source_select"
                        | "inputsource"
                        | "usbreturn"
                        | "bank"
                ) || field.as_deref().is_some_and(|f| {
                    matches!(
                        f,
                        "source"
                            | "source_a"
                            | "source_b"
                            | "source_select"
                            | "inputsource"
                            | "usbreturn"
                            | "bank"
                    )
                }))
        }
        _ => false,
    }
}

impl Engine {
    /// Adapter entry: apply one raw JSON command line from `writer` without
    /// a [`ClientHandle`] (the serve inbound task owns none, the outbound
    /// task owns the handle for `events`). Same semantics as
    /// [`ClientHandle::send_json`]: parse failures and domain errors arrive
    /// as unicast `error` events, never closing the connection.
    pub async fn handle_json(&self, writer: &str, text: &str) {
        if !self.has_client(writer) {
            return;
        }
        match crate::protocol::parse_cmd(text) {
            Ok(cmd) => self.apply_cmd(writer, cmd).await,
            Err(message) => {
                if !self.has_client(writer) {
                    return;
                }
                self.unicast(
                    writer,
                    Event::Error {
                        message,
                        locked_by: None,
                        ch: None,
                    },
                );
            }
        }
    }

    /// Shared command dispatch for [`ClientHandle::send`] and
    /// [`handle_json`](Engine::handle_json): run [`apply`](Engine::apply),
    /// unicast the direct reply (or error), then broadcast.
    pub(super) async fn apply_cmd(&self, writer: &str, cmd: Cmd) {
        self.apply_cmd_in_session(writer, cmd, None).await;
    }

    /// Local automation entry. Check the snapshot epoch after acquiring the
    /// command/session boundary, so a queued request cannot target a new desk.
    pub async fn handle_json_in_session(&self, writer: &str, text: &str, epoch: u64) {
        match crate::protocol::parse_cmd(text) {
            Ok(cmd) => self.apply_cmd_in_session(writer, cmd, Some(epoch)).await,
            Err(message) => self.unicast(
                writer,
                Event::Error {
                    message,
                    locked_by: None,
                    ch: None,
                },
            ),
        }
    }

    fn check_command_epoch(&self, writer: &str, epoch: Option<u64>) -> bool {
        if epoch.is_some_and(|epoch| epoch != self.connection_gen.load(Ordering::Acquire)) {
            self.unicast(
                writer,
                Event::Error {
                    message: "Mixer session changed before command dispatch".into(),
                    locked_by: None,
                    ch: None,
                },
            );
            return false;
        }
        true
    }

    async fn apply_cmd_in_session(&self, writer: &str, cmd: Cmd, epoch: Option<u64>) {
        if !self.has_client(writer) {
            return;
        }
        let connecting = matches!(
            cmd,
            Cmd::Connect { .. }
                | Cmd::ConnectDevice { .. }
                | Cmd::Probe { .. }
                | Cmd::Disconnect
                | Cmd::Offline { .. }
        );
        if connecting {
            let suspension = AtomicU8::new(0);
            let completed = self
                .connection_lifecycle
                .run(
                    async {
                        let _session = self.command_session.write().await;
                        if !self.check_command_epoch(writer, epoch) {
                            return;
                        }
                        // Capture only after acquiring the intent lane: a queued
                        // selection must not inherit the older attempt's suspension.
                        suspension.store(
                            1 + u8::from(self.reads_suspended.load(Ordering::Acquire)),
                            Ordering::Release,
                        );
                        self.dispatch_cmd(writer, cmd, true).await;
                    },
                    || {
                        let before = suspension.load(Ordering::Acquire);
                        if before == 0 {
                            return;
                        } // Cancelled before work was polled.
                          // Restore a cancelled pre-readiness attempt's retained read
                          // lane before a newer probe can fail without changing epoch.
                        self.hydrating.store(0, Ordering::Release);
                        if self.reads_suspended.load(Ordering::Acquire) {
                            self.reads_suspended.store(before == 2, Ordering::Release);
                        }
                        self.repair_dirty.store(true, Ordering::Release);
                    },
                )
                .await;
            if completed.is_none() {
                self.unicast(writer, Event::Error { message: "Connection command superseded by a newer intent; inspect current connection".into(), locked_by: None, ch: None });
            }
        } else {
            // Cancellation must be able to retire native work even while a
            // connection intent is waiting for that work's read guard.
            let _session = if matches!(cmd, Cmd::NativeLibraryCancel { .. }) {
                None
            } else {
                Some(self.command_session.read().await)
            };
            if !self.check_command_epoch(writer, epoch) {
                return;
            }
            self.dispatch_cmd(writer, cmd, false).await;
        }
    }

    /// Connection work holds its intent lane through final publication, so
    /// an old handshake cannot publish frames after a newer command's epoch.
    pub(super) async fn dispatch_cmd(&self, writer: &str, cmd: Cmd, connecting: bool) {
        // Connection commands may have waited in the intent lane after detach.
        if !self.has_client(writer) {
            return;
        }
        let started = Instant::now();
        let generation = self.connection_gen.load(Ordering::Acquire);
        let mut out = Vec::new();
        let group_write = self.group_write_field(&cmd);
        let result = self.apply(cmd, writer, &mut out).await;
        if matches!(result, Ok(None)) && generation == self.connection_gen.load(Ordering::Acquire) {
            if let Some((index, field)) = group_write {
                self.retire_group_observation(index, &field, started);
            }
        }
        match result {
            Ok(Some(reply)) => self.unicast(writer, reply),
            Ok(None) => {}
            Err(e) => self.unicast(
                writer,
                Event::Error {
                    message: e.to_string(),
                    locked_by: None,
                    ch: None,
                },
            ),
        }
        let sync = self.sync_state.lock().unwrap();
        if !connecting && generation != self.connection_gen.load(Ordering::Acquire) {
            return;
        }
        for event in out {
            self.broadcast(self.reconcile_event(event, &sync, started));
        }
    }

    /// Apply one client command from `writer` (its client id).
    ///
    /// Returns a direct reply for `list_shows` (unicast `shows`), for
    /// `connect` (unicast `you`), for denials (unicast `error` with
    /// `locked_by`), and for `recall_scene` when it overrode foreign locks
    /// (unicast `recalled`); every other command broadcasts and returns
    /// `None`. Command-triggered broadcasts are collected in `out` (the
    /// caller flushes them after the reply); background tasks (poller,
    /// sweeper, meter ticker) broadcast directly. Mutation broadcasts
    /// carry `"by": writer`.
    pub(super) async fn apply(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Option<Event>> {
        // This outer boundary owns the guard; scene and routing helpers never lock it.
        let _routing_guard = if is_routing_mutation(&cmd) {
            Some(self.routing_mutation_guard().await)
        } else {
            None
        };
        // Discovery and recent-host checks use independent, read-only sockets.
        // They can run for seconds and must not hold up a newly connected
        // mixer's initial control reads. Mutating commands still preempt polls.
        let _write_guard = (!matches!(
            &cmd,
            Cmd::Scan
                | Cmd::DiscoverDevices { .. }
                | Cmd::RefreshDevices { .. }
                | Cmd::Diagnostics { .. }
                | Cmd::ConsoleControls { .. }
        ))
        .then(|| WriteGuard::new(&self.writes_in_flight));
        // Opportunistic expiry: release stale holds before any check so a
        // just-expired strip reads as unlocked, and broadcast when the
        // sweep actually removed something.
        if self.prune_expired_locks() {
            out.push(self.locks_message_inner());
        }
        if self.apply_output_route(&cmd, writer, out).await? {
            return Ok(None);
        }
        let routing_context = match &cmd {
            Cmd::RoutePatch {
                driver,
                epoch,
                expected,
                guard,
                ..
            } => Some((driver.clone(), *epoch, expected.clone(), guard.clone())),
            _ => None,
        };
        let policy = self.policy_of(writer);
        let (cmd, expected) = match cmd {
            Cmd::ParamGuarded {
                ch,
                field,
                value,
                key,
                expect,
                output_relationship,
            } => {
                anyhow::ensure!(
                    !expect.is_empty() && expect.len() <= 8,
                    "parameter context needs 1..8 fields"
                );
                let expected = expect
                    .into_iter()
                    .map(|(k, v)| Ok((k, json_to_param_value(&v)?)))
                    .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
                (
                    Cmd::Param {
                        ch,
                        field,
                        value,
                        key,
                        output_relationship,
                    },
                    Some(expected),
                )
            }
            Cmd::RoutePatch {
                driver,
                epoch,
                destination,
                source,
                ..
            } => (
                self.routing_command(&driver, epoch, &destination, source)?,
                None,
            ),
            other => (other, None),
        };
        match cmd {
            Cmd::Diagnostics { offset } => {
                anyhow::ensure!(
                    policy.role == Role::Admin,
                    "Diagnostics require administrator access"
                );
                let epoch = self.connection_gen.load(Ordering::Acquire);
                let driver = self.active_driver();
                let data = self.drv(&driver).diagnostics(offset, 64).await?;
                anyhow::ensure!(
                    epoch == self.connection_gen.load(Ordering::Acquire)
                        && driver == self.active_driver(),
                    "Diagnostic connection changed"
                );
                Ok(Some(Event::Diagnostics {
                    epoch,
                    driver,
                    data,
                }))
            }
            cmd @ (Cmd::LanRead { .. } | Cmd::LanWrite { .. }) => {
                Ok(Some(self.apply_lan(cmd, writer).await))
            }
            cmd @ Cmd::NativeLibrary { .. } => {
                Ok(Some(self.apply_native_library(cmd, writer).await))
            }
            cmd @ (Cmd::ConsoleControls { .. } | Cmd::ConsoleControlSet { .. }) => {
                Ok(Some(self.apply_console_controls(cmd, writer).await))
            }
            Cmd::NativeLibraryCancel { request_id } => {
                self.cancel_native_library(writer, request_id);
                Ok(None)
            }
            Cmd::RoutePatch { .. } => anyhow::bail!("routing command was not normalized"),
            cmd @ (Cmd::Connect { .. }
            | Cmd::RefreshDevices { .. }
            | Cmd::DiscoverDevices { .. }
            | Cmd::Scan
            | Cmd::ConnectDevice { .. }
            | Cmd::Probe { .. }
            | Cmd::ForgetSavedMixers { .. }
            | Cmd::Disconnect
            | Cmd::Info) => self.apply_connection(cmd, writer, out).await,
            cmd @ (Cmd::Fader { .. }
            | Cmd::Mute { .. }
            | Cmd::MainFader { .. }
            | Cmd::MainMute { .. }
            | Cmd::Solo { .. }
            | Cmd::Param { .. }
            | Cmd::InputProcessor { .. }
            | Cmd::ParamGuarded { .. }
            | Cmd::ClearSolo) => self.apply_input(cmd, writer, out, &policy, expected).await,
            cmd @ (Cmd::SpectrumTarget { .. }
            | Cmd::Focus { .. }
            | Cmd::Lock { .. }
            | Cmd::Unlock { .. }
            | Cmd::Hello { .. }) => self.apply_client(cmd, writer, out).await,
            cmd @ (Cmd::ListShows
            | Cmd::CaptureScene { .. }
            | Cmd::RecallScene { .. }
            | Cmd::DeleteScene { .. }
            | Cmd::SceneSave { .. }
            | Cmd::SceneRecall { .. }
            | Cmd::SceneRename { .. }
            | Cmd::SceneDelete { .. }
            | Cmd::SceneClear
            | Cmd::LocalLibraryStatus
            | Cmd::LocalLibraryMutate { .. }) => {
                self.apply_library(cmd, writer, out, &policy).await
            }
            cmd @ (Cmd::FxSetType { .. }
            | Cmd::FxParam { .. }
            | Cmd::FxBypass { .. }
            | Cmd::FxOn { .. }
            | Cmd::PatchSet { .. }
            | Cmd::PatchClear { .. }
            | Cmd::FileDownload { .. }
            | Cmd::FileUpload { .. }) => {
                self.apply_processing(cmd, writer, out, &policy, routing_context)
                    .await
            }
            cmd @ (Cmd::Offline { .. } | Cmd::OfflinePush { .. } | Cmd::OfflineDiscard) => {
                self.apply_offline(cmd, writer, out, &policy).await
            }
            cmd @ (Cmd::FxPreset { .. }
            | Cmd::FxReset { .. }
            | Cmd::DestinationParam { .. }
            | Cmd::BusFader { .. }
            | Cmd::BusMute { .. }
            | Cmd::SubgroupFader { .. }
            | Cmd::SubgroupMute { .. }
            | Cmd::SubgroupAssign { .. }
            | Cmd::MuteGroup { .. }
            | Cmd::MuteGroupAssign { .. }) => {
                self.apply_destination(cmd, writer, out, &policy).await
            }
        }
    }
}
