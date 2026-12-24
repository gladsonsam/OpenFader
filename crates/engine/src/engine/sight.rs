//! Channels that the host does not show to a musician. They are taken out of
//! every frame as it leaves the mailbox of that client, so they are not sent
//! at all, whichever part of the engine made the frame.
use super::*;
use openfader_core::{
    shared_controls::{SIGNAL, SURFACE},
    strip_key_for_index, StripKind,
};

/// The inputs and returns that a client is not told about, and with them the
/// monitor, talkback and oscillator of the mixer.
#[derive(Default, PartialEq)]
pub(super) struct Hidden {
    strips: std::collections::BTreeSet<u16>,
    keys: HashSet<String>,
    /// The mixes and effects that were not chosen. Their names and masters are
    /// still sent, but not the groups that are kept for them.
    mixes: HashSet<String>,
    /// Target and surface of each part of the monitor page.
    page: HashSet<(String, String)>,
    /// Part of the layout number of the output levels that this client gets,
    /// so names of before never belong to the rows it has now.
    stamp: u16,
}

/// The last [`Hidden::stamp`].
static STAMP: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// What a client with hidden strips gets of one event.
enum Shown {
    Whole,
    /// What [`Hidden::take_out`] leaves of it.
    Part,
    Nothing,
}

const HIDDEN: &str = "This needs a channel that is not shown to you";

impl Hidden {
    /// `None` when nothing of the event is for this client. Lists that go by
    /// strip number keep their length, with silence in the place of a hidden one.
    pub(super) fn left_of(&self, frame: SharedEvent) -> Option<SharedEvent> {
        match self.sees(&frame.event) {
            Shown::Whole => Some(frame),
            Shown::Nothing => None,
            Shown::Part => {
                let mut event = (*frame.event).clone();
                self.take_out(&mut event);
                Some(SharedEvent::new(event))
            }
        }
    }

