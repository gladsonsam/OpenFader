//! WING-LIVE card recorder and USB media pages in the console controls.
//! Status is read only while a page is open.
use crate::{WingDriver, QUERY_TIMEOUT};
use anyhow::{ensure, Context};
use openfader_core::{
    console_controls::{
        ConsoleControl, ConsoleControlChoice, ConsoleControlKind as Kind, ConsoleControlLayout,
        ConsoleControlNode, ConsoleControlResult, ConsoleControlStatus as Status,
        ConsoleControlWrite, RecorderRole,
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

const CARD_TYPE: &str = "/cards/$type";
const SDLINK: &str = "/cards/wlive/sdlink";
const MAX_MS: i64 = 360_000_000;
const MAX_ITEMS: usize = 100;
const MAX_TEXT: usize = 512;
const MAX_DESCRIBE: usize = 256 * 1024;
const POLL: Duration = Duration::from_millis(120);
const SETTLE: Duration = Duration::from_secs(4);
const STATES: [&str; 4] = ["STOP", "PPAUSE", "PLAY", "REC"];
const SD_STATES: [&str; 5] = ["NONE", "READY", "PROTECT", "ERASE", "ERROR"];
const TRACKS: [&str; 3] = ["32", "16", "8"];
const PLAY_MODES: [&str; 3] = ["PLAY", "A->B", "LOOP"];
const MAX_SONGS: usize = 999;
const PLAY_STATES: [&str; 4] = ["STOP", "PLAY", "PAUSE", "ERROR"];

type Field<T> = Result<T, String>;

fn reject(message: impl Into<String>) -> ConsoleControlResult {
    ConsoleControlResult {
        status: Status::Rejected,
        control: None,
        message: Some(message.into()),
    }
}

fn uncertain(message: impl Into<String>) -> ConsoleControlResult {
    ConsoleControlResult {
        status: Status::Uncertain,
        control: None,
        message: Some(message.into()),
    }
}

fn receipt(status: Status, message: impl Into<String>) -> ConsoleControlResult {
    ConsoleControlResult {
        status,
        control: None,
        message: Some(message.into()),
    }
}

fn choice(label: &str, value: &str) -> ConsoleControlChoice {
    ConsoleControlChoice {
        label: label.into(),
        value: json!(value),
    }
}

fn shown_choice(
    path: &str,
    label: &str,
    value: Field<String>,
    choices: &[(&str, &str)],
) -> ConsoleControl {
    let (value, reason) = match value {
        Ok(value) => (Some(json!(value)), None),
        Err(error) => (None, Some(format!("Not observed: {error}"))),
    };
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: Kind::Enumeration,
        value,
        unavailable_reason: reason,
        choices: choices
            .iter()
            .map(|(label, value)| choice(label, value))
            .collect(),
        ..Default::default()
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
        kind: Kind::Text,
        value,
        unavailable_reason: reason,
        ..Default::default()
    }
}

fn shown_number(path: &str, label: &str, value: Field<i32>) -> ConsoleControl {
    let (value, reason) = match value {
        Ok(value) => (Some(json!(value)), None),
        Err(error) => (None, Some(format!("Not observed: {error}"))),
    };
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: Kind::Integer,
        value,
        unavailable_reason: reason,
        min: Some(0.),
        max: Some(MAX_ITEMS as f64),
        step: Some(1.),
        ..Default::default()
    }
}

fn clock(ms: i64) -> String {
    let total = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn first_text(msg: &OscMessage) -> anyhow::Result<String> {
    match msg.args.as_slice() {
        [OscType::String(text)] if text.len() <= MAX_TEXT && !text.contains('\0') => {
            Ok(text.clone())
        }
        _ => anyhow::bail!("unexpected text reply at {}", msg.addr),
    }
}

async fn read_text(session: &Arc<OscSession>, path: &str) -> anyhow::Result<String> {
    let msg = session.query_timeout(path, QUERY_TIMEOUT).await?;
    first_text(&msg)
}

fn decode_int(msg: &OscMessage, min: i32, max: i32) -> anyhow::Result<i32> {
    let value = match msg.args.as_slice() {
        [OscType::Int(value)] => *value,
        [OscType::String(_), OscType::Float(raw), OscType::Int(value)] if raw.is_finite() => {
            *value
        }
        [OscType::String(_), OscType::Float(raw), OscType::Float(value)] if raw.is_finite() => {
            let value = *value;
            ensure!(
                value.is_finite() && value.fract() == 0.,
                "invalid integer at {}",
                msg.addr
            );
            value as i32
        }
        _ => anyhow::bail!("unexpected integer reply at {}", msg.addr),
    };
    ensure!(
        (min..=max).contains(&value),
        "integer {value} outside {min}..{max} at {}",
        msg.addr
    );
    Ok(value)
}

fn decode_ms(msg: &OscMessage) -> anyhow::Result<i64> {
    let value = match msg.args.as_slice() {
        [OscType::String(_), OscType::Float(raw), OscType::Float(value)] if raw.is_finite() => {
            f64::from(*value)
        }
        [OscType::Float(value)] if value.is_finite() => f64::from(*value),
        _ => anyhow::bail!("unexpected time reply at {}", msg.addr),
    };
    ensure!(
        value.is_finite() && (0. ..=MAX_MS as f64).contains(&value),
        "time outside range at {}",
        msg.addr
    );
    Ok(value.round() as i64)
}

async fn read_int_field(
    session: &Arc<OscSession>,
    path: &str,
    min: i32,
    max: i32,
) -> Field<i32> {
    session
        .query_timeout(path, QUERY_TIMEOUT)
        .await
        .and_then(|msg| decode_int(&msg, min, max))
        .map_err(|error| format!("{error:#}"))
}

async fn read_text_field(session: &Arc<OscSession>, path: &str) -> Field<String> {
    read_text(session, path)
        .await
        .map_err(|error| format!("{error:#}"))
}

async fn read_enum_field(
    session: &Arc<OscSession>,
    path: &str,
    allowed: &[&str],
) -> Field<String> {
    let text = read_text_field(session, path).await?;
    allowed
        .contains(&text.as_str())
        .then_some(text)
        .ok_or_else(|| format!("unknown value at {path}"))
}

async fn read_ms_field(session: &Arc<OscSession>, path: &str) -> Field<i64> {
    session
        .query_timeout(path, QUERY_TIMEOUT)
        .await
        .and_then(|msg| decode_ms(&msg))
        .map_err(|error| format!("{error:#}"))
}

pub(crate) async fn describe_node(
    session: &Arc<OscSession>,
    path: &str,
) -> anyhow::Result<String> {
    let msg = session
        .query_with_args_timeout(
            path,
            vec![OscType::String("?".into())],
            QUERY_TIMEOUT,
            |m| matches!(m.args.as_slice(), [OscType::String(_)]),
        )
        .await?;
    let [OscType::String(text)] = msg.args.as_slice() else {
        unreachable!()
    };
    ensure!(
        text.len() <= MAX_DESCRIBE && !text.contains('\0'),
        "node description is too long"
    );
    Ok(text.clone())
}

pub(crate) fn describe_list(
    text: &str,
    key: &str,
    max_items: usize,
    max_bytes: usize,
) -> anyhow::Result<Vec<String>> {
    let mut rows = text.lines().filter_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(key)?;
        rest.starts_with(|c: char| c.is_ascii_whitespace())
            .then_some(rest.trim_start())
    });
    let row = rows.next().context("list was not returned")?;
    ensure!(rows.next().is_none(), "ambiguous list");
    let rest = row
        .strip_prefix("list")
        .context("unsupported list format")?;
    ensure!(
        rest.starts_with(|c: char| c.is_ascii_whitespace()),
        "unsupported list format"
    );
    let inner = rest
        .trim()
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
        .context("incomplete list")?;
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    let items: Vec<String> = inner.split(',').map(|item| item.trim().to_owned()).collect();
    ensure!(items.len() <= max_items, "list has too many entries");
    ensure!(
        items
            .iter()
            .all(|item| item.len() <= max_bytes && !item.contains(['[', ']', '\0'])),
        "unsupported or ambiguous list"
    );
    Ok(items)
}

