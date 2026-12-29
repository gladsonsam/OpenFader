//! Recorder and player for the USB stick in the consoles with a host port.
//! The mixer reports no recording source and no free space. A stick that is
//! full or write-protected only shows when the recording does not start.
use super::*;
use openfader_core::console_controls::{
    ConsoleControl, ConsoleControlChoice, ConsoleControlKind as Kind, ConsoleControlNode,
    ConsoleControlResult, ConsoleControlStatus as Status, ConsoleControlWrite,
    ConsoleControlsCapability,
};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(350);
/// The mixer needs a moment to open a file or to spin up a recording.
const SETTLE: Duration = Duration::from_secs(3);
const LISTING_FRESH: Duration = Duration::from_secs(10);

const MOUNTED: &str = "/-stat/usbmounted";
const STATE: &str = "/-stat/tape/state";
const FILE: &str = "/-stat/tape/file";
const ELAPSED: &str = "/-stat/tape/etime";
const REMAINING: &str = "/-stat/tape/rtime";
const PLAY_NEXT: &str = "/-prefs/playnext";
const FOLDER: &str = "/-stat/usb/path";
const COUNT: &str = "/-stat/usb/count";
// A longer folder shows its first files.
const MAX_FILES: i32 = 200;
const MAX_PATH: usize = 256;

const STOPPED: i32 = 0;
const PLAY_PAUSED: i32 = 1;
const PLAYING: i32 = 2;
const RECORD_PAUSED: i32 = 3;
const RECORDING: i32 = 4;
const FORWARD: i32 = 5;
const REWIND: i32 = 6;
const STATES: [&str; 7] = [
    "Stopped",
    "Playback paused",
    "Playing",
    "Recording paused",
    "Recording",
    "Fast forward",
    "Rewind",
];
const NO_STICK: &str = "No USB stick in the mixer";

#[derive(Clone, PartialEq)]
struct Entry {
    name: String,
    folder: bool,
}

struct Listing {
    generation: u64,
    folder: String,
    count: i32,
    at: Instant,
    entries: Vec<Entry>,
}

#[derive(Default)]
pub(super) struct Recorder {
    write: tokio::sync::Mutex<()>,
    listing: std::sync::Mutex<Option<Listing>>,
}

struct Seen {
    mounted: bool,
    state: i32,
    file: String,
    elapsed: i32,
    remaining: i32,
    play_next: bool,
    folder: String,
    count: i32,
}

fn int(msg: &OscMessage, range: std::ops::RangeInclusive<i32>) -> anyhow::Result<i32> {
    match msg.args.as_slice() {
        [OscType::Int(value)] if range.contains(value) => Ok(*value),
        _ => anyhow::bail!("Unexpected reply at {}", msg.addr),
    }
}

fn text(msg: &OscMessage) -> anyhow::Result<String> {
    match msg.args.as_slice() {
        [OscType::String(value)] => Ok(value.clone()),
        _ => anyhow::bail!("Unexpected reply at {}", msg.addr),
    }
}

fn clock(seconds: i32) -> Value {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    json!(match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    })
}

fn choice(state: i32, label: &str) -> ConsoleControlChoice {
    ConsoleControlChoice {
        label: label.into(),
        value: json!(state),
    }
}

/// A row that only shows something.
fn shown(path: &str, label: &str, value: Value) -> ConsoleControl {
    ConsoleControl {
        path: path.into(),
        label: label.into(),
        kind: Kind::Text,
        value: Some(value),
        ..Default::default()
    }
}

impl Seen {
    fn transport(&self) -> Vec<ConsoleControlChoice> {
        let stop = || choice(STOPPED, "Stop");
        match self.state {
            STOPPED if self.file.is_empty() => vec![],
            STOPPED => vec![choice(PLAYING, "Play")],
            PLAY_PAUSED => vec![choice(PLAYING, "Play"), stop()],
            PLAYING => vec![
                choice(PLAY_PAUSED, "Pause"),
                stop(),
                choice(REWIND, "Rewind"),
                choice(FORWARD, "Fast forward"),
            ],
            RECORD_PAUSED => vec![choice(RECORDING, "Resume recording"), stop()],
            RECORDING => vec![choice(RECORD_PAUSED, "Pause recording"), stop()],
            _ => vec![choice(PLAYING, "Play"), stop()],
        }
    }

