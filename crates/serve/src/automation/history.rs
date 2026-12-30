//! Bounded host-side change history and guarded undo.
use super::names::resolve_strip;
use super::read::{params_for_strip, strip_muted, strip_position};
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 200;
const DEFAULT_HISTORY: u64 = 50;

#[derive(Clone)]
struct Entry {
    time_ms: u64,
    tool: String,
    target: Option<String>,
    field: Option<String>,
    before: Option<Value>,
    after: Option<Value>,
    epoch: u64,
    /// Changes of one request count as one step.
    call: String,
    undoable: bool,
    reason: Option<String>,
}

impl Entry {
    fn json(&self) -> Value {
        let mut out = serde_json::Map::new();
        out.insert("time_ms".into(), json!(self.time_ms));
        out.insert("tool".into(), json!(self.tool));
        if let Some(target) = &self.target {
            out.insert("target".into(), json!(target));
        }
        if let Some(field) = &self.field {
            out.insert("field".into(), json!(field));
        }
        if let Some(before) = &self.before {
            out.insert("before".into(), before.clone());
        }
        if let Some(after) = &self.after {
            out.insert("after".into(), after.clone());
        }
        out.insert("epoch".into(), json!(self.epoch));
        out.insert("undoable".into(), json!(self.undoable));
        if let Some(reason) = &self.reason {
            out.insert("reason".into(), json!(reason));
        }
        Value::Object(out)
    }
}

#[derive(Clone, Default)]
pub(super) struct History {
    inner: Arc<Mutex<VecDeque<Entry>>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// A mixer rounds a value to its own steps.
fn same_value(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .zip(right.as_f64())
            .is_some_and(|(left, right)| (left - right).abs() <= 1e-3),
        _ => left == right,
    }
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "unknown".to_owned(), |value| value.to_string())
}

impl History {
    fn push(&self, entry: Entry) {
        let mut inner = self.inner.lock().unwrap();
        inner.push_back(entry);
        while inner.len() > LIMIT {
            inner.pop_front();
        }
    }

    fn snapshot(&self) -> Vec<Entry> {
        let inner = self.inner.lock().unwrap();
        inner.iter().rev().cloned().collect()
    }