pub(crate) async fn read_play_index(session: &Arc<OscSession>) -> Field<i32> {
    read_int_field(session, "/play/$actidx", 0, MAX_SONGS as i32).await
}

pub(crate) async fn read_play_file(session: &Arc<OscSession>) -> Field<String> {
    read_text_field(session, "/play/$actfile").await
}

async fn read_songs(session: &Arc<OscSession>) -> Field<Vec<String>> {
    let text = describe_node(session, "/play")
        .await
        .map_err(|error| format!("{error:#}"))?;
    describe_list(&text, "$songs", MAX_SONGS, 256).map_err(|error| format!("{error:#}"))
}

#[derive(Clone)]
struct SlotSet {
    key: &'static str,
    label: &'static str,
    slots: Vec<u16>,
}

struct SlotStatus {
    state: Field<String>,
    time: Field<i64>,
    free: Field<i64>,
    sessions: Field<i32>,
    markers: Field<i32>,
    sdstate: Field<String>,
    error: Field<String>,
    tracks: Field<String>,
    playmode: Field<String>,
}

fn slot_base(slot: u16) -> String {
    format!("/cards/wlive/{slot}")
}

async fn read_slot(session: &Arc<OscSession>, slot: u16) -> SlotStatus {
    let base = slot_base(slot);
    let [state, time, free, sessions, markers, sdstate, error] = [
        "state",
        "etime",
        "sdfree",
        "sessions",
        "markers",
        "sdstate",
        "errormessage",
    ]
    .map(|leaf| format!("{base}/$stat/{leaf}"));
    let [tracks, playmode] = ["rectracks", "playmode"].map(|leaf| format!("{base}/cfg/{leaf}"));
    let (state, time, free, sessions, markers, sdstate, error, tracks, playmode) = tokio::join!(
        read_enum_field(session, &state, &STATES),
        read_ms_field(session, &time),
        read_ms_field(session, &free),
        read_int_field(session, &sessions, 0, MAX_ITEMS as i32),
        read_int_field(session, &markers, 0, MAX_ITEMS as i32),
        read_enum_field(session, &sdstate, &SD_STATES),
        read_text_field(session, &error),
        read_enum_field(session, &tracks, &TRACKS),
        read_enum_field(session, &playmode, &PLAY_MODES),
    );
    SlotStatus {
        state,
        time,
        free,
        sessions,
        markers,
        sdstate,
        error,
        tracks,
        playmode,
    }
}

fn merge<T: Clone>(values: &[Field<T>]) -> Field<T> {
    let mut last = None;
    for value in values {
        match value {
            Ok(value) => return Ok(value.clone()),
            Err(error) => last = Some(error.clone()),
        }
    }
    Err(last.unwrap_or_else(|| "not observed".into()))
}

struct SetStatus {
    state: Field<String>,
    time: Field<i64>,
    free: Field<i64>,
    sessions: Field<i32>,
    markers: Field<i32>,
    sdstate: Field<String>,
    error: Field<String>,
    tracks: Field<String>,
    playmode: Field<String>,
    states: Vec<Field<String>>,
    sdstates_each: Vec<Field<String>>,
    markers_each: Vec<Field<i32>>,
    tracks_each: Vec<Field<String>>,
    playmodes_each: Vec<Field<String>>,
}

async fn read_set_status(session: &Arc<OscSession>, set: &SlotSet) -> SetStatus {
    let mut rows = Vec::new();
    for &slot in &set.slots {
        rows.push(read_slot(session, slot).await);
    }
    let states: Vec<Field<String>> = rows.iter().map(|row| row.state.clone()).collect();
    let sdstates_each: Vec<Field<String>> = rows.iter().map(|row| row.sdstate.clone()).collect();
    let markers_each: Vec<Field<i32>> = rows.iter().map(|row| row.markers.clone()).collect();
    let tracks_each: Vec<Field<String>> = rows.iter().map(|row| row.tracks.clone()).collect();
    let playmodes_each: Vec<Field<String>> = rows.iter().map(|row| row.playmode.clone()).collect();
    SetStatus {
        state: merge(&states),
        time: merge(&rows.iter().map(|row| row.time.clone()).collect::<Vec<_>>()),
        free: merge(&rows.iter().map(|row| row.free.clone()).collect::<Vec<_>>()),
        sessions: merge(&rows.iter().map(|row| row.sessions.clone()).collect::<Vec<_>>()),
        markers: merge(&markers_each),
        sdstate: merge(&rows.iter().map(|row| row.sdstate.clone()).collect::<Vec<_>>()),
        error: merge(&rows.iter().map(|row| row.error.clone()).collect::<Vec<_>>()),
        tracks: merge(&tracks_each),
        playmode: merge(&playmodes_each),
        states,
        sdstates_each,
        markers_each,
        tracks_each,
        playmodes_each,
    }
}

impl WingDriver {
    pub(crate) async fn card_present(&self, session: &Arc<OscSession>) -> bool {
        read_text(session, CARD_TYPE)
            .await
            .is_ok_and(|kind| kind == "WLIVE")
    }

    async fn ensure_card(&self, session: &Arc<OscSession>) -> anyhow::Result<()> {
        let kind = read_text(session, CARD_TYPE)
            .await
            .context("Card type unavailable")?;
        ensure!(kind == "WLIVE", "No WING-LIVE card is installed.");
        Ok(())
    }

    async fn card_sets(&self, session: &Arc<OscSession>) -> anyhow::Result<Vec<SlotSet>> {
        let link = read_text(session, SDLINK)
            .await
            .context("Card link state unavailable")?;
        match link.as_str() {
            "IND" => Ok(vec![
                SlotSet {
                    key: "card1",
                    label: "Card 1",
                    slots: vec![1],
                },
                SlotSet {
                    key: "card2",
                    label: "Card 2",
                    slots: vec![2],
                },
            ]),
            "PAR" => Ok(vec![SlotSet {
                key: "both",
                label: "Both cards",
                slots: vec![1, 2],
            }]),
            _ => anyhow::bail!("Unknown card link state"),
        }
    }

    fn card_action(
        path: String,
        label: &str,
        choices: Vec<ConsoleControlChoice>,
        revision: Value,
        reason: Option<String>,
    ) -> ConsoleControl {
        let blocked = reason.is_some() || choices.is_empty();
        ConsoleControl {
            path,
            label: label.into(),
            kind: Kind::Action,
            choices,
            revision,
            read_only: blocked,
            unavailable_reason: reason.or_else(|| {
                blocked.then(|| "Recorder action is not available now.".to_string())
            }),
            ..Default::default()
        }
    }

