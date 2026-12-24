//! Command entry, connection serialization, write guard, and publication barrier.

use std::{future::Future, pin::Pin};

use super::*;

mod client;
mod console_controls;
pub(crate) use console_controls::ConsoleRequests;
mod connection;
mod destination;
mod mute_group;
mod feedback_eq;
pub(crate) use feedback_eq::FeedbackEq;
mod input;
mod input_processor;
pub(crate) use input_processor::ProcessorGroups;
mod layer_action;
pub(crate) use layer_action::LayerActions;
mod level_fade;
mod library;
mod local_recall;
mod local_group;
pub(crate) use local_group::LocalGroups;
mod mix_draft;
mod mixer_check;
pub(crate) use mixer_check::RunningCheck;
pub(crate) use mix_draft::MixDrafts;
mod gain_compensation;
pub(crate) use gain_compensation::GainReviews;
mod input_link;
pub(crate) use input_link::InputLinks;
pub(crate) use setup_action::SetupActions;
mod mix_copy;
pub(crate) use mix_copy::MixCopies;
mod monitor_group;
pub(crate) use monitor_group::MonitorGroups;
mod native_library;
mod signal;
pub(crate) use signal::Signals;
mod solo;
pub(crate) use native_library::NativeRequests;
mod mixer_name;
mod offline;
mod output_routing;
mod processing;
pub(crate) use processing::FxPresetStops;
mod route_map;
mod scene_file;
mod setup_action;

fn routing_field(field: &str) -> bool {
    matches!(
        field,
        "source"
            | "source_a"
            | "source_b"
            | "source_select"
            | "inputsource"
            | "usbreturn"
            | "bank"
    )
}

/// Whether a setting decides which input a channel gets. A setting of one
/// provider has the name of the provider before a colon.
fn chooses_input(field: &str) -> bool {
    routing_field(field)
        || field
            .split_once(':')
            .is_some_and(|(_, leaf)| leaf.starts_with("source"))
}

fn is_routing_mutation(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::InputLink(request) => request.operation == "apply",
        Cmd::SetupAction(request) => request.operation == "apply",
        Cmd::RouteStep(_)
        | Cmd::RoutePatch { .. }
        | Cmd::PatchSet { .. }
        | Cmd::PatchClear { .. }
        | Cmd::RecallScene { .. }
        | Cmd::SceneRecall { .. } => true,
        Cmd::ConsoleControlSet { .. } => true,
        Cmd::Param { field, .. } | Cmd::ParamGuarded { field, .. } => routing_field(field),
        Cmd::InputProcessor {
            processor,
            field,
            value,
            ..
        } => {
            value.is_some()
                && (routing_field(processor) || field.as_deref().is_some_and(routing_field))
        }
        _ => false,
    }
}

/// What became of a command, before its clients hear about it.
pub(super) struct Applied {
    started: Instant,
    generation: u64,
    group_write: Option<(u16, String)>,
    /// The strip of a guarded edit, so that a client knows which one failed.
    ch: Option<u16>,
    request_id: Option<serde_json::Value>,
    pub(super) result: anyhow::Result<Option<Event>>,
}

impl Engine {
    /// Adapter entry: apply one raw JSON command line from `writer` without
    /// a [`ClientHandle`] (the serve inbound task owns none, the outbound
    /// task owns the handle for `events`). Same semantics as
    /// [`ClientHandle::send_json`]: parse failures and domain errors arrive
    /// as unicast `error` events, never closing the connection.
    pub async fn handle_json(&self, writer: &str, text: &str) {
        self.handle_json_made(writer, text, Instant::now()).await;
    }

