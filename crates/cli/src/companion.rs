//! Versioned local Companion bridge. Credentials never cross stdio.
use crate::{
    host::{Failure, Host, Result},
    operations,
};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::io::BufReader;
use tokio_tungstenite::tungstenite::Message;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
/// Stable schema; strip keys and group identities come only from the provider.
/// Values retain provenance. A live host is not evidence of a connected mixer.
pub(crate) fn normalize(instance: &str, state: &Value, recorder: Value) -> Value {
    let frames = state["frames"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let latest = |kind: &str| {
        frames
            .iter()
            .rev()
            .find(|f| f["type"] == kind)
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut strips = Map::new();
    for strip in latest("state")["strips"].as_array().into_iter().flatten() {
        if let Some(key) = strip["key"].as_str() {
            strips.insert(key.into(), json!({"key":key,"name":strip["name"],"muted":strip["muted"],"fader":strip["fader"],"authority":{},"values":{}}));
        }
    }
    let mut groups = Map::new();
    for frame in frames {
        if let Some(strip) = frame["key"].as_str().and_then(|key| strips.get_mut(key)) {
            if frame["type"] == "params" {
                if let Some(values) = frame["values"].as_object() {
                    for (field, value) in values {
                        strip["values"][field] = value.clone();
                        strip["authority"][field] = frame["authority"][field].clone();
                        if matches!(field.as_str(), "muted" | "mute" | "fader" | "name") {
                            let field = if field == "mute" { "muted" } else { field };
                            strip[field] = value.clone();
                        }
                    }
                }
            }
        }
        if matches!(
            frame["type"].as_str(),
            Some("mute_group" | "mute_group_name")
        ) {
            if let Some(raw_group) = frame["group"].as_u64() {
                let group = raw_group + 1;
                let entry = groups.entry(group.to_string()).or_insert_with(
                    || json!({"group":group,"raw_group":raw_group,"muted":null,"name":null}),
                );
                if frame["type"] == "mute_group" {
                    entry["muted"] = frame["muted"].clone();
                } else {
                    entry["name"] = frame["name"].clone();
                }
            }
        }
    }
    let link = latest("link");
    json!({"schema":"openfader.companion","version":1,"type":"feedback","instance_id":instance,
        "observed_at_ms":now_ms(),"host":"connected","stale":false,"mixer_connected":link["state"] == "connected",
        "link":link,"epoch":latest("sync_epoch")["epoch"],"strips":strips,"mute_groups":groups,
        "annotations":state["annotations"],"snapshot_history":state["snapshot_history"],
        "snapshots":latest("native_snapshots"),"shows":latest("shows"),"scenes":latest("scenes"),"caps":latest("caps"),"recorder":recorder})
}
fn unavailable(error: &str) -> Value {
    json!({"schema":"openfader.companion","version":1,"type":"feedback","observed_at_ms":now_ms(),
        "host":"disconnected","stale":true,"mixer_connected":false,"error":error,
        "strips":{},"mute_groups":{},"snapshots":null,"recorder":null})
}
fn response(id: &Value, instance: &str, result: Result<Value>) -> Value {
    let result = result.unwrap_or_else(|f| json!({"ok":false,"status":match f.code {4=>"uncertain",3=>"unavailable",_=>"rejected"},"error":f.message}));
    json!({"schema":"openfader.companion","version":1,"type":"result","request_id":id,"instance_id":instance,"result":result})
}
fn validate_request<'a>(request: &'a Value, instance: &str) -> Result<(&'a str, Value, String)> {
    if request["instance_id"] != instance {
        return Err(Failure::usage("Host instance changed or absent; refresh feedback before issuing a new action. Old mutations are never replayed."));
    }
    let id = request["request_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 80 && !id.chars().any(char::is_control))
        .ok_or_else(|| {
            Failure::usage("request_id must be 1..80 bytes without control characters.")
        })?;
    let operation = request["operation"]
        .as_str()
        .ok_or_else(|| Failure::usage("operation is required."))?;
    // Raw HTTP, host shutdown and raw engine commands are administrator CLI/MCP
    // operations, not part of the unattended button bridge.
    if matches!(operation, "local_api" | "engine_command" | "host_shutdown") {
        return Err(Failure::usage(
            "Administrator operation unavailable on Companion bridge.",
        ));
    }
    let args = request.get("args").cloned().unwrap_or_else(|| json!({}));
    operations::validate(operation, &args)?;
    Ok((operation, args, id.into()))
}

pub async fn run(path: &Path, timeout: Duration) -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin());
    let (tx, mut results) = tokio::sync::mpsc::channel::<Value>(32);
    let mut timer = tokio::time::interval(Duration::from_millis(750));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut host: Option<Arc<Host>> = None;
    let mut socket: Option<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    > = None;
    let mut pending = tokio::task::JoinSet::new();
    println!("{}", unavailable("Discovering the local OpenFader host."));
    loop {
        tokio::select! {
            line = crate::mcp::read_message(&mut input) => {
                let Some(line) = line.map_err(|_| Failure::usage("Invalid bridge input."))? else { break; };
                let request: Value = match serde_json::from_slice(&line) { Ok(v) => v, Err(_) => { println!("{}",response(&Value::Null,"",Err(Failure::usage("Invalid request JSON.")))); continue; } };
                let Some(current) = host.clone() else { println!("{}",response(&request["request_id"],"",Err(Failure::unavailable("Host disconnected; action was not sent.")))); continue; };
                match validate_request(&request, current.instance()) {
                    Ok((operation,args,id)) if pending.len() < 16 => {
                        let operation = operation.to_owned();
                        let tx = tx.clone();
                        pending.spawn(async move {
                            let result = operations::execute(&current,&operation,args,&id).await;
                            let _ = tx.send(response(&json!(id),current.instance(),result)).await;
                        });
                    }
                    Ok(_) => println!("{}",response(&request["request_id"],current.instance(),Err(Failure::unavailable("Bridge busy; action was not sent.")))),
                    Err(error) => println!("{}",response(&request["request_id"],current.instance(),Err(error))),
                }
            }
            Some(result) = results.recv() => println!("{result}"),
            Some(_) = pending.join_next(), if !pending.is_empty() => {},
            frame = async { socket.as_mut().expect("guarded socket").next().await }, if socket.is_some() => {
                match frame {
                    Some(Ok(Message::Ping(bytes))) => { if let Some(s) = socket.as_mut() { let _ = s.send(Message::Pong(bytes)).await; } }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                        socket = None; host = None;
                        println!("{}",unavailable("Host session closed; rediscovering. Pending actions will not be replayed."));
                    }
                    _ => {}
                }
            }
            _ = timer.tick() => {
                if host.is_none() {
                    match Host::discover(path, timeout.min(Duration::from_secs(2))).await {
                        Ok(current) => match current.socket().await {
                            Ok(mut session) => {
                                if session.send(Message::Text(json!({"cmd":"hello","binary_meters":false}).to_string().into())).await.is_ok() {
                                    socket = Some(session); host = Some(Arc::new(current));
                                }
                            }
                            Err(error) => println!("{}",unavailable(&error.message)),
                        },
                        Err(error) => { println!("{}",unavailable(&error.message)); continue; }
                    }
                }
                if let Some(current) = &host {
                    let state = current.get("/api/automation/v1/state").await;
                    let recorder = current.get("/api/recorder/v1/state").await;
                    match (state,recorder) {
                        (Ok(state),Ok(recorder)) if state["version"] == 1 && state["frames"].is_array() => println!("{}",normalize(current.instance(),&state,recorder)),
                        _ => {
                            println!("{}",unavailable("Feedback refresh failed; retained values are stale."));
                            socket = None; host = None;
                        }
                    }
                }
            }
        }
    }
    // Await no mutation on shutdown: cancellation cannot undo a dispatched action.
    pending.abort_all();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_preserves_real_targets_and_unknowns() {
        let state = json!({"frames":[{"type":"link","state":"reconnecting"},{"type":"state","strips":[{"key":"rtn/07","name":"Long return","muted":false}]},{"type":"params","key":"rtn/07","values":{"mute":true},"authority":{"mute":"accepted"}},{"type":"mute_group_name","group":8,"name":"Actual group"},{"type":"mute_group","group":8,"muted":true}]});
        let value = normalize("instance", &state, json!({"transport":"recording"}));
        assert_eq!(value["mixer_connected"], false);
        assert_eq!(value["strips"]["rtn/07"]["muted"], true);
        assert_eq!(value["strips"]["rtn/07"]["authority"]["mute"], "accepted");
        assert_eq!(value["mute_groups"]["9"]["muted"], true);
        assert!(value["snapshots"].is_null());
    }
    #[test]
    fn actions_cannot_replay_across_restart_or_without_outer_id() {
        let request = json!({"instance_id":"old","request_id":"button1","operation":"mute","args":{"target":"rtn/07","muted":false}});
        assert!(validate_request(&request, "new").is_err());
        assert!(validate_request(&request, "old").is_ok());
        let mut request = request;
        request["request_id"] = Value::Null;
        assert!(validate_request(&request, "old").is_err());
    }
}
