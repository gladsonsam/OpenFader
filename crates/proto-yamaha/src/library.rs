//! Scene list, current scene, guarded recall and store.

use crate::link::{Live, StateKey};
use crate::models::ModelFacts;
use crate::params::{self, SyncPart};
use crate::YamahaDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, Check};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::{sleep, Instant};

/// Places that the shared list shows, both banks together.
pub const SCENES: u32 = 200;
/// Places in one bank.
pub const BANK_SCENES: u32 = 100;
const MAX_NAMES_IN_FLIGHT: usize = 4;
const RECALL_LIMIT: Duration = Duration::from_secs(8);
const REFRESH_LIMIT: Duration = Duration::from_secs(8);
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

pub(crate) fn bank_name(bank: u8) -> &'static str {
    if bank == 0 { "scene_a" } else { "scene_b" }
}

pub(crate) fn split_slot(slot: u16) -> (u8, u8) {
    (
        (slot / BANK_SCENES as u16).min(1) as u8,
        (slot % BANK_SCENES as u16) as u8,
    )
}

pub(crate) fn slot_of(bank: u8, scene: u8) -> u16 {
    u16::from(bank.min(1)) * BANK_SCENES as u16 + u16::from(scene)
}

/// The bank and scene number named by fields after a scene command.
pub(crate) fn parse_scene_ref(fields: &[String]) -> Option<(u8, u8)> {
    let bank = match fields.first()?.as_str() {
        "scene_a" => 0,
        "scene_b" => 1,
        _ => return None,
    };
    let scene = fields.get(1)?.parse::<u8>().ok()?;
    if u32::from(scene) < BANK_SCENES {
        Some((bank, scene))
    } else {
        None
    }
}

/// The name is the second text after the bank and number.
pub(crate) fn parse_scene_name(fields: &[String]) -> String {
    fields.get(3).cloned().unwrap_or_default()
}

struct RecallWait {
    slot: u16,
    named: bool,
    missing: HashSet<StateKey>,
    error: Option<String>,
}

struct StoreWait {
    slot: u16,
    error: Option<String>,
}

/// What this connection heard about the scenes.
pub(crate) struct Library {
    pub generation: u64,
    pub current: Option<u32>,
    names: Vec<Option<String>>,
    name_queue: VecDeque<u16>,
    name_queued: HashSet<u16>,
    name_in_flight: HashSet<u16>,
    name_again: HashSet<u16>,
    refresh_remaining: Option<HashSet<u16>>,
    recall: Option<RecallWait>,
    store: Option<StoreWait>,
    pub loaded: u64,
    pub stored: u64,
    pub revision: u64,
    pub refreshed: u64,
}

impl Library {
    pub(crate) fn new() -> Self {
        Self {
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            current: None,
            names: vec![None; SCENES as usize],
            name_queue: VecDeque::new(),
            name_queued: HashSet::new(),
            name_in_flight: HashSet::new(),
            name_again: HashSet::new(),
            refresh_remaining: None,
            recall: None,
            store: None,
            loaded: 0,
            stored: 0,
            revision: 0,
            refreshed: 0,
        }
    }

    pub(crate) fn start_names(&mut self) {
        self.name_queue.clear();
        self.name_queued.clear();
        for slot in 0..SCENES as u16 {
            self.name_queue.push_back(slot);
            self.name_queued.insert(slot);
        }
    }

    fn complete_names(&self) -> bool {
        self.names.iter().all(Option::is_some)
    }

    /// Takes the next scene place whose name is asked in the background.
    pub(crate) fn next_name(&mut self) -> Option<u16> {
        if self.name_in_flight.len() >= MAX_NAMES_IN_FLIGHT {
            return None;
        }
        loop {
            let slot = self.name_queue.pop_front()?;
            if !self.name_queued.remove(&slot) {
                continue;
            }
            if usize::from(slot) >= SCENES as usize || self.name_in_flight.contains(&slot) {
                continue;
            }
            self.name_in_flight.insert(slot);
            return Some(slot);
        }
    }

    fn name_slot_freed(&mut self, slot: u16) {
        self.name_in_flight.remove(&slot);
        if self.name_again.remove(&slot) && !self.name_queued.contains(&slot) {
            self.name_queue.push_front(slot);
            self.name_queued.insert(slot);
        }
        let refresh_done = match &mut self.refresh_remaining {
            Some(remaining) => {
                remaining.remove(&slot);
                remaining.is_empty()
            }
            None => false,
        };
        if refresh_done {
            self.refresh_remaining = None;
            self.refreshed += 1;
        }
    }

    pub(crate) fn name_received(&mut self, slot: u16, name: String) {
        self.name_slot_freed(slot);
        let index = usize::from(slot);
        if index >= self.names.len() {
            return;
        }
        if self.names[index].as_deref() != Some(name.as_str()) {
            self.names[index] = Some(name);
            self.revision += 1;
        }
    }