    /// There is no arm for the rest on purpose: a new event does not compile
    /// until somebody has decided here what a musician gets of it.
    fn sees(&self, event: &Event) -> Shown {
        let about = |ch: &u16| {
            if self.strips.contains(ch) {
                Shown::Nothing
            } else {
                Shown::Whole
            }
        };
        match event {
            // The client itself, the connection and which mixer it is.
            Event::You { .. }
            | Event::ClientPolicy { .. }
            | Event::Hello { .. }
            | Event::Clients { .. }
            | Event::SyncEpoch { .. }
            | Event::LoadProgress { .. }
            | Event::NativeControlsInvalidated { .. }
            | Event::NativeControlsRead { .. }
            | Event::DeviceOperationComplete { .. }
            | Event::Link { .. }
            | Event::Info { .. } => Shown::Whole,
            // Outputs and groups. Only inputs and returns are hidden.
            Event::Main { .. }
            | Event::Bus { .. }
            | Event::Subgroup { .. }
            | Event::MuteGroup { .. }
            | Event::MuteGroupName { .. } => Shown::Whole,
            Event::Master { target: key, .. }
            | Event::StripSelected { key }
            | Event::LevelFadeResult { key, .. } => {
                if self.keys.contains(key) {
                    Shown::Nothing
                } else {
                    Shown::Whole
                }
            }
            Event::Param { ch, .. }
            | Event::Params { ch, .. }
            | Event::ParamInvalidated { ch, .. }
            | Event::Spectrum { ch, .. }
            | Event::Gr { ch, .. }
            | Event::AutomixGain { ch, .. }
            | Event::SubgroupAssign { ch, .. }
            | Event::MuteGroupAssign { ch, .. }
            | Event::Solo { ch, .. } => about(ch),
            Event::EditNotSent { ch, .. } => ch.as_ref().map_or(Shown::Whole, about),
            Event::AudioSpectrum {
                ch, priority_base, ..
            } => {
                if ch
                    .iter()
                    .chain(priority_base)
                    .any(|ch| self.strips.contains(ch))
                {
                    Shown::Nothing
                } else {
                    Shown::Whole
                }
            }
            Event::SpectrumTargetResult { ch: Some(ch), .. } if self.strips.contains(ch) => {
                Shown::Nothing
            }
            // Another device changed the groups of a mix that is not theirs.
            Event::SharedGroups {
                request_id: None,
                destination,
                ..
            } if !self.shows_mix(destination) => Shown::Nothing,
            Event::State { .. }
            | Event::Meters { .. }
            | Event::Taps { .. }
            | Event::OutputMeters { .. }
            | Event::OutputLevels { .. }
            | Event::DynamicsMeters { .. }
            | Event::GrBatch { .. }
            | Event::AutomixGainBatch { .. }
            | Event::GroupMutes { .. }
            | Event::Locks { .. }
            | Event::DestinationControls { .. }
            | Event::DestinationChanges { .. }
            | Event::Caps { .. }
            | Event::Fx { .. }
            | Event::Routing { .. }
            | Event::Scenes { .. }
            | Event::Shows { .. }
            | Event::NativeSnapshots { .. }
            | Event::LocalLibraryStatus { .. }
            | Event::Recalled { .. }
            | Event::Error { .. }
            // Answers to what a musician may ask, see [`Self::refuses`].
            | Event::SpectrumTargetResult { .. }
            | Event::InputProcessorResult { .. }
            | Event::DestinationControlResult { .. }
            | Event::ProcessorGroupResult { .. }
            | Event::LocalGroupResult { .. }
            | Event::SharedGroups { .. }
            | Event::LayerActionResult { .. }
            | Event::MonitorGroupResult { .. } => Shown::Part,
            // The other mixers and servers on the network.
            Event::Devices { .. } | Event::Servers { .. } => Shown::Nothing,
            // For who can take a lock over.
            Event::LimitedLocks { .. } => Shown::Nothing,
            // Answers about the whole mixer, which a musician cannot ask for.
            Event::ConsoleControls { .. }
            | Event::ConsoleControlResult { .. }
            | Event::FxPresetResult { .. }
            | Event::FxParamResult { .. }
            | Event::FxTypeResult { .. }
            | Event::Diagnostics { .. }
            | Event::MixerCheck { .. }
            | Event::LocalLibraryRecallResult { .. }
            | Event::LocalLibraryResult { .. }
            | Event::LocalLibraryDocument { .. }
            | Event::RouteStepResult { .. }
            | Event::OfflineDiff { .. }
            | Event::File { .. }
            | Event::MixerNameResult { .. }
            | Event::LanResult { .. }
            | Event::SceneFileResult { .. }
            | Event::PrepareResult { .. }
            | Event::PrepareProgress { .. }
            | Event::MixDraftResult { .. }
            | Event::GainCompensationResult { .. }
            | Event::InputLinkResult { .. }
            | Event::SetupActionResult { .. }
            | Event::MixCopyResult { .. }
            | Event::SendTapBatchResult { .. }
            | Event::FeedbackEqResult { .. }
            | Event::NativeLibraryResult { .. } => Shown::Nothing,
        }
    }

