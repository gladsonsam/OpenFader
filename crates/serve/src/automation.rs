//! Local automation adapter. All mixer operations enter the existing engine;
//! this module owns transport receipts and replay protection, not driver logic.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use openfader_core::seen::Seen;
use openfader_engine::{ClientHandle, Engine};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};

use crate::{
    error_reply, recorder::Recorder, recorder_authorized, recording_annotations::AnnotationService,
    AppState,
};

mod checks;
mod history;
mod lanes;
mod levels;
mod names;
mod read;
mod sample;
use history::History;
use lanes::{Lanes, Turn};

/// Only requests that run now count here, so a long show does not reach it.
const RUNNING: usize = 256;
const RUNNING_BYTES: usize = 512 * 1024 * 1024;
/// How long an answer can be asked for again. Above either limit the oldest
/// ones go earlier.
const KEEP: Duration = Duration::from_secs(600);
const KEPT: usize = 16 * 1024;
const KEPT_BYTES: usize = 128 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(60);
/// A press that says when it was made starts within this time or not at all.
/// The mixer may then be silent for up to a second more.
const START_WITHIN: Duration = Duration::from_secs(2);
/// How long a request waits for the one that its client sent before it.
const ARRIVES: Duration = Duration::from_millis(300);
/// How long a recall may take on top of its fade.
const RECALL: Duration = Duration::from_secs(90);
const LATE: &str = "The host was busy or away for too long; nothing was done";
const REPLACED: &str =
    "Presses came faster than they could be done; a later one of this control replaced it";

fn receipt(id: &str, status: &str, result: Value, error: Option<String>) -> Value {
    let ok = matches!(status, "completed" | "confirmed" | "committed");
    let mut value = json!({"version":1,"request_id":id,"status":status,"ok":ok,"result":result});
    if let Some(error) = error {
        value["error"] = json!(error);
    }
    value
}
/// Receipt for a recorder or annotation reply: completed only when it is `ok`.
fn outcome_receipt(id: &str, result: Value) -> Value {
    let status = if result["ok"] == true {
        "completed"
    } else {
        "uncertain"
    };
    let error = result["error"].as_str().map(str::to_owned);
    receipt(id, status, result, error)
}
fn rejected(id: &str, error: impl Into<String>) -> Value {
    receipt(id, "rejected", Value::Null, Some(error.into()))
}
/// Host time, which does not jump. A client reads it with the state and says
/// with it when a key was pressed.
fn clock() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}
/// When the request was made, if the client says so.
fn made(request: &Value) -> Option<Instant> {
    let made = clock() + Duration::from_millis(request["made_ms"].as_u64()?.min(1 << 40));
    Some(made.min(Instant::now()))
}
/// The time that a request asks its recall to take.
fn fade(request: &Value) -> Duration {
    let ms = request["args"]["fade_ms"].as_u64().unwrap_or(0);
    Duration::from_millis(ms.min(60_000))
}
/// Whether a request that says when it was made has waited too long.
pub(crate) fn late(request: &Value) -> bool {
    made(request).is_some_and(|made| made.elapsed() > START_WITHIN)
}

struct Entry {
    request: Arc<Value>,
    reply: watch::Sender<Option<Value>>,
    bytes: usize,
}
/// Every request that runs, and the answers of those that ended lately.
struct Requests {
    entries: HashMap<String, Entry>,
    /// Those that ended, the oldest first.
    ended: VecDeque<(Instant, String)>,
    /// Those whose answers are gone. They are never run again.
    gone: Seen,
    /// Those that came and were refused at once. The next one does not wait
    /// for them.
    refused: Seen,
    running_bytes: usize,
    ended_bytes: usize,
}
impl Default for Requests {
    fn default() -> Self {
        Self {
            entries: Default::default(),
            ended: Default::default(),
            gone: Seen::new(1 << 18),
            refused: Seen::new(1 << 10),
            running_bytes: 0,
            ended_bytes: 0,
        }
    }
}
impl Requests {
    fn end(&mut self, id: &str, result: Value) {
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        self.running_bytes -= entry.bytes;
        entry.bytes += result.to_string().len();
        self.ended_bytes += entry.bytes;
        entry.reply.send_replace(Some(result));
        self.ended.push_back((Instant::now(), id.to_owned()));
        self.tidy();
    }
    fn tidy(&mut self) {
        while let Some((at, _)) = self.ended.front() {
            let full =
                self.ended.len() > KEPT || (self.ended_bytes > KEPT_BYTES && self.ended.len() > 1);
            if !full && at.elapsed() < KEEP {
                break;
            }
            let Some((_, id)) = self.ended.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&id) {
                self.ended_bytes -= entry.bytes;
            }
            self.gone.insert(id.as_str());
        }
    }
    fn arrived(&self, id: &str) -> bool {
        self.entries.contains_key(id) || self.gone.contains(id) || self.refused.contains(id)
    }
    fn running(&self) -> usize {
        self.entries.len() - self.ended.len()
    }
}
type Shared = Arc<Mutex<Requests>>;

#[derive(Clone)]
pub(crate) struct Automation {
    requests: Shared,
    /// Rings when a request is admitted or refused.
    admitted: Arc<Notify>,
    jobs: mpsc::Sender<Job>,
    annotations: Option<AnnotationService>,
    history: History,
}
struct Job {
    id: String,
    request: Arc<Value>,
    requests: Shared,
    history: History,
    ended: bool,
}
impl Job {
    fn end(mut self, result: Value) {
        self.ended = true;
        self.requests.lock().unwrap().end(&self.id, result);
    }
    fn reject(self, error: &str) {
        let result = rejected(&self.id, error);
        self.end(result);
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if !self.ended {
            let error = "Automation task failed; inspect state before another action";
            let result = receipt(&self.id, "uncertain", Value::Null, Some(error.into()));
            if let Ok(mut requests) = self.requests.lock() {
                requests.end(&self.id, result);
            }
        }
    }
}

