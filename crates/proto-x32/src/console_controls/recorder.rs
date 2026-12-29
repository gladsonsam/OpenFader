//! X-LIVE card recorder on the X32: transport, markers, sessions and card
//! state. Measured on an X32 Rack with firmware 4.15 and an X-LIVE card
//! (`/-stat/urec/state` 0..3, `/-stat/urec/etime`/`rtime`, `/-urec/markermax`,
//! `/-urec/marker/NNN/time`, `/-urec/sessionmax`, `/-urec/session/NNN/name`,
//! `/-urec/tracks`, `/-urec/sd1info`/`sd2info`, `/-action/addmarker`) and
//! protocol reference v4.09-02 (`/-urec/sd1state`/`sd2state`,
//! `/-urec/sessionpos`, `/-urec/errormessage`, `/-action/selsession`,
//! `/-action/setposition`). The mixer does not push these values, so they
//! are read only while a console-control page is open. Formatting and
//! deleting are not offered.
use super::{card, presentation::receipt};
use crate::{X32Driver, QUERY_TIMEOUT};
use futures::future::join_all;
use openfader_core::{
    console_controls::{
        ConsoleControl, ConsoleControlChoice, ConsoleControlKind, ConsoleControlNode,
        ConsoleControlResult, ConsoleControlStatus as Status, ConsoleControlWrite,
    },
    native_library::Check,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use serde_json::{json, Value};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

const STATE: &str = "/-stat/urec/state";
const ELAPSED: &str = "/-stat/urec/etime";
const REMAINING: &str = "/-stat/urec/rtime";
const SESSION_MAX: &str = "/-urec/sessionmax";
const SESSION_POS: &str = "/-urec/sessionpos";
const MARKER_MAX: &str = "/-urec/markermax";
const TRACKS: &str = "/-urec/tracks";
const SD1_STATE: &str = "/-urec/sd1state";
const SD2_STATE: &str = "/-urec/sd2state";
const SD1_INFO: &str = "/-urec/sd1info";
const SD2_INFO: &str = "/-urec/sd2info";
const ERROR_MESSAGE: &str = "/-urec/errormessage";
const ADD_MARKER: &str = "/-action/addmarker";
const SELECT_SESSION: &str = "/-action/selsession";
const SET_POSITION: &str = "/-action/setposition";

const LIVE_CARD: i32 = 10;
const MAX_ITEMS: i32 = 100;
const MAX_MS: i32 = 86_399_999;
const MAX_TEXT: usize = 512;
const POLL: Duration = Duration::from_millis(120);
const SETTLE: Duration = Duration::from_secs(3);

type Field<T> = Result<T, String>;

fn decode_int(msg: &OscMessage, range: std::ops::RangeInclusive<i32>) -> anyhow::Result<i32> {
    let value = crate::mapping::strict_int(msg)?;
    anyhow::ensure!(
        range.contains(&value),
        "x32: recorder value {value} outside {range:?} at {}",
        msg.addr
    );
    Ok(value)
}

fn decode_text(msg: &OscMessage) -> anyhow::Result<String> {
    match msg.args.as_slice() {
        [OscType::String(text)] if text.len() <= MAX_TEXT && !text.contains('\0') => {
            Ok(text.clone())
        }
        _ => anyhow::bail!("x32: unexpected recorder text at {}", msg.addr),
    }
}

fn int_field(reply: anyhow::Result<OscMessage>, range: std::ops::RangeInclusive<i32>) -> Field<i32> {
    reply
        .and_then(|msg| decode_int(&msg, range))
        .map_err(|error| format!("{error:#}"))
}

fn text_field(reply: anyhow::Result<OscMessage>) -> Field<String> {
    reply
        .and_then(|msg| decode_text(&msg))
        .map_err(|error| format!("{error:#}"))
}

async fn read_int(
    session: &Arc<OscSession>,
    path: &str,
    range: std::ops::RangeInclusive<i32>,
) -> anyhow::Result<i32> {
    let reply = session.query_timeout(path, QUERY_TIMEOUT).await?;
    decode_int(&reply, range)
}

fn session_name_path(index: i32) -> String {
    format!("/-urec/session/{index:03}/name")
}

fn marker_time_path(index: i32) -> String {
    format!("/-urec/marker/{index:03}/time")
}

async fn ensure_card(session: &Arc<OscSession>) -> anyhow::Result<()> {
    anyhow::ensure!(
        card::observed_type(session).await? == LIVE_CARD,
        "X-LIVE card is not installed"
    );
    Ok(())
}

fn clock(ms: i32) -> String {
    let total = ms.max(0);
    let millis = total % 1000;
    let seconds = total / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, (seconds / 60) % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("{minutes}:{seconds:02}.{millis:03}")
    }
}

