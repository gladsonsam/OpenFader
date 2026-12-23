//! Settings that the whole mixer shares: monitor, talkback, oscillator, USB
//! player and the switches of the automix groups.
//!
//! A provider names its settings and reads and writes them. This part keeps
//! what was read, guards a change, and turns a signal off that was turned on
//! from here when the connection ends. It stays off on the next connection too.
use crate::destinations::{DestinationControl, DestinationValue};
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The surface of these settings, which needs the guard of its whole block.
pub const SURFACE: &str = "global";
/// Target and surface of the switches that turn automix groups on.
pub const AUTOMIX: &str = "automix";
pub const AUTOMIX_SURFACE: &str = "automix_settings";
/// A switch that is heard until it goes off. It goes off with the client that
/// turned it on.
pub const SIGNAL: &str = "signal";

/// The mixer first loads what the first screen shows.
const START_AFTER: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_secs(5);
/// Rounds without an answer after which the mixer does not have a setting.
const MISSING_ROUNDS: usize = 3;
/// Settings that hardly ever change are read once in so many rounds.
const RARE_ROUNDS: usize = 6;
/// A value counts as confirmed for this many times its own round.
const CONFIRMED: u32 = 3;
/// A lost packet must not leave a switch as it was.
const ROUNDS: usize = 3;
/// Further looks at a setting that takes a moment, before it is sent again.
const SLOW_LOOKS: usize = 5;
const SLOW_PAUSE: Duration = Duration::from_millis(100);
/// A mixer that is gone must not hold up the end of the connection.
const STOP_WITHIN: Duration = Duration::from_millis(1500);

type Admit<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);

/// How the travel of a fader or a knob maps to its values: points of position
/// and value, with straight lines between them.
pub type Law = Vec<(f32, f32)>;

/// One monitor, talkback, oscillator or player of the mixer. Its settings are
/// the controls with this target and surface. Without any, the mixer lacks it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub target: String,
    pub surface: String,
    /// Talkback can stay on after the key is let go.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub latch: bool,
    /// By the name of the setting. One without a law is even over its range,
    /// or lists its positions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub laws: BTreeMap<String, Law>,
}

impl Part {
    pub fn new(target: &str, laws: &[(&str, &[(f32, f32)])]) -> Self {
        let named = |(id, law): &(&str, &[(f32, f32)])| (id.to_string(), law.to_vec());
        Self {
            target: target.into(),
            surface: SURFACE.into(),
            latch: false,
            laws: laws.iter().map(named).collect(),
        }
    }
}

/// What a page for monitor, talkback, oscillator and player shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MonitorPage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitor: Vec<Part>,
    /// A part without an `enable` setting holds what all of them share.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub talkback: Vec<Part>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oscillator: Vec<Part>,
    /// Plays from a USB drive in the mixer, and may record to it. Its
    /// `transport` setting is what it does now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub player: Vec<Part>,
}

impl MonitorPage {
    pub fn is_empty(&self) -> bool {
        self.monitor.is_empty()
            && self.talkback.is_empty()
            && self.oscillator.is_empty()
            && self.player.is_empty()
    }

    pub fn parts(self) -> impl Iterator<Item = Part> {
        self.monitor
            .into_iter()
            .chain(self.talkback)
            .chain(self.oscillator)
            .chain(self.player)
    }
}

/// A logarithmic range, close enough to draw a knob.
pub fn log_law(min: f32, max: f32) -> Law {
    const LINES: usize = 20;
    (0..=LINES)
        .map(|i| {
            let position = i as f32 / LINES as f32;
            (position, min * (max / min).powf(position))
        })
        .collect()
}

/// One setting: its address and its description without a value.
#[derive(Clone, Debug)]
pub struct Setting {
    pub path: String,
    /// The address holds many switches, and this is one of them.
    pub bit: Option<u8>,
    /// A switch that goes off before this setting changes.
    pub off_first: Option<String>,
    pub rare: bool,
    /// The mixer needs a moment for this one, and may not be able to do it.
    /// This is said then.
    pub refused: Option<&'static str>,
    pub control: DestinationControl,
}

