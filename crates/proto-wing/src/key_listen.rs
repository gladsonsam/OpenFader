//! Listening to what the gate or the compressor of a strip hears, on the solo
//! bus. Every strip has its own switch, and one at a time is played. A switch
//! that someone else turned on is never replaced or turned off.
use crate::{
    control::boolean,
    mapping::{mapping, TOPOLOGY},
    sidechain::{COMP_LISTEN, GATE_LISTEN},
    WingDriver,
};
use anyhow::{ensure, Context};
use futures::StreamExt;
use openfader_core::{
    destinations::{DestinationChoice, DestinationControl, DestinationValue},
    ParamValue, StripId, StripKind,
};
use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Mutex},
    time::{Duration, Instant},
};

/// The first readings of all switches arrive one by one. Showing each at once
/// would send the whole list again every time.
const FIRST_READINGS: Duration = Duration::from_secs(1);
/// A lost packet must not leave the switch as it was.
const ROUNDS: usize = 3;

/// A strip, and whether it is its gate or its compressor.
type Switch = (StripId, bool);

fn id(gate: bool) -> &'static str {
    if gate {
        GATE_LISTEN
    } else {
        COMP_LISTEN
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Reading {
    on: bool,
    /// New with every change, and never used twice.
    revision: u64,
}

struct Owner {
    writer: String,
    epoch: u64,
    switch: Switch,
    revision: u64,
}

#[derive(Default)]
struct State {
    /// Rises with every write and reconnect. A reading that was asked for
    /// before says nothing about the time after.
    writes: u64,
    revision: u64,
    pending: Option<Switch>,
    readings: HashMap<Switch, Reading>,
    shown: HashMap<Switch, Reading>,
    shown_at: Option<Instant>,
    owner: Option<Owner>,
}

impl State {
    fn set(&mut self, switch: Switch, on: bool) -> u64 {
        match self.readings.get(&switch) {
            Some(known) if known.on == on => known.revision,
            _ => {
                self.revision += 1;
                let revision = self.revision;
                self.readings.insert(switch, Reading { on, revision });
                revision
            }
        }
    }

    fn owns(&self, switch: Switch, writer: &str, epoch: u64) -> bool {
        self.owner.as_ref().is_some_and(|owner| {
            owner.writer == writer
                && owner.epoch == epoch
                && owner.switch == switch
                && self
                    .readings
                    .get(&switch)
                    .is_some_and(|now| now.on && now.revision == owner.revision)
        })
    }

    fn refresh_shown(&mut self) {
        let changed = self
            .shown
            .iter()
            .any(|(switch, shown)| self.readings.get(switch) != Some(shown));
        let turned_on = self
            .readings
            .iter()
            .any(|(switch, now)| now.on && !self.shown.contains_key(switch));
        if changed
            || turned_on
            || self.readings.len() != self.shown.len()
                && self
                    .shown_at
                    .is_none_or(|at| at.elapsed() >= FIRST_READINGS)
        {
            self.shown = self.readings.clone();
            self.shown_at = Some(Instant::now());
        }
    }
}

#[derive(Default)]
pub(crate) struct KeyListen {
    state: Mutex<State>,
    /// One change at a time.
    lane: tokio::sync::Mutex<()>,
}

impl KeyListen {
    pub(crate) fn reset(&self) {
        let mut state = self.state.lock().unwrap();
        *state = State {
            writes: state.writes + 1,
            revision: state.revision,
            ..State::default()
        };
    }
}

/// Until the mixer has confirmed a change, the state of the switch is unknown.
struct Pending<'a>(&'a KeyListen, Switch);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        if state.pending == Some(self.1) {
            state.pending = None;
            state.writes += 1;
            state.readings.remove(&self.1);
            state.owner = None;
        }
    }
}

impl WingDriver {
    pub(crate) async fn read_key_listen(&self, strip: StripId, gate: bool) -> anyhow::Result<bool> {
        let asked = self.key_listen.state.lock().unwrap().writes;
        let on = boolean(self.read(&mapping(strip, id(gate))?).await?)?;
        let mut state = self.key_listen.state.lock().unwrap();
        if state.writes == asked && state.pending.is_none() {
            state.set((strip, gate), on);
        }
        Ok(on)
    }

    /// All switches of the connected mixer, in the order of its strips.
    fn key_listens(&self) -> Vec<Switch> {
        let extra = self.extra_param_strips(COMP_LISTEN);
        TOPOLOGY
            .iter()
            .flat_map(|family| {
                (family.first..family.first + family.count)
                    .map(move |strip| (family.kind, StripId(strip as u16)))
            })
            .flat_map(|(kind, strip)| {
                let gate = kind == StripKind::In;
                let comp = crate::presentation::COMP.contains(&kind) || extra.contains(&strip);
                [(gate, true), (comp, false)]
                    .into_iter()
                    .filter_map(move |(offered, gate)| offered.then_some((strip, gate)))
            })
            .collect()
    }

