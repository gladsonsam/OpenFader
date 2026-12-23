//! Shared monitoring. One complete Csolo reply renews every setting.
//! All admission and confirmation checks use the same ordered receiver.
use super::*;
use anyhow::Context;
use openfader_core::{
    destinations::{DestinationChoice, DestinationControl, DestinationRange, DestinationValue},
    shared_controls::{MonitorPage, Part},
};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
mod domain;
pub use domain::SOURCE;
use domain::{ADDRS, CHOICES, IDS, LABELS};

pub(super) const PARENT: &str = "/config/solo";
const TIMEOUT: Duration = Duration::from_millis(350);
const FRESH: Duration = Duration::from_secs(5);
type Bank = [f32; 10];

#[derive(Default)]
pub(super) struct Cache {
    generation: u64,
    revision: u64,
    values: Option<Bank>,
    full_at: Option<Instant>,
    pending: bool,
    received: Arc<tokio::sync::Notify>,
}

impl Cache {
    fn fresh(&self) -> Option<Bank> {
        self.values
            .filter(|_| self.full_at.is_some_and(|at| at.elapsed() <= FRESH))
    }

    fn invalidate(&mut self) {
        self.values = None;
        self.full_at = None;
        self.revision = self.revision.wrapping_add(1);
        self.received.notify_waiters();
    }

    fn record(&mut self, at: Instant, msg: &OscMessage) {
        if msg.addr == PARENT {
            let Some(values) = domain::bank(msg) else {
                return self.invalidate();
            };
            if self.values != Some(values)
                || self.full_at.is_some_and(|t| at.duration_since(t) > FRESH)
            {
                self.revision = self.revision.wrapping_add(1);
            }
            self.values = Some(values);
            self.full_at = Some(at);
            self.received.notify_waiters();
        } else if let Some(index) = ADDRS.iter().position(|a| *a == msg.addr) {
            let Some(value) = domain::leaf(index, msg) else {
                return self.invalidate();
            };
            if let Some(values) = &mut self.values {
                if values[index] != value {
                    values[index] = value;
                    self.revision = self.revision.wrapping_add(1);
                }
            }
        }
    }

    fn controls(&self, model: &models::ModelFacts) -> Vec<DestinationControl> {
        let bank = self.fresh().filter(|_| !self.pending);
        let current = bank.map(|v| v[domain::SOURCE_INDEX]);
        (0..IDS.len())
            .map(|i| DestinationControl {
                active_when: None,
                read_only: false,
                revision: Some(self.revision),
                generation: Some(self.generation),
                preset: false,
                members: vec![],
                target: "monitor".into(),
                target_label: "Monitor".into(),
                target_name: None,
                send_slot: None,
                surface: "output_monitor".into(),
                description: "Changes the shared mixer monitor settings.".into(),
                id: IDS[i].into(),
                label: LABELS[i].into(),
                tap_tempo: false,
                switch: None,
                gesture: None,
                // A missing source stays listed only while the mixer uses it.
                choices: CHOICES[i]
                    .iter()
                    .filter(|c| {
                        i != domain::SOURCE_INDEX
                            || !source_missing(model, c.value)
                            || current == Some(c.value)
                    })
                    .cloned()
                    .collect(),
                range: domain::range(i),
                current: bank.map(|v| DestinationValue {
                    value: v[i],
                    verified: true,
                }),
            })
            .collect()
    }
}

/// The monitor is all that this mixer lets a client set. Its ranges list every
/// position with its label.
pub fn monitor_page() -> MonitorPage {
    MonitorPage {
        monitor: vec![Part {
            surface: "output_monitor".into(),
            ..Part::new("monitor", &[])
        }],
        ..Default::default()
    }
}

/// Monitor sources without a connector on this model.
pub fn source_missing(model: &models::ModelFacts, value: f32) -> bool {
    value == domain::AUX && !model.aux_input() || value == domain::USB && !model.usb_audio()
}

