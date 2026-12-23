//! Changes made on a mixer that is polled. A driver that can look at a whole
//! part of the mixer with one read names what changed there, and only that is
//! read again.
use super::hydration::LoadRead;
use super::*;

pub(super) const CHANGE_TICK: Duration = Duration::from_millis(50);
/// One look at every part.
const LOOK_ROUND: f64 = 10.0;
/// Reads per second after a change of many settings, such as a scene.
const MOST_READS: f64 = 400.0;
/// Parts looked at together before a load.
const LOOKS_AT_ONCE: usize = 8;
/// A look whose reply gets lost must not hold up the others.
const LOOKS_IN_ROUND: usize = 3;
/// The mixer does not answer now. The load reads everything after a loss.
const SILENT: Duration = Duration::from_millis(500);

type Leaf = (u16, &'static str);

/// What a look or a read brought back.
enum Found {
    Changed(Vec<(StripId, Option<&'static str>)>),
    Unanswered(Leaf),
    Unseen(usize),
    Nothing,
}

#[derive(Default)]
pub(super) struct ChangeWatch {
    generation: u64,
    part: usize,
    unseen: VecDeque<usize>,
    looks: f64,
    reads: f64,
    looking: tokio::task::JoinSet<Found>,
    reading: tokio::task::JoinSet<Found>,
    waiting: VecDeque<Leaf>,
    last: Option<Instant>,
}

impl ChangeWatch {
    fn wants(&mut self, leaf: Leaf) {
        if !self.waiting.contains(&leaf) {
            self.waiting.push_back(leaf);
        }
    }
}

impl Engine {
    /// The first look at every part, which later ones compare with.
    pub(super) async fn look_at_everything(&self, drv: &dyn crate::drivers::DynDriver) {
        use futures::StreamExt;
        futures::stream::iter(0..drv.change_parts())
            .for_each_concurrent(LOOKS_AT_ONCE, |part| async move {
                let _ = drv.changed_settings(part).await;
            })
            .await;
    }

    /// One step of the round through the parts.
    pub(super) fn change_tick(self: &Arc<Self>, state: &mut ChangeWatch) {
        let drv = self.active_drv();
        let parts = drv.change_parts();
        let generation = self.connection_gen.load(Ordering::Acquire);
        if parts == 0
            || !self.can_snapshot_desk()
            || self.hydrating.load(Ordering::Acquire) != 0
            || state.generation != generation
        {
            if state.last.is_some() || state.generation != generation {
                *state = ChangeWatch {
                    generation,
                    ..Default::default()
                };
            }
            return;
        }
        let driver = self.active_driver();
        let mut found = Vec::new();
        while let Some(done) = state.looking.try_join_next() {
            found.extend(done);
        }
        while let Some(done) = state.reading.try_join_next() {
            found.extend(done);
        }
        for found in found {
            match found {
                Found::Changed(changes) if !changes.is_empty() => {
                    let list = self.static_poll_list(&driver);
                    for (strip, id) in changes {
                        for &(ch, known) in &list {
                            // The poller follows the solo switches all the time.
                            if ch == strip.0 && known != "solo" && id.is_none_or(|id| id == known) {
                                state.wants((ch, known));
                            }
                        }
                    }
                }
                Found::Unanswered(leaf) => state.wants(leaf),
                Found::Unseen(part) => state.unseen.push_back(part),
                _ => {}
            }
        }
        let now = Instant::now();
        let passed = state
            .last
            .replace(now)
            .map_or(0.0, |last| (now - last).as_secs_f64().min(1.0));
        if drv.silent_for() >= SILENT
            || Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed))
        {
            return;
        }
        state.looks = (state.looks + passed * parts as f64 / LOOK_ROUND).min(1.0);
        state.reads = (state.reads + passed * MOST_READS).min(MOST_READS / 10.0);
        if state.looks >= 1.0 && state.looking.len() < LOOKS_IN_ROUND {
            state.looks -= 1.0;
            let part = state.unseen.pop_front().unwrap_or_else(|| {
                let next = state.part % parts;
                state.part = next + 1;
                next
            });
            let drv = Arc::clone(&drv);
            state.looking.spawn(async move {
                match drv.changed_settings(part).await {
                    Ok(changes) => Found::Changed(changes),
                    Err(error) if is_timeout_error(&error) => Found::Unseen(part),
                    Err(_) => Found::Nothing,
                }
            });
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
}
