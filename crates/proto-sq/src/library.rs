//! The scenes, recalled by number over MIDI.

use crate::link::Live;
use crate::SqDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, Check};
use serde_json::{json, Value};
use openfader_transport::session_slot::LiveLink;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::{sleep, Instant};

const ANSWER_LIMIT: Duration = Duration::from_secs(3);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn scene_name(slot: u32) -> String {
    format!("Scene {slot}")
}

/// What this connection heard about the scenes.
pub(crate) struct Library {
    pub generation: u64,
    pub current: Option<u32>,
    pub loaded: u64,
    pub revision: u64,
    names: Vec<String>,
}

impl Library {
    pub(crate) fn new() -> Self {
        Self {
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            current: None,
            loaded: 0,
            revision: 0,
            names: Vec::new(),
        }
    }

    pub(crate) fn scene_noticed(&mut self, slot: u32) {
        self.current = Some(slot);
        self.loaded += 1;
        self.revision += 1;
    }

    pub(crate) fn set_names(&mut self, names: Vec<String>) {
        self.names = names;
        self.revision += 1;
    }

    pub(crate) fn health_changed(&mut self) {
        self.revision += 1;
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
    capacity: u32,
    names: Option<Vec<String>>,
}

impl View {
    fn of(live: &Live) -> Self {
        let app_healthy = live.app_healthy();
        let library = live.library().lock().unwrap();
        Self {
            connected: true,
            generation: library.generation,
            revision: library.revision,
            current: library.current,
            loaded: library.loaded,
            capacity: live.facts.scenes,
            names: (app_healthy && library.names.len() == live.facts.scenes as usize)
                .then(|| library.names.clone()),
        }
    }

    fn json(&self) -> Value {
        let slots: Vec<_> = if self.connected {
            (1..=self.capacity)
                .map(|slot| {
                    let name = self
                        .names
                        .as_ref()
                        .and_then(|names| names.get((slot - 1) as usize))
                        .filter(|name| !name.is_empty())
                        .cloned()
                        .unwrap_or_else(|| scene_name(slot));
                    json!({"slot": slot, "name": name})
                })
                .collect()
        } else {
            Vec::new()
        };
        let limitations = if self.names.is_some() {
            "Recall only. Scene names come from the mixer."
        } else {
            "Recall only. The mixer does not send scene names."
        };
        json!({
            "authority": "mixer",
            "label": "Scenes",
            "connected": self.connected,
            "generation": self.generation,
            "revision": self.revision,
            "complete": self.connected,
            "capacity": self.capacity,
            "operations": ["inspect", "refresh", "recall"],
            "read_only_refresh": true,
            "slots": slots,
            "current": self.current,
            "limitations": limitations,
        })
    }
}

impl SqDriver {
    fn library_view(&self) -> View {
        let guard = self.session.read();
        let live = guard.as_ref().filter(|live| !live.ended());
        live.map(View::of).unwrap_or_else(|| View {
            capacity: guard.as_ref().map_or(self.session.plan.0, |live| live.facts).scenes,
            ..View::default()
        })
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
            _ => bail!("sq: unsupported scene operation"),
        }
    }

    async fn refresh_library(&self, expected: &Value, check: Check<'_>) -> anyhow::Result<Value> {
        let before = {
            let guard = self.session.read();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("sq: not connected"))?;
            if live.ended() {
                bail!("sq: connection is closed; reconnect first");
            }
            View::of(live)
        };
        ensure!(
            check() && before.json() == *expected,
            "The scenes changed. Look at the list and try again."
        );
        Ok(receipt(
            "confirmed",
            "The scene list is numbered by the mixer.",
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
            .filter(|slot| (1..=self.library_view().capacity).contains(slot))
            .ok_or_else(|| anyhow!("That scene is not in the list"))?;
        let before = {
            let guard = self.session.read();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("sq: not connected"))?;
            if live.ended() {
                bail!("sq: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.recall_scene(u16::try_from(slot)?)?;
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
            "The mixer did not confirm the scene recall.",
            self.library_inventory(),
        ))
    }
}