fn action(
    path: &str,
    label: &str,
    choices: Vec<ConsoleControlChoice>,
    revision: Value,
    unavailable: Option<String>,
) -> ConsoleControl {
    let blocked = unavailable.is_some() || choices.is_empty();
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: ConsoleControlKind::Action,
        choices,
        revision,
        read_only: blocked,
        unavailable_reason: unavailable.or_else(|| {
            blocked.then(|| "Recorder action is not available now.".to_string())
        }),
        ..Default::default()
    }
}

fn choice(label: &str, value: &str) -> ConsoleControlChoice {
    ConsoleControlChoice {
        label: label.into(),
        value: json!(value),
    }
}

fn shown_text(path: &str, label: &str, value: Field<String>) -> ConsoleControl {
    let (value, reason) = match value {
        Ok(value) => (Some(json!(value)), None),
        Err(error) => (None, Some(format!("Not observed: {error}"))),
    };
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: ConsoleControlKind::Text,
        value,
        read_only: true,
        unavailable_reason: reason,
        ..Default::default()
    }
}

fn shown_number(
    path: &str,
    label: &str,
    value: Field<i32>,
    range: std::ops::RangeInclusive<i32>,
    unit: &str,
) -> ConsoleControl {
    let (value, reason) = match value {
        Ok(value) => (Some(json!(value)), None),
        Err(error) => (None, Some(format!("Not observed: {error}"))),
    };
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: ConsoleControlKind::Number,
        value,
        read_only: true,
        unavailable_reason: reason,
        unit: unit.into(),
        min: Some(f64::from(*range.start())),
        max: Some(f64::from(*range.end())),
        step: Some(1.),
        ..Default::default()
    }
}

fn shown_choice(
    path: &str,
    label: &str,
    value: Field<i32>,
    choices: &[&str],
) -> ConsoleControl {
    let (value, reason) = match value {
        Ok(value) => (Some(json!(value)), None),
        Err(error) => (None, Some(format!("Not observed: {error}"))),
    };
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: ConsoleControlKind::Enumeration,
        value,
        read_only: true,
        unavailable_reason: reason,
        choices: choices
            .iter()
            .enumerate()
            .map(|(index, name)| ConsoleControlChoice {
                label: (*name).into(),
                value: json!(index),
            })
            .collect(),
        ..Default::default()
    }
}

fn revision(id: &str, generation: u64, epoch: u64) -> Value {
    json!({
        "session": generation,
        "browser": epoch,
        "id": id,
        "model": LIVE_CARD,
    })
}

fn with_fields(mut value: Value, fields: Value) -> Value {
    if let (Some(base), Some(fields)) = (value.as_object_mut(), fields.as_object()) {
        for (key, field) in fields {
            base.insert(key.clone(), field.clone());
        }
    }
    value
}

fn revision_id(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}

fn revision_i32(value: &Value, key: &str) -> anyhow::Result<i32> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))
}

fn revision_opt_i32(value: &Value, key: &str) -> anyhow::Result<Option<i32>> {
    match value.get(key) {
        Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("Invalid {key} guard")),
        None => anyhow::bail!("Missing {key} guard"),
    }
}

fn revision_text(value: &Value, key: &str) -> anyhow::Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| text.len() <= MAX_TEXT && !text.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))
}

#[derive(Default)]
struct Main {
    state: i32,
    elapsed: Option<Field<i32>>,
    remaining: Option<Field<i32>>,
    sessions: Option<Field<i32>>,
    markers: Option<Field<i32>>,
    tracks: Option<Field<i32>>,
    sd1_state: Option<Field<i32>>,
    sd2_state: Option<Field<i32>>,
    sd1_info: Option<Field<String>>,
    sd2_info: Option<Field<String>>,
    error: Option<Field<String>>,
}

impl Main {
    fn sessions_opt(&self) -> Option<i32> {
        self.sessions.as_ref()?.as_ref().ok().copied()
    }
    fn markers_opt(&self) -> Option<i32> {
        self.markers.as_ref()?.as_ref().ok().copied()
    }
    fn markers_result(&self) -> Field<i32> {
        self.markers
            .clone()
            .unwrap_or_else(|| Err("Not observed".into()))
    }
    fn cards_ready(&self) -> Option<bool> {
        let first = self.sd1_state.as_ref()?.as_ref().ok().copied();
        let second = self.sd2_state.as_ref()?.as_ref().ok().copied();
        match (first, second) {
            (Some(1), _) | (_, Some(1)) => Some(true),
            (Some(_), Some(_)) => Some(false),
            _ => None,
        }
    }
}

