//! Monitor, talkback, oscillator, USB recorder and automix groups of an X32, and
//! how its DCAs mute
//! (remote protocol v4.09-02, `/config/solo`, `/config/talk`, `/config/osc`,
//! `/config/tape`, `/config/amixenable`, `/-prefs/dcamute`, `/-stat/talk`, `/-stat/osc`, `/-stat/tape`).
use super::{
    codecs::{agrees, encode, mapping},
    specs::{control, ConsoleControl, ConsoleControlKind, NumberScale, CONTROLS},
    words,
};
use crate::{X32Driver, QUERY_TIMEOUT};
use openfader_core::{
    destinations::{DestinationChoice, DestinationControl, DestinationRange, DestinationSwitch},
    shared_controls::{log_law, Desk, MonitorPage, Part, Setting, AUTOMIX, SIGNAL},
    ParamValue,
};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::{sync::Arc, time::Instant};

const MONITOR: (&str, &str) = ("monitor", "Monitor");
const TALK: (&str, &str) = ("talkback", "Talkback");
const TALK_A: (&str, &str) = ("talkback_a", "Talkback A");
const TALK_B: (&str, &str) = ("talkback_b", "Talkback B");
const OSCILLATOR: (&str, &str) = ("oscillator", "Oscillator");

const PLAYER: (&str, &str) = ("player", "USB recorder");
const GROUPS: (&str, &str) = (AUTOMIX, "Automix");
const MUTES: (&str, &str) = ("mutes", "Mutes");

/// What the recorder does now. Writing it starts and stops the recorder.
const TRANSPORT: &str = "/-stat/tape/state";
const TRANSPORT_KEYS: [(f32, &str); 5] = [
    (TRANSPORT_PLAY, "Play"),
    (1., "Pause"),
    (0., "Stop"),
    (4., "Record"),
    (3., "Rec pause"),
];
const TRANSPORT_PLAY: f32 = 2.;

const OSCILLATOR_ON: &str = "/-stat/osc/on";

/// What is heard until it goes off is turned on only where it also goes off
/// with the device that turned it on.
pub(super) const TURN_ON: &str = "Turn it on in Tools, Monitor.";

pub(super) fn is_signal(row: &ConsoleControl) -> bool {
    matches!(row.id, "talk.a.on" | "talk.b.on" | "osc.on")
}

/// Whether the oscillator runs while this is about to move it.
pub(super) async fn moves_running_oscillator(
    session: &OscSession,
    row: &ConsoleControl,
) -> anyhow::Result<bool> {
    if row.id != "osc.destination" {
        return Ok(false);
    }
    let reply = session.query_timeout(OSCILLATOR_ON, QUERY_TIMEOUT).await?;
    Ok(crate::mapping::strict_int(&reply)? != 0)
}

/// Where talkback goes: one address holds a bit for each of the 16 buses, for
/// Main LR and for the mono bus.
const TALK_MAPS: [(&str, (&str, &str)); 2] = [
    ("/config/talk/A/destmap", TALK_A),
    ("/config/talk/B/destmap", TALK_B),
];
const TALK_MAP_BITS: i32 = 18;

/// The level law of the console: position and dB (protocol, appendix).
const LEVEL: &[(f32, f32)] = &[
    (0., -90.),
    (0.0625, -60.),
    (0.25, -30.),
    (0.5, -10.),
    (1., 10.),
];

/// Console control, target, name of the setting, label.
#[rustfmt::skip]
const SETTINGS: &[(&str, (&str, &str), &str, &str)] = &[
    ("monitor.level", MONITOR, "level", "Level"),
    ("monitor.dim", MONITOR, "dim", "Dim"),
    ("monitor.dim_attenuation", MONITOR, "dim_gain", "Dim gain"),
    ("monitor.mono", MONITOR, "mono", "Mono"),
    ("monitor.mute", MONITOR, "mute", "Mute"),
    ("monitor.source", MONITOR, "source", "Source"),
    ("monitor.exclusive", MONITOR, "exclusive", "Exclusive solo"),
    ("monitor.channel_mode", MONITOR, "channel_mode", "Channel solo"),
    ("monitor.bus_mode", MONITOR, "bus_mode", "Bus solo"),
    ("monitor.dca_mode", MONITOR, "dca_mode", "DCA solo"),
    ("monitor.follow_selection", MONITOR, "follow_selection", "Solo follows select"),
    ("monitor.follow_solo", MONITOR, "follow_solo", "Select follows solo"),
    ("monitor.dim_pfl", MONITOR, "dim_pfl", "Dim on PFL"),
    ("monitor.source_trim", MONITOR, "trim", "Source trim"),
    ("monitor.delay", MONITOR, "delay_on", "Delay"),
    ("monitor.delay_time", MONITOR, "delay_time", "Delay time"),
    ("talk.enable", TALK, "power", "Talkback"),
    ("talk.source", TALK, "source", "Source"),
    ("talk.a.on", TALK_A, "enable", "Talk"),
    ("talk.a.level", TALK_A, "level", "Level"),
    ("talk.a.dim", TALK_A, "dim_monitor", "Dim monitor"),
    ("talk.a.latch", TALK_A, "latch", "Latch on mixer"),
    ("talk.b.on", TALK_B, "enable", "Talk"),
    ("talk.b.level", TALK_B, "level", "Level"),
    ("talk.b.dim", TALK_B, "dim_monitor", "Dim monitor"),
    ("talk.b.latch", TALK_B, "latch", "Latch on mixer"),
    ("osc.on", OSCILLATOR, "enable", "Oscillator"),
    ("osc.level", OSCILLATOR, "level", "Level"),
    ("osc.type", OSCILLATOR, "waveform", "Waveform"),
    ("osc.frequency_select", OSCILLATOR, "frequency_select", "Frequency"),
    ("osc.f1", OSCILLATOR, "frequency_1", "Frequency 1"),
    ("osc.f2", OSCILLATOR, "frequency_2", "Frequency 2"),
    ("osc.destination", OSCILLATOR, "destination", "Destination"),
    ("tape.autoplay", PLAYER, "folder", "Play folder"),
    ("automix.x", GROUPS, "enable_x", "Enable X"),
    ("automix.y", GROUPS, "enable_y", "Enable Y"),
    ("settings.dca_mute", MUTES, "dca_mute", "DCAs as mute groups"),
];

