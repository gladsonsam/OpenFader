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
use openfader_core::{seen::Seen, FaderLaw};
use openfader_engine::{ClientHandle, Engine};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};

use crate::{
    error_reply, recorder::Recorder, recorder_authorized, recording_annotations::AnnotationService,
    AppState,
};

mod lanes;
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
}
struct Job {
    id: String,
    request: Arc<Value>,
    requests: Shared,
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
    (id, request): (&str, &Value),
    turn: &Turn,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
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

fn fold_char(c: char, out: &mut String) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'æ' => out.push_str("ae"),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
        'ď' | 'đ' | 'ð' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
        'ĥ' | 'ħ' => out.push('h'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ǐ' | 'ı' => out.push('i'),
        'ĵ' => out.push('j'),
        'ķ' => out.push('k'),
        'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
        'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
        'œ' => out.push_str("oe"),
        'ŕ' | 'ŗ' | 'ř' => out.push('r'),
        'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
        'ß' => out.push_str("ss"),
        'ť' | 'ţ' | 'ŧ' => out.push('t'),
        'þ' => out.push_str("th"),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ǔ' => out.push('u'),
        'ŵ' => out.push('w'),
        'ý' | 'ÿ' | 'ŷ' => out.push('y'),
        'ź' | 'ż' | 'ž' => out.push('z'),
        _ => out.push(c),
    }
}

/// case, accents and repeated blanks are ignored for names.
fn fold_text(input: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                gap = true;
            }
            continue;
        }
        for lower in ch.to_lowercase() {
            if (0x0300..=0x036f).contains(&lower) {
                continue;
            }
            let mut folded = String::new();
            fold_char(lower, &mut folded);
            for c in folded.chars() {
                if c.is_whitespace() {
                    if !out.is_empty() {
                        gap = true;
                    }
                } else {
                    if gap {
                        out.push(' ');
                        gap = false;
                    }
                    out.push(c);
                }
            }
        }
    }
    out
}

fn add_alias(list: &mut Vec<String>, text: &str) {
    let folded = fold_text(text);
    if !folded.is_empty() && !list.contains(&folded) {
        list.push(folded);
    }
}

fn words_without_numbers(label: &str) -> Vec<&str> {
    label
        .split_whitespace()
        .filter(|word| !word.chars().any(|c| c.is_ascii_digit()))
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect()
}

fn kind_aliases(kind: &str) -> &'static [&'static str] {
    match kind {
        "in" => &["channel", "channels", "ch", "input", "inputs", "in"],
        "ret" => &["return", "returns", "ret", "rtn"],
        "bus" => &["bus", "buses", "mix", "mixes"],
        "fxsnd" => &["fx send", "fx sends", "fxsend", "send", "sends"],
        "mtx" => &["matrix", "matrices", "mtx", "mtrx"],
        "main" => &["main", "master"],
        "dca" => &["dca", "vca"],
        "fxret" => &["fx return", "fx returns", "fxret", "fx"],
        "st" => &["stereo", "stereo input", "stereo inputs", "st"],
        _ => &[],
    }
}

fn parse_form(query: &str) -> Option<(String, u32)> {
    let trimmed = query.trim();
    let cut = trimmed.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if cut == trimmed.len() {
        return None;
    }
    let number: u32 = trimmed[cut..].parse().ok()?;
    let prefix = trimmed[..cut]
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, '-' | '_' | '/' | '#' | '.' | ':')
        })
        .trim();
    if prefix.is_empty() {
        return None;
    }
    Some((fold_text(prefix), number))
}

fn label_start_number(label: &str) -> Option<u32> {
    let start = label.find(|c: char| c.is_ascii_digit())?;
    let tail = &label[start..];
    let end = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    tail[..end].parse::<u32>().ok()
}

fn trailing_number(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let cut = trimmed.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if cut == trimmed.len() {
        return None;
    }
    trimmed[cut..].parse::<u32>().ok()
}

#[derive(Clone)]
struct StripInfo {
    key: String,
    name: String,
    ch: u16,
    kind: String,
    family_key: String,
    number: u32,
    place: Option<String>,
    aliases: Vec<String>,
}

