//! Scenes stored on the mixer.
use crate::link::Live;
use crate::wire::{self, Value};
use crate::StudioLiveDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::native_library::{receipt, validate_name, Check};
use openfader_core::{NativeSnapshotSlot, NativeSnapshots};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;
use tokio::time::{sleep, Instant};

const ANSWER_LIMIT: Duration = Duration::from_secs(5);
const MAX_ENTRIES: usize = 4096;
const MAX_PRESET_BYTES: usize = 512;
const EMPTY_TITLE: &str = "* Empty Location *";
const SCENE_SLOTS: u32 = 20;

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    title: String,
    dir: bool,
}

impl Entry {
    fn occupied_scene(&self) -> bool {
        !self.dir
            && !self.name.is_empty()
            && self.name.ends_with(".scn")
            && !self.title.is_empty()
            && self.title != EMPTY_TITLE
    }
}

fn scene_slot(name: &str) -> Option<u32> {
    let (head, _) = name.split_once('.')?;
    let slot = head.parse::<u32>().ok()?;
    (1..=SCENE_SLOTS).contains(&slot).then_some(slot)
}

fn parse_entries(data: &[u8]) -> anyhow::Result<Vec<Entry>> {
    let value: Json = serde_json::from_slice(data).map_err(|_| anyhow!("the reply is not JSON"))?;
    let files = value
        .get("files")
        .and_then(Json::as_array)
        .ok_or_else(|| anyhow!("the reply has no file list"))?;
    ensure!(files.len() <= MAX_ENTRIES, "the file list is too long");
    let mut entries = Vec::with_capacity(files.len());
    for file in files {
        let name = file
            .get("name")
            .and_then(Json::as_str)
            .ok_or_else(|| anyhow!("a file has no name"))?;
        let title = file
            .get("title")
            .and_then(Json::as_str)
            .ok_or_else(|| anyhow!("a file has no title"))?;
        ensure!(
            !name.is_empty()
                && name.len() <= MAX_PRESET_BYTES
                && title.len() <= MAX_PRESET_BYTES
                && !name.contains('\0')
                && !title.contains('\0'),
            "a file name or title is out of range"
        );
        let dir = file.get("dir").and_then(Json::as_bool).unwrap_or(false);
        entries.push(Entry {
            name: name.to_string(),
            title: title.to_string(),
            dir,
        });
    }
    Ok(entries)
}

struct Pending {
    resource: String,
    total: usize,
    data: Vec<u8>,
}

pub(crate) struct Library {
    scenes: HashMap<String, Vec<Entry>>,
    reads: HashMap<String, u64>,
    pending: HashMap<u16, Pending>,
    next_id: u16,
    stored: u64,
    last_stored: Option<String>,
    renamed: u64,
    deleted: u64,
    state_updates: u64,
    revision: u64,
    error: Option<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

impl Library {
    pub(crate) fn new() -> Self {
        Self {
            scenes: HashMap::new(),
            reads: HashMap::new(),
            pending: HashMap::new(),
            next_id: 1,
            stored: 0,
            last_stored: None,
            renamed: 0,
            deleted: 0,
            state_updates: 0,
            revision: 0,
            error: None,
        }
    }

    fn reserve(&mut self, resource: &str) -> Option<u16> {
        for _ in 0..u16::MAX {
            let id = self.next_id.max(1);
            self.next_id = id.wrapping_add(1).max(1);
            if let std::collections::hash_map::Entry::Vacant(free) = self.pending.entry(id) {
                free.insert(Pending {
                    resource: resource.to_string(),
                    total: 0,
                    data: Vec::new(),
                });
                return Some(id);
            }
        }
        None
    }

    fn cancel(&mut self, id: u16) {
        self.pending.remove(&id);
    }

    fn is_pending(&self, id: u16) -> bool {
        self.pending.contains_key(&id)
    }

