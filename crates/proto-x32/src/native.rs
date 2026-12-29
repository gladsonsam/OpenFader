//! X32/M32 native show and library operations, separate from local scenes.
//! OSC exposes dataset operations, not arbitrary desk-USB file access.
//! Unconfirmed sends never become readback; stale sessions cannot validate writes.

#[path = "native_tables.rs"]
mod tables;

mod archive;
pub(crate) mod current;
mod inventory;
mod scene_names;
mod showdump;

pub use archive::validate_archive;
pub(crate) use scene_names::{follow_scene_names, scene_slot_of, SceneNames};

use openfader_core::native_library::Check;
use openfader_transport::OscSession;
use rosc::OscType;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use crate::{X32Driver, QUERY_TIMEOUT};

/// Desk slot ranges (protocol reference v4.09-02; cue/snippet/scene tables in
/// show table, library tables in library table).
pub const SCENE_SLOTS: usize = 100;
pub const SNIPPET_SLOTS: usize = 100;
/// Cue inventory positions `cue/000..499` (show table tables).
pub const CUE_POSITIONS: usize = 500;
/// Library slots per bank, wire leaves `001..100`, dataset index 0..99.
pub const LIB_SLOTS: usize = 100;
/// The mixer cuts a longer scene name without a word. Taken for snippets,
/// cues and presets too.
const NAME_MAX_BYTES: usize = 16;
const NOTES_MAX: usize = 32;
/// Local archive schema tag. Desk USB images are NOT this format.
pub const ARCHIVE_SCHEMA: &str = "openfader-x32-native/1";

/// Bounded concurrency for inventory fan-out. The protocol warns that UDP
/// bursts over slow WiFi lose packets silently; keep this modest.
const FANOUT: usize = 8;
/// Per-leaf timeout inside bulk reads.
const LEAF_TIMEOUT: Duration = Duration::from_millis(700);
/// `/showdump` answers with many messages. They are collected for this long at most.
const SHOWDUMP_WINDOW: Duration = Duration::from_millis(1200);
/// The dump is over when nothing more came for this long. What it lacks is read alone.
const SHOWDUMP_QUIET: Duration = Duration::from_millis(300);
/// A copied entry's name can appear a moment after the desk accepts the copy.
const COPY_READBACK: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------------------
// state
// ---------------------------------------------------------------------------

/// One desk scene slot (wire `/-show/showfile/scene/NNN/`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeSceneSlot {
    pub slot: u8,
    pub name: String,
    pub notes: String,
    pub safes: u32,
    pub hasdata: bool,
}

/// One desk snippet slot (wire `/-show/showfile/snippet/NNN/`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeSnippetSlot {
    pub slot: u8,
    pub name: String,
    pub eventtyp: u32,
    pub channels: u32,
    pub auxbuses: u32,
    pub maingrps: u32,
    pub hasdata: bool,
}

/// One cue inventory position (wire `/-show/showfile/cue/NNN/`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeCueSlot {
    pub position: u16,
    pub numb: i32,
    pub name: String,
    pub skip: bool,
    pub scene: i32,
    pub snippet: i32,
    pub miditype: i32,
    pub midichan: i32,
    pub midipara1: i32,
    pub midipara2: i32,
}

/// One library slot (wire `/-libs/{ch,fx,r,mon}/NNN/`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeLibSlot {
    pub slot: u8,
    pub name: String,
    pub typ: i32,
    pub flags: u32,
    pub hasdata: bool,
}

/// Session-owned cache. `owner` is a `Weak<OscSession>` upgrade pin: a sync
/// view taken under a different (reconnected) session reports disconnected
/// rather than laundering stale slots. `Weak` upgrade (not a raw pointer
/// address) pins identity, so a freed session can never match a recycled
/// address. `generation` mirrors `revision` on every cache transition so the
/// generic Flutter guard (`generation` + `revision` + `connected`) stays
/// well-formed; `revision` remains the invalidation counter.
#[derive(Clone, Debug, Default)]
pub struct NativeState {
    owner: Option<Weak<OscSession>>,
    pub revision: u64,
    pub generation: u64,
    pub connected: bool,
    pub complete: bool,
    pub error: Option<String>,
    pub show_name: Option<String>,
    pub scenes: Vec<NativeSceneSlot>,
    pub snippets: Vec<NativeSnippetSlot>,
    pub cues: Vec<NativeCueSlot>,
    pub libs_supported: Option<bool>,
    pub lib_ch: Vec<NativeLibSlot>,
    pub lib_fx: Vec<NativeLibSlot>,
    pub lib_r: Vec<NativeLibSlot>,
    pub lib_mon: Vec<NativeLibSlot>,
}

