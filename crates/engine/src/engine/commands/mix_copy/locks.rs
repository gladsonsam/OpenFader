//! Snapshot before the provider discovers linked participants. Only the
//! actual participants are compared, including their acquisition history.
use super::*;

#[derive(Clone)]
pub(in super::super) struct ReviewedLocks {
    started: Instant,
    acquisitions: HashMap<u16, u64>,
    active: HashSet<u16>,
}

impl ReviewedLocks {
    pub(in super::super) fn capture(engine: &Engine) -> Self {
        let started = Instant::now();
        // Acquisition updates the counter under the locks write guard.
        let locks = engine.locks.read().unwrap();
        let acquisitions = engine.lock_acquisitions.read().unwrap().clone();
        let now = Instant::now();
        let active = locks
            .iter()
            .filter_map(|(&ch, l)| (now < l.expires_at).then_some(ch))
            .collect();
        Self {
            started,
            acquisitions,
            active,
        }
    }

    // A control-path recovery can keep the same driver and epoch. Check
    // the original review, including the time spent discovering its peers.
    // Hold the same ordering as publish_link while comparing both states.
    pub(in super::super) fn monitor_link(&self, engine: &Engine) -> anyhow::Result<()> {
        let sync = engine.sync_state.lock().unwrap();
        anyhow::ensure!(
            engine.link.read().unwrap().state == "connected"
                && sync
                    .master_recovery
                    .as_ref()
                    .is_none_or(|m| self.started >= m.since),
            "Monitor connection changed. Review again."
        );
        Ok(())
    }

    pub(in super::super) fn check(
        &self,
        engine: &Engine,
        writer: &str,
        strip: StripId,
        key: &str,
    ) -> anyhow::Result<()> {
        let locks = engine.locks.read().unwrap();
        let acquisitions = engine.lock_acquisitions.read().unwrap();
        let ch = strip.0;
        let holder = locks.get(&ch).filter(|l| Instant::now() < l.expires_at);
        anyhow::ensure!(holder.is_none_or(|l| l.holder == writer), "{key} is locked");
        anyhow::ensure!(
            self.active.contains(&ch) == holder.is_some()
                && self.acquisitions.get(&ch) == acquisitions.get(&ch),
            "Lock changed on {key}. Review again."
        );
        Ok(())
    }
}