async fn read_main(session: &Arc<OscSession>) -> anyhow::Result<Main> {
    let state = read_int(session, STATE, 0..=3).await?;
    let paths = [
        (ELAPSED, 0..=MAX_MS),
        (REMAINING, 0..=MAX_MS),
        (SESSION_MAX, 0..=MAX_ITEMS),
        (MARKER_MAX, 0..=MAX_ITEMS),
        (TRACKS, 0..=32),
        (SD1_STATE, 0..=3),
        (SD2_STATE, 0..=3),
    ];
    let int_paths: Vec<&str> = paths.iter().map(|(path, _)| *path).collect();
    let ints = join_all(
        int_paths
            .iter()
            .map(|path| session.query_timeout(*path, QUERY_TIMEOUT)),
    );
    let texts = join_all([SD1_INFO, SD2_INFO, ERROR_MESSAGE].map(|path| {
        let session = session.clone();
        async move { session.query_timeout(path, QUERY_TIMEOUT).await }
    }));
    let (ints, texts) = tokio::join!(ints, texts);
    let mut int_results = ints.into_iter().zip(paths.iter().map(|(_, range)| range.clone()));
    let mut next_int = || int_results.next().map(|(reply, range)| int_field(reply, range));
    let elapsed = next_int();
    let remaining = next_int();
    let sessions = next_int();
    let markers = next_int();
    let tracks = next_int();
    let sd1_state = next_int();
    let sd2_state = next_int();
    let mut text_results = texts.into_iter();
    let mut next_text = || text_results.next().map(text_field);
    let sd1_info = next_text();
    let sd2_info = next_text();
    let error = next_text();
    Ok(Main {
        state,
        elapsed,
        remaining,
        sessions,
        markers,
        tracks,
        sd1_state,
        sd2_state,
        sd1_info,
        sd2_info,
        error,
    })
}

fn main_items(main: &Main, generation: u64, epoch: u64) -> Vec<ConsoleControl> {
    let sessions = main.sessions_opt();
    let mut transport = Vec::new();
    if main.state != 0 {
        transport.push(choice("Stop", "stop"));
    }
    if main.state == 2 {
        transport.push(choice("Pause playback", "pause"));
    }
    if matches!(main.state, 0 | 1) && sessions.is_some_and(|count| count > 0) {
        transport.push(choice("Play", "play"));
    }
    let transport_reason = if transport.is_empty() {
        Some("No session is available to play.".to_string())
    } else {
        None
    };
    let transport_guard = with_fields(
        revision("recorder.transport", generation, epoch),
        json!({"state": main.state, "sessions": sessions}),
    );

    let cards_ready = main.cards_ready();
    let record_reason = if main.state != 0 {
        Some("Stop the recorder first.".to_string())
    } else if cards_ready == Some(false) {
        Some("Insert a ready SD card.".to_string())
    } else {
        None
    };
    let record_guard = with_fields(
        revision("recorder.record", generation, epoch),
        json!({"state": main.state, "cards": cards_ready}),
    );

    let markers = main.markers_opt();
    let marker_reason = if main.state != 3 {
        Some("Record first.".to_string())
    } else if main.markers_result().is_err() {
        Some("Marker count is unavailable.".to_string())
    } else if markers.is_some_and(|count| count >= MAX_ITEMS) {
        Some("Marker list is full.".to_string())
    } else {
        None
    };
    let marker_guard = with_fields(
        revision("recorder.marker", generation, epoch),
        json!({"state": main.state, "markers": markers}),
    );

    let sessions_branch = ConsoleControl {
        path: "/recorder/sessions".into(),
        label: "Sessions".into(),
        kind: ConsoleControlKind::Branch,
        unavailable_reason: main
            .sessions
            .as_ref()
            .and_then(|value| value.as_ref().err())
            .map(|error| format!("Sessions unavailable: {error}")),
        ..Default::default()
    };
    let markers_branch = ConsoleControl {
        path: "/recorder/markers".into(),
        label: "Markers".into(),
        kind: ConsoleControlKind::Branch,
        unavailable_reason: main
            .markers
            .as_ref()
            .and_then(|value| value.as_ref().err())
            .map(|error| format!("Markers unavailable: {error}")),
        ..Default::default()
    };
    let error_field = match main.error.clone() {
        Some(Ok(message)) if message.trim().is_empty() => Ok("None".to_string()),
        Some(Ok(message)) => Ok(message),
        Some(Err(error)) => Err(error),
        None => Err("Not read".into()),
    };
    vec![
        shown_choice(
            "/recorder/state",
            "Recorder state",
            Ok(main.state),
            &["Stopped", "Paused", "Playing", "Recording"],
        ),
        action(
            "/recorder.transport",
            "Transport",
            transport,
            transport_guard,
            transport_reason,
        ),
        action(
            "/recorder.record",
            "Start recording",
            vec![choice("Start recording", "record")],
            record_guard,
            record_reason,
        ),
        action(
            "/recorder.marker",
            "Add marker",
            vec![choice("Add marker", "marker")],
            marker_guard,
            marker_reason,
        ),
        shown_text(
            "/recorder/position",
            "Position",
            main.elapsed
                .clone()
                .unwrap_or_else(|| Err("Not read".into()))
                .map(clock),
        ),
        shown_text(
            "/recorder/remaining",
            "Time left",
            main.remaining
                .clone()
                .unwrap_or_else(|| Err("Not read".into()))
                .map(clock),
        ),
        shown_number(
            "/recorder/tracks",
            "Tracks",
            main.tracks
                .clone()
                .unwrap_or_else(|| Err("Not read".into())),
            0..=32,
            "tracks",
        ),
        shown_choice(
            "/recorder/card1_state",
            "SD card 1 state",
            main.sd1_state
                .clone()
                .unwrap_or_else(|| Err("Not read".into())),
            &["None", "Ready", "Protected", "Error"],
        ),
        shown_text(
            "/recorder/card1_info",
            "SD card 1",
            main.sd1_info
                .clone()
                .unwrap_or_else(|| Err("Not read".into())),
        ),
        shown_choice(
            "/recorder/card2_state",
            "SD card 2 state",
            main.sd2_state
                .clone()
                .unwrap_or_else(|| Err("Not read".into())),
            &["None", "Ready", "Protected", "Error"],
        ),
        shown_text(
            "/recorder/card2_info",
            "SD card 2",
            main.sd2_info
                .clone()
                .unwrap_or_else(|| Err("Not read".into())),
        ),
        shown_text("/recorder/error", "Error", error_field),
        sessions_branch,
        markers_branch,
    ]
}

