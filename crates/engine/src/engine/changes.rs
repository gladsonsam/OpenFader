//! Changes made on a mixer that is polled. A driver that can look at a whole
//! part of the mixer with one read names what changed there, and only that is
//! read again.
use super::hydration::LoadRead;
use super::*;

pub(super) const CHANGE_TICK: Duration = Duration::from_millis(50);
/// One look at every part.
const LOOK_ROUND: f64 = 10.0;
/// How much longer that takes while nobody looks.
const UNSEEN: f64 = 3.0;
/// A value that changed is read once more after this. A look came around
/// meanwhile, so the search notices what happens later.
const MOVED_AGAIN: Duration = Duration::from_secs(12);
/// Reads per second after a change of many settings, such as a scene.
const MOST_READS: f64 = 400.0;
/// Looks at the same time during the first round, which only collects what
/// later looks compare with.
const FIRST_LOOKS: usize = 8;
/// A look whose reply gets lost must not hold up the others.
const LOOKS_IN_ROUND: usize = 3;
/// Lost looks in a row, while other reads are answered, that end the search:
/// the mixer or the network does not carry these replies.
const MOST_LOST: usize = 16;
/// Reads per second of what only the search follows, once it has ended.
const READS_APART: f64 = 4.0;
/// Tries for one part before it waits for the next round.
const TRIES: usize = 3;
/// The mixer does not answer now. The load reads everything after a loss.
const SILENT: Duration = Duration::from_millis(500);
/// How much slower the search runs while a proven change report covers it.
const PUSH_SLOW: f64 = 2.0;
/// Minimum time between hint-driven looks at one part.
const HINT_GAP: Duration = Duration::from_millis(80);
/// Most looks a change report may add at the same time.
const HINT_LOOKS: usize = 4;