impl Automation {
    pub(crate) fn start(engine: Arc<Engine>, recorder: Option<Recorder>, sim_only: bool) -> Self {
        #[cfg(not(test))]
        let annotations =
            recorder
                .as_ref()
                .zip(crate::recorder::data_dir())
                .map(|(recorder, root)| {
                    AnnotationService::start(engine.clone(), recorder.clone(), root)
                });
        #[cfg(test)]
        let annotations: Option<AnnotationService> = None;
        let recorder_annotations = annotations.clone();
        let (jobs, mut rx) = mpsc::channel::<Job>(RUNNING);
        clock();
        let mut lanes = Lanes::start(engine, sim_only);
        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                if late(&job.request) {
                    job.reject(LATE);
                    continue;
                }
                if job.request["action"] == "recorder" {
                    let annotation_action = job.request["args"]["action"].as_str().unwrap_or("");
                    if AnnotationService::answers(annotation_action) {
                        let service = recorder_annotations.clone();
                        tokio::spawn(async move {
                            let result = match service {
                                Some(service) => {
                                    service
                                        .request(
                                            &job.id,
                                            job.request["args"]["action"].as_str().unwrap_or(""),
                                            &job.request["args"]["args"],
                                        )
                                        .await
                                }
                                None => {
                                    json!({"ok":false,"error":"Annotation service unavailable"})
                                }
                            };
                            let value = outcome_receipt(&job.id, result);
                            job.end(value);
                        });
                        continue;
                    }
                    // Synchronous mailbox admission preserves Start/Stop order,
                    // independently of pending mixer work or earlier replies.
                    let submitted = recorder
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Recorder unavailable"))
                        .and_then(|recorder| {
                            recorder_command(&job.id, &job.request)
                                .map(|command| recorder.enqueue(command))
                        });
                    match submitted {
                        Ok(reply) => {
                            let annotations = recorder_annotations.clone();
                            let starts_or_stops = matches!(
                                annotation_action,
                                "start_recording" | "stop" | "stop_recording"
                            );
                            tokio::spawn(async move {
                                let result = reply.await.unwrap_or_else(
                                    |_| json!({"error":"recorder worker unavailable"}),
                                );
                                if starts_or_stops {
                                    if let Some(service) = &annotations {
                                        service.wake();
                                    }
                                }
                                let result = outcome_receipt(&job.id, result);
                                job.end(result);
                            });
                        }
                        Err(error) => job.reject(&error.to_string()),
                    }
                } else {
                    lanes.place(job);
                }
            }
        });
        Self {
            requests: Default::default(),
            admitted: Default::default(),
            jobs,
            annotations,
            history: History::default(),
        }
    }

    pub(crate) fn annotation_service(&self) -> Option<AnnotationService> {
        self.annotations.clone()
    }

    /// Requests come on connections of their own and can overtake each other.
    /// Wait a moment for the one that was sent before.
    async fn arrival(&self, before: &str) {
        let arrived = async {
            loop {
                let next = self.admitted.notified();
                tokio::pin!(next);
                next.as_mut().enable();
                if self.requests.lock().unwrap().arrived(before) {
                    return;
                }
                next.await;
            }
        };
        let _ = tokio::time::timeout(ARRIVES, arrived).await;
    }

    /// Start a request, or find the one that has this ID.
    fn admit(&self, id: &str, request: Value) -> Result<watch::Receiver<Option<Value>>, Value> {
        let mut requests = self.requests.lock().unwrap();
        requests.tidy();
        if let Some(entry) = requests.entries.get(id) {
            if *entry.request != request {
                return Err(rejected(
                    id,
                    "request_id already belongs to a different request",
                ));
            }
            return Ok(entry.reply.subscribe());
        }
        if requests.gone.contains(id) {
            return Err(receipt(
                id,
                "uncertain",
                Value::Null,
                Some("This request was handled before and its answer is no longer kept; nothing was done again".into()),
            ));
        }
        if late(&request) {
            return Err(rejected(id, LATE));
        }
        let bytes = request.to_string().len();
        if requests.running() >= RUNNING || requests.running_bytes + bytes > RUNNING_BYTES {
            return Err(rejected(id, "Too many requests at once; nothing queued"));
        }
        let Ok(place) = self.jobs.try_reserve() else {
            return Err(rejected(
                id,
                "Automation queue full or unavailable; nothing queued",
            ));
        };
        let request = Arc::new(request);
        let (reply, rx) = watch::channel(None);
        requests.running_bytes += bytes;
        requests.entries.insert(
            id.to_owned(),
            Entry {
                request: request.clone(),
                reply,
                bytes,
            },
        );
        place.send(Job {
            id: id.to_owned(),
            request,
            requests: self.requests.clone(),
            history: self.history.clone(),
            ended: false,
        });
        self.admitted.notify_waiters();
        Ok(rx)
    }

    async fn request(&self, mut request: Value) -> Value {
        let id = request["request_id"].as_str().unwrap_or("").to_owned();
        if id.is_empty() || id.len() > 80 || id.chars().any(char::is_control) {
            return rejected(
                &id,
                "request_id must contain 1–80 bytes without control characters",
            );
        }
        if !request["args"].is_object() || !request["action"].is_string() {
            return rejected(&id, "action and an args object are required");
        }
        if request.get("made_ms").is_some_and(|made| !made.is_u64()) {
            return rejected(&id, "made_ms must be a time of this host");
        }
        // Not a part of the request: a repeat can come after another one.
        let before = request.as_object_mut().and_then(|r| r.remove("after"));
        if let Some(before) = before.as_ref().and_then(Value::as_str) {
            if !late(&request) {
                self.arrival(before).await;
            }
        }
        let patience = WAIT + fade(&request);
        let mut rx = match self.admit(&id, request) {
            Ok(rx) => rx,
            Err(refusal) => {
                self.requests.lock().unwrap().refused.insert(id.as_str());
                self.admitted.notify_waiters();
                return refusal;
            }
        };
        let wait = async {
            loop {
                if let Some(value) = rx.borrow().clone() {
                    return value;
                }
                if rx.changed().await.is_err() {
                    return receipt(
                        &id,
                        "uncertain",
                        Value::Null,
                        Some("Automation worker unavailable".into()),
                    );
                }
            }
        };
        tokio::time::timeout(patience, wait).await.unwrap_or_else(|_| receipt(&id, "uncertain", Value::Null,
            Some("Still pending; repeat the identical request_id to retrieve its outcome, never use a new ID to retry".into())))
    }
}

/// Automation is local-host only; any other caller gets this reply.
fn deny_remote(app: &AppState, headers: &HeaderMap) -> Option<(StatusCode, Json<Value>)> {
    (app.remote_audience || app.recorder_token.is_none() || !recorder_authorized(app, headers))
        .then(|| {
            error_reply(
                StatusCode::UNAUTHORIZED,
                "local host authorization required",
            )
        })
}

