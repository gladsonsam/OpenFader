//! Channels that the host does not show to a musician. They are taken out of
//! every frame as it leaves the mailbox of that client, so they are not sent
//! at all, whichever part of the engine made the frame.
use super::*;
use openfader_core::{strip_key_for_index, StripKind};

/// The inputs and returns that a client is not told about.
#[derive(Default, PartialEq)]
pub(super) struct Hidden {
    strips: std::collections::BTreeSet<u16>,
    keys: HashSet<String>,
}

impl Hidden {
    /// `None` when the event is only about a hidden strip. Lists that go by strip
    /// number keep their length, with silence in the place of a hidden one.
    pub(super) fn left_of(&self, frame: SharedEvent) -> Option<SharedEvent> {
        let mut event = match &*frame.event {
            Event::Param { ch, .. }
            | Event::Params { ch, .. }
            | Event::ParamInvalidated { ch, .. }
            | Event::Spectrum { ch, .. }
            | Event::AudioSpectrum { ch: Some(ch), .. }
            | Event::Gr { ch, .. }
            | Event::AutomixGain { ch, .. }
            | Event::SubgroupAssign { ch, .. }
            | Event::MuteGroupAssign { ch, .. }
            | Event::Solo { ch, .. } => return (!self.strips.contains(ch)).then_some(frame),
            Event::StripSelected { key } => return (!self.keys.contains(key)).then_some(frame),
            Event::State { .. }
            | Event::Meters { .. }
            | Event::Taps { .. }
            | Event::OutputMeters { .. }
            | Event::DynamicsMeters { .. }
            | Event::GrBatch { .. }
            | Event::AutomixGainBatch { .. }
            | Event::GroupMutes { .. }
            | Event::Locks { .. }
            | Event::DestinationControls { .. }
            | Event::Caps { .. }
            | Event::Routing { .. }
            | Event::Scenes { .. }
            | Event::Shows { .. }
            | Event::NativeSnapshots { .. } => (*frame.event).clone(),
            Event::OfflineDiff { .. } => return None,
            _ => return Some(frame),
        };
        let shown = |ch: &u16| !self.strips.contains(ch);
        let targets = |row: &Value| {
            row["target"]
                .as_str()
                .is_none_or(|target| !self.keys.contains(target))
        };
        match &mut event {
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
            Event::OutputMeters { frames, .. } => frames.retain(targets),
            Event::DynamicsMeters { frames } => frames.retain(|row| {
                row["ch"]
                    .as_u64()
                    .and_then(|ch| u16::try_from(ch).ok())
                    .is_none_or(|ch| shown(&ch))
            }),
            Event::GrBatch { rows } => rows.retain(|(ch, ..)| shown(ch)),
            Event::AutomixGainBatch { rows, .. } => rows.retain(|(ch, _)| shown(ch)),
            Event::GroupMutes { rows, .. } => rows.retain(|row| shown(&row.ch)),
            Event::Locks { holds } => {
                holds.retain(|ch, _| ch.parse::<u16>().map_or(true, |ch| shown(&ch)));
            }
            Event::DestinationControls { controls, .. } => controls.retain(targets),
            // What only the whole mixer has a use for. Its names and rows can
            // be about any channel.
            Event::Caps { setup_actions, .. } => setup_actions.clear(),
            Event::Routing {
                destinations,
                patches,
            } => {
                destinations.clear();
                patches.retain(|row| {
                    row.key
                        .as_ref()
                        .is_some_and(|key| shown(&row.strip) && !self.keys.contains(key))
                });
            }
            Event::Scenes { scenes } => scenes.clear(),
            Event::Shows { shows } => shows.clear(),
            Event::NativeSnapshots { slots, .. } => slots.clear(),
            _ => {}
        }
        Some(SharedEvent::new(event))
    }

    /// Whether a request is about a hidden strip, wherever it says so.
    fn named_in(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.keys.contains(text),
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
        // A page may still name a channel that was just taken away. The
        // answer is filtered, and the policy checks the strip of an edit.
        if for_everyone(cmd) {
            None
        } else if about_strips(cmd) {
            serde_json::to_value(cmd)
                .map_or(true, |cmd| self.named_in(&cmd))
                .then_some("This channel is not shown to you")
        } else {
            Some("Not available for a musician")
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
        | Cmd::ForgetSavedMixers { .. } => true,
        _ => false,
    }
}

/// Requests that name the strips they are about.
fn about_strips(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Lock { .. }
            | Cmd::SelectStrip { .. }
            | Cmd::SpectrumTarget { .. }
            | Cmd::InputProcessor { .. }
            | Cmd::DestinationParam { .. }
            | Cmd::ProcessorGroup(_)
            | Cmd::LocalGroup(_)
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
    /// A musician who is shown every strip still gets no more than strips.
    fn hide(&self, next: Option<Hidden>) -> bool {
        let mut slots = self.rt.lock().unwrap();
        let grew = slots.hidden.as_ref().is_some_and(|before| {
            next.as_ref()
                .is_none_or(|next| before.strips.iter().any(|ch| !next.strips.contains(ch)))
        });
        slots.hidden = next.map(Arc::new);
        grew
    }

    /// Whether the host chose what this client is shown.
    pub(super) fn sees_part(&self) -> bool {
        self.rt.lock().unwrap().hidden.is_some()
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
        let mut hidden = Hidden::default();
        for family in &topology {
            if !matches!(family.kind, StripKind::In | StripKind::Ret) {
                continue;
            }
            for index in family.first..family.first + family.count {
                let (Ok(ch), Some(key)) =
                    (u16::try_from(index), strip_key_for_index(&topology, index))
                else {
                    continue;
                };
                if driver != active || !chosen.contains(&key) {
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
        self.clients
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|client| client.hide(hidden))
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
        before != client.hidden_strips()
    }

    /// What is known of every strip, for a client that may see more of them
    /// than before. It does not ask the mixer.
    pub(super) fn show_again(&self, id: &str) {
        let whole = {
            let clients = self.clients.read().unwrap();
            clients
                .get(id)
                .filter(|client| !client.sees_part())
                .map(|client| client.caps_full)
        };
        // Lists that a musician gets empty.
        if let Some(full) = whole {
            for event in [
                self.caps_message_filtered(!full),
                self.shows_message(),
                self.scenes_message(),
                self.native_snapshots_message(),
            ] {
                self.unicast(id, event);
            }
        }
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