    fn items(&self, generation: u64) -> Vec<ConsoleControl> {
        let blocked = |busy: Option<&str>| match self.mounted {
            false => Some(NO_STICK.to_owned()),
            true => busy.map(str::to_owned),
        };
        let action =
            |path: &str, label: &str, choices: Vec<_>, reason: Option<String>| ConsoleControl {
                path: path.into(),
                label: label.into(),
                kind: Kind::Action,
                read_only: reason.is_some(),
                unavailable_reason: reason,
                choices,
                revision: json!([generation, self.state, self.file]),
                ..Default::default()
            };
        let transport = self.transport();
        let stopped = self.state == STOPPED;
        let idle = transport.is_empty().then_some("Choose a file first");
        let mut items = vec![
            ConsoleControl {
                path: "/state".into(),
                label: "Recorder".into(),
                kind: Kind::Enumeration,
                value: Some(json!(self.state)),
                choices: (0..).zip(STATES).map(|(i, s)| choice(i, s)).collect(),
                unavailable_reason: (!self.mounted).then(|| NO_STICK.into()),
                ..Default::default()
            },
            action("/transport", "Transport", transport, blocked(idle)),
            action(
                "/record",
                "Start recording",
                vec![choice(RECORDING, "Start recording")],
                blocked((!stopped).then_some("Stop the recorder first")),
            ),
            shown(
                "/file",
                "File",
                json!(match self.file.as_str() {
                    "" => "None",
                    file => file,
                }),
            ),
            shown("/elapsed", "Elapsed time", clock(self.elapsed)),
        ];
        // While recording the mixer counts lost blocks here instead.
        if matches!(self.state, RECORDING | RECORD_PAUSED) && self.remaining < 0 {
            if self.remaining > -1000 {
                items.push(shown("/dropouts", "Dropouts", json!(-self.remaining - 1)));
            }
        } else if self.remaining >= 0 {
            items.push(shown("/remaining", "Remaining time", clock(self.remaining)));
        }
        items.push(ConsoleControl {
            path: "/play_next".into(),
            label: "Play next file".into(),
            kind: Kind::Boolean,
            value: Some(json!(self.play_next)),
            read_only: false,
            revision: json!([generation, self.play_next]),
            ..Default::default()
        });
        items.push(ConsoleControl {
            path: "/files".into(),
            label: "Files".into(),
            unavailable_reason: blocked(None),
            ..Default::default()
        });
        items
    }

    fn files(&self, generation: u64, entries: &[Entry]) -> Vec<ConsoleControl> {
        let busy = (self.state != STOPPED).then(|| "Stop the recorder first".to_owned());
        let row = |path: String, label: String, name: Value, verb: &str| ConsoleControl {
            path,
            label,
            kind: Kind::Action,
            read_only: busy.is_some(),
            unavailable_reason: busy.clone(),
            choices: vec![ConsoleControlChoice {
                label: verb.into(),
                value: name.clone(),
            }],
            revision: json!([generation, self.folder, name]),
            ..Default::default()
        };
        let mut items = vec![shown(
            "/files/folder",
            "Folder",
            json!(match self.folder.as_str() {
                "" => "/",
                folder => folder,
            }),
        )];
        let listed_up = entries.iter().any(|e| e.folder && e.name == "..");
        if !listed_up && !self.folder.trim_matches('/').is_empty() {
            items.push(row(
                "/files/up".into(),
                "Up one folder".into(),
                json!(".."),
                "Open",
            ));
        }
        for (index, entry) in entries.iter().enumerate() {
            let (label, verb) = match (entry.folder, entry.name.as_str()) {
                (true, "..") => ("Up one folder".to_owned(), "Open"),
                (true, name) => (format!("{name}/"), "Open"),
                (false, name) => (name.to_owned(), "Select"),
            };
            items.push(row(
                format!("/files/{:03}", index + 1),
                label,
                json!(entry.name),
                verb,
            ));
        }
        items
    }

