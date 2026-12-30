//! The reports of finished takes. One is made at a time, on a thread of its
//! own, and is kept beside its take. A recording always has the computer for
//! itself: the work waits until it has ended.
use crate::{recorder, take_folders::TakeFolders, AppState};
use axum::{extract::State as AxumState, http::StatusCode, Json};
use openfader_audio::take_report;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU32, AtomicU8, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::Duration,
};

const PREFERENCE: &str = "take-reports";
/// The recorder can be busy with the end of a take for a moment.
const AFTER_RECORDING: Duration = Duration::from_secs(10);

enum Work {
    /// In thousandths.
    Runs(Arc<AtomicU32>),
    /// Could not be kept beside the take.
    Unsaved(Value),
    Failed(String),
}
static WORK: Mutex<Option<HashMap<String, Work>>> = Mutex::new(None);
static TURN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

fn work() -> MutexGuard<'static, Option<HashMap<String, Work>>> {
    WORK.lock().unwrap_or_else(PoisonError::into_inner)
}

const FREE: u8 = 0;
const SHARED: u8 = 1;
const TAKEN: u8 = 2;

/// How much of the computer the recorder leaves.
async fn left_by(recorder: &recorder::Recorder) -> u8 {
    let state = recorder.request(json!({"op":"state"})).await;
    match state["transport"].as_str() {
        Some("recording") => TAKEN,
        Some("playing") => SHARED,
        _ => FREE,
    }
}

/// Begins to make the report of a take, unless that is under way.
fn begin(root: &Path, id: &str, recorder: &recorder::Recorder) {
    let progress = Arc::new(AtomicU32::new(0));
    {
        let mut work = work();
        let all = work.get_or_insert_default();
        if matches!(all.get(id), Some(Work::Runs(_) | Work::Unsaved(_))) {
            return;
        }
        all.insert(id.to_owned(), Work::Runs(progress.clone()));
    }
    let (root, id, recorder) = (root.to_owned(), id.to_owned(), recorder.clone());
    tokio::spawn(async move {
        let _turn = TURN.acquire().await;
        let left = Arc::new(AtomicU8::new(left_by(&recorder).await));
        let (tell, mut told) = tokio::sync::oneshot::channel();
        // Not one of the runtime, which would wait for it when the host ends.
        let started = std::thread::Builder::new()
            .name("take-report".into())
            .spawn({
                let (left, id) = (left.clone(), id.clone());
                move || {
                    let _ = tell.send(make(&root, &id, &left, &progress));
                }
            });
        let result = if let Err(e) = started {
            Err(e.to_string())
        } else {
            loop {
                tokio::select! {
                    result = &mut told => {
                        break result.unwrap_or_else(|_| Err("the report failed".into()));
                    }
                    () = tokio::time::sleep(Duration::from_millis(300)) => {
                        left.store(left_by(&recorder).await, Ordering::Release);
                    }
                }
            }
        };
        let mut work = work();
        let all = work.get_or_insert_default();
        match result {
            Ok(None) => all.remove(&id),
            Ok(Some(report)) => all.insert(id, Work::Unsaved(report)),
            Err(e) => all.insert(id, Work::Failed(e)),
        };
    });
}

/// Makes and keeps a report. Gives it back when it could not be kept.
fn make(
    root: &Path,
    id: &str,
    left: &AtomicU8,
    progress: &AtomicU32,
) -> Result<Option<Value>, String> {
    let folders = TakeFolders::read(root);
    let folder = folders.of(id);
    let go_on = |done: f64| {
        progress.store((done * 1_000.0) as u32, Ordering::Release);
        while left.load(Ordering::Acquire) == TAKEN {
            std::thread::sleep(Duration::from_millis(200));
        }
        if left.load(Ordering::Acquire) == SHARED {
            std::thread::sleep(Duration::from_millis(30));
        }
        true
    };
    let report = take_report::make_report(folder, id, go_on).map_err(|e| e.to_string())?;
    match take_report::save_report(folder, id, &report) {
        Ok(()) => Ok(None),
        Err(e) => {
            eprintln!("the report of a take is not kept: {e}");
            serde_json::to_value(&report)
                .map(Some)
                .map_err(|e| e.to_string())
        }
    }
}