    fn setting_control(
        path: String,
        label: &str,
        value: Field<String>,
        choices: &[(&str, &str)],
        revision: Value,
    ) -> ConsoleControl {
        let (value, reason) = match value {
            Ok(value) => (Some(json!(value)), None),
            Err(error) => (None, Some(format!("Not observed: {error}"))),
        };
        ConsoleControl {
            path,
            label: label.into(),
            kind: Kind::Enumeration,
            value,
            read_only: reason.is_some(),
            unavailable_reason: reason,
            revision,
            choices: choices
                .iter()
                .map(|(label, value)| choice(label, value))
                .collect(),
            ..Default::default()
        }
    }

    fn card_main_items(
        &self,
        set: &SlotSet,
        status: &SetStatus,
        generation: u64,
    ) -> Vec<ConsoleControl> {
        let key = set.key;
        let label = set.label;
        let state = status.state.clone();
        let sessions = status.sessions.as_ref().ok().copied();
        let state_text = state.as_ref().ok().cloned();
        let mut transport = Vec::new();
        if let Some(state) = state_text.as_deref() {
            if state != "STOP" {
                transport.push(choice("Stop", "stop"));
            }
            if matches!(state, "PLAY" | "REC") {
                transport.push(choice("Pause", "pause"));
            }
            if matches!(state, "STOP" | "PPAUSE") && sessions.is_some_and(|count| count > 0) {
                transport.push(choice("Play", "play"));
            }
        }
        let transport_reason = if state.is_err() {
            Some("Recorder state is unavailable.".to_string())
        } else if transport.is_empty() {
            Some(match state_text.as_deref() {
                Some("STOP") => "No session is available to play.".to_string(),
                _ => "Recorder action is not available now.".to_string(),
            })
        } else {
            None
        };
        let expected_states: Vec<String> = status
            .states
            .iter()
            .map(|value| value.clone().unwrap_or_default())
            .collect();
        let transport_guard = json!({
            "id": "transport",
            "session": generation,
            "key": key,
            "states": expected_states,
            "sessions": sessions,
        });

        let sdstate = status.sdstate.as_ref().ok().cloned();
        let record_reason = match state_text.as_deref() {
            Some("STOP") => match sdstate.as_deref() {
                Some("READY") => None,
                Some(_) => Some("Insert a ready SD card.".to_string()),
                None => Some("Card state is unavailable.".to_string()),
            },
            Some(_) => Some("Stop the recorder first.".to_string()),
            None => Some("Recorder state is unavailable.".to_string()),
        };
        let expected_sd: Vec<String> = status
            .sdstates_each
            .iter()
            .map(|value| value.clone().unwrap_or_default())
            .collect();
        let record_guard = json!({
            "id": "record",
            "session": generation,
            "key": key,
            "states": expected_states,
            "sdstates": expected_sd,
        });

        let marker_reason = if status.markers.is_err() {
            Some("Marker count is unavailable.".to_string())
        } else if status.markers.as_ref().ok().copied().is_some_and(|n| n >= MAX_ITEMS as i32) {
            Some("Marker list is full.".to_string())
        } else {
            None
        };
        let expected_markers: Vec<i32> = status
            .markers_each
            .iter()
            .map(|value| value.clone().unwrap_or_default())
            .collect();
        let marker_guard = json!({
            "id": "marker",
            "session": generation,
            "key": key,
            "markers": expected_markers,
        });

        let tracks_guard = json!({
            "id": "tracks",
            "session": generation,
            "key": key,
            "values": status.tracks_each.iter().map(|value| value.clone().unwrap_or_default()).collect::<Vec<_>>(),
        });
        let playmode_guard = json!({
            "id": "playmode",
            "session": generation,
            "key": key,
            "values": status.playmodes_each.iter().map(|value| value.clone().unwrap_or_default()).collect::<Vec<_>>(),
        });
        let running = match state_text.as_deref() {
            Some("PLAY") => "play",
            Some("PPAUSE") => "pause",
            Some("REC") => "record",
            _ => "stop",
        };
        let part = |role, item| ConsoleControl {
            role: Some(role),
            ..item
        };
        let items = vec![
            part(
                RecorderRole::State,
                shown_choice(
                    &format!("/recorder/{key}-state"),
                    "Recorder state",
                    status.state.clone(),
                    &[
                        ("Stopped", "STOP"),
                        ("Paused", "PPAUSE"),
                        ("Playing", "PLAY"),
                        ("Recording", "REC"),
                    ],
                ),
            ),
            part(
                RecorderRole::Position,
                shown_text(
                    &format!("/recorder/{key}-time"),
                    "Position",
                    status.time.clone().map(clock),
                ),
            ),
            part(
                RecorderRole::Remaining,
                shown_text(
                    &format!("/recorder/{key}-space"),
                    "Time left",
                    status.free.clone().map(clock),
                ),
            ),
            part(
                RecorderRole::Transport,
                ConsoleControl {
                    value: Some(json!(running)),
                    ..Self::card_action(
                        format!("/recorder/{key}-transport"),
                        "Transport",
                        transport,
                        transport_guard,
                        transport_reason,
                    )
                },
            ),
            part(
                RecorderRole::Record,
                ConsoleControl {
                    value: Some(json!(running == "record")),
                    ..Self::card_action(
                        format!("/recorder/{key}-record"),
                        "Start recording",
                        vec![choice("Record", "record")],
                        record_guard,
                        record_reason,
                    )
                },
            ),
            part(
                RecorderRole::Marker,
                Self::card_action(
                    format!("/recorder/{key}-marker"),
                    "Add marker",
                    vec![choice("Add marker", "marker")],
                    marker_guard,
                    marker_reason,
                ),
            ),
            part(
                RecorderRole::Problem,
                shown_text(
                    &format!("/recorder/{key}-error"),
                    "Problem",
                    status.error.clone().map(|text| text.trim().to_owned()),
                ),
            ),
            shown_choice(
                &format!("/recorder/{key}-card-state"),
                "SD card",
                status.sdstate.clone(),
                &[
                    ("No card", "NONE"),
                    ("Ready", "READY"),
                    ("Protected", "PROTECT"),
                    ("Erasing", "ERASE"),
                    ("Error", "ERROR"),
                ],
            ),
            shown_number(
                &format!("/recorder/{key}-sessions"),
                "Sessions",
                status.sessions.clone(),
            ),
            Self::setting_control(
                format!("/recorder/{key}-tracks"),
                "Tracks",
                status.tracks.clone(),
                &[("32", "32"), ("16", "16"), ("8", "8")],
                tracks_guard,
            ),
            Self::setting_control(
                format!("/recorder/{key}-playmode"),
                "Play mode",
                status.playmode.clone(),
                &[("Play", "PLAY"), ("A to B", "A->B"), ("Loop", "LOOP")],
                playmode_guard,
            ),
        ];
        items
            .into_iter()
            .map(|item| ConsoleControl {
                group: label.into(),
                ..item
            })
            .collect()
    }