    fn take_out(&self, event: &mut Event) {
        let shown = |ch: &u16| !self.strips.contains(ch);
        // A row that does not say what it is about is not sent.
        let target = |row: &Value| {
            row["target"]
                .as_str()
                .is_some_and(|target| !self.keys.contains(target))
        };
        let row_shown = |row: &Value| self.row_shown(row);
        let control = |row: &mut Value| {
            if let Some(members) = row.get_mut("members") {
                self.prune(members);
            }
        };
        match event {
            Event::State {
                strips,
                output_meter_targets,
                ..
            } => {
                strips.retain(|strip| shown(&strip.ch));
                output_meter_targets.retain(|target| !self.keys.contains(target));
            }
            Event::Meters { levels } | Event::Taps { levels, .. } => {
                for &ch in &self.strips {
                    if let Some(level) = levels.get_mut(usize::from(ch)) {
                        *level = 0.0;
                    }
                }
            }
            Event::OutputMeters { frames, .. } => frames.retain(target),
            Event::OutputLevels {
                layout,
                targets,
                levels,
                reduction_db,
                names,
                ..
            } => {
                // Where each row goes. A row without a name is not sent.
                let mut left = 0usize;
                let places: Vec<Option<usize>> = (0..levels.len())
                    .map(|row| {
                        names.get(row).filter(|name| !self.keys.contains(*name))?;
                        left += 1;
                        Some(left - 1)
                    })
                    .collect();
                let stays = |row: usize| places.get(row).copied().flatten();
                let mut row = 0..;
                levels.retain(|_| row.next().and_then(stays).is_some());
                if let Some(targets) = targets {
                    let mut row = 0..;
                    targets.retain(|_| row.next().and_then(stays).is_some());
                }
                *reduction_db = std::mem::take(reduction_db)
                    .into_iter()
                    .filter_map(|(row, db)| Some((stays(row)?, db)))
                    .collect();
                *layout = (u64::from(self.stamp) << 16) | (*layout & 0xffff);
            }
            Event::DynamicsMeters { frames } => frames.retain(|row| {
                row["ch"]
                    .as_u64()
                    .and_then(|ch| u16::try_from(ch).ok())
                    .is_some_and(|ch| shown(&ch))
            }),
            Event::GrBatch { rows } => rows.retain(|(ch, ..)| shown(ch)),
            Event::AutomixGainBatch { rows, .. } => rows.retain(|(ch, _)| shown(ch)),
            Event::GroupMutes { rows, .. } => rows.retain(|row| shown(&row.ch)),
            Event::Locks { holds } => {
                holds.retain(|ch, _| ch.parse::<u16>().is_ok_and(|ch| shown(&ch)));
            }
            Event::DestinationControls {
                controls,
                output_relationships,
                fx_reset_targets,
                ..
            } => {
                controls.retain(row_shown);
                controls.iter_mut().for_each(control);
                output_relationships
                    .retain(|row| !row.members.iter().any(|key| self.keys.contains(key)));
                fx_reset_targets.retain(|target| !self.keys.contains(target));
            }
            // The places are right already, see [`Self::own_changes`]. One from
            // before the strips were hidden counts more rows than the client
            // has by then, which makes it ask for all of them.
            Event::DestinationChanges { rows, .. } => {
                rows.retain(|(_, row)| row_shown(row));
                rows.iter_mut().for_each(|(_, row)| control(row));
            }
            // What only the whole mixer has a use for. Its names and rows can
            // be about any channel.
            Event::Caps {
                setup_actions,
                monitor_page,
                ..
            } => {
                setup_actions.clear();
                *monitor_page = None;
            }
            // The rack stays, without the return of an effect that is hidden.
            Event::Fx { slots } => {
                for slot in slots {
                    if slot
                        .return_meter
                        .as_ref()
                        .is_some_and(|key| self.keys.contains(key))
                    {
                        slot.return_meter = None;
                        slot.level = None;
                        slot.ret_label.clear();
                    }
                }
            }
            Event::Routing {
                destinations,
                patches,
                sockets,
            } => {
                destinations.clear();
                sockets.clear();
                patches.retain(|row| {
                    row.key
                        .as_ref()
                        .is_some_and(|key| shown(&row.strip) && !self.keys.contains(key))
                });
            }
            Event::Scenes { scenes } => scenes.clear(),
            Event::Shows { shows } => shows.clear(),
            Event::NativeSnapshots {
                slots,
                current,
                error,
                ..
            } => {
                slots.clear();
                *current = None;
                *error = None;
            }
            // Its status says that something is wrong; the text can name a scene.
            Event::LocalLibraryStatus { error, notice, .. } => {
                *error = None;
                *notice = None;
            }
            Event::Recalled {
                overrode_locks,
                skipped,
            } => {
                overrode_locks.retain(shown);
                skipped.clear();
            }
            Event::Error {
                message,
                locked_by,
                ch,
                ..
            } => {
                if ch.as_ref().is_some_and(|ch| !shown(ch)) || self.told_in(message) {
                    *message = HIDDEN.into();
                    *locked_by = None;
                    *ch = None;
                }
            }
            Event::SpectrumTargetResult {
                selection, message, ..
            } => {
                if let Some(selection) = selection {
                    selection.sources.retain(shown);
                }
                self.plain(message);
            }
            Event::InputProcessorResult {
                snapshot, message, ..
            } => {
                if snapshot.as_ref().is_some_and(|value| self.named_in(value)) {
                    *snapshot = None;
                    *message = Some(HIDDEN.into());
                }
                self.plain(message);
            }
            Event::DestinationControlResult {
                applied, message, ..
            } => {
                applied.take_if(|value| self.named_in(value));
                self.plain(message);
            }
            Event::ProcessorGroupResult { result, .. }
            | Event::LocalGroupResult { result, .. }
            | Event::LayerActionResult { result, .. }
            | Event::MonitorGroupResult { result, .. } => {
                self.prune(result);
                if self.named_in(result) {
                    // What became of a write is still said.
                    *result = json!({"status": result["status"], "message": HIDDEN});
                }
            }
            Event::SharedGroups {
                destination,
                groups,
                ..
            } => {
                let mix = self.shows_mix(destination);
                groups.retain(|group| mix && self.shows_group(group));
            }
            // Decided in [`Self::sees`].
            _ => {}
        }
    }

