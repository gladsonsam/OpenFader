//! Monitor, talkback, oscillator, USB player and automix groups of a WING, and
//! the switches for all DCAs and all inputs. The mixer describes each of these
//! settings itself, so only what it has is offered, with its own range.
use crate::{
    console_metadata::{child, encode, readback_agrees, value_of},
    native::{self, Definition, Kind},
    words, WingDriver, QUERY_TIMEOUT,
};
use anyhow::Context;
use openfader_core::{
    destinations::{DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch},
    shared_controls::{log_law, Desk, MonitorPage, Part, Setting, AUTOMIX},
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc, Mutex},
    time::Instant,
};

/// A setting, by any of its native names. Firmware versions differ.
type Named = (&'static [&'static str], &'static str, &'static str);
/// Node, target, name of the target, settings.
type Group = (&'static str, &'static str, &'static str, &'static [Named]);

const LEVEL: Named = (&["lvl", "$lvl"], "level", "Level");
const OUTPUT: &[Named] = &[
    LEVEL,
    (&["src"], "source", "Source"),
    (&["dim"], "dim_gain", "Dim gain"),
    (&["pfldim"], "dim_pfl", "Dim on PFL"),
    (&["lim"], "limiter", "Limiter"),
];
const TALK: &[Named] = &[
    (&["$on"], "enable", "Talk"),
    (&["busdim"], "dim_buses", "Dim buses"),
    (&["mondim"], "dim_monitor", "Dim monitor"),
];
const OSCILLATOR: &[Named] = &[
    (&["lvl"], "level", "Level"),
    (&["mode"], "waveform", "Waveform"),
    (&["f"], "frequency", "Frequency"),
];
const SOURCE: &[Named] = &[(&["mute"], "mute", "Mute")];
const GROUPS: &[Group] = &[
    (
        "/cfg/solo",
        "monitor",
        "Monitor",
        &[
            (&["$dim"], "dim", "Dim"),
            (&["$mono"], "mono", "Mono"),
            (&["mute"], "mute", "Mute"),
            (&["chtap"], "channel_mode", "Channel solo"),
            (&["bustap"], "bus_mode", "Bus solo"),
            (&["maintap"], "main_mode", "Main solo"),
            (&["mtxtap"], "matrix_mode", "Matrix solo"),
        ],
    ),
    (
        "/$ctl/cfg",
        "monitor",
        "Monitor",
        &[(&["soloexcl"], "exclusive", "Exclusive solo")],
    ),
    ("/cfg/mon/1", "monitor_1", "Monitor 1", OUTPUT),
    ("/cfg/mon/2", "monitor_2", "Monitor 2", OUTPUT),
    ("/cfg/talk", "talkback", "Talkback", &[LEVEL]),
    ("/cfg/talk/A", "talkback_a", "Talkback A", TALK),
    ("/cfg/talk/B", "talkback_b", "Talkback B", TALK),
    ("/io/in/OSC/1", "oscillator_1", "Oscillator 1", SOURCE),
    (
        "/io/in/OSC/1/osc",
        "oscillator_1",
        "Oscillator 1",
        OSCILLATOR,
    ),
    ("/io/in/OSC/2", "oscillator_2", "Oscillator 2", SOURCE),
    (
        "/io/in/OSC/2/osc",
        "oscillator_2",
        "Oscillator 2",
        OSCILLATOR,
    ),
    (
        PLAYER_NODE,
        PLAYER.0,
        PLAYER.1,
        &[(&["repeat"], "repeat", "Repeat")],
    ),
    (
        "/cfg/amix",
        AUTOMIX,
        "Automix",
        &[
            (&["x"], "enable_x", "Group X"),
            (&["y"], "enable_y", "Group Y"),
        ],
    ),
    (
        "/cfg",
        "mutes",
        "Mutes",
        &[(&["dcamgrp"], "dca_mute", "DCAs as mute groups")],
    ),
    (
        "/io",
        INPUTS,
        "Inputs",
        &[(&["altsw"], "alternate", "Alternate inputs")],
    ),
];