impl Setting {
    pub fn new(target: &str, target_label: &str, id: &str, label: &str, path: &str) -> Self {
        Self {
            path: path.into(),
            bit: None,
            off_first: None,
            rare: false,
            refused: None,
            control: DestinationControl {
                active_when: None,
                read_only: false,
                revision: None,
                generation: None,
                preset: false,
                members: Vec::new(),
                target: target.into(),
                target_label: target_label.into(),
                target_name: None,
                send_slot: None,
                surface: if target == AUTOMIX {
                    AUTOMIX_SURFACE.into()
                } else {
                    SURFACE.into()
                },
                description: "Changes a setting of the whole mixer.".into(),
                id: id.into(),
                label: label.into(),
                tap_tempo: false,
                switch: None,
                gesture: None,
                choices: Vec::new(),
                range: None,
                current: None,
            },
        }
    }
}

impl Setting {
    fn value(&self, native: f32) -> f32 {
        match self.bit {
            Some(bit) => f32::from(u8::from(native as u32 & (1 << bit) != 0)),
            None => native,
        }
    }

    /// What the address holds after this setting changed.
    fn native(&self, before: f32, value: f32) -> f32 {
        let Some(bit) = self.bit else { return value };
        let others = before as u32 & !(1 << bit);
        (others | u32::from(value != 0.) << bit) as f32
    }

    /// Heard for as long as it is on.
    fn is_signal(&self) -> bool {
        matches!(self.control.gesture, Some(SIGNAL | "talkback"))
    }
}

/// One connection to a mixer. Values are those of the descriptions.
pub trait Desk: Send + Sync {
    /// The settings that this mixer may have.
    fn settings(&self) -> impl Future<Output = Vec<Setting>> + Send;
    fn read(&self, path: &str) -> impl Future<Output = anyhow::Result<f32>> + Send;
    fn write(
        &self,
        path: &str,
        value: f32,
        admit: Admit<'_>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Whether the mixer stores `wanted` as `read`.
    fn agrees(&self, path: &str, wanted: f32, read: f32) -> bool;
}

struct Entry {
    setting: Setting,
    native: f32,
    /// What was asked for, while the mixer keeps its nearest step to it.
    shown: f32,
    revision: u64,
    /// None while the outcome of a change is not known.
    at: Option<Instant>,
    /// Readings from before the last change say nothing about it.
    changed: Instant,
}

impl Entry {
    fn row(&self, generation: u64) -> DestinationControl {
        let rounds = if self.setting.rare { RARE_ROUNDS } else { 1 };
        let confirmed = LOOK * CONFIRMED * rounds as u32 + Duration::from_secs(1);
        DestinationControl {
            revision: Some(self.revision),
            generation: Some(generation),
            current: Some(DestinationValue {
                value: self.shown,
                verified: self.at.is_some_and(|at| at.elapsed() < confirmed),
            }),
            ..self.setting.control.clone()
        }
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    mixer: String,
    /// Never used twice, also not on the next connection.
    revision: u64,
    entries: Vec<Entry>,
    started: Vec<Started>,
}

/// A signal that was turned on from here.
struct Started {
    mixer: String,
    path: String,
    /// None when nobody holds it any more.
    generation: Option<u64>,
}

impl State {
    fn find(&mut self, setting: &Setting) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|e| e.setting.path == setting.path && e.setting.bit == setting.bit)
    }

    fn next(&mut self) -> u64 {
        self.revision += 1;
        self.revision
    }

    fn observe(&mut self, path: &str, native: f32, since: Instant) {
        let mut late = false;
        for entry in self.entries.iter_mut().filter(|e| e.setting.path == path) {
            if since < entry.changed {
                late = true;
                continue;
            }
            entry.at = Some(Instant::now());
            let value = entry.setting.value(native);
            if entry.setting.value(entry.native) != value {
                self.revision += 1;
                (entry.shown, entry.revision) = (value, self.revision);
            }
            entry.native = native;
        }
        if native == 0. && !late {
            self.forget_started(path);
        }
    }

    /// A signal is turned on from here.
    fn start(&mut self, path: &str) {
        self.forget_started(path);
        self.started.push(Started {
            mixer: self.mixer.clone(),
            path: path.into(),
            generation: Some(self.generation),
        });
    }

    fn forget_started(&mut self, path: &str) {
        let mixer = self.mixer.clone();
        self.started.retain(|s| s.mixer != mixer || s.path != path);
    }

    /// Signals of this mixer: all of them, or those of earlier connections.
    fn started(&self, all: bool) -> Vec<String> {
        self.started
            .iter()
            .filter(|s| s.mixer == self.mixer && (all || s.generation != Some(self.generation)))
            .map(|s| s.path.clone())
            .collect()
    }
}

