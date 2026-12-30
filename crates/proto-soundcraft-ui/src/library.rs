//! Snapshots of the show that is loaded on the mixer.
use crate::link::Live;
use crate::wire::{self, Value};
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, validate_name, Check};
use openfader_core::{NativeSnapshotSlot, NativeSnapshots};
use serde_json::{json, Value as Json};
use openfader_transport::session_slot::LiveLink;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{sleep, Instant};

const ANSWER_LIMIT: Duration = Duration::from_secs(3);
const SHOW: &str = "var.currentShow";
const SNAPSHOT: &str = "var.currentSnapshot";

/// What the mixer told about its snapshots in this session.
#[derive(Default)]
pub(crate) struct Library {
    /// Snapshot names by show, in the order of the mixer.
    lists: HashMap<String, Vec<String>>,
    /// How often the mixer sent the list of a show.
    read: HashMap<String, u64>,
    /// How often it stored something, and loaded one.
    stored: u64,
    loaded: u64,
    /// How often it told us of a snapshot we loaded, and the last name.
    recalled: (u64, String),
    refusal: Option<&'static str>,
}

impl Library {
    /// Takes a line from the mixer. True when the list has to be read again.
    pub(crate) fn receive(&mut self, line: &str) -> bool {
        let (command, rest) = line.split_once('^').unwrap_or((line, ""));
        match command {
            "SNAPSHOTLIST" => {
                let (show, names) = rest.split_once('^').unwrap_or((rest, ""));
                let names = names.split('^').filter(|name| !name.is_empty());
                self.lists
                    .insert(show.to_string(), names.map(str::to_string).collect());
                *self.read.entry(show.to_string()).or_default() += 1;
            }
            "MSG" => {
                if let Some(name) = rest.strip_prefix("$SNAPLOAD^") {
                    self.recalled = (self.recalled.0 + 1, name.to_string());
                } else {
                    self.refusal = refusal(rest).or(self.refusal);
                }
            }
            "UPDATE_SHOWS" => {
                self.stored += 1;
                return true;
            }
            "SETS" => match rest.split_once('^') {
                Some((SNAPSHOT, _)) => self.loaded += 1,
                Some((SHOW, show)) => {
                    self.lists.remove(show);
                    return true;
                }
                _ => {}
            },
            _ => {}
        }
        false
    }
}

fn refusal(message: &str) -> Option<&'static str> {
    Some(match message.split('^').next()?.strip_prefix('$')? {
        "ERR_SAVEINIT" => "The mixer does not save over its Init snapshot.",
        "ERR_RENAMEINIT" => "The mixer does not rename its Init snapshot.",
        "ERR_SAVESNAPSHOT" => "The mixer could not save the snapshot.",
        "ERR_LOADSNAPSHOT" => "The mixer could not load the snapshot.",
        "ERR_RENAMESNAPSHOT" => "The mixer could not rename the snapshot.",
        "ERR_DELETESNAPSHOT" => "The mixer could not delete the snapshot.",
        _ => return None,
    })
}

/// Asks for the snapshots of the loaded show. None without a show.
pub(crate) fn request(state: &HashMap<String, Value>) -> Option<String> {
    match state.get(SHOW) {
        Some(Value::Text(show)) if !show.is_empty() => Some(format!("SNAPSHOTLIST^{show}")),
        _ => None,
    }
}

/// The snapshots as they are now.
#[derive(Default)]
struct View {
    connected: bool,
    generation: u64,
    show: Option<String>,
    names: Option<Vec<String>>,
    current: Option<u32>,
    read: u64,
    stored: u64,
    loaded: u64,
    recalled: (u64, String),
    refusal: Option<&'static str>,
}