fn choices<'a>(labels: impl IntoIterator<Item = &'a str>) -> Vec<DestinationChoice> {
    let numbered = labels.into_iter().enumerate();
    numbered
        .map(|(value, label)| DestinationChoice {
            value: value as f32,
            label: label.into(),
        })
        .collect()
}

fn setting(row: &ConsoleControl, target: (&str, &str), id: &str, label: &str) -> Option<Setting> {
    let mut setting = Setting::new(target.0, target.1, id, label, row.path);
    let control = &mut setting.control;
    match row.kind {
        ConsoleControlKind::Toggle => {
            control.choices = choices(["Off", "On"]);
            control.switch = Some(if id == "mute" {
                DestinationSwitch::Mute
            } else {
                DestinationSwitch::On
            });
        }
        ConsoleControlKind::Choice(names) => {
            control.choices = choices(names.iter().map(|name| words::choice(row.id, name)));
        }
        ConsoleControlKind::Number {
            min,
            max,
            unit,
            scale,
        } => {
            let (step, decimals) = match scale {
                NumberScale::Linear { step } => (Some(step), u8::from(step.fract() != 0.)),
                NumberScale::Logarithmic { .. } => (None, 0),
                NumberScale::Level => (None, 1),
            };
            control.range = Some(DestinationRange {
                min,
                max,
                unit: unit.into(),
                decimals,
                step,
            });
        }
        _ => return None,
    }
    control.gesture = match row.id {
        "talk.a.on" | "talk.b.on" => Some("talkback"),
        "osc.on" => Some(SIGNAL),
        _ => None,
    };
    if target == MUTES {
        control.description = "Muting a DCA then mutes its channels like a mute group. This can change what is muted now.".into();
    }
    // Nobody expects the sound to jump to another output.
    if row.id == "osc.destination" {
        setting.off_first = Some(OSCILLATOR_ON.into());
    }
    Some(setting)
}

fn transport() -> Setting {
    let mut setting = Setting::new(PLAYER.0, PLAYER.1, "transport", "Transport", TRANSPORT);
    setting.refused = Some("The recorder did not follow. Check the USB drive.");
    setting.control.description = "Plays from the USB drive in the mixer or records to it.".into();
    let keys = TRANSPORT_KEYS.map(|(value, label)| DestinationChoice {
        value,
        label: label.into(),
    });
    setting.control.choices = keys.into();
    setting
}

/// Winding is a way of playing.
fn shown(path: &str, value: f32) -> f32 {
    if path == TRANSPORT && value > 4. {
        return TRANSPORT_PLAY;
    }
    value
}

fn talk_destinations() -> impl Iterator<Item = Setting> {
    TALK_MAPS.iter().flat_map(|(path, target)| {
        (0..TALK_MAP_BITS as u8).map(move |bit| {
            let (key, id, label) = match bit {
                0..16 => {
                    let bus = bit + 1;
                    let id = format!("to_bus_{bus}");
                    (format!("bus/{bus:02}"), id, format!("Bus {bus}"))
                }
                16 => ("main".into(), "to_main".into(), "Main LR".into()),
                _ => ("mainm".into(), "to_mono".into(), "Main M/C".into()),
            };
            let mut setting = Setting::new(target.0, target.1, &id, &label, path);
            setting.bit = Some(bit);
            setting.control.members = vec![key];
            setting.control.choices = choices(["Off", "On"]);
            setting.control.switch = Some(DestinationSwitch::On);
            setting
        })
    })
}

fn is_talk_map(path: &str) -> bool {
    TALK_MAPS.iter().any(|(map, _)| *map == path)
}