impl NativeState {
    fn is_owner(&self, session: &Arc<OscSession>) -> bool {
        // `Weak` upgrade binds identity to the allocation, not the address:
        // a dropped session upgrades to `None` even if a new `Arc` later
        // reuses the same address (no pointer-`usize` ABA).
        self.owner
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|owned| Arc::ptr_eq(&owned, session))
            && self.connected
    }

    fn slot_json_scene(s: &NativeSceneSlot) -> Value {
        json!({"slot": s.slot, "name": s.name, "notes": s.notes,
               "safes": s.safes, "hasdata": s.hasdata})
    }

    fn slot_json_snippet(s: &NativeSnippetSlot) -> Value {
        json!({"slot": s.slot, "name": s.name, "eventtyp": s.eventtyp,
               "channels": s.channels, "auxbuses": s.auxbuses,
               "maingrps": s.maingrps, "hasdata": s.hasdata})
    }

    fn slot_json_cue(c: &NativeCueSlot) -> Value {
        json!({"position": c.position, "numb": c.numb, "name": c.name,
               "skip": c.skip, "scene": c.scene, "snippet": c.snippet,
               "miditype": c.miditype, "midichan": c.midichan,
               "midipara1": c.midipara1, "midipara2": c.midipara2})
    }

    fn slot_json_lib(s: &NativeLibSlot) -> Value {
        json!({"slot": s.slot, "name": s.name, "type": s.typ,
               "flags": s.flags, "hasdata": s.hasdata})
    }

    /// What the library pages show and offer: `banks` with their rows, ranges and
    /// actions, `copy_forms`, `archive`, `headers` and an optional `banks_note`. The
    /// pages know no mixer, so labels, questions and limits all come from here.
    ///
    /// Rows belong to the connection they were read on. After a reconnect the banks
    /// are empty and nothing can be changed until they are read again. An empty bank
    /// does not say that the mixer has none.
    ///
    /// `generation`, `capacity` and `slots` are the fields that every mixer with
    /// scenes of its own has.
    pub fn inventory_json(&self, session: Option<&Arc<OscSession>>) -> Value {
        let connected = session.is_some();
        let owned = session.is_some_and(|s| self.is_owner(s));
        let mut operations = vec!["inspect", "refresh"];
        if owned && self.complete {
            operations.extend([
                "scene_save",
                "scene_recall",
                "scene_rename",
                "scene_delete",
                "scene_copy",
                "snippet_save",
                "snippet_recall",
                "snippet_rename",
                "snippet_delete",
                "cue_add",
                "export_archive",
                "import_archive",
                "inspect_archive",
            ]);
        }
        if owned && self.complete && self.libs_supported == Some(true) {
            operations.extend([
                "lib_save",
                "lib_recall",
                "lib_rename",
                "lib_delete",
                "libchan_copy",
                "libfx_copy",
                "librout_copy",
                "libmon_copy",
            ]);
        }
        let mut scene_slots: Vec<Value> = if owned {
            let mut rows: Vec<Value> = self
                .scenes
                .iter()
                .filter(|s| s.hasdata || !s.name.is_empty())
                .map(|s| json!({"slot": s.slot, "name": s.name}))
                .collect();
            rows.sort_by(|a, b| a["slot"].as_u64().cmp(&b["slot"].as_u64()));
            rows
        } else {
            Vec::new()
        };
        // Deduplicate defensively: the cache is slot-keyed, but the generic
        // guard requires unique `slot` ids, so first-wins keeps it honest.
        {
            let mut seen = std::collections::HashSet::new();
            scene_slots.retain(|row| row["slot"].as_u64().is_some_and(|slot| seen.insert(slot)));
        }
        json!({
            "authority": "mixer",
            "provider": "x32",
            "label": "X32 native show + libraries",
            "connected": connected,
            "generation": self.generation,
            "revision": self.revision,
            "complete": owned && self.complete,
            "error": if owned { self.error.clone() } else { None },
            "refresh_title": "Read show + libraries?",
            "refresh_description": "Read the scene, snippet and cue inventory and library names from the mixer.",
            "headers": if owned { self.show_name.clone().filter(|n| !n.is_empty()).map(|n| vec![format!("Desk show: {n}")]).unwrap_or_default() } else { Vec::new() },
            "capacity": SCENE_SLOTS,
            "name_max_bytes": NAME_MAX_BYTES,
            "slots": scene_slots,
            "bank_capacity": {"scenes": SCENE_SLOTS, "snippets": SNIPPET_SLOTS,
                         "cues": CUE_POSITIONS, "libs_each": LIB_SLOTS},
            "operations": operations,
            "banks": Self::bank_descriptors(self, owned),
            "copy_forms": Self::copy_form_descriptors(self, owned),
            "archive": Self::archive_descriptor(self, owned),
            "banks_note": Self::banks_note(self, owned),
            "scenes": if owned { self.scenes.iter().map(Self::slot_json_scene).collect::<Vec<_>>() } else { vec![] },
            "snippets": if owned { self.snippets.iter().map(Self::slot_json_snippet).collect::<Vec<_>>() } else { vec![] },
            "cues": if owned { self.cues.iter().map(Self::slot_json_cue).collect::<Vec<_>>() } else { vec![] },
            "libs_supported": if owned { self.libs_supported } else { None },
            "libs": {
                "ch": if owned { self.lib_ch.iter().map(Self::slot_json_lib).collect::<Vec<_>>() } else { vec![] },
                "fx": if owned { self.lib_fx.iter().map(Self::slot_json_lib).collect::<Vec<_>>() } else { vec![] },
                "r": if owned { self.lib_r.iter().map(Self::slot_json_lib).collect::<Vec<_>>() } else { vec![] },
                "mon": if owned { self.lib_mon.iter().map(Self::slot_json_lib).collect::<Vec<_>>() } else { vec![] },
            },
            "limitations": LIMITATIONS,
        })
    }

    /// Generic renderer descriptors. Only emitted for an owned, complete
    /// cache (the same gate as the mutating operations); otherwise the
    /// generic side sees empty banks and hides the section.
    fn bank_descriptors(state: &NativeState, owned: bool) -> Vec<Value> {
        if !(owned && state.complete) {
            return Vec::new();
        }
        let mut scenes: Vec<Value> = state
            .scenes
            .iter()
            .map(|s| json!({"slot": s.slot, "name": s.name}))
            .collect();
        scenes.sort_by(|a, b| a["slot"].as_u64().cmp(&b["slot"].as_u64()));
        let mut snippets: Vec<Value> = state
            .snippets
            .iter()
            .map(|s| json!({"slot": s.slot, "name": s.name}))
            .collect();
        snippets.sort_by(|a, b| a["slot"].as_u64().cmp(&b["slot"].as_u64()));
        let mut cues: Vec<Value> = state
            .cues
            .iter()
            .map(|c| json!({"position": c.position, "number": c.numb, "name": c.name}))
            .collect();
        cues.sort_by(|a, b| a["position"].as_u64().cmp(&b["position"].as_u64()));
        let mut banks = vec![
            json!({
                "id": "scenes", "title": "Desk scenes", "row_key": "slot",
                "slot_min": 0, "slot_max": 99, "rows": scenes,
                "save": {"op": "scene_save", "prompt_title": "Save desk scene"},
                "recall": {"op": "scene_recall", "confirm_title": "Recall desk scene?",
                           "confirm_message": "Recall scene {slot} on the desk. This changes live mixer settings."},
                "rename": {"op": "scene_rename", "prompt_title": "Rename desk scene"},
                "delete": {"op": "scene_delete", "confirm_title": "Delete desk scene?",
                           "confirm_message": "Delete scene {slot} on the desk. This cannot be undone."},
            }),
            json!({
                "id": "snippets", "title": "Desk snippets", "row_key": "slot",
                "slot_min": 0, "slot_max": 99, "rows": snippets,
                "save": {"op": "snippet_save", "prompt_title": "Save desk snippet"},
                "recall": {"op": "snippet_recall", "confirm_title": "Recall desk snippet?",
                           "confirm_message": "Recall snippet {slot} on the desk. This changes live mixer settings."},
                "rename": {"op": "snippet_rename", "prompt_title": "Rename desk snippet"},
                "delete": {"op": "snippet_delete", "confirm_title": "Delete desk snippet?",
                           "confirm_message": "Delete snippet {slot} on the desk. This cannot be undone."},
            }),
            json!({
                "id": "cues", "title": "Desk cues", "row_key": "position",
                "slot_min": 100, "slot_max": 50099, "rows": cues,
                "add": {"op": "cue_add", "prompt_title": "Add cue", "number_arg": "number"},
            }),
        ];
        if state.libs_supported == Some(true) {
            for (bank, title) in [
                ("ch", "Channel presets"),
                ("fx", "FX presets"),
                ("r", "Routing presets"),
                ("mon", "Monitor presets"),
            ] {
                let slots = match bank {
                    "ch" => &state.lib_ch,
                    "fx" => &state.lib_fx,
                    "r" => &state.lib_r,
                    _ => &state.lib_mon,
                };
                let mut rows: Vec<Value> = slots
                    .iter()
                    .map(|s| json!({"slot": s.slot, "name": s.name}))
                    .collect();
                rows.sort_by(|a, b| a["slot"].as_u64().cmp(&b["slot"].as_u64()));
                let mut descriptor = json!({
                    "id": format!("libs-{bank}"), "title": title, "bank": bank,
                    "row_key": "slot", "slot_min": 1, "slot_max": 100, "rows": rows,
                    "save": {"op": "lib_save", "prompt_title": format!("Save {bank} preset")},
                    "recall": {"op": "lib_recall", "confirm_title": "Recall library preset?",
                               "confirm_message": format!("Recall {bank} {{slot}} on the desk. This changes live mixer settings.")},
                    "rename": {"op": "lib_rename", "prompt_title": format!("Rename {bank} preset")},
                    "delete": {"op": "lib_delete", "confirm_title": "Delete library preset?",
                               "confirm_message": format!("Delete {bank} {{slot}} on the desk. This cannot be undone.")},
                });
                // These presets belong to one strip or effect, which has to be named.
                let targets: Vec<Value> = preset_targets(bank)
                    .into_iter()
                    .enumerate()
                    .map(|(value, label)| json!({"value": value, "label": label}))
                    .collect();
                if !targets.is_empty() {
                    descriptor["targets"] = json!(targets);
                    descriptor["save"]["target_arg"] = json!("from");
                    descriptor["recall"]["target_arg"] = json!("target");
                    descriptor["recall"]["confirm_title"] = json!("Recall “{name}” to {target}?");
                    descriptor["recall"]["confirm_message"] =
                        json!("This replaces the settings of {target}.");
                }
                banks.push(descriptor);
            }
        }
        banks
    }

    fn copy_form_descriptors(state: &NativeState, owned: bool) -> Vec<Value> {
        let form = |id: &str, title: &str, from: &str, to: &str, min: i64, max: i64,
                    bank: &str, confirm: &str| {
            json!({
                "id": id, "op": id,
                "title": title, "submit_label": "Copy",
                "fields": [
                    {"key": "src", "label": from, "min": min, "max": max},
                    {"key": "dst", "label": to, "min": min, "max": max},
                ],
                "destination": {
                    "field": "dst", "bank": bank, "offset": 0,
                    "confirm_title": confirm,
                    "confirm_message": "What is stored there is lost.",
                },
            })
        };
        let mut forms = Vec::new();
        if owned && state.complete {
            forms.push(form(
                "scene_copy",
                "Copy scene",
                "From scene",
                "To scene",
                0,
                99,
                "scenes",
                "Replace scene {slot}?",
            ));
        }
        if owned && state.complete && state.libs_supported == Some(true) {
            for (op, title, bank) in [
                ("libchan_copy", "Copy channel preset", "libs-ch"),
                ("libfx_copy", "Copy FX preset", "libs-fx"),
                ("librout_copy", "Copy routing preset", "libs-r"),
                ("libmon_copy", "Copy monitor preset", "libs-mon"),
            ] {
                forms.push(form(
                    op,
                    title,
                    "From preset",
                    "To preset",
                    1,
                    100,
                    bank,
                    "Replace preset {slot}?",
                ));
            }
        }
        forms
    }

    /// Local archive descriptor. Archives are OpenFader-side JSON copies of
    /// observed node text, never desk USB images.
    fn archive_descriptor(state: &NativeState, owned: bool) -> Value {
        if !(owned && state.complete) {
            return Value::Null;
        }
        let _ = state;
        json!({
            "export_op": "export_archive", "inspect_op": "inspect_archive",
            "import_op": "import_archive",
            "import_confirm_title": "Import archive to mixer?",
            "import_confirm_message": "The values in the file replace those on the mixer.",
            "kinds": [
                {"id": "scene", "label": "current mix"},
                {"id": "routing", "label": "Routing archive"},
            ],
        })
    }

    fn banks_note(state: &NativeState, owned: bool) -> Value {
        if owned && state.complete && state.libs_supported != Some(true) {
            json!("Library presets unavailable: the desk did not answer library queries.")
        } else {
            Value::Null
        }
    }
}