    async fn read_sessions_for_slot(
        session: &Arc<OscSession>,
        slot: u16,
    ) -> Field<(Vec<String>, Vec<String>)> {
        let text = describe_node(session, &format!("{}/$stat", slot_base(slot)))
            .await
            .map_err(|error| format!("{error:#}"))?;
        let dates = describe_list(&text, "sessionlist", MAX_ITEMS, 256)
            .map_err(|error| format!("{error:#}"))?;
        let names = describe_list(&text, "snamelist", MAX_ITEMS, 256)
            .map_err(|error| format!("{error:#}"))?;
        Ok((dates, names))
    }

    async fn read_markers_for_slot(session: &Arc<OscSession>, slot: u16) -> Field<Vec<String>> {
        let text = describe_node(session, &format!("{}/$stat", slot_base(slot)))
            .await
            .map_err(|error| format!("{error:#}"))?;
        describe_list(&text, "markerlist", MAX_ITEMS, 256).map_err(|error| format!("{error:#}"))
    }

    async fn read_session_name(session: &Arc<OscSession>, slot: u16) -> Field<String> {
        let pos = read_int_field(
            session,
            &format!("{}/$stat/sessionpos", slot_base(slot)),
            0,
            MAX_ITEMS as i32,
        )
        .await?;
        let (_, names) = Self::read_sessions_for_slot(session, slot).await?;
        if names.is_empty() {
            return Ok(String::new());
        }
        let index = if pos > 0 {
            (pos as usize).saturating_sub(1)
        } else {
            0
        };
        Ok(names.get(index).cloned().unwrap_or_default())
    }

    async fn card_sessions_items(
        &self,
        session: &Arc<OscSession>,
        sets: &[SlotSet],
        generation: u64,
    ) -> Vec<ConsoleControl> {
        let mut items = Vec::new();
        for set in sets {
            let key = set.key;
            let label = set.label;
            let mut dates = Vec::new();
            let mut names = Vec::new();
            let mut reason = None;
            for &slot in &set.slots {
                match Self::read_sessions_for_slot(session, slot).await {
                    Ok((dates_now, names_now)) => {
                        if dates.is_empty() && names.is_empty() {
                            dates = dates_now;
                            names = names_now;
                        }
                    }
                    Err(error) => {
                        reason = Some(format!("Sessions unavailable: {error}"));
                        break;
                    }
                }
            }
            let state = read_enum_field(
                session,
                &format!("{}/$stat/state", slot_base(set.slots[0])),
                &STATES,
            )
            .await;
            let stop_reason = match state.as_ref() {
                Ok(value) if value == "STOP" => None,
                Ok(_) => Some("Stop the recorder first.".to_string()),
                Err(error) => Some(format!("Recorder state unavailable: {error}")),
            };
            let value = match Self::read_session_name(session, set.slots[0]).await {
                Ok(name) => (Some(json!(name)), None),
                Err(error) => (None, Some(format!("Not observed: {error}"))),
            };
            let name_revision = json!({
                "id": "session_name",
                "session": generation,
                "key": key,
                "value": value.0.clone().unwrap_or(Value::Null),
                "states": set.slots.iter().map(|_| state.as_ref().ok().cloned().unwrap_or_default()).collect::<Vec<_>>(),
            });
            items.push(ConsoleControl {
                path: format!("/recorder/sessions/{key}-name"),
                label: format!("{label} session name"),
                kind: Kind::Text,
                value: value.0,
                read_only: stop_reason.is_some(),
                unavailable_reason: stop_reason.or(value.1),
                revision: name_revision,
                ..Default::default()
            });
            let mut count = dates.len().max(names.len());
            let session_count = read_int_field(
                session,
                &format!("{}/$stat/sessions", slot_base(set.slots[0])),
                0,
                MAX_ITEMS as i32,
            )
            .await
            .ok()
            .map(|n| n as usize)
            .unwrap_or(0);
            count = count.max(session_count).min(MAX_ITEMS);
            let list_error = reason.clone().or_else(|| dates.is_empty().then(|| "No sessions were returned.".to_string()));
            for index in 1..=count {
                let name = names.get(index - 1).map(|s| s.trim()).unwrap_or("");
                let date = dates.get(index - 1).map(|s| s.trim()).unwrap_or("");
                let row_label = if !name.is_empty() {
                    name.to_string()
                } else if !date.is_empty() {
                    date.to_string()
                } else {
                    format!("Session {index}")
                };
                let action_reason = if reason.is_some() {
                    reason.clone()
                } else if index > dates.len().max(names.len()) {
                    list_error.clone()
                } else {
                    None
                };
                items.push(Self::card_action(
                    format!("/recorder/sessions/{key}/{index:03}"),
                    &row_label,
                    vec![ConsoleControlChoice {
                        label: "Open".into(),
                        value: json!(index),
                    }],
                    json!({
                        "id": "session_open",
                        "session": generation,
                        "key": key,
                        "index": index,
                        "date": date,
                        "name": name,
                    }),
                    action_reason,
                ));
            }
        }
        items
    }

    async fn card_markers_items(
        &self,
        session: &Arc<OscSession>,
        sets: &[SlotSet],
        generation: u64,
    ) -> Vec<ConsoleControl> {
        let mut items = Vec::new();
        for set in sets {
            let key = set.key;
            let label = set.label;
            let mut markers = Vec::new();
            let mut reason = None;
            for &slot in &set.slots {
                match Self::read_markers_for_slot(session, slot).await {
                    Ok(rows) => {
                        if markers.is_empty() {
                            markers = rows;
                        }
                    }
                    Err(error) => {
                        reason = Some(format!("Markers unavailable: {error}"));
                        break;
                    }
                }
            }
            let mut counts = Vec::new();
            for &slot in &set.slots {
                let count = read_int_field(
                    session,
                    &format!("{}/$stat/markers", slot_base(slot)),
                    0,
                    MAX_ITEMS as i32,
                )
                .await
                .unwrap_or(0);
                counts.push(count);
            }
            let total = markers
                .len()
                .max(counts.iter().copied().max().unwrap_or(0) as usize)
                .min(MAX_ITEMS);
            let marker_reason = reason
                .clone()
                .or_else(|| (total >= MAX_ITEMS).then(|| "Marker list is full.".to_string()));
            items.push(Self::card_action(
                format!("/recorder/{key}-marker"),
                &format!("{label} add marker"),
                vec![choice("Add marker", "marker")],
                json!({
                    "id": "marker",
                    "session": generation,
                    "key": key,
                    "markers": counts.clone(),
                }),
                marker_reason,
            ));
            for index in 1..=total {
                let time = markers.get(index - 1).map(|s| s.trim()).unwrap_or("");
                let row_label = if time.is_empty() {
                    format!("Marker {index}")
                } else {
                    time.to_string()
                };
                items.push(Self::card_action(
                    format!("/recorder/markers/{key}/{index:03}"),
                    &row_label,
                    vec![ConsoleControlChoice {
                        label: "Go".into(),
                        value: json!(index),
                    }],
                    json!({
                        "id": "marker_go",
                        "session": generation,
                        "key": key,
                        "index": index,
                        "markers": counts.clone(),
                        "time": time,
                    }),
                    reason.clone(),
                ));
            }
        }
        items
    }

