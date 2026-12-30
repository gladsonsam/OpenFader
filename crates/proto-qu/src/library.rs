//! The scene list, recall and, when the extra connection is up, names,
//! storing and clearing on the mixer.
use crate::link::Live;
use crate::pad::{self, Pad, SceneSlot};
use crate::QuDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, Check};
use serde_json::{json, Value};
use openfader_transport::session_slot::LiveLink;
use std::time::Duration;
use tokio::time::{sleep, Instant};

pub const SCENES: u32 = 100;
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

fn fallback_name(slot: u32) -> String {
    format!("Scene {slot}")
}

/// What this connection heard about the scenes.
#[derive(Default)]
pub(crate) struct Library {
    /// Last scene that was recalled. Unknown until the mixer or the app does.
    pub current: Option<u32>,
    /// Scene that the app sent and that nothing was heard of yet, with the
    /// number of answers up to its own.
    asked: Option<(u32, u32)>,
    /// Questions about the whole state without an answer yet.
    unanswered: u32,
    /// How often a scene was recalled.
    pub loaded: u64,
    /// Changes with everything that the app shows.
    pub revision: u64,
    /// How often the mixer finished sending its whole state.
    pub synced: u64,
}

impl Library {
    /// Says whether the app asked for it.
    pub(crate) fn scene_recalled(&mut self, slot: u32) -> bool {
        self.current = Some(slot);
        self.loaded += 1;
        self.revision += 1;
        self.asked.take().is_some_and(|(asked, _)| asked == slot)
    }

    /// Count a question about the whole state, unless it took the place of one
    /// that was never sent. The mixer ends every answer with the same mark.
    pub(crate) fn state_asked(&mut self, replaced: bool, scene: Option<u32>) {
        if !replaced {
            self.unanswered += 1;
        }
        if let Some(slot) = scene {
            self.asked = Some((slot, self.unanswered));
        }
    }

    /// A mixer that stays silent about our recall has done it when it answers
    /// the question that was sent after it.
    pub(crate) fn sync_finished(&mut self) {
        self.synced += 1;
        self.unanswered = self.unanswered.saturating_sub(1);
        if let Some((slot, answers)) = &mut self.asked {
            *answers = answers.saturating_sub(1);
            if *answers == 0 {
                let slot = *slot;
                self.scene_recalled(slot);
            }
        }
    }
}

/// The scenes as they are now.
#[derive(Default)]
struct View {
    connected: bool,
    generation: u64,
    revision: u64,
    pad_revision: u64,
    current: Option<u32>,
    loaded: u64,
    synced: u64,
    pad_ready: bool,
    pad_reason: Option<&'static str>,
    scene_revision: u64,
    scenes: Option<Vec<SceneSlot>>,
}

impl View {
    fn of(live: &Live) -> Self {
        let pad = live.pad.clone();
        let library = live.library.lock().unwrap();
        let (pad_ready, pad_reason, pad_revision, scene_revision, scenes) = match pad {
            Some(pad) => {
                let ready = pad.ready();
                let reason = if ready { None } else { pad.reason() };
                (ready, reason, pad.ready_revision(), pad.scene_revision(), pad.scenes())
            }
            None => (false, Some("The extra connection is not available."), 0, 0, None),
        };
        Self {
            connected: true,
            generation: live.meters.generation,
            revision: library.revision,
            pad_revision,
            current: library.current,
            loaded: library.loaded,
            synced: library.synced,
            pad_ready,
            pad_reason,
            scene_revision,
            scenes,
        }
    }

    fn slot(&self, slot: u32) -> Option<&SceneSlot> {
        self.scenes
            .as_ref()?
            .iter()
            .find(|record| u32::from(record.slot) + 1 == slot)
    }

    fn name(&self, slot: u32) -> String {
        match self.slot(slot) {
            Some(record) if record.stored && !record.name.is_empty() => record.name.clone(),
            _ => fallback_name(slot),
        }
    }