    /// A question that was not answered leaves its place empty, like an ERROR.
    pub(crate) fn name_expired(&mut self, slot: u16) {
        self.name_slot_freed(slot);
        let index = usize::from(slot);
        if index >= self.names.len() {
            return;
        }
        if self.names[index].is_none() {
            self.names[index] = Some(String::new());
            self.revision += 1;
        }
    }

    fn ask_name_again(&mut self, slot: u16) {
        if usize::from(slot) >= SCENES as usize {
            return;
        }
        if self.name_in_flight.contains(&slot) {
            self.name_again.insert(slot);
            return;
        }
        if self.name_queued.remove(&slot) {
            self.name_queue.retain(|queued| *queued != slot);
        }
        self.name_queue.push_front(slot);
        self.name_queued.insert(slot);
    }

    fn begin_refresh(&mut self) {
        self.name_queue.clear();
        self.name_queued.clear();
        for slot in 0..SCENES as u16 {
            if !self.name_in_flight.contains(&slot) {
                self.name_queue.push_back(slot);
                self.name_queued.insert(slot);
            }
        }
        self.refresh_remaining = Some((0..SCENES as u16).collect());
    }

    fn begin_recall(&mut self, slot: u16) -> anyhow::Result<()> {
        ensure!(
            self.recall.is_none(),
            "Another scene recall is still running"
        );
        ensure!(self.store.is_none(), "A scene store is still running");
        self.recall = Some(RecallWait {
            slot,
            named: false,
            missing: HashSet::new(),
            error: None,
        });
        Ok(())
    }

    fn begin_store(&mut self, slot: u16) -> anyhow::Result<()> {
        ensure!(
            self.recall.is_none(),
            "A scene recall is still running"
        );
        ensure!(self.store.is_none(), "Another scene store is still running");
        self.store = Some(StoreWait { slot, error: None });
        Ok(())
    }

    pub(crate) fn scene_current(&mut self, slot: u32) {
        if self.current != Some(slot) {
            self.current = Some(slot);
            self.revision += 1;
        }
    }

    /// The mixer named a scene. Returns true when it is the scene of the
    /// running recall and its values have to be read again.
    pub(crate) fn scene_named(&mut self, facts: &ModelFacts, slot: u16) -> bool {
        let newly = {
            let Some(wait) = &mut self.recall else {
                return false;
            };
            if wait.slot != slot || wait.named {
                return false;
            }
            wait.named = true;
            wait.missing = params::sync_requests(facts, SyncPart::Ready)
                .into_iter()
                .map(|request| request.key)
                .collect();
            true
        };
        if newly {
            self.scene_current(u32::from(slot));
        }
        newly
    }

    pub(crate) fn value_arrived(&mut self, key: StateKey) {
        let done = {
            let Some(wait) = &mut self.recall else {
                return;
            };
            if !wait.named {
                return;
            }
            wait.missing.remove(&key);
            wait.missing.is_empty()
        };
        if done {
            self.recall = None;
            self.loaded += 1;
            self.revision += 1;
        }
    }

    pub(crate) fn recall_refused(&mut self, message: &str) {
        if let Some(wait) = &mut self.recall {
            wait.error = Some(message.to_string());
        }
    }

    pub(crate) fn store_refused(&mut self, message: &str) {
        if let Some(wait) = &mut self.store {
            wait.error = Some(message.to_string());
        }
    }

    pub(crate) fn store_confirmed(&mut self, slot: u16) {
        let ours = self
            .store
            .as_ref()
            .is_some_and(|wait| wait.slot == slot);
        if !ours {
            return;
        }
        self.store = None;
        self.stored += 1;
        self.revision += 1;
        self.ask_name_again(slot);
    }