    /// Whether a mix is for this client. Linked buses are named together, see
    /// [`crate::protocol::SharedGroupsCommand`].
    fn shows_mix(&self, destination: &str) -> bool {
        !destination.split('+').any(|key| self.mixes.contains(key))
    }

    pub(super) fn shows_group(&self, group: &crate::protocol::SharedGroup) -> bool {
        !group.strips.iter().any(|key| self.keys.contains(key))
    }

    /// Whether a destination row is for this client. One that does not say what
    /// it is about is not, and neither is what the whole mixer shares.
    fn row_shown(&self, row: &Value) -> bool {
        let (Some(target), Some(surface)) = (row["target"].as_str(), row["surface"].as_str())
        else {
            return false;
        };
        self.control_shown(target, surface, row["gesture"].as_str())
    }

    fn control_shown(&self, target: &str, surface: &str, gesture: Option<&str>) -> bool {
        !self.keys.contains(target)
            && surface != SURFACE
            && !matches!(gesture, Some(SIGNAL | "talkback"))
            && !self
                .page
                .iter()
                .any(|(part, on)| part == target && on == surface)
    }

    /// The changed rows that are for this client, each with its place among
    /// the `controls` that it has. `None` when there is none.
    pub(super) fn own_changes(
        &self,
        changed: &Event,
        controls: &[openfader_core::destinations::DestinationControl],
    ) -> Option<Event> {
        let Event::DestinationChanges { epoch, rows, .. } = changed else {
            return None;
        };
        let mut count = 0;
        let places: Vec<Option<usize>> = controls
            .iter()
            .map(|control| {
                self.control_shown(&control.target, &control.surface, control.gesture)
                    .then(|| {
                        count += 1;
                        count - 1
                    })
            })
            .collect();
        let rows: Vec<_> = rows
            .iter()
            .filter_map(|(at, row)| Some(((*places.get(*at)?)?, row.clone())))
            .collect();
        (!rows.is_empty()).then_some(Event::DestinationChanges {
            epoch: *epoch,
            count,
            rows,
        })
    }

    fn plain(&self, message: &mut Option<String>) {
        if message.as_ref().is_some_and(|text| self.told_in(text)) {
            *message = Some(HIDDEN.into());
        }
    }