impl View {
    fn of(live: &Live) -> Self {
        let text = |key| live.text(key).filter(|text| !text.is_empty());
        let (show, snapshot) = (text(SHOW), text(SNAPSHOT));
        let library = live.library.lock().unwrap();
        let names = show
            .as_ref()
            .and_then(|show| library.lists.get(show))
            .cloned();
        let position = |name| names.as_ref()?.iter().position(|n| *n == name);
        Self {
            connected: true,
            generation: live.meters.generation,
            current: snapshot.and_then(position).map(|index| index as u32 + 1),
            read: show
                .as_ref()
                .and_then(|show| library.read.get(show))
                .map_or(0, |n| *n),
            show,
            names,
            stored: library.stored,
            loaded: library.loaded,
            recalled: library.recalled.clone(),
            refusal: library.refusal,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.names.iter().flatten().any(|n| n == name)
    }

    fn slots(&self) -> impl Iterator<Item = (u32, &String)> {
        (1..).zip(self.names.iter().flatten())
    }

    fn json(&self) -> Json {
        let slots: Vec<_> = self
            .slots()
            .map(|(slot, name)| json!({"slot": slot, "name": name}))
            .collect();
        let show = self.show.iter().map(|show| format!("Show: {show}"));
        json!({
            "authority": "mixer",
            "label": "Snapshots",
            "connected": self.connected,
            "generation": self.generation,
            "revision": self.read,
            "complete": self.names.is_some(),
            "capacity": slots.len().max(1),
            "operations": ["inspect", "refresh", "capture", "replace", "rename", "recall", "delete"],
            "read_only_refresh": true,
            "slots": slots,
            "current": self.current,
            "headers": show.collect::<Vec<_>>(),
            "limitations": "Only the snapshots of the loaded show. Load and save shows on the mixer.",
        })
    }
}

/// A change of the stored snapshots, by name as the mixer does.
enum Change {
    Refresh,
    Capture(String),
    Replace(String),
    Rename(String, String),
    Recall(String),
    Delete(String),
}

impl Change {
    fn from(action: &Json, view: &View) -> anyhow::Result<Self> {
        let chosen = || {
            let slot = action["slot"].as_u64();
            view.slots()
                .find(|(number, _)| slot == Some(u64::from(*number)))
                .map(|(_, name)| name.clone())
                .ok_or_else(|| anyhow!("That snapshot is not in the list"))
        };
        let new_name = || {
            let name = action["name"].as_str().unwrap_or("");
            validate_name(name)?;
            ensure!(
                wire::valid_name(name),
                "A name has at most 20 characters and no ^"
            );
            ensure!(!view.has(name), "A snapshot with that name exists");
            Ok(name.to_string())
        };
        Ok(match action["op"].as_str() {
            Some("refresh") => Self::Refresh,
            Some("capture") => Self::Capture(new_name()?),
            Some("replace") => Self::Replace(chosen()?),
            Some("rename") => Self::Rename(chosen()?, new_name()?),
            Some("recall") => Self::Recall(chosen()?),
            Some("delete") => Self::Delete(chosen()?),
            _ => bail!("soundcraft-ui: unsupported snapshot operation"),
        })
    }

    fn command(&self, show: &str) -> String {
        match self {
            Self::Refresh => format!("SNAPSHOTLIST^{show}"),
            Self::Capture(name) | Self::Replace(name) => format!("SAVESNAPSHOT^{show}^{name}"),
            Self::Rename(old, new) => format!("RENAMESNAPSHOT^{show}^{old}^{show}^{new}"),
            Self::Recall(name) => format!("LOADSNAPSHOT^{show}^{name}"),
            Self::Delete(name) => format!("DELETESNAPSHOT^{show}^{name}"),
        }
    }