// An empty name does not prove that a slot is empty. The protocol cannot copy snippets, recall
// or delete cues, or move files on the USB drive of the mixer.
const LIMITATIONS: &str = "These entries are stored on the mixer, not in the OpenFader library. Files saved here are OpenFader files, not mixer USB files. Refresh before you change an entry.";

// ---------------------------------------------------------------------------
// wire helpers
// ---------------------------------------------------------------------------

async fn read_string(session: &Arc<OscSession>, path: &str) -> anyhow::Result<String> {
    let reply = session.query_timeout(path, LEAF_TIMEOUT).await?;
    match reply.args.as_slice() {
        [OscType::String(s)] => Ok(s.clone()),
        other => anyhow::bail!("x32 native: {path} returned unexpected shape {other:?}"),
    }
}

async fn read_int(session: &Arc<OscSession>, path: &str) -> anyhow::Result<i32> {
    let reply = session.query_timeout(path, LEAF_TIMEOUT).await?;
    match reply.args.as_slice() {
        [OscType::Int(v)] => Ok(*v),
        other => anyhow::bail!("x32 native: {path} returned unexpected shape {other:?}"),
    }
}

/// Correlated dataset status: the desk answers `/save` (etc.) addressed as
/// the operation with `,si <type> <1|0>`. Address, type echo and status bit
/// must all match the request; anything else (including silence) is an
/// error, never a success.
fn check_status(reply: &rosc::OscMessage, op: &str, dataset: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        reply.addr == format!("/{op}"),
        "x32 native: {op} reply addressed {} (expected /{op})",
        reply.addr
    );
    match reply.args.as_slice() {
        [OscType::String(echo), OscType::Int(1)] if echo == dataset => Ok(()),
        [OscType::String(echo), OscType::Int(0)] if echo == dataset => {
            anyhow::bail!("x32 native: desk refused {op} {dataset}")
        }
        other => anyhow::bail!("x32 native: {op} {dataset} unexpected reply {other:?}"),
    }
}

async fn dataset_op(
    session: &Arc<OscSession>,
    op: &str,
    args: Vec<OscType>,
    dataset: &str,
    check: Check<'_>,
) -> anyhow::Result<()> {
    anyhow::ensure!(check(), "x32 native: session changed before dispatch");
    let reply = session
        .query_with_args_timeout(&format!("/{op}"), args, QUERY_TIMEOUT, |_| true)
        .await?;
    anyhow::ensure!(check(), "x32 native: session changed during dispatch");
    check_status(&reply, op, dataset)
}