fn build_strip_infos(frames: &[Value]) -> Vec<StripInfo> {
    let topo = frame(frames, "caps")
        .and_then(|caps| caps["topology"].as_array())
        .cloned()
        .unwrap_or_default();
    let strips = frame(frames, "state")
        .and_then(|state| state["strips"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for strip in &strips {
        let Some(key) = strip["key"].as_str().map(str::to_owned) else {
            continue;
        };
        let ch = strip["ch"].as_u64().unwrap_or(0) as u16;
        let name = strip["name"].as_str().unwrap_or("").to_owned();
        let mut aliases = Vec::new();
        add_alias(&mut aliases, &key);
        let mut kind = String::new();
        let mut family_key = String::new();
        let mut number = 1u32;
        let mut place = None;
        if let Some(fam) = topo.iter().find(|fam| {
            let first = fam["first"].as_u64().unwrap_or(u64::MAX) as usize;
            let count = fam["count"].as_u64().unwrap_or(0) as usize;
            (first..first.saturating_add(count)).contains(&usize::from(ch))
        }) {
            family_key = fam["key"].as_str().unwrap_or("").to_owned();
            kind = fam["kind"].as_str().unwrap_or("").to_owned();
            let first = fam["first"].as_u64().unwrap_or(0) as usize;
            let local = (usize::from(ch).saturating_sub(first) + 1) as u32;
            let label = fam["label"].as_str().unwrap_or("");
            number = label_start_number(label).unwrap_or(1).saturating_add(local.saturating_sub(1));
            let prefix = fam["name_prefix"].as_str().unwrap_or("");
            add_alias(&mut aliases, &family_key);
            add_alias(&mut aliases, label);
            let words = words_without_numbers(label);
            if !words.is_empty() {
                add_alias(&mut aliases, &words.join(" "));
                if words.len() > 1 {
                    let initials: String = words
                        .iter()
                        .filter_map(|word| word.chars().next())
                        .collect();
                    add_alias(&mut aliases, &initials);
                }
            }
            add_alias(&mut aliases, prefix);
            for alias in kind_aliases(&kind) {
                add_alias(&mut aliases, alias);
            }
            if let Some((fam_key, _)) = key.split_once('/') {
                add_alias(&mut aliases, fam_key);
            } else {
                add_alias(&mut aliases, &key);
            }
            if let Some(value) = fam["strip_places"]
                .as_array()
                .and_then(|places| places.get(number.saturating_sub(1) as usize))
                .and_then(Value::as_str)
            {
                place = Some(value.to_owned());
                add_alias(&mut aliases, value);
            }
        } else if let Some((fam_key, _)) = key.split_once('/') {
            add_alias(&mut aliases, fam_key);
        } else {
            add_alias(&mut aliases, &key);
        }
        out.push(StripInfo {
            key,
            name,
            ch,
            kind,
            family_key,
            number,
            place,
            aliases,
        });
    }
    out
}

fn one_strip(cands: &[&StripInfo], query: &str) -> anyhow::Result<StripInfo> {
    if cands.len() == 1 {
        return Ok((*cands[0]).clone());
    }
    let listed: Vec<String> = cands
        .iter()
        .take(20)
        .map(|strip| format!("{} ({})", strip.key, strip.name))
        .collect();
    let more = if cands.len() > 20 {
        format!(" and {} more", cands.len() - 20)
    } else {
        String::new()
    };
    anyhow::bail!(
        "Strip {query:?} matches several strips: {}{more}. Use the stable key.",
        listed.join(", ")
    )
}

fn resolve_strip(frames: &[Value], query: &str) -> anyhow::Result<StripInfo> {
    let infos = build_strip_infos(frames);
    let folded = fold_text(query);
    if folded.is_empty() {
        anyhow::bail!("Strip target is empty.");
    }
    let exact_key: Vec<&StripInfo> = infos
        .iter()
        .filter(|strip| strip.key == query.trim() || fold_text(&strip.key) == folded)
        .collect();
    if !exact_key.is_empty() {
        return one_strip(&exact_key, query);
    }
    let exact_name: Vec<&StripInfo> = infos
        .iter()
        .filter(|strip| fold_text(&strip.name) == folded)
        .collect();
    if !exact_name.is_empty() {
        return one_strip(&exact_name, query);
    }
    let partial: Vec<&StripInfo> = infos
        .iter()
        .filter(|strip| fold_text(&strip.name).contains(folded.as_str()))
        .collect();
    if !partial.is_empty() {
        return one_strip(&partial, query);
    }
    let alias_exact: Vec<&StripInfo> = infos
        .iter()
        .filter(|strip| strip.aliases.iter().any(|alias| alias == &folded))
        .collect();
    if !alias_exact.is_empty() {
        return one_strip(&alias_exact, query);
    }
    if let Some((prefix, number)) = parse_form(&folded) {
        let compact_prefix = prefix.replace(' ', "");
        let forms: Vec<&StripInfo> = infos
            .iter()
            .filter(|strip| {
                strip.number == number
                    && strip.aliases.iter().any(|alias| {
                        alias.as_str() == prefix || alias.replace(' ', "") == compact_prefix
                    })
            })
            .collect();
        if !forms.is_empty() {
            return one_strip(&forms, query);
        }
    }
    anyhow::bail!("No strip matches {query:?}. Use overview to see keys and names.")
}

fn strip_is_named(info: &StripInfo) -> bool {
    let name = fold_text(&info.name);
    if name.is_empty() {
        return false;
    }
    if name == fold_text(&info.key) {
        return false;
    }
    if info
        .place
        .as_deref()
        .is_some_and(|place| fold_text(place) == name)
    {
        return false;
    }
    let compact = name.replace(' ', "");
    for alias in &info.aliases {
        let alias = alias.replace(' ', "");
        if alias.is_empty() {
            continue;
        }
        if compact == alias {
            return false;
        }
        if let Some(rest) = compact.strip_prefix(alias.as_str()) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone)]
struct DestinationInfo {
    slot: u16,
    key: String,
    label: String,
    master_key: Option<String>,
    name: String,
    aliases: Vec<String>,
    number: Option<u32>,
    allow_self: bool,
}

fn send_field_parts(id: &str) -> Option<(u16, &str)> {
    let rest = id.strip_prefix("send")?;
    let (slot, leaf) = rest.split_once('_')?;
    Some((slot.parse().ok()?, leaf))
}

fn destination_prefix_aliases(prefix: &str) -> &'static [&'static str] {
    match prefix {
        "bus" => &["bus", "buses", "mix", "mixes"],
        "mtx" => &["matrix", "matrices", "mtx", "mtrx"],
        "fx" => &["fx", "effect", "effects"],
        "fxsnd" => &["fx send", "fx sends", "send", "sends"],
        _ => &[],
    }
}

fn build_destinations(frames: &[Value], infos: &[StripInfo]) -> Vec<DestinationInfo> {
    let Some(caps) = frame(frames, "caps") else {
        return Vec::new();
    };
    let Some(params) = caps["params"].as_array() else {
        return Vec::new();
    };
    let mut out: Vec<DestinationInfo> = Vec::new();
    for def in params {
        let Some(id) = def["id"].as_str() else {
            continue;
        };
        let Some((slot, leaf)) = send_field_parts(id) else {
            continue;
        };
        if leaf != "level" {
            continue;
        }
        let Some(dest) = def["presentations"]
            .as_array()
            .and_then(|presentations| {
                presentations
                    .iter()
                    .find_map(|presentation| presentation.get("destination"))
            })
        else {
            continue;
        };
        let Some(key) = dest["key"].as_str() else {
            continue;
        };
        if out
            .iter()
            .any(|existing| existing.slot == slot && existing.key == key)
        {
            continue;
        }
        let label = dest["label"].as_str().unwrap_or(key).to_owned();
        let master_key = dest["master_key"].as_str().map(str::to_owned);
        let live = infos.iter().find(|strip| {
            strip.key == key || master_key.as_deref() == Some(strip.key.as_str())
        });
        let name = live
            .map(|strip| strip.name.clone())
            .unwrap_or_else(|| label.clone());
        let number = key
            .split_once('/')
            .and_then(|(_, number)| number.parse::<u32>().ok())
            .or_else(|| trailing_number(&label));
        let mut aliases = Vec::new();
        add_alias(&mut aliases, key);
        add_alias(&mut aliases, &label);
        add_alias(&mut aliases, &name);
        if let Some(live) = live {
            for alias in &live.aliases {
                add_alias(&mut aliases, alias);
            }
        }
        if let Some((prefix, _)) = key.split_once('/') {
            add_alias(&mut aliases, prefix);
            for alias in destination_prefix_aliases(prefix) {
                add_alias(&mut aliases, alias);
            }
        }
        if let Some((prefix, _)) = parse_form(&fold_text(&label)) {
            add_alias(&mut aliases, &prefix);
        }
        if let Some((prefix, _)) = parse_form(&fold_text(&name)) {
            add_alias(&mut aliases, &prefix);
        }
        out.push(DestinationInfo {
            slot,
            key: key.to_owned(),
            label,
            master_key,
            name,
            aliases,
            number,
            allow_self: dest["allow_self"].as_bool().unwrap_or(true),
        });
    }
    out
}

fn one_destination(cands: &[&DestinationInfo], query: &str) -> anyhow::Result<DestinationInfo> {
    if cands.len() == 1 {
        return Ok((*cands[0]).clone());
    }
    let listed: Vec<String> = cands
        .iter()
        .take(20)
        .map(|dest| format!("{} ({})", dest.key, dest.name))
        .collect();
    let more = if cands.len() > 20 {
        format!(" and {} more", cands.len() - 20)
    } else {
        String::new()
    };
    anyhow::bail!(
        "Destination {query:?} matches several: {}{more}. Use the stable key.",
        listed.join(", ")
    )
}

fn resolve_destination(frames: &[Value], query: &str) -> anyhow::Result<DestinationInfo> {
    let infos = build_strip_infos(frames);
    let destinations = build_destinations(frames, &infos);
    if destinations.is_empty() {
        anyhow::bail!("This mixer advertises no send destinations.");
    }
    let folded = fold_text(query);
    if folded.is_empty() {
        anyhow::bail!("Send destination is empty.");
    }
    let exact_key: Vec<&DestinationInfo> = destinations
        .iter()
        .filter(|dest| dest.key == query.trim() || fold_text(&dest.key) == folded)
        .collect();
    if !exact_key.is_empty() {
        return one_destination(&exact_key, query);
    }
    let exact_name: Vec<&DestinationInfo> = destinations
        .iter()
        .filter(|dest| fold_text(&dest.name) == folded || fold_text(&dest.label) == folded)
        .collect();
    if !exact_name.is_empty() {
        return one_destination(&exact_name, query);
    }
    let partial: Vec<&DestinationInfo> = destinations
        .iter()
        .filter(|dest| {
            fold_text(&dest.name).contains(folded.as_str())
                || fold_text(&dest.label).contains(folded.as_str())
        })
        .collect();
    if !partial.is_empty() {
        return one_destination(&partial, query);
    }
    let alias_exact: Vec<&DestinationInfo> = destinations
        .iter()
        .filter(|dest| dest.aliases.iter().any(|alias| alias == &folded))
        .collect();
    if !alias_exact.is_empty() {
        return one_destination(&alias_exact, query);
    }
    if let Some((prefix, number)) = parse_form(&folded) {
        let compact_prefix = prefix.replace(' ', "");
        let forms: Vec<&DestinationInfo> = destinations
            .iter()
            .filter(|dest| {
                dest.number == Some(number)
                    && dest.aliases.iter().any(|alias| {
                        alias.as_str() == prefix || alias.replace(' ', "") == compact_prefix
                    })
            })
            .collect();
        if !forms.is_empty() {
            return one_destination(&forms, query);
        }
    }
    anyhow::bail!("No send destination matches {query:?}. Use sends or overview.")
}

fn caps_param<'a>(caps: &'a Value, id: &str) -> Option<&'a Value> {
    caps["params"]
        .as_array()?
        .iter()
        .find(|def| def["id"].as_str() == Some(id))
}