    fn key_listen_control(
        &self,
        (strip, gate): Switch,
        reading: Option<Reading>,
        generation: u64,
    ) -> Option<DestinationControl> {
        let index = usize::from(strip.0);
        let family = TOPOLOGY.iter().find(|family| family.contains(index))?;
        let target = openfader_core::strip_key_for_index(TOPOLOGY, index)?;
        let (id, label) = if gate {
            ("gate_key_listen", "Gate key")
        } else {
            ("comp_key_listen", "Compressor key")
        };
        let choice = |value: f32, label: &str| DestinationChoice {
            value,
            label: label.into(),
        };
        Some(DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(reading.map_or(0, |now| now.revision)),
            generation: Some(generation),
            preset: false,
            members: vec![target.clone()],
            target,
            target_label: format!("{} {}", family.name_prefix, index - family.first + 1),
            target_name: None,
            send_slot: None,
            surface: "key_listen".into(),
            description: "Listen to the sidechain on the solo bus.".into(),
            id: id.into(),
            label: label.into(),
            tap_tempo: false,
            switch: None,
            gesture: None,
            choices: vec![choice(0., "Off"), choice(1., "On")],
            range: None,
            current: reading.map(|now| DestinationValue {
                value: f32::from(u8::from(now.on)),
                verified: true,
            }),
        })
    }

    pub(crate) fn key_listen_controls(&self) -> Vec<DestinationControl> {
        if self.session().is_err() {
            return Vec::new();
        }
        let generation = self.generation.load(Ordering::Acquire);
        let shown = {
            let mut state = self.key_listen.state.lock().unwrap();
            state.refresh_shown();
            state.shown.clone()
        };
        self.key_listens()
            .into_iter()
            .filter_map(|switch| {
                self.key_listen_control(switch, shown.get(&switch).copied(), generation)
            })
            .collect()
    }

    /// The switch this client turned on, if it is still on.
    pub async fn owned_key_listen(&self, writer: &str, epoch: u64) -> Option<DestinationControl> {
        let _lane = self.key_listen.lane.lock().await;
        let switch = {
            let state = self.key_listen.state.lock().unwrap();
            let switch = state.owner.as_ref()?.switch;
            state.owns(switch, writer, epoch).then_some(switch)?
        };
        // Someone may have turned it off on the mixer since. Without an answer
        // the release itself tells what went wrong.
        let _ = self.read_key_listen(switch.0, switch.1).await;
        let state = self.key_listen.state.lock().unwrap();
        if !state.owns(switch, writer, epoch) {
            return None;
        }
        let reading = state.readings.get(&switch).copied();
        self.key_listen_control(switch, reading, self.generation.load(Ordering::Acquire))
    }

    pub async fn set_key_listen(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        self.ensure_writable()?;
        let _lane = self.key_listen.lane.lock().await;
        ensure!(
            !writer.is_empty() && matches!(value, 0. | 1.),
            "Key listen unavailable"
        );
        let on = value == 1.;
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        let valid = || -> anyhow::Result<()> {
            ensure!(
                check()
                    && row.generation == Some(generation)
                    && self.generation.load(Ordering::Acquire) == generation,
                "Key listen access or connection changed"
            );
            self.ensure_current(&session)
        };
        valid()?;
        let all = self.key_listens();
        let switch = all
            .iter()
            .copied()
            .find(|&switch| {
                self.key_listen_control(switch, None, generation)
                    .is_some_and(|known| known.target == row.target && known.id == row.id)
            })
            .context("Key listen unavailable on this strip")?;
        let admit = |state: &State| -> anyhow::Result<()> {
            ensure!(
                state
                    .readings
                    .get(&switch)
                    .is_some_and(|now| now.on != on && Some(now.revision) == row.revision),
                "Key listen changed on the mixer"
            );
            ensure!(
                on || state.owns(switch, writer, epoch),
                "Key listen belongs to another session"
            );
            Ok(())
        };
        admit(&self.key_listen.state.lock().unwrap())?;
        // Turning one on ends any other, so look at all of them first.
        let asked = if on { all } else { vec![switch] };
        let mut readings = futures::stream::iter(asked)
            .map(|(strip, gate)| async move {
                let on = self.read_key_listen(strip, gate).await?;
                anyhow::Ok(((strip, gate), on))
            })
            .buffer_unordered(session.load_window().max(1));
        while let Some(reading) = readings.next().await {
            let (other, active) = reading.context("Could not check key listen")?;
            ensure!(
                other == switch || !active,
                "Another key listen is in use on the mixer"
            );
        }
        drop(readings);
        let m = mapping(switch.0, id(switch.1))?;
        {
            let mut state = self.key_listen.state.lock().unwrap();
            admit(&state)?;
            state.pending = Some(switch);
            state.writes += 1;
        }
        let _pending = Pending(&self.key_listen, switch);
        let mut confirmed = false;
        for _ in 0..ROUNDS {
            let arg = m.encode(ParamValue::Bool(on))?;
            session.send_checked(&m.path, vec![arg], &valid).await?;
            if boolean(
                self.read(&m)
                    .await
                    .context("Check key listen on the mixer")?,
            )? == on
            {
                confirmed = true;
                break;
            }
        }
        ensure!(confirmed, "The mixer did not change key listen");
        // A client that just lost its access still owns it, so that the engine
        // can end it.
        let mut state = self.key_listen.state.lock().unwrap();
        ensure!(
            state.pending == Some(switch),
            "Key listen connection changed"
        );
        state.pending = None;
        state.writes += 1;
        let revision = state.set(switch, on);
        state.owner = on.then(|| Owner {
            writer: writer.into(),
            epoch,
            switch,
            revision,
        });
        self.key_listen_control(switch, Some(Reading { on, revision }), generation)
            .context("Key listen unavailable on this strip")
    }
}