async fn read_sessions(
    session: &Arc<OscSession>,
) -> anyhow::Result<Vec<(i32, Field<String>)>> {
    let max = read_int(session, SESSION_MAX, 0..=MAX_ITEMS).await?;
    let paths: Vec<String> = (1..=max).map(session_name_path).collect();
    let replies = join_all(
        paths
            .iter()
            .map(|path| session.query_timeout(path.as_str(), QUERY_TIMEOUT)),
    )
    .await;
    let rows = (1..=max)
        .zip(replies.into_iter().map(text_field))
        .collect();
    let after = read_int(session, SESSION_MAX, 0..=MAX_ITEMS).await?;
    anyhow::ensure!(after == max, "Session list changed while it was read");
    Ok(rows)
}

fn session_items(
    rows: &[(i32, Field<String>)],
    generation: u64,
    epoch: u64,
) -> Vec<ConsoleControl> {
    rows.iter()
        .map(|(index, name)| {
            let (label, name_value, reason) = match name {
                Ok(name) if !name.trim().is_empty() => {
                    (name.trim().to_string(), json!(name), None)
                }
                Ok(_) => (format!("Session {index}"), json!(""), None),
                Err(error) => (
                    format!("Session {index}"),
                    Value::Null,
                    Some(format!("Name unavailable: {error}")),
                ),
            };
            let guard = with_fields(
                revision("recorder.session", generation, epoch),
                json!({"index": index, "name": name_value}),
            );
            action(
                &format!("/recorder/sessions/{index:03}"),
                &label,
                vec![ConsoleControlChoice {
                    label: "Open".into(),
                    value: json!(index),
                }],
                guard,
                reason,
            )
        })
        .collect()
}

async fn read_markers(
    session: &Arc<OscSession>,
) -> anyhow::Result<(i32, Field<i32>, Vec<(i32, Field<i32>)>)> {
    let state = read_int(session, STATE, 0..=3).await?;
    let max = read_int(session, MARKER_MAX, 0..=MAX_ITEMS).await?;
    let paths: Vec<String> = (1..=max).map(marker_time_path).collect();
    let replies = join_all(
        paths
            .iter()
            .map(|path| session.query_timeout(path.as_str(), QUERY_TIMEOUT)),
    )
    .await;
    let rows = (1..=max)
        .zip(
            replies
                .into_iter()
                .map(|reply| int_field(reply, 0..=MAX_MS)),
        )
        .collect();
    let after = read_int(session, MARKER_MAX, 0..=MAX_ITEMS).await?;
    anyhow::ensure!(after == max, "Marker list changed while it was read");
    Ok((state, Ok(max), rows))
}

