//! Local automation adapter. All mixer operations enter the existing engine;
//! this module owns transport receipts and replay protection, not driver logic.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use openfader_engine::{ClientHandle, Engine};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Mutex};

use crate::{recorder::Recorder, recorder_authorized, AppState};

const REQUEST_LIMIT: usize = 4096;
const WAIT: Duration = Duration::from_secs(60);
const CACHE_BYTES: usize = 512 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Automation {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    jobs: mpsc::Sender<Job>,
    cache_bytes: Arc<AtomicUsize>,
    annotations: Option<crate::recording_annotations::AnnotationService>,
}
struct Entry {
    request: Value,
    reply: watch::Sender<Option<Value>>,
}
struct Job {
    id: String,
    request: Value,
    reply: watch::Sender<Option<Value>>,
}

fn receipt(id: &str, status: &str, result: Value, error: Option<String>) -> Value {
    let ok = matches!(status, "completed" | "confirmed" | "committed");
    let mut value = json!({"version":1,"request_id":id,"status":status,"ok":ok,"result":result});
    if let Some(error) = error {
        value["error"] = json!(error);
    }
    value
}
fn rejected(id: &str, error: impl Into<String>) -> Value {
    receipt(id, "rejected", Value::Null, Some(error.into()))
}
fn reserve(bytes: &AtomicUsize, size: usize) -> bool {
    bytes
        .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
            used.checked_add(size).filter(|total| *total <= CACHE_BYTES)
        })
        .is_ok()
}
fn finish(job: Job, result: Value, bytes: &AtomicUsize) {
    let result = if reserve(bytes, result.to_string().len()) {
        result
    } else {
        receipt(&job.id,"uncertain",Value::Null,Some("Automation result cache is full; inspect state, then restart the host when idle. Do not repeat a mutation with a new ID.".into()))
    };
    job.reply.send_replace(Some(result));
}

impl Automation {
    pub(crate) fn start(engine: Arc<Engine>, recorder: Option<Recorder>, sim_only: bool) -> Self {
        #[cfg(not(test))]
        let annotations =
            recorder
                .as_ref()
                .zip(crate::recorder::data_dir())
                .map(|(recorder, root)| {
                    crate::recording_annotations::AnnotationService::start(
                        engine.clone(),
                        recorder.clone(),
                        root,
                    )
                });
        #[cfg(test)]
        let annotations: Option<crate::recording_annotations::AnnotationService> = None;
        let recorder_annotations = annotations.clone();
        let (jobs, mut rx) = mpsc::channel::<Job>(32);
        let cache_bytes = Arc::new(AtomicUsize::new(0));
        let mixer_bytes = cache_bytes.clone();
        let recorder_bytes = cache_bytes.clone();
        let (mixer_jobs, mut mixer_rx) = mpsc::channel::<Job>(32);
        tokio::spawn(async move {
            while let Some(job) = mixer_rx.recv().await {
                let engine = engine.clone();
                let id = job.id.clone();
                let request = job.request.clone();
                let result =
                    tokio::spawn(
                        async move { execute(engine, None, sim_only, &id, &request).await },
                    )
                    .await
                    .unwrap_or_else(|_| {
                        receipt(
                            &job.id,
                            "uncertain",
                            Value::Null,
                            Some(
                                "Automation task failed; inspect state before another action"
                                    .into(),
                            ),
                        )
                    });
                finish(job, result, &mixer_bytes);
            }
        });
        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                if job.request["action"] == "recorder" {
                    let annotation_action = job.request["args"]["action"].as_str().unwrap_or("");
                    if matches!(
                        annotation_action,
                        "annotate" | "list_annotations" | "export_sections" | "analyze_channels"
                    ) {
                        let service = recorder_annotations.clone();
                        let bytes = recorder_bytes.clone();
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
                            let status = if result["ok"] == true {
                                "completed"
                            } else {
                                "uncertain"
                            };
                            let value = receipt(
                                &job.id,
                                status,
                                result.clone(),
                                result["error"].as_str().map(str::to_owned),
                            );
                            finish(job, value, &bytes);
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
                            let bytes = recorder_bytes.clone();
                            let annotations = recorder_annotations.clone();
                            let is_stop = matches!(
                                job.request["args"]["action"].as_str(),
                                Some("stop" | "stop_recording")
                            );
                            let is_start = job.request["args"]["action"] == "start_recording";
                            tokio::spawn(async move {
                                let mut result = reply.await.unwrap_or_else(
                                    |_| json!({"error":"recorder worker unavailable"}),
                                );
                                if is_stop && result["ok"] == true {
                                    if let Some(service) = &annotations {
                                        let flush = service.flush_all().await;
                                        if flush["durable"] != true {
                                            result["ok"] = json!(false);
                                            result["error"] = json!("Audio stopped but annotation durability is not confirmed; inspect retained source evidence");
                                        }
                                        result["annotations"] = flush;
                                    }
                                }
                                if is_start && result["ok"] == true {
                                    if let Some(service) = &annotations {
                                        result["annotations"] = service.reconcile().await;
                                    }
                                }
                                let status = if result["ok"] == true {
                                    "completed"
                                } else {
                                    "uncertain"
                                };
                                let result = receipt(
                                    &job.id,
                                    status,
                                    result.clone(),
                                    result["error"].as_str().map(str::to_owned),
                                );
                                finish(job, result, &bytes);
                            });
                        }
                        Err(error) => {
                            job.reply
                                .send_replace(Some(rejected(&job.id, error.to_string())));
                        }
                    }
                } else if let Err(error) = mixer_jobs.try_send(job) {
                    let job = error.into_inner();
                    job.reply.send_replace(Some(rejected(
                        &job.id,
                        "Mixer queue full or unavailable; nothing dispatched",
                    )));
                }
            }
        });
        Self {
            entries: Default::default(),
            jobs,
            cache_bytes,
            annotations,
        }
    }

    pub(crate) fn annotation_service(
        &self,
    ) -> Option<crate::recording_annotations::AnnotationService> {
        self.annotations.clone()
    }

    pub(crate) async fn flush_annotations(&self) -> Value {
        match &self.annotations {
            Some(service) => service.flush_all().await,
            None => json!({"ok":true,"durable":true,"available":false}),
        }
    }

    async fn request(&self, request: Value) -> Value {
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
        let mut entries = self.entries.lock().await;
        let mut rx = if let Some(entry) = entries.get(&id) {
            if entry.request != request {
                return rejected(&id, "request_id already belongs to a different request");
            }
            entry.reply.subscribe()
        } else {
            // Never evict replay protection during this host lifetime. Refuse new
            // operations when full rather than silently permitting old IDs again.
            if entries.len() >= REQUEST_LIMIT {
                return rejected(
                    &id,
                    "Automation request budget exhausted; restart the host when idle",
                );
            }
            let (tx, rx) = watch::channel(None);
            let size = request.to_string().len();
            if !reserve(&self.cache_bytes, size) {
                return rejected(
                    &id,
                    "Automation request cache is full; restart the host when idle",
                );
            }
            let job = Job {
                id: id.clone(),
                request: request.clone(),
                reply: tx.clone(),
            };
            if self.jobs.try_send(job).is_err() {
                self.cache_bytes.fetch_sub(size, Ordering::AcqRel);
                return rejected(&id, "Automation queue full or unavailable; nothing queued");
            }
            entries.insert(id.clone(), Entry { request, reply: tx });
            rx
        };
        drop(entries);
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
        tokio::time::timeout(WAIT, wait).await.unwrap_or_else(|_| receipt(&id, "uncertain", Value::Null,
            Some("Still pending; repeat the identical request_id to retrieve its outcome, never use a new ID to retry".into())))
    }
}