fn talk_map(msg: &OscMessage) -> anyhow::Result<f32> {
    let bits = crate::mapping::strict_int(msg)?;
    anyhow::ensure!(
        (0..1 << TALK_MAP_BITS).contains(&bits),
        "x32: unknown talkback destination"
    );
    Ok(bits as f32)
}

/// Which settings belong to a monitor, a talkback, an oscillator or a player.
pub fn monitor_page() -> MonitorPage {
    let talk = |target: (&str, &str)| Part {
        latch: true,
        ..Part::new(target.0, &[("level", LEVEL)])
    };
    let frequency = log_law(20., 20000.);
    MonitorPage {
        monitor: vec![Part::new(MONITOR.0, &[("level", LEVEL)])],
        talkback: vec![talk(TALK_A), talk(TALK_B), Part::new(TALK.0, &[])],
        oscillator: vec![Part::new(
            OSCILLATOR.0,
            &[
                ("level", LEVEL),
                ("frequency_1", frequency.as_slice()),
                ("frequency_2", frequency.as_slice()),
            ],
        )],
        player: vec![Part::new(PLAYER.0, &[])],
    }
}

fn row_at(path: &str) -> anyhow::Result<&'static ConsoleControl> {
    CONTROLS
        .iter()
        .find(|row| row.path == path)
        .ok_or_else(|| anyhow::anyhow!("x32: unknown setting"))
}

fn number(value: ParamValue) -> anyhow::Result<f32> {
    match value {
        ParamValue::Float(value) => Ok(value),
        ParamValue::Bool(on) => Ok(f32::from(u8::from(on))),
        ParamValue::Text(_) => anyhow::bail!("x32: setting is no number"),
    }
}

fn typed(row: &ConsoleControl, value: f32) -> ParamValue {
    match row.kind {
        ConsoleControlKind::Toggle => ParamValue::Bool(value != 0.),
        _ => ParamValue::Float(value),
    }
}

const SETTINGS_ROOTS: [&str; 9] = [
    "/config/solo/",
    "/config/talk/",
    "/config/osc/",
    "/-stat/talk/",
    "/-stat/osc/",
    "/config/tape/",
    "/-stat/tape/",
    "/config/amixenable/",
    "/-prefs/dcamute",
];

/// The value of a reported setting that is shown here.
pub(crate) fn reported(msg: &OscMessage) -> Option<f32> {
    if !SETTINGS_ROOTS.iter().any(|root| msg.addr.starts_with(root)) {
        return None;
    }
    if is_talk_map(&msg.addr) {
        return talk_map(msg).ok();
    }
    let value = number(mapping(row_at(&msg.addr).ok()?).decode(msg).ok()?).ok()?;
    Some(shown(&msg.addr, value))
}

pub(crate) struct SharedDesk(pub(crate) Arc<OscSession>);

impl Desk for SharedDesk {
    async fn settings(&self) -> Vec<Setting> {
        SETTINGS
            .iter()
            .filter_map(|(row, target, id, label)| setting(control(row).ok()?, *target, id, label))
            .chain(talk_destinations())
            .chain([transport()])
            .collect()
    }

    async fn read(&self, path: &str) -> anyhow::Result<f32> {
        let reply = self.0.query_timeout(path, QUERY_TIMEOUT).await?;
        if is_talk_map(path) {
            return talk_map(&reply);
        }
        let row = row_at(path)?;
        Ok(shown(path, number(mapping(row).decode(&reply)?)?))
    }

    async fn write(
        &self,
        path: &str,
        value: f32,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let arg = if is_talk_map(path) {
            OscType::Int(value as i32)
        } else {
            let row = row_at(path)?;
            encode(row, &typed(row, value))?.0
        };
        self.0.send_checked(path, vec![arg], admit).await
    }

    fn agrees(&self, path: &str, wanted: f32, read: f32) -> bool {
        if is_talk_map(path) {
            return wanted == read;
        }
        row_at(path)
            .and_then(|row| {
                let (_, stored) = encode(row, &typed(row, wanted))?;
                agrees(row, &stored, &typed(row, read))
            })
            .unwrap_or(false)
    }
}

impl X32Driver {
    pub(crate) fn note_shared(&self) -> impl Fn(Instant, &OscMessage) + Send + 'static {
        let shared = self.shared.clone();
        move |at, msg| {
            if let Some(value) = reported(msg) {
                shared.note(&msg.addr, value, at);
            }
        }
    }

    /// Turn off talkback and the oscillator if they were turned on from here.
    pub(crate) async fn stop_signals(&self) {
        if let Ok(session) = self.session() {
            self.shared.stop_started(&SharedDesk(session)).await;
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
        let session = self.session()?;
        let _guard = self.writes.read().await;
        self.ensure_current(&session)?;
        let desk = SharedDesk(session);
        self.shared
            .write(&desk, (target, id), value, expected, snapshot)
            .await
    }
}
