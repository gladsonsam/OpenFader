//! The recorders of a Soundcraft Ui: the USB player with its 2-track
//! recording, and the multitrack recorder of a Ui24R.
use crate::link::Live;
use crate::params::Codec;
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail};
use openfader_core::console_controls::{
    ConsoleControl, ConsoleControlChoice, ConsoleControlKind, ConsoleControlLayout,
    ConsoleControlNode, ConsoleControlResult, ConsoleControlStatus, ConsoleControlWrite,
    RecorderRole,
};
use openfader_core::native_library::Check;
use openfader_core::ParamValue;
use serde_json::json;
use openfader_transport::session_slot::LiveLink;
use std::time::Duration;

const CONFIRM_STEPS: u8 = 30;
const CONFIRM_STEP: Duration = Duration::from_millis(100);
const PLAYING: f64 = 2.0;

/// One recorder: its state keys and its commands.
struct Deck {
    path: &'static str,
    label: &'static str,
    state: &'static str,
    paused: f64,
    recording: &'static str,
    busy: &'static str,
    present: &'static str,
    length: &'static str,
    position: &'static str,
    recorded: Option<&'static str>,
    title: &'static str,
    title_label: &'static str,
    play: &'static str,
    pause: &'static str,
    stop: &'static str,
    /// Starts a recording and ends it.
    record: &'static str,
}

const PLAYER: Deck = Deck {
    path: "/recorder/player",
    label: "USB player",
    state: "var.currentState",
    paused: 3.0,
    recording: "var.isRecording",
    busy: "var.recBusy",
    present: "var.present",
    length: "var.currentLength",
    position: "var.currentTrackPos",
    recorded: None,
    title: "var.currentTrack",
    title_label: "Track",
    play: "MEDIA_PLAY",
    pause: "MEDIA_PAUSE",
    stop: "MEDIA_STOP",
    record: "RECTOGGLE",
};

const MULTITRACK: Deck = Deck {
    path: "/recorder/multitrack",
    label: "Multitrack recorder",
    state: "var.mtk.currentState",
    paused: 1.0,
    recording: "var.mtk.rec.currentState",
    busy: "var.mtk.rec.busy",
    present: "var.mtk.present",
    length: "var.mtk.currentLength",
    position: "var.mtk.currentTrackPos",
    recorded: Some("var.mtk.rec.time"),
    title: "var.mtk.session",
    title_label: "Session",
    play: "MTK_PLAY",
    pause: "MTK_PAUSE",
    stop: "MTK_STOP",
    record: "MTK_REC_TOGGLE",
};

/// Every input plays its recorded track instead of its socket.
const SOUNDCHECK: (&str, &str) = ("/recorder/multitrack/soundcheck", "var.mtk.soundcheck");

fn number(live: &Live, key: &str) -> Option<f64> {
    match live.get(key) {
        Some(Value::Number(value)) => Some(value),
        _ => None,
    }
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Deck {
    /// What it does now, named as the choice that starts it.
    fn running(&self, live: &Live) -> Option<&'static str> {
        let state = number(live, self.state)?;
        Some(if number(live, self.recording)? != 0.0 {
            "record"
        } else if state == PLAYING {
            "play"
        } else if state == self.paused {
            "pause"
        } else {
            "stop"
        })
    }

    fn at(&self, live: &Live, running: Option<&str>) -> Option<String> {
        if running == Some("record") {
            return number(live, self.recorded?).map(clock);
        }
        Some(clock(number(live, self.length)?.max(0.0) * number(live, self.position)?))
    }

    fn items(&self, live: &Live) -> Vec<ConsoleControl> {
        let running = self.running(live);
        let title = live.text(self.title).unwrap_or_default();
        let stick = number(live, self.present) == Some(1.0);
        let ready = stick && number(live, self.busy) == Some(0.0);
        let transport: &[(&str, &str)] = match running {
            Some("record") => &[("Stop", "stop")],
            Some("play") => &[("Stop", "stop"), ("Pause", "pause")],
            Some("pause") => &[("Stop", "stop"), ("Play", "play")],
            Some(_) if ready && !title.is_empty() => &[("Play", "play")],
            _ => &[],
        };
        let record: &[(&str, &str)] = match running {
            Some("stop") if ready => &[("Record", "record")],
            _ => &[],
        };
        let shown = |name: &str, label: &str, role, text: Option<String>| ConsoleControl {
            path: format!("{}/{name}", self.path),
            label: label.into(),
            kind: ConsoleControlKind::Text,
            unavailable_reason: text.is_none().then(|| "Not reported by the mixer.".into()),
            value: text.map(Into::into),
            role,
            group: self.label.into(),
            ..Default::default()
        };
        let action = |name: &str, role, value, choices: &[(&str, &str)]| ConsoleControl {
            path: format!("{}/{name}", self.path),
            label: role_label(role).into(),
            kind: ConsoleControlKind::Action,
            value: Some(value),
            read_only: choices.is_empty(),
            unavailable_reason: choices.is_empty().then(|| {
                if stick { "Not possible now." } else { "No USB drive in the mixer." }.into()
            }),
            choices: choices
                .iter()
                .map(|(label, value)| ConsoleControlChoice { label: (*label).into(), value: json!(value) })
                .collect(),
            revision: json!([live.meters.generation, running, title]),
            role: Some(role),
            group: self.label.into(),
            ..Default::default()
        };
        let state = running.map(|running| match running {
            "record" => "Recording",
            "play" => "Playing",
            "pause" => "Paused",
            _ => "Stopped",
        });
        vec![
            shown("state", "State", Some(RecorderRole::State), state.map(Into::into)),
            shown("position", "Position", Some(RecorderRole::Position), self.at(live, running)),
            action("transport", RecorderRole::Transport, json!(running), transport),
            action("record", RecorderRole::Record, json!(running == Some("record")), record),
            shown("title", self.title_label, None, Some(title)),
        ]
    }

    fn command(&self, running: Option<&str>, choice: &str) -> &'static str {
        match choice {
            "record" => self.record,
            "stop" if running == Some("record") => self.record,
            "stop" => self.stop,
            "pause" => self.pause,
            _ => self.play,
        }
    }
}