fn def_applies(def: &Value, strip: &StripInfo) -> bool {
    let mut has_keys = false;
    if let Some(presentations) = def["presentations"].as_array() {
        for presentation in presentations {
            if let Some(keys) = presentation["applicable_strip_keys"].as_array() {
                has_keys = true;
                if keys
                    .iter()
                    .any(|key| key.as_str() == Some(strip.key.as_str()))
                {
                    return true;
                }
            }
        }
    }
    if has_keys {
        return false;
    }
    match def["scopes"].as_array() {
        Some(scopes) => scopes.iter().filter_map(Value::as_str).any(|scope| {
            scope == strip.kind
                || scope.strip_prefix("family:") == Some(strip.family_key.as_str())
                || scope.strip_prefix("strip:") == Some(strip.key.as_str())
        }),
        None => true,
    }
}

fn setting_def<'a>(caps: &'a Value, strip: &StripInfo, id: &str) -> Option<&'a Value> {
    caps_param(caps, id).filter(|def| def_applies(def, strip))
}

fn send_capability<'a>(
    caps: &'a Value,
    strip: &StripInfo,
    slot: u16,
    leaf: &str,
) -> Option<&'a Value> {
    let id = format!("send{slot}_{leaf}");
    setting_def(caps, strip, &id)
}