/// Bounded-concurrency fan-out over owned items (no extra executor deps).
async fn fan_out_simple<T, O, F, Fut>(items: Vec<T>, make: F) -> Vec<O>
where
    T: Send + 'static,
    O: Send + 'static,
    F: Fn(T) -> Fut + Send + Sync,
    Fut: std::future::Future<Output = O> + Send + 'static,
{
    let mut out = Vec::with_capacity(items.len());
    let mut queue: std::collections::VecDeque<T> = items.into();
    while !queue.is_empty() {
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..FANOUT {
            if let Some(item) = queue.pop_front() {
                set.spawn(make(item));
            } else {
                break;
            }
        }
        while let Some(joined) = set.join_next().await {
            if let Ok(value) = joined {
                out.push(value);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// validation (forbid unknown addresses/types/ranges before any write)
// ---------------------------------------------------------------------------

fn scene_slot(slot: i64) -> anyhow::Result<u8> {
    anyhow::ensure!(
        (0..100).contains(&slot),
        "x32 native: scene slot must be 0..99"
    );
    Ok(slot as u8)
}

fn snippet_slot(slot: i64) -> anyhow::Result<u8> {
    anyhow::ensure!(
        (0..100).contains(&slot),
        "x32 native: snippet slot must be 0..99"
    );
    Ok(slot as u8)
}

fn lib_bank(bank: &str) -> anyhow::Result<&'static str> {
    match bank {
        "ch" => Ok("ch"),
        "fx" => Ok("fx"),
        "r" => Ok("r"),
        "mon" => Ok("mon"),
        _ => anyhow::bail!("x32 native: unknown library bank {bank:?} (ch|fx|r|mon)"),
    }
}

/// Library slots are 1..100 on the wire leaves; wire dataset positions count from 0.
fn lib_slot(slot: i64) -> anyhow::Result<u8> {
    anyhow::ensure!(
        (1..=100).contains(&slot),
        "x32 native: library slot must be 1..100"
    );
    Ok(slot as u8)
}

fn dataset_of(bank: &str) -> &'static str {
    match bank {
        "ch" => "libchan",
        "fx" => "libfx",
        "r" => "librout",
        "mon" => "libmon",
        _ => "libchan",
    }
}

/// What a preset of this bank can be saved from and loaded to, in the order of
/// the mixer. Empty for a bank that belongs to the whole mixer.
fn preset_targets(bank: &str) -> Vec<String> {
    let numbered = |label: &str, count: usize| -> Vec<String> {
        (1..=count).map(|n| format!("{label} {n}")).collect()
    };
    match bank {
        "ch" => [numbered("Ch", 32), numbered("Aux", 8)].concat(),
        "fx" => numbered("FX", 8),
        _ => vec![],
    }
}

/// The strip or effect of a preset. There is no default: a wrong one is
/// overwritten.
fn preset_target(action: &Value, key: &str, bank: &str) -> anyhow::Result<i32> {
    let count = preset_targets(bank).len() as i64;
    let target = action[key]
        .as_i64()
        .filter(|target| (0..count).contains(target))
        .ok_or_else(|| anyhow::anyhow!("Choose the channel or effect for this preset"))?;
    Ok(target as i32)
}

fn validate_name(name: &str, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.trim().is_empty(), "{what} needs a name");
    anyhow::ensure!(
        name.trim() == name,
        "{what} name cannot start or end with spaces"
    );
    anyhow::ensure!(
        name.bytes()
            .all(|b| (0x20..=0x7e).contains(&b) && b != b'"'),
        "{what} name can use only plain text without accents or double quotes"
    );
    anyhow::ensure!(
        name.len() <= NAME_MAX_BYTES,
        "{what} name is limited to {NAME_MAX_BYTES} characters on this mixer"
    );
    Ok(())
}

fn validate_notes(notes: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        notes
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b) && b != b'"'),
        "Notes can use only plain text without accents or double quotes"
    );
    anyhow::ensure!(
        notes.len() <= NOTES_MAX,
        "Notes are limited to {NOTES_MAX} characters on this mixer"
    );
    Ok(())
}

/// Cue number `xxx.x.x` packed as an int (100 = 1.0.0, 50000 = 500.0.0).
fn cue_number(n: i64) -> anyhow::Result<i32> {
    anyhow::ensure!(
        (100..=50099).contains(&n),
        "x32 native: cue number out of range"
    );
    let major = n / 100;
    anyhow::ensure!(
        (1..=500).contains(&major),
        "x32 native: cue major out of range"
    );
    Ok(n as i32)
}

/// Validated scene/snippet slot from an action, with its library key.
fn named_slot(dataset: &str, action: &Value) -> anyhow::Result<(i64, &'static str)> {
    let slot = action_i64(action, "slot")?;
    Ok(match dataset {
        "scene" => (scene_slot(slot)? as i64, "scenes"),
        _ => (snippet_slot(slot)? as i64, "snippets"),
    })
}

fn action_i64(action: &Value, key: &str) -> anyhow::Result<i64> {
    action[key]
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("x32 native: missing integer {key:?}"))
}

fn action_str<'a>(action: &'a Value, key: &str) -> anyhow::Result<&'a str> {
    action[key]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("x32 native: missing string {key:?}"))
}

// ---------------------------------------------------------------------------
// X32Driver inherent API (no new struct fields needed; state is passed in)
// ---------------------------------------------------------------------------

impl X32Driver {
    /// Lock-local inventory view for `MixerDriver::native_library`.
    pub fn native_inventory_with(&self, state: &NativeState) -> Value {
        state.inventory_json(self.session().ok().as_ref())
    }

    /// Poison-safe inventory view for receipts: a poisoned lock reads as
    /// `Null` (unavailable) rather than panicking or serving stale slots.
    fn inventory_or_null(&self, state: &Mutex<NativeState>) -> Value {
        match state.lock() {
            Ok(cache) => cache.inventory_json(self.session().ok().as_ref()),
            Err(_) => Value::Null,
        }
    }

    /// Stored scenes for `MixerDriver::native_snapshots`, in the order of their
    /// slots. They are read after connecting and do not wait for the library.
    pub fn native_snapshots(&self) -> openfader_core::NativeSnapshots {
        let Ok(session) = self.session() else {
            return openfader_core::NativeSnapshots::default();
        };
        self.scene_names.lock().unwrap().view(&session)
    }