    /// `made` is when the client gave the command, if it had to wait.
    pub async fn handle_json_made(&self, writer: &str, text: &str, made: Instant) {
        if !self.has_client(writer) {
            return;
        }
        match crate::protocol::parse_session_cmd(text) {
            Ok((cmd, epoch)) => {
                self.apply_cmd_in_session(writer, cmd, epoch, None, made)
                    .await
            }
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
                        request_id: crate::protocol::request_id_in(text),
                    },
                );
            }
        }
    }

    /// Shared command dispatch for [`ClientHandle::send`] and
    /// [`handle_json`](Engine::handle_json): run [`apply`](Engine::apply),
    /// unicast the direct reply (or error), then broadcast.
    pub(super) async fn apply_cmd(&self, writer: &str, cmd: Cmd, epoch: Option<u64>) {
        self.apply_cmd_in_session(writer, cmd, epoch, None, Instant::now())
            .await;
    }

    /// Local automation entry. Check the snapshot epoch after acquiring the
    /// command/session boundary, so a queued request cannot target a new desk.
    /// `made` is when the client gave the command.
    pub async fn handle_json_in_session(
        &self,
        writer: &str,
        text: &str,
        epoch: u64,
        made: Instant,
    ) {
        match crate::protocol::parse_cmd(text) {
            Ok(cmd) => {
                self.apply_cmd_in_session(writer, cmd, Some(epoch), Some(epoch), made)
                    .await
            }
            Err(message) => self.unicast(
                writer,
                Event::Error {
                    message,
                    locked_by: None,
                    ch: None,
                    request_id: crate::protocol::request_id_in(text),
                },
            ),
        }
    }

    fn check_command_epoch(&self, writer: &str, cmd: &Cmd, epoch: Option<u64>) -> bool {
        if epoch.is_some_and(|epoch| epoch != self.connection_gen.load(Ordering::Acquire)) {
            self.unicast(
                writer,
                Event::Error {
                    message: "Mixer session changed before command dispatch".into(),
                    locked_by: None,
                    ch: None,
                    request_id: cmd.request_id(),
                },
            );
            return false;
        }
        true
    }

    /// `epoch` guards live edits; `session` additionally pins every other
    /// command to the epoch it was issued against.
    async fn apply_cmd_in_session(
        &self,
        writer: &str,
        cmd: Cmd,
        epoch: Option<u64>,
        session: Option<u64>,
        made: Instant,
    ) {
        let engine = cmd
            .writes_in_steps()
            .then(|| self.me.get().and_then(Weak::upgrade))
            .flatten();
        let Some(engine) = engine else {
            return self
                .run_cmd_in_session(writer, cmd, epoch, session, made)
                .await;
        };
        // An adapter drops what it waits for when its device is gone. That must
        // not cut off work between two writes, before it can put right, note or
        // read back what it did. Each of these looks by itself whether its
        // device is still there.
        let writer = writer.to_owned();
        let work = tokio::spawn(async move {
            engine
                .run_cmd_in_session(&writer, cmd, epoch, session, made)
                .await;
        });
        if let Err(error) = work.await {
            if error.is_panic() {
                std::panic::resume_unwind(error.into_panic());
            }
        }
    }

    async fn run_cmd_in_session(
        &self,
        writer: &str,
        cmd: Cmd,
        epoch: Option<u64>,
        session: Option<u64>,
        made: Instant,
    ) {
        if !self.has_client(writer) {
            return;
        }
        if let Some(reason) = self.out_of_sight(writer, &cmd) {
            self.unicast(
                writer,
                Event::Error {
                    message: reason.into(),
                    locked_by: None,
                    ch: None,
                    request_id: cmd.request_id(),
                },
            );
            return;
        }
        if cmd.live_edit() {
            self.dispatch_live_edit(writer, cmd, epoch, made).await;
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
            // Before anything of those who may do this stops for it.
            if let Err(error) = self.policy_of(writer).allow_shared_change() {
                self.unicast(
                    writer,
                    Event::Error {
                        message: error.to_string(),
                        locked_by: None,
                        ch: None,
                        request_id: cmd.request_id(),
                    },
                );
                return;
            }
            // A prepared show on its way to the mixer ends for this.
            let leaving = cmd.leaves_mixer().then(|| self.prepared.leave());
            let completed = self
                .run_connection_intent(async move {
                    let _session = self.command_session.write().await;
                    drop(leaving);
                    if !self.check_command_epoch(writer, &cmd, session) {
                        return;
                    }
                    self.dispatch_cmd(writer, cmd, true).await;
                })
                .await;
            if completed.is_none() {
                self.unicast(writer, Event::Error { message: "Connection command superseded by a newer intent; inspect current connection".into(), locked_by: None, ch: None, request_id: None });
            }
        } else {
            // Cancellation must be able to retire native work even while a
            // connection intent is waiting for that work's read guard.
            let _session = if matches!(cmd, Cmd::NativeLibraryCancel { .. }) {
                None
            } else {
                Some(self.command_session.read().await)
            };
            if !self.check_command_epoch(writer, &cmd, session) {
                return;
            }
            if cmd.expires() {
                self.dispatch_expiring(writer, cmd, made).await;
            } else {
                self.dispatch_cmd(writer, cmd, false).await;
            }
        }
    }

    /// Connection work holds its intent lane through final publication, so
    /// an old handshake cannot publish frames after a newer command's epoch.
    pub(super) async fn dispatch_cmd(&self, writer: &str, cmd: Cmd, connecting: bool) {
        // Connection commands may have waited in the intent lane after detach.
        if connecting && !self.has_client(writer) {
            return;
        }
        let (applied, out) = self.apply_edit(writer, cmd).await;
        self.finish_cmd(writer, applied, out, connecting);
    }

    /// Boxed: the future holds every command, and its callers wrap it.
    pub(super) fn apply_edit<'a>(
        &'a self,
        writer: &'a str,
        cmd: Cmd,
    ) -> Pin<Box<dyn Future<Output = (Applied, Vec<Event>)> + Send + 'a>> {
        Box::pin(async move {
            let _at_work = self.live_edits.at_work();
            let started = Instant::now();
            let generation = self.connection_gen.load(Ordering::Acquire);
            let mut out = Vec::new();
            let group_write = self.group_write_field(&cmd);
            if let Some((index, field)) = &group_write {
                self.ignore_reads_before(*index, field, started);
            }
            let ch = match &cmd {
                Cmd::ParamGuarded { ch, .. } => Some(*ch),
                _ => None,
            };
            let request_id = cmd.request_id();
            let result = self.apply(cmd, writer, &mut out).await;
            let applied = Applied {
                started,
                generation,
                group_write,
                ch,
                request_id,
                result,
            };
            (applied, out)
        })
    }

    pub(super) fn finish_cmd(
        &self,
        writer: &str,
        applied: Applied,
        out: Vec<Event>,
        connecting: bool,
    ) {
        let Applied {
            started,
            generation,
            group_write,
            ch,
            request_id,
            result,
        } = applied;
        let refused = group_write.clone().filter(|_| result.is_err());
        if matches!(result, Ok(None)) && generation == self.connection_gen.load(Ordering::Acquire) {
            if let Some((index, field)) = group_write {
                self.retire_group_observation(index, &field, started);
                self.ignore_reads_before(index, &field, Instant::now() + live_edits::APPLIED);
                // Subgroup membership is push-only; the rest can be read.
                if !field.starts_with("_sg") {
                    self.settle_read(index, &field);
                }
            }
        }
        match result {
            Ok(Some(mut reply)) => {
                if let Event::Error { request_id: id, .. } = &mut reply {
                    *id = request_id;
                }
                self.unicast(writer, reply);
            }
            Ok(None) => {}
            Err(e) => {
                self.unicast(
                    writer,
                    Event::Error {
                        message: e.to_string(),
                        locked_by: None,
                        ch,
                        request_id,
                    },
                );
                if let Some((index, field)) = refused {
                    self.tell_known(writer, index, &field);
                }
            }
        }
        let mut sync = self.sync_state.lock().unwrap();
        if !connecting && generation != self.connection_gen.load(Ordering::Acquire) {
            return;
        }
        for event in out {
            self.broadcast_reconciled(event, &sync, started);
        }
        if std::mem::take(&mut sync.destination_refresh) {
            self.publish_destination_controls(
                &mut sync,
                self.active_drv().destination_controls(),
                None,
            );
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
        let policy_revision = self.client_policy_revision(writer);
        let recall_generation = self.connection_gen.load(Ordering::Acquire);
        // This outer boundary owns the guard; scene and routing helpers never lock it.
        let _routing_guard = if is_routing_mutation(&cmd) {
            Some(self.routing_mutation_guard().await)
        } else {
            None
        };
        let policy_revision = policy_revision
            .ok_or_else(|| anyhow::anyhow!("Mixer client disconnected"))?;
        if matches!(
            cmd,
            Cmd::RoutePatch { .. } | Cmd::PatchSet { .. } | Cmd::PatchClear { .. }
        ) {
            anyhow::ensure!(
                self.client_policy_revision(writer) == Some(policy_revision),
                "Routing access changed while waiting"
            );
        }
        // Discovery and recent-host checks use independent, read-only sockets.
        // They can run for seconds and must not hold up a newly connected
        // mixer's initial control reads. Mutating commands still preempt polls.
        let _write_guard = (!matches!(
            &cmd,
            Cmd::Scan
                | Cmd::DiscoverDevices { .. }
                | Cmd::RefreshDevices { .. }
                | Cmd::MixDraft(_)
                | Cmd::Diagnostics { .. }
                | Cmd::MixerCheck { .. }
                | Cmd::ConsoleControls { .. }
                | Cmd::SceneFile { .. }
                | Cmd::SharedGroups(_)
        ))
        .then(|| WriteGuard::new(&self.writes_in_flight, &self.writes_begun));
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
            Cmd::MixerCheck { run } => Ok(self.apply_mixer_check(run, writer)),
            cmd @ Cmd::MixerName { .. } => Ok(Some(self.apply_mixer_name(cmd, writer, out).await)),
            cmd @ (Cmd::LanRead { .. } | Cmd::LanWrite { .. }) => {
                Ok(Some(self.apply_lan(cmd, writer).await))
            }
            Cmd::SceneFile { request_id, action } => {
                Ok(Some(self.scene_file_result(request_id, action, writer).await))
            }
            Cmd::Prepare { request_id, action } => Ok(Some(
                self.apply_prepare(request_id, action, writer, policy_revision, out).await,
            )),
            // Guarded recalls try the routing, native and library lanes
            // together. Never queue a live recall behind a soundcheck.
            Cmd::LocalLibraryRecall(request) => Ok(self
                .apply_local_recall(request, writer, policy_revision, out)
                .await),
            Cmd::LevelFade(request) => Ok(self
                .apply_level_fade(request, writer, (&policy, policy_revision), out)
                .await),
            Cmd::ProcessorGroup(request) => Ok(Some(
                self.apply_processor_group(request, writer, policy_revision).await,
            )),
            Cmd::LocalGroup(request) => Ok(Some(
                self.apply_local_group(request, writer, policy_revision).await,
            )),
            Cmd::SharedGroups(request) => Ok(Some(
                self.apply_shared_groups(request, writer, policy_revision).await,
            )),
            Cmd::MixDraft(request) => {
                if matches!(request.operation.as_str(), "apply" | "cancel") {
                    let _guard = (request.operation == "apply")
                        .then(|| WriteGuard::new(&self.writes_in_flight, &self.writes_begun));
                    self.apply_mix_draft(request, writer, policy_revision).await;
                    return Ok(None);
                }
                self.inspect_mix_draft(request, writer, policy_revision).await;
                Ok(None)
            }
            Cmd::GainCompensation(request) => Ok(Some(
                self.apply_gain_compensation(request, writer, policy_revision).await,
            )),
            Cmd::InputLink(request) => Ok(Some(
                self.apply_input_link(request, writer, policy_revision, out).await,
            )),
            Cmd::SetupAction(request) => Ok(Some(
                self.apply_setup_action(request, writer, policy_revision).await,
            )),
            Cmd::MixCopy(request) => Ok(Some(self.apply_mix_copy(request, writer, out).await)),
            Cmd::SendTapBatch(request) => {
                Ok(Some(self.apply_send_tap_batch(request, writer).await))
            }
            Cmd::MonitorGroup(request) if request.operation == "main_capture" || request.tick.is_some() => {
                self.apply_main_level(request, writer, policy_revision).await;
                Ok(None)
            }
            Cmd::MonitorGroup(request) => {
                Ok(Some(self.apply_monitor_group(request, writer).await))
            }
            Cmd::LayerAction(request) => {
                Ok(Some(self.apply_layer_action(request, writer, out).await))
            }
            Cmd::FeedbackEq(request) => {
                Ok(Some(self.apply_feedback_eq(request, writer, out).await))
            }
            cmd @ Cmd::NativeLibrary { .. } => {
                Ok(Some(self.apply_native_library(cmd, writer).await))
            }
            cmd @ (Cmd::ConsoleControls { .. } | Cmd::ConsoleControlSet { .. }) => {
                Ok(Some(self.apply_console_controls(cmd, writer).await))
            }
            Cmd::FxPresetCancel(key) => {
                self.stop_fx_preset(writer, key);
                Ok(None)
            }
            Cmd::NativeLibraryCancel { request_id } => {
                self.cancel_native_library(writer, request_id);
                Ok(None)
            }
            Cmd::RouteStep(request) => Ok(Some(
                self.apply_route_step(request, writer, policy_revision, out).await,
            )),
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
            | Cmd::ClearSolo) => {
                self.apply_input(cmd, writer, out, &policy, policy_revision, expected)
                    .await
            }
            cmd @ (Cmd::SpectrumTarget { .. }
            | Cmd::Focus { .. }
            | Cmd::ReadFirst { .. }
            | Cmd::Shown { .. }
            | Cmd::SelectStrip { .. }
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
            | Cmd::LocalLibraryDocument { .. }
            | Cmd::LocalLibraryMutate { .. }) => {
                self.apply_library(
                    cmd,
                    writer,
                    out,
                    &policy,
                    policy_revision,
                    recall_generation,
                )
                .await
            }
            cmd @ (Cmd::FxSetType { .. }
            | Cmd::FxSetTypeGuarded(_)
            | Cmd::FxParam { .. }
            | Cmd::FxParamGuarded(_)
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