    fn json(&self) -> Value {
        let slots: Vec<_> = if self.connected {
            (1..=SCENES)
                .map(|slot| {
                    let stored = self.slot(slot).is_some_and(|record| record.stored);
                    let mut row = json!({"slot": slot, "name": self.name(slot)});
                    if self.pad_ready {
                        if let Some(object) = row.as_object_mut() {
                            object.insert("stored".to_string(), json!(stored));
                        }
                    }
                    row
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut operations = vec!["inspect", "refresh", "recall"];
        let mut banks = Vec::new();
        let limitations = if self.pad_ready {
            "Scene names and saving use the mixer's extra connection.".to_string()
        } else if let Some(reason) = self.pad_reason {
            format!("Recall only. {reason}")
        } else {
            "Recall only. The mixer does not send scene names.".to_string()
        };
        if self.connected && self.pad_ready {
            operations.extend(["replace", "rename", "delete"]);
            let rows: Vec<_> = self
                .scenes
                .iter()
                .flatten()
                .filter(|record| record.stored)
                .map(|record| {
                    let slot = u32::from(record.slot) + 1;
                    let name = if record.name.is_empty() {
                        fallback_name(slot)
                    } else {
                        record.name.clone()
                    };
                    json!({"slot": slot, "name": name, "stored": true})
                })
                .collect();
            banks.push(json!({
                "id": "scenes",
                "title": "Desk scenes",
                "row_key": "slot",
                "slot_min": 1,
                "slot_max": SCENES,
                "rows": rows,
                "save": {"op": "replace", "prompt_title": "Save desk scene"},
                "recall": {
                    "op": "recall",
                    "confirm_title": "Recall desk scene?",
                    "confirm_message": "Recall scene {slot} on the desk. This changes live mixer settings."
                },
                "rename": {"op": "rename", "prompt_title": "Rename desk scene"},
                "delete": {
                    "op": "delete",
                    "confirm_title": "Clear desk scene?",
                    "confirm_message": "Clear scene {slot} on the desk? The stored mix and name are removed."
                }
            }));
        }
        json!({
            "authority": "mixer",
            "label": "Scenes",
            "connected": self.connected,
            "generation": self.generation,
            "revision": self.revision.wrapping_add(self.pad_revision.wrapping_mul(1_000_003)),
            "complete": self.connected,
            "capacity": SCENES,
            "name_max_bytes": 14,
            "operations": operations,
            "read_only_refresh": true,
            "slots": slots,
            "banks": banks,
            "current": self.current,
            "limitations": limitations,
        })
    }
}

impl QuDriver {
    fn admit_write(&self) -> anyhow::Result<()> {
        let guard = self.session.read();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        if live.ended() {
            bail!("qu: connection is closed; reconnect first");
        }
        live.admit_write()
    }

    fn library_view(&self) -> View {
        let guard = self.session.read();
        let live = guard.as_ref().filter(|live| !live.ended());
        live.map(View::of).unwrap_or_default()
    }

    pub(crate) fn library_inventory(&self) -> Value {
        self.library_view().json()
    }

    pub(crate) async fn library_action(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        match action["op"].as_str() {
            Some("inspect") => Ok(receipt("confirmed", "", self.library_inventory())),
            Some("refresh") => self.refresh_library(expected, check).await,
            Some("recall") => self.recall_library(action, expected, check).await,
            Some("replace") | Some("store") | Some("rename") | Some("delete") | Some("clear") => {
                self.change_library(action, expected, check).await
            }
            _ => bail!("qu: unsupported scene operation"),
        }
    }

    async fn refresh_library(&self, expected: &Value, check: Check<'_>) -> anyhow::Result<Value> {
        let before = {
            let guard = self.session.read();
            let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
            if live.ended() {
                bail!("qu: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.request_state()?;
            if before.pad_ready {
                if let Some(pad) = &live.pad {
                    pad.request_scenes()?;
                }
            }
            before
        };
        let limit = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let scenes_ready = !before.pad_ready
                || !now.pad_ready
                || now.scene_revision > before.scene_revision;
            if now.synced > before.synced && scenes_ready {
                return Ok(receipt(
                    "confirmed",
                    "The mixer state was read again.",
                    self.library_inventory(),
                ));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm this. Look at the list before you try again.",
            self.library_inventory(),
        ))
    }

    async fn recall_library(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let slot = action["slot"]
            .as_u64()
            .and_then(|slot| u32::try_from(slot).ok())
            .filter(|slot| (1..=SCENES).contains(slot))
            .ok_or_else(|| anyhow!("That scene is not in the list"))?;
        let before = {
            let guard = self.session.read();
            let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
            if live.ended() {
                bail!("qu: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.recall_scene((slot - 1) as u8)?;
            before
        };
        let limit = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            if now.loaded > before.loaded && now.current == Some(slot) {
                return Ok(receipt(
                    "confirmed",
                    "Scene recalled.",
                    self.library_inventory(),
                ));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm this. Look at the list before you try again.",
            self.library_inventory(),
        ))
    }

    async fn change_library(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let op = action["op"].as_str().unwrap_or("");
        let store = matches!(op, "replace" | "store");
        let rename = op == "rename";
        let clear = matches!(op, "delete" | "clear");
        ensure!(store || rename || clear, "qu: unsupported scene operation");
        let slot = action["slot"]
            .as_u64()
            .and_then(|slot| u32::try_from(slot).ok())
            .filter(|slot| (1..=SCENES).contains(slot))
            .ok_or_else(|| anyhow!("That scene is not in the list"))?;
        let name = match action.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.is_empty() => None,
            Some(Value::String(text)) => {
                pad::valid_scene_name(text)?;
                Some(text.clone())
            }
            Some(_) => bail!("qu: scene name requires text"),
        };
        if rename {
            ensure!(name.is_some(), "Enter a name");
        }
        let (pad, before) = {
            let guard = self.session.read();
            let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
            if live.ended() {
                bail!("qu: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            let pad = live
                .pad
                .clone()
                .ok_or_else(|| anyhow!("The extra connection is not available."))?;
            ensure!(pad.ready(), "{}", pad.reason().unwrap_or("The extra connection is not ready."));
            live.admit_write()?;
            (pad, before)
        };
        let record = before
            .slot(slot)
            .cloned()
            .ok_or_else(|| anyhow!("The mixer did not send the scene list."))?;
        if clear {
            ensure!(record.stored, "That scene is empty.");
            pad.send_frame(pad::scene_store_frame((slot - 1) as u16, true))?;
            if self.wait_scene(&pad, slot, |slot| !slot.stored).await {
                return Ok(receipt("confirmed", "Scene cleared.", self.library_inventory()));
            }
            return Ok(receipt(
                "uncertain",
                "The mixer did not confirm this. Look at the list before you try again.",
                self.library_inventory(),
            ));
        }
        if rename {
            ensure!(record.stored, "That scene is empty.");
            let wanted = name
                .as_deref()
                .ok_or_else(|| anyhow!("Enter a name"))?
                .to_string();
            pad.send_frame(pad::scene_rename_frame(&record.record, &wanted))?;
            if self
                .wait_scene(&pad, slot, |slot| slot.stored && slot.name == wanted)
                .await
            {
                return Ok(receipt("confirmed", "Scene renamed.", self.library_inventory()));
            }
            return Ok(receipt(
                "uncertain",
                "The mixer did not confirm this. Look at the list before you try again.",
                self.library_inventory(),
            ));
        }
        let wanted = match name {
            Some(text) => text,
            None if record.stored && !record.name.is_empty() => record.name.clone(),
            None => fallback_name(slot),
        };
        if !record.stored {
            self.admit_write()?;
            pad.send_frame(pad::scene_store_frame((slot - 1) as u16, false))?;
            if !self.wait_scene(&pad, slot, |slot| slot.stored).await {
                return Ok(receipt(
                    "uncertain",
                    "The mixer did not confirm this. Look at the list before you try again.",
                    self.library_inventory(),
                ));
            }
            let stored = pad.scenes().and_then(|list| {
                list.into_iter()
                    .find(|current| u32::from(current.slot) + 1 == slot)
            });
            let Some(stored) = stored else {
                return Ok(receipt(
                    "uncertain",
                    "The mixer did not confirm this. Look at the list before you try again.",
                    self.library_inventory(),
                ));
            };
            if wanted != stored.name {
                self.admit_write()?;
                pad.send_frame(pad::scene_rename_frame(&stored.record, &wanted))?;
                if !self
                    .wait_scene(&pad, slot, |slot| slot.stored && slot.name == wanted)
                    .await
                {
                    return Ok(receipt(
                        "uncertain",
                        "The mixer did not confirm this. Look at the list before you try again.",
                        self.library_inventory(),
                    ));
                }
            }
            return Ok(receipt("confirmed", "Scene stored.", self.library_inventory()));
        }
        if wanted != record.name {
            pad.send_frame(pad::scene_rename_frame(&record.record, &wanted))?;
            if !self
                .wait_scene(&pad, slot, |slot| slot.stored && slot.name == wanted)
                .await
            {
                return Ok(receipt(
                    "uncertain",
                    "The mixer did not confirm this. Look at the list before you try again.",
                    self.library_inventory(),
                ));
            }
        }
        self.admit_write()?;
        pad.send_frame(pad::scene_store_frame((slot - 1) as u16, false))?;
        if self
            .wait_scene(&pad, slot, |slot| slot.stored && slot.name == wanted)
            .await
        {
            return Ok(receipt("confirmed", "Scene stored.", self.library_inventory()));
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm this. Look at the list before you try again.",
            self.library_inventory(),
        ))
    }

    async fn wait_scene(
        &self,
        pad: &Pad,
        slot: u32,
        done: impl Fn(&SceneSlot) -> bool,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if Instant::now() >= deadline || !pad.ready() {
                return false;
            }
            sleep(Duration::from_millis(120)).await;
            if !pad.ready() {
                return false;
            }
            let seen = pad.scene_revision();
            if pad.request_scenes().is_err() {
                return false;
            }
            let answer = Instant::now() + Duration::from_millis(800);
            loop {
                if Instant::now() >= answer || Instant::now() >= deadline {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
                if pad.scene_revision() > seen {
                    if let Some(list) = pad.scenes() {
                        if let Some(record) = list.iter().find(|record| u32::from(record.slot) + 1 == slot) {
                            if done(record) {
                                return true;
                            }
                        }
                    }
                    break;
                }
                if !pad.ready() {
                    return false;
                }
            }
        }
    }
}