/// Switches the input of many channels at once.
const INPUTS: &str = "inputs";

/// What the app asks before it changes a setting of this target.
const QUESTIONS: [(&str, &str); 2] = [
    (
        "mutes",
        "Muting a DCA then mutes its channels like a mute group. This can change what is muted now.",
    ),
    (
        INPUTS,
        "Switches the input of every channel that has Auto alternate source on. This is heard at once.",
    ),
];

const ROOTS: [&str; 5] = [
    "/cfg/",
    "/$ctl/cfg/",
    "/io/in/OSC/",
    "/io/altsw",
    "/play/",
];

const PLAYER_NODE: &str = "/play";
const PLAYER: (&str, &str) = ("player", "USB player");
/// What the player does now. It follows what is written to its action.
const TRANSPORT: &str = "/play/$actstate";
const TRANSPORT_ACTION: &str = "/play/$action";
const TRANSPORT_KEYS: [(&str, &str); 3] = [("PLAY", "Play"), ("PAUSE", "Pause"), ("STOP", "Stop")];

/// Where talkback goes: a switch for each strip, by the family of its key.
const DESTINATIONS: [(&str, &str, &str, usize); 3] = [
    ("B", "bus", "Bus", 16),
    ("M", "main", "Main", 4),
    ("MX", "mtx", "Matrix", 8),
];

fn choice(value: usize, label: &str) -> DestinationChoice {
    DestinationChoice {
        value: value as f32,
        label: label.into(),
    }
}

/// Fill in the range that the mixer gives. False for what is no number,
/// switch or list.
fn describe(control: &mut DestinationControl, def: &Definition) -> bool {
    let unit = match def.unit {
        1 => "dB",
        3 => "ms",
        4 => "Hz",
        _ => "",
    };
    let range = |min: f32, max: f32, unit: &str, step| DestinationRange {
        min: min.min(max),
        max: min.max(max),
        unit: unit.into(),
        decimals: u8::from(step != Some(1.) && unit != "Hz"),
        step,
    };
    control.read_only = def.read_only;
    match &def.kind {
        Kind::Integer { min: 0, max: 1 } => {
            control.choices = vec![choice(0, "Off"), choice(1, "On")];
            control.switch = Some(if control.id == "mute" {
                DestinationSwitch::Mute
            } else {
                DestinationSwitch::On
            });
        }
        Kind::Linear { min, max, steps } => {
            let step = (*steps > 1).then(|| (max - min).abs() / (steps - 1) as f32);
            control.range = Some(range(*min, *max, unit, step));
        }
        Kind::Log { min, max, .. } => control.range = Some(range(*min, *max, unit, None)),
        Kind::Fader => control.range = Some(range(-144., 10., "dB", None)),
        Kind::Enum(options) => {
            let named = |(i, (value, label)): (usize, &(String, String))| {
                choice(i, &words::choice(value, label))
            };
            control.choices = options.iter().enumerate().map(named).collect();
            return control.choices.iter().all(|c| !c.label.is_empty());
        }
        _ => return false,
    }
    true
}

fn number(def: &Definition, value: &Value) -> anyhow::Result<f32> {
    match (&def.kind, value) {
        (Kind::Enum(options), Value::String(text)) => options
            .iter()
            .position(|(value, _)| value == text)
            .map(|index| index as f32)
            .context("WING: unknown choice"),
        (_, Value::Bool(on)) => Ok(f32::from(u8::from(*on))),
        (_, value) => Ok(value.as_f64().context("WING: setting is no number")? as f32),
    }
}

/// The value of a setting. A player that stopped with an error is stopped.
fn shown(path: &str, def: &Definition, value: &Value) -> anyhow::Result<f32> {
    if path == TRANSPORT && value == "ERROR" {
        return number(def, &json!("STOP"));
    }
    number(def, value)
}