type Leaf = (u16, &'static str);

/// What a look or a read brought back.
enum Found {
    Changed(usize, Vec<(StripId, Option<&'static str>)>, u64),
    Unanswered(Leaf),
    Unseen(usize),
    Nothing,
}

#[derive(Default)]
pub(super) struct ChangeWatch {
    generation: u64,
    part: usize,
    /// Every part was asked once.
    asked: bool,
    unseen: VecDeque<usize>,
    tries: HashMap<usize, usize>,
    /// Parts that a later look can compare with.
    seen: HashSet<usize>,
    lost: usize,
    stopped: bool,
    looks: f64,
    reads: f64,
    resting: bool,
    /// Parts to look at without a pause, because somebody looks again.
    hurry: usize,
    /// The live change-report generation the hints below belong to.
    hint_generation: u64,
    hints: VecDeque<usize>,
    hint_set: HashSet<usize>,
    hint_last: HashMap<usize, Instant>,
    /// A hinted look found a change on the live report connection.
    push_proven: bool,
    looking: tokio::task::JoinSet<Found>,
    reading: tokio::task::JoinSet<Found>,
    waiting: VecDeque<Leaf>,
    last: Option<Instant>,
}

impl ChangeWatch {
    fn wants(&mut self, leaf: Leaf, preamp: &HashSet<&str>) {
        if self.waiting.contains(&leaf) {
            return;
        }
        // A scene can change thousands of settings. What every strip shows and
        // the preamp behind it come first.
        if initial_load_priority(leaf.1) <= 2 || preamp.contains(leaf.1) {
            self.waiting.push_front(leaf);
        } else {
            self.waiting.push_back(leaf);
        }
    }

    fn add_hint(&mut self, part: usize, now: Instant) {
        if self.hint_last.len() >= 256 {
            self.hint_last
                .retain(|_, at| now.saturating_duration_since(*at) < Duration::from_secs(5));
        }
        if self.hint_set.insert(part) {
            self.hints.push_back(part);
        }
    }

    fn due_hint(&mut self, now: Instant) -> Option<usize> {
        let at = self.hints.iter().position(|part| {
            self.hint_last
                .get(part)
                .is_none_or(|last| now.saturating_duration_since(*last) >= HINT_GAP)
        })?;
        let part = self.hints.remove(at)?;
        self.hint_set.remove(&part);
        Some(part)
    }

    fn unseen(&mut self, part: usize) {
        let tries = self.tries.entry(part).or_default();
        *tries += 1;
        if *tries < TRIES {
            self.unseen.push_back(part);
        } else {
            *tries = 0;
        }
    }
}

impl Engine {
    /// One step of the round through the parts.
    pub(super) fn change_tick(self: &Arc<Self>, state: &mut ChangeWatch) {
        let drv = self.active_drv();
        let parts = drv.change_parts();
        let generation = self.connection_gen.load(Ordering::Acquire);
        if state.generation != generation {
            *state = ChangeWatch {
                generation,
                ..Default::default()
            };
        }
        if parts == 0
            || !self.can_snapshot_desk()
            || self.levels_read.load(Ordering::Acquire) != generation
        {
            return;
        }
        let (hint_generation, hinted, hint_overflow) = drv.take_change_hints();
        if state.hint_generation != hint_generation {
            state.hint_generation = hint_generation;
            state.hints.clear();
            state.hint_set.clear();
            state.hint_last.clear();
            state.push_proven = false;
        }
        let now = Instant::now();
        if hint_generation != 0 {
            if hint_overflow {
                state.hurry = parts;
            }
            for part in hinted {
                if part < parts {
                    state.add_hint(part, now);
                }
            }
        }
        if state.stopped {
            return self.read_apart(state, drv);
        }
        let loading = self.hydrating.load(Ordering::Acquire) != 0;
        let driver = self.active_driver();
        let answering = drv.silent_for() < SILENT;
        let preamp: HashSet<&str> = drv
            .input_params()
            .iter()
            .flat_map(|id| drv.param_write_context(id).iter().chain([id]))
            .copied()
            .collect();
        let mut found = Vec::new();
        while let Some(done) = state.looking.try_join_next() {
            found.extend(done);
        }
        while let Some(done) = state.reading.try_join_next() {
            found.extend(done);
        }
        for found in found {
            match found {
                Found::Changed(part, changes, hinted_generation) => {
                    state.lost = 0;
                    state.tries.remove(&part);
                    if hinted_generation != 0
                        && hinted_generation == state.hint_generation
                        && !changes.is_empty()
                    {
                        state.push_proven = true;
                    }
                    // The load reads the values that belong to a first look.
                    if state.seen.insert(part) && loading || changes.is_empty() {
                        continue;
                    }
                    let list = self.static_poll_list(&driver);
                    for (strip, id) in changes {
                        for &(ch, known) in &list {
                            // The poller follows the solo switches all the time.
                            if ch == strip.0 && known != "solo" && id.is_none_or(|id| id == known) {
                                state.wants((ch, known), &preamp);
                            }
                        }
                    }
                }
                // Behind the others, so that it does not hold them up.
                Found::Unanswered(leaf) => {
                    if !state.waiting.contains(&leaf) {
                        state.waiting.push_back(leaf);
                    }
                }
                Found::Unseen(part) => {
                    state.unseen(part);
                    // When nothing is answered, it says nothing about looks.
                    state.lost = if answering { state.lost + 1 } else { 0 };
                }
                Found::Nothing => {}
            }
        }
        let moved: Vec<_> = {
            let mut sync = self.sync_state.lock().unwrap();
            let due: Vec<_> = sync
                .moved
                .iter()
                .filter(|(_, at)| at.elapsed() >= MOVED_AGAIN)
                .map(|(key, _)| key.clone())
                .collect();
            for key in &due {
                sync.moved.remove(key);
            }
            due
        };
        if !moved.is_empty() {
            let list = self.static_poll_list(&driver);
            for (strip, id) in moved {
                // The poller follows the solo switches all the time.
                let leaf = list.iter().find(|(ch, known)| *ch == strip && *known == id);
                if let Some(&leaf) = leaf.filter(|(_, id)| *id != "solo") {
                    state.wants(leaf, &preamp);
                }
            }
        }
        if state.lost >= MOST_LOST {
            openfader_core::diagnostic!(
                "engine: {driver} does not answer the search for changes; reading value by value"
            );
            self.search_works.store(0, Ordering::Release);
            *state = ChangeWatch {
                generation,
                stopped: true,
                ..Default::default()
            };
            return;
        }
        if state.asked && state.seen.len() == parts {
            self.search_works.store(generation, Ordering::Release);
        }
        let passed = state
            .last
            .replace(now)
            .map_or(0.0, |last| (now - last).as_secs_f64().min(1.0));
        if !answering || Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed)) {
            return;
        }
        let unseen = self.all_quiet();
        if std::mem::replace(&mut state.resting, unseen) && !unseen {
            state.hurry = parts;
        }
        if self.look_again.swap(false, Ordering::AcqRel) {
            state.hurry = parts;
        }
        if !loading {
            while state.looking.len() < HINT_LOOKS {
                let Some(part) = state.due_hint(now) else {
                    break;
                };
                state.hint_last.insert(part, now);
                let drv = Arc::clone(&drv);
                let hinted_generation = state.hint_generation;
                state.looking.spawn(async move {
                    match drv.changed_settings(part).await {
                        Ok(changes) => Found::Changed(part, changes, hinted_generation),
                        Err(error) if is_timeout_error(&error) => Found::Unseen(part),
                        Err(_) => Found::Nothing,
                    }
                });
            }
        }
        let base = if unseen {
            LOOK_ROUND * UNSEEN
        } else {
            LOOK_ROUND
        };
        let round = if state.push_proven && state.hint_generation != 0 {
            base * PUSH_SLOW
        } else {
            base
        };
        // While nobody looks, the ticks come more slowly too.
        state.looks = (state.looks + passed * parts as f64 / round).min(LOOKS_IN_ROUND as f64);
        state.reads = (state.reads + passed * MOST_READS).min(MOST_READS / 10.0);
        while match state.asked {
            false => state.looking.len() < FIRST_LOOKS,
            true if loading => false,
            true if state.hurry > 0 => state.looking.len() < FIRST_LOOKS,
            true => state.looks >= 1.0 && state.looking.len() < LOOKS_IN_ROUND,
        } {
            state.hurry = state.hurry.saturating_sub(1);
            state.looks = (state.looks - 1.0).max(0.0);
            let part = state.unseen.pop_front().unwrap_or_else(|| {
                let next = state.part % parts;
                state.part = next + 1;
                state.asked |= state.part == parts;
                next
            });
            let drv = Arc::clone(&drv);
            state.looking.spawn(async move {
                match drv.changed_settings(part).await {
                    Ok(changes) => Found::Changed(part, changes, 0),
                    Err(error) if is_timeout_error(&error) => Found::Unseen(part),
                    Err(_) => Found::Nothing,
                }
            });
        }
        if loading {
            return;
        }
        // Leaves room for the faders and for writes.
        let most = (self.load_inflight(&driver) / 2).max(1);
        while state.reads >= 1.0 && state.reading.len() < most {
            let Some(leaf) = state.waiting.pop_front() else {
                break;
            };
            state.reads -= 1.0;
            let (engine, driver) = (Arc::clone(self), driver.clone());
            state.reading.spawn(async move {
                match engine
                    .recheck(&driver, generation, LoadRead::one(leaf))
                    .await
                {
                    true => Found::Nothing,
                    false => Found::Unanswered(leaf),
                }
            });
        }
    }

    /// Without the search, read what nothing else reads: all of it once, then
    /// one value after the other.
    fn read_apart(&self, state: &mut ChangeWatch, drv: Arc<dyn DynDriver>) {
        while state.looking.try_join_next().is_some() {}
        let parts = drv.unsearched_parts();
        let now = Instant::now();
        let passed = state
            .last
            .replace(now)
            .map_or(0.0, |last| (now - last).as_secs_f64().min(1.0));
        if parts == 0
            || drv.silent_for() >= SILENT
            || Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed))
        {
            return;
        }
        state.looks = (state.looks + passed * READS_APART).min(1.0);
        while match state.asked {
            false => state.looking.len() < FIRST_LOOKS,
            true => state.looks >= 1.0 && state.looking.is_empty(),
        } {
            state.looks = (state.looks - 1.0).max(0.0);
            let part = state.part % parts;
            state.part = part + 1;
            state.asked |= state.part == parts;
            let drv = Arc::clone(&drv);
            state.looking.spawn(async move {
                // The next round tries again.
                let _ = drv.read_unsearched(part).await;
                Found::Nothing
            });
        }
    }
}
