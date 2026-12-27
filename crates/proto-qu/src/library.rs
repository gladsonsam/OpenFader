//! The scene list and guarded recall. The mixer has 100 scenes and sends no
//! names over MIDI, so the slots are numbered here.
use crate::link::Live;
use crate::QuDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, Check};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{sleep, Instant};

pub const SCENES: u32 = 100;
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

fn scene_name(slot: u32) -> String {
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
    current: Option<u32>,
    loaded: u64,
    synced: u64,
}

impl View {
    fn of(live: &Live) -> Self {
        let library = live.library.lock().unwrap();
        Self {
            connected: true,
            generation: live.meters.generation,
            revision: library.revision,
            current: library.current,
            loaded: library.loaded,
            synced: library.synced,
        }
    }

    fn json(&self) -> Value {
        let slots: Vec<_> = if self.connected {
            (1..=SCENES)
                .map(|slot| json!({"slot": slot, "name": scene_name(slot)}))
                .collect()
        } else {
            Vec::new()
        };
        json!({
            "authority": "mixer",
            "label": "Scenes",
            "connected": self.connected,
            "generation": self.generation,
            "revision": self.revision,
            "complete": self.connected,
            "capacity": SCENES,
            "operations": ["inspect", "refresh", "recall"],
            "read_only_refresh": true,
            "slots": slots,
            "current": self.current,
            "limitations": "Recall only. The mixer does not send scene names.",
        })
    }
}

impl QuDriver {
    fn library_view(&self) -> View {
        let guard = self.link.read().unwrap();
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
            _ => bail!("qu: unsupported scene operation"),
        }
    }

    async fn refresh_library(
        &self,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let before = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("qu: not connected"))?;
            if live.ended() {
                bail!("qu: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.request_state()?;
            before
        };
        let limit = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            if now.synced > before.synced {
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
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("qu: not connected"))?;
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
}