#[derive(Default)]
pub struct SharedControls {
    state: Mutex<State>,
    /// One change at a time.
    lane: tokio::sync::Mutex<()>,
}

impl SharedControls {
    /// A connection starts, and nothing is known about its settings.
    pub fn begin(&self, generation: u64, mixer: &str) {
        let mut state = self.state.lock().unwrap();
        state.generation = generation;
        state.mixer = mixer.into();
        state.entries.clear();
    }

    pub fn end(&self) {
        self.state.lock().unwrap().entries.clear();
    }

    fn current(&self, generation: u64) -> bool {
        self.state.lock().unwrap().generation == generation
    }

    /// The mixer reported this value at that time.
    pub fn note(&self, path: &str, value: f32, received: Instant) {
        self.state.lock().unwrap().observe(path, value, received);
    }

    pub fn knows(&self, path: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.entries.iter().any(|e| e.setting.path == path)
    }

    /// The settings that the connected mixer has.
    pub fn controls(&self) -> Vec<DestinationControl> {
        let state = self.state.lock().unwrap();
        let rows = state.entries.iter();
        rows.map(|e| e.row(state.generation)).collect()
    }

    /// Read the settings again and again until the connection ends.
    pub async fn follow<D: Desk>(self: Arc<Self>, desk: D, generation: u64) {
        self.stop(&desk, false).await;
        tokio::time::sleep(START_AFTER).await;
        let mut wanted = Vec::new();
        let mut round = 0;
        while self.current(generation) {
            if round < MISSING_ROUNDS {
                wanted = desk.settings().await;
            } else if round == MISSING_ROUNDS {
                wanted.retain(|setting| self.knows(&setting.path));
            }
            let rare = round < MISSING_ROUNDS || round % RARE_ROUNDS == 0;
            self.look(&desk, generation, &wanted, rare).await;
            round += 1;
            self.stop(&desk, false).await;
            tokio::time::sleep(LOOK).await;
        }
    }

    /// One round. New settings appear together, because every change sends the
    /// whole list again.
    async fn look<D: Desk>(&self, desk: &D, generation: u64, wanted: &[Setting], rare: bool) {
        let mut paths: Vec<&str> = Vec::new();
        for setting in wanted.iter().filter(|s| rare || !s.rare) {
            if !paths.contains(&setting.path.as_str()) {
                paths.push(&setting.path);
            }
        }
        let next = Mutex::new(paths.into_iter());
        let found = Mutex::new(Vec::new());
        let read = || async {
            loop {
                let Some(path) = next.lock().unwrap().next() else {
                    return;
                };
                let asked = Instant::now();
                if let Ok(value) = desk.read(path).await {
                    found.lock().unwrap().push((path, value, asked));
                }
            }
        };
        // A few at once, next to everything else that is read.
        tokio::join!(read(), read(), read(), read());
        let mut state = self.state.lock().unwrap();
        if state.generation != generation {
            return;
        }
        for (path, native, asked) in found.into_inner().unwrap() {
            state.observe(path, native, asked);
            for setting in wanted.iter().filter(|s| s.path == path) {
                let known = |e: &Entry| e.setting.path == path && e.setting.bit == setting.bit;
                if state.entries.iter().any(known) {
                    continue;
                }
                let revision = state.next();
                state.entries.push(Entry {
                    setting: setting.clone(),
                    native,
                    shown: setting.value(native),
                    revision,
                    at: Some(Instant::now()),
                    changed: asked,
                });
            }
        }
        let place = |e: &Entry| {
            let same = |s: &Setting| s.path == e.setting.path && s.bit == e.setting.bit;
            wanted.iter().position(same)
        };
        state.entries.sort_by_key(place);
    }

