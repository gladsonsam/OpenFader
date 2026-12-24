//! Mixers that report each change once, over a network that can lose it.
//! Everything is read again in turn, so that a missed change does not stay
//! wrong: what the devices show more often than the rest.
use super::hydration::{LoadRead, LoadStep};
use super::*;

pub(super) const RECHECK_TICK: Duration = Duration::from_millis(50);
/// One round of the levels, mutes and names of all strips, the sends of the
/// open mix and the open channel.
const SHOWN_ROUND: f64 = 8.0;
/// One round of everything else.
const REST_ROUND: f64 = 50.0;
/// How much longer a round takes while nobody looks.
const UNSEEN: f64 = 6.0;
/// Reads per second, whatever the size of the mixer. The round gets longer.
const MOST_SHOWN: f64 = 120.0;
const MOST: f64 = 200.0;
/// The open channel and its partner. Older ones wait for the full round.
const OPEN_STRIPS: usize = 2;
/// The mixer does not answer now. The load reads everything after a loss.
const SILENT: Duration = Duration::from_millis(500);

/// A share of the reads that gets its own pace.
#[derive(Default)]
struct Round {
    reads: Vec<usize>,
    at: usize,
    credit: f64,
}

impl Round {
    fn next(&mut self) -> Option<usize> {
        if self.credit < 1.0 || self.reads.is_empty() {
            return None;
        }
        self.credit -= 1.0;
        self.at = (self.at + 1) % self.reads.len();
        Some(self.reads[self.at])
    }

    /// Never saves up more than a few reads for later.
    fn earn(&mut self, reads: f64) {
        self.credit = (self.credit + reads).min(4.0);
    }
}

#[derive(Default)]
pub(super) struct Recheck {
    generation: u64,
    driver: String,
    /// Length of the list of values the reads were made from.
    values: usize,
    open: (Vec<u16>, Vec<String>),
    all: Vec<LoadRead>,
    shown: Round,
    rest: Round,
    unseen: bool,
    /// What is on the screens is read first when somebody looks again.
    hurry: usize,
    last: Option<Instant>,
    running: tokio::task::JoinSet<()>,
}

impl Recheck {
    fn stop(&mut self) {
        *self = Self::default();
    }

    /// Follow the mixer and the page that is open.
    fn follow(&mut self, engine: &Engine, driver: &str, generation: u64) {
        let list = engine.static_poll_list(driver);
        let mut open = engine.visible.read().unwrap().clone();
        open.truncate(OPEN_STRIPS);
        let open = (open, engine.read_first.read().unwrap().clone());
        let same = self.generation == generation && self.driver == driver && self.values == list.len();
        if same && self.open == open {
            return;
        }
        if !same {
            self.stop();
            self.all = engine.load_reads(driver, &list, |_, _| false);
            self.all.extend(
                list.iter()
                    .filter(|(_, id)| *id == "solo")
                    .map(|leaf| LoadRead::one(*leaf)),
            );
        }
        let (strips, fields) = &open;
        let is_shown = |read: &LoadRead| {
            read.leaves.iter().any(|(ch, id)| {
                matches!(*id, "fader" | "mute" | "name" | "pan" | "balance" | "solo")
                    || strips.contains(ch)
                    || fields.iter().any(|field| field == id)
            })
        };
        let (shown, rest) = (0..self.all.len()).partition(|&at| is_shown(&self.all[at]));
        self.shown.reads = shown;
        self.rest.reads = rest;
        self.generation = generation;
        self.driver = driver.to_owned();
        self.values = list.len();
        self.open = open;
    }
}