fn marker_items(
    state: i32,
    max: Field<i32>,
    rows: &[(i32, Field<i32>)],
    generation: u64,
    epoch: u64,
) -> Vec<ConsoleControl> {
    let max_value = max.as_ref().ok().copied().map(|n| json!(n)).unwrap_or(Value::Null);
    rows.iter()
        .map(|(index, time)| {
            let (label, time_value, time_reason) = match time {
                Ok(time) => (
                    format!("{index} · {}", clock(*time)),
                    json!(time),
                    None,
                ),
                Err(error) => (
                    format!("Marker {index}"),
                    Value::Null,
                    Some(format!("Time unavailable: {error}")),
                ),
            };
            let reason = if let Some(reason) = time_reason {
                Some(reason)
            } else if state == 3 {
                Some("Stop recording first.".to_string())
            } else {
                None
            };
            let guard = with_fields(
                revision("recorder.marker_go", generation, epoch),
                json!({
                    "state": state,
                    "index": index,
                    "time": time_value,
                    "markers": max_value,
                }),
            );
            action(
                &format!("/recorder/markers/{index:03}"),
                &label,
                vec![ConsoleControlChoice {
                    label: "Go".into(),
                    value: json!(index),
                }],
                guard,
                reason,
            )
        })
        .collect()
}

pub(super) async fn node(
    driver: &X32Driver,
    session: &Arc<OscSession>,
    path: &str,
    generation: u64,
) -> anyhow::Result<ConsoleControlNode> {
    ensure_card(session).await?;
    let epoch = driver.console_epoch.load(Ordering::Acquire);
    let (label, layout, items) = match path {
        "/recorder" => {
            let main = read_main(session).await?;
            driver.ensure_current(session)?;
            anyhow::ensure!(
                driver.console_epoch.load(Ordering::Acquire) == epoch,
                "Console controls changed during observation; refresh"
            );
            ensure_card(session).await?;
            (
                "Recorder",
                openfader_core::console_controls::ConsoleControlLayout::Recorder,
                main_items(&main, generation, epoch),
            )
        }
        "/recorder/sessions" => {
            let rows = read_sessions(session).await?;
            driver.ensure_current(session)?;
            anyhow::ensure!(
                driver.console_epoch.load(Ordering::Acquire) == epoch,
                "Console controls changed during observation; refresh"
            );
            ensure_card(session).await?;
            (
                "Sessions",
                openfader_core::console_controls::ConsoleControlLayout::List,
                session_items(&rows, generation, epoch),
            )
        }
        "/recorder/markers" => {
            let (state, max, rows) = read_markers(session).await?;
            driver.ensure_current(session)?;
            anyhow::ensure!(
                driver.console_epoch.load(Ordering::Acquire) == epoch,
                "Console controls changed during observation; refresh"
            );
            ensure_card(session).await?;
            (
                "Markers",
                openfader_core::console_controls::ConsoleControlLayout::List,
                marker_items(state, max, &rows, generation, epoch),
            )
        }
        _ => anyhow::bail!("x32: unknown recorder page"),
    };
    Ok(ConsoleControlNode {
        path: path.into(),
        label: label.into(),
        items,
        unavailable_reason: None,
        layout,
    })
}

enum Action {
    Transport(i32),
    Record,
    Marker,
    Session(i32),
    MarkerGo(i32),
}

impl Action {
    fn id(&self) -> &'static str {
        match self {
            Self::Transport(_) => "recorder.transport",
            Self::Record => "recorder.record",
            Self::Marker => "recorder.marker",
            Self::Session(_) => "recorder.session",
            Self::MarkerGo(_) => "recorder.marker_go",
        }
    }
}

fn parse_action(request: &ConsoleControlWrite) -> anyhow::Result<Action> {
    match request.path.as_str() {
        "/recorder.transport" => {
            let target = match request.value.as_str() {
                Some("stop") => 0,
                Some("pause") => 1,
                Some("play") => 2,
                _ => anyhow::bail!("Invalid recorder transport action"),
            };
            Ok(Action::Transport(target))
        }
        "/recorder.record" => {
            anyhow::ensure!(
                request.value.as_str() == Some("record"),
                "Invalid recorder record action"
            );
            Ok(Action::Record)
        }
        "/recorder.marker" => {
            anyhow::ensure!(
                request.value.as_str() == Some("marker"),
                "Invalid recorder marker action"
            );
            Ok(Action::Marker)
        }
        path if path.starts_with("/recorder/sessions/") => {
            let index = parse_index(path, "/recorder/sessions/")?;
            anyhow::ensure!(
                request.value.as_i64() == Some(i64::from(index)),
                "Invalid session action"
            );
            Ok(Action::Session(index))
        }
        path if path.starts_with("/recorder/markers/") => {
            let index = parse_index(path, "/recorder/markers/")?;
            anyhow::ensure!(
                request.value.as_i64() == Some(i64::from(index)),
                "Invalid marker action"
            );
            Ok(Action::MarkerGo(index))
        }
        _ => anyhow::bail!("Unknown recorder control"),
    }
}

