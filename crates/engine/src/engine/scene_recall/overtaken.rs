//! The network can deliver an older step of a fade after the last one, also
//! after the reading that showed the last one. So the levels are read once
//! more when no step can be on its way any longer.
use super::*;

/// The least and the most time that a step can take to the mixer.
const LEAST: Duration = Duration::from_millis(300);
const MOST: Duration = Duration::from_secs(2);
/// Fader positions the mixer cannot tell apart.
pub(super) const APART: f32 = 0.0005;
/// The coarsest step it may round a level to.
const ROUNDED: f32 = 0.01;
/// How often a level goes out again.
const AGAIN: usize = 5;

/// The levels sent to one fader during a recall, and when each last left.
#[derive(Default)]
pub(super) struct Steps(Vec<(f32, Instant)>);

impl Steps {
    pub(super) fn sends(&mut self, value: f32) {
        let now = Instant::now();
        match self.0.iter_mut().find(|(step, _)| *step == value) {
            Some((_, at)) => *at = now,
            None => self.0.push((value, now)),
        }
    }

    /// When the last step to another level than this one left.
    pub(super) fn last_before(&self, target: f32) -> Option<Instant> {
        self.0
            .iter()
            .filter(|(step, _)| (step - target).abs() > APART)
            .map(|(_, at)| *at)
            .max()
    }

    /// Whether the fader is at another step than the last one. Any other level
    /// that differs was set by someone else.
    pub(super) fn is_older(&self, target: f32, now: f32) -> bool {
        let off = (now - target).abs();
        off > APART
            && self.0.iter().any(|(step, _)| {
                let near = (now - step).abs();
                near <= hands::SAME && near < off
            })
    }
}

/// Read these levels when no step that left at `last` or before can be on its
/// way any longer. The time follows from how long the answers take now, and
/// most recalls have spent it on their other settings.
pub(super) async fn read_after(
    driver: &dyn DynDriver,
    strips: &[u16],
    last: Instant,
    check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
) -> anyhow::Result<Vec<anyhow::Result<f32>>> {
    loop {
        check()?;
        let asked = Instant::now();
        let reads = strips.iter().map(|&strip| async move {
            let level = driver.get_fader(StripId(strip)).await;
            (level, asked.elapsed())
        });
        let reads = futures::future::join_all(reads).await;
        let slowest = reads.iter().map(|(_, took)| *took).max().unwrap_or_default();
        let safe = last + (slowest * 2).clamp(LEAST, MOST);
        if asked >= safe {
            return Ok(reads.into_iter().map(|(level, _)| level).collect());
        }
        tokio::time::sleep(safe.saturating_duration_since(Instant::now())).await;
    }
}

impl ScopedSceneFade<'_> {
    /// Send a level again whose fader an older step of this recall moved back.
    /// One that somebody else moved stays where it is.
    pub(super) async fn outlast_steps(&self, targets: &[(u16, f32)]) -> anyhow::Result<()> {
        if !presses::sends_packets(self.driver.as_ref()) {
            return Ok(());
        }
        let levels = &self.presses.levels;
        let mut open: Vec<(u16, f32)> = Vec::new();
        let mut last: Option<Instant> = None;
        for &(strip, target) in targets {
            if let Some(at) = levels.last_before(strip, target) {
                open.push((strip, target));
                last = last.max(Some(at));
            }
        }
        let Some(last) = last else {
            return Ok(());
        };
        for round in 0..=AGAIN {
            let strips: Vec<u16> = open.iter().map(|(strip, _)| *strip).collect();
            let reads = read_after(self.driver.as_ref(), &strips, last, self.check).await?;
            let mut back = Vec::new();
            let mut silent = Vec::new();
            for ((strip, target), level) in open.into_iter().zip(reads) {
                match level {
                    Ok(now) if self.by_hand(strip) || !levels.is_older(strip, target, now) => {}
                    Ok(now) => back.push((strip, target, now)),
                    Err(error) if is_timeout_error(&error) => silent.push((strip, target)),
                    Err(error) => return Err(error),
                }
            }
            if back.is_empty() && silent.is_empty() {
                return Ok(());
            }
            if round == AGAIN {
                // A mixer that rounds can stay a little off. The look after
                // the recall names those that did not answer.
                let off = back.iter().find(|row| (row.1 - row.2).abs() > ROUNDED);
                anyhow::ensure!(
                    off.is_none(),
                    "The level of strip {} did not reach the mixer",
                    off.map_or(0, |row| usize::from(row.0) + 1)
                );
                return Ok(());
            }
            for &(strip, target, _) in &back {
                self.write(StripId(strip), "fader", ParamValue::Float(target))
                    .await?;
            }
            open = silent;
            open.extend(back.into_iter().map(|(strip, target, _)| (strip, target)));
        }
        Ok(())
    }
}