    pub(crate) async fn card_recorder_node(
        &self,
        path: &str,
    ) -> anyhow::Result<ConsoleControlNode> {
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        self.ensure_card(&session).await?;
        let sets = self.card_sets(&session).await?;
        let (label, layout, items) = match path {
            "/recorder" => {
                let mut items = Vec::new();
                for set in &sets {
                    let status = read_set_status(&session, set).await;
                    items.extend(self.card_main_items(set, &status, generation));
                }
                let mut branches = vec![
                    ConsoleControl {
                        path: "/recorder/sessions".into(),
                        label: "Sessions".into(),
                        kind: Kind::Branch,
                        ..Default::default()
                    },
                    ConsoleControl {
                        path: "/recorder/markers".into(),
                        label: "Markers".into(),
                        kind: Kind::Branch,
                        ..Default::default()
                    },
                ];
                branches.extend(items);
                ("SD card recorder", ConsoleControlLayout::Recorder, branches)
            }
            "/recorder/sessions" => (
                "Sessions",
                ConsoleControlLayout::List,
                self.card_sessions_items(&session, &sets, generation)
                    .await,
            ),
            "/recorder/markers" => (
                "Markers",
                ConsoleControlLayout::List,
                self.card_markers_items(&session, &sets, generation)
                    .await,
            ),
            _ => anyhow::bail!("WING: unknown recorder page"),
        };
        self.ensure_current(&session)?;
        ensure!(
            self.generation.load(Ordering::Acquire) == generation,
            "WING session changed"
        );
        self.ensure_card(&session).await?;
        Ok(ConsoleControlNode {
            path: path.into(),
            label: label.into(),
            items,
            unavailable_reason: None,
            layout,
        })
    }
}

fn valid_key(key: &str) -> bool {
    matches!(key, "card1" | "card2" | "both")
}

fn parse_key_index(path: &str, prefix: &str) -> anyhow::Result<(String, i32)> {
    let rest = path
        .strip_prefix(prefix)
        .ok_or_else(|| anyhow::anyhow!("Unknown recorder control"))?;
    let (key, number) = rest
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("Unknown recorder index"))?;
    ensure!(valid_key(key), "Unknown recorder index");
    ensure!(
        number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit()),
        "Unknown recorder index"
    );
    let index = number
        .parse::<i32>()
        .map_err(|_| anyhow::anyhow!("Unknown recorder index"))?;
    ensure!(
        (1..=MAX_ITEMS as i32).contains(&index),
        "Recorder index is out of range"
    );
    Ok((key.into(), index))
}

enum ActionKind {
    Transport(String),
    Record,
    Marker,
    Tracks(String),
    PlayMode(String),
    SessionOpen { index: i32 },
    SessionName { value: String },
    MarkerGo { index: i32 },
}

struct Action {
    key: String,
    kind: ActionKind,
}

fn parse_action(request: &ConsoleControlWrite) -> anyhow::Result<Action> {
    let path = request.path.as_str();
    if let Some(rest) = path.strip_prefix("/recorder/sessions/") {
        if let Some(key) = rest.strip_suffix("-name") {
            ensure!(valid_key(key), "Unknown recorder control");
            let value = request
                .value
                .as_str()
                .context("Session name must be text")?;
            ensure!(
                value.len() <= 19 && !value.contains('\0'),
                "Session name is too long"
            );
            return Ok(Action {
                key: key.into(),
                kind: ActionKind::SessionName {
                    value: value.to_owned(),
                },
            });
        }
        let (key, index) = parse_key_index(path, "/recorder/sessions/")?;
        ensure!(
            request.value.as_i64() == Some(i64::from(index)),
            "Invalid session action"
        );
        return Ok(Action {
            key,
            kind: ActionKind::SessionOpen { index },
        });
    }
    if path.starts_with("/recorder/markers/") {
        let (key, index) = parse_key_index(path, "/recorder/markers/")?;
        ensure!(
            request.value.as_i64() == Some(i64::from(index)),
            "Invalid marker action"
        );
        return Ok(Action {
            key,
            kind: ActionKind::MarkerGo { index },
        });
    }
    let rest = path
        .strip_prefix("/recorder/")
        .ok_or_else(|| anyhow::anyhow!("Unknown recorder control"))?;
    let (key, leaf) = rest
        .split_once('-')
        .ok_or_else(|| anyhow::anyhow!("Unknown recorder control"))?;
    ensure!(valid_key(key), "Unknown recorder control");
    let kind = match leaf {
        "transport" => {
            let value = request
                .value
                .as_str()
                .context("Invalid recorder transport action")?;
            ensure!(
                matches!(value, "stop" | "pause" | "play"),
                "Invalid recorder transport action"
            );
            ActionKind::Transport(value.into())
        }
        "record" => {
            ensure!(
                request.value.as_str() == Some("record"),
                "Invalid recorder record action"
            );
            ActionKind::Record
        }
        "marker" => {
            ensure!(
                request.value.as_str() == Some("marker"),
                "Invalid recorder marker action"
            );
            ActionKind::Marker
        }
        "tracks" => {
            let value = request
                .value
                .as_str()
                .context("Invalid recorder track count")?;
            ensure!(TRACKS.contains(&value), "Invalid recorder track count");
            ActionKind::Tracks(value.into())
        }
        "playmode" => {
            let value = request
                .value
                .as_str()
                .context("Invalid recorder play mode")?;
            ensure!(PLAY_MODES.contains(&value), "Invalid recorder play mode");
            ActionKind::PlayMode(value.into())
        }
        _ => anyhow::bail!("Unknown recorder control"),
    };
    Ok(Action {
        key: key.into(),
        kind,
    })
}

fn revision_string(revision: &Value, key: &str) -> anyhow::Result<String> {
    revision
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))
}

fn revision_int(revision: &Value, key: &str) -> anyhow::Result<i32> {
    revision
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))
}

fn revision_strings(revision: &Value, key: &str) -> anyhow::Result<Vec<String>> {
    let rows = revision
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))?;
    ensure!(rows.len() <= 4, "Invalid {key} guard");
    rows.iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("Invalid {key} guard"))
        })
        .collect()
}

fn revision_ints(revision: &Value, key: &str) -> anyhow::Result<Vec<i32>> {
    let rows = revision
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Missing {key} guard"))?;
    ensure!(rows.len() <= 4, "Invalid {key} guard");
    rows.iter()
        .map(|value| {
            value
                .as_i64()
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| anyhow::anyhow!("Invalid {key} guard"))
        })
        .collect()
}

fn check_guard(
    revision: &Value,
    id: &str,
    generation: u64,
    key: &str,
) -> anyhow::Result<()> {
    ensure!(
        revision.get("id").and_then(Value::as_str) == Some(id)
            && revision.get("session").and_then(Value::as_u64) == Some(generation)
            && revision.get("key").and_then(Value::as_str) == Some(key),
        "Stale recorder revision; refresh first."
    );
    Ok(())
}

async fn read_states(
    session: &Arc<OscSession>,
    slots: &[u16],
) -> Field<Vec<String>> {
    let mut states = Vec::new();
    for &slot in slots {
        states.push(
            read_enum_field(
                session,
                &format!("{}/$stat/state", slot_base(slot)),
                &STATES,
            )
            .await?,
        );
    }
    Ok(states)
}