fn authorized(app: &AppState, headers: &HeaderMap) -> bool {
    !app.remote_audience && app.recorder_token.is_some() && recorder_authorized(app, headers)
}

pub(crate) async fn state(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if !authorized(&app, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"local host authorization required"})),
        );
    }
    let result = tokio::time::timeout(WAIT, async {
        let mut client = app.engine.attach(Some("Automation status".into())).await;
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
                Json(json!({"version":1,"status":"ready","frames":frames,
                "annotations":annotations,"snapshot_history":{"status":history.status,"cursor":history.cursor,
                    "baseline_slot":history.baseline_slot,"gaps":history.gaps,"unavailable_reason":history.unavailable_reason},
                "note":"Host readiness is not mixer connectivity. Retained values require link, epoch and authority checks."})),
            )
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"State snapshot timed out"})),
        ),
    }
}

pub(crate) async fn command(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if !authorized(&app, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"local host authorization required"})),
        );
    }
    match &app.automation {
        Some(service) => (StatusCode::OK, Json(service.request(request).await)),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Automation unavailable"})),
        ),
    }
}

pub(crate) async fn snapshot_history(
    State(app): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if !authorized(&app, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"local host authorization required"})),
        );
    }
    let cursor = match query.get("cursor") {
        Some(raw) => match serde_json::from_str(raw) {
            Ok(cursor) => Some(cursor),
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"Invalid snapshot cursor"})),
                )
            }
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
) -> anyhow::Result<Vec<Value>> {
    drain(client);
    engine
        .handle_json_in_session(&client.id, &command.to_string(), epoch)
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
    anyhow::ensure!(
        args.get("args").is_none_or(Value::is_object),
        "Recorder args must be an object"
    );
    Ok(
        json!({"op":"command","command":{"request_id":id,"action":action,
        "args":args.get("args").cloned().unwrap_or_else(|| json!({}))}}),
    )
}