impl Engine {
    /// One step of the slow second look at everything.
    pub(super) fn recheck_tick(self: &Arc<Self>, state: &mut Recheck) {
        while state.running.try_join_next().is_some() {}
        let drv = self.active_drv();
        if !drv.reports_can_get_lost()
            || !self.can_snapshot_desk()
            || self.hydrating.load(Ordering::Acquire) != 0
        {
            if state.last.is_some() {
                state.stop();
            }
            return;
        }
        let driver = self.active_driver();
        let generation = self.connection_gen.load(Ordering::Acquire);
        state.follow(self, &driver, generation);
        let now = Instant::now();
        let passed = state.last.replace(now).map_or(0.0, |last| (now - last).as_secs_f64().min(1.0));
        if drv.silent_for() >= SILENT {
            return;
        }
        let shown = (state.shown.reads.len() as f64 / SHOWN_ROUND).min(MOST_SHOWN);
        let rest = (state.rest.reads.len() as f64 / REST_ROUND).min(MOST - shown);
        let unseen = self.all_quiet();
        if std::mem::replace(&mut state.unseen, unseen) && !unseen {
            state.hurry = state.shown.reads.len();
        }
        let pace = if unseen { passed / UNSEEN } else { passed };
        let shown = if state.hurry > 0 { MOST_SHOWN } else { shown };
        state.shown.earn(shown * pace);
        state.rest.earn(rest * pace);
        // Far less than a load, so that a write never waits for these.
        let most = (self.load_inflight(&driver) / 2).max(1);
        while state.running.len() < most {
            let next = state.shown.next();
            if next.is_some() {
                state.hurry = state.hurry.saturating_sub(1);
            }
            let Some(at) = next.or_else(|| state.rest.next()) else {
                break;
            };
            let engine = Arc::clone(self);
            let (driver, read) = (driver.clone(), state.all[at].clone());
            state
                .running
                .spawn(async move {
                    engine.recheck(&driver, generation, read).await;
                });
        }
    }

    /// Read every level and mute, and what the open page shows first, until all
    /// have answered.
    pub(super) async fn reread_levels(self: &Arc<Self>) {
        let driver = self.active_driver();
        let generation = self.connection_gen.load(Ordering::Acquire);
        let first = self.read_first.read().unwrap().clone();
        let mut list = self.static_poll_list(&driver);
        list.retain(|(_, id)| {
            matches!(*id, "fader" | "mute") || first.iter().any(|field| field == id)
        });
        let mut waiting = VecDeque::from(self.load_reads(&driver, &list, |_, _| false));
        let most = self.load_inflight(&driver);
        let mut running = tokio::task::JoinSet::new();
        loop {
            while running.len() < most {
                let Some(read) = waiting.pop_front() else {
                    break;
                };
                let engine = Arc::clone(self);
                let driver = driver.clone();
                running.spawn(async move {
                    let again = read.clone();
                    if engine.recheck(&driver, generation, read).await {
                        return None;
                    }
                    tokio::time::sleep(RECHECK_TICK).await;
                    Some(again)
                });
            }
            match running.join_next().await {
                Some(Ok(Some(read))) => waiting.push_back(read),
                Some(_) => {}
                None => return,
            }
        }
    }

    /// Read again and take over what differs. False when no reply came.
    pub(super) async fn recheck(&self, driver: &str, generation: u64, read: LoadRead) -> bool {
        let begun = self.writes_begun.load(Ordering::SeqCst);
        let writing = self.writes_in_flight.load(Ordering::SeqCst) != 0;
        let LoadStep::Read(read, started, result) = self.load_read(driver, read).await else {
            return true;
        };
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return true;
        }
        let values = match result {
            Ok(values) => values,
            Err(error) => {
                if let [(ch, id)] = *read.leaves {
                    self.note_read_error(driver, ch, id, &error);
                }
                return !is_timeout_error(&error);
            }
        };
        let written = writing || self.writes_begun.load(Ordering::SeqCst) != begun;
        for (ch, id, value) in values {
            if !read.leaves.contains(&(ch, id)) {
                continue;
            }
            self.note_read_ok(driver, ch, id);
            // A device changed something meanwhile, and this may be the value
            // from before that. Read it once more after the write settled.
            if written && !self.shows(ch, id, &value) {
                self.settle_read(ch, id);
                continue;
            }
            self.apply_received(ch, id, &value, Instant::now(), Some(started));
        }
        true
    }

    fn shows(&self, ch: u16, id: &str, value: &ParamValue) -> bool {
        let cache = self.param_cache.read().unwrap();
        cache.get(&ch).and_then(|row| row.get(id)) == Some(&param_value_json(value))
    }
}