fn role_label(role: RecorderRole) -> &'static str {
    match role {
        RecorderRole::Record => "Record",
        _ => "Transport",
    }
}

fn decks(live: &Live) -> impl Iterator<Item = &'static Deck> {
    [&PLAYER, &MULTITRACK].into_iter().take(1 + usize::from(live.facts.multitrack))
}

fn soundcheck(live: &Live) -> Option<ConsoleControl> {
    let on = Codec::Switch.decode(&live.get(SOUNDCHECK.1)?).ok()?;
    let on = on == ParamValue::Bool(true);
    live.facts.multitrack.then(|| ConsoleControl {
        path: SOUNDCHECK.0.into(),
        label: "Soundcheck".into(),
        kind: ConsoleControlKind::Boolean,
        value: Some(json!(on)),
        read_only: false,
        revision: json!([live.meters.generation, on]),
        group: MULTITRACK.label.into(),
        ..Default::default()
    })
}

fn receipt(status: ConsoleControlStatus, message: Option<&str>) -> ConsoleControlResult {
    ConsoleControlResult { status, control: None, message: message.map(Into::into) }
}

impl SoundcraftUiDriver {
    fn with_live<T>(&self, read: impl FnOnce(&Live) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let guard = self.session.read();
        let live = guard.as_ref().filter(|live| !live.ended());
        read(live.ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?)
    }

    pub(crate) fn console_node(&self, path: &str) -> anyhow::Result<ConsoleControlNode> {
        let (label, layout, items) = match path {
            "" | "/" => {
                let recorder = ConsoleControl {
                    path: "/recorder".into(),
                    label: "Recorder".into(),
                    ..Default::default()
                };
                ("Console controls", ConsoleControlLayout::Default, vec![recorder])
            }
            "/recorder" => {
                let items = self.with_live(|live| {
                    Ok(decks(live).flat_map(|deck| deck.items(live)).chain(soundcheck(live)).collect())
                })?;
                ("Recorder", ConsoleControlLayout::Recorder, items)
            }
            _ => bail!("soundcraft-ui: unknown console control page"),
        };
        Ok(ConsoleControlNode { path: path.into(), label: label.into(), items, unavailable_reason: None, layout })
    }

    pub(crate) async fn console_write(
        &self,
        request: &ConsoleControlWrite,
        check: Check<'_>,
    ) -> anyhow::Result<ConsoleControlResult> {
        let node = self.console_node("/recorder")?;
        let current = node.items.iter().find(|item| {
            item.path == request.path && item.revision == request.revision && !item.read_only
        });
        let Some(current) = current.filter(|_| check()) else {
            return Ok(receipt(ConsoleControlStatus::Rejected, Some("The recorder changed; refresh first.")));
        };
        if let (SOUNDCHECK, Some(on)) = ((current.path.as_str(), SOUNDCHECK.1), request.value.as_bool()) {
            let value = Codec::Switch.encode(&ParamValue::Bool(on))?;
            self.with_live(|live| live.write_value(SOUNDCHECK.1, &value))?;
            return Ok(receipt(ConsoleControlStatus::Verified, None));
        }
        let deck = [&PLAYER, &MULTITRACK].into_iter().find(|deck| request.path.starts_with(deck.path));
        let choice = current.choices.iter().find(|choice| choice.value == request.value);
        let (Some(deck), Some(wanted)) = (deck, choice.and_then(|choice| choice.value.as_str())) else {
            return Ok(receipt(ConsoleControlStatus::Rejected, Some("Not possible now.")));
        };
        self.with_live(|live| {
            if live.writes_held() {
                bail!("soundcraft-ui: writes are held until the mixer is confirmed");
            }
            live.send_command(deck.command(deck.running(live), wanted))
        })?;
        for _ in 0..CONFIRM_STEPS {
            tokio::time::sleep(CONFIRM_STEP).await;
            if self.with_live(|live| Ok(deck.running(live) == Some(wanted)))? {
                return Ok(receipt(ConsoleControlStatus::Verified, None));
            }
        }
        Ok(receipt(ConsoleControlStatus::Uncertain, Some("The mixer did not confirm the change.")))
    }
}