async fn read_marker_counts(
    session: &Arc<OscSession>,
    slots: &[u16],
) -> Field<Vec<i32>> {
    let mut counts = Vec::new();
    for &slot in slots {
        counts.push(
            read_int_field(
                session,
                &format!("{}/$stat/markers", slot_base(slot)),
                0,
                MAX_ITEMS as i32,
            )
            .await?,
        );
    }
    Ok(counts)
}

async fn read_config_values(
    session: &Arc<OscSession>,
    slots: &[u16],
    path: &str,
    allowed: &[&str],
) -> Field<Vec<String>> {
    let mut values = Vec::new();
    for &slot in slots {
        values.push(
            read_enum_field(
                session,
                &format!("{}/{path}", slot_base(slot)),
                allowed,
            )
            .await?,
        );
    }
    Ok(values)
}

async fn read_position_values(
    session: &Arc<OscSession>,
    slots: &[u16],
    leaf: &str,
) -> Field<Vec<i32>> {
    let mut values = Vec::new();
    for &slot in slots {
        values.push(
            read_int_field(
                session,
                &format!("{}/$stat/{leaf}", slot_base(slot)),
                0,
                MAX_ITEMS as i32,
            )
            .await?,
        );
    }
    Ok(values)
}

async fn read_name_lists(
    session: &Arc<OscSession>,
    slots: &[u16],
) -> Field<Vec<Vec<String>>> {
    let mut lists = Vec::new();
    for &slot in slots {
        let text = describe_node(session, &format!("{}/$stat", slot_base(slot)))
            .await
            .map_err(|error| format!("{error:#}"))?;
        lists.push(
            describe_list(&text, "snamelist", MAX_ITEMS, 256)
                .map_err(|error| format!("{error:#}"))?,
        );
    }
    Ok(lists)
}

enum Verify {
    State {
        target: String,
        slots: Vec<u16>,
    },
    Marker {
        before: Vec<i32>,
        slots: Vec<u16>,
    },
    Setting {
        path: String,
        allowed: Vec<&'static str>,
        expected: String,
        slots: Vec<u16>,
    },
    SessionOpen {
        index: i32,
        slots: Vec<u16>,
    },
    SessionName {
        name: String,
        slots: Vec<u16>,
    },
    MarkerGo {
        index: i32,
        slots: Vec<u16>,
    },
}