fn parse_index(path: &str, prefix: &str) -> anyhow::Result<i32> {
    let text = path
        .strip_prefix(prefix)
        .ok_or_else(|| anyhow::anyhow!("Unknown recorder control"))?;
    anyhow::ensure!(
        text.len() == 3 && text.bytes().all(|b| b.is_ascii_digit()),
        "Unknown recorder index"
    );
    let index = text
        .parse::<i32>()
        .map_err(|_| anyhow::anyhow!("Unknown recorder index"))?;
    anyhow::ensure!(
        (1..=MAX_ITEMS).contains(&index),
        "Recorder index is out of range"
    );
    Ok(index)
}

fn reject(message: impl Into<String>) -> ConsoleControlResult {
    receipt(Status::Rejected, None, Some(message.into()))
}

fn uncertain(message: impl Into<String>) -> ConsoleControlResult {
    receipt(Status::Uncertain, None, Some(message.into()))
}

async fn state_is(driver: &X32Driver, session: &Arc<OscSession>) -> anyhow::Result<i32> {
    let reply = session.query_timeout(STATE, QUERY_TIMEOUT).await?;
    let state = decode_int(&reply, 0..=3)?;
    driver.ensure_current(session)?;
    Ok(state)
}

async fn wait_state(
    driver: &X32Driver,
    session: &Arc<OscSession>,
    target: i32,
    check: Check<'_>,
) -> Option<i32> {
    let started = Instant::now();
    let mut last = None;
    loop {
        match state_is(driver, session).await {
            Ok(state) => {
                last = Some(state);
                if state == target {
                    return Some(state);
                }
            }
            Err(_) => {
                if driver.ensure_current(session).is_err() || !check() {
                    return last;
                }
            }
        }
        if started.elapsed() >= SETTLE || driver.ensure_current(session).is_err() || !check() {
            return last;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_marker_count(session: &Arc<OscSession>, expected: i32) -> Field<i32> {
    let started = Instant::now();
    let mut last = Err("Marker count unavailable".to_string());
    loop {
        match session
            .query_timeout(MARKER_MAX, QUERY_TIMEOUT)
            .await
            .and_then(|reply| decode_int(&reply, 0..=MAX_ITEMS))
        {
            Ok(count) if count > expected => return Ok(count),
            Ok(count) => last = Ok(count),
            Err(error) => last = Err(format!("{error:#}")),
        }
        if started.elapsed() >= SETTLE {
            return last;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_session(
    session: &Arc<OscSession>,
    index: i32,
) -> Field<i32> {
    let started = Instant::now();
    let mut last = Err("Selected session unavailable".to_string());
    loop {
        match session
            .query_timeout(SESSION_POS, QUERY_TIMEOUT)
            .await
            .and_then(|reply| decode_int(&reply, 0..=MAX_ITEMS))
        {
            Ok(selected) if selected == index => return Ok(selected),
            Ok(selected) => last = Ok(selected),
            Err(error) => last = Err(format!("{error:#}")),
        }
        if started.elapsed() >= SETTLE {
            return last;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_position(
    session: &Arc<OscSession>,
    target: i32,
    started: Instant,
) -> Field<i32> {
    let deadline = Instant::now() + SETTLE;
    let mut last = "Playback position unavailable".to_string();
    loop {
        match session
            .query_timeout(ELAPSED, QUERY_TIMEOUT)
            .await
            .and_then(|reply| decode_int(&reply, 0..=MAX_MS))
        {
            Ok(position) => {
                let elapsed = started.elapsed().as_millis() as i64;
                let difference = (i64::from(position) - i64::from(target)).abs();
                if difference <= 1500 + elapsed {
                    return Ok(position);
                }
                last = format!("Recorder position reads {} after the action", clock(position));
            }
            Err(error) => last = format!("{error:#}"),
        }
        if Instant::now() >= deadline {
            return Err(last);
        }
        tokio::time::sleep(POLL).await;
    }
}

pub(super) async fn write(
    driver: &X32Driver,
    request: &ConsoleControlWrite,
    check: Check<'_>,
) -> anyhow::Result<ConsoleControlResult> {
    let action = match parse_action(request) {
        Ok(action) => action,
        Err(error) => return Ok(reject(error.to_string())),
    };
    let session = driver.session()?;
    let generation = driver.route_generation_for(&session)?;
    let revision = &request.revision;
    let _lane = driver.writes.write().await;
    let epoch = driver.console_epoch.load(Ordering::Acquire);
    if revision_id(revision) != Some(action.id())
        || revision.get("session").and_then(Value::as_u64) != Some(generation)
        || revision.get("browser").and_then(Value::as_u64) != Some(epoch)
        || revision.get("model").and_then(Value::as_i64) != Some(i64::from(LIVE_CARD))
    {
        return Ok(reject("Stale recorder revision; refresh first."));
    }
    driver.ensure_current(&session)?;
    if !check() {
        return Ok(reject("Console control authority expired."));
    }
    if let Err(error) = ensure_card(&session).await {
        return Ok(reject(format!("X-LIVE unavailable: {error}")));
    }
    driver.ensure_current(&session)?;
    if !check() {
        return Ok(reject("Console control authority expired."));
    }

    let (address, argument, verification) = match &action {
        Action::Transport(target) => {
            let live_state = match read_int(&session, STATE, 0..=3).await {
                Ok(state) => state,
                Err(error) => return Ok(reject(format!("Recorder state unavailable: {error:#}"))),
            };
            let live_sessions = read_int(&session, SESSION_MAX, 0..=MAX_ITEMS)
                .await
                .ok();
            let expected_state = match revision_i32(revision, "state") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_sessions = match revision_opt_i32(revision, "sessions") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let allowed = match *target {
                0 => live_state != 0,
                1 => live_state == 2,
                2 => matches!(live_state, 0 | 1) && live_sessions.is_some_and(|n| n > 0),
                _ => false,
            };
            if !allowed
                || live_state != expected_state
                || live_sessions != expected_sessions
            {
                return Ok(reject("Recorder state or session list changed; refresh first."));
            }
            (STATE, OscType::Int(*target), Verification::State(*target))
        }
        Action::Record => {
            let live_state = match read_int(&session, STATE, 0..=3).await {
                Ok(state) => state,
                Err(error) => return Ok(reject(format!("Recorder state unavailable: {error:#}"))),
            };
            let sd1 = read_int(&session, SD1_STATE, 0..=3).await.ok();
            let sd2 = read_int(&session, SD2_STATE, 0..=3).await.ok();
            let live_cards = match (sd1, sd2) {
                (Some(1), _) | (_, Some(1)) => Some(true),
                (Some(_), Some(_)) => Some(false),
                _ => None,
            };
            let expected_state = match revision_i32(revision, "state") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_cards = match revision_opt_bool(revision, "cards") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            if live_state != 0 || live_state != expected_state || live_cards != expected_cards {
                return Ok(reject("Recorder or card state changed; refresh first."));
            }
            if live_cards == Some(false) {
                return Ok(reject("Insert a ready SD card."));
            }
            (STATE, OscType::Int(3), Verification::State(3))
        }
        Action::Marker => {
            let live_state = match read_int(&session, STATE, 0..=3).await {
                Ok(state) => state,
                Err(error) => return Ok(reject(format!("Recorder state unavailable: {error:#}"))),
            };
            let live_markers = match read_int(&session, MARKER_MAX, 0..=MAX_ITEMS).await {
                Ok(value) => value,
                Err(error) => return Ok(reject(format!("Marker count unavailable: {error:#}"))),
            };
            let expected_state = match revision_i32(revision, "state") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_markers = match revision_opt_i32(revision, "markers") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            if live_state != 3
                || live_state != expected_state
                || expected_markers != Some(live_markers)
            {
                return Ok(reject("Recorder state or marker list changed; refresh first."));
            }
            if live_markers >= MAX_ITEMS {
                return Ok(reject("Marker list is full."));
            }
            (
                ADD_MARKER,
                OscType::Int(1),
                Verification::MarkerCount(live_markers),
            )
        }
        Action::Session(index) => {
            let max = match read_int(&session, SESSION_MAX, 0..=MAX_ITEMS).await {
                Ok(value) => value,
                Err(error) => return Ok(reject(format!("Session list unavailable: {error:#}"))),
            };
            let expected_name = match revision_text(revision, "name") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_index = match revision_i32(revision, "index") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            if expected_index != *index || *index > max {
                return Ok(reject("Session list changed; refresh first."));
            }
            let live_name = match session
                .query_timeout(&session_name_path(*index), QUERY_TIMEOUT)
                .await
                .and_then(|reply| decode_text(&reply))
            {
                Ok(name) => name,
                Err(error) => return Ok(reject(format!("Session name unavailable: {error:#}"))),
            };
            if live_name != expected_name {
                return Ok(reject("Session list changed; refresh first."));
            }
            (
                SELECT_SESSION,
                OscType::Int(*index),
                Verification::Session(*index),
            )
        }
        Action::MarkerGo(index) => {
            let live_state = match read_int(&session, STATE, 0..=3).await {
                Ok(state) => state,
                Err(error) => return Ok(reject(format!("Recorder state unavailable: {error:#}"))),
            };
            let expected_state = match revision_i32(revision, "state") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_index = match revision_i32(revision, "index") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            let expected_time = match revision_i32(revision, "time") {
                Ok(value) => value,
                Err(error) => return Ok(reject(error.to_string())),
            };
            if live_state == 3 || live_state != expected_state || expected_index != *index {
                return Ok(reject(
                    if live_state == 3 {
                        "Stop recording first."
                    } else {
                        "Recorder state changed; refresh first."
                    },
                ));
            }
            let live_time = match session
                .query_timeout(&marker_time_path(*index), QUERY_TIMEOUT)
                .await
                .and_then(|reply| decode_int(&reply, 0..=MAX_MS))
            {
                Ok(time) => time,
                Err(error) => return Ok(reject(format!("Marker time unavailable: {error:#}"))),
            };
            if live_time != expected_time {
                return Ok(reject("Marker list changed; refresh first."));
            }
            (
                SET_POSITION,
                OscType::Int(live_time),
                Verification::Position(live_time),
            )
        }
    };
    driver.ensure_current(&session)?;
    if !check() {
        return Ok(reject("Console control authority expired."));
    }
    let next = epoch
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("x32: console revision exhausted"))?;
    driver.console_epoch.store(next, Ordering::Release);
    if let Err(error) = driver.retire_console_attempt(&session, generation) {
        return Ok(uncertain(format!(
            "Recorder action not attempted; proof retirement failed: {error}"
        )));
    }
    if !check() {
        return Ok(reject(
            "Console control authority expired before recorder action.",
        ));
    }
    let sent_at = Instant::now();
    let sent = session.send(address, vec![argument]).await;
    let retired = driver.retire_console_attempt(&session, generation);
    if let Err(error) = retired {
        return Ok(uncertain(format!(
            "Recorder action attempted but proof retirement failed: {error}"
        )));
    }
    if let Err(error) = sent {
        return Ok(uncertain(format!(
            "Recorder action not confirmed: {error}"
        )));
    }
    let result = match verification {
        Verification::State(target) => {
            let state = wait_state(driver, &session, target, check).await;
            match state {
                Some(state) if state == target => {
                    receipt(
                        Status::Verified,
                        None,
                        Some("Recorder state was read back; audio output was not verified.".into()),
                    )
                }
                Some(state) => uncertain(format!("Recorder reported state {state} after the action")),
                None => uncertain("Recorder state unavailable after the action".to_string()),
            }
        }
        Verification::MarkerCount(expected) => {
            let count = wait_marker_count(&session, expected).await;
            match count {
                Ok(count) if count > expected => receipt(
                    Status::Verified,
                    None,
                    Some("Marker was added; marker count reads back.".into()),
                ),
                Ok(count) => uncertain(format!(
                    "Marker count reads {count} after the action"
                )),
                Err(error) => uncertain(format!(
                    "Marker count unavailable after the action: {error}"
                )),
            }
        }
        Verification::Session(index) => {
            let selected = wait_session(&session, index).await;
            match selected {
                Ok(selected) if selected == index => receipt(
                    Status::Verified,
                    None,
                    Some(format!("Session {index} opened.")),
                ),
                Ok(selected) => uncertain(format!(
                    "Recorder reports session {selected} selected after opening {index}"
                )),
                Err(error) => uncertain(format!(
                    "Selected session unavailable after the action: {error}"
                )),
            }
        }
        Verification::Position(target) => {
            let position = wait_position(&session, target, sent_at).await;
            match position {
                Ok(position) => receipt(
                    Status::Verified,
                    None,
                    Some(format!(
                        "Recorder position {} reads back.",
                        clock(position)
                    )),
                ),
                Err(error) => uncertain(format!(
                    "Recorder position unavailable after the action: {error}"
                )),
            }
        }
    };
    if driver.ensure_current(&session).is_err() || !check() {
        return Ok(uncertain(
            "Session or authority changed after recorder action.",
        ));
    }
    Ok(result)
}

fn revision_opt_bool(value: &Value, key: &str) -> anyhow::Result<Option<bool>> {
    match value.get(key) {
        Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("Invalid {key} guard")),
        None => anyhow::bail!("Missing {key} guard"),
    }
}

enum Verification {
    State(i32),
    MarkerCount(i32),
    Session(i32),
    Position(i32),
}