    fn take_recall_timeout(&mut self, facts: &ModelFacts) -> String {
        let Some(wait) = self.recall.take() else {
            return "Scene recall was not confirmed.".to_string();
        };
        if !wait.named {
            return "Scene recall was not confirmed within 8 s: the mixer did not name the scene.".to_string();
        }
        let mut shown = Vec::new();
        let mut total = 0_usize;
        for request in params::sync_requests(facts, SyncPart::Ready) {
            if wait.missing.contains(&request.key) {
                total += 1;
                if shown.len() < 3 {
                    shown.push(format!(
                        "{} X {} Y {}",
                        request.key.address, request.key.x, request.key.y
                    ));
                }
            }
        }
        if total == 0 {
            return "Scene recall was not confirmed within 8 s: the mixer did not report the scene values again.".to_string();
        }
        let list = shown.join(", ");
        if total > shown.len() {
            format!(
                "Scene recall was not confirmed within 8 s: missing {total} values, including {list}."
            )
        } else {
            format!("Scene recall was not confirmed within 8 s: missing {list}.")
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
    stored: u64,
    refreshed: u64,
    complete: bool,
    names: Vec<String>,
}

impl View {
    fn of(live: &Live) -> Self {
        let library = live.library.lock().unwrap();
        Self {
            connected: true,
            generation: library.generation,
            revision: library.revision,
            current: library.current,
            loaded: library.loaded,
            stored: library.stored,
            refreshed: library.refreshed,
            complete: library.complete_names(),
            names: library
                .names
                .iter()
                .map(|name| name.clone().unwrap_or_default())
                .collect(),
        }
    }

    fn json(&self) -> Value {
        let slots: Vec<_> = if self.connected {
            self.names
                .iter()
                .enumerate()
                .map(|(slot, name)| json!({"slot": slot as u32, "name": name}))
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
            "complete": self.complete,
            "capacity": SCENES,
            "operations": ["inspect", "refresh", "recall", "store"],
            "read_only_refresh": true,
            "slots": slots,
            "current": self.current,
            "limitations": "Scenes in the mixer. Storing replaces a scene and keeps its name. Rename, delete and new scenes are not available over the network.",
        })
    }
}

fn scene_slot(action: &Value) -> anyhow::Result<u16> {
    action["slot"]
        .as_u64()
        .and_then(|slot| u16::try_from(slot).ok())
        .filter(|slot| u32::from(*slot) < SCENES)
        .ok_or_else(|| anyhow!("That scene is not in the list"))
}

impl YamahaDriver {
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
            Some("store") => self.store_library(action, expected, check).await,
            _ => bail!("yamaha: unsupported scene operation"),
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
                .ok_or_else(|| anyhow!("yamaha: not connected"))?;
            if live.ended() {
                bail!("yamaha: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.request_scene_currents()?;
            live.library.lock().unwrap().begin_refresh();
            live.dispatch_scene_names();
            before
        };
        let limit = Instant::now() + REFRESH_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            if now.refreshed > before.refreshed {
                return Ok(receipt(
                    "confirmed",
                    "The scene list was read again.",
                    self.library_inventory(),
                ));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not finish reading the scene list in time.",
            self.library_inventory(),
        ))
    }

    async fn recall_library(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let slot = scene_slot(action)?;
        let before = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("yamaha: not connected"))?;
            if live.ended() {
                bail!("yamaha: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.admit_write()?;
            live.library.lock().unwrap().begin_recall(slot)?;
            if let Err(error) = live.queue_scene_recall(slot) {
                live.library.lock().unwrap().recall = None;
                return Err(error);
            }
            before
        };
        let limit = Instant::now() + RECALL_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let refusal = {
                let guard = self.link.read().unwrap();
                let Some(live) = guard.as_ref() else {
                    break;
                };
                let mut library = live.library.lock().unwrap();
                let message = library
                    .recall
                    .as_ref()
                    .and_then(|wait| wait.error.clone());
                if message.is_some() {
                    library.recall = None;
                }
                message
            };
            if let Some(message) = refusal {
                return Ok(receipt("uncertain", message, self.library_inventory()));
            }
            if now.loaded > before.loaded {
                return Ok(receipt(
                    "confirmed",
                    "Scene recalled.",
                    self.library_inventory(),
                ));
            }
        }
        let message = {
            let guard = self.link.read().unwrap();
            match guard.as_ref() {
                Some(live) => {
                    let mut library = live.library.lock().unwrap();
                    library.take_recall_timeout(&live.facts)
                }
                None => "Scene recall was not confirmed.".to_string(),
            }
        };
        Ok(receipt("uncertain", message, self.library_inventory()))
    }

    async fn store_library(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let slot = scene_slot(action)?;
        let before = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("yamaha: not connected"))?;
            if live.ended() {
                bail!("yamaha: connection is closed; reconnect first");
            }
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            live.admit_write()?;
            live.library.lock().unwrap().begin_store(slot)?;
            if let Err(error) = live.queue_scene_store(slot) {
                live.library.lock().unwrap().store = None;
                return Err(error);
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
            let refusal = {
                let guard = self.link.read().unwrap();
                let Some(live) = guard.as_ref() else {
                    break;
                };
                let mut library = live.library.lock().unwrap();
                let message = library
                    .store
                    .as_ref()
                    .and_then(|wait| wait.error.clone());
                if message.is_some() {
                    library.store = None;
                }
                message
            };
            if let Some(message) = refusal {
                return Ok(receipt("uncertain", message, self.library_inventory()));
            }
            if now.stored > before.stored {
                return Ok(receipt(
                    "confirmed",
                    "Scene stored.",
                    self.library_inventory(),
                ));
            }
        }
        {
            let guard = self.link.read().unwrap();
            if let Some(live) = guard.as_ref() {
                let mut library = live.library.lock().unwrap();
                if library
                    .store
                    .as_ref()
                    .is_some_and(|wait| wait.slot == slot)
                {
                    library.store = None;
                    library.ask_name_again(slot);
                }
                drop(library);
                live.dispatch_scene_names();
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm the scene store in time.",
            self.library_inventory(),
        ))
    }
}