    /// Whether a text for a person names a hidden strip, by its key or as
    /// "strip 5".
    fn told_in(&self, text: &str) -> bool {
        let mut before = "";
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '/')
            .filter(|word| !word.is_empty())
            .any(|word| {
                let numbered = matches!(before, "strip" | "ch")
                    && word.parse().is_ok_and(|ch| self.strips.contains(&ch));
                before = word;
                numbered || self.keys.contains(word)
            })
    }

    /// Take the rows about hidden strips out of every list in here.
    fn prune(&self, value: &mut Value) {
        match value {
            Value::Array(rows) => {
                rows.retain(|row| !self.named_in(row));
                rows.iter_mut().for_each(|row| self.prune(row));
            }
            Value::Object(fields) => fields.values_mut().for_each(|value| self.prune(value)),
            _ => {}
        }
    }

    /// Whether a request is about a hidden strip, wherever it says so.
    fn named_in(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.told_in(text),
            Value::Array(rows) => rows.iter().any(|row| self.named_in(row)),
            Value::Object(fields) => fields.iter().any(|(name, value)| {
                self.keys.contains(name)
                    || matches!(name.as_str(), "ch" | "strip")
                        && value
                            .as_u64()
                            .and_then(|ch| u16::try_from(ch).ok())
                            .is_some_and(|ch| self.strips.contains(&ch))
                    || self.named_in(value)
            }),
            _ => false,
        }
    }

    /// Why a client that sees a part of the mixer cannot ask for this. What is
    /// not listed answers about the whole mixer, so a new command has to be
    /// added here on purpose.
    fn refuses(&self, cmd: &Cmd) -> Option<&'static str> {
        const WHOLE: &str = "Not available for a musician";
        // A page may still name a channel that was just taken away. The
        // answer is filtered, and the policy checks the strip of an edit.
        if for_everyone(cmd) {
            None
        } else if matches!(cmd, Cmd::DestinationParam { target, .. }
            if self.page.iter().any(|(part, _)| part == target))
        {
            Some(WHOLE)
        } else if matches!(cmd, Cmd::SharedGroups(request)
            if !self.shows_mix(&request.destination))
        {
            Some("This mix is not shown to you")
        } else if about_strips(cmd) {
            serde_json::to_value(cmd)
                .map_or(true, |cmd| self.named_in(&cmd))
                .then_some("This channel is not shown to you")
        } else {
            Some(WHOLE)
        }
    }
}

/// What every joined device can send. Edits and what changes the connection
/// have a gate of their own.
fn for_everyone(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::OfflinePush { .. } | Cmd::OfflineDiscard => false,
        edit if edit.live_edit() => true,
        Cmd::Hello { .. }
        | Cmd::Focus { .. }
        | Cmd::Shown { .. }
        | Cmd::ReadFirst { .. }
        | Cmd::Unlock { .. }
        | Cmd::Info
        | Cmd::ListShows
        | Cmd::LocalLibraryStatus
        | Cmd::Connect { .. }
        | Cmd::ConnectDevice { .. }
        | Cmd::Probe { .. }
        | Cmd::Disconnect
        | Cmd::Scan
        | Cmd::RefreshDevices { .. }
        | Cmd::DiscoverDevices { .. }
        | Cmd::ForgetSavedMixers { .. }
        | Cmd::LevelFade(_) => true,
        _ => false,
    }
}

/// Requests that name the strips they are about.
fn about_strips(cmd: &Cmd) -> bool {
    if let Cmd::LayerAction(req) = cmd {
        // One made from a scene reads what the scene has for every strip.
        return req.scene.is_none() && req.remap.is_none();
    }
    matches!(
        cmd,
        Cmd::Lock { .. }
            | Cmd::SelectStrip { .. }
            | Cmd::SpectrumTarget { .. }
            | Cmd::InputProcessor { .. }
            | Cmd::DestinationParam { .. }
            | Cmd::ProcessorGroup(_)
            | Cmd::LocalGroup(_)
            | Cmd::SharedGroups(_)
            | Cmd::MonitorGroup(_)
    )
}

/// Why a client with read-only access cannot ask for this. It gets what the
/// pages show, but no file or document of the mixer. As above, a new command
/// has to be added on purpose.
fn refuses_viewer(cmd: &Cmd) -> Option<&'static str> {
    let open = for_everyone(cmd)
        || about_strips(cmd)
        || match cmd {
            Cmd::ConsoleControls { .. } | Cmd::NativeLibraryCancel { .. } => true,
            Cmd::NativeLibrary { action, .. } => {
                matches!(
                    action["op"].as_str(),
                    Some("inspect" | "refresh" | "read_show")
                )
            }
            _ => false,
        };
    (!open).then_some("Not available with read-only access")
}

impl ClientEntry {
    /// True when the client has not been told about something it may now see.
    fn hide(&self, hidden: Option<Hidden>) -> bool {
        let mut slots = self.rt.lock().unwrap();
        // With every strip chosen there is still the rest of the mixer.
        let grew = slots.hidden.as_ref().is_some_and(|before| {
            hidden
                .as_ref()
                .is_none_or(|next| before.strips.iter().any(|ch| !next.strips.contains(ch)))
        });
        slots.hidden = hidden.map(Arc::new);
        grew
    }