    /// Whether the mixer has reported what was asked for.
    fn done(&self, before: &View, now: &View) -> bool {
        let listed = now.names.is_some() && now.read > before.read;
        match self {
            Self::Refresh => listed,
            Self::Capture(name) => listed && now.has(name),
            Self::Replace(_) => listed && now.stored > before.stored,
            Self::Rename(old, new) => listed && now.has(new) && !now.has(old),
            Self::Delete(name) => listed && !now.has(name),
            Self::Recall(name) => {
                let named = now.recalled.0 > before.recalled.0 && now.recalled.1 == *name;
                let mut slots = now.slots();
                named
                    || (now.loaded > before.loaded
                        && slots.any(|(slot, n)| n == name && now.current == Some(slot)))
            }
        }
    }

    fn words(&self) -> &'static str {
        match self {
            Self::Refresh => "Snapshots read from the mixer.",
            Self::Capture(_) => "Snapshot saved.",
            Self::Replace(_) => "Snapshot replaced.",
            Self::Rename(..) => "Snapshot renamed.",
            Self::Recall(_) => "Snapshot loaded.",
            Self::Delete(_) => "Snapshot deleted.",
        }
    }

    /// The name that the loaded snapshot has now. The mixer leaves it to its
    /// clients to say so.
    fn now_loaded<'a>(&'a self, before: &View) -> Option<&'a str> {
        match self {
            Self::Capture(name) => Some(name),
            Self::Rename(old, new) => {
                let mut slots = before.slots();
                let loaded = slots.any(|(slot, n)| n == old && before.current == Some(slot));
                loaded.then_some(new)
            }
            _ => None,
        }
    }
}

impl SoundcraftUiDriver {
    fn library_view(&self) -> View {
        let guard = self.session.read();
        let live = guard.as_ref().filter(|live| !live.ended());
        live.map(View::of).unwrap_or_default()
    }

    pub(crate) fn library_inventory(&self) -> Json {
        self.library_view().json()
    }

    pub(crate) fn library_snapshots(&self) -> NativeSnapshots {
        let view = self.library_view();
        NativeSnapshots {
            complete: view.names.is_some(),
            error: None,
            slots: view
                .slots()
                .map(|(slot, name)| NativeSnapshotSlot {
                    slot,
                    name: name.clone(),
                })
                .collect(),
            current: view.current,
            received: view.names.is_some(),
            connected: view.connected,
        }
    }

    pub(crate) async fn library_action(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<Json> {
        if action["op"] == "inspect" {
            return Ok(receipt("confirmed", "", self.library_inventory()));
        }
        let (change, before) = self.send_change(action, expected, check)?;
        let limit = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            if let Some(refusal) = now.refusal {
                bail!("{refusal}");
            }
            if change.done(&before, &now) {
                if let Some(name) = change.now_loaded(&before) {
                    self.name_loaded(name);
                }
                let words = change.words();
                return Ok(receipt("confirmed", words, self.library_inventory()));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm this. Look at the list before you try again.",
            self.library_inventory(),
        ))
    }

    fn send_change(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<(Change, View)> {
        let guard = self.session.read();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        live.library.lock().unwrap().refusal = None;
        let before = View::of(live);
        ensure!(
            check() && before.json() == *expected,
            "The snapshots changed. Look at the list and try again."
        );
        let change = Change::from(action, &before)?;
        let show = before
            .show
            .as_deref()
            .ok_or_else(|| anyhow!("No show is loaded on the mixer"))?;
        let refresh = matches!(change, Change::Refresh);
        ensure!(
            refresh || !live.writes_held(),
            "soundcraft-ui: writes are held until the mixer is confirmed"
        );
        live.send_command(&change.command(show))?;
        if !refresh && !matches!(change, Change::Recall(_)) {
            // The change is on its way, whatever happens to the question.
            let _ = live.send_command(&Change::Refresh.command(show));
        }
        Ok((change, before))
    }

    fn name_loaded(&self, name: &str) {
        let guard = self.session.read();
        if let Some(live) = guard.as_ref() {
            if live.text(SNAPSHOT).as_deref() != Some(name) {
                let _ = live.write_value(SNAPSHOT, &Value::Text(name.to_string()));
            }
        }
    }
}
