//! Newline-delimited stdio MCP, with no credentials or diagnostics on stdout.
//! Implements handshake revisions 2024-11-05 through 2025-11-25.
//! https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle
use crate::{
    host::{self, Failure, Host},
    operations,
};
use openfader_engine::protocol::CommandAccess;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
const MAX_MESSAGE: usize = crate::input::MAX_JSON;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const CONFIRM_TTL: Duration = Duration::from_secs(60);

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn result(id: Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}
#[derive(Clone)]
struct Pending {
    name: String,
    args: String,
    created: Instant,
}
struct ConfirmPlan {
    description: String,
    present: Value,
    new: Value,
}
struct Session {
    initialized: bool,
    ready: bool,
    read_only: bool,
    confirm: bool,
    pending: HashMap<String, Pending>,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            initialized: false,
            ready: false,
            read_only: false,
            confirm: true,
            pending: HashMap::new(),
        }
    }
}

fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", json!(key), canonical(&map[key])))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let fields: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", fields.join(","))
        }
        _ => value.to_string(),
    }
}

fn round_db(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn round_position(value: f64) -> f64 {
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

async fn read_tool(host: &Host, tool: &str, args: Value) -> host::Result<Value> {
    let id = host::request_id()?;
    let receipt = operations::execute(host, tool, args, id.as_str()).await?;
    if receipt.get("ok") != Some(&json!(true)) {
        let message = receipt["error"]
            .as_str()
            .unwrap_or("Read failed")
            .to_owned();
        return Err(Failure::usage(message));
    }
    Ok(receipt["result"].clone())
}

fn fader_present(strip: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(db) = strip.get("level_db") {
        out.insert("db".into(), db.clone());
    }
    if let Some(position) = strip.get("position") {
        out.insert("position".into(), position.clone());
    }
    Value::Object(out)
}

fn fader_text(strip: &Value) -> String {
    let db = strip.get("level_db").and_then(Value::as_f64);
    let position = strip.get("position").and_then(Value::as_f64);
    match (db, position) {
        (Some(db), Some(position)) => format!("{db} dB (position {position})"),
        (Some(db), None) => format!("{db} dB"),
        (None, Some(position)) => format!("position {position}"),
        (None, None) => "unknown".to_owned(),
    }
}

fn send_present(row: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for key in ["level_db", "on", "tap"] {
        if let Some(value) = row.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Value::Object(out)
}

fn scene_name_key(value: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for ch in value.chars().flat_map(char::to_lowercase) {
        if ch.is_whitespace() {
            if !out.is_empty() {
                gap = true;
            }
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(ch);
    }
    out
}

fn scene_rows(value: &Value) -> Option<&Vec<Value>> {
    value.get("scenes").and_then(Value::as_array)
}

fn scene_row_label(row: &Value) -> String {
    format!(
        "{}: {}",
        row["number"].as_u64().unwrap_or(0),
        row["name"].as_str().unwrap_or("")
    )
}

async fn confirm_plan(host: &Host, name: &str, args: &Value) -> host::Result<Option<ConfirmPlan>> {
    match name {
        "scene_recall" => {
            let description = match args["n"].as_u64() {
                Some(n) => format!("Recall scene {n}."),
                None => format!(
                    "Recall scene {} in show {}.",
                    args["name"].as_str().unwrap_or(""),
                    args["show"].as_str().unwrap_or("")
                ),
            };
            let present = read_tool(host, "scenes", json!({}))
                .await
                .ok()
                .and_then(|result| {
                    result["frames"].as_array().and_then(|frames| {
                        frames
                            .iter()
                            .rev()
                            .find(|frame| frame["type"] == "scenes")
                            .and_then(|frame| frame["scenes"].as_array())
                            .and_then(|scenes| {
                                scenes
                                    .iter()
                                    .find(|scene| scene["current"] == true)
                                    .cloned()
                            })
                    })
                })
                .unwrap_or(Value::Null);
            let new = json!({
                "n": args.get("n"),
                "show": args.get("show"),
                "name": args.get("name"),
                "fade_ms": args.get("fade_ms"),
            });
            return Ok(Some(ConfirmPlan {
                description,
                present,
                new,
            }));
        }
        "snapshot_recall" => {
            let present = read_tool(host, "snapshots", json!({}))
                .await
                .ok()
                .and_then(|inventory| inventory.get("current").cloned())
                .unwrap_or(Value::Null);
            return Ok(Some(ConfirmPlan {
                description: format!("Recall native snapshot slot {}.", args["slot"]),
                present,
                new: args["slot"].clone(),
            }));
        }
        "host_shutdown" => {
            return Ok(Some(ConfirmPlan {
                description: "Shut down the local OpenFader host.".into(),
                present: json!("running"),
                new: json!("stopped"),
            }));
        }
        "connect" => {
            let description = format!("Connect to mixer {}.", args["driver"].as_str().unwrap_or(""));
            let present = read_tool(host, "overview", json!({}))
                .await
                .ok()
                .map(|overview| {
                    json!({"link": overview["link"].clone(), "driver": overview["driver"].clone()})
                })
                .unwrap_or(Value::Null);
            let new = json!({"driver": args["driver"].clone(), "addr": args.get("addr").cloned()});
            return Ok(Some(ConfirmPlan {
                description,
                present,
                new,
            }));
        }
        "disconnect" => {
            let present = read_tool(host, "overview", json!({}))
                .await
                .ok()
                .map(|overview| {
                    json!({"link": overview["link"].clone(), "driver": overview["driver"].clone()})
                })
                .unwrap_or(Value::Null);
            return Ok(Some(ConfirmPlan {
                description: "Disconnect the mixer.".into(),
                present,
                new: json!("disconnected"),
            }));
        }
        "local_api" if args["method"] == "POST" => {
            return Ok(Some(ConfirmPlan {
                description: format!(
                    "Send a POST request to the local host path {}.",
                    args["path"].as_str().unwrap_or("")
                ),
                present: Value::Null,
                new: args.get("body").cloned().unwrap_or_else(|| json!({})),
            }));
        }
        "scene_save" => {
            let scene_name = args["name"].as_str().unwrap_or("");
            if let Some(show) = args["show"].as_str() {
                return Ok(Some(ConfirmPlan {
                    description: format!("Save scene {scene_name} in show {show}."),
                    present: Value::Null,
                    new: Value::clone(args),
                }));
            }
            if let Some(number) = args["n"].as_u64() {
                return Ok(Some(ConfirmPlan {
                    description: format!("Save scene {number} as {scene_name}."),
                    present: Value::Null,
                    new: Value::clone(args),
                }));
            }
            let mut number = None;
            let mut resolved_name = scene_name.to_owned();
            if let Ok(scenes) = read_tool(host, "scenes", json!({})).await {
                if let Some(rows) = scene_rows(&scenes) {
                    let key = scene_name_key(scene_name);
                    let exact: Vec<&Value> = rows
                        .iter()
                        .filter(|row| {
                            row["name"]
                                .as_str()
                                .is_some_and(|name| scene_name_key(name) == key.as_str())
                        })
                        .collect();
                    if exact.len() == 1 {
                        number = exact[0]["number"].as_u64();
                        if let Some(name) = exact[0]["name"].as_str() {
                            resolved_name = name.to_owned();
                        }
                    } else if exact.is_empty() {
                        let partial: Vec<&Value> = rows
                            .iter()
                            .filter(|row| {
                                row["name"].as_str().is_some_and(|name| {
                                    scene_name_key(name).contains(&key)
                                })
                            })
                            .collect();
                        if !partial.is_empty() {
                            let listed = partial
                                .iter()
                                .map(|row| scene_row_label(row))
                                .collect::<Vec<_>>()
                                .join(", ");
                            return Err(Failure::usage(format!(
                                "Scene {scene_name:?} does not exactly match: {listed}. Use the exact name or number."
                            )));
                        }
                        return Err(Failure::usage(format!(
                            "No scene matches {scene_name:?}. Use scenes to see scene numbers and names."
                        )));
                    } else {
                        let listed = exact
                            .iter()
                            .map(|row| scene_row_label(row))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(Failure::usage(format!(
                            "Scene {scene_name:?} matches several: {listed}. Use the scene number."
                        )));
                    }
                }
            }
            let description = match number {
                Some(number) => format!("Overwrite scene {resolved_name}. Number {number}."),
                None => format!("Overwrite scene {resolved_name}."),
            };
            return Ok(Some(ConfirmPlan {
                description,
                present: Value::Null,
                new: Value::clone(args),
            }));
        }
        "engine_command" => {
            let command = args["command"].clone();
            let risky = openfader_engine::parse_cmd(&command.to_string())
                .is_ok_and(|parsed| parsed.access() == CommandAccess::Risky);
            if risky {
                return Ok(Some(ConfirmPlan {
                    description: format!(
                        "Run engine command {}.",
                        command["cmd"].as_str().unwrap_or("")
                    ),
                    present: Value::Null,
                    new: command,
                }));
            }
        }
        "recorder_command" | "recorder_start" => {
            let action = if name == "recorder_start" {
                "start_recording"
            } else {
                args["action"].as_str().unwrap_or("")
            };
            let risky = matches!(
                action,
                "delete_take"
                    | "recover_take"
                    | "import_take"
                    | "set_recordings_folder"
                    | "cancel_transfer"
                    | "start_recording"
                    | "start_monitor"
                    | "prepare_soundcheck"
                    | "enter_soundcheck"
                    | "enter_manual_soundcheck"
                    | "listen_take"
                    | "play"
            );
            if risky {
                let state = read_tool(host, "recorder_state", json!({}))
                    .await
                    .ok();
                let present = state
                    .as_ref()
                    .map(|state| {
                        json!({
                            "transport": state.get("transport").cloned().unwrap_or(Value::Null),
                            "input_mode": state.get("input_mode").cloned().unwrap_or(Value::Null),
                            "listening": state.get("listening").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .unwrap_or(Value::Null);
                return Ok(Some(ConfirmPlan {
                    description: format!("Run recorder action {action}."),
                    present,
                    new: json!({"action": action, "args": args.get("args").cloned().unwrap_or(Value::clone(args))}),
                }));
            }
        }
        _ => {}
    }
    match name {
        "fader" => {
            let Some(target) = args["target"].as_str() else {
                return Ok(None);
            };
            let strip = read_tool(host, "strip", json!({"target": target})).await?;
            let key = strip["key"].as_str().unwrap_or(target);
            let name = strip["name"].as_str().unwrap_or("");
            let present_db = strip.get("level_db").and_then(Value::as_f64);
            let present = fader_present(&strip);
            let (new, new_text) = if let Some(db) = args["db"].as_f64() {
                (json!({"db": round_db(db)}), format!("{} dB", round_db(db)))
            } else if let Some(change) = args["change_db"].as_f64() {
                match present_db {
                    Some(current) => {
                        let next = round_db(current + change);
                        (json!({"db": next}), format!("{next} dB"))
                    }
                    None => (
                        json!({"change_db": change}),
                        format!("{change:+} dB"),
                    ),
                }
            } else if let Some(value) = args["value"].as_f64() {
                let position = round_position(value);
                (json!({"position": position}), format!("position {position}"))
            } else {
                return Ok(None);
            };
            let main = key == "main";
            let present_position = strip.get("position").and_then(Value::as_f64);
            let main_raise = main
                && match (
                    args["db"].as_f64(),
                    args["change_db"].as_f64(),
                    args["value"].as_f64(),
                ) {
                    (Some(new), _, _) => present_db.is_none_or(|old| new > old),
                    (_, Some(change), _) => change > 0.0 || present_db.is_none(),
                    (_, _, Some(new)) => present_position.is_none_or(|old| new > old),
                    _ => true,
                };
            let upward = args["change_db"].as_f64().is_some_and(|delta| delta > 6.0)
                || args["db"].as_f64().zip(present_db).is_some_and(|(new, old)| {
                    new - old > 6.0 || (old < -20.0 && new > 0.0)
                });
            let unknown_db = args.get("db").is_some() && present_db.is_none();
            if !main_raise && !upward && !unknown_db {
                return Ok(None);
            }
            let description = if main {
                format!("Raise main level from {} to {new_text}.", fader_text(&strip))
            } else if unknown_db {
                format!(
                    "Set fader {key} ({name}) to {new_text}; its current level is unknown."
                )
            } else {
                format!(
                    "Raise fader {key} ({name}) by more than 6 dB, from {} to {new_text}.",
                    fader_text(&strip)
                )
            };
            Ok(Some(ConfirmPlan {
                description,
                present,
                new,
            }))
        }
        "mute" | "mute_toggle" => {
            let Some(target) = args["target"].as_str() else {
                return Ok(None);
            };
            let strip = read_tool(host, "strip", json!({"target": target})).await?;
            if strip["key"].as_str() != Some("main") {
                return Ok(None);
            }
            let present = strip.get("muted").cloned().unwrap_or(Value::Null);
            let new = if name == "mute" {
                args["muted"].as_bool()
            } else {
                args["expected_muted"].as_bool().map(|value| !value)
            };
            let Some(new) = new else {
                return Ok(None);
            };
            if new {
                return Ok(None);
            }
            Ok(Some(ConfirmPlan {
                description: format!(
                    "Unmute the main output (present {}, new false).",
                    present
                        .as_bool()
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "unknown".to_owned())
                ),
                present,
                new: json!(false),
            }))
        }
        "send" => {
            let Some(target) = args["target"].as_str() else {
                return Ok(None);
            };
            let Some(destination) = args["destination"].as_str() else {
                return Ok(None);
            };
            let strip = read_tool(host, "strip", json!({"target": target})).await?;
            let key = strip["key"].as_str().unwrap_or(target);
            let sends =
                read_tool(host, "sends", json!({"destination": destination})).await?;
            let destination_name = sends["destination_name"]
                .as_str()
                .or_else(|| sends["destination"].as_str())
                .unwrap_or(destination);
            let row = sends["sends"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["target"].as_str() == Some(key)));
            let present = row.map(send_present).unwrap_or(Value::Null);
            let present_db = row
                .and_then(|row| row.get("level_db"))
                .and_then(Value::as_f64);
            let mut new = serde_json::Map::new();
            let mut parts = Vec::new();
            if let Some(db) = args["db"].as_f64() {
                new.insert("level_db".into(), json!(round_db(db)));
                parts.push(format!("level {} dB", round_db(db)));
            } else if let Some(change) = args["change_db"].as_f64() {
                if let Some(current) = present_db {
                    let next = round_db(current + change);
                    new.insert("level_db".into(), json!(next));
                    parts.push(format!("level {next} dB"));
                } else {
                    new.insert("change_db".into(), json!(change));
                    parts.push(format!("level {change:+} dB"));
                }
            }
            if let Some(on) = args["on"].as_bool() {
                new.insert("on".into(), json!(on));
                parts.push(format!("on {on}"));
            }
            if let Some(tap) = args.get("tap") {
                new.insert("tap".into(), tap.clone());
                parts.push(format!("tap {tap}"));
            }
            if parts.is_empty() {
                return Ok(None);
            }
            let upward = args["change_db"].as_f64().is_some_and(|delta| delta > 6.0)
                || args["db"].as_f64().zip(present_db).is_some_and(|(new, old)| {
                    new - old > 6.0 || (old < -20.0 && new > 0.0)
                });
            let unknown_db = args.get("db").is_some() && present_db.is_none();
            if !upward && !unknown_db {
                return Ok(None);
            }
            let action = if unknown_db {
                "Set"
            } else {
                "Raise"
            };
            let qualifier = if unknown_db {
                "; its current level is unknown"
            } else {
                " by more than 6 dB"
            };
            Ok(Some(ConfirmPlan {
                description: format!(
                    "{action} send {key} to {destination_name}{qualifier}: {}.",
                    parts.join(", ")
                ),
                present,
                new: Value::Object(new),
            }))
        }
        "param" => {
            let Some(field) = args["field"].as_str() else {
                return Ok(None);
            };
            if !matches!(field, "gain" | "phantom" | "fader" | "mute") {
                return Ok(None);
            }
            let Some(target) = args["target"].as_str() else {
                return Ok(None);
            };
            let strip = read_tool(host, "strip", json!({"target": target})).await?;
            let key = strip["key"].as_str().unwrap_or(target);
            let name = strip["name"].as_str().unwrap_or("");
            if key == "main" && matches!(field, "fader" | "mute") {
                if field == "mute" {
                    let present = strip.get("muted").cloned().unwrap_or(Value::Null);
                    if args["value"].as_bool() != Some(false) {
                        return Ok(None);
                    }
                    return Ok(Some(ConfirmPlan {
                        description: "Unmute the main output.".into(),
                        present,
                        new: json!(false),
                    }));
                }
                let present = fader_present(&strip);
                let present_position = strip.get("position").and_then(Value::as_f64);
                let Some(new) = args["value"].as_f64() else {
                    return Ok(None);
                };
                if present_position.is_some_and(|old| new <= old) {
                    return Ok(None);
                }
                return Ok(Some(ConfirmPlan {
                    description: format!("Raise main level to {}.", round_position(new)),
                    present,
                    new: json!(round_position(new)),
                }));
            }
            if matches!(field, "fader" | "mute") {
                return Ok(None);
            }
            let describe =
                read_tool(host, "describe", json!({"target": target, "query": field})).await?;
            let Some(def) = describe["settings"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(field)))
            else {
                return Ok(None);
            };
            if field == "phantom" {
                if args["value"].as_bool() != Some(true) {
                    return Ok(None);
                }
                let present = strip.get("phantom").cloned().unwrap_or(Value::Null);
                return Ok(Some(ConfirmPlan {
                    description: format!("Turn phantom power on for {key} ({name})."),
                    present,
                    new: json!(true),
                }));
            }
            if field != "gain" || def["unit"].as_str() != Some("dB") {
                return Ok(None);
            }
            let Some(new_value) = args["value"].as_f64() else {
                return Ok(None);
            };
            let present = strip
                .get("gain")
                .and_then(|gain| gain.get("value"))
                .cloned()
                .unwrap_or(Value::Null);
            let present_number = present.as_f64();
            if present_number.is_some_and(|present| new_value <= present) {
                return Ok(None);
            }
            let present_text = present_number
                .map(|value| format!("{} dB", round_db(value)))
                .unwrap_or_else(|| "unknown".to_owned());
            let verb = if present_number.is_some() {
                "Raise"
            } else {
                "Set"
            };
            Ok(Some(ConfirmPlan {
                description: format!(
                    "{verb} preamp gain on {key} ({name}) from {present_text} to {} dB.",
                    round_db(new_value)
                ),
                present,
                new: json!(round_db(new_value)),
            }))
        }
        _ => Ok(None),
    }
}

impl Session {
    async fn handle(&mut self, v: Value, path: &Path, timeout: Duration) -> Option<Value> {
        let id = v.get("id").cloned();
        if v["jsonrpc"] != "2.0"
            || !v.is_object()
            || !v["method"].is_string()
            || id
                .as_ref()
                .is_some_and(|id| !id.is_string() && !id.is_number())
        {
            return Some(error(Value::Null, -32600, "Invalid request"));
        }
        let method = v["method"].as_str().unwrap();
        if id.is_none() {
            if method == "notifications/initialized" && self.initialized {
                self.ready = true;
            }
            return None;
        }
        let id = id.unwrap();
        let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Some(error(id, -32602, "Parameters must be an object"));
        }
        let answer = match method {
            "ping" => result(id, json!({})),
            "initialize" => {
                if self.initialized {
                    return Some(error(id, -32600, "Already initialized"));
                }
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "protocolVersion is required"));
                };
                if !params["capabilities"].is_object() || !params["clientInfo"].is_object() {
                    return Some(error(
                        id,
                        -32602,
                        "capabilities and clientInfo are required",
                    ));
                }
                let version = if VERSIONS.contains(&requested) {
                    requested
                } else {
                    VERSIONS[0]
                };
                self.initialized = true;
                result(
                    id,
                    json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"OpenFader","version":env!("CARGO_PKG_VERSION")},"instructions":"Controls an existing local OpenFader host. Completed means engine completion, not hardware verification. Writes are never retried. If uncertain, inspect state and reuse request_id on the same host. Strip keys or unique names are accepted; ambiguous names list candidates, and answers include the resolved key. Use overview and strip for compact state, describe for setting units, ranges and choices, and dB forms only where the provider advertises a fader law."}),
                )
            }
            _ if !self.ready => error(
                id,
                -32000,
                "Complete initialize and notifications/initialized first",
            ),
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return Some(error(id, -32602, "Pagination cursor is not supported"));
                }
                let tools: Vec<Value> = operations::tools()
                    .into_iter()
                    .filter(|tool| !self.read_only || tool.read)
                    .map(|t| {
                        let mut properties = t.properties;
                        properties["request_id"] = json!({"type":"string","minLength":1,"maxLength":80,"description":"Optional idempotency key for this host lifetime. Reuse after uncertain outcomes with identical arguments."});
                        properties["confirm"] = json!({"type":"string","minLength":1,"maxLength":80,"description":"One-time token from a previous call with identical arguments when confirmation is required."});
                        json!({"name":t.name,"description":t.description,"inputSchema":{"type":"object","properties":properties,"required":t.required,"additionalProperties":false},"annotations":{"readOnlyHint":t.read,"destructiveHint":!t.read,"idempotentHint":t.read,"openWorldHint":false}})
                    })
                    .collect();
                result(id, json!({"tools":tools}))
            }
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Tool name is required"));
                };
                let Some(tool) = operations::tools().into_iter().find(|tool| tool.name == name)
                else {
                    return Some(error(id, -32602, "Unknown tool"));
                };
                if self.read_only && !tool.read {
                    return Some(error(
                        id,
                        -32602,
                        "Tool is unavailable in read-only mode",
                    ));
                }
                let mut args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !args.is_object() {
                    return Some(error(id, -32602, "Tool arguments must be an object"));
                }
                let supplied_confirm = args.as_object_mut().unwrap().remove("confirm");
                let confirm_token = match supplied_confirm {
                    None => None,
                    Some(Value::String(token)) if !token.is_empty() && token.len() <= 80 => {
                        Some(token)
                    }
                    Some(_) => {
                        let failure = Failure::usage(
                            "confirm must be a nonempty string up to 80 bytes.",
                        );
                        return Some(result(
                            id,
                            json!({"content":[{"type":"text","text":json!({"ok":false,"status":failure.status(),"error":failure.message}).to_string()}],"isError":true}),
                        ));
                    }
                };
                let supplied_id = args.as_object_mut().unwrap().remove("request_id");
                let request_id = match supplied_id {
                    Some(Value::String(s)) if !s.is_empty() && s.len() <= 80 => Ok(s),
                    Some(_) => Err(Failure::usage(
                        "request_id must be a nonempty string up to 80 bytes.",
                    )),
                    None => host::request_id(),
                };
                let execution = async {
                    operations::validate(name, &args)?;
                    let request_id = request_id?;
                    if confirm_token.is_some() && !self.confirm {
                        return Err(Failure::usage(
                            "Confirmation is disabled for this MCP server.",
                        ));
                    }
                    if let Some(token) = &confirm_token {
                        let Some(pending) = self.pending.get(token).cloned() else {
                            return Err(Failure::usage(
                                "Confirmation token is unknown or expired.",
                            ));
                        };
                        if pending.created.elapsed() > CONFIRM_TTL {
                            self.pending.remove(token);
                            return Err(Failure::usage(
                                "Confirmation token is unknown or expired.",
                            ));
                        }
                        if pending.name != name || pending.args != canonical(&args) {
                            return Err(Failure::usage(
                                "Confirmation token is for different arguments.",
                            ));
                        }
                        self.pending.remove(token);
                    }
                    let host = Host::discover(path, timeout).await?;
                    if self.confirm && confirm_token.is_none() {
                        if let Some(plan) = confirm_plan(&host, name, &args).await? {
                            self.pending
                                .retain(|_, pending| pending.created.elapsed() <= CONFIRM_TTL);
                            let token = host::request_id()?;
                            self.pending.insert(
                                token.clone(),
                                Pending {
                                    name: name.to_owned(),
                                    args: canonical(&args),
                                    created: Instant::now(),
                                },
                            );
                            return Ok(json!({
                                "ok": true,
                                "status": "confirmation_required",
                                "confirm": token,
                                "expires_ms": 60000,
                                "description": plan.description,
                                "present": plan.present,
                                "new": plan.new,
                            }));
                        }
                    }
                    operations::execute(&host, name, args, request_id.as_str()).await
                }
                .await;
                let (value, failed) = match execution {
                    Ok(value) => {
                        let failed = value.get("ok").is_some_and(|v| v != true)
                            || value["status"] == "uncertain";
                        (value, failed)
                    }
                    Err(failure) => (
                        json!({"ok":false,"status":failure.status(),"error":failure.message}),
                        true,
                    ),
                };
                result(
                    id,
                    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed}),
                )
            }
            _ => error(id, -32601, "Method not found"),
        };
        Some(answer)
    }
}
pub(crate) async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut output = Vec::new();
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            return if output.is_empty() {
                Ok(None)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "Incomplete MCP message",
                ))
            };
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let count = end.map_or(buffer.len(), |n| n + 1);
        if output.len() + count > MAX_MESSAGE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "MCP message exceeds 160 MiB",
            ));
        }
        output.extend_from_slice(&buffer[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(output));
        }
    }
}
pub async fn run(
    path: &Path,
    timeout: Duration,
    read_only: bool,
    confirm: bool,
) -> host::Result<()> {
    let mut reader = BufReader::new(tokio::io::stdin());
    let mut writer = tokio::io::stdout();
    let mut session = Session {
        read_only,
        confirm,
        ..Default::default()
    };
    while let Some(line) = read_message(&mut reader)
        .await
        .map_err(|_| host::Failure::usage("Invalid or oversized MCP input."))?
    {
        let response = match serde_json::from_slice(&line) {
            Ok(value) => session.handle(value, path, timeout).await,
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            writer
                .write_all(format!("{response}\n").as_bytes())
                .await
                .map_err(|_| host::Failure::unavailable("MCP output closed."))?;
            writer
                .flush()
                .await
                .map_err(|_| host::Failure::unavailable("MCP output closed."))?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn negotiates_supported_versions_and_requires_ready_notification() {
        let path = Path::new("missing");
        let timeout = Duration::from_millis(1);
        let mut session = Session::default();
        let response = session
            .handle(
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
                path,
                timeout,
            )
            .await
            .unwrap();
        assert!(response.get("error").is_some());
        let response = session.handle(json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),path,timeout).await.unwrap();
        assert_eq!(response["result"]["protocolVersion"], VERSIONS[0]);
        assert!(session
            .handle(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                path,
                timeout
            )
            .await
            .is_none());
        let response = session
            .handle(
                json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
                path,
                timeout,
            )
            .await
            .unwrap();
        assert!(response["result"]["tools"].as_array().unwrap().len() > 10);
        let response = session.handle(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"mute","arguments":{"target":"ch/01","muted":"toggle"}}}),path,timeout).await.unwrap();
        assert_eq!(response["result"]["isError"], true);
    }
    #[tokio::test]
    async fn bounded_input_rejects_oversized_lines() {
        let data = vec![b'x'; MAX_MESSAGE + 1];
        let mut reader = BufReader::new(data.as_slice());
        assert!(read_message(&mut reader).await.is_err());
    }
}
