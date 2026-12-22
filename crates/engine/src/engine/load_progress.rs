//! Progress of the first load of a mixer, counted from its real read list.
use super::poll_reads::initial_load_priority;
use super::*;

const STAGES: [&str; 6] = ["levels", "mutes", "names", "inputs", "eq", "processing"];
/// Often enough for a smooth bar, without a frame per reply.
const INTERVAL: Duration = Duration::from_millis(50);

pub(super) struct LoadProgress {
    done: [usize; STAGES.len()],
    total: [usize; STAGES.len()],
    sent: Option<(Instant, usize)>,
}

impl LoadProgress {
    pub(super) fn new<'a>(ids: impl Iterator<Item = &'a str>, inputs: &[&str]) -> Self {
        let mut total = [0; STAGES.len()];
        for id in ids {
            total[Self::stage(id, inputs)] += 1;
        }
        Self {
            done: [0; STAGES.len()],
            total,
            sent: None,
        }
    }

    pub(super) fn stage(id: &str, inputs: &[&str]) -> usize {
        // Source and preamp values follow the names, see `load_reads`.
        if inputs.contains(&id) {
            3
        } else {
            usize::from(initial_load_priority(id))
        }
    }

    pub(super) fn settled(&mut self, stage: usize) {
        self.done[stage] = (self.done[stage] + 1).min(self.total[stage]);
    }

    /// The next event, or `None` when it is too soon for another one.
    pub(super) fn event(&mut self, epoch: u64, end: Option<usize>) -> Option<Event> {
        let current = (0..STAGES.len()).find(|&i| self.done[i] < self.total[i]);
        let stage = current.unwrap_or(STAGES.len() - 1);
        if end.is_none()
            && self
                .sent
                .is_some_and(|(at, last)| last == stage && at.elapsed() < INTERVAL)
        {
            return None;
        }
        self.sent = Some((Instant::now(), stage));
        Some(Event::LoadProgress {
            epoch,
            stage: if end.is_some() { "done" } else { STAGES[stage] }.into(),
            stage_done: self.done[stage],
            stage_total: self.total[stage],
            done: self.done.iter().sum(),
            total: self.total.iter().sum(),
            missing: end.unwrap_or(0),
        })
    }
}

impl Engine {
    /// A step before the mixer's layout is known.
    pub(super) fn announce_connecting(&self, stage: &str) {
        self.broadcast(Event::LoadProgress {
            epoch: self.connection_generation(),
            stage: stage.into(),
            stage_done: 0,
            stage_total: 0,
            done: 0,
            total: 0,
            missing: 0,
        });
    }
}