fn native_value(def: &Definition, value: f32) -> anyhow::Result<Value> {
    Ok(match &def.kind {
        Kind::Enum(options) => {
            let option = options.get(value as usize);
            json!(option.context("WING: unknown choice")?.0)
        }
        Kind::Integer { .. } => json!(value as i64),
        _ => json!(value),
    })
}

/// A connection and what it said about the settings.
pub(crate) struct SharedDesk {
    session: Arc<OscSession>,
    defs: Definitions,
}
pub(crate) type Definitions = Arc<Mutex<HashMap<String, Definition>>>;

impl SharedDesk {
    pub(crate) fn new(session: Arc<OscSession>, defs: Definitions) -> Self {
        Self { session, defs }
    }

    fn def(&self, path: &str) -> anyhow::Result<Definition> {
        let defs = self.defs.lock().unwrap();
        defs.get(path).cloned().context("WING: unknown setting")
    }

    async fn node(&self, path: &str) -> anyhow::Result<Vec<Definition>> {
        native::read_definitions(&self.session, path).await
    }

    /// Keep the description of a setting that can be offered.
    fn offer(&self, mut setting: Setting, def: &Definition) -> Option<Setting> {
        if !describe(&mut setting.control, def) {
            return None;
        }
        let mut defs = self.defs.lock().unwrap();
        defs.insert(setting.path.clone(), def.clone());
        Some(setting)
    }

    /// The keys of the player, if this mixer takes and reports all of them.
    fn transport(&self, found: &[Definition]) -> Option<Setting> {
        let state = native::child(found, "$actstate")?;
        let action = native::child(found, "$action")?;
        if action.read_only {
            return None;
        }
        let mut setting = Setting::new(PLAYER.0, PLAYER.1, "transport", "Transport", TRANSPORT);
        setting.refused = Some("The player did not follow. Check the USB drive.");
        setting.control.description = "Plays from the USB drive in the mixer.".into();
        for (native, label) in TRANSPORT_KEYS {
            number(action, &json!(native)).ok()?;
            setting.control.choices.push(DestinationChoice {
                value: number(state, &json!(native)).ok()?,
                label: label.into(),
            });
        }
        let mut defs = self.defs.lock().unwrap();
        defs.insert(TRANSPORT.into(), state.clone());
        defs.insert(TRANSPORT_ACTION.into(), action.clone());
        Some(setting)
    }

    async fn press_transport(
        &self,
        value: f32,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let name = native_value(&self.def(TRANSPORT)?, value)?;
        let arg = encode(&self.def(TRANSPORT_ACTION)?, &name)?;
        self.session
            .send_checked(TRANSPORT_ACTION, vec![arg], admit)
            .await
    }
}

impl Desk for SharedDesk {
    async fn settings(&self) -> Vec<Setting> {
        let mut found = Vec::new();
        for (node, target, name, settings) in GROUPS {
            // A mixer without this node does not answer.
            let Ok(defs) = self.node(node).await else {
                continue;
            };
            for (natives, id, label) in settings.iter() {
                let known = natives
                    .iter()
                    .find_map(|n| Some((*n, native::child(&defs, n)?)));
                let Some((native, def)) = known else {
                    continue;
                };
                let mut setting = Setting::new(target, name, id, label, &child(node, native));
                if *id == "enable" {
                    setting.control.gesture = Some("talkback");
                }
                if let Some((_, question)) = QUESTIONS.iter().find(|(of, _)| of == target) {
                    setting.control.description = (*question).into();
                }
                found.extend(self.offer(setting, def));
            }
            if *node == PLAYER_NODE {
                found.extend(self.transport(&defs));
            }
            if *settings != TALK {
                continue;
            }
            for (native, family, label, count) in DESTINATIONS {
                for n in 1..=count {
                    let native = format!("{native}{n}");
                    let Some(def) = native::child(&defs, &native) else {
                        continue;
                    };
                    let id = format!("to_{family}_{n}");
                    let label = format!("{label} {n}");
                    let path = child(node, &native);
                    let mut setting = Setting::new(target, name, &id, &label, &path);
                    setting.control.members = vec![format!("{family}/{n:02}")];
                    setting.rare = true;
                    found.extend(self.offer(setting, def));
                }
            }
        }
        found
    }