    fn inside(&self, name: &str) -> String {
        if name == ".." {
            let folder = self.folder.trim_end_matches('/');
            return match folder.rfind('/') {
                Some(0) => "/".into(),
                Some(at) => folder[..at].into(),
                None => String::new(),
            };
        }
        match self.folder.as_str() {
            "" => name.into(),
            folder => format!("{}/{name}", folder.trim_end_matches('/')),
        }
    }
}

impl XAirDriver {
    fn has_usb_recorder(&self) -> bool {
        self.model_facts()
            .is_some_and(|m| m.usb == models::UsbPort::Storage)
    }

    pub(super) fn usb_recorder_capability(&self) -> ConsoleControlsCapability {
        let available = self.has_usb_recorder();
        ConsoleControlsCapability {
            available,
            unavailable_reason: (!available)
                .then(|| "This mixer has no USB stick recorder.".into()),
            self_contained: true,
        }
    }

    async fn read_usb_recorder(&self, session: &OscSession) -> anyhow::Result<Seen> {
        let replies = session
            .query_all(
                &[
                    MOUNTED, STATE, FILE, ELAPSED, REMAINING, PLAY_NEXT, FOLDER, COUNT,
                ],
                TIMEOUT,
            )
            .await?;
        let msg = |i: usize| &replies[i].1;
        Ok(Seen {
            mounted: int(msg(0), 0..=1)? == 1,
            state: int(msg(1), 0..=REWIND)?,
            file: text(msg(2))?,
            elapsed: int(msg(3), 0..=i32::MAX)?,
            remaining: int(msg(4), i32::MIN..=i32::MAX)?,
            play_next: int(msg(5), 0..=1)? == 1,
            folder: text(msg(6))?,
            count: int(msg(7), 0..=i32::MAX)?.min(MAX_FILES),
        })
    }

