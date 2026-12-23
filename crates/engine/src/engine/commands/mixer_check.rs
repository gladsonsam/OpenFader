//! Runs the read-only check of the connected mixer beside the session in use.
use super::*;
use crate::{mixer_check, protocol::MixerCheckResult};
use anyhow::Context;

/// Set while a check runs. True asks it to stop.
pub(crate) type RunningCheck = std::sync::Mutex<Option<Arc<AtomicBool>>>;

impl Engine {
    pub(super) fn apply_mixer_check(&self, run: bool, writer: &str) -> Option<Event> {
        let error = self.start_or_stop_check(run, writer).err()?;
        Some(ended(failed(&error)))
    }

    fn start_or_stop_check(&self, run: bool, writer: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.policy_of(writer).role == Role::Admin,
            "Checking the mixer requires administrator access"
        );
        let mut running = self.mixer_check.lock().unwrap();
        if !run {
            if let Some(stop) = running.as_ref() {
                stop.store(true, Ordering::Release);
            }
            return Ok(());
        }
        anyhow::ensure!(running.is_none(), "A check is already running");
        let driver = self.active_driver();
        let link = self.link.read().unwrap().clone();
        let drv = self.drv(&driver);
        anyhow::ensure!(drv.can_be_checked(), "This mixer cannot be checked yet");
        anyhow::ensure!(link.state == "connected", "Connect to the mixer first");
        let address = drv.dial_addr(&link.ip);
        let row = mixer_check::new_driver(&driver).context("Unknown mixer driver")?;
        let engine = self.me.get().cloned().context("Engine not started")?;
        let stop = Arc::new(AtomicBool::new(false));
        *running = Some(stop.clone());
        drop(running);

        // It can take minutes, so it must not hold up other commands.
        let writer = writer.to_string();
        tokio::spawn(async move {
            let running = Running(engine.clone());
            let tell = |event| {
                engine.upgrade().is_some_and(|engine| {
                    let there = engine.clients.read().unwrap().contains_key(&writer);
                    engine.unicast(&writer, event);
                    there
                })
            };
            let progress = |done, total| {
                let there = tell(Event::MixerCheck {
                    done,
                    total,
                    result: None,
                });
                there && !stop.load(Ordering::Acquire)
            };
            let result = match mixer_check::check(row, &address, &progress).await {
                Ok(result) => MixerCheckResult {
                    passed: result.passed,
                    summary: result.summary,
                    report: Some(result.report),
                },
                Err(error) => failed(&error),
            };
            // The next one may start as soon as the result is there.
            drop(running);
            tell(ended(result));
        });
        Ok(())
    }
}

fn failed(error: &anyhow::Error) -> MixerCheckResult {
    MixerCheckResult {
        passed: false,
        summary: format!("{error:#}"),
        report: None,
    }
}

fn ended(result: MixerCheckResult) -> Event {
    Event::MixerCheck {
        done: 0,
        total: 0,
        result: Some(result),
    }
}

/// Allows the next check, however this one ended.
struct Running(Weak<Engine>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(engine) = self.0.upgrade() {
            *engine.mixer_check.lock().unwrap() = None;
        }
    }
}