    async fn read(&self, path: &str) -> anyhow::Result<f32> {
        let def = self.def(path)?;
        let reply = self.session.query_timeout(path, QUERY_TIMEOUT).await?;
        shown(path, &def, &value_of(&def, &reply)?)
    }

    async fn write(
        &self,
        path: &str,
        value: f32,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        if path == TRANSPORT {
            return self.press_transport(value, admit).await;
        }
        let def = self.def(path)?;
        let arg: OscType = encode(&def, &native_value(&def, value)?)?;
        self.session.send_checked(path, vec![arg], admit).await
    }

    fn agrees(&self, path: &str, wanted: f32, read: f32) -> bool {
        let Ok(def) = self.def(path) else {
            return false;
        };
        let values = native_value(&def, wanted).and_then(|w| Ok((w, native_value(&def, read)?)));
        values
            .and_then(|(wanted, read)| readback_agrees(&def, &wanted, &read))
            .is_ok_and(|(agrees, _)| agrees)
    }
}

/// Which settings belong to a monitor, a talkback, an oscillator or a player.
pub fn monitor_page() -> MonitorPage {
    let talk = |target| Part {
        latch: true,
        ..Part::new(target, &[])
    };
    let frequency = log_law(20., 20000.);
    let oscillator = |target| Part::new(target, &[("frequency", frequency.as_slice())]);
    MonitorPage {
        monitor: ["monitor", "monitor_1", "monitor_2"]
            .map(|target| Part::new(target, &[]))
            .into(),
        talkback: vec![
            talk("talkback_a"),
            talk("talkback_b"),
            Part::new("talkback", &[]),
        ],
        oscillator: ["oscillator_1", "oscillator_2"].map(oscillator).into(),
        player: vec![Part::new(PLAYER.0, &[])],
    }
}

impl WingDriver {
    /// Whether a shared setting changes what channels show.
    pub fn shared_changes_channels(target: &str) -> bool {
        target == INPUTS
    }

    /// Follow what the mixer reports by itself.
    pub(crate) fn note_shared(&self) -> impl Fn(Instant, &OscMessage) + Send + 'static {
        let (shared, defs) = (self.shared.clone(), self.shared_defs.clone());
        move |at, msg| {
            if !ROOTS.iter().any(|root| msg.addr.starts_with(root)) || !shared.knows(&msg.addr) {
                return;
            }
            let def = defs.lock().unwrap().get(&msg.addr).cloned();
            let value = def.and_then(|def| shown(&msg.addr, &def, &value_of(&def, msg).ok()?).ok());
            if let Some(value) = value {
                shared.note(&msg.addr, value, at);
            }
        }
    }

    /// Turn off talkback if it was turned on from here.
    pub(crate) async fn stop_signals(&self) {
        if let Ok(session) = self.session() {
            let desk = SharedDesk::new(session, self.shared_defs.clone());
            self.shared.stop_started(&desk).await;
        }
    }

    pub(crate) async fn write_shared(
        &self,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
    ) -> anyhow::Result<DestinationControl> {
        self.ensure_writable()?;
        let session = self.session()?;
        let _guard = self.writes.read().await;
        self.ensure_current(&session)?;
        self.shared_reads.forget_recent();
        let desk = SharedDesk::new(session, self.shared_defs.clone());
        let written = self
            .shared
            .write(&desk, (target, id), value, expected, snapshot)
            .await;
        // Neither what was read during the change nor what the browser of all
        // settings read before can be trusted.
        self.shared_reads.forget_recent();
        self.native_revision.fetch_add(1, Ordering::AcqRel);
        written
    }
}