    pub(super) fn sight(&self) -> Option<Arc<Hidden>> {
        self.rt.lock().unwrap().hidden.clone()
    }

    /// For the client itself, so that it leaves no empty places for them.
    pub(super) fn hidden_strips(&self) -> std::collections::BTreeSet<u16> {
        let slots = self.rt.lock().unwrap();
        slots
            .hidden
            .as_ref()
            .map(|hidden| hidden.strips.clone())
            .unwrap_or_default()
    }
}

impl Engine {
    /// See [`Hidden::refuses`] and [`refuses_viewer`]. `None` for a client
    /// with full access.
    pub(super) fn out_of_sight(&self, id: &str, cmd: &Cmd) -> Option<&'static str> {
        let (hidden, limited) = {
            let clients = self.clients.read().unwrap();
            let client = clients.get(id)?;
            let hidden = client.rt.lock().unwrap().hidden.clone();
            (
                hidden,
                client.grant.as_ref().is_some_and(|grant| !grant.is_full()),
            )
        };
        match hidden {
            Some(hidden) => hidden.refuses(cmd),
            None if limited => refuses_viewer(cmd),
            None => None,
        }
    }

    /// What a grant leaves out. The strips are found by their keys in the
    /// layout of now, also while the mixer is not confirmed. On another kind
    /// of mixer nothing was chosen, so nothing is shown.
    fn hidden_by(&self, grant: &HostGrant) -> Option<Hidden> {
        let (driver, chosen) = grant.choice()?;
        let active = self.active_driver();
        let topology = self.driver_topology(&active);
        let page = self.drv(&active).monitor_page();
        let mut hidden = Hidden {
            page: page
                .parts()
                .map(|part| (part.target, part.surface))
                .collect(),
            stamp: STAMP.fetch_add(1, Ordering::Relaxed).wrapping_add(1),
            ..Hidden::default()
        };
        for family in &topology {
            let mix = matches!(
                family.kind,
                StripKind::Bus | StripKind::FxSnd | StripKind::Mtx
            );
            if !mix && !matches!(family.kind, StripKind::In | StripKind::Ret) {
                continue;
            }
            for index in family.first..family.first + family.count {
                let (Ok(ch), Some(key)) =
                    (u16::try_from(index), strip_key_for_index(&topology, index))
                else {
                    continue;
                };
                if driver == active && chosen.contains(&key) {
                    continue;
                }
                if mix {
                    hidden.mixes.insert(key);
                } else {
                    hidden.strips.insert(ch);
                    hidden.keys.insert(key);
                }
            }
        }
        Some(hidden)
    }

    /// Before the policy is told. True when [`Self::show_again`] is needed.
    pub(super) fn apply_sight(&self, id: &str, grant: Option<&HostGrant>) -> bool {
        let hidden = grant.and_then(|grant| self.hidden_by(grant));
        let grew = self
            .clients
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|client| client.hide(hidden));
        self.name_outputs();
        grew
    }

    /// The layout of another driver has other strip numbers. Everything of it
    /// is still to be sent.
    pub(super) fn refresh_sight(&self, client: &ClientEntry) -> bool {
        let before = client.hidden_strips();
        client.hide(
            client
                .grant
                .as_ref()
                .and_then(|grant| self.hidden_by(grant)),
        );
        self.name_outputs();
        before != client.hidden_strips()
    }

    /// The next output levels come with their names again.
    fn name_outputs(&self) {
        self.meters_wanted.fetch_add(1, Ordering::Relaxed);
    }

    /// What is known of every strip, for a client that may see more of them
    /// than before. It does not ask the mixer.
    pub(super) fn show_again(&self, id: &str) {
        if !self.can_snapshot_desk() {
            return;
        }
        let (_, routing, masters) = self.known_desk();
        let state = self.observed_state_message(None);
        let groups = self.group_mutes_message(self.connection_generation());
        for event in std::iter::once(state)
            .chain(masters)
            .chain(routing)
            .chain(self.params_snapshot())
            .chain(groups)
        {
            self.unicast(id, event);
        }
        self.publish_locks(Some(id));
    }
}
