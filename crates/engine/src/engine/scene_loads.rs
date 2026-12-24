//! The OpenFader scenes that were recalled, for the markers of a recording.
use openfader_core::snapshot_history::ObservedAt;
use std::collections::VecDeque;
use std::sync::Mutex;
use tokio::sync::watch;

const KEPT: usize = 256;

/// One recall that reached the mixer completely.
#[derive(Clone, Debug)]
pub struct SceneLoad {
    /// Counts from 1 in this process.
    pub sequence: u64,
    pub name: String,
    pub started_at: ObservedAt,
}

pub(super) struct SceneLoads {
    kept: Mutex<VecDeque<SceneLoad>>,
    last: watch::Sender<u64>,
}

impl Default for SceneLoads {
    fn default() -> Self {
        Self {
            kept: Mutex::default(),
            last: watch::channel(0).0,
        }
    }
}

/// The time a recall begins.
pub(super) fn now() -> ObservedAt {
    let mut now = ObservedAt::now();
    now.clock_authority = "host_scene_recall; OS monotonic and host wall clock".into();
    now
}

impl super::Engine {
    pub(super) fn scene_loaded(&self, name: &str, started_at: ObservedAt) {
        let mut kept = self.scene_loads.kept.lock().unwrap();
        let sequence = kept.back().map_or(0, |load| load.sequence) + 1;
        if kept.len() == KEPT {
            kept.pop_front();
        }
        kept.push_back(SceneLoad {
            sequence,
            name: name.into(),
            started_at,
        });
        self.scene_loads.last.send_replace(sequence);
    }
    /// The confirmed recalls after this one, oldest first.
    pub fn scene_loads_after(&self, sequence: u64) -> Vec<SceneLoad> {
        let kept = self.scene_loads.kept.lock().unwrap();
        kept.iter()
            .filter(|load| load.sequence > sequence)
            .cloned()
            .collect()
    }
    /// The sequence of the latest recall. It only says when to read.
    pub fn subscribe_scene_loads(&self) -> watch::Receiver<u64> {
        self.scene_loads.last.subscribe()
    }
}