struct Pending<'a>(&'a XAirDriver, u64);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut state = self.0.monitor_settings.lock().unwrap();
        if state.generation == self.1 && state.pending {
            state.pending = false;
            state.invalidate();
        }
    }
}

struct Readback<'a> {
    driver: &'a XAirDriver,
    session: Arc<OscSession>,
    generation: u64,
    check: &'a (dyn Fn() -> bool + Send + Sync),
}

impl Readback<'_> {
    fn authorize(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.driver.connected.load(Ordering::Acquire)
                && self.driver.known_model()
                && self.driver.connection_generation.load(Ordering::Acquire) == self.generation
                && (self.check)(),
            "Monitor access or session changed"
        );
        Ok(())
    }

    async fn observe(&self) -> anyhow::Result<(Bank, u64)> {
        self.authorize()?;
        let (at, msg) = self.session.query_received_timeout(PARENT, TIMEOUT).await?;
        let values = domain::bank(&msg).ok_or_else(|| anyhow::anyhow!("Invalid monitor bank"))?;
        let received = self
            .driver
            .monitor_settings
            .lock()
            .unwrap()
            .received
            .clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                self.authorize()?;
                {
                    let state = self.driver.monitor_settings.lock().unwrap();
                    anyhow::ensure!(
                        state.generation == self.generation,
                        "Monitor session changed"
                    );
                    if state.full_at.is_some_and(|t| t >= at) {
                        anyhow::ensure!(
                            state.fresh() == Some(values),
                            "Monitor changed during readback"
                        );
                        return Ok((values, state.revision));
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Incomplete monitor observation"))?
    }

    /// Cross-check the selected leaf (or every leaf for a scene) against
    /// two complete banks, detecting intervening changes and reversals.
    async fn capture(&self, selected: Option<usize>) -> anyhow::Result<(Bank, u64)> {
        let before = self.observe().await?;
        let leaves: Vec<_> = (0..ADDRS.len())
            .filter(|i| selected.is_none_or(|index| index == *i))
            .collect();
        let replies = futures::future::try_join_all(
            leaves
                .iter()
                .map(|&i| self.session.query_timeout(ADDRS[i], TIMEOUT)),
        )
        .await?;
        self.authorize()?;
        for (i, msg) in leaves.into_iter().zip(replies) {
            anyhow::ensure!(
                domain::leaf(i, &msg) == Some(before.0[i]),
                "Monitor {} changed",
                IDS[i]
            );
        }
        anyhow::ensure!(
            self.observe().await? == before,
            "Monitor changed during capture"
        );
        Ok(before)
    }

    async fn confirm(
        &self,
        index: usize,
        before: (Bank, u64),
        desired: (Bank, u64),
    ) -> anyhow::Result<()> {
        // A Csolo reply can still reflect the untouched bank just after a
        // leaf write. Wait for the new bank before comparing its leaf.
        // Only that exact previous revision is safe to observe again.
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let observed = self.observe().await?;
            if observed == desired {
                anyhow::ensure!(
                    self.capture(Some(index)).await? == desired,
                    "Monitor changed during confirmation"
                );
                return Ok(());
            }
            anyhow::ensure!(observed == before, "Monitor changed after dispatch");
        }
        anyhow::bail!("Monitor did not confirm the requested position")
    }

    fn matches(&self, state: &Cache, expected: (Bank, u64)) -> bool {
        state.generation == self.generation
            && state.revision == expected.1
            && state.fresh() == Some(expected.0)
    }
}