    /// Change one setting, if everything is still as the client saw it.
    pub async fn write<D: Desk>(
        &self,
        desk: &D,
        (target, id): (&str, &str),
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
    ) -> anyhow::Result<DestinationControl> {
        let _lane = self.lane.lock().await;
        let (generation, setting) = {
            let state = self.state.lock().unwrap();
            let block: Vec<_> = state
                .entries
                .iter()
                .filter(|e| e.setting.control.target == target)
                .map(|e| e.row(state.generation))
                .collect();
            ensure!(
                block.len() == snapshot.len() && block.iter().all(|row| snapshot.contains(row)),
                "Setting changed on the mixer"
            );
            let row = block.iter().find(|row| row.id == id);
            let row = row.ok_or_else(|| anyhow::anyhow!("Setting unavailable"))?;
            ensure!(row.allows_value(value), "Value outside the range");
            ensure!(
                row.current
                    .as_ref()
                    .is_some_and(|now| now.verified && now.value == expected),
                "Setting changed on the mixer"
            );
            let entry = state.entries.iter().find(|e| {
                let control = &e.setting.control;
                control.target == target && control.id == id
            });
            let entry = entry.ok_or_else(|| anyhow::anyhow!("Setting unavailable"))?;
            (state.generation, entry.setting.clone())
        };
        let path = setting.path.as_str();
        if let Some(switch) = &setting.off_first {
            self.switch_off(desk, generation, switch).await?;
        }
        let asked = Instant::now();
        let live = desk.read(path).await?;
        self.note(path, live, asked);
        {
            let mut state = self.state.lock().unwrap();
            ensure!(state.generation == generation, "Connection changed");
            let known = state.find(&setting);
            ensure!(
                known.is_some_and(|entry| entry.shown == expected),
                "Setting changed on the mixer"
            );
            if setting.is_signal() && value != 0. {
                // Before the change, so that a lost answer turns it off as well.
                state.start(path);
            }
            let revision = state.next();
            for entry in state.entries.iter_mut().filter(|e| e.setting.path == path) {
                (entry.at, entry.revision) = (None, revision);
                entry.changed = Instant::now();
            }
        }
        let wanted = setting.native(live, value);
        let read = self
            .change(desk, generation, path, live, wanted, setting.refused)
            .await;
        let mut state = self.state.lock().unwrap();
        ensure!(state.generation == generation, "Connection changed");
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                // It may be on, and no client knows it. The next round ends it.
                for started in state.started.iter_mut().filter(|s| s.path == path) {
                    started.generation = None;
                }
                return Err(error);
            }
        };
        state.observe(path, read, Instant::now());
        if setting.is_signal() && value != 0. {
            // An older answer may have come in meanwhile and said that it is off.
            state.start(path);
        }
        let revision = state.next();
        let entry = state.find(&setting);
        let entry = entry.ok_or_else(|| anyhow::anyhow!("Connection changed"))?;
        (entry.shown, entry.revision) = (value, revision);
        entry.changed = Instant::now();
        Ok(entry.row(generation))
    }

    async fn switch_off<D: Desk>(
        &self,
        desk: &D,
        generation: u64,
        path: &str,
    ) -> anyhow::Result<()> {
        let now = desk.read(path).await?;
        if now != 0. {
            self.change(desk, generation, path, now, 0., None).await?;
        }
        self.note(path, 0., Instant::now());
        Ok(())
    }

    /// Send a value until the mixer reports it, and return what it reports.
    async fn change<D: Desk>(
        &self,
        desk: &D,
        generation: u64,
        path: &str,
        before: f32,
        value: f32,
        refused: Option<&'static str>,
    ) -> anyhow::Result<f32> {
        let admit = || -> anyhow::Result<()> {
            ensure!(self.current(generation), "Connection changed");
            Ok(())
        };
        for _ in 0..ROUNDS {
            desk.write(path, value, &admit).await?;
            let mut read = desk.read(path).await?;
            if refused.is_some() {
                for _ in 0..SLOW_LOOKS {
                    if read != before {
                        break;
                    }
                    tokio::time::sleep(SLOW_PAUSE).await;
                    read = desk.read(path).await?;
                }
            }
            if desk.agrees(path, value, read) {
                return Ok(read);
            }
            ensure!(read == before, "Setting changed on the mixer");
        }
        anyhow::bail!(refused.unwrap_or("The mixer did not change the setting"))
    }

    /// Turn off what was turned on from here, before the connection ends.
    pub async fn stop_started<D: Desk>(&self, desk: &D) {
        self.stop(desk, true).await;
    }

    async fn stop<D: Desk>(&self, desk: &D, all: bool) {
        if self.state.lock().unwrap().started(all).is_empty() {
            return;
        }
        let stop = async {
            let _lane = self.lane.lock().await;
            let (generation, paths) = {
                let state = self.state.lock().unwrap();
                (state.generation, state.started(all))
            };
            for path in paths {
                if self.switch_off(desk, generation, &path).await.is_ok() {
                    self.state.lock().unwrap().forget_started(&path);
                }
            }
        };
        let _ = tokio::time::timeout(STOP_WITHIN, stop).await;
    }
}