pub(crate) async fn state(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if let Some(denied) = deny_remote(&app, &headers) {
        return denied;
    }
    let result = tokio::time::timeout(WAIT, async {
        let mut client = app
            .engine
            .attach_to_read(Some("Automation status".into()))
            .await;
        let _ = client
            .send_json(r#"{"cmd":"hello","binary_meters":false}"#)
            .await;
        drain(&mut client)
    })
    .await;
    match result {
        Ok(frames) => {
            let annotations = match app
                .automation
                .as_ref()
                .and_then(Automation::annotation_service)
            {
                Some(service) => service.status().await,
                None => json!({"available":false,"reason":"Annotation service unavailable"}),
            };
            let history = app.engine.snapshot_history(None).await;
            (
                StatusCode::OK,
                Json(
                    json!({"version":1,"status":"ready","clock_ms":clock().elapsed().as_millis() as u64,"frames":frames,
                "annotations":annotations,"snapshot_history":{"status":history.status,"cursor":history.cursor,
                    "baseline_slot":history.baseline_slot,"gaps":history.gaps,"unavailable_reason":history.unavailable_reason},
                "note":"Host readiness is not mixer connectivity. Retained values require link, epoch and authority checks."}),
                ),
            )
        }
        Err(_) => error_reply(StatusCode::SERVICE_UNAVAILABLE, "State snapshot timed out"),
    }
}

pub(crate) async fn command(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Some(denied) = deny_remote(&app, &headers) {
        return denied;
    }
    match &app.automation {
        Some(service) => (StatusCode::OK, Json(service.request(request).await)),
        None => error_reply(StatusCode::SERVICE_UNAVAILABLE, "Automation unavailable"),
    }
}

pub(crate) async fn snapshot_history(
    State(app): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if let Some(denied) = deny_remote(&app, &headers) {
        return denied;
    }
    let cursor = match query.get("cursor") {
        Some(raw) => match serde_json::from_str(raw) {
            Ok(cursor) => Some(cursor),
            Err(_) => return error_reply(StatusCode::BAD_REQUEST, "Invalid snapshot cursor"),
        },
        None => None,
    };
    let result = app.engine.snapshot_history(cursor.as_ref()).await;
    (StatusCode::OK, Json(json!({"version":1,"history":result})))
}

fn drain(client: &mut ClientHandle) -> Vec<Value> {
    let mut frames = Vec::new();
    while let Ok(event) = client.events.try_recv() {
        if let Ok(value) = serde_json::from_str(&event.json) {
            frames.push(value);
        }
    }
    frames
}
fn frame<'a>(frames: &'a [Value], kind: &str) -> Option<&'a Value> {
    frames.iter().rev().find(|f| f["type"] == kind)
}
async fn send(
    engine: &Engine,
    client: &mut ClientHandle,
    command: Value,
    epoch: u64,
    made: Instant,
) -> anyhow::Result<Vec<Value>> {
    drain(client);
    engine
        .handle_json_in_session(&client.id, &command.to_string(), epoch, made)
        .await;
    let frames = drain(client);
    if let Some(error) =
        frame(&frames, "error").filter(|_| frame(&frames, "local_library_result").is_none())
    {
        anyhow::bail!(
            "{}",
            error["message"]
                .as_str()
                .unwrap_or("Engine rejected operation")
        );
    }
    Ok(frames)
}
/// The answer when the mixer was silent and an edit was given up.
fn not_sent(id: &str, frames: &[Value]) -> Option<Value> {
    let edit = frame(frames, "edit_not_sent")?;
    let (status, error) = if edit["uncertain"] == true {
        (
            "uncertain",
            "The mixer did not confirm the change; inspect state",
        )
    } else {
        ("rejected", "The mixer did not answer; nothing was sent")
    };
    Some(receipt(id, status, edit.clone(), Some(error.into())))
}
/// The status of an edit whose own answer says that it was not applied, or
/// that nobody knows.
fn undone(frame: &Value) -> Option<&'static str> {
    let applied = match frame["type"].as_str()? {
        "destination_control_result" => frame["accepted"] == true,
        "fx_param_result" | "fx_type_result" => !frame["applied"].is_null(),
        "route_step_result" if frame["status"] == "refused" => return Some("rejected"),
        "route_step_result" => frame["status"] == "applied",
        _ => true,
    };
    if applied {
        None
    } else if frame["stopped"] == true {
        Some("rejected")
    } else {
        Some("uncertain")
    }
}
fn text<'a>(args: &'a Value, key: &str) -> anyhow::Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("{key} is required"))
}
fn number(args: &Value, key: &str, max: u64) -> anyhow::Result<u64> {
    args[key]
        .as_u64()
        .filter(|v| *v <= max)
        .ok_or_else(|| anyhow::anyhow!("{key} must be an integer in 0..={max}"))
}

async fn native(
    engine: &Engine,
    client: &mut ClientHandle,
    driver: &str,
    epoch: u64,
    id: &str,
    action: Value,
    expected: Value,
) -> anyhow::Result<Value> {
    let frames = send(
        engine,
        client,
        json!({"cmd":"native_library","request_id":id,"driver":driver,
        "epoch":epoch,"action":action,"expected":expected}),
        epoch,
        Instant::now(),
    )
    .await?;
    frames
        .into_iter()
        .find(|f| f["type"] == "native_library_result" && f["request_id"] == id)
        .map(|f| f["result"].clone())
        .ok_or_else(|| anyhow::anyhow!("Native result missing; outcome uncertain"))
}
fn native_ok(result: &Value) -> anyhow::Result<Value> {
    anyhow::ensure!(
        result["status"] == "confirmed",
        "{}",
        result["message"]
            .as_str()
            .unwrap_or("Native inventory unavailable")
    );
    Ok(result["inventory"].clone())
}

fn recorder_command(id: &str, request: &Value) -> anyhow::Result<Value> {
    let args = &request["args"];
    let action = text(args, "action")?;
    anyhow::ensure!(action.len() <= 128, "Recorder action is too long");
    // A person has to say yes to these. Turning off is always possible.
    anyhow::ensure!(
        action != "arm_insert",
        "Live inserts can only be turned on in the app."
    );
    anyhow::ensure!(
        action != "set_insert_level",
        "The level of a live insert can only be changed in the app."
    );
    anyhow::ensure!(
        args.get("args").is_none_or(Value::is_object),
        "Recorder args must be an object"
    );
    let mut command = json!({"op":"command","command":{"request_id":id,"action":action,
        "args":args.get("args").cloned().unwrap_or_else(|| json!({}))}});
    if let Some(made) = request.get("made_ms") {
        command["made_ms"] = made.clone();
    }
    Ok(command)
}

