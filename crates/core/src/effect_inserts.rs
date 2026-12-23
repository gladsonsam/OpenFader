//! One key per effect that takes it out of the sound and brings it back: the
//! insert switches of the strips that hold it.
//!
//! A provider lists the insert points of its mixer and reads and writes them.
//! This part keeps what was read, finds the strips of each effect and guards a
//! change. An effect that no strip holds has no such key.
use crate::destinations::{
    DestinationChoice, DestinationControl, DestinationSwitch, DestinationValue,
};
use anyhow::{ensure, Context};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Its change needs the guard of the whole block.
pub const SURFACE: &str = "fx_insert";
pub const CONTROL: &str = "insert";

const LOOK: Duration = Duration::from_secs(5);
/// What was not heard of for this long is read again.
const REREAD: Duration = Duration::from_secs(60);
/// A value counts as confirmed for a few of its own rounds.
const CONFIRMED: Duration = Duration::from_secs(190);
/// How long a change waits for strips that never said what they hold.
const ASK_AGAIN: Duration = Duration::from_secs(1);
/// A lost packet must not leave a switch as it was.
const ROUNDS: usize = 3;

/// The key of one effect. `inserts` are the switches it stands for: the strip,
/// how to call it, and whether it is on.
pub fn control(
    slot: u8,
    inserts: &[(String, String, bool)],
    generation: u64,
    revision: u64,
    verified: bool,
) -> DestinationControl {
    let mut members: Vec<String> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for (strip, name, _) in inserts {
        if !members.contains(strip) {
            members.push(strip.clone());
        }
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    let choice = |value: u8, label: &str| DestinationChoice {
        value: value.into(),
        label: label.into(),
    };
    DestinationControl {
        active_when: None,
        read_only: false,
        revision: Some(revision),
        generation: Some(generation),
        preset: false,
        members,
        target: crate::strip_key("fx", slot.into()),
        target_label: format!("FX {slot}"),
        target_name: None,
        send_slot: None,
        surface: SURFACE.into(),
        description: format!("Insert of {}", names.join(", ")),
        id: CONTROL.into(),
        label: "Insert".into(),
        tap_tempo: false,
        switch: Some(DestinationSwitch::On),
        gesture: None,
        choices: vec![choice(0, "Off"), choice(1, "On")],
        range: None,
        current: Some(DestinationValue {
            // It is still heard while one of them is on.
            value: f32::from(u8::from(inserts.iter().any(|(_, _, on)| *on))),
            verified,
        }),
    }
}

/// Which switches were on when the key took an effect out. It brings back only
/// those, so that a side that was off before stays off.
#[derive(Default)]
pub struct TakenOut(HashMap<u8, Taken>);

/// One effect that is out, or on its way out or back.
struct Taken {
    /// All its switches. With other ones this says nothing any more.
    all: Vec<String>,
    were_on: Vec<String>,
    /// A change began and was not confirmed, so some of it may be missing.
    open: bool,
}

impl TakenOut {
    /// The switches to change, by the names in `held`. Remembers what was on,
    /// also when only a part of the change arrives.
    pub fn plan(&mut self, slot: u8, held: &[(String, bool)], on: bool) -> Vec<String> {
        let all: Vec<String> = held.iter().map(|(name, _)| name.clone()).collect();
        let out = held.iter().all(|(_, now)| !now);
        let known = self.0.remove(&slot);
        let known = known.filter(|known| known.all == all && (known.open || out));
        let mut were_on = known.map_or_else(Vec::new, |known| known.were_on);
        if !on {
            for (name, now) in held {
                if *now && !were_on.contains(name) {
                    were_on.push(name.clone());
                }
            }
        } else if were_on.is_empty() {
            were_on = all.clone();
        }
        let changes = held
            .iter()
            .filter(|(name, now)| *now != on && (!on || were_on.contains(name)))
            .map(|(name, _)| name.clone())
            .collect();
        if !were_on.is_empty() {
            let open = true;
            self.0.insert(slot, Taken { all, were_on, open });
        }
        changes
    }

    /// Call after a change that was read back.
    pub fn done(&mut self, slot: u8, on: bool) {
        if on {
            self.0.remove(&slot);
        } else if let Some(taken) = self.0.get_mut(&slot) {
            taken.open = false;
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// One place where a strip can hold an effect.
#[derive(Clone, Debug)]
pub struct Point {
    pub strip: String,
    pub name: String,
    /// The address of its switch.
    pub switch: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Insert {
    /// None holds no effect of the rack.
    pub slot: Option<u8>,
    pub on: bool,
}

/// One connection to a mixer.
pub trait Rack: Send + Sync {
    fn read(&self, point: &Point) -> impl Future<Output = anyhow::Result<Insert>> + Send;
    fn switch(
        &self,
        point: &Point,
        on: bool,
        admit: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

struct Cell {
    point: Point,
    slot: Option<Option<u8>>,
    on: Option<bool>,
    at: Option<Instant>,
    /// Readings from before the last change say nothing about it.
    changed: Instant,
    /// Its switch is being changed from here.
    changing: bool,
    /// The mixer was asked and did not answer.
    silent: bool,
}

impl Cell {
    fn seen(&self) -> Option<Insert> {
        Some(Insert {
            slot: self.slot?,
            on: self.on?,
        })
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    cells: Vec<Cell>,
    /// By slot: what its strips showed, and when that last changed.
    held: HashMap<u8, (Vec<(usize, bool)>, u64)>,
    /// Never used twice, also not on the next connection.
    revision: u64,
    taken: TakenOut,
}

impl State {
    /// The strips that hold an effect. None until every strip was asked,
    /// because one that was not could be one of them. An effect on a strip
    /// whose switch did not answer is left out, and a strip that did not say
    /// what it holds hides no other effect.
    fn holders(&self) -> Option<HashMap<u8, Vec<(usize, bool)>>> {
        let mut held: HashMap<u8, Vec<(usize, bool)>> = HashMap::new();
        let mut hidden = Vec::new();
        for (index, cell) in self.cells.iter().enumerate() {
            match cell.seen() {
                Some(Insert { slot, on }) => {
                    if let Some(slot) = slot {
                        held.entry(slot).or_default().push((index, on));
                    }
                }
                None if cell.silent => hidden.extend(cell.slot.flatten()),
                None => return None,
            }
        }
        held.retain(|slot, _| !hidden.contains(slot));
        Some(held)
    }

    /// Give every effect that changed a new revision.
    fn settle(&mut self) {
        let Some(now) = self.holders() else { return };
        self.held.retain(|slot, _| now.contains_key(slot));
        for (slot, holders) in now {
            if self
                .held
                .get(&slot)
                .is_none_or(|(before, _)| *before != holders)
            {
                self.revision += 1;
                self.held.insert(slot, (holders, self.revision));
            }
        }
    }

    fn row(&self, slot: u8) -> Option<DestinationControl> {
        let (holders, revision) = self.held.get(&slot)?;
        let mut confirmed = true;
        let mut inserts = Vec::new();
        for (index, on) in holders {
            let cell = &self.cells[*index];
            confirmed &= !cell.changing && cell.at.is_some_and(|at| at.elapsed() < CONFIRMED);
            inserts.push((cell.point.strip.clone(), cell.point.name.clone(), *on));
        }
        Some(control(
            slot,
            &inserts,
            self.generation,
            *revision,
            confirmed,
        ))
    }
}

#[derive(Default)]
pub struct EffectInserts {
    state: Mutex<State>,
    /// One change at a time.
    lane: tokio::sync::Mutex<()>,
}

/// Ends the change of these switches, however it ends. What it did not read
/// back is read again.
struct Changing<'a> {
    inserts: &'a EffectInserts,
    generation: u64,
    cells: Vec<usize>,
}

impl Drop for Changing<'_> {
    fn drop(&mut self) {
        let mut state = self.inserts.state.lock().unwrap();
        if state.generation != self.generation {
            return;
        }
        for &index in &self.cells {
            if let Some(cell) = state.cells.get_mut(index).filter(|cell| cell.changing) {
                (cell.changing, cell.at, cell.changed) = (false, None, Instant::now());
            }
        }
    }
}

impl EffectInserts {
    /// A connection starts, and nothing is known about its inserts.
    pub fn begin(&self, generation: u64, points: Vec<Point>) {
        let mut state = self.state.lock().unwrap();
        state.generation = generation;
        state.held.clear();
        state.taken.clear();
        let cell = |point| Cell {
            point,
            slot: None,
            on: None,
            at: None,
            changed: Instant::now(),
            changing: false,
            silent: false,
        };
        state.cells = points.into_iter().map(cell).collect();
    }

    pub fn end(&self) {
        let mut state = self.state.lock().unwrap();
        state.cells.clear();
        state.held.clear();
        state.taken.clear();
    }

    /// The mixer reported a part of an insert, or all of it. The number of the
    /// point is its place in the list that the connection began with.
    pub fn note(&self, index: usize, slot: Option<Option<u8>>, on: Option<bool>, since: Instant) {
        let mut state = self.state.lock().unwrap();
        let Some(cell) = state.cells.get_mut(index) else {
            return;
        };
        if cell.changing || since < cell.changed {
            return;
        }
        cell.slot = slot.or(cell.slot);
        cell.on = on.or(cell.on);
        if cell.seen().is_some() {
            cell.at = Some(Instant::now());
        }
        state.settle();
    }

    /// The mixer did not answer for this insert.
    fn unanswered(&self, index: usize) {
        let mut state = self.state.lock().unwrap();
        if let Some(cell) = state.cells.get_mut(index) {
            cell.silent = true;
            state.settle();
        }
    }

    /// The effects that a strip holds, by slot.
    pub fn controls(&self) -> Vec<DestinationControl> {
        let state = self.state.lock().unwrap();
        let mut slots: Vec<_> = state.held.keys().copied().collect();
        slots.sort_unstable();
        slots
            .into_iter()
            .filter_map(|slot| state.row(slot))
            .collect()
    }

    /// Read what the mixer did not report by itself, until the connection ends.
    pub async fn follow<R: Rack>(self: Arc<Self>, rack: R, generation: u64, start: Duration) {
        tokio::time::sleep(start).await;
        loop {
            let due: Vec<(usize, Point)> = {
                let state = self.state.lock().unwrap();
                if state.generation != generation {
                    return;
                }
                let old = |cell: &Cell| cell.at.is_none_or(|at| at.elapsed() > REREAD);
                let cells = state.cells.iter().enumerate();
                cells
                    .filter(|(_, cell)| old(cell) && !cell.changing)
                    .map(|(index, cell)| (index, cell.point.clone()))
                    .collect()
            };
            let next = Mutex::new(due.into_iter());
            let read = || async {
                loop {
                    let Some((index, point)) = next.lock().unwrap().next() else {
                        return;
                    };
                    let asked = Instant::now();
                    let answer = rack.read(&point).await;
                    if self.state.lock().unwrap().generation != generation {
                        return;
                    }
                    match answer {
                        Ok(insert) => self.note(index, Some(insert.slot), Some(insert.on), asked),
                        Err(_) => self.unanswered(index),
                    }
                }
            };
            // A few at once, next to everything else that is read.
            tokio::join!(read(), read(), read());
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Take an effect out or bring it back, if all is still as the client saw it.
    pub async fn write<R: Rack>(
        &self,
        rack: &R,
        target: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let _lane = self.lane.lock().await;
        let on = value != 0.;
        let (generation, slot, holders) = {
            let state = self.state.lock().unwrap();
            let mut slots = state.held.keys().copied();
            let slot = slots
                .find(|slot| crate::strip_key("fx", (*slot).into()) == target)
                .context("No strip holds this effect")?;
            let row = state.row(slot).context("No strip holds this effect")?;
            ensure!(
                snapshot == std::slice::from_ref(&row),
                "Insert changed on the mixer"
            );
            ensure!(row.allows_value(value), "Value outside the range");
            ensure!(
                row.current
                    .as_ref()
                    .is_some_and(|now| now.verified && now.value == expected),
                "Insert changed on the mixer"
            );
            let holders: Vec<(usize, Point, bool)> = state.held[&slot]
                .0
                .iter()
                .map(|(index, on)| (*index, state.cells[*index].point.clone(), *on))
                .collect();
            (state.generation, slot, holders)
        };
        // One that never said what it holds may do so now.
        let unknown: Vec<(usize, Point)> = {
            let state = self.state.lock().unwrap();
            let cells = state.cells.iter().enumerate();
            cells
                .filter(|(_, cell)| cell.slot.is_none())
                .map(|(index, cell)| (index, cell.point.clone()))
                .collect()
        };
        if !unknown.is_empty() {
            let indices: Vec<usize> = unknown.iter().map(|(index, _)| *index).collect();
            let next = Mutex::new(unknown.into_iter());
            let read = || async {
                loop {
                    let Some((index, point)) = next.lock().unwrap().next() else {
                        return;
                    };
                    let asked = Instant::now();
                    if let Ok(now) = rack.read(&point).await {
                        self.note(index, Some(now.slot), Some(now.on), asked);
                    }
                }
            };
            let all = async { tokio::join!(read(), read(), read()) };
            let _ = tokio::time::timeout(ASK_AGAIN, all).await;
            let state = self.state.lock().unwrap();
            ensure!(state.generation == generation, "Connection changed");
            ensure!(
                !indices
                    .iter()
                    .any(|index| state.cells[*index].slot == Some(Some(slot))),
                "Insert changed on the mixer"
            );
        }
        // Another strip may have it by now, or somebody used its own switch.
        for (index, point, was) in &holders {
            let asked = Instant::now();
            let now = rack.read(point).await?;
            self.note(*index, Some(now.slot), Some(now.on), asked);
            ensure!(
                now == Insert {
                    slot: Some(slot),
                    on: *was
                },
                "Insert changed on the mixer"
            );
        }
        let held: Vec<(String, bool)> = holders
            .iter()
            .map(|(_, point, was)| (point.switch.clone(), *was))
            .collect();
        let (plan, _changing) = {
            let mut state = self.state.lock().unwrap();
            ensure!(state.generation == generation, "Connection changed");
            let plan = state.taken.plan(slot, &held, on);
            for (index, _, _) in &holders {
                state.cells[*index].changing = true;
            }
            let cells = holders.iter().map(|(index, _, _)| *index).collect();
            let changing = Changing {
                inserts: self,
                generation,
                cells,
            };
            (plan, changing)
        };
        let admit = || -> anyhow::Result<()> {
            ensure!(
                check() && self.state.lock().unwrap().generation == generation,
                "Connection or access changed"
            );
            Ok(())
        };
        for (_, point, _) in &holders {
            if !plan.contains(&point.switch) {
                continue;
            }
            let mut round = 0;
            loop {
                rack.switch(point, on, &admit).await?;
                let now = rack.read(point).await?;
                ensure!(now.slot == Some(slot), "Insert changed on the mixer");
                if now.on == on {
                    break;
                }
                round += 1;
                ensure!(round < ROUNDS, "The mixer did not change the insert");
            }
        }
        // Linked strips follow each other, so all of them are read at the end.
        let mut read = Vec::new();
        for (index, point, _) in &holders {
            let now = rack.read(point).await?;
            ensure!(now.slot == Some(slot), "Insert changed on the mixer");
            read.push((*index, now.on));
        }
        ensure!(
            read.iter().any(|(_, now)| *now) == on,
            "The mixer did not change the insert"
        );
        let mut state = self.state.lock().unwrap();
        ensure!(state.generation == generation, "Connection changed");
        for (index, now) in read {
            let cell = &mut state.cells[index];
            (cell.on, cell.at, cell.changing) = (Some(now), Some(Instant::now()), false);
            cell.changed = Instant::now();
        }
        state.settle();
        state.taken.done(slot, on);
        // A change that was there already still answers with a new revision.
        state.revision += 1;
        let revision = state.revision;
        if let Some((_, known)) = state.held.get_mut(&slot) {
            *known = revision;
        }
        state.row(slot).context("Connection changed")
    }
}