fn prepares(root: &Path) -> bool {
    recorder::read_preference(
        &root.join(format!("{PREFERENCE}.json")),
        4_096,
        "Cannot read whether reports are prepared",
        "The setting for reports is too large",
    )
    .ok()
    .flatten()
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .is_some_and(|value| value["prepare"] == true)
}

/// Prepares the report of each take that was recorded, where that is wanted.
pub(crate) async fn keep_prepared(recorder: recorder::Recorder) {
    let Some(root) = recorder::data_dir() else {
        return;
    };
    let mut recorded: Option<String> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let state = recorder.request(json!({"op":"state"})).await;
        if state["transport"] == "recording" {
            if let Some(id) = state["selected_take_id"].as_str() {
                recorded = Some(id.to_owned());
            }
        } else if let Some(id) = recorded.take() {
            tokio::time::sleep(AFTER_RECORDING).await;
            if prepares(&root) {
                begin(&root, &id, &recorder);
            }
        }
    }
}

/// A song has the name of the marker at its start.
fn markers(folder: &Path, id: &str) -> Vec<Value> {
    openfader_audio::annotations::read_annotations(&folder.join(id))
        .unwrap_or_default()
        .iter()
        .filter(|marker| !marker.label.trim().is_empty())
        .map(|marker| json!({"frame":marker.frame,"label":marker.label}))
        .collect()
}

/// Gives the report of a take, or how far it is. `begin` has it made. With
/// `prepare` it is chosen whether that happens by itself after a recording.
pub(crate) async fn recorder_report(
    AxumState(app): AxumState<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if !crate::recorder_authorized(&app, &headers) {
        return crate::error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if crate::sees_part(&app, &headers) {
        return crate::part_reply();
    }
    let (Some(root), Some(recorder)) = (recorder::data_dir(), app.recorder.clone()) else {
        return crate::error_reply(StatusCode::SERVICE_UNAVAILABLE, "recorder unavailable");
    };
    let operates = crate::operates(&app, &headers);
    if let Some(prepare) = request["prepare"].as_bool() {
        if !operates {
            return crate::error_reply(StatusCode::FORBIDDEN, "recorder operator access required");
        }
        let value = json!({"version":1,"prepare":prepare});
        return match recorder::write_preference(&root, PREFERENCE, &value, "Not saved") {
            Ok(()) => (StatusCode::OK, Json(json!({"prepare":prepare}))),
            Err(e) => crate::error_reply(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
    }
    let Some(id) = request["take_id"].as_str().map(str::to_owned) else {
        return crate::error_reply(StatusCode::BAD_REQUEST, "invalid report request");
    };
    let look = tokio::task::spawn_blocking({
        let (root, id) = (root.clone(), id.clone());
        move || {
            let folders = TakeFolders::read(&root);
            let folder = folders.of(&id);
            let report = take_report::read_report(folder, &id)?;
            std::io::Result::Ok((report, markers(folder, &id), prepares(&root)))
        }
    })
    .await;
    let (saved, markers, prepare) = match look {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => return crate::error_reply(StatusCode::BAD_REQUEST, e.to_string()),
        Err(_) => {
            return crate::error_reply(StatusCode::INTERNAL_SERVER_ERROR, "report worker failed")
        }
    };
    let ready = |report: Value| {
        let reply = json!({"report":report,"markers":markers,"prepare":prepare});
        (StatusCode::OK, Json(reply))
    };
    if let Some(report) = saved {
        return ready(report);
    }
    let failed = {
        let mut work = work();
        let all = work.get_or_insert_default();
        if let Some(Work::Unsaved(report)) = all.get(&id) {
            return ready(report.clone());
        }
        match all.remove(&id) {
            Some(Work::Failed(e)) => Some(e),
            Some(other) => {
                all.insert(id.clone(), other);
                None
            }
            None => None,
        }
    };
    if let Some(e) = failed {
        return crate::error_reply(StatusCode::BAD_REQUEST, e);
    }
    if request["begin"] == true {
        begin(&root, &id, &recorder);
    }
    let progress = match work().get_or_insert_default().get(&id) {
        Some(Work::Runs(done)) => json!(f64::from(done.load(Ordering::Acquire)) / 1_000.0),
        _ => Value::Null,
    };
    let reply = json!({"report":null,"progress":progress,"prepare":prepare});
    (StatusCode::OK, Json(reply))
}