async fn prepare(
    driver: &WingDriver,
    session: &Arc<OscSession>,
    action: &Action,
    revision: &Value,
    generation: u64,
) -> anyhow::Result<(Vec<(String, OscType)>, Verify)> {
    let sets = driver.card_sets(session).await?;
    let set = sets
        .into_iter()
        .find(|set| set.key == action.key)
        .context("Card link changed; refresh first.")?;
    driver.ensure_card(session).await?;
    let key = set.key;
    match &action.kind {
        ActionKind::Transport(command) => {
            check_guard(revision, "transport", generation, key)?;
            let target = match command.as_str() {
                "stop" => "STOP",
                "pause" => "PPAUSE",
                "play" => "PLAY",
                _ => anyhow::bail!("Invalid recorder transport action"),
            };
            let expected = revision_strings(revision, "states")?;
            ensure!(
                expected.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let state = read_enum_field(
                    session,
                    &format!("{}/$stat/state", slot_base(slot)),
                    &STATES,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Recorder state unavailable: {error}"))?;
                ensure!(
                    state == expected[index],
                    "Recorder state changed; refresh first."
                );
                let allowed = match target {
                    "STOP" => state != "STOP",
                    "PPAUSE" => matches!(state.as_str(), "PLAY" | "REC"),
                    "PLAY" => {
                        if matches!(state.as_str(), "STOP" | "PPAUSE") {
                            read_int_field(
                                session,
                                &format!("{}/$stat/sessions", slot_base(slot)),
                                0,
                                MAX_ITEMS as i32,
                            )
                            .await
                            .map_err(|error| {
                                anyhow::anyhow!("Session count unavailable: {error}")
                            })? > 0
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                ensure!(
                    allowed,
                    match target {
                        "STOP" => "Recorder is already stopped.",
                        "PPAUSE" => "Recorder cannot pause now.",
                        "PLAY" => "No session is available to play.",
                        _ => "Recorder state changed; refresh first.",
                    }
                );
                writes.push((
                    format!("{}/$ctl/control", slot_base(slot)),
                    OscType::String(target.into()),
                ));
            }
            Ok((
                writes,
                Verify::State {
                    target: target.into(),
                    slots: set.slots,
                },
            ))
        }
        ActionKind::Record => {
            check_guard(revision, "record", generation, key)?;
            let expected = revision_strings(revision, "states")?;
            let expected_sd = revision_strings(revision, "sdstates")?;
            ensure!(
                expected.len() == set.slots.len() && expected_sd.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let state = read_enum_field(
                    session,
                    &format!("{}/$stat/state", slot_base(slot)),
                    &STATES,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Recorder state unavailable: {error}"))?;
                ensure!(
                    state == "STOP" && state == expected[index],
                    "Stop the recorder first."
                );
                let sdstate = read_enum_field(
                    session,
                    &format!("{}/$stat/sdstate", slot_base(slot)),
                    &SD_STATES,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Card state unavailable: {error}"))?;
                ensure!(
                    sdstate == "READY" && sdstate == expected_sd[index],
                    "Insert a ready SD card."
                );
                writes.push((
                    format!("{}/$ctl/control", slot_base(slot)),
                    OscType::String("REC".into()),
                ));
            }
            Ok((
                writes,
                Verify::State {
                    target: "REC".into(),
                    slots: set.slots,
                },
            ))
        }
        ActionKind::Marker => {
            check_guard(revision, "marker", generation, key)?;
            let expected = revision_ints(revision, "markers")?;
            ensure!(
                expected.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let count = read_int_field(
                    session,
                    &format!("{}/$stat/markers", slot_base(slot)),
                    0,
                    MAX_ITEMS as i32,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Marker count unavailable: {error}"))?;
                ensure!(
                    count == expected[index],
                    "Marker list changed; refresh first."
                );
                ensure!(count < MAX_ITEMS as i32, "Marker list is full.");
                writes.push((
                    format!("{}/$ctl/setmarker", slot_base(slot)),
                    OscType::Int(1),
                ));
            }
            Ok((
                writes,
                Verify::Marker {
                    before: expected,
                    slots: set.slots,
                },
            ))
        }
        ActionKind::Tracks(value) => {
            check_guard(revision, "tracks", generation, key)?;
            let expected = revision_strings(revision, "values")?;
            ensure!(
                expected.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let current = read_enum_field(
                    session,
                    &format!("{}/cfg/rectracks", slot_base(slot)),
                    &TRACKS,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Track count unavailable: {error}"))?;
                ensure!(
                    current == expected[index],
                    "Recorder settings changed; refresh first."
                );
                writes.push((
                    format!("{}/cfg/rectracks", slot_base(slot)),
                    OscType::String(value.clone()),
                ));
            }
            Ok((
                writes,
                Verify::Setting {
                    path: "cfg/rectracks".into(),
                    allowed: TRACKS.to_vec(),
                    expected: value.clone(),
                    slots: set.slots,
                },
            ))
        }
        ActionKind::PlayMode(value) => {
            check_guard(revision, "playmode", generation, key)?;
            let expected = revision_strings(revision, "values")?;
            ensure!(
                expected.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let current = read_enum_field(
                    session,
                    &format!("{}/cfg/playmode", slot_base(slot)),
                    &PLAY_MODES,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Play mode unavailable: {error}"))?;
                ensure!(
                    current == expected[index],
                    "Recorder settings changed; refresh first."
                );
                writes.push((
                    format!("{}/cfg/playmode", slot_base(slot)),
                    OscType::String(value.clone()),
                ));
            }
            Ok((
                writes,
                Verify::Setting {
                    path: "cfg/playmode".into(),
                    allowed: PLAY_MODES.to_vec(),
                    expected: value.clone(),
                    slots: set.slots,
                },
            ))
        }
        ActionKind::SessionOpen { index } => {
            check_guard(revision, "session_open", generation, key)?;
            let expected_index = revision_int(revision, "index")?;
            ensure!(
                expected_index == *index,
                "Session list changed; refresh first."
            );
            let expected_date = revision_string(revision, "date")?;
            let expected_name = revision_string(revision, "name")?;
            let mut writes = Vec::new();
            for &slot in &set.slots {
                let (dates, names) = WingDriver::read_sessions_for_slot(session, slot)
                    .await
                    .map_err(|error| anyhow::anyhow!("Session list unavailable: {error}"))?;
                let count = dates.len().max(names.len());
                ensure!(
                    *index >= 1 && (*index as usize) <= count,
                    "Session list changed; refresh first."
                );
                let date = dates
                    .get((*index - 1) as usize)
                    .map(|value| value.trim())
                    .unwrap_or("");
                let name = names
                    .get((*index - 1) as usize)
                    .map(|value| value.trim())
                    .unwrap_or("");
                ensure!(
                    date == expected_date && name == expected_name,
                    "Session list changed; refresh first."
                );
                writes.push((
                    format!("{}/$ctl/opensession", slot_base(slot)),
                    OscType::Int(*index),
                ));
            }
            Ok((
                writes,
                Verify::SessionOpen {
                    index: *index,
                    slots: set.slots,
                },
            ))
        }
        ActionKind::SessionName { value } => {
            check_guard(revision, "session_name", generation, key)?;
            let expected = revision_string(revision, "value")?;
            let expected_states = revision_strings(revision, "states")?;
            ensure!(
                expected_states.len() == set.slots.len(),
                "Stale recorder revision; refresh first."
            );
            let mut writes = Vec::new();
            for (index, &slot) in set.slots.iter().enumerate() {
                let state = read_enum_field(
                    session,
                    &format!("{}/$stat/state", slot_base(slot)),
                    &STATES,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Recorder state unavailable: {error}"))?;
                ensure!(
                    state == "STOP" && state == expected_states[index],
                    "Stop the recorder first."
                );
                let current = WingDriver::read_session_name(session, slot)
                    .await
                    .map_err(|error| anyhow::anyhow!("Session name unavailable: {error}"))?;
                ensure!(
                    current == expected,
                    "Session list changed; refresh first."
                );
                writes.push((
                    format!("{}/$ctl/namesession", slot_base(slot)),
                    OscType::String(value.clone()),
                ));
            }
            Ok((
                writes,
                Verify::SessionName {
                    name: value.clone(),
                    slots: set.slots,
                },
            ))
        }
        ActionKind::MarkerGo { index } => {
            check_guard(revision, "marker_go", generation, key)?;
            let expected_index = revision_int(revision, "index")?;
            let expected = revision_ints(revision, "markers")?;
            ensure!(
                expected_index == *index && expected.len() == set.slots.len(),
                "Marker list changed; refresh first."
            );
            let expected_time = revision_string(revision, "time")?;
            let mut writes = Vec::new();
            for (slot_index, &slot) in set.slots.iter().enumerate() {
                let markers = WingDriver::read_markers_for_slot(session, slot)
                    .await
                    .map_err(|error| anyhow::anyhow!("Markers unavailable: {error}"))?;
                let time = markers
                    .get((*index - 1) as usize)
                    .map(|value| value.trim())
                    .unwrap_or("");
                ensure!(
                    *index >= 1
                        && (*index as usize) <= markers.len()
                        && time == expected_time,
                    "Marker list changed; refresh first."
                );
                let count = read_int_field(
                    session,
                    &format!("{}/$stat/markers", slot_base(slot)),
                    0,
                    MAX_ITEMS as i32,
                )
                .await
                .map_err(|error| anyhow::anyhow!("Marker count unavailable: {error}"))?;
                ensure!(
                    count == expected[slot_index],
                    "Marker list changed; refresh first."
                );
                writes.push((
                    format!("{}/$ctl/gotomarker", slot_base(slot)),
                    OscType::Int(*index),
                ));
            }
            Ok((
                writes,
                Verify::MarkerGo {
                    index: *index,
                    slots: set.slots,
                },
            ))
        }
    }
}

async fn wait_for<T, F, Fut>(
    mut read: F,
    accept: impl Fn(&T) -> bool,
    reject: impl Fn(&T) -> String,
) -> Field<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Field<T>>,
{
    let started = Instant::now();
    loop {
        match read().await {
            Ok(value) if accept(&value) => return Ok(value),
            Ok(value) if started.elapsed() >= SETTLE => return Err(reject(&value)),
            Err(error) if started.elapsed() >= SETTLE => return Err(error),
            _ => {}
        }
        tokio::time::sleep(POLL).await;
    }
}

impl WingDriver {
    pub(crate) async fn card_recorder_write(
        &self,
        request: &ConsoleControlWrite,
        check: Check<'_>,
    ) -> anyhow::Result<ConsoleControlResult> {
        let action = match parse_action(request) {
            Ok(action) => action,
            Err(error) => return Ok(reject(error.to_string())),
        };
        self.ensure_writable()?;
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        let _guard = self.writes.write().await;
        ensure!(check(), "access or session changed");
        self.ensure_current(&session)?;
        let prepared = prepare(self, &session, &action, &request.revision, generation).await;
        let (writes, verification) = match prepared {
            Ok(value) => value,
            Err(error) => return Ok(reject(error.to_string())),
        };
        self.ensure_current(&session)?;
        if !check() {
            return Ok(reject("Console control authority expired."));
        }
        for (path, argument) in writes {
            if let Err(error) = session.send(&path, vec![argument]).await {
                return Ok(uncertain(format!(
                    "Recorder action was not confirmed: {error}"
                )));
            }
        }
        let result = match verification {
            Verify::State { target, slots } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        async move { read_states(&session, &slots).await }
                    },
                    |states| states.iter().all(|state| state == &target),
                    |states| {
                        format!(
                            "Recorder did not change to {target}; it reports {}.",
                            states.join(", ")
                        )
                    },
                )
                .await;
                match read {
                    Ok(_) => {
                        let message = match target.as_str() {
                            "REC" => "Recording started.",
                            "PLAY" => "Playback started.",
                            "PPAUSE" => "Recorder paused.",
                            "STOP" => "Recorder stopped.",
                            _ => "Recorder state was read back.",
                        };
                        receipt(Status::Verified, message)
                    }
                    Err(error) => uncertain(error),
                }
            }
            Verify::Marker { before, slots } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        async move { read_marker_counts(&session, &slots).await }
                    },
                    |counts| {
                        counts
                            .iter()
                            .zip(&before)
                            .all(|(now, was)| now > was)
                    },
                    |counts| {
                        format!(
                            "Marker count did not grow; it reads {}.",
                            counts
                                .iter()
                                .map(|value| value.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                )
                .await;
                match read {
                    Ok(_) => receipt(Status::Verified, "Marker was added."),
                    Err(error) => uncertain(error),
                }
            }
            Verify::Setting {
                path,
                allowed,
                expected,
                slots,
            } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        let path = path.clone();
                        let allowed = allowed.clone();
                        async move {
                            read_config_values(&session, &slots, &path, &allowed).await
                        }
                    },
                    |values| values.iter().all(|value| value == &expected),
                    |values| {
                        format!(
                            "Setting reads {} instead of {expected}.",
                            values.join(", ")
                        )
                    },
                )
                .await;
                match read {
                    Ok(_) => receipt(Status::Verified, "Setting was read back."),
                    Err(error) => uncertain(error),
                }
            }
            Verify::SessionOpen { index, slots } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        async move { read_position_values(&session, &slots, "sessionpos").await }
                    },
                    |values| values.iter().all(|value| *value == index),
                    |values| {
                        format!(
                            "Recorder reports session {}, not {index}.",
                            values
                                .iter()
                                .map(|value| value.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                )
                .await;
                match read {
                    Ok(_) => receipt(Status::Verified, format!("Session {index} opened.")),
                    Err(error) => uncertain(error),
                }
            }
            Verify::SessionName { name, slots } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        async move { read_name_lists(&session, &slots).await }
                    },
                    |lists| {
                        lists
                            .iter()
                            .all(|names| names.iter().any(|value| value.trim() == name.as_str()))
                    },
                    |_| "Session name does not show the new name.".to_string(),
                )
                .await;
                match read {
                    Ok(_) => receipt(Status::Verified, "Session name was read back."),
                    Err(error) => uncertain(error),
                }
            }
            Verify::MarkerGo { index, slots } => {
                let source = session.clone();
                let read = wait_for(
                    move || {
                        let session = source.clone();
                        let slots = slots.clone();
                        async move { read_position_values(&session, &slots, "markerpos").await }
                    },
                    |values| values.iter().all(|value| *value == index),
                    |values| {
                        format!(
                            "Recorder reports marker {}, not {index}.",
                            values
                                .iter()
                                .map(|value| value.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                )
                .await;
                match read {
                    Ok(_) => receipt(Status::Verified, format!("Marker {index} selected.")),
                    Err(error) => uncertain(error),
                }
            }
        };
        if self.ensure_current(&session).is_err() || !check() {
            return Ok(uncertain(
                "Session or authority changed after recorder action.",
            ));
        }
        Ok(result)
    }
}


impl WingDriver {
    pub(crate) async fn player_songs_node(
        &self,
        path: &str,
    ) -> anyhow::Result<ConsoleControlNode> {
        ensure!(path == "/play/songs", "WING: unknown player page");
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        let songs = read_songs(&session)
            .await
            .map_err(|error| anyhow::anyhow!("Song list unavailable: {error}"))?;
        let items = songs
            .iter()
            .enumerate()
            .map(|(position, name)| {
                let index = (position + 1) as i32;
                let label = if name.is_empty() {
                    format!("Song {index}")
                } else {
                    name.clone()
                };
                ConsoleControl {
                    path: format!("/play/songs/{index:03}"),
                    label,
                    kind: Kind::Action,
                    read_only: false,
                    choices: vec![ConsoleControlChoice {
                        label: "Play".into(),
                        value: json!(index),
                    }],
                    revision: json!({
                        "id": "play_song",
                        "session": generation,
                        "index": index,
                        "name": name,
                    }),
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        let reason = items
            .is_empty()
            .then(|| "No songs on the USB drive.".to_string());
        self.ensure_current(&session)?;
        ensure!(
            self.generation.load(Ordering::Acquire) == generation,
            "WING session changed"
        );
        Ok(ConsoleControlNode {
            path: path.into(),
            label: "Songs".into(),
            items,
            unavailable_reason: reason,
            layout: ConsoleControlLayout::List,
        })
    }

    pub(crate) async fn player_song_write(
        &self,
        request: &ConsoleControlWrite,
        check: Check<'_>,
    ) -> anyhow::Result<ConsoleControlResult> {
        let path = request.path.as_str();
        let number = match path.strip_prefix("/play/songs/") {
            Some(number)
                if number.len() == 3
                    && number.bytes().all(|b| b.is_ascii_digit()) =>
            {
                number
            }
            _ => return Ok(reject("Unknown player song")),
        };
        let index = match number.parse::<i32>() {
            Ok(index) if (1..=MAX_SONGS as i32).contains(&index) => index,
            _ => return Ok(reject("Unknown player song")),
        };
        if request.value.as_i64() != Some(i64::from(index)) {
            return Ok(reject("Invalid player song action"));
        }
        self.ensure_writable()?;
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        let _guard = self.writes.write().await;
        ensure!(check(), "access or session changed");
        self.ensure_current(&session)?;
        let revision = &request.revision;
        ensure!(
            revision.get("id").and_then(Value::as_str) == Some("play_song")
                && revision.get("session").and_then(Value::as_u64) == Some(generation)
                && revision.get("index").and_then(Value::as_i64) == Some(i64::from(index)),
            "Stale player revision; refresh first."
        );
        let expected = match revision.get("name").and_then(Value::as_str) {
            Some(value) => value.to_owned(),
            None => return Ok(reject("Missing player revision; refresh first.")),
        };
        let songs = match read_songs(&session).await {
            Ok(songs) => songs,
            Err(error) => return Ok(reject(format!("Song list unavailable: {error}"))),
        };
        let Some(name) = songs.get((index - 1) as usize) else {
            return Ok(reject("Song list changed; refresh first."));
        };
        if name != &expected {
            return Ok(reject("Song list changed; refresh first."));
        }
        self.ensure_current(&session)?;
        if !check() {
            return Ok(reject("Console control authority expired."));
        }
        if let Err(error) = session
            .send(
                "/play",
                vec![OscType::String(format!("$actionidx={index},$action=PLAY"))],
            )
            .await
        {
            return Ok(uncertain(format!(
                "Player action was not confirmed: {error}"
            )));
        }
        let source = session.clone();
        let read = wait_for(
            move || {
                let session = source.clone();
                async move {
                    let state =
                        read_enum_field(&session, "/play/$actstate", &PLAY_STATES).await?;
                    let current = read_play_index(&session).await?;
                    Ok((state, current))
                }
            },
            |(state, current)| state == "PLAY" && *current == index,
            |(state, current)| {
                format!("Player reports {state} on track {current}, not PLAY on {index}.")
            },
        )
        .await;
        let result = match read {
            Ok(_) => receipt(Status::Verified, format!("Song {index} started.")),
            Err(error) => uncertain(error),
        };
        if self.ensure_current(&session).is_err() || !check() {
            return Ok(uncertain(
                "Session or authority changed after player action.",
            ));
        }
        Ok(result)
    }
}