    async fn read_usb_files(
        &self,
        session: &OscSession,
        generation: u64,
        seen: &Seen,
        reuse: bool,
    ) -> anyhow::Result<Vec<Entry>> {
        if let Some(listing) = self.usb_recorder.listing.lock().unwrap().as_ref() {
            if reuse
                && listing.generation == generation
                && listing.folder == seen.folder
                && listing.count == seen.count
                && listing.at.elapsed() < LISTING_FRESH
            {
                return Ok(listing.entries.clone());
            }
        }
        let paths: Vec<_> = (1..=seen.count)
            .flat_map(|n| ["name", "type"].map(|leaf| format!("/-stat/usb/{n:03}/{leaf}")))
            .collect();
        let replies = session.query_all(&paths, TIMEOUT).await?;
        let entries: Vec<_> = replies
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[(_, name), (_, kind)]| {
                Ok(Entry {
                    name: text(name)?,
                    folder: int(kind, 0..=1)? == 1,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        // Another client can open a folder halfway through the list.
        let end = session.query_all(&[FOLDER, COUNT], TIMEOUT).await?;
        anyhow::ensure!(
            text(&end[0].1)? == seen.folder
                && int(&end[1].1, 0..=i32::MAX)?.min(MAX_FILES) == seen.count,
            "The folder changed while it was read"
        );
        *self.usb_recorder.listing.lock().unwrap() = Some(Listing {
            generation,
            folder: seen.folder.clone(),
            count: seen.count,
            at: Instant::now(),
            entries: entries.clone(),
        });
        Ok(entries)
    }

    async fn usb_recorder_items(
        &self,
        session: &OscSession,
        generation: u64,
        path: &str,
        reuse: bool,
    ) -> anyhow::Result<(Seen, Vec<ConsoleControl>)> {
        let seen = self.read_usb_recorder(session).await?;
        let items = if path != "/files" {
            seen.items(generation)
        } else {
            anyhow::ensure!(seen.mounted, NO_STICK);
            let entries = self
                .read_usb_files(session, generation, &seen, reuse)
                .await?;
            seen.files(generation, &entries)
        };
        anyhow::ensure!(
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation,
            "Connection changed"
        );
        Ok((seen, items))
    }

    pub(super) async fn usb_recorder_node(&self, path: &str) -> anyhow::Result<ConsoleControlNode> {
        anyhow::ensure!(
            self.has_usb_recorder(),
            "This mixer has no USB stick recorder."
        );
        let label = match path {
            "/" => "USB recorder",
            "/files" => "Files",
            _ => anyhow::bail!("Unknown recorder page"),
        };
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.live_session().await?;
        let (_, items) = self
            .usb_recorder_items(&session, generation, path, true)
            .await?;
        Ok(ConsoleControlNode {
            path: path.into(),
            label: label.into(),
            items,
            unavailable_reason: None,
            layout: if path == "/files" {
                openfader_core::console_controls::ConsoleControlLayout::List
            } else {
                openfader_core::console_controls::ConsoleControlLayout::Recorder
            },
        })
    }

    pub(super) async fn write_usb_recorder(
        &self,
        request: &ConsoleControlWrite,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<ConsoleControlResult> {
        anyhow::ensure!(
            self.has_usb_recorder(),
            "This mixer has no USB stick recorder."
        );
        let _lane = self.usb_recorder.write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.live_session().await?;
        let page = match request.path.starts_with("/files/") {
            true => "/files",
            false => "/",
        };
        let (seen, items) = self
            .usb_recorder_items(&session, generation, page, false)
            .await?;
        let control = items
            .into_iter()
            .find(|item| item.path == request.path)
            .filter(|item| item.revision == request.revision && !item.revision.is_null())
            .ok_or_else(|| anyhow::anyhow!("The recorder changed. Try again."))?;
        if let Some(reason) = control.unavailable_reason {
            anyhow::bail!(reason);
        }
        anyhow::ensure!(
            control.kind != Kind::Action
                || control.choices.iter().any(|c| c.value == request.value),
            "This action is not available now"
        );
        let invalid = || anyhow::anyhow!("Invalid recorder value");
        let (address, wanted) = match (control.path.as_str(), &request.value) {
            ("/play_next", value) => {
                let on = value.as_bool().ok_or_else(invalid)?;
                (PLAY_NEXT, OscType::Int(on.into()))
            }
            ("/transport" | "/record", value) => {
                let state = value.as_i64().ok_or_else(invalid)?;
                (STATE, OscType::Int(state as i32))
            }
            (_, value) => {
                let name = value.as_str().ok_or_else(invalid)?;
                let opens = control.choices.iter().any(|c| c.label == "Open");
                let path = match opens {
                    true => seen.inside(name),
                    false => name.to_owned(),
                };
                anyhow::ensure!(path.len() <= MAX_PATH, "The folder path is too long");
                (if opens { FOLDER } else { FILE }, OscType::String(path))
            }
        };
        session
            .send_checked(address, vec![wanted.clone()], &|| {
                anyhow::ensure!(
                    check()
                        && self.connected.load(Ordering::Acquire)
                        && self.connection_generation.load(Ordering::Acquire) == generation,
                    "Recorder access or connection changed"
                );
                Ok(())
            })
            .await?;
        *self.usb_recorder.listing.lock().unwrap() = None;
        let receipt = |status, message: String| ConsoleControlResult {
            status,
            control: None,
            message: Some(message),
        };
        let sent = Instant::now();
        let mut last = None;
        while sent.elapsed() < SETTLE {
            if let Ok(reply) = session.query_timeout(address, TIMEOUT).await {
                if reply.args.as_slice() == std::slice::from_ref(&wanted) {
                    let done = match (address, &wanted) {
                        (STATE, OscType::Int(state)) => STATES[*state as usize].to_owned(),
                        (FILE, OscType::String(name)) => format!("{name} selected"),
                        (FOLDER, _) => "Folder opened".into(),
                        _ => "Setting changed".into(),
                    };
                    return Ok(receipt(Status::Verified, done));
                }
                last = Some(reply);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let Some(_) = last else {
            return Ok(receipt(
                Status::Uncertain,
                "The mixer did not answer. Check the recorder.".into(),
            ));
        };
        let mounted = session.query_timeout(MOUNTED, TIMEOUT).await;
        let message = match mounted.and_then(|msg| int(&msg, 0..=1)) {
            Ok(0) => "The USB stick was removed",
            _ if wanted == OscType::Int(RECORDING) && address == STATE => {
                "Recording did not start. The stick may be full or write-protected."
            }
            _ => "The mixer did not accept this. Check the recorder.",
        };
        Ok(receipt(Status::Rejected, message.into()))
    }
}