    fn mark_undone(&self, call: &str, target: &str, field: &str) {
        let mut inner = self.inner.lock().unwrap();
        for entry in inner.iter_mut().filter(|entry| {
            entry.call == call
                && entry.target.as_deref() == Some(target)
                && entry.field.as_deref() == Some(field)
        }) {
            entry.undoable = false;
            entry.reason = Some("undone".to_owned());
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    history: &History,
    call: &str,
    tool: &str,
    target: &str,
    field: &str,
    before: Option<Value>,
    after: Option<Value>,
    epoch: u64,
) {
    if let (Some(before), Some(after)) = (&before, &after) {
        if same_value(before, after) {
            return;
        }
    }
    let (undoable, reason) = match (&before, &after) {
        // A second undo goes further back instead of repeating the change.
        (Some(_), Some(_)) if tool == "undo" => (false, Some("undo".to_owned())),
        (Some(_), Some(_)) => (true, None),
        (None, Some(_)) => (false, Some("before value unknown".to_owned())),
        (Some(_), None) => (false, Some("after value unknown".to_owned())),
        (None, None) => (false, Some("before and after values unknown".to_owned())),
    };
    history.push(Entry {
        time_ms: now_ms(),
        tool: tool.to_owned(),
        target: Some(target.to_owned()),
        field: Some(field.to_owned()),
        before,
        after,
        epoch,
        call: call.to_owned(),
        undoable,
        reason,
    });
}

pub(super) fn record_not_undoable(
    history: &History,
    tool: &str,
    target: Option<String>,
    epoch: u64,
    reason: &str,
) {
    history.push(Entry {
        time_ms: now_ms(),
        tool: tool.to_owned(),
        target,
        field: None,
        before: None,
        after: None,
        epoch,
        call: String::new(),
        undoable: false,
        reason: Some(reason.to_owned()),
    });
}

pub(super) fn history_action(args: &Value, history: &History) -> anyhow::Result<Value> {
    let limit = match args.get("limit") {
        Some(value) => value
            .as_u64()
            .filter(|limit| (1..=LIMIT as u64).contains(limit))
            .ok_or_else(|| anyhow::anyhow!("limit must be in 1..=200"))?,
        None => DEFAULT_HISTORY,
    };
    let entries: Vec<Value> = history
        .snapshot()
        .into_iter()
        .take(limit as usize)
        .map(|entry| entry.json())
        .collect();
    Ok(json!({"entries": entries}))
}

fn current_value_in(
    frames: &[Value],
    lookup: &[Value],
    target: &str,
    field: &str,
) -> Option<Value> {
    if field == "mute_group" || target.starts_with("mgroup/") {
        let group: u8 = target.strip_prefix("mgroup/")?.parse().ok()?;
        let index = group.checked_sub(1)?;
        let muted = frames.iter().rev().find_map(|frame| {
            (frame["type"] == "mute_group"
                && frame["group"].as_u64() == Some(u64::from(index)))
            .then(|| frame["muted"].as_bool())
            .flatten()
        })?;
        return Some(json!(muted));
    }
    let strip = resolve_strip(frames, target)
        .or_else(|_| resolve_strip(lookup, target))
        .ok()?;
    let values = params_for_strip(frames, &strip);
    match field {
        "fader" => strip_position(frames, &strip, Some(&values)).map(|position| json!(position)),
        "mute" => strip_muted(frames, &strip, &values).map(|muted| json!(muted)),
        _ => values.get(field).cloned(),
    }
}

fn current_value(frames: &[Value], target: &str, field: &str) -> Option<Value> {
    current_value_in(frames, frames, target, field)
}

fn undo_command(
    engine: &Engine,
    frames: &[Value],
    entry: &Entry,
    value: &Value,
) -> anyhow::Result<Value> {
    let target = entry
        .target
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Undo target unavailable"))?;
    let field = entry
        .field
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Undo field unavailable"))?;
    if field == "mute_group" || target.starts_with("mgroup/") {
        let group: u8 = target
            .strip_prefix("mgroup/")
            .ok_or_else(|| anyhow::anyhow!("Invalid mute-group target"))?
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid mute-group target"))?;
        anyhow::ensure!(group > 0, "Mute groups are one-based");
        let muted = value
            .as_bool()
            .ok_or_else(|| anyhow::anyhow!("Undo mute-group value must be boolean"))?;
        return Ok(json!({"cmd":"mute_group","group":group-1,"muted":muted}));
    }
    let strip = resolve_strip(frames, target)?;
    match field {
        "fader" => {
            let position = value
                .as_f64()
                .filter(|position| position.is_finite() && (0.0..=1.0).contains(position))
                .ok_or_else(|| anyhow::anyhow!("Undo fader value must be in 0..=1"))?
                as f32;
            if strip.key == "main" {
                Ok(json!({"cmd":"main_fader","value":position}))
            } else {
                let mut command =
                    json!({"cmd":"fader","ch":strip.ch,"key":strip.key,"value":position});
                if let Some(relationship) = engine.output_relationship(&strip.key) {
                    command["output_relationship"] = json!(relationship);
                }
                Ok(command)
            }
        }
        "mute" => {
            let muted = value
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("Undo mute value must be boolean"))?;
            if strip.key == "main" {
                Ok(json!({"cmd":"main_mute","muted":muted}))
            } else {
                let mut command =
                    json!({"cmd":"mute","ch":strip.ch,"key":strip.key,"muted":muted});
                if let Some(relationship) = engine.output_relationship(&strip.key) {
                    command["output_relationship"] = json!(relationship);
                }
                Ok(command)
            }
        }
        _ => {
            let mut command = json!({
                "cmd":"param","ch":strip.ch,"key":strip.key,"field":field,"value":value
            });
            if let Some(relationship) = engine.output_relationship(&strip.key) {
                command["output_relationship"] = json!(relationship);
            }
            Ok(command)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn apply_undo(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    history: &History,
    epoch: u64,
    id: &str,
    request: &Value,
    made_at: Instant,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
    let steps = match args.get("steps") {
        Some(value) => value
            .as_u64()
            .filter(|steps| (1..=20).contains(steps))
            .ok_or_else(|| anyhow::anyhow!("steps must be in 1..=20"))?,
        None => 1,
    };
    let available: Vec<Entry> = history
        .snapshot()
        .into_iter()
        .filter(|entry| entry.undoable && entry.before.is_some() && entry.after.is_some())
        .collect();
    anyhow::ensure!(!available.is_empty(), "Nothing to undo.");
    let mut calls: Vec<&str> = Vec::new();
    for entry in &available {
        if !calls.contains(&entry.call.as_str()) {
            calls.push(&entry.call);
        }
    }
    anyhow::ensure!(
        calls.len() >= steps as usize,
        "Only {} undoable steps are recorded.",
        calls.len()
    );
    calls.truncate(steps as usize);
    let selected: Vec<Entry> = available
        .iter()
        .filter(|entry| calls.contains(&entry.call.as_str()))
        .cloned()
        .collect();
    let mut simulated: HashMap<String, Option<Value>> = HashMap::new();
    for entry in &selected {
        let target = entry
            .target
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Undo target unavailable"))?;
        let field = entry
            .field
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Undo field unavailable"))?;
        anyhow::ensure!(
            entry.epoch == epoch,
            "changed since: session epoch is {epoch}, recorded {} for {target} {field}",
            entry.epoch
        );
        let key = format!("{target}\u{0}{field}");
        let present = match simulated.get(&key) {
            Some(value) => value.clone(),
            None => {
                let value = current_value(initial, target, field);
                simulated.insert(key.clone(), value.clone());
                value
            }
        };
        let after = entry
            .after
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Recorded after value unavailable"))?;
        anyhow::ensure!(
            present.as_ref().is_some_and(|present| same_value(present, after)),
            "changed since: {target} {field} is {}, recorded after {}; nothing undone",
            shown(present.as_ref()),
            shown(Some(after))
        );
        simulated.insert(key, entry.before.clone());
    }
    let mut undone = Vec::new();
    for entry in &selected {
        let target = entry
            .target
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Undo target unavailable"))?;
        let field = entry
            .field
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Undo field unavailable"))?;
        let before = entry
            .before
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Recorded before value unavailable"))?;
        let command = undo_command(engine, initial, entry, before)?;
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed before dispatch"
        );
        *dispatched = true;
        let frames = send(engine, client, command, epoch, made_at).await?;
        if let Some(answer) = not_sent(id, &frames) {
            if undone.is_empty() {
                return Ok(answer);
            }
            return Ok(receipt(
                id,
                "uncertain",
                json!({"undone": undone, "hardware_verified": false}),
                Some("A later undo write was not sent; inspect state.".into()),
            ));
        }
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed during operation; inspect state"
        );
        let after = current_value_in(&frames, initial, target, field);
        history.mark_undone(&entry.call, target, field);
        record(
            history,
            id,
            "undo",
            target,
            field,
            entry.after.clone(),
            after.clone(),
            epoch,
        );
        undone.push(json!({
            "target": target,
            "field": field,
            "before": entry.after.clone(),
            "after": after,
        }));
    }
    Ok(receipt(
        id,
        "completed",
        json!({"undone": undone, "hardware_verified": false}),
        None,
    ))
}