    /// Guarded native operation dispatch. `expected` must equal the current
    /// inventory view (session/identity aware); every mutating op re-reads
    /// its target leaf first, correlates the desk status reply, then
    /// read-backs where the desk offers readback, and invalidates the cache
    /// on any uncertainty. `Err` is pre-mutation rejection; once bytes may
    /// have left, an uncertain receipt is returned instead of retrying.
    pub async fn native_action_with(
        &self,
        state: &Mutex<NativeState>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let session = self.session()?;
        let valid = || {
            check()
                && state
                    .lock()
                    .map(|cache| {
                        cache.is_owner(&session)
                            && &cache.inventory_json(Some(&session)) == expected
                    })
                    .unwrap_or(false)
        };
        let op = action["op"].as_str().unwrap_or("");
        // Refresh bootstraps an unowned cache (first refresh after connect):
        // ownership is the *result* of a refresh, so entry only requires the
        // engine-verified inventory to still match under a live session.
        // Every other op additionally requires ownership (see `valid`).
        if op == "refresh" {
            anyhow::ensure!(
                check() && &self.inventory_or_null(state) == expected,
                "x32 native: session or inventory changed; nothing dispatched"
            );
            match self.native_refresh_into(state, check).await {
                Ok(inventory) => {
                    let complete = inventory["complete"] == true;
                    let message = if complete {
                        "Native show + library inventory read from the mixer.".to_string()
                    } else {
                        inventory["error"]
                            .as_str()
                            .unwrap_or("Native inventory incomplete; observed rows are partial.")
                            .to_string()
                    };
                    return Ok(openfader_core::native_library::receipt(
                        if complete { "confirmed" } else { "uncertain" },
                        message,
                        inventory,
                    ));
                }
                Err(error) => {
                    if let Ok(mut cache) = state.lock() {
                        cache.revision += 1;
                        cache.generation = cache.revision;
                        cache.complete = false;
                        cache.error = Some(format!("{error:#}"));
                    }
                    return Ok(openfader_core::native_library::receipt(
                        "uncertain",
                        format!("Refresh incomplete; retry before operating: {error:#}"),
                        self.inventory_or_null(state),
                    ));
                }
            }
        }
        if op == "inspect_archive" {
            let archive = action
                .get("archive")
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("x32 native: missing archive"))?;
            validate_archive(&archive)?;
            anyhow::ensure!(valid(), "x32 native: session changed during inspection");
            return Ok(openfader_core::native_library::receipt(
                "confirmed",
                "Archive validated locally. No mixer write or recall was performed.",
                expected.clone(),
            ));
        }
        if op == "export_archive" {
            return self
                .export_archive_into(&session, state, action, expected, check)
                .await;
        }
        if op == "import_archive" {
            return self
                .import_archive_into(&session, state, action, expected, check)
                .await;
        }
        // Mutating dataset ops below: hold the shared write lane across the
        // whole pre-read/dispatch/readback sequence so no other client
        // interleaves mid-operation.
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        anyhow::ensure!(
            valid(),
            "x32 native: session or inventory changed; nothing dispatched"
        );
        let mut dispatched = false;
        let receipt = match op {
            "scene_save" => {
                self.op_scene_save(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "scene_recall" => {
                self.op_recall(&session, "scene", action, expected, check, &mut dispatched)
                    .await
            }
            "scene_rename" => {
                self.op_rename(&session, "scene", action, expected, check, &mut dispatched)
                    .await
            }
            "scene_delete" => {
                self.op_delete(&session, "scene", action, expected, check, &mut dispatched)
                    .await
            }
            "snippet_save" => {
                self.op_snippet_save(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "snippet_recall" => {
                self.op_recall(
                    &session,
                    "snippet",
                    action,
                    expected,
                    check,
                    &mut dispatched,
                )
                .await
            }
            "snippet_rename" => {
                self.op_rename(
                    &session,
                    "snippet",
                    action,
                    expected,
                    check,
                    &mut dispatched,
                )
                .await
            }
            "snippet_delete" => {
                self.op_delete(
                    &session,
                    "snippet",
                    action,
                    expected,
                    check,
                    &mut dispatched,
                )
                .await
            }
            "cue_add" => {
                self.op_cue_add(&session, action, check, &mut dispatched)
                    .await
            }
            "lib_save" => {
                self.op_lib_save(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "lib_recall" => {
                self.op_lib_recall(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "lib_rename" => {
                self.op_lib_rename(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "lib_delete" => {
                self.op_lib_delete(&session, action, expected, check, &mut dispatched)
                    .await
            }
            "scene_copy" | "libchan_copy" | "libfx_copy" | "librout_copy" | "libmon_copy" => {
                self.op_copy(&session, op, action, expected, check, &mut dispatched)
                    .await
            }
            _ => anyhow::bail!("x32 native: unsupported operation {op:?}"),
        };
        // A recall leaves the library as it is, and one changed entry is read
        // again. After anything else, and after an uncertain outcome, the next
        // refresh reads all of it. Rejections leave the cache untouched.
        let confirmed = matches!(receipt, Ok(("confirmed", _)));
        let kept = confirmed
            && (matches!(op, "scene_recall" | "snippet_recall" | "lib_recall")
                || self.reread_entry(&session, state, op, action).await);
        if dispatched {
            // The mixer may not report what was asked for from here.
            let key = if op == "scene_copy" { "dst" } else { "slot" };
            let slot = action[key].as_u64().and_then(|slot| u8::try_from(slot).ok());
            if let Some(slot) = slot.filter(|_| op.starts_with("scene_")) {
                self.scene_names.lock().unwrap().read_again([slot]);
            }
            if let Ok(mut cache) = state.lock() {
                cache.revision += 1;
                cache.generation = cache.revision;
                cache.complete &= kept;
            }
        }
        match receipt {
            Ok((status, message)) => Ok(openfader_core::native_library::receipt(
                status,
                message,
                self.inventory_or_null(state),
            )),
            Err(error) if dispatched => Ok(openfader_core::native_library::receipt(
                "uncertain",
                format!("{error:#}. Refresh before retrying."),
                self.inventory_or_null(state),
            )),
            Err(error) => Err(error),
        }
    }
}

// ---------------------------------------------------------------------------
// dataset operations (each: validate -> pre-read -> dispatch -> correlate)
// ---------------------------------------------------------------------------

impl X32Driver {
    async fn op_scene_save(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let slot = scene_slot(action_i64(action, "slot")?)?;
        let name = action_str(action, "name")?;
        let notes = action.get("notes").and_then(Value::as_str).unwrap_or("");
        validate_name(name, "Scene")?;
        validate_notes(notes)?;
        let prior: Option<String> = expected["scenes"]
            .as_array()
            .and_then(|slots| slots.iter().find(|s| s["slot"] == slot))
            .and_then(|s| s["name"].as_str())
            .map(str::to_string);
        let live = read_string(session, &format!("/-show/showfile/scene/{slot:03}/name")).await?;
        if let Some(prior) = prior {
            // Saving over a listed slot must see the inventoried name;
            // saving to an unlisted (empty) slot accepts any live value.
            anyhow::ensure!(
                live == prior,
                "x32 native: scene name changed; refresh first"
            );
        }
        anyhow::ensure!(check(), "x32 native: session changed");
        *dispatched = true;
        self.position_ear
            .tell(current::News::Saving(Instant::now(), slot));
        dataset_op(
            session,
            "save",
            vec![
                OscType::String("scene".into()),
                OscType::Int(i32::from(slot)),
                OscType::String(name.into()),
                OscType::String(notes.into()),
            ],
            "scene",
            check,
        )
        .await?;
        // The name is what tells. `hasdata` is not reliable on every firmware.
        match read_string(session, &format!("/-show/showfile/scene/{slot:03}/name")).await {
            Ok(actual) if actual == name => Ok((
                "confirmed",
                format!("Scene {slot:03} save accepted and its name reads back."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: scene {slot:03} name reads back {actual:?}, save unverified"
            ),
            Err(error) => {
                anyhow::bail!("x32 native: scene {slot:03} saved but name unreadable: {error:#}")
            }
        }
    }

    async fn op_recall(
        &self,
        session: &Arc<OscSession>,
        dataset: &str,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let slot = action_i64(action, "slot")?;
        let (key, leaf) = match dataset {
            "scene" => ("scenes", scene_slot(slot)? as i64),
            _ => ("snippets", snippet_slot(slot)? as i64),
        };
        let known = expected[key]
            .as_array()
            .is_some_and(|slots| slots.iter().any(|s| s["slot"] == leaf));
        anyhow::ensure!(known, "x32 native: refresh {key} first");
        *dispatched = true;
        let sent = Instant::now();
        dataset_op(
            session,
            "load",
            vec![OscType::String(dataset.into()), OscType::Int(leaf as i32)],
            dataset,
            check,
        )
        .await?;
        if dataset == "scene" {
            self.position_ear
                .tell(current::News::Loaded(sent, leaf as u8));
        }
        Ok((
            "confirmed",
            format!("The mixer accepted the recall of {dataset} {leaf}."),
        ))
    }

    /// Live name leaf of a known slot whose name still matches `expected`.
    async fn ensure_live_name(
        session: &Arc<OscSession>,
        dataset: &str,
        key: &str,
        slot: i64,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<String> {
        let prior: String = expected[key]
            .as_array()
            .and_then(|slots| slots.iter().find(|s| s["slot"] == slot))
            .and_then(|s| s["name"].as_str())
            .ok_or_else(|| anyhow::anyhow!("x32 native: refresh {key} first"))?
            .to_string();
        let leaf = format!("/-show/showfile/{dataset}/{slot:03}/name");
        let live = read_string(session, &leaf).await?;
        anyhow::ensure!(live == prior, "x32 native: name changed; refresh first");
        anyhow::ensure!(check(), "x32 native: session changed");
        Ok(leaf)
    }

    async fn op_rename(
        &self,
        session: &Arc<OscSession>,
        dataset: &str,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let (slot, key) = named_slot(dataset, action)?;
        let new_name = action_str(action, "name")?;
        let what = if dataset == "scene" { "Scene" } else { "Snippet" };
        validate_name(new_name, what)?;
        let leaf = Self::ensure_live_name(session, dataset, key, slot, expected, check).await?;
        *dispatched = true;
        let reply = session
            .query_with_args_timeout(
                "/rename",
                vec![
                    OscType::String(dataset.into()),
                    OscType::Int(slot as i32),
                    OscType::String(new_name.into()),
                ],
                QUERY_TIMEOUT,
                |_| true,
            )
            .await?;
        anyhow::ensure!(check(), "x32 native: session changed during dispatch");
        check_status(&reply, "rename", dataset)?;
        match read_string(session, &leaf).await {
            Ok(actual) if actual == new_name => Ok((
                "confirmed",
                format!("{dataset} {slot} rename read back from the mixer."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: {dataset} {slot} name reads back {actual:?}, rename unverified"
            ),
            Err(error) => anyhow::bail!("x32 native: rename sent but unreadable: {error:#}"),
        }
    }

    async fn op_delete(
        &self,
        session: &Arc<OscSession>,
        dataset: &str,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let (slot, key) = named_slot(dataset, action)?;
        let leaf = Self::ensure_live_name(session, dataset, key, slot, expected, check).await?;
        *dispatched = true;
        dataset_op(
            session,
            "delete",
            vec![OscType::String(dataset.into()), OscType::Int(slot as i32)],
            dataset,
            check,
        )
        .await?;
        match read_string(session, &leaf).await {
            Ok(actual) if actual.is_empty() || actual == "-" => Ok((
                "confirmed",
                format!("{dataset} {slot} delete accepted and its name is cleared."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: {dataset} {slot} name still reads back {actual:?} after delete"
            ),
            Err(_) => Ok((
                "uncertain",
                format!("{dataset} {slot} delete accepted; slot unreadable afterwards."),
            )),
        }
    }

    async fn op_snippet_save(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let slot = snippet_slot(action_i64(action, "slot")?)?;
        let name = action_str(action, "name")?;
        validate_name(name, "Snippet")?;
        let prior: Option<String> = expected["snippets"]
            .as_array()
            .and_then(|slots| slots.iter().find(|s| s["slot"] == slot))
            .and_then(|s| s["name"].as_str())
            .map(str::to_string);
        // Snippet filters live on the slot leaves; the desk saves the
        // current mix filtered by them. Optional caller filters are written
        // first (validated ranges), verified, then saved.
        let base = format!("/-show/showfile/snippet/{slot:03}");
        let mut staged = Vec::new();
        for (leaf, max) in [
            ("eventtyp", 0x1FF_FFFF_i64),
            ("channels", i64::from(u32::MAX)),
            ("auxbuses", i64::from(u32::MAX)),
            ("maingrps", 0xFFFF_i64),
        ] {
            if let Some(v) = action.get(leaf).and_then(Value::as_i64) {
                anyhow::ensure!(
                    (0..=max).contains(&v),
                    "x32 native: snippet {leaf} out of range"
                );
                staged.push((leaf, v as i32));
            }
        }
        let live = read_string(session, &format!("{base}/name")).await?;
        if let Some(prior) = prior {
            anyhow::ensure!(
                live == prior,
                "x32 native: snippet name changed; refresh first"
            );
        }
        *dispatched = true;
        for (leaf, value) in &staged {
            session
                .send(&format!("{base}/{leaf}"), vec![OscType::Int(*value)])
                .await?;
            let reply = session
                .query_written(
                    &format!("{base}/{leaf}"),
                    LEAF_TIMEOUT,
                    &|reply: &rosc::OscMessage| reply.args == [OscType::Int(*value)],
                )
                .await?;
            anyhow::ensure!(
                reply.args == [OscType::Int(*value)],
                "x32 native: snippet filter {leaf} did not read back; save not dispatched"
            );
            anyhow::ensure!(check(), "x32 native: session changed");
        }
        *dispatched = true;
        dataset_op(
            session,
            "save",
            vec![
                OscType::String("snippet".into()),
                OscType::Int(i32::from(slot)),
                OscType::String(name.into()),
            ],
            "snippet",
            check,
        )
        .await?;
        match read_string(session, &format!("{base}/name")).await {
            Ok(actual) if actual == name => Ok((
                "confirmed",
                format!("Snippet {slot:03} save accepted and its name reads back."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: snippet {slot:03} name reads back {actual:?}, save unverified"
            ),
            Err(error) => anyhow::bail!("x32 native: snippet saved but unreadable: {error:#}"),
        }
    }

    async fn op_cue_add(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let number = cue_number(action_i64(action, "number")?)?;
        let name = action_str(action, "name")?;
        validate_name(name, "Cue")?;
        *dispatched = true;
        dataset_op(
            session,
            "add",
            vec![
                OscType::String("cue".into()),
                OscType::Int(number),
                OscType::String(name.into()),
            ],
            "cue",
            check,
        )
        .await?;
        Ok((
            "confirmed",
            "Cue add accepted. The positions of other cues can shift; refresh to see the list."
                .to_string(),
        ))
    }

    fn expected_lib<'a>(
        &self,
        expected: &'a Value,
        bank: &str,
        slot: u8,
    ) -> anyhow::Result<&'a Value> {
        expected["libs"][bank]
            .as_array()
            .and_then(|slots| slots.iter().find(|s| s["slot"] == slot))
            .ok_or_else(|| anyhow::anyhow!("x32 native: refresh libraries first"))
    }

    /// Live name leaf of a listed library slot whose name still matches
    /// `expected`.
    async fn ensure_live_lib_name(
        &self,
        session: &Arc<OscSession>,
        expected: &Value,
        bank: &str,
        slot: u8,
        check: Check<'_>,
    ) -> anyhow::Result<String> {
        let prior = self.expected_lib(expected, bank, slot)?;
        let prior_name = prior["name"].as_str().unwrap_or("");
        let leaf = format!("/-libs/{bank}/{slot:03}/name");
        let live = read_string(session, &leaf).await?;
        anyhow::ensure!(
            live == prior_name,
            "x32 native: library name changed; refresh first"
        );
        anyhow::ensure!(check(), "x32 native: session changed");
        Ok(leaf)
    }

    async fn op_lib_save(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let bank = lib_bank(action_str(action, "bank")?)?;
        let slot = lib_slot(action_i64(action, "slot")?)?;
        let dataset = dataset_of(bank);
        let name = action_str(action, "name")?;
        validate_name(name, "Preset")?;
        // Saving to an unlisted (empty) library slot is the normal case:
        // only a listed slot must still show its inventoried name.
        let prior_name: &str = self
            .expected_lib(expected, bank, slot)
            .ok()
            .and_then(|prior| prior["name"].as_str())
            .unwrap_or("");
        let leaf = format!("/-libs/{bank}/{slot:03}/name");
        let live = read_string(session, &leaf).await?;
        if !prior_name.is_empty() {
            anyhow::ensure!(
                live == prior_name,
                "x32 native: library name changed; refresh first"
            );
        }
        anyhow::ensure!(check(), "x32 native: session changed");
        let mut args = vec![
            OscType::String(dataset.into()),
            OscType::Int(i32::from(slot - 1)),
            OscType::String(name.into()),
        ];
        if matches!(bank, "ch" | "fx") {
            args.push(OscType::Int(preset_target(action, "from", bank)?));
        }
        *dispatched = true;
        dataset_op(session, "save", args, dataset, check).await?;
        match read_string(session, &leaf).await {
            Ok(actual) if actual == name => Ok((
                "confirmed",
                format!("Preset {bank} {slot:03} save accepted and its name reads back."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: library {bank} {slot:03} name reads back {actual:?}, save unverified"
            ),
            Err(error) => anyhow::bail!("x32 native: library saved but unreadable: {error:#}"),
        }
    }

    async fn op_lib_recall(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let bank = lib_bank(action_str(action, "bank")?)?;
        let slot = lib_slot(action_i64(action, "slot")?)?;
        let dataset = dataset_of(bank);
        self.ensure_live_lib_name(session, expected, bank, slot, check)
            .await?;
        let idx = i32::from(slot - 1);
        let args = match bank {
            "ch" => {
                let target = preset_target(action, "target", bank)?;
                let scope = action.get("scope").and_then(Value::as_i64).unwrap_or(63);
                anyhow::ensure!((0..=63).contains(&scope), "x32 native: scope 0..63");
                if action.get("scope").is_some() {
                    vec![
                        OscType::String(dataset.into()),
                        OscType::Int(idx),
                        OscType::Int(target as i32),
                        OscType::Int(scope as i32),
                    ]
                } else {
                    vec![
                        OscType::String(dataset.into()),
                        OscType::Int(idx),
                        OscType::Int(target as i32),
                    ]
                }
            }
            "fx" => {
                let target = preset_target(action, "target", bank)?;
                vec![
                    OscType::String(dataset.into()),
                    OscType::Int(idx),
                    OscType::Int(target as i32),
                ]
            }
            _ => vec![OscType::String(dataset.into()), OscType::Int(idx)],
        };
        *dispatched = true;
        dataset_op(session, "load", args, dataset, check).await?;
        if bank == "r" {
            // Some firmware answers success for a routing preset load and
            // changes nothing. The stored routing cannot be read back.
            return Ok((
                "uncertain",
                format!(
                    "The mixer accepted the recall of routing preset {slot:03}, but it could not be confirmed."
                ),
            ));
        }
        Ok((
            "confirmed",
            format!("The mixer accepted the recall of preset {bank} {slot:03}."),
        ))
    }

    async fn op_lib_rename(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let bank = lib_bank(action_str(action, "bank")?)?;
        let slot = lib_slot(action_i64(action, "slot")?)?;
        let dataset = dataset_of(bank);
        let new_name = action_str(action, "name")?;
        validate_name(new_name, "Preset")?;
        let leaf = self
            .ensure_live_lib_name(session, expected, bank, slot, check)
            .await?;
        *dispatched = true;
        let reply = session
            .query_with_args_timeout(
                "/rename",
                vec![
                    OscType::String(dataset.into()),
                    OscType::Int(i32::from(slot - 1)),
                    OscType::String(new_name.into()),
                ],
                QUERY_TIMEOUT,
                |_| true,
            )
            .await?;
        anyhow::ensure!(check(), "x32 native: session changed during dispatch");
        check_status(&reply, "rename", dataset)?;
        match read_string(session, &leaf).await {
            Ok(actual) if actual == new_name => Ok((
                "confirmed",
                format!("Library {bank} {slot:03} rename read back from the mixer."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: library {bank} {slot:03} reads back {actual:?}, rename unverified"
            ),
            Err(error) => anyhow::bail!("x32 native: rename sent but unreadable: {error:#}"),
        }
    }

    async fn op_lib_delete(
        &self,
        session: &Arc<OscSession>,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        let bank = lib_bank(action_str(action, "bank")?)?;
        let slot = lib_slot(action_i64(action, "slot")?)?;
        let dataset = dataset_of(bank);
        let leaf = self
            .ensure_live_lib_name(session, expected, bank, slot, check)
            .await?;
        *dispatched = true;
        dataset_op(
            session,
            "delete",
            vec![
                OscType::String(dataset.into()),
                OscType::Int(i32::from(slot - 1)),
            ],
            dataset,
            check,
        )
        .await?;
        match read_string(session, &leaf).await {
            Ok(actual) if actual.is_empty() || actual == "-" => Ok((
                "confirmed",
                format!("Preset {bank} {slot:03} delete accepted and its name is cleared."),
            )),
            Ok(actual) => anyhow::bail!(
                "x32 native: library {bank} {slot:03} still reads back {actual:?} after delete"
            ),
            Err(_) => Ok((
                "uncertain",
                format!("Library {bank} {slot:03} delete accepted; slot unreadable afterwards."),
            )),
        }
    }

    async fn op_copy(
        &self,
        session: &Arc<OscSession>,
        op: &str,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
        dispatched: &mut bool,
    ) -> anyhow::Result<(&'static str, String)> {
        // Protocol reference v4.09-02, dataset operations: /copy ,sii
        // <dataset> source destination. Users see scenes 0..99 and presets
        // 1..100; the wire copy indices are 0..99; snippets cannot be copied.
        let (dataset, bank) = match op {
            "scene_copy" => ("scene", None),
            "libchan_copy" => ("libchan", Some("ch")),
            "libfx_copy" => ("libfx", Some("fx")),
            "librout_copy" => ("librout", Some("r")),
            "libmon_copy" => ("libmon", Some("mon")),
            _ => anyhow::bail!("x32 native: unsupported copy operation {op:?}"),
        };
        let src = action_i64(action, "src")?;
        let dst = action_i64(action, "dst")?;
        let range = if bank.is_some() {
            1..=LIB_SLOTS as i64
        } else {
            0..=(LIB_SLOTS as i64 - 1)
        };
        anyhow::ensure!(
            range.contains(&src),
            "x32 native: copy source is outside the slots the mixer shows"
        );
        anyhow::ensure!(
            range.contains(&dst),
            "x32 native: copy destination is outside the slots the mixer shows"
        );
        anyhow::ensure!(
            src != dst,
            "x32 native: copy source and destination must differ"
        );
        anyhow::ensure!(
            action.get("mask").is_none(),
            "x32 native: preset copy has no mask; reopen the copy form"
        );
        let (destination_leaf, source_name) = match bank {
            None => {
                let source = expected["scenes"]
                    .as_array()
                    .and_then(|slots| slots.iter().find(|s| s["slot"] == src))
                    .ok_or_else(|| anyhow::anyhow!("x32 native: source scene is empty; refresh first"))?;
                let source_name = source["name"].as_str().unwrap_or("").to_string();
                let source_leaf = format!("/-show/showfile/scene/{src:03}/name");
                anyhow::ensure!(
                    read_string(session, &source_leaf).await? == source_name,
                    "x32 native: source scene changed; refresh first"
                );
                let destination_leaf = format!("/-show/showfile/scene/{dst:03}/name");
                let destination_name = read_string(session, &destination_leaf).await?;
                let destination = expected["scenes"]
                    .as_array()
                    .and_then(|slots| slots.iter().find(|s| s["slot"] == dst));
                match destination {
                    Some(row) => anyhow::ensure!(
                        row["name"].as_str() == Some(destination_name.as_str()),
                        "x32 native: destination scene changed; refresh first"
                    ),
                    None => anyhow::ensure!(
                        destination_name.is_empty() || destination_name == "-",
                        "x32 native: destination scene became occupied; refresh first"
                    ),
                }
                (destination_leaf, source_name)
            }
            Some(bank) => {
                let source_slot = src as u8;
                let destination_slot = dst as u8;
                let source = self.expected_lib(expected, bank, source_slot)?;
                let source_name = source["name"].as_str().unwrap_or("").to_string();
                let source_leaf = format!("/-libs/{bank}/{source_slot:03}/name");
                anyhow::ensure!(
                    read_string(session, &source_leaf).await? == source_name,
                    "x32 native: source preset changed; refresh first"
                );
                let destination_leaf = format!("/-libs/{bank}/{destination_slot:03}/name");
                let destination_name = read_string(session, &destination_leaf).await?;
                match self.expected_lib(expected, bank, destination_slot) {
                    Ok(destination) => anyhow::ensure!(
                        destination["name"].as_str() == Some(destination_name.as_str()),
                        "x32 native: destination preset changed; refresh first"
                    ),
                    Err(_) => anyhow::ensure!(
                        (destination_name.is_empty() || destination_name == "-")
                            && read_int(
                                session,
                                &format!("/-libs/{bank}/{destination_slot:03}/hasdata")
                            )
                            .await?
                                == 0,
                        "x32 native: destination preset became occupied; refresh first"
                    ),
                }
                (destination_leaf, source_name)
            }
        };
        anyhow::ensure!(check(), "x32 native: session changed before copy");
        *dispatched = true;
        let (wire_src, wire_dst) = if bank.is_some() {
            ((src - 1) as i32, (dst - 1) as i32)
        } else {
            (src as i32, dst as i32)
        };
        dataset_op(
            session,
            "copy",
            vec![
                OscType::String(dataset.into()),
                OscType::Int(wire_src),
                OscType::Int(wire_dst),
            ],
            dataset,
            check,
        )
        .await?;
        let label = match dataset {
            "scene" => "scene",
            "libchan" => "channel preset",
            "libfx" => "FX preset",
            "librout" => "routing preset",
            _ => "monitor preset",
        };
        let started = Instant::now();
        loop {
            let last = match read_string(session, &destination_leaf).await {
                Ok(actual) if actual == source_name => break,
                Ok(actual) => format!("reads back {actual:?}"),
                Err(error) => format!("name unreadable: {error:#}"),
            };
            if started.elapsed() >= COPY_READBACK {
                anyhow::bail!(
                    "x32 native: copy {label} {src} to {dst} did not read back {source_name:?} ({last})"
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok((
            "confirmed",
            format!("The mixer copied {label} {src} to {dst}; the name reads back at the target."),
        ))
    }
}