async fn execute(
    engine: Arc<Engine>,
    _recorder: Option<Recorder>,
    sim_only: bool,
    id: &str,
    request: &Value,
) -> Value {
    let mut dispatched = false;
    match execute_inner(&engine, sim_only, id, request, &mut dispatched).await {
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
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let action = text(request, "action")?;
    let args = &request["args"];
    let mut client = engine.attach(Some("Local automation".into())).await;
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
        if sim_only {
            let blocked = match &parsed {
                Cmd::Connect { driver, .. } => driver != "sim",
                Cmd::Scan
                | Cmd::Probe { .. }
                | Cmd::ConnectDevice { .. }
                | Cmd::RefreshDevices { .. }
                | Cmd::DiscoverDevices { .. } => true,
                _ => false,
            };
            anyhow::ensure!(
                !blocked,
                "Simulation only: hardware connections and discovery are disabled"
            );
        }
        let scene_recall = matches!(parsed, Cmd::SceneRecall { .. } | Cmd::RecallScene { .. });
        *dispatched = true;
        let frames = send(engine, &mut client, command.clone(), epoch).await?;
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
            frame(&initial, "link").is_some_and(|f| f["state"] == "connected"),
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
            text(args, "target")?.to_owned()
        };
        let result = engine
            .conditional_mute_toggle(&client.id, epoch, &target, expected)
            .await?;
        *dispatched = true;
        let frames = drain(&mut client);
        anyhow::ensure!(
            frame(&frames, "error").is_none(),
            "Conditional control failed; inspect feedback"
        );
        let status = if result["hardware_verified"] == true {
            "completed"
        } else {
            "uncertain"
        };
        return Ok(receipt(id,status,json!({"toggle":result,"frames":frames}),
            (status == "uncertain").then(|| "Toggle dispatched once; hardware readback is not independently confirmed. Inspect feedback and do not repeat with a new request ID.".to_owned())));
    }
    if action == "scene_list" {
        let frames: Vec<_> = initial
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
            frame(&initial, "link").is_some_and(|f| f["state"] == "connected"),
            "No connected mixer; retained values are read-only"
        );
    }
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
        "scene_recall" => {
            let named = args.get("show").is_some();
            anyhow::ensure!(
                !(named && args.get("n").is_some()),
                "Choose either a numbered scene or a named scene"
            );
            let fade = args.get("fade_ms").cloned().unwrap_or(json!(0));
            anyhow::ensure!(
                fade.as_u64().is_some_and(|n| n <= 60_000),
                "fade_ms must be in 0..=60000"
            );
            if named {
                json!({"cmd":"recall_scene","show":text(args,"show")?,"name":text(args,"name")?,"fade_ms":fade})
            } else {
                json!({"cmd":"scene_recall","n":number(args,"n",u16::MAX.into())?,"fade_ms":fade})
            }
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
        "mute" | "fader" | "param" => {
            let target = text(args, "target")?;
            let strips = frame(&initial, "state")
                .and_then(|f| f["strips"].as_array())
                .ok_or_else(|| anyhow::anyhow!("Strip roster unavailable"))?;
            let strip = strips.iter().find(|s| s["key"] == target).ok_or_else(|| {
                anyhow::anyhow!("Target is absent from this provider's strip roster; use list")
            })?;
            let mut command = json!({"cmd":action,"ch":strip["ch"],"key":target});
            match action {
                "mute" => {
                    command["muted"] = json!(args["muted"]
                        .as_bool()
                        .ok_or_else(|| anyhow::anyhow!("muted must be boolean"))?);
                    if target == "main" {
                        command = json!({"cmd":"main_mute","muted":command["muted"]});
                    }
                }
                "fader" => {
                    let value = args["value"]
                        .as_f64()
                        .filter(|v| (0.0..=1.0).contains(v))
                        .ok_or_else(|| anyhow::anyhow!("value must be in 0..=1"))?;
                    command["value"] = json!(value);
                    if target == "main" {
                        command = json!({"cmd":"main_fader","value":value});
                    }
                }
                _ => {
                    command["field"] = json!(text(args, "field")?);
                    command["value"] = args
                        .get("value")
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("value is required"))?;
                }
            }
            // The engine rejects a missing output relationship witness. Expose
            // the current provider descriptor and pass its exact witness along.
            if let Some(relationships) = frame(&initial, "destination_controls")
                .and_then(|f| f["output_relationships"].as_array())
            {
                if let Some(relationship) = relationships.iter().find(|r| {
                    r["members"]
                        .as_array()
                        .is_some_and(|members| members.iter().any(|member| member == target))
                }) {
                    command["output_relationship"] = relationship.clone();
                }
            }
            command
        }
        _ => anyhow::bail!("Unknown automation action {action:?}"),
    };
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    *dispatched = true;
    let frames = send(engine, &mut client, command, epoch).await?;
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
    Ok(receipt(
        id,
        if action == "scene_recall" && driver != "sim" {
            "uncertain"
        } else {
            "completed"
        },
        json!({"frames":frames,"hardware_verified":false,
        "note":"Engine command completed. Accepted echoes and retained state are not independent hardware verification."}),
        None,
    ))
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