impl XAirDriver {
    pub(super) fn start_monitor_settings(&self, session: Arc<OscSession>, generation: u64) {
        *self.monitor_settings.lock().unwrap() = Cache {
            generation,
            ..Cache::default()
        };
        if !self.known_model() {
            return;
        }
        let cache = self.monitor_settings.clone();
        let active = self.connection_generation.clone();
        let mut updates = session.subscribe_received_updates();
        let task = tokio::spawn(async move {
            let _ = session.query_timeout(PARENT, TIMEOUT).await;
        });
        self.tasks.lock().unwrap().push(task);
        let task = tokio::spawn(async move {
            loop {
                let update = updates.recv().await;
                if active.load(Ordering::Acquire) != generation {
                    break;
                }
                if update
                    .as_ref()
                    .is_ok_and(|(_, msg)| !msg.addr.starts_with(PARENT))
                {
                    continue;
                }
                let mut state = cache.lock().unwrap();
                if state.generation != generation {
                    break;
                }
                match update {
                    Ok((at, msg)) => state.record(at, &msg),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => state.invalidate(),
                    Err(_) => break,
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
    }

    pub(super) fn monitor_setting_controls(&self) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let Some(model) = self
            .model_facts()
            .filter(|_| self.connected.load(Ordering::Acquire))
        else {
            return vec![];
        };
        let state = self.monitor_settings.lock().unwrap();
        if state.generation != generation {
            return vec![];
        }
        state.controls(model)
    }

    pub async fn read_monitor_snapshot(&self) -> anyhow::Result<Vec<DestinationControl>> {
        let _lane = self.monitor_settings_write.lock().await;
        let reader = Readback {
            driver: self,
            generation: self.connection_generation.load(Ordering::Acquire),
            session: self.session().await?.as_ref().unwrap().clone(),
            check: &|| true,
        };
        let captured = reader.capture(None).await?;
        reader.authorize()?;
        let state = self.monitor_settings.lock().unwrap();
        anyhow::ensure!(
            !state.pending && reader.matches(&state, captured),
            "Monitor snapshot changed"
        );
        let model = self.model_facts().context("Unknown mixer model")?;
        Ok(state.controls(model))
    }

    pub(super) async fn set_monitor_setting(
        &self,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        anyhow::ensure!(target == "monitor", "Unknown monitor target");
        let index = IDS
            .iter()
            .position(|s| *s == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown monitor setting"))?;
        let wire = domain::encode(index, value)
            .ok_or_else(|| anyhow::anyhow!("Unknown monitor position"))?;
        let model = self.model_facts().context("Unknown mixer model")?;
        anyhow::ensure!(
            index != domain::SOURCE_INDEX || !source_missing(model, value),
            "This mixer does not have that source"
        );
        let _lane = self.monitor_settings_write.lock().await;
        let reader = Readback {
            driver: self,
            generation: self.connection_generation.load(Ordering::Acquire),
            session: self.session().await?.as_ref().unwrap().clone(),
            check,
        };
        reader.authorize()?;
        anyhow::ensure!(
            snapshot.len() == IDS.len()
                && self.monitor_setting_controls() == snapshot
                && value != expected
                && snapshot[index]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Monitor settings changed. Reopen the control."
        );
        let before = reader.capture(Some(index)).await?;
        {
            let mut state = self.monitor_settings.lock().unwrap();
            anyhow::ensure!(
                !state.pending
                    && reader.matches(&state, before)
                    && snapshot == state.controls(model),
                "Monitor settings changed"
            );
            state.pending = true;
        }
        let _pending = Pending(self, reader.generation);
        reader
            .session
            .send_checked(ADDRS[index], vec![wire], &|| {
                reader.authorize()?;
                let state = self.monitor_settings.lock().unwrap();
                anyhow::ensure!(
                    state.pending && reader.matches(&state, before),
                    "Monitor changed before dispatch"
                );
                Ok(())
            })
            .await?;
        let mut after = before.0;
        after[index] = value;
        let desired = (after, before.1.wrapping_add(1));
        reader
            .confirm(index, before, desired)
            .await
            .map_err(|e| anyhow::anyhow!("Monitor result uncertain. {e}"))?;
        reader.authorize()?;
        let mut state = self.monitor_settings.lock().unwrap();
        anyhow::ensure!(
            state.pending && reader.matches(&state, desired),
            "Monitor result uncertain. Check the mixer."
        );
        state.pending = false;
        Ok(state.controls(model).swap_remove(index))
    }
}
