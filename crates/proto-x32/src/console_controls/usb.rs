//! Files on the USB stick: the open folder, and `/-action/recselect` to open a
//! folder or play a WAV file (OSC reference 4.09-02). The mixer does not push
//! these values, so they are read only while the page is open.
use super::{
    presentation::receipt,
    recorder::{action, attempt, read_int, read_text, reject, text_field, uncertain, POLL, SETTLE},
};
use crate::{X32Driver, QUERY_TIMEOUT};
use anyhow::ensure;
use futures::future::join_all;
use openfader_core::{
    console_controls::{
        ConsoleControl, ConsoleControlChoice, ConsoleControlLayout, ConsoleControlNode,
        ConsoleControlResult, ConsoleControlStatus as Status, ConsoleControlWrite, RecorderRole,
    },
    native_library::Check,
};
use openfader_transport::OscSession;
use rosc::OscType;
use serde_json::{json, Value};
use std::{
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

const MOUNTED: &str = "/-stat/usbmounted";
const STATE: &str = "/-stat/tape/state";
const FILE: &str = "/-stat/tape/file";
const PATH: &str = "/-usb/path";
const COUNT: &str = "/-usb/dir/maxpos";
const SELECT: &str = "/-action/recselect";

const PLAYING: i32 = 2;
const RECORDING: std::ops::RangeInclusive<i32> = 3..=4;
const MAX_STATE: i32 = 6;
const MAX_FILES: i32 = 200;

fn name_path(index: i32) -> String { format!("/-usb/dir/{index:03}/name") }

/// A folder is written in brackets, and `[..]` is the one above.
fn folder_label(name: &str) -> Option<String> {
    let inner = name.strip_prefix('[')?.strip_suffix(']')?;
    Some(if inner == ".." { "Up one folder".into() } else { format!("{inner}/") })
}

fn is_wav(name: &str) -> bool { name.to_ascii_lowercase().ends_with(".wav") }

/// The open folder and how many entries it has.
async fn folder(session: &Arc<OscSession>) -> anyhow::Result<(String, i32)> {
    ensure!(read_int(session, MOUNTED, 0..=1).await? == 1, "No USB stick in the mixer.");
    tokio::try_join!(read_text(session, PATH), read_int(session, COUNT, 0..=i32::MAX))
}

/// Everything that must still be the same when the entry is chosen.
fn revision(generation: u64, epoch: u64, folder: &(String, i32), index: i32, name: &str) -> Value {
    json!({"session": generation, "browser": epoch, "path": folder.0, "count": folder.1, "index": index, "name": name})
}

pub(super) async fn node(driver: &X32Driver, session: &Arc<OscSession>, generation: u64) -> anyhow::Result<ConsoleControlNode> {
    let epoch = driver.console_epoch.load(Ordering::Acquire);
    let open = folder(session).await?;
    let paths: Vec<String> = (1..=open.1.min(MAX_FILES)).map(name_path).collect();
    let names = join_all(paths.iter().map(|path| session.query_timeout(path, QUERY_TIMEOUT))).await;
    ensure!(folder(session).await? == open, "The folder changed while it was read; refresh.");
    driver.ensure_current(session)?;
    let items = (1..).zip(names).filter_map(|(index, name)| {
        let name = text_field(name).ok()?;
        let (label, verb, role) = match folder_label(&name) {
            Some(label) => (label, "Open", Some(RecorderRole::Folder)),
            None if is_wav(&name) => (name.clone(), "Play", None),
            None => return None,
        };
        let choice = ConsoleControlChoice { label: verb.into(), value: json!(index) };
        let item = action(&format!("/usb/{index:03}"), &label, vec![choice], revision(generation, epoch, &open, index, &name), None);
        Some(ConsoleControl { role, ..item })
    }).collect();
    Ok(ConsoleControlNode { path: "/usb".into(), label: "USB files".into(), items, unavailable_reason: None, layout: ConsoleControlLayout::List })
}

/// The entry as it is now, or why it cannot be chosen.
async fn entry(session: &Arc<OscSession>, request: &ConsoleControlWrite, generation: u64, epoch: u64) -> anyhow::Result<((String, i32), i32, String)> {
    let index = request.value.as_i64().and_then(|index| i32::try_from(index).ok()).unwrap_or(0);
    ensure!((1..=MAX_FILES).contains(&index) && request.path == format!("/usb/{index:03}"), "Unknown USB file.");
    ensure!(!RECORDING.contains(&read_int(session, STATE, 0..=MAX_STATE).await?), "Stop recording first.");
    let (open, name) = (folder(session).await?, read_text(session, &name_path(index)).await?);
    ensure!(request.revision == revision(generation, epoch, &open, index, &name), "The folder changed; refresh first.");
    ensure!(folder_label(&name).is_some() || is_wav(&name), "Only folders and WAV files can be opened.");
    Ok((open, index, name))
}

async fn plays(session: &Arc<OscSession>, name: &str) -> bool {
    let now = tokio::try_join!(read_int(session, STATE, 0..=MAX_STATE), read_text(session, FILE));
    now.is_ok_and(|(state, file)| state == PLAYING && file.rsplit('/').next() == Some(name))
}

pub(super) async fn write(driver: &X32Driver, request: &ConsoleControlWrite, check: Check<'_>) -> anyhow::Result<ConsoleControlResult> {
    let session = driver.session()?;
    let generation = driver.route_generation_for(&session)?;
    let _lane = driver.writes.write().await;
    let epoch = driver.console_epoch.load(Ordering::Acquire);
    let (before, index, name) = match entry(&session, request, generation, epoch).await {
        Ok(entry) => entry,
        Err(error) => return Ok(reject(error.to_string())),
    };
    if let Some(failed) = attempt(driver, &session, generation, epoch, check, SELECT, OscType::Int(index)).await? {
        return Ok(failed);
    }
    let sent = Instant::now();
    let is_folder = folder_label(&name).is_some();
    loop {
        let done = if is_folder {
            folder(&session).await.is_ok_and(|now| now != before)
        } else {
            plays(&session, &name).await
        };
        if done || sent.elapsed() >= SETTLE {
            driver.ensure_current(&session)?;
            return Ok(match (done, is_folder) {
                (true, true) => receipt(Status::Verified, None, Some("Folder opened.".into())),
                (true, false) => receipt(Status::Verified, None, Some("The mixer plays the file; audio output was not verified.".into())),
                (false, _) => uncertain(format!("The mixer did not confirm {name}.")),
            });
        }
        tokio::time::sleep(POLL).await;
    }
}