fn param_choices(def: &Value) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    if let Some(presentations) = def["presentations"].as_array() {
        for presentation in presentations {
            for key in ["choices", "value_labels"] {
                if let Some(rows) = presentation[key].as_array() {
                    for row in rows {
                        if let (Some(value), Some(label)) =
                            (row["value"].as_f64(), row["label"].as_str())
                        {
                            if !out
                                .iter()
                                .any(|(seen, seen_label)| {
                                    (*seen - value).abs() < 1e-4 && seen_label.as_str() == label
                                })
                            {
                                out.push((value, label.to_owned()));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn choice_label(choices: &[(f64, String)], value: f64) -> Option<String> {
    choices
        .iter()
        .find(|(choice, _)| (*choice - value).abs() < 1e-4)
        .map(|(_, label)| label.clone())
}

fn choices_json(choices: &[(f64, String)]) -> Vec<Value> {
    choices
        .iter()
        .map(|(value, label)| json!({"value": value, "label": label}))
        .collect()
}

fn param_value_entry(def: &Value, value: Option<&Value>) -> Value {
    let kind = def["kind"].as_str().unwrap_or("");
    let raw = value.cloned().unwrap_or(Value::Null);
    if kind == "bool" || kind == "text" {
        return raw;
    }
    if kind == "enum" {
        if let Some(number) = raw.as_f64() {
            if let Some(label) = choice_label(&param_choices(def), number) {
                return json!({"value": raw, "label": label});
            }
        }
        return raw;
    }
    let mut out = serde_json::Map::new();
    out.insert("value".into(), raw);
    if let Some(unit) = def["unit"].as_str() {
        out.insert("unit".into(), json!(unit));
    }
    Value::Object(out)
}

fn params_for_strip(frames: &[Value], strip: &StripInfo) -> std::collections::BTreeMap<String, Value> {
    let mut out = std::collections::BTreeMap::new();
    for item in frames {
        let matches = item["ch"].as_u64() == Some(u64::from(strip.ch))
            || item["key"].as_str() == Some(strip.key.as_str());
        if !matches {
            continue;
        }
        match item["type"].as_str() {
            Some("params") => {
                if let Some(values) = item["values"].as_object() {
                    for (key, value) in values {
                        out.insert(key.clone(), value.clone());
                    }
                }
            }
            Some("param") => {
                if let (Some(field), Some(value)) = (item["field"].as_str(), item.get("value")) {
                    out.insert(field.to_owned(), value.clone());
                }
            }
            Some("param_invalidated") => {
                if let Some(fields) = item["fields"].as_array() {
                    for field in fields.iter().filter_map(Value::as_str) {
                        out.remove(field);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn state_strip<'a>(frames: &'a [Value], strip: &StripInfo) -> Option<&'a Value> {
    frame(frames, "state")
        .and_then(|state| state["strips"].as_array())
        .and_then(|strips| {
            strips.iter().find(|row| {
                row["key"].as_str() == Some(strip.key.as_str())
                    || row["ch"].as_u64() == Some(u64::from(strip.ch))
            })
        })
}

fn strip_position(
    frames: &[Value],
    strip: &StripInfo,
    values: &std::collections::BTreeMap<String, Value>,
) -> Option<f32> {
    if strip.key == "main" {
        if let Some(value) = frame(frames, "state").and_then(|state| state["main_fader"].as_f64()) {
            return Some(value as f32);
        }
    }
    if let Some(value) = state_strip(frames, strip).and_then(|row| row["fader"].as_f64()) {
        return Some(value as f32);
    }
    if strip.key == "main" {
        if let Some(value) = frame(frames, "main").and_then(|main| main["fader"].as_f64()) {
            return Some(value as f32);
        }
    }
    values.get("fader").and_then(Value::as_f64).map(|value| value as f32)
}

fn strip_muted(
    frames: &[Value],
    strip: &StripInfo,
    values: &std::collections::BTreeMap<String, Value>,
) -> Option<bool> {
    if let Some(value) = state_strip(frames, strip).and_then(|row| row["muted"].as_bool()) {
        return Some(value);
    }
    if strip.key == "main" {
        if let Some(value) = frame(frames, "main").and_then(|main| main["muted"].as_bool()) {
            return Some(value);
        }
    }
    values.get("mute").and_then(Value::as_bool)
}

fn level_db(law: Option<FaderLaw>, position: Option<f32>) -> Value {
    match law
        .zip(position)
        .and_then(|(law, position)| law.position_to_db(position).ok().flatten())
    {
        Some(db) => json!(db),
        None => Value::Null,
    }
}

fn muted_by(frames: &[Value], infos: &[StripInfo], strip: &StripInfo) -> Value {
    let mut names = HashMap::new();
    for item in frames {
        if item["type"] == "mute_group_name" {
            if let (Some(group), Some(name)) = (
                item["group"].as_u64().and_then(|value| u8::try_from(value).ok()),
                item["name"].as_str(),
            ) {
                names.insert(group, name.to_owned());
            }
        }
    }
    let mut groups = Vec::new();
    let mut dcas = Vec::new();
    if let Some(rows) = frame(frames, "group_mutes").and_then(|row| row["rows"].as_array()) {
        if let Some(row) = rows
            .iter()
            .find(|row| row["ch"].as_u64() == Some(u64::from(strip.ch)))
        {
            if let Some(list) = row["groups"].as_array() {
                for group in list.iter().filter_map(Value::as_u64) {
                    let raw = u8::try_from(group).unwrap_or(u8::MAX);
                    let mut entry = json!({"group": group + 1, "key": format!("mgroup/{:02}", group + 1)});
                    if let Some(name) = names.get(&raw) {
                        entry["name"] = json!(name);
                    }
                    groups.push(entry);
                }
            }
            if let Some(list) = row["dcas"].as_array() {
                for index in list.iter().filter_map(Value::as_u64) {
                    let ch = index as u16;
                    let found = infos.iter().find(|row| row.ch == ch);
                    let key = found
                        .map(|row| row.key.clone())
                        .unwrap_or_else(|| format!("dca/{index:02}"));
                    let mut entry = json!({"key": key});
                    if let Some(found) = found {
                        entry["name"] = json!(found.name);
                    }
                    dcas.push(entry);
                }
            }
        }
    }
    json!({"mute_groups": groups, "dcas": dcas})
}

fn send_state(
    caps: &Value,
    strip: &StripInfo,
    slot: u16,
    values: &std::collections::BTreeMap<String, Value>,
) -> Value {
    let mut out = serde_json::Map::new();
    if send_capability(caps, strip, slot, "level").is_some() {
        out.insert(
            "level_db".into(),
            values
                .get(&format!("send{slot}_level"))
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    if send_capability(caps, strip, slot, "on").is_some() {
        out.insert(
            "on".into(),
            values
                .get(&format!("send{slot}_on"))
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    if let Some(def) = send_capability(caps, strip, slot, "tap") {
        let raw = values.get(&format!("send{slot}_tap"));
        let number = raw.and_then(Value::as_f64);
        let label = number.and_then(|number| choice_label(&param_choices(def), number));
        let tap = match (label, raw) {
            (Some(label), _) => json!(label),
            (None, Some(raw)) => raw.clone(),
            (None, None) => Value::Null,
        };
        out.insert("tap".into(), tap);
        out.insert(
            "tap_value".into(),
            number.map(|value| json!(value)).unwrap_or(Value::Null),
        );
    }
    Value::Object(out)
}

fn send_row(
    caps: &Value,
    strip: &StripInfo,
    dest: &DestinationInfo,
    values: &std::collections::BTreeMap<String, Value>,
) -> Value {
    let mut row = serde_json::Map::new();
    row.insert("slot".into(), json!(dest.slot));
    row.insert("destination".into(), json!(dest.key));
    row.insert("destination_name".into(), json!(dest.name));
    row.insert("label".into(), json!(dest.label));
    let state = send_state(caps, strip, dest.slot, values);
    if let Some(state) = state.as_object() {
        for (key, value) in state {
            row.insert(key.clone(), value.clone());
        }
    }
    Value::Object(row)
}

fn read_overview(
    args: &Value,
    frames: &[Value],
    law: Option<FaderLaw>,
) -> anyhow::Result<Value> {
    let infos = build_strip_infos(frames);
    let caps = frame(frames, "caps");
    let info = frame(frames, "info");
    let link = frame(frames, "link");
    let model = info
        .and_then(|info| {
            info["model_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| info["model"].as_str())
        })
        .or_else(|| caps.and_then(|caps| caps["driver"].as_str()))
        .unwrap_or("unknown")
        .to_owned();
    let empty = std::collections::BTreeMap::new();
    let main = infos.iter().find(|strip| strip.key == "main");
    let main_position = main
        .and_then(|strip| strip_position(frames, strip, &empty))
        .or_else(|| {
            frame(frames, "state")
                .and_then(|state| state["main_fader"].as_f64())
                .map(|value| value as f32)
        })
        .or_else(|| {
            frame(frames, "main")
                .and_then(|main| main["fader"].as_f64())
                .map(|value| value as f32)
        });
    let main_muted = main
        .and_then(|strip| strip_muted(frames, strip, &empty))
        .or_else(|| frame(frames, "main").and_then(|main| main["muted"].as_bool()));
    let filters: Vec<String> = args["kinds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(fold_text)
        .collect();
    let named_only = args["named_only"].as_bool().unwrap_or(false);
    let matches_kind = |strip: &StripInfo| -> bool {
        filters.is_empty()
            || filters.iter().any(|kind| {
                kind == &fold_text(&strip.kind)
                    || kind == &fold_text(&strip.family_key)
                    || strip.aliases.contains(kind)
            })
    };
    let mut counts: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let mut strips = Vec::new();
    for strip in &infos {
        if !matches_kind(strip) {
            continue;
        }
        if named_only && !strip_is_named(strip) {
            continue;
        }
        *counts.entry(strip.kind.clone()).or_default() += 1;
        let values = params_for_strip(frames, strip);
        let position = strip_position(frames, strip, &values);
        strips.push(json!({
            "key": strip.key,
            "name": strip.name,
            "muted": strip_muted(frames, strip, &values).unwrap_or(false),
            "level_db": level_db(law, position),
        }));
    }
    let epoch = frame(frames, "sync_epoch").and_then(|frame| frame["epoch"].clone());
    let link_state = link.and_then(|link| link["state"].clone()).unwrap_or(Value::Null);
    let main_db = level_db(law, main_position);
    Ok(json!({
        "link": link_state,
        "link_state": link_state,
        "driver": caps.and_then(|caps| caps["driver"].clone()).unwrap_or(Value::Null),
        "model": model,
        "epoch": epoch.unwrap_or(Value::Null),
        "main": {
            "db": main_db,
            "level_db": main_db,
            "position": main_position.map(|value| json!(value)).unwrap_or(Value::Null),
            "muted": main_muted.map(|value| json!(value)).unwrap_or(Value::Null),
        },
        "counts": counts,
        "strips": strips,
    }))
}

fn read_strip(args: &Value, frames: &[Value], law: Option<FaderLaw>) -> anyhow::Result<Value> {
    let strip = resolve_strip(frames, text(args, "target")?)?;
    let infos = build_strip_infos(frames);
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let values = params_for_strip(frames, &strip);
    let destinations = build_destinations(frames, &infos);
    let mut out = serde_json::Map::new();
    out.insert("key".into(), json!(strip.key));
    out.insert("name".into(), json!(strip.name));
    out.insert(
        "muted".into(),
        json!(strip_muted(frames, &strip, &values).unwrap_or(false)),
    );
    out.insert("muted_by".into(), muted_by(frames, &infos, &strip));
    let position = strip_position(frames, &strip, &values);
    out.insert(
        "position".into(),
        position.map(|value| json!(value)).unwrap_or(Value::Null),
    );
    out.insert("level_db".into(), level_db(law, position));
    let mut sends = Vec::new();
    for dest in &destinations {
        if !dest.allow_self
            && (dest.key == strip.key || dest.master_key.as_deref() == Some(strip.key.as_str()))
        {
            continue;
        }
        if send_capability(caps, &strip, dest.slot, "level").is_none() {
            continue;
        }
        sends.push(send_row(caps, &strip, dest, &values));
    }
    if !sends.is_empty() {
        out.insert("sends".into(), json!(sends));
    }
    if let Some(def) = setting_def(caps, &strip, "gain") {
        out.insert("gain".into(), param_value_entry(def, values.get("gain")));
    }
    if let Some(def) = setting_def(caps, &strip, "phantom") {
        out.insert(
            "phantom".into(),
            param_value_entry(def, values.get("phantom")),
        );
    }
    let mut high_pass = serde_json::Map::new();
    if let Some(def) = setting_def(caps, &strip, "hpf_on") {
        high_pass.insert("on".into(), param_value_entry(def, values.get("hpf_on")));
    }
    if let Some(def) = setting_def(caps, &strip, "hpf_freq") {
        high_pass.insert(
            "frequency".into(),
            param_value_entry(def, values.get("hpf_freq")),
        );
    }
    if let Some(def) = setting_def(caps, &strip, "hpf_slope") {
        high_pass.insert(
            "slope".into(),
            param_value_entry(def, values.get("hpf_slope")),
        );
    }
    if !high_pass.is_empty() {
        out.insert("high_pass".into(), Value::Object(high_pass));
    }
    let mut eq = serde_json::Map::new();
    if let Some(def) = setting_def(caps, &strip, "eq_on") {
        eq.insert("on".into(), param_value_entry(def, values.get("eq_on")));
    }
    let mut bands = Vec::new();
    for band in 1..=6u16 {
        let prefix = format!("eq{band}_");
        let mut row = serde_json::Map::new();
        for (suffix, name) in [
            ("type", "type"),
            ("freq", "frequency"),
            ("gain", "gain"),
            ("q", "q"),
        ] {
            let id = format!("{prefix}{suffix}");
            if let Some(def) = setting_def(caps, &strip, &id) {
                row.insert(name.into(), param_value_entry(def, values.get(&id)));
            }
        }
        if !row.is_empty() {
            row.insert("band".into(), json!(band));
            bands.push(Value::Object(row));
        }
    }
    if !bands.is_empty() {
        eq.insert("bands".into(), json!(bands));
    }
    if !eq.is_empty() {
        out.insert("eq".into(), Value::Object(eq));
    }
    for (section, prefix) in [("gate", "gate_"), ("compressor", "comp_")] {
        let mut body = serde_json::Map::new();
        if let Some(defs) = caps["params"].as_array() {
            for def in defs {
                let Some(id) = def["id"].as_str() else {
                    continue;
                };
                let Some(suffix) = id.strip_prefix(prefix) else {
                    continue;
                };
                if !def_applies(def, &strip) {
                    continue;
                }
                let key = match suffix {
                    "thr" => "threshold",
                    "att" => "attack",
                    "rel" => "release",
                    "key_src" => "key_source",
                    "filter_freq" => "filter_frequency",
                    "det" => "detection",
                    "env" => "envelope",
                    "auto" => "automatic",
                    other => other,
                };
                body.insert(key.to_owned(), param_value_entry(def, values.get(id)));
            }
        }
        if !body.is_empty() {
            out.insert(section.into(), Value::Object(body));
        }
    }
    Ok(Value::Object(out))
}

fn describe_matches(def: &Value, choices: &[(f64, String)], word: &str) -> bool {
    let id = fold_text(def["id"].as_str().unwrap_or(""));
    let expanded = id
        .replace("thr", "threshold")
        .replace("att", "attack")
        .replace("rel", "release")
        .replace("freq", "frequency");
    let label = fold_text(def["label"].as_str().unwrap_or(""));
    let mut haystack = format!("{id} {expanded} {label}");
    for (_, label) in choices {
        haystack.push(' ');
        haystack.push_str(&fold_text(label));
    }
    if haystack.contains(word) {
        return true;
    }
    let synonyms: &[&str] = match word {
        "high pass" | "highpass" | "hpf" | "low cut" => &["hpf_"],
        "compressor" | "comp" | "dynamics" => &["comp_"],
        "gate" | "expander" => &["gate_"],
        "equalizer" | "equaliser" | "eq" => &["eq_"],
        "send" | "sends" | "aux" | "auxiliary" => &["send", "aux", "fx"],
        "phantom" | "48v" => &["phantom"],
        "preamp" | "gain" => &["gain"],
        _ => &[],
    };
    synonyms.iter().any(|synonym| id.contains(synonym))
}

fn read_describe(args: &Value, frames: &[Value]) -> anyhow::Result<Value> {
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let query = args
        .get("query")
        .or_else(|| args.get("word"))
        .and_then(Value::as_str);
    let word = query
        .map(|query| {
            fold_text(query)
                .replace('-', " ")
                .replace('_', " ")
                .trim()
                .to_owned()
        })
        .filter(|word| !word.is_empty());
    let strip = match args.get("target").and_then(Value::as_str) {
        Some(target) => Some(resolve_strip(frames, target)?),
        None => None,
    };
    let mut settings = Vec::new();
    for def in caps["params"].as_array().into_iter().flatten() {
        if let Some(strip) = &strip {
            if !def_applies(def, strip) {
                continue;
            }
        }
        let choices = param_choices(def);
        if let Some(word) = &word {
            if !describe_matches(def, &choices, word) {
                continue;
            }
        }
        let mut row = serde_json::Map::new();
        row.insert("id".into(), def["id"].clone());
        row.insert("label".into(), def["label"].clone());
        row.insert("kind".into(), def["kind"].clone());
        row.insert("unit".into(), def["unit"].clone());
        row.insert("min".into(), def["min"].clone());
        row.insert("max".into(), def["max"].clone());
        row.insert("range".into(), json!({"min": def["min"], "max": def["max"], "unit": def["unit"]}));
        row.insert("default".into(), def["default"].clone());
        row.insert("choices".into(), json!(choices_json(&choices)));
        if let Some(scopes) = def["scopes"].as_array() {
            row.insert("kinds".into(), json!(scopes));
        }
        if let Some(destination) = def["presentations"].as_array().and_then(|presentations| {
            presentations
                .iter()
                .find_map(|presentation| presentation.get("destination"))
        }) {
            row.insert("destination".into(), destination.clone());
        }
        settings.push(Value::Object(row));
    }
    let mut out = serde_json::Map::new();
    if let Some(strip) = strip {
        out.insert("target".into(), json!(strip.key));
    }
    if let Some(query) = query {
        out.insert("query".into(), json!(query));
    }
    out.insert("settings".into(), json!(settings));
    Ok(Value::Object(out))
}

fn read_sends(args: &Value, frames: &[Value]) -> anyhow::Result<Value> {
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let infos = build_strip_infos(frames);
    let destinations = build_destinations(frames, &infos);
    let target = args.get("target").and_then(Value::as_str);
    let destination = args.get("destination").and_then(Value::as_str);
    anyhow::ensure!(
        target.is_some() != destination.is_some(),
        "Supply exactly one of destination or target."
    );
    if let Some(target) = target {
        let strip = resolve_strip(frames, target)?;
        let values = params_for_strip(frames, &strip);
        let mut rows = Vec::new();
        for dest in &destinations {
            if !dest.allow_self
                && (dest.key == strip.key
                    || dest.master_key.as_deref() == Some(strip.key.as_str()))
            {
                continue;
            }
            if send_capability(caps, &strip, dest.slot, "level").is_none() {
                continue;
            }
            rows.push(send_row(caps, &strip, dest, &values));
        }
        return Ok(json!({"target": strip.key, "name": strip.name, "sends": rows}));
    }
    let query = destination.ok_or_else(|| anyhow::anyhow!("destination is required"))?;
    let dest = resolve_destination(frames, query)?;
    let mut rows = Vec::new();
    for strip in &infos {
        if !dest.allow_self
            && (dest.key == strip.key
                || dest.master_key.as_deref() == Some(strip.key.as_str()))
        {
            continue;
        }
        if send_capability(caps, strip, dest.slot, "level").is_none() {
            continue;
        }
        let values = params_for_strip(frames, strip);
        let value = send_row(caps, strip, &dest, &values);
        let mut row = value.as_object().cloned().unwrap_or_default();
        row.remove("destination");
        row.remove("destination_name");
        row.remove("label");
        row.insert("target".into(), json!(strip.key));
        row.insert("name".into(), json!(strip.name));
        rows.push(Value::Object(row));
    }
    Ok(json!({
        "destination": dest.key,
        "destination_name": dest.name,
        "label": dest.label,
        "sends": rows,
    }))
}

fn read_tool(
    action: &str,
    args: &Value,
    frames: &[Value],
    law: Option<FaderLaw>,
) -> anyhow::Result<Value> {
    match action {
        "overview" => read_overview(args, frames, law),
        "strip" => read_strip(args, frames, law),
        "describe" => read_describe(args, frames),
        "sends" => read_sends(args, frames),
        _ => anyhow::bail!("Unknown read action"),
    }
}

fn param_from_frames(
    frames: &[Value],
    strip: &StripInfo,
    field: Option<&str>,
) -> Option<(Value, Option<String>)> {
    let mut found = None;
    for item in frames.iter().rev() {
        if item["type"] != "param" {
            continue;
        }
        let matches_strip = item["key"].as_str() == Some(strip.key.as_str())
            || item["ch"].as_u64() == Some(u64::from(strip.ch));
        if !matches_strip {
            continue;
        }
        if let Some(field) = field {
            if item["field"].as_str() != Some(field) {
                continue;
            }
        }
        let Some(value) = item.get("value") else {
            continue;
        };
        found = Some((value.clone(), item["authority"].as_str().map(str::to_owned)));
        break;
    }
    found
}

fn fader_after_position(frames: &[Value], strip: &StripInfo, requested: f32) -> f32 {
    if let Some((value, _)) = param_from_frames(frames, strip, Some("fader")) {
        if let Some(number) = value.as_f64() {
            return number as f32;
        }
    }
    if let Some(state) = frame(frames, "state") {
        if strip.key == "main" {
            if let Some(number) = state["main_fader"].as_f64() {
                return number as f32;
            }
        }
        if let Some(row) = state["strips"].as_array().and_then(|strips| {
            strips.iter().find(|row| {
                row["key"].as_str() == Some(strip.key.as_str())
                    || row["ch"].as_u64() == Some(u64::from(strip.ch))
            })
        }) {
            if let Some(number) = row["fader"].as_f64() {
                return number as f32;
            }
        }
    }
    if strip.key == "main" {
        if let Some(number) = frame(frames, "main").and_then(|main| main["fader"].as_f64()) {
            return number as f32;
        }
    }
    requested
}

#[allow(clippy::too_many_arguments)]
async fn apply_fader(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    law: Option<FaderLaw>,
    epoch: u64,
    id: &str,
    request: &Value,
    made_at: Instant,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
    let strip = resolve_strip(initial, text(args, "target")?)?;
    let forms = ["value", "db", "change_db"]
        .into_iter()
        .filter(|key| args.get(*key).is_some())
        .count();
    anyhow::ensure!(forms == 1, "Supply exactly one of value, db or change_db.");
    let values = params_for_strip(initial, &strip);
    let before_position = strip_position(initial, &strip, &values)
        .ok_or_else(|| anyhow::anyhow!("Current fader position is unknown"))?;
    let before_db = law.and_then(|law| law.position_to_db(before_position).ok().flatten());
    let requested_position = if let Some(value) = args["value"].as_f64() {
        anyhow::ensure!(value.is_finite(), "value must be finite");
        value as f32
    } else if let Some(db) = args["db"].as_f64() {
        anyhow::ensure!(db.is_finite(), "db must be finite");
        let law = law.ok_or_else(|| {
            anyhow::anyhow!("This provider has no verified fader dB law; use value 0..1.")
        })?;
        law.db_to_position(db as f32)?
    } else {
        let delta = args["change_db"]
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("change_db must be a number"))? as f32;
        anyhow::ensure!(delta.is_finite(), "change_db must be finite");
        let law = law.ok_or_else(|| {
            anyhow::anyhow!("This provider has no verified fader dB law; use value 0..1.")
        })?;
        let before = before_db.ok_or_else(|| {
            anyhow::anyhow!("The fader is off; set db or value instead of change_db.")
        })?;
        law.db_to_position(before + delta)?
    };
    anyhow::ensure!(
        requested_position.is_finite() && (0.0..=1.0).contains(&requested_position),
        "fader position out of range 0..1"
    );
    let command = if strip.key == "main" {
        json!({"cmd":"main_fader","value":requested_position})
    } else {
        let mut command = json!({"cmd":"fader","ch":strip.ch,"key":strip.key,"value":requested_position});
        if let Some(relationship) = engine.output_relationship(&strip.key) {
            command["output_relationship"] = json!(relationship);
        }
        command
    };
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    *dispatched = true;
    let frames = send(engine, client, command, epoch, made_at).await?;
    if let Some(answer) = not_sent(id, &frames) {
        return Ok(answer);
    }
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed during operation; inspect state"
    );
    let after_position = fader_after_position(&frames, &strip, requested_position);
    let after_db = law.and_then(|law| law.position_to_db(after_position).ok().flatten());
    let authority = param_from_frames(&frames, &strip, Some("fader"))
        .and_then(|(_, authority)| authority)
        .or_else(|| {
            if strip.key == "main" {
                param_from_frames(&frames, &strip, None).and_then(|(_, authority)| authority)
            } else {
                None
            }
        });
    Ok(receipt(
        id,
        "completed",
        json!({
            "target": strip.key,
            "before": {"db": before_db, "position": before_position},
            "after": {"db": after_db, "position": after_position},
            "before_db": before_db,
            "after_db": after_db,
            "before_position": before_position,
            "after_position": after_position,
            "position": after_position,
            "authority": authority,
            "hardware_verified": false,
        }),
        None,
    ))
}

fn resolve_tap(def: &Value, tap: &Value) -> anyhow::Result<Value> {
    let choices = param_choices(def);
    if let Some(number) = tap.as_f64() {
        anyhow::ensure!(number.is_finite(), "tap must be finite");
        if !choices.is_empty() {
            if let Some((value, _)) = choices
                .iter()
                .find(|(value, _)| (*value - number).abs() < 1e-4)
            {
                return Ok(json!(value));
            }
            let listed: Vec<String> = choices
                .iter()
                .map(|(value, label)| format!("{label} ({value})"))
                .collect();
            anyhow::bail!("Tap {number} is not a choice; use one of: {}", listed.join(", "));
        }
        let min = def["min"].as_f64();
        let max = def["max"].as_f64();
        if min.is_some_and(|min| number < min) || max.is_some_and(|max| number > max) {
            anyhow::bail!("Tap {number} is outside the advertised range.");
        }
        return Ok(json!(number));
    }
    let Some(label) = tap.as_str() else {
        anyhow::bail!("tap must be a choice number or label");
    };
    anyhow::ensure!(!choices.is_empty(), "This provider offers no tap choices.");
    let folded = fold_text(label);
    let exact: Vec<&(f64, String)> = choices
        .iter()
        .filter(|(_, name)| fold_text(name) == folded)
        .collect();
    if exact.len() == 1 {
        return Ok(json!(exact[0].0));
    }
    if exact.is_empty() {
        let partial: Vec<&(f64, String)> = choices
            .iter()
            .filter(|(_, name)| fold_text(name).contains(folded.as_str()))
            .collect();
        if partial.len() == 1 {
            return Ok(json!(partial[0].0));
        }
        if partial.len() > 1 {
            let listed: Vec<String> = partial
                .iter()
                .map(|(value, name)| format!("{name} ({value})"))
                .collect();
            anyhow::bail!("Tap {label:?} matches several choices: {}", listed.join(", "));
        }
    }
    let listed: Vec<String> = choices
        .iter()
        .map(|(value, name)| format!("{name} ({value})"))
        .collect();
    anyhow::bail!("Tap {label:?} is not a choice; use one of: {}", listed.join(", "));
}

fn within_bounds(def: &Value, value: f64, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(value.is_finite(), "{what} must be finite");
    let unit = def["unit"].as_str().unwrap_or("");
    if let Some(min) = def["min"].as_f64() {
        anyhow::ensure!(value >= min, "{what} {value} is below {min} {unit}");
    }
    if let Some(max) = def["max"].as_f64() {
        anyhow::ensure!(value <= max, "{what} {value} is above {max} {unit}");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_send(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    caps: &Value,
    epoch: u64,
    id: &str,
    request: &Value,
    made_at: Instant,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
    let strip = resolve_strip(initial, text(args, "target")?)?;
    let dest = resolve_destination(initial, text(args, "destination")?)?;
    anyhow::ensure!(
        !(args.get("db").is_some() && args.get("change_db").is_some()),
        "Supply db or change_db, not both."
    );
    let has_level = args.get("db").is_some() || args.get("change_db").is_some();
    let has_on = args.get("on").is_some();
    let has_tap = args.get("tap").is_some();
    anyhow::ensure!(
        has_level || has_on || has_tap,
        "Supply at least one of db, change_db, on or tap."
    );
    let values = params_for_strip(initial, &strip);
    let before = send_state(caps, &strip, dest.slot, &values);
    let mut edits: Vec<(String, Value)> = Vec::new();
    if has_level {
        let def = send_capability(caps, &strip, dest.slot, "level").ok_or_else(|| {
            anyhow::anyhow!(
                "Strip {} has no send to {} ({}).",
                strip.key,
                dest.name,
                dest.key
            )
        })?;
        let level = if let Some(db) = args["db"].as_f64() {
            db
        } else {
            let delta = args["change_db"]
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("change_db must be a number"))?;
            let field = format!("send{}_level", dest.slot);
            let current = values
                .get(&field)
                .and_then(Value::as_f64)
                .ok_or_else(|| {
                    anyhow::anyhow!("Current send level is unknown; set db instead of change_db.")
                })?;
            current + delta
        };
        within_bounds(def, level, "Send level")?;
        edits.push((format!("send{}_level", dest.slot), json!(level)));
    }
    if has_on {
        send_capability(caps, &strip, dest.slot, "on").ok_or_else(|| {
            anyhow::anyhow!("This mixer does not let this send be switched on or off.")
        })?;
        let on = args["on"]
            .as_bool()
            .ok_or_else(|| anyhow::anyhow!("on must be a boolean"))?;
        edits.push((format!("send{}_on", dest.slot), json!(on)));
    }
    if has_tap {
        let def = send_capability(caps, &strip, dest.slot, "tap").ok_or_else(|| {
            anyhow::anyhow!("This mixer does not offer a tap choice for this send.")
        })?;
        let tap = resolve_tap(def, &args["tap"])?;
        edits.push((format!("send{}_tap", dest.slot), tap));
    }
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    let mut after_values = values;
    let mut any_verified = false;
    let mut any_accepted = false;
    let mut applied = false;
    for (field, value) in &edits {
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed before dispatch"
        );
        let mut command = json!({"cmd":"param","ch":strip.ch,"key":strip.key,"field":field,"value":value});
        if let Some(relationship) = engine.output_relationship(&strip.key) {
            command["output_relationship"] = json!(relationship);
        }
        *dispatched = true;
        let frames = send(engine, client, command, epoch, made_at).await?;
        if let Some(answer) = not_sent(id, &frames) {
            if !applied {
                return Ok(answer);
            }
            let after = send_state(caps, &strip, dest.slot, &after_values);
            return Ok(receipt(
                id,
                "uncertain",
                json!({
                    "target": strip.key,
                    "destination": dest.key,
                    "destination_name": dest.name,
                    "before": before,
                    "after": after,
                    "hardware_verified": false,
                }),
                Some("A later send change was not sent; inspect state.".into()),
            ));
        }
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed during operation; inspect state"
        );
        let (actual, authority) = param_from_frames(&frames, &strip, Some(field.as_str()))
            .or_else(|| param_from_frames(&frames, &strip, None))
            .unwrap_or_else(|| (value.clone(), None));
        after_values.insert(field.to_owned(), actual);
        match authority.as_deref() {
            Some("verified") => any_verified = true,
            Some("accepted") => any_accepted = true,
            _ => {}
        }
        applied = true;
    }
    let after = send_state(caps, &strip, dest.slot, &after_values);
    let authority = if any_accepted {
        Some("accepted")
    } else if any_verified {
        Some("verified")
    } else {
        None
    };
    let before_db = before.get("level_db").cloned().unwrap_or(Value::Null);
    let after_db = after.get("level_db").cloned().unwrap_or(Value::Null);
    Ok(receipt(
        id,
        "completed",
        json!({
            "target": strip.key,
            "destination": dest.key,
            "destination_name": dest.name,
            "label": dest.label,
            "before": before,
            "after": after,
            "before_db": before_db,
            "after_db": after_db,
            "authority": authority,
            "hardware_verified": false,
        }),
        None,
    ))
}

async fn execute(
    engine: Arc<Engine>,
    sim_only: bool,
    id: &str,
    request: &Value,
    turn: &Turn,
) -> Value {
    let mut dispatched = false;
    match execute_inner(&engine, sim_only, id, request, turn, &mut dispatched).await {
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
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let action = text(request, "action")?;
    let args = &request["args"];
    let made = made(request).unwrap_or_else(Instant::now);
    let mut client = engine
        .attach_to_read(Some("Local automation".into()))
        .await;
    let _ = client
        .send_json(r#"{"cmd":"hello","binary_meters":false,"quiet":true}"#)
        .await;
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
        let result = read_tool(action, args, &initial, engine.fader_law())?;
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
            resolve_strip(&initial, text(args, "target")?)?.key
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
        let mut value = json!({"toggle":result,"frames":frames});
        if action == "mute_toggle" {
            value["target"] = json!(target);
        }
        return Ok(receipt(id,status,value,
            (status == "uncertain").then(|| "Toggle dispatched once; hardware readback is not independently confirmed. Inspect feedback and do not repeat with a new request ID.".to_owned())));
    }
    if action == "scene_list" {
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
        return Ok(receipt(id, "completed", json!({"frames":frames}), None));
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
        return Ok(receipt(
            id,
            result["status"].as_str().unwrap_or("uncertain"),
            result.clone(),
            (result["status"] != "confirmed").then(|| {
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
    if action == "scene_recall" {
        return recall_scene(
            engine,
            &mut client,
            &initial,
            (driver, epoch),
            (id, request),
            turn,
            dispatched,
        )
        .await;
    }
    if action == "fader" {
        return apply_fader(
            engine,
            &mut client,
            &initial,
            engine.fader_law(),
            epoch,
            id,
            request,
            made,
            dispatched,
        )
        .await;
    }
    if action == "send" {
        return apply_send(
            engine,
            &mut client,
            &initial,
            caps,
            epoch,
            id,
            request,
            made,
            dispatched,
        )
        .await;
    }
    let mut resolved_key: Option<String> = None;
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
            json!({"cmd":"mute_group","group":group-1,"muted":muted})
        }
        "mute" | "param" => {
            let target = text(args, "target")?;
            let strip = resolve_strip(&initial, target)?;
            let key = strip.key;
            resolved_key = Some(key.clone());
            let mut command = json!({"cmd":action,"ch":strip.ch,"key":key});
            if action == "mute" {
                command["muted"] = json!(args["muted"]
                    .as_bool()
                    .ok_or_else(|| anyhow::anyhow!("muted must be boolean"))?);
                if key == "main" {
                    command = json!({"cmd":"main_mute","muted":command["muted"]});
                }
            } else {
                command["field"] = json!(text(args, "field")?);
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
        return Ok(receipt(
            id,
            result["status"].as_str().unwrap_or("uncertain"),
            result.clone(),
            result["error"].as_str().map(str::to_owned),
        ));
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
            frame(scenes["result"]["frames"].as_array().unwrap(), "scenes").unwrap()["scenes"]
                .as_array()
                .unwrap()
                .is_empty()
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