    fn read_count(&self, resource: &str) -> u64 {
        self.reads.get(resource).copied().unwrap_or(0)
    }

    pub(crate) fn receive_state(&mut self) {
        self.state_updates = self.state_updates.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub(crate) fn receive_jm(&mut self, value: &Json) {
        let Some(id) = value.get("id").and_then(Json::as_str) else {
            return;
        };
        let preset_file = value
            .get("presetFile")
            .and_then(Json::as_str)
            .map(str::to_string);
        match id {
            "StoredPreset" => {
                self.stored = self.stored.saturating_add(1);
                self.last_stored = preset_file;
                self.revision = self.revision.saturating_add(1);
            }
            "RecalledPreset" => {
                self.revision = self.revision.saturating_add(1);
            }
            "DeletedPreset" => {
                self.deleted = self.deleted.saturating_add(1);
                let file = preset_file.as_deref().and_then(|file| file.strip_prefix("presets/proj/"));
                if let Some((project, name)) = file.and_then(|file| file.split_once('/')) {
                    if let Some(entries) = self.scenes.get_mut(project) {
                        entries.retain(|entry| entry.name != name);
                    }
                }
                self.revision = self.revision.saturating_add(1);
            }
            _ => {}
        }
    }

    pub(crate) fn receive_fd(&mut self, chunk: wire::FdChunk) {
        let id = chunk.id;
        let Some((resource, known_total, expected)) = self
            .pending
            .get(&id)
            .map(|pending| (pending.resource.clone(), pending.total, pending.data.len()))
        else {
            return;
        };
        if chunk.total == 0 {
            self.pending.remove(&id);
            if resource.starts_with("List") {
                self.error = Some("The mixer sent an empty list.".to_string());
                self.revision = self.revision.saturating_add(1);
            } else if resource.starts_with("Renapresets/") {
                self.renamed = self.renamed.saturating_add(1);
                self.revision = self.revision.saturating_add(1);
            }
            return;
        }
        if known_total != 0 && known_total != chunk.total {
            self.pending.remove(&id);
            self.error = Some("The mixer sent an inconsistent preset list.".to_string());
            self.revision = self.revision.saturating_add(1);
            return;
        }
        if chunk.offset != expected
            || expected
                .checked_add(chunk.data.len())
                .is_none_or(|end| end > chunk.total)
        {
            self.pending.remove(&id);
            self.error = Some("The mixer sent an incomplete preset list chunk.".to_string());
            self.revision = self.revision.saturating_add(1);
            return;
        }
        let length = {
            let Some(pending) = self.pending.get_mut(&id) else {
                return;
            };
            if pending.total == 0 {
                pending.total = chunk.total;
            }
            pending.data.extend_from_slice(&chunk.data);
            pending.data.len()
        };
        if length == chunk.total {
            let Some(pending) = self.pending.remove(&id) else {
                return;
            };
            self.parse_list(&resource, &pending.data);
        }
    }

    fn parse_list(&mut self, resource: &str, data: &[u8]) {
        let parsed = parse_entries(data);
        match parsed {
            Ok(entries) => {
                if let Some(project) = resource.strip_prefix("Listpresets/proj/") {
                    if !project.is_empty() && !project.contains('/') {
                        self.scenes.insert(project.to_string(), entries);
                    } else {
                        self.error = Some("The mixer sent an invalid project name.".to_string());
                    }
                }
                *self.reads.entry(resource.to_string()).or_insert(0) += 1;
                self.error = None;
                self.revision = self.revision.saturating_add(1);
            }
            Err(error) => {
                self.error = Some(format!("The mixer sent an invalid preset list: {error}."));
                self.revision = self.revision.saturating_add(1);
            }
        }
    }

    fn record_renamed(&mut self, project: &str, name: &str, title: &str) {
        let entries = self.scenes.get_mut(project).into_iter().flatten();
        for entry in entries.filter(|entry| entry.name == name) {
            entry.title = title.to_string();
        }
        self.revision = self.revision.saturating_add(1);
    }

    fn record_stored(&mut self, project: &str, slot: u32, file: &str, title: &str) {
        let entries = self.scenes.entry(project.to_string()).or_default();
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| !entry.dir && scene_slot(&entry.name) == Some(slot))
        {
            entry.name = file.to_string();
            entry.title = title.to_string();
        } else {
            entries.push(Entry {
                name: file.to_string(),
                title: title.to_string(),
                dir: false,
            });
        }
        self.revision = self.revision.saturating_add(1);
    }
}

impl Live {
    pub(crate) fn send_fr(&self, resource: &str, arg: &str) -> anyhow::Result<u16> {
        let id = self
            .library
            .lock()
            .map_err(|_| anyhow!("studiolive: preset library is unavailable"))?
            .reserve(resource)
            .ok_or_else(|| anyhow!("studiolive: no free file request id"))?;
        let payload = match wire::fr_request(id, resource, arg) {
            Ok(payload) => payload,
            Err(error) => {
                if let Ok(mut library) = self.library.lock() {
                    library.cancel(id);
                }
                return Err(error);
            }
        };
        if let Err(error) = self.queue_frame("FR", &payload) {
            if let Ok(mut library) = self.library.lock() {
                library.cancel(id);
            }
            return Err(error);
        }
        Ok(id)
    }
}

fn state_text(live: &Live, key: &str) -> Option<String> {
    match live.get(key) {
        Some(Value::Text(text)) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

fn loaded_project_dir(live: &Live) -> Option<String> {
    state_text(live, "presets/loaded_project_name")
        .and_then(|name| name.strip_prefix("proj/").map(str::to_string))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .or_else(|| {
            state_text(live, "presets/loaded_scene_name")
                .and_then(|name| name.strip_prefix("proj/").map(str::to_string))
                .and_then(|rest| rest.split_once('/').map(|(project, _)| project.to_string()))
                .filter(|name| !name.is_empty())
        })
}

#[derive(Default)]
struct View {
    connected: bool,
    generation: u64,
    revision: u64,
    complete: bool,
    capacity: u32,
    slots: Vec<(u32, String)>,
    current: Option<u32>,
    project_title: Option<String>,
    scene_title: Option<String>,
    project_dir: Option<String>,
    loaded_scene_name: Option<String>,
    state_updates: u64,
    stored: u64,
    last_stored: Option<String>,
    renamed: u64,
    deleted: u64,
    error: Option<String>,
    received: bool,
}

impl View {
    fn of(live: &Live) -> Self {
        let generation = live.meters.generation;
        let loaded_project = state_text(live, "presets/loaded_project_name");
        let loaded_scene = state_text(live, "presets/loaded_scene_name");
        let project_title = state_text(live, "presets/loaded_project_title");
        let scene_title = state_text(live, "presets/loaded_scene_title");
        let project_dir = loaded_project_dir(live);
        let current = loaded_scene.as_deref().and_then(|name| {
            let base = name.rsplit('/').next()?;
            scene_slot(base)
        });
        let mut view = Self {
            connected: true,
            generation,
            revision: 0,
            complete: false,
            capacity: SCENE_SLOTS,
            slots: Vec::new(),
            current,
            project_title: project_title.or_else(|| project_dir.clone()),
            scene_title,
            project_dir,
            loaded_scene_name: loaded_scene,
            state_updates: 0,
            stored: 0,
            last_stored: None,
            renamed: 0,
            deleted: 0,
            error: None,
            received: false,
        };
        let library = match live.library.lock() {
            Ok(library) => library,
            Err(_) => return Self::default(),
        };
        let current_project = view.project_dir.clone();
        let scenes = current_project
            .as_ref()
            .and_then(|dir| library.scenes.get(dir));
        let mut names: BTreeMap<u32, String> = BTreeMap::new();
        if let Some(entries) = scenes {
            for entry in entries.iter().filter(|entry| entry.occupied_scene()) {
                if let Some(slot) = scene_slot(&entry.name) {
                    names.insert(slot, entry.title.clone());
                }
            }
        }
        if let (Some(slot), Some(title)) = (view.current, view.scene_title.clone()) {
            names.entry(slot).or_insert(title);
        }
        view.complete = current_project.is_some() && scenes.is_some();
        view.slots = names.into_iter().collect();
        view.received = view.complete || !view.slots.is_empty() || view.loaded_scene_name.is_some();
        view.state_updates = library.state_updates;
        view.stored = library.stored;
        view.last_stored = library.last_stored.clone();
        view.renamed = library.renamed;
        view.deleted = library.deleted;
        view.error = library.error.clone();
        let mut hasher = DefaultHasher::new();
        library.revision.hash(&mut hasher);
        view.loaded_scene_name.hash(&mut hasher);
        loaded_project.hash(&mut hasher);
        view.revision = hasher.finish() >> 11;
        view
    }

    fn json(&self) -> Json {
        let slots: Vec<_> = self
            .slots
            .iter()
            .map(|(slot, name)| json!({"slot": slot, "name": name}))
            .collect();
        let mut headers = Vec::new();
        if let Some(title) = self.project_title.as_ref() {
            headers.push(format!("Project: {title}"));
        }
        if let Some(title) = self.scene_title.as_ref() {
            headers.push(format!("Scene: {title}"));
        }
        let rows: Vec<_> = self
            .slots
            .iter()
            .map(|(slot, name)| json!({"slot": slot, "name": name, "stored": true}))
            .collect();
        let banks = if self.connected {
            vec![json!({
                "id": "scenes",
                "title": "Scenes",
                "row_key": "slot",
                "slot_min": 1,
                "slot_max": SCENE_SLOTS,
                "rows": rows,
                "save": {"op": "replace", "prompt_title": "Save scene"},
                "recall": {
                    "op": "recall",
                    "confirm_title": "Recall scene?",
                    "confirm_message": "Recall scene {slot} on the mixer. This changes live mixer settings."
                },
                "rename": {"op": "rename", "prompt_title": "Rename scene"},
                "delete": {
                    "op": "delete",
                    "confirm_title": "Delete scene?",
                    "confirm_message": "Delete scene {slot} on the mixer. This cannot be undone."
                }
            })]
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
            "capacity": self.capacity.max(1),
            "operations": ["inspect", "refresh", "replace", "recall", "rename", "delete"],
            "read_only_refresh": true,
            "name_max_bytes": 63,
            "slots": slots,
            "banks": banks,
            "current": self.current,
            "headers": headers,
            "limitations": "Scenes of the loaded project. Projects change on the mixer.",
        })
    }
}

fn find_scene(live: &Live, project: &str, slot: u32) -> Option<(String, String)> {
    let library = live.library.lock().ok()?;
    let scenes = library.scenes.get(project)?;
    scenes
        .iter()
        .find(|entry| entry.occupied_scene() && scene_slot(&entry.name) == Some(slot))
        .map(|entry| (entry.name.clone(), entry.title.clone()))
}

fn valid_preset_file(file: &str) -> bool {
    file.starts_with("presets/proj/")
        && file.ends_with(".scn")
        && !file.contains('\0')
        && !file.chars().any(char::is_control)
        && file
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && file.len() <= MAX_PRESET_BYTES
}

impl StudioLiveDriver {
    fn library_view(&self) -> View {
        let guard = match self.link.read() {
            Ok(guard) => guard,
            Err(_) => return View::default(),
        };
        let Some(live) = guard.as_ref().filter(|live| !live.ended()) else {
            return View::default();
        };
        View::of(live)
    }

    pub(crate) fn library_inventory(&self) -> Json {
        self.library_view().json()
    }

    pub(crate) fn library_snapshots(&self) -> NativeSnapshots {
        let view = self.library_view();
        NativeSnapshots {
            complete: view.complete,
            error: view.error.clone(),
            slots: view
                .slots
                .iter()
                .map(|(slot, name)| NativeSnapshotSlot {
                    slot: *slot,
                    name: name.clone(),
                })
                .collect(),
            current: view.current,
            received: view.received,
            connected: view.connected,
        }
    }

    pub(crate) async fn library_action(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<Json> {
        match action["op"].as_str() {
            Some("inspect") => Ok(receipt("confirmed", "", self.library_inventory())),
            Some("refresh") => self.refresh_library(expected, check).await,
            Some("recall") => self.recall_library(action, expected, check).await,
            Some("replace") => self.store_library(action, expected, check).await,
            Some("rename" | "delete") => self.edit_library(action, expected, check).await,
            _ => bail!("studiolive: unsupported scene operation"),
        }
    }

    async fn refresh_library(&self, expected: &Json, check: Check<'_>) -> anyhow::Result<Json> {
        let (before, requests) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .filter(|live| !live.ended())
                .ok_or_else(|| anyhow!("studiolive: not connected"))?;
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            if let Ok(mut library) = live.library.lock() {
                library.error = None;
            }
            let mut requests = Vec::new();
            if let Some(project) = loaded_project_dir(live) {
                let resource = format!("Listpresets/proj/{project}");
                let before_count = live
                    .library
                    .lock()
                    .map(|library| library.read_count(&resource))
                    .unwrap_or(0);
                let id = live.send_fr(&resource, "")?;
                requests.push((id, resource, before_count, true));
            }
            (before, requests)
        };
        let deadline = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < deadline {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let (pending, done, error) = {
                let guard = self.link.read().unwrap();
                let Some(live) = guard.as_ref() else {
                    break;
                };
                let Ok(library) = live.library.lock() else {
                    break;
                };
                let pending = requests
                    .iter()
                    .filter(|(_, _, _, required)| *required)
                    .any(|(id, _, _, _)| library.is_pending(*id));
                let done = requests
                    .iter()
                    .filter(|(_, _, _, required)| *required)
                    .all(|(_, resource, before, _)| library.read_count(resource) > *before);
                (pending, done, library.error.clone())
            };
            if !pending && done {
                return Ok(receipt(
                    "confirmed",
                    "The preset list was read from the mixer.",
                    self.library_inventory(),
                ));
            }
            if !pending && !done {
                let message = error
                    .unwrap_or_else(|| "The mixer did not return the preset list.".to_string());
                return Ok(receipt("uncertain", message, self.library_inventory()));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not finish reading the preset list in time.",
            self.library_inventory(),
        ))
    }

    async fn recall_library(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<Json> {
        let (before, relative) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .filter(|live| !live.ended())
                .ok_or_else(|| anyhow!("studiolive: not connected"))?;
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            let (preset_file, relative) = if let Some(file) = action["presetFile"].as_str() {
                ensure!(valid_preset_file(file), "That scene is not in the list");
                let relative = file
                    .strip_prefix("presets/")
                    .ok_or_else(|| anyhow!("That scene is not in the list"))?
                    .to_string();
                (file.to_string(), relative)
            } else {
                let slot = action["slot"]
                    .as_u64()
                    .and_then(|slot| u32::try_from(slot).ok())
                    .filter(|slot| (1..=SCENE_SLOTS).contains(slot))
                    .ok_or_else(|| anyhow!("That scene is not in the list"))?;
                let project = before
                    .project_dir
                    .as_deref()
                    .ok_or_else(|| anyhow!("No project is loaded on the mixer"))?;
                let name = if let Some((name, _)) = find_scene(live, project, slot) {
                    name
                } else if before.current == Some(slot)
                    && before
                        .loaded_scene_name
                        .as_deref()
                        .and_then(|name| name.rsplit('/').next())
                        .and_then(scene_slot)
                        == Some(slot)
                {
                    before
                        .loaded_scene_name
                        .as_deref()
                        .and_then(|name| name.rsplit('/').next())
                        .unwrap_or("")
                        .to_string()
                } else {
                    return Err(anyhow!(
                        "That scene is not in the list. Refresh the list and try again."
                    ));
                };
                (
                    format!("presets/proj/{project}/{name}"),
                    format!("proj/{project}/{name}"),
                )
            };
            ensure!(
                !live.writes_held(),
                "studiolive: writes are held until the mixer is confirmed"
            );
            let payload = wire::jm_restore_preset(&preset_file)?;
            live.queue_frame("JM", &payload)?;
            (before, relative)
        };
        let deadline = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < deadline {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let same_name = now.loaded_scene_name.as_deref() == Some(relative.as_str());
            let changed = before.loaded_scene_name.as_deref() != Some(relative.as_str())
                || now.state_updates > before.state_updates;
            if same_name && changed {
                return Ok(receipt(
                    "confirmed",
                    "Scene recalled.",
                    self.library_inventory(),
                ));
            }
            if !check() {
                return Ok(receipt(
                    "uncertain",
                    "The session changed while the scene was recalled.",
                    self.library_inventory(),
                ));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm the scene recall in time.",
            self.library_inventory(),
        ))
    }

    async fn store_library(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<Json> {
        let (before, project, slot, file, title, relative, preset_file) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .filter(|live| !live.ended())
                .ok_or_else(|| anyhow!("studiolive: not connected"))?;
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            let slot = action["slot"]
                .as_u64()
                .and_then(|slot| u32::try_from(slot).ok())
                .filter(|slot| (1..=SCENE_SLOTS).contains(slot))
                .ok_or_else(|| anyhow!("That scene slot is not in the list"))?;
            let project = before
                .project_dir
                .clone()
                .ok_or_else(|| anyhow!("No project is loaded on the mixer"))?;
            ensure!(
                !project.contains('/') && !project.chars().any(char::is_control),
                "The loaded project name cannot be used as a path"
            );
            let existing = find_scene(live, &project, slot);
            let title = if let Some(name) = action["name"].as_str() {
                validate_name(name)?;
                ensure!(
                    !name.contains('/') && !name.contains('\\'),
                    "A scene name may not contain a path separator"
                );
                name.to_string()
            } else if let Some((_, title)) = existing {
                title
            } else if before.current == Some(slot) {
                before.scene_title.clone().unwrap_or_default()
            } else {
                String::new()
            };
            ensure!(!title.is_empty(), "A name is needed for an empty slot");
            ensure!(
                title.len() <= MAX_PRESET_BYTES,
                "The scene name is too long"
            );
            let file = format!("{slot:02}.{title}.scn");
            let preset_file = format!("presets/proj/{project}/{file}");
            ensure!(
                valid_preset_file(&preset_file),
                "The scene path is not valid"
            );
            let relative = format!("proj/{project}/{file}");
            ensure!(
                !live.writes_held(),
                "studiolive: writes are held until the mixer is confirmed"
            );
            let payload = wire::jm_store_preset(&preset_file)?;
            live.queue_frame("JM", &payload)?;
            (before, project, slot, file, title, relative, preset_file)
        };
        let deadline = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < deadline {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let acknowledged = now.stored > before.stored
                && now.last_stored.as_deref() == Some(preset_file.as_str());
            let loaded = now.loaded_scene_name.as_deref() == Some(relative.as_str());
            if acknowledged && loaded {
                let request = {
                    let guard = self.link.read().ok();
                    guard.as_ref().and_then(|guard| {
                        let live = guard.as_ref().filter(|live| !live.ended())?;
                        let resource = format!("Listpresets/proj/{project}");
                        let before_count = live
                            .library
                            .lock()
                            .ok()
                            .map(|library| library.read_count(&resource))
                            .unwrap_or(0);
                        let id = live.send_fr(&resource, "").ok()?;
                        Some((id, resource, before_count))
                    })
                };
                let mut refreshed = false;
                if let Some((id, resource, before_count)) = request {
                    let limit = Instant::now() + ANSWER_LIMIT;
                    while Instant::now() < limit {
                        sleep(Duration::from_millis(20)).await;
                        let now = self.library_view();
                        if !now.connected || now.generation != before.generation {
                            break;
                        }
                        let (pending, done, failed) = {
                            let guard = self.link.read().unwrap();
                            let Some(live) = guard.as_ref() else {
                                break;
                            };
                            let Ok(library) = live.library.lock() else {
                                break;
                            };
                            (
                                library.is_pending(id),
                                library.read_count(&resource) > before_count,
                                library.error.is_some(),
                            )
                        };
                        if !pending && done {
                            refreshed = true;
                            break;
                        }
                        if !pending && failed {
                            break;
                        }
                    }
                }
                if !refreshed {
                    if let Ok(guard) = self.link.read() {
                        if let Some(live) = guard.as_ref() {
                            if let Ok(mut library) = live.library.lock() {
                                library.record_stored(&project, slot, &file, &title);
                            }
                        }
                    }
                }
                return Ok(receipt(
                    "confirmed",
                    "Scene saved.",
                    self.library_inventory(),
                ));
            }
            if !check() {
                return Ok(receipt(
                    "uncertain",
                    "The session changed while the scene was saved.",
                    self.library_inventory(),
                ));
            }
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm the scene store in time.",
            self.library_inventory(),
        ))
    }

    /// Renames or deletes a stored scene. The file keeps its name when the
    /// title changes.
    async fn edit_library(
        &self,
        action: &Json,
        expected: &Json,
        check: Check<'_>,
    ) -> anyhow::Result<Json> {
        let new_title = action["name"].as_str().filter(|_| action["op"] == "rename");
        let (before, project, name) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .filter(|live| !live.ended())
                .ok_or_else(|| anyhow!("studiolive: not connected"))?;
            let before = View::of(live);
            ensure!(
                check() && before.json() == *expected,
                "The scenes changed. Look at the list and try again."
            );
            let project = before
                .project_dir
                .clone()
                .ok_or_else(|| anyhow!("No project is loaded on the mixer"))?;
            let (name, _) = action["slot"]
                .as_u64()
                .and_then(|slot| find_scene(live, &project, u32::try_from(slot).ok()?))
                .ok_or_else(|| anyhow!("That scene is not in the list. Refresh the list and try again."))?;
            let file = format!("presets/proj/{project}/{name}");
            ensure!(valid_preset_file(&file), "The scene path is not valid");
            ensure!(
                !live.writes_held(),
                "studiolive: writes are held until the mixer is confirmed"
            );
            if action["op"] == "delete" {
                live.send_fr(&format!("Dele{file}"), "")?;
            } else {
                let title = new_title.unwrap_or("");
                validate_name(title)?;
                live.send_fr(&format!("Rena{file}"), title)?;
            }
            (before, project, name)
        };
        let deadline = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < deadline && check() {
            sleep(Duration::from_millis(20)).await;
            let now = self.library_view();
            if !now.connected || now.generation != before.generation {
                break;
            }
            let message = match new_title {
                None if now.deleted > before.deleted => "Scene deleted.",
                Some(title) if now.renamed > before.renamed => {
                    let guard = self.link.read().unwrap();
                    let library = guard.as_ref().and_then(|live| live.library.lock().ok());
                    if let Some(mut library) = library {
                        library.record_renamed(&project, &name, title);
                    }
                    "Scene renamed."
                }
                _ => continue,
            };
            return Ok(receipt("confirmed", message, self.library_inventory()));
        }
        Ok(receipt(
            "uncertain",
            "The mixer did not confirm the change in time.",
            self.library_inventory(),
        ))
    }
}