/// Recall a scene the way the app does. The settings go to the mixer first,
/// then the levels move and leave out every fader that somebody takes.
async fn recall_scene(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    (driver, epoch): (&str, u64),
    (id, request, args): (&str, &Value, &Value),
    turn: &Turn,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let made = made(request).unwrap_or_else(Instant::now);
    let named = args.get("show").is_some();
    anyhow::ensure!(
        !(named && args.get("n").is_some()),
        "Choose either a numbered scene or a named scene"
    );
    let fade_ms = args.get("fade_ms").cloned().unwrap_or(json!(0));
    anyhow::ensure!(
        fade_ms.as_u64().is_some_and(|n| n <= 60_000),
        "fade_ms must be in 0..=60000"
    );
    let status = json!({"cmd":"local_library_status"});
    let library = send(engine, client, status, epoch, made).await?;
    let revision = frame(&library, "local_library_status")
        .and_then(|f| f["revision"].as_u64())
        .ok_or_else(|| anyhow::anyhow!("Library revision unavailable"))?;
    let scene = if named {
        json!({"revision":revision,"show":text(args,"show")?,"name":text(args,"name")?})
    } else {
        let n = number(args, "n", u16::MAX.into())?;
        let name = frame(initial, "scenes")
            .and_then(|f| f["scenes"].as_array())
            .and_then(|scenes| scenes.iter().find(|scene| scene["number"] == n))
            .and_then(|scene| scene["name"].as_str())
            .ok_or_else(|| anyhow::anyhow!("There is no scene {n}"))?;
        json!({"revision":revision,"number":n,"name":name})
    };
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    if let Some(recall) = &turn.recall {
        anyhow::ensure!(recall.begins(&client.id), "Recall stopped");
    }
    *dispatched = true;
    let command = json!({"cmd":"local_library_recall","request_id":id,"driver":driver,
        "epoch":epoch,"scene":scene,"fade_ms":fade_ms});
    let frames = send(engine, client, command, epoch, made).await?;
    turn.given();
    let ours = |f: &Value| f["type"] == "local_library_recall_result" && f["request_id"] == id;
    let result = match frames.iter().find(|f| ours(f)) {
        Some(result) => result.clone(),
        // The levels are on their way.
        None => tokio::time::timeout(fade(request) + RECALL, async {
            while let Some(event) = client.events.recv().await {
                if let Ok(value) = serde_json::from_str::<Value>(&event.json) {
                    if ours(&value) {
                        return Some(value);
                    }
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| anyhow::anyhow!("Recall result missing; inspect state"))?,
    };
    let fades = frame(initial, "caps")
        .and_then(|caps| caps["functions"].as_array())
        .is_none_or(|functions| functions.iter().any(|name| name == "scene_fade"));
    let status = match result["status"].as_str() {
        Some("success") if driver == "sim" => "completed",
        Some("refused") => "rejected",
        _ => "uncertain",
    };
    Ok(receipt(
        id,
        status,
        json!({"recall":result,"frames":frames,"hardware_verified":false,"fade_supported":fades,
            "note":"The levels were read back. Settings in recall.wrong are not as saved. Others may not have been checked. Without fade_supported the usual time was used."}),
        result["message"].as_str().map(str::to_owned),
    ))
}

fn scene_label(args: &Value) -> String {
    if let Some(show) = args["show"].as_str() {
        format!("{show} / {}", args["name"].as_str().unwrap_or(""))
    } else if let Some(name) = args["name"].as_str() {
        format!("scene {} ({name})", args["n"].as_u64().unwrap_or(0))
    } else {
        format!("scene {}", args["n"].as_u64().unwrap_or(0))
    }
}

fn scene_candidates(scenes: &[&Value]) -> String {
    scenes
        .iter()
        .map(|scene| {
            format!(
                "{}: {}",
                scene["number"].as_u64().unwrap_or(0),
                scene["name"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn resolve_scene_by_name(
    frames: &[Value],
    query: &str,
    exact_only: bool,
) -> anyhow::Result<Value> {
    let scenes = frame(frames, "scenes")
        .and_then(|frame| frame["scenes"].as_array())
        .ok_or_else(|| anyhow::anyhow!("Scene catalogue unavailable"))?;
    let folded = names::fold_text(query);
    anyhow::ensure!(!folded.is_empty(), "Scene name is empty.");
    let exact: Vec<&Value> = scenes
        .iter()
        .filter(|scene| {
            scene["name"]
                .as_str()
                .is_some_and(|name| names::fold_text(name) == folded)
        })
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0].clone());
    }
    if exact.len() > 1 {
        anyhow::bail!(
            "Scene {query:?} matches several: {}. Use the scene number or show and name.",
            scene_candidates(&exact)
        );
    }
    let partial: Vec<&Value> = scenes
        .iter()
        .filter(|scene| {
            scene["name"]
                .as_str()
                .is_some_and(|name| names::fold_text(name).contains(&folded))
        })
        .collect();
    if partial.len() == 1 && !exact_only {
        return Ok(partial[0].clone());
    }
    if !partial.is_empty() {
        if exact_only {
            anyhow::bail!(
                "Scene {query:?} does not exactly match: {}. Use the exact name or number.",
                scene_candidates(&partial)
            );
        }
        anyhow::bail!(
            "Scene {query:?} matches several: {}. Use the scene number or show and name.",
            scene_candidates(&partial)
        );
    }
    anyhow::bail!("No scene matches {query:?}. Use scenes to see scene numbers and names.")
}

fn resolve_scene_args(action: &str, frames: &[Value], args: &Value) -> anyhow::Result<Value> {
    if args.get("n").is_some() || args.get("show").is_some() {
        return Ok(args.clone());
    }
    let Some(name) = args.get("name").and_then(Value::as_str) else {
        return Ok(args.clone());
    };
    let scene = resolve_scene_by_name(frames, name, action == "scene_save")?;
    let number = scene["number"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("Scene number unavailable"))?;
    let existing = scene["name"].as_str().unwrap_or(name);
    if action == "scene_save" {
        Ok(json!({"n": number, "name": existing}))
    } else {
        let mut out = json!({"n": number, "name": existing});
        if let Some(fade) = args.get("fade_ms") {
            out["fade_ms"] = fade.clone();
        }
        Ok(out)
    }
}

async fn execute(
    engine: Arc<Engine>,
    sim_only: bool,
    id: &str,
    request: &Value,
    turn: &Turn,
    history: &History,
) -> Value {
    let mut dispatched = false;
    match execute_inner(
        &engine,
        sim_only,
        id,
        request,
        turn,
        history,
        &mut dispatched,
    )
    .await
    {
        Ok(result) => result,
        Err(error) => receipt(
            id,
            if dispatched { "uncertain" } else { "rejected" },
            Value::Null,
            Some(error.to_string()),
        ),
    }
}

async fn execute_inner(
    engine: &Arc<Engine>,
    sim_only: bool,
    id: &str,
    request: &Value,
    turn: &Turn,
    history: &History,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let action = text(request, "action")?;
    let args = &request["args"];
    let made = made(request).unwrap_or_else(Instant::now);
    if action == "history" {
        let result = history::history_action(args, history)?;
        return Ok(receipt(id, "completed", result, None));
    }
    let fader_value_only = action == "fader"
        && args.get("value").is_some()
        && args.get("db").is_none()
        && args.get("change_db").is_none();
    let sampling = matches!(action, "meters" | "diagnose" | "check_mix");
    let needs_read = matches!(
        action,
        "overview" | "strip" | "describe" | "sends" | "send" | "undo" | "meters"
            | "diagnose" | "check_mix"
    ) || (action == "fader" && !fader_value_only);
    let mut client = if needs_read {
        engine
            .attach_to_read(Some("Local automation".into()))
            .await
    } else {
        engine
            .attach_to_command(Some("Local automation".into()))
            .await
    };
    // The full list of settings comes after the first hello.
    if needs_read {
        let hello = if sampling {
            r#"{"cmd":"hello","binary_meters":false}"#
        } else {
            r#"{"cmd":"hello","binary_meters":false,"quiet":true}"#
        };
        let _ = client.send_json(hello).await;
    }
    let initial = drain(&mut client);
    let caps =
        frame(&initial, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let driver = text(caps, "driver")?;
    let epoch = frame(&initial, "sync_epoch")
        .and_then(|f| f["epoch"].as_u64())
        .ok_or_else(|| anyhow::anyhow!("Session epoch unavailable"))?;
    if let Some(expected) = request.get("expected_epoch") {
        anyhow::ensure!(expected.as_u64() == Some(epoch), "Mixer session changed");
    }
    if matches!(action, "overview" | "strip" | "describe" | "sends") {
        let result = read::read_tool(action, args, &initial, engine.fader_law())?;
        return Ok(receipt(id, "completed", result, None));
    }
    if sampling {
        // The diagnosis reports a missing connection itself.
        anyhow::ensure!(
            action == "diagnose"
                || frame(&initial, "link")
                    .is_some_and(|f| f["state"] == "connected" && f["offline"] != true),
            "No connected mixer"
        );
        let seconds = if action == "meters" {
            sample::sample_seconds(args)?
        } else {
            2
        };
        let sampled = sample::collect(&mut client, &initial, seconds).await;
        let result = match action {
            "meters" => sample::meters_result(args, &initial, &sampled)?,
            "diagnose" => checks::diagnose(args, &initial, &sampled, engine.fader_law())?,
            "check_mix" => checks::check_mix(&initial, &sampled, engine.fader_law())?,
            _ => anyhow::bail!("Unknown sampling action"),
        };
        return Ok(receipt(id, "completed", result, None));
    }
    if action == "engine" {
        use openfader_engine::Cmd;
        let command = args
            .get("command")
            .filter(|v| v.is_object())
            .ok_or_else(|| anyhow::anyhow!("command must be an engine command object"))?;
        let parsed =
            openfader_engine::parse_cmd(&command.to_string()).map_err(|e| anyhow::anyhow!(e))?;
        if matches!(parsed, Cmd::Connect { .. }) {
            anyhow::ensure!(
                command["driver"]
                    .as_str()
                    .is_some_and(|driver| !driver.is_empty()),
                "Engine connect requires an explicit driver"
            );
        }
        anyhow::ensure!(
            !(sim_only && crate::sim_only_blocks(&parsed)),
            "Simulation only: hardware connections and discovery are disabled"
        );
        let scene_recall = matches!(parsed, Cmd::SceneRecall { .. } | Cmd::RecallScene { .. });
        *dispatched = true;
        let frames = send(engine, &mut client, command.clone(), epoch, made).await?;
        if let Some(answer) = not_sent(id, &frames) {
            return Ok(answer);
        }
        for frame in &frames {
            if frame["type"] == "native_library_result" {
                let result = &frame["result"];
                return Ok(receipt(
                    id,
                    result["status"].as_str().unwrap_or("uncertain"),
                    result.clone(),
                    result["message"]
                        .as_str()
                        .filter(|_| result["status"] != "confirmed")
                        .map(str::to_owned),
                ));
            }
            if frame["type"] == "local_library_result" {
                return Ok(receipt(
                    id,
                    frame["status"].as_str().unwrap_or("uncertain"),
                    frame.clone(),
                    frame["error"].as_str().map(str::to_owned),
                ));
            }
        }
        if let Some((status, frame)) = frames.iter().find_map(|f| Some((undone(f)?, f))) {
            return Ok(receipt(
                id,
                status,
                frame.clone(),
                frame["message"].as_str().map(str::to_owned),
            ));
        }
        return Ok(receipt(
            id,
            if scene_recall && driver != "sim" {
                "uncertain"
            } else {
                "completed"
            },
            json!({"frames":frames,"hardware_verified":false,"client_detached":true,
                "note":"One-shot engine command finished; use console for locks, subscriptions and other persistent-client operations. Hardware echoes are not independent verification."}),
            None,
        ));
    }
    if matches!(action, "mute_toggle" | "mute_group_toggle") {
        anyhow::ensure!(
            frame(&initial, "link")
                .is_some_and(|f| f["state"] == "connected" && f["offline"] != true),
            "No connected mixer"
        );
        let expected = args["expected_muted"]
            .as_bool()
            .ok_or_else(|| anyhow::anyhow!("expected_muted must be an observed boolean"))?;
        let target = if action == "mute_group_toggle" {
            let count = caps["groups"]["mute_groups"].as_u64().unwrap_or(0);
            let group = number(args, "group", count)?;
            anyhow::ensure!(group > 0, "Mute groups are one-based");
            format!("mgroup/{group:02}")
        } else {
            names::resolve_strip(&initial, text(args, "target")?)?.key
        };
        let result = engine
            .conditional_mute_toggle(&client.id, epoch, &target, expected, made)
            .await?;
        *dispatched = true;
        let frames = drain(&mut client);
        if let Some(answer) = not_sent(id, &frames) {
            return Ok(answer);
        }
        anyhow::ensure!(
            frame(&frames, "error").is_none(),
            "Conditional control failed; inspect feedback"
        );
        let status = if result["hardware_verified"] == true {
            "completed"
        } else {
            "uncertain"
        };
        let after = result["observed_after"].as_bool();
        let (tool, field) = if action == "mute_group_toggle" {
            ("mute_group_toggle", "mute_group")
        } else {
            ("mute_toggle", "mute")
        };
        history::record(
            history,
            id,
            tool,
            &target,
            field,
            Some(json!(expected)),
            after.map(|value| json!(value)),
            epoch,
        );
        let mut value = json!({"toggle":result,"frames":frames});
        if action == "mute_toggle" {
            value["target"] = json!(target);
        }
        return Ok(receipt(id,status,value,
            (status == "uncertain").then(|| "Toggle dispatched once; hardware readback is not independently confirmed. Inspect feedback and do not repeat with a new request ID.".to_owned())));
    }
    if action == "scene_list" {
        let raw = args["raw"].as_bool().unwrap_or(false);
        let mut reader = engine
            .attach_to_read(Some("Local automation".into()))
            .await;
        let frames: Vec<_> = drain(&mut reader)
            .iter()
            .filter(|f| {
                matches!(
                    f["type"].as_str(),
                    Some("scenes" | "shows" | "local_library_status")
                )
            })
            .cloned()
            .collect();
        if raw {
            return Ok(receipt(id, "completed", json!({"frames":frames}), None));
        }
        let scenes: Vec<Value> = frame(&frames, "scenes")
            .and_then(|frame| frame["scenes"].as_array())
            .into_iter()
            .flatten()
            .map(|scene| {
                let mut row = serde_json::Map::new();
                row.insert("number".into(), scene["number"].clone());
                row.insert("name".into(), scene["name"].clone());
                if let Some(note) = scene.get("note").filter(|note| !note.is_null()) {
                    row.insert("note".into(), note.clone());
                } else if let Some(saved_at) = scene.get("saved_at").filter(|value| !value.is_null()) {
                    row.insert("note".into(), saved_at.clone());
                }
                row.insert("current".into(), scene["current"].clone());
                Value::Object(row)
            })
            .collect();
        return Ok(receipt(id, "completed", json!({"scenes":scenes}), None));
    }
    if matches!(
        action,
        "snapshot_current" | "snapshot_list" | "snapshot_recall"
    ) {
        let result = native(
            engine,
            &mut client,
            driver,
            epoch,
            &format!("{id}:inspect"),
            json!({"op":"inspect"}),
            Value::Null,
        )
        .await?;
        if result["status"] != "confirmed" {
            return Ok(receipt(
                id,
                result["status"].as_str().unwrap_or("rejected"),
                result.clone(),
                result["message"].as_str().map(str::to_owned),
            ));
        }
        let mut inventory = native_ok(&result)?;
        if action == "snapshot_current" {
            return Ok(receipt(id, "completed", inventory, None));
        }
        // Provider-advertised read operations only. No guessed slot counts,
        // numbering conversions, default snapshots or sibling mixer fallbacks.
        for op in ["read_show", "refresh"] {
            if inventory["connected"] == true
                && inventory["operations"]
                    .as_array()
                    .is_some_and(|ops| ops.iter().any(|v| v == op))
            {
                let result = native(
                    engine,
                    &mut client,
                    driver,
                    epoch,
                    &format!("{id}:{op}"),
                    json!({"op":op}),
                    inventory,
                )
                .await?;
                inventory = native_ok(&result)?;
            }
        }
        if action == "snapshot_list" {
            return Ok(receipt(id, "completed", inventory, None));
        }
        let slot = number(args, "slot", u32::MAX.into())?;
        anyhow::ensure!(
            inventory["operations"]
                .as_array()
                .is_some_and(|ops| ops.iter().any(|v| v == "recall")),
            "Native recall unavailable for this provider/session"
        );
        *dispatched = true;
        let result = native(
            engine,
            &mut client,
            driver,
            epoch,
            &format!("{id}:recall"),
            json!({"op":"recall","slot":slot}),
            inventory,
        )
        .await?;
        let status = result["status"].as_str().unwrap_or("uncertain");
        if status != "rejected" {
            history::record_not_undoable(
                history,
                "snapshot_recall",
                Some(slot.to_string()),
                epoch,
                "native snapshot recall",
            );
        }
        return Ok(receipt(
            id,
            status,
            result.clone(),
            (status != "confirmed").then(|| {
                result["message"]
                    .as_str()
                    .unwrap_or("Native recall unconfirmed")
                    .to_owned()
            }),
        ));
    }
    // Data retained after disconnect is useful for display, but must not permit
    // an automation write into an offline model that looks like a live desk.
    if !matches!(action, "connect" | "disconnect" | "scene_save") {
        anyhow::ensure!(
            frame(&initial, "link")
                .is_some_and(|f| f["state"] == "connected" && f["offline"] != true),
            "No connected mixer; retained values are read-only"
        );
    }
    if action == "undo" {
        return history::apply_undo(
            engine,
            &mut client,
            &initial,
            history,
            epoch,
            id,
            request,
            made,
            dispatched,
        )
        .await;
    }
    let scene_args = if matches!(action, "scene_recall" | "scene_save") {
        Some(resolve_scene_args(action, &initial, args)?)
    } else {
        None
    };
    if action == "scene_recall" {
        let scene_args = scene_args
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Scene arguments unavailable"))?;
        let result = recall_scene(
            engine,
            &mut client,
            &initial,
            (driver, epoch),
            (id, request, scene_args),
            turn,
            dispatched,
        )
        .await?;
        if result["status"] != "rejected" {
            history::record_not_undoable(
                history,
                "scene_recall",
                Some(scene_label(scene_args)),
                epoch,
                "scene recall",
            );
        }
        return Ok(result);
    }
    if action == "fader" {
        return levels::apply_fader(
            engine,
            &mut client,
            &initial,
            engine.fader_law(),
            history,
            epoch,
            id,
            request,
            made,
            dispatched,
        )
        .await;
    }
    if action == "send" {
        return levels::apply_send(
            engine,
            &mut client,
            &initial,
            caps,
            history,
            epoch,
            id,
            request,
            made,
            dispatched,
        )
        .await;
    }
    let mut resolved_key: Option<String> = None;
    let mut history_target: Option<String> = None;
    let mut history_field: Option<String> = None;
    let mut history_before: Option<Value> = None;
    let mut history_strip: Option<names::StripInfo> = None;
    let command = match action {
        "connect" => {
            let driver = text(args, "driver")?;
            anyhow::ensure!(
                !sim_only || driver == "sim",
                "Simulation-only host cannot connect hardware"
            );
            anyhow::ensure!(
                driver == "sim" || args["addr"].as_str().is_some_and(|s| !s.is_empty()),
                "Hardware connect requires an explicit addr"
            );
            json!({"cmd":"connect","driver":driver,"addr":args.get("addr")})
        }
        "disconnect" => json!({"cmd":"disconnect"}),
        "scene_save" => {
            let args = scene_args.as_ref().unwrap_or(args);
            let library = send(
                engine,
                &mut client,
                json!({"cmd":"local_library_status"}),
                epoch,
                made,
            )
            .await?;
            let revision = frame(&library, "local_library_status")
                .and_then(|f| f["revision"].as_u64())
                .ok_or_else(|| anyhow::anyhow!("Library revision unavailable"))?;
            let named = args.get("show").is_some();
            anyhow::ensure!(
                !(named && args.get("n").is_some()),
                "Choose either a numbered scene or a named scene"
            );
            let operation = if named {
                json!({"op":"capture","show":text(args,"show")?,"name":text(args,"name")?})
            } else {
                json!({"op":"save","n":number(args,"n",u16::MAX.into())?,"name":text(args,"name")?})
            };
            json!({"cmd":"local_library_mutate","request_id":id,"expected_revision":revision,"action":operation})
        }
        "mute_group" => {
            let count = caps["groups"]["mute_groups"].as_u64().unwrap_or(0);
            let group = number(args, "group", count)?;
            anyhow::ensure!(
                group > 0,
                "Mute groups are 1-based; provider exposes {count}"
            );
            let muted = args["muted"]
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("muted must be boolean"))?;
            history_target = Some(format!("mgroup/{group:02}"));
            history_field = Some("mute_group".into());
            history_before = initial
                .iter()
                .rev()
                .find_map(|frame| {
                    (frame["type"] == "mute_group"
                        && frame["group"].as_u64() == Some(group - 1))
                    .then(|| frame["muted"].as_bool())
                    .flatten()
                })
                .map(|value| json!(value));
            json!({"cmd":"mute_group","group":group-1,"muted":muted})
        }
        "mute" | "param" => {
            let target = text(args, "target")?;
            let strip = names::resolve_strip(&initial, target)?;
            let key = strip.key.clone();
            resolved_key = Some(key.clone());
            history_target = Some(key.clone());
            history_strip = Some(strip.clone());
            let empty = std::collections::BTreeMap::new();
            let mut command = json!({"cmd":action,"ch":strip.ch,"key":key});
            if action == "mute" {
                history_field = Some("mute".into());
                history_before = read::strip_muted(&initial, &strip, &empty).map(|v| json!(v));
                command["muted"] = json!(args["muted"]
                    .as_bool()
                    .ok_or_else(|| anyhow::anyhow!("muted must be boolean"))?);
                if key == "main" {
                    command = json!({"cmd":"main_mute","muted":command["muted"]});
                }
            } else {
                let field = text(args, "field")?;
                history_field = Some(field.to_owned());
                history_before = match field {
                    "fader" => read::strip_position(&initial, &strip, None).map(|v| json!(v)),
                    "mute" => read::strip_muted(&initial, &strip, &empty).map(|v| json!(v)),
                    _ => engine.cached_param_json(&key, field),
                };
                command["field"] = json!(field);
                command["value"] = args
                    .get("value")
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("value is required"))?;
            }
            // The engine rejects a missing output relationship witness. Expose
            // the current provider descriptor and pass its exact witness along.
            if let Some(relationship) = engine.output_relationship(&key) {
                command["output_relationship"] = json!(relationship);
            }
            command
        }
        _ => anyhow::bail!("Unknown automation action {action:?}"),
    };
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    *dispatched = true;
    let frames = send(engine, &mut client, command, epoch, made).await?;
    if let Some(answer) = not_sent(id, &frames) {
        return Ok(answer);
    }
    if action != "connect" && action != "disconnect" {
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed during operation; inspect state"
        );
    }
    if action == "scene_save" {
        let result = frame(&frames, "local_library_result")
            .ok_or_else(|| anyhow::anyhow!("Library result missing"))?;
        let status = result["status"].as_str().unwrap_or("uncertain");
        let output = receipt(
            id,
            status,
            result.clone(),
            result["error"].as_str().map(str::to_owned),
        );
        if status != "rejected" {
            history::record_not_undoable(
                history,
                "scene_save",
                Some(scene_label(scene_args.as_ref().unwrap_or(args))),
                epoch,
                "scene save",
            );
        }
        return Ok(output);
    }
    if action == "connect" {
        history::record_not_undoable(
            history,
            "connect",
            args["driver"].as_str().map(str::to_owned),
            engine.connection_generation(),
            "connection change",
        );
    } else if action == "disconnect" {
        history::record_not_undoable(
            history,
            "disconnect",
            None,
            engine.connection_generation(),
            "disconnect",
        );
    }
    if let (Some(target), Some(field)) = (history_target, history_field) {
        let after = if let Some(strip) = history_strip.as_ref() {
            match field.as_str() {
                "fader" => read::strip_position(&frames, strip, None).map(|v| json!(v)),
                "mute" => {
                    let empty = std::collections::BTreeMap::new();
                    read::param_from_frames(&frames, strip, "mute")
                        .and_then(|(value, _)| value.as_bool())
                        .map(|value| json!(value))
                        .or_else(|| {
                            read::strip_muted(&frames, strip, &empty).map(|value| json!(value))
                        })
                }
                _ => read::param_from_frames(&frames, strip, &field)
                    .map(|(value, _)| value),
            }
        } else if action == "mute_group" {
            let index = args["group"].as_u64().map(|group| group.saturating_sub(1));
            index
                .and_then(|index| {
                    frames.iter().rev().find_map(|frame| {
                        (frame["type"] == "mute_group"
                            && frame["group"].as_u64() == Some(index))
                        .then(|| frame["muted"].as_bool())
                        .flatten()
                    })
                })
                .map(|value| json!(value))
        } else {
            None
        };
        history::record(history, id, action, &target, &field, history_before, after, epoch);
    }
    let mut result = json!({"frames":frames,"hardware_verified":false,
        "note":"Engine command completed. Accepted echoes and retained state are not independent hardware verification."});
    if let Some(key) = resolved_key {
        result["target"] = json!(key);
    }
    Ok(receipt(id, "completed", result, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfader_engine::EngineConfig;

    async fn setup(preset: openfader_sim::SimPreset) -> (Arc<Engine>, Automation) {
        let engine = Engine::new(EngineConfig {
            preset: Some(preset),
            ..Default::default()
        });
        let service = Automation::start(engine.clone(), None, true);
        let reply = service
            .request(json!({"request_id":"boot","action":"connect","args":{"driver":"sim"}}))
            .await;
        assert_eq!(reply["status"], "completed", "{reply}");
        (engine, service)
    }
    async fn request(service: &Automation, id: &str, action: &str, args: Value) -> Value {
        service
            .request(json!({"request_id":id,"action":action,"args":args}))
            .await
    }
    async fn muted(engine: &Arc<Engine>) -> bool {
        let mut client = engine.attach(None).await;
        let snapshot = drain(&mut client);
        let state = frame(&snapshot, "state").unwrap();
        state["strips"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["key"] == "ch/01")
            .unwrap()["muted"]
            .as_bool()
            .unwrap()
    }

    #[tokio::test]
    async fn repeated_id_does_not_replay_a_write_and_collision_is_rejected() {
        let (engine, service) = setup(openfader_sim::SimPreset::Generic).await;
        let args = json!({"target":"ch/01","muted":true});
        let first = request(&service, "first", "mute", args.clone()).await;
        assert_eq!(first["status"], "completed", "{first}");
        assert!(muted(&engine).await);
        assert_eq!(
            request(
                &service,
                "second",
                "mute",
                json!({"target":"ch/01","muted":false})
            )
            .await["ok"],
            true
        );
        assert_eq!(request(&service, "first", "mute", args).await, first);
        assert!(
            !muted(&engine).await,
            "duplicate request must not change the mixer again"
        );
        assert_eq!(
            request(&service, "first", "disconnect", json!({})).await["status"],
            "rejected"
        );
    }

    #[tokio::test]
    async fn local_scene_library_is_distinct_from_native_snapshots() {
        let (_, service) = setup(openfader_sim::SimPreset::Generic).await;
        let saved = request(
            &service,
            "save",
            "scene_save",
            json!({"n":1,"name":"Service"}),
        )
        .await;
        assert_eq!(saved["status"], "committed", "{saved}");
        assert_eq!(
            request(&service, "recall", "scene_recall", json!({"n":1})).await["status"],
            "completed"
        );
        let native = request(&service, "native-list", "snapshot_list", json!({})).await;
        assert_eq!(native["result"]["authority"], "simulation");
        assert_eq!(
            native["result"]["slots"],
            json!([]),
            "local save must not manufacture a native slot"
        );
        assert_ne!(
            request(
                &service,
                "native-recall",
                "snapshot_recall",
                json!({"slot":1})
            )
            .await["ok"],
            true
        );
    }

    #[tokio::test]
    async fn validates_real_roster_groups_and_disconnected_state() {
        for preset in [
            openfader_sim::SimPreset::Generic,
            openfader_sim::SimPreset::Dl32s,
        ] {
            let (_, service) = setup(preset).await;
            assert_eq!(
                request(
                    &service,
                    "missing",
                    "mute",
                    json!({"target":"ch/999","muted":true})
                )
                .await["status"],
                "rejected"
            );
            assert_eq!(
                request(
                    &service,
                    "group",
                    "mute_group",
                    json!({"group":999,"muted":true})
                )
                .await["status"],
                "rejected"
            );
            assert_eq!(
                request(
                    &service,
                    "hardware",
                    "connect",
                    json!({"driver":"xair","addr":"127.0.0.1"})
                )
                .await["status"],
                "rejected"
            );
            assert_eq!(
                request(&service, "disconnect", "disconnect", json!({})).await["status"],
                "completed"
            );
            assert_eq!(
                request(
                    &service,
                    "offline-write",
                    "mute",
                    json!({"target":"ch/01","muted":true})
                )
                .await["status"],
                "rejected"
            );
        }
    }

    #[tokio::test]
    async fn stale_epoch_and_ambiguous_scene_are_rejected_before_dispatch() {
        let (_, service) = setup(openfader_sim::SimPreset::Generic).await;
        let stale = service.request(json!({"request_id":"stale","action":"mute","expected_epoch":0,"args":{"target":"ch/01","muted":true}})).await;
        assert_eq!(stale["status"], "rejected");
        assert_eq!(
            request(
                &service,
                "ambiguous",
                "scene_save",
                json!({"n":1,"show":"Gig","name":"Song"})
            )
            .await["status"],
            "rejected"
        );
    }

    #[tokio::test]
    async fn native_request_budget_is_released_with_one_shot_clients() {
        let (_, service) = setup(openfader_sim::SimPreset::Generic).await;
        for index in 0..270 {
            let result = request(
                &service,
                &format!("current-{index}"),
                "snapshot_current",
                json!({}),
            )
            .await;
            assert_eq!(result["status"], "completed", "{result}");
        }
    }

    #[tokio::test]
    async fn full_engine_access_keeps_native_and_local_libraries_separate() {
        let (engine, service) = setup(openfader_sim::SimPreset::Generic).await;
        let current = request(&service, "inventory", "snapshot_current", json!({})).await;
        let epoch = engine.connection_generation();
        let capture = request(&service,"native-capture","engine",json!({"command":{
            "cmd":"native_library","request_id":"seed-native","driver":"sim","epoch":epoch,
            "expected":current["result"],"action":{"op":"capture","slot":1,"name":"Native fixture"}
        }})).await;
        assert_eq!(capture["status"], "confirmed", "{capture}");
        let recall = request(
            &service,
            "native-recall",
            "snapshot_recall",
            json!({"slot":1}),
        )
        .await;
        assert_eq!(recall["status"], "confirmed", "{recall}");
        let scenes = request(&service, "local-list", "scene_list", json!({})).await;
        assert!(
            scenes["result"]["scenes"].as_array().unwrap().is_empty(),
            "compact scene list has no entries: {scenes}"
        );
        let oversized = request(
            &service,
            "huge-fade",
            "engine",
            json!({"command":{"cmd":"scene_recall","n":1,"fade_ms":u64::MAX}}),
        )
        .await;
        assert_ne!(oversized["ok"], true);
    }

    #[tokio::test]
    async fn recorder_stop_is_admitted_in_order_without_waiting_for_start_reply() {
        let engine = Engine::new(Default::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let recorder = Recorder::with_test_mailbox(tx);
        let service = Automation::start(engine, Some(recorder), true);
        let first_service = service.clone();
        let first = tokio::spawn(async move {
            request(
                &first_service,
                "start",
                "recorder",
                json!({"action":"start_recording","args":{"take_id":"test"}}),
            )
            .await
        });
        let (start, start_reply) = rx.recv().await.unwrap();
        assert_eq!(start["command"]["action"], "start_recording");
        let second = tokio::spawn(async move {
            request(
                &service,
                "stop",
                "recorder",
                json!({"action":"stop","args":{}}),
            )
            .await
        });
        let (stop, stop_reply) = tokio::time::timeout(Duration::from_millis(500), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stop["command"]["action"], "stop");
        stop_reply
            .send(json!({"ok":true,"request_id":"stop"}))
            .unwrap();
        assert_eq!(second.await.unwrap()["status"], "completed");
        start_reply
            .send(json!({"ok":false,"request_id":"start","error":"capture cancelled"}))
            .unwrap();
        assert_eq!(first.await.unwrap()["status"], "uncertain");
    }

    #[tokio::test]
    async fn conditional_toggles_reject_changed_feedback_and_deduplicate_clicks() {
        let (engine, service) = setup(openfader_sim::SimPreset::Generic).await;
        let args = json!({"target":"ch/01","expected_muted":false});
        let first = request(&service, "toggle-first", "mute_toggle", args.clone()).await;
        assert_eq!(first["status"], "completed", "{first}");
        assert!(muted(&engine).await);
        assert_eq!(
            request(&service, "toggle-first", "mute_toggle", args).await,
            first
        );
        assert!(
            muted(&engine).await,
            "duplicate click must not toggle twice"
        );
        let stale = request(
            &service,
            "toggle-stale",
            "mute_toggle",
            json!({"target":"ch/01","expected_muted":false}),
        )
        .await;
        assert_eq!(stale["status"], "rejected", "{stale}");
        assert!(muted(&engine).await);
        let group = request(
            &service,
            "group-toggle",
            "mute_group_toggle",
            json!({"group":1,"expected_muted":false}),
        )
        .await;
        assert_eq!(group["status"], "completed", "{group}");
        assert_eq!(
            request(
                &service,
                "group-stale",
                "mute_group_toggle",
                json!({"group":1,"expected_muted":false})
            )
            .await["status"],
            "rejected"
        );
    }
}
