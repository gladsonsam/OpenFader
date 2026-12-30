//! Shared typed operations for the command line and MCP.
use crate::host::{Failure, Host, Press, Result};
use serde_json::{json, Value};

/// Recorder actor commands exposed by the GUI and recorder service. Arguments
/// retain the actor's JSON schema; the actor owns device/routing validation.
pub const RECORDER_ACTIONS: &[&str] = &[
    "select_device",
    "set_capture_channel_names",
    "input_meter",
    "configure_monitor",
    "start_monitor",
    "stop_monitor",
    "start_recording",
    "stop_recording",
    "stop",
    "delete_take",
    "set_take_gain",
    "rename_take",
    "recover_take",
    "import_take",
    "export_take",
    "cancel_transfer",
    "set_recordings_folder",
    "load_take",
    "pause",
    "seek",
    "set_loop",
    "set_track_mix",
    "rebind_recovery",
    "return_live",
    "enter_soundcheck",
    "play",
    "accept_current_routing",
    "prepare_soundcheck",
    "enter_manual_soundcheck",
    "listen_take",
    "stop_manual_output",
    "return_manual_live",
    "probe_output",
    "annotate",
    "list_annotations",
    "list_markers",
    "rename_marker",
    "move_marker",
    "delete_marker",
    "restore_marker",
    "export_sections",
    "analyze_channels",
];

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub properties: Value,
    pub required: Vec<&'static str>,
    pub read: bool,
}
fn tool(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: Vec<&'static str>,
    read: bool,
) -> Tool {
    Tool {
        name,
        description,
        properties,
        required,
        read,
    }
}
pub fn tools() -> Vec<Tool> {
    let target = json!({"type":"string","minLength":1,"description":"Strip stable key or name, for example ch/01, Lead Vocal, channel 5 or bus 2. Ambiguous names are refused with candidates."});
    let boolean = json!({"type":"boolean"});
    let number = json!({"type":"integer","minimum":0,"maximum":65535});
    vec![
        tool("status", "Observe current engine frames, including connection epoch and provenance; this does not prove hardware readback. For compact answers use overview for the whole mix and strip for one strip.", json!({}), vec![], true),
        tool("list", "List strips from current observed state with keys, names and counts from the connected provider. Use overview for the short mix summary and strip for one strip in detail.", json!({}), vec![], true),
        tool("overview", "Summarize the mix with link state, mixer model, main level in dB and mute, counts per strip kind, and one line per strip with its level in dB. Optional kinds filter and named_only hide default names.", json!({"kinds":{"type":"array","minItems":1,"items":{"type":"string","minLength":1,"description":"Strip kind such as in, bus, mtx or dca."}},"named_only":boolean}), vec![], true),
        tool("strip", "Show one strip in full: name, mute sources, level in dB, sends in dB with destination names, gain, phantom, high-pass, EQ, gate and compressor where present. Accepts a stable key or a name; ambiguous names are refused with candidates.", json!({"target":target}), vec!["target"], true),
        tool("describe", "List provider settings that can be written, with unit, range and choices, optionally filtered by a word in query and by a strip target. Without query or target only id and label are returned. Supply a key or name for target.", json!({"query":{"type":"string","minLength":1,"description":"Word to match in setting id, label or choices."},"target":target}), vec![], true),
        tool("history", "List recent automation changes, newest first, with time in milliseconds, tool, target, field, before, after, epoch and whether undoable. Optional limit gives 1..200 entries (default 50).", json!({"limit":{"type":"integer","minimum":1,"maximum":200}}), vec![], true),
        tool("undo", "Restore recent changes newest first, in 1..20 steps (default 1, all changes of one call are one step), only while the present value still equals the recorded after value and the epoch is unchanged. If something changed since, it says so and leaves the mixer.", json!({"steps":{"type":"integer","minimum":1,"maximum":20}}), vec![], false),
        tool("snapshots", "Observe the current native snapshot list and capability status.", json!({}), vec![], true),
        tool("scenes", "List local scenes compactly with number, name, note and current; raw true returns the raw scenes, shows and library frames including scene strips.", json!({"raw":boolean}), vec![], true),
        tool("snapshot_list", "Refresh the native snapshot catalogue.", json!({}), vec![], true),
        tool("snapshot_history", "Read durable observed native-snapshot history using an optional prior cursor object; gaps and limitations remain explicit.", json!({"cursor":{"type":"object"}}), vec![], true),
        tool("snapshot_recall", "Recall a native slot. Completed means engine completion, not verified hardware behavior.", json!({"slot":{"type":"integer","minimum":0,"maximum":4294967295u64}}), vec!["slot"], false),
        tool("scene_recall", "Recall a numbered scene (n), a local scene matched uniquely by name, or a named scene in a show (show and name), with fade_ms in milliseconds; ambiguous names list candidates and a mute or fader set during a fade acts at once and stays.", json!({"n":number,"show":{"type":"string","minLength":1},"name":{"type":"string","minLength":1},"fade_ms":{"type":"integer","minimum":0,"maximum":60000}}), vec![], false),
        tool("scene_recall_stop", "Stop a scene recall that a command or key started. The levels stay where they are then.", json!({}), vec![], false),
        tool("scene_save", "Save a numbered scene with name, save under a name alone (a new scene, or over the one with that name), or save a named scene in a show.", json!({"n":number,"show":{"type":"string","minLength":1},"name":{"type":"string","minLength":1}}), vec!["name"], false),
        tool("mute", "Set an explicit strip mute state.", json!({"target":target,"muted":boolean}), vec!["target","muted"], false),
        tool("mute_group", "Set an explicit mute group state. Group numbering is one based; supported counts come from status.", json!({"group":{"type":"integer","minimum":1,"maximum":65535},"muted":boolean}), vec!["group","muted"], false),
        tool("mute_toggle", "Conditionally toggle an observed strip mute against expected_muted; a changed state rejects, though external controllers can still race. Never retry with a new ID after uncertainty.", json!({"target":target,"expected_muted":boolean}), vec!["target","expected_muted"], false),
        tool("mute_group_toggle", "Conditionally toggle an observed one-based group; requires the expected state. External controllers can still race.", json!({"group":{"type":"integer","minimum":1,"maximum":65535},"expected_muted":boolean}), vec!["group","expected_muted"], false),
        tool("recording_mark", "Durably mark the active recording at its current captured frame.", json!({"label":{"type":"string","minLength":1}}), vec!["label"], false),
        tool("recording_annotations", "List the durable markers for a take.", json!({"take_id":{"type":"string","minLength":1}}), vec!["take_id"], true),
        tool("recording_export_sections", "Export full-service and marked sections, choosing raw track channels separately from MP3 mix channels. Automatic track selection needs mix_channels and active_threshold_dbfs in dBFS.", json!({"take_id":{"type":"string","minLength":1},"channels":{"type":"array","minItems":1,"items":{"type":"integer","minimum":0}},"mix_channels":{"type":"array","minItems":1,"items":{"type":"integer","minimum":0}},"active_threshold_dbfs":{"type":"number","minimum":-160,"maximum":0}}), vec!["take_id"], false),
        tool("recording_analyze_channels", "Measure sampled channel peaks on a finalized take with threshold_dbfs in dBFS and always_include channels; no mixer mappings are inferred.", json!({"take_id":{"type":"string","minLength":1},"threshold_dbfs":{"type":"number","minimum":-160,"maximum":0},"always_include":{"type":"array","items":{"type":"integer","minimum":0}}}), vec!["take_id","threshold_dbfs","always_include"], true),
        tool("fader", "Set a fader by value 0..1, absolute level in dB with db, or relative change in dB with change_db; supply exactly one. Returns the before and after level in dB and position 0..1 as reported by the mixer, and refuses dB forms when the provider has no fader law. With fade_ms the fader takes that time; a hand on it ends the fade.", json!({"target":target,"value":{"type":"number","minimum":0,"maximum":1,"description":"Fader position from 0 to 1."},"db":{"type":"number","description":"Absolute fader level in dB."},"change_db":{"type":"number","description":"Relative change in dB from the level the mixer last reported."},"fade_ms":{"type":"integer","minimum":0,"maximum":60000}}), vec!["target"], false),
        tool("send", "Set a send from one strip to a bus, effect or matrix with db in dB or change_db in dB, on, and tap choices together; all values are checked before the first write. Returns before and after levels in dB and states.", json!({"target":target,"destination":{"type":"string","minLength":1,"description":"Send destination stable key or name, for example bus/02, bus 2 or Monitor 2."},"db":{"type":"number","description":"Absolute send level in dB."},"change_db":{"type":"number","description":"Relative change in dB from the level the mixer last reported."},"on":boolean,"tap":{"description":"Send tap value or label from describe."}}), vec!["target","destination"], false),
        tool("sends", "List every send to one destination or every send from one strip with level in dB, on and tap. Supply exactly one of destination or target, by key or name.", json!({"destination":{"type":"string","minLength":1,"description":"Send destination stable key or name, for example bus/02, bus 2 or Monitor 2."},"target":target}), vec![], true),
        tool("meters", "Sample strip, output and dynamics meters for 1..10 seconds (default 2); answer peak and average dB per strip, count quiet strips below -80 dB unless requested, include output meters and gate/compressor reduction where supported, and mark readings older than 1 second.", json!({"targets":{"type":"array","minItems":1,"items":{"type":"string","minLength":1,"description":"Strip name or key; omit for all strips."}},"seconds":{"type":"integer","minimum":1,"maximum":10}}), vec![], true),
        tool("diagnose", "Explain why a strip has no sound with ordered link, mute, mute-group/DCA, fader, assignment/send, destination/main, gate, input-signal and source-patch checks; report the first problem and what was not checked.", json!({"target":target,"destination":{"type":"string","minLength":1,"description":"Optional send destination name or key."}}), vec!["target"], true),
        tool("check_mix", "List mix findings with severity, code, key, name and message for signal on a muted strip, high or clipping peaks, main mute, phantom without signal, duplicate names, solo, active mute group and average compressor reduction above 12 dB; include what was not checked.", json!({}), vec![], true),
        tool("param", "Set a provider parameter using a strip key or name and an advertised field; values use the unit from describe. Unsupported values are rejected by the host.", json!({"target":target,"field":{"type":"string","minLength":1},"value":{}}), vec!["target","field","value"], false),
        tool("connect", "Explicitly connect the existing host using a registered driver. No default driver is selected by this client.", json!({"driver":{"type":"string","minLength":1},"addr":{"type":"string","minLength":1}}), vec!["driver"], false),
        tool("disconnect", "Disconnect the mixer owned by the existing host.", json!({}), vec![], false),
        tool("local_api", "Advanced local administrator access to existing GUI HTTP contracts, including remote access settings and host administration, for relative /api/ GET or POST paths only. Direct POST has no automation idempotency wrapper; include the endpoint's own request_id where supported and inspect state after uncertain writes.", json!({"method":{"type":"string","enum":["GET","POST"]},"path":{"type":"string","minLength":1},"body":{"type":"object"}}), vec!["method","path"], false),
        tool("host_status", "Read local host identity, recorder state and remote access configuration.", json!({}), vec![], true),
        tool("host_shutdown", "Shut down only the existing local OpenFader host after explicitly stopping transport and recovering routing. Refuses active capture, pending transitions or non-live input mode.", json!({}), vec![], false),
        tool("engine_command", "Run any typed engine command supported by the GUI with a temporary client; use CLI console for persistent locks, focus, subscriptions and gestures. Provider validation and host restrictions still apply.", json!({"command":{"type":"object","required":["cmd"],"properties":{"cmd":{"type":"string","enum":openfader_engine::protocol::Cmd::known_tags()}},"additionalProperties":true}}), vec!["command"], false),
        tool("recorder_command", "Run any existing GUI recorder action for interface or monitor setup, recording, playback, soundcheck, take import/export, recovery or deletion; arguments follow that action's schema. Local paths refer to the host and host device/routing constraints apply.", json!({"action":{"type":"string","enum":RECORDER_ACTIONS},"args":{"type":"object"}}), vec!["action","args"], false),
        tool("recorder_devices", "Read the current discovered audio interface catalogue.", json!({}), vec![], true),
        tool("recorder_refresh_devices", "Rescan host audio interfaces; device availability may change.", json!({}), vec![], true),
        tool("recorder_takes", "List stored recordings and manifests.", json!({}), vec![], true),
        tool("recorder_inspect", "Inspect recording integrity without changing a take.", json!({"take_id":{"type":"string","minLength":1}}), vec!["take_id"], true),
        tool("recorder_waveform", "Read a bounded waveform preview of a recording.", json!({"take_id":{"type":"string","minLength":1},"start_frame":{"type":"integer","minimum":0},"end_frame":{"type":"integer","minimum":0},"buckets":{"type":"integer","minimum":1}}), vec!["take_id","start_frame","end_frame","buckets"], true),
        tool("recorder_state", "Observe host recorder state independently of a network mixer.", json!({}), vec![], true),
        tool("recorder_stop", "Stop the host recorder transport and finalize capture when recording.", json!({}), vec![], false),
        tool("recorder_start", "Start recording with an explicitly supplied take ID on the selected host audio interface.", json!({"take_id":{"type":"string","minLength":1},"name":{"type":"string","minLength":1}}), vec!["take_id"], false),
    ]
}
/// Whether a tool only looks.
pub fn reads(name: &str) -> bool {
    tools().iter().any(|tool| tool.name == name && tool.read)
}
pub fn validate(name: &str, args: &Value) -> Result<()> {
    let t = tools()
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| Failure::usage("Unknown tool."))?;
    let object = args
        .as_object()
        .ok_or_else(|| Failure::usage("Arguments must be an object."))?;
    if t.required.iter().any(|k| !object.contains_key(*k)) {
        return Err(Failure::usage("Missing required argument."));
    }
    for (key, value) in object {
        let schema = t
            .properties
            .get(key)
            .ok_or_else(|| Failure::usage(format!("Unknown argument {key}.")))?;
        let valid = match schema["type"].as_str() {
            Some("string") => value
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 4096),
            Some("boolean") => value.is_boolean(),
            Some("object") => value.is_object(),
            Some("array") => value.as_array().is_some_and(|items| {
                items.len() >= schema["minItems"].as_u64().unwrap_or(0) as usize
                    && items.len() <= 4096
                    && items
                        .iter()
                        .all(|item| match schema["items"]["type"].as_str() {
                            Some("integer") => item.as_u64().is_some(),
                            Some("string") => item
                                .as_str()
                                .is_some_and(|s| !s.is_empty() && s.len() <= 4096),
                            _ => true,
                        })
            }),
            Some("integer") => value.as_u64().is_some_and(|n| {
                n >= schema["minimum"].as_u64().unwrap_or(0)
                    && n <= schema["maximum"].as_u64().unwrap_or(u64::MAX)
            }),
            Some("number") => value.as_f64().is_some_and(|n| {
                n.is_finite()
                    && n >= schema["minimum"].as_f64().unwrap_or(f64::MIN)
                    && n <= schema["maximum"].as_f64().unwrap_or(f64::MAX)
            }),
            _ => true,
        };
        if !valid
            || schema["enum"]
                .as_array()
                .is_some_and(|values| !values.contains(value))
        {
            return Err(Failure::usage(format!("Invalid argument {key}.")));
        }
    }
    if name == "local_api" {
        crate::host::validate_api(
            args["method"].as_str().unwrap(),
            args["path"].as_str().unwrap(),
        )?;
        if args["method"] == "GET" && args.get("body").is_some() {
            return Err(Failure::usage("GET requests cannot have a body."));
        }
    }
    if name == "engine_command" {
        crate::input::engine(&args["command"])?;
    }
    if name == "recorder_command"
        && !args["action"]
            .as_str()
            .is_some_and(|action| RECORDER_ACTIONS.contains(&action))
    {
        return Err(Failure::usage(
            "Unknown recorder action; use an existing recorder actor action.",
        ));
    }
    if name == "recorder_waveform" && args["end_frame"].as_u64() < args["start_frame"].as_u64() {
        return Err(Failure::usage("end_frame must be at least start_frame."));
    }
    if name == "recording_export_sections" {
        if object.contains_key("channels") {
            if object.contains_key("active_threshold_dbfs") {
                return Err(Failure::usage(
                    "Choose explicit channels or automatic threshold, not both.",
                ));
            }
        } else if !object.contains_key("mix_channels")
            || !object.contains_key("active_threshold_dbfs")
        {
            return Err(Failure::usage(
                "Automatic selection requires mix_channels and active_threshold_dbfs.",
            ));
        }
    }
    if name == "fader" {
        let forms = ["value", "db", "change_db"]
            .into_iter()
            .filter(|key| object.contains_key(*key))
            .count();
        if forms != 1 {
            return Err(Failure::usage(
                "Supply exactly one of value, db or change_db.",
            ));
        }
    }
    if name == "send" {
        if object.contains_key("db") && object.contains_key("change_db") {
            return Err(Failure::usage("Supply db or change_db, not both."));
        }
        if !["db", "change_db", "on", "tap"]
            .into_iter()
            .any(|key| object.contains_key(key))
        {
            return Err(Failure::usage(
                "Supply at least one of db, change_db, on or tap.",
            ));
        }
        if let Some(tap) = object.get("tap") {
            let ok = match tap {
                Value::String(text) => !text.is_empty() && text.len() <= 4096,
                Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
                _ => false,
            };
            if !ok {
                return Err(Failure::usage("tap must be a choice number or label."));
            }
        }
    }
    if name == "sends" && object.contains_key("destination") == object.contains_key("target") {
        return Err(Failure::usage("Supply exactly one of destination or target."));
    }
    if matches!(name, "scene_recall" | "scene_save") {
        let numbered = object.contains_key("n");
        let show = object.contains_key("show");
        let named = object.contains_key("name");
        if numbered && show
            || !numbered && !show && !named
            || show && !named
            || name == "scene_save" && !named
        {
            return Err(Failure::usage(
                "Supply n, show and name, or a local scene name for a scene.",
            ));
        }
        if name == "scene_recall" && numbered && named {
            return Err(Failure::usage(
                "Numbered scene recall takes n, without name.",
            ));
        }
    }
    Ok(())
}
pub async fn execute(
    host: &Host,
    name: &str,
    args: Value,
    press: impl Into<Press<'_>>,
) -> Result<Value> {
    let id = press.into();
    validate(name, &args)?;
    match name {
        "status" | "list" => {
            let state = host.get("/api/automation/v1/state").await?;
            if state["version"] != 1 || !state["frames"].is_array() {
                return Err(Failure::unavailable("Invalid automation state."));
            }
            if name == "status" {
                return Ok(state);
            }
            let frames: Vec<Value> = state["frames"]
                .as_array()
                .unwrap()
                .iter()
                // The link says whether the mixer still answers.
                .filter(|v| matches!(v["type"].as_str(), Some("state" | "link" | "sync_epoch")))
                .cloned()
                .collect();
            Ok(json!({"version":1,"status":state["status"],"frames":frames}))
        }
        "snapshot_history" => {
            let mut path = "/api/automation/v1/snapshot-history".to_owned();
            if let Some(cursor) = args.get("cursor") {
                let encoded: String = cursor
                    .to_string()
                    .bytes()
                    .map(|byte| {
                        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~')
                        {
                            (byte as char).to_string()
                        } else {
                            format!("%{byte:02X}")
                        }
                    })
                    .collect();
                path.push_str("?cursor=");
                path.push_str(&encoded);
            }
            host.get(&path).await
        }
        "local_api" => {
            host.api(
                args["method"].as_str().unwrap(),
                args["path"].as_str().unwrap(),
                args.get("body").cloned(),
            )
            .await
        }
        "host_status" => Ok(
            json!({"host":host.get("/api/recorder/v1/host").await?,"recorder":host.get("/api/recorder/v1/state").await?,"access":host.get("/api/remote/v1/status").await?}),
        ),
        "host_shutdown" => {
            let state = host.get("/api/recorder/v1/state").await?;
            validate_shutdown(&state)?;
            host.api("POST", "/api/recorder/v1/shutdown", Some(json!({})))
                .await
        }
        "engine_command" => host.command("engine", args, id).await,
        "recording_mark"
        | "recording_annotations"
        | "recording_export_sections"
        | "recording_analyze_channels" => {
            let action = match name {
                "recording_mark" => "annotate",
                "recording_annotations" => "list_annotations",
                "recording_analyze_channels" => "analyze_channels",
                _ => "export_sections",
            };
            host.command("recorder", json!({"action":action,"args":args}), id)
                .await
        }
        "recorder_command" => host.command("recorder", args, id).await,
        "recorder_state" => host.get("/api/recorder/v1/state").await,
        "recorder_devices" => host.get("/api/recorder/v1/devices").await,
        "recorder_refresh_devices" => {
            host.query("/api/recorder/v1/devices/refresh", json!({}))
                .await
        }
        "recorder_takes" => host.get("/api/recorder/v1/takes").await,
        "recorder_inspect" => host.query("/api/recorder/v1/inspect", args).await,
        "recorder_waveform" => host.query("/api/recorder/v1/waveform", args).await,
        "recorder_stop" => {
            host.command("recorder", json!({"action":"stop","args":args}), id)
                .await
        }
        "recorder_start" => {
            host.command(
                "recorder",
                json!({"action":"start_recording","args":args}),
                id,
            )
            .await
        }
        "scenes" => host.command("scene_list", args, id).await,
        "snapshots" => host.command("snapshot_current", args, id).await,
        _ => host.command(name, args, id).await,
    }
}
fn validate_shutdown(state: &Value) -> Result<()> {
    if state["input_mode"] != "live"
        || state["transport"] != "stopped"
        || state["soundcheck_pending"] == true
        || state["monitor_pending"] == true
        || state["capture_pending"] == true
    {
        return Err(Failure::usage("Stop recorder transport explicitly with recording stop-transport, finish pending operations and return inputs to live mode before shutting down the host."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotation_exports_require_actual_channel_indices_without_unsupported_flags() {
        assert!(validate(
            "recording_export_sections",
            &json!({"take_id":"take","channels":[0,7]})
        )
        .is_ok());
        for args in [
            json!({"take_id":"take","channels":[]}),
            json!({"take_id":"take","channels":[-1]}),
            json!({"take_id":"take","channels":[0],"format":"wav"}),
            json!({"take_id":"take","channels":[0],"labels":["Sermon"]}),
        ] {
            assert!(validate("recording_export_sections", &args).is_err());
        }
        assert!(validate("recording_mark", &json!({"label":"Prayer"})).is_ok());
        assert!(validate(
            "mute_toggle",
            &json!({"target":"ret/07","expected_muted":true})
        )
        .is_ok());
        assert!(validate("mute_toggle", &json!({"target":"ret/07"})).is_err());
    }
    #[test]
    fn advanced_operations_validate_api_scope_and_shutdown_state() {
        for path in [
            "https://example.com/api/state",
            "//example.com/api/state",
            "/ws",
            "/api/../ws",
            "/api/thing#fragment",
        ] {
            assert!(
                validate("local_api", &json!({"method":"POST","path":path,"body":{}})).is_err(),
                "{path}"
            );
        }
        assert!(validate(
            "local_api",
            &json!({"method":"GET","path":"/api/remote/v1/status"})
        )
        .is_ok());
        assert!(validate(
            "local_api",
            &json!({"method":"GET","path":"/api/remote/v1/status","body":{}})
        )
        .is_err());
        assert!(validate(
            "recorder_command",
            &json!({"action":"configure_monitor","args":{"config":{}}})
        )
        .is_ok());
        assert!(validate(
            "recorder_command",
            &json!({"action":"shell","args":{"command":"true"}})
        )
        .is_err());
        assert!(validate(
            "engine_command",
            &json!({"command":{"cmd":"not_a_command"}})
        )
        .is_err());
        assert!(validate("engine_command", &json!({"command":{"cmd":"info"}})).is_ok());
        assert!(validate(
            "recorder_waveform",
            &json!({"take_id":"take","start_frame":10,"end_frame":0,"buckets":4})
        )
        .is_err());
        assert!(validate_shutdown(&json!({"input_mode":"live","transport":"stopped"})).is_ok());
        for state in [
            json!({"input_mode":"live","transport":"recording"}),
            json!({"input_mode":"soundcheck","transport":"stopped"}),
            json!({"input_mode":"live","transport":"stopped","soundcheck_pending":true}),
            json!({}),
        ] {
            assert!(validate_shutdown(&state).is_err());
        }
    }
    #[test]
    fn rejects_ambiguous_and_invalid_writes() {
        for (name, args) in [
            ("fader", json!({"target":"ch/01","value":1.1})),
            ("mute", json!({"target":"ch/01","muted":"toggle"})),
            ("mute_group", json!({"group":0,"muted":true})),
            ("scene_recall", json!({"n":1,"show":"s","name":"n"})),
            ("scene_recall", json!({"show":"s"})),
            ("disconnect", json!({"raw":"quit"})),
            ("raw", json!({})),
        ] {
            assert!(validate(name, &args).is_err(), "{name}: {args}");
        }
        assert!(validate("scene_recall", &json!({"show":"s","name":"n","fade_ms":50})).is_ok());
        assert!(validate("fader", &json!({"target":"rtn/01","value":0.0})).is_ok());
    }
}
