//! Shared Automix controls. XR18 firmware 1.20 exposes two ordered X/Y
//! pairs. A direct leaf write must leave all three other switches intact.
use super::*;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

pub(super) const PARENTS: [&str; 2] = ["/config/amixenable", "/config/amixlock"];
const LEAVES: [&str; 4] = [
    "/config/amixenable/X",
    "/config/amixenable/Y",
    "/config/amixlock/X",
    "/config/amixlock/Y",
];
const IDS: [&str; 4] = ["enable_x", "enable_y", "lock_x", "lock_y"];
const TIMEOUT: Duration = Duration::from_millis(350);
const FRESH: Duration = Duration::from_secs(5);
type Bank = [bool; 4];
type Observation = (Bank, u64);

fn pair(msg: &OscMessage) -> Option<[bool; 2]> {
    match msg.args.as_slice() {
        [OscType::Int(x @ 0..=1), OscType::Int(y @ 0..=1)] => Some([*x == 1, *y == 1]),
        _ => None,
    }
}
fn leaf(msg: &OscMessage) -> Option<bool> {
    match msg.args.as_slice() {
        [OscType::Int(v @ 0..=1)] => Some(*v == 1),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Cache {
    generation: u64,
    revision: u64,
    values: Bank,
    full_at: [Option<Instant>; 2],
    pending: bool,
    received: Arc<tokio::sync::Notify>,
}

impl Cache {
    fn fresh(&self) -> Option<Observation> {
        self.full_at
            .iter()
            .all(|at| at.is_some_and(|t| t.elapsed() <= FRESH))
            .then_some((self.values, self.revision))
    }

    fn invalidate(&mut self) {
        self.full_at.fill(None);
        self.revision = self.revision.wrapping_add(1);
        self.received.notify_waiters();
    }

    // One socket-ordered stream includes replies, echoes and peer edits.
    // Keep tracking transitions while pending, including changes reverted
    // before our next explicit read.
    fn record(&mut self, at: Instant, msg: &OscMessage) {
        if let Some(i) = PARENTS.iter().position(|addr| *addr == msg.addr) {
            let Some(values) = pair(msg) else {
                return self.invalidate();
            };
            let range = (2 * i)..(2 * i + 2);
            if self.full_at[i].is_none_or(|t| at.duration_since(t) > FRESH)
                || self.values[range.clone()] != values
            {
                self.revision = self.revision.wrapping_add(1);
            }
            self.values[range].copy_from_slice(&values);
            self.full_at[i] = Some(at);
            self.received.notify_waiters();
        } else if let Some(i) = LEAVES.iter().position(|addr| *addr == msg.addr) {
            let Some(value) = leaf(msg) else {
                return self.invalidate();
            };
            if self.values[i] != value {
                self.revision = self.revision.wrapping_add(1);
                self.values[i] = value;
            }
        }
    }

    fn controls(&self) -> Vec<DestinationControl> {
        // A group's membership can change from another client. Protect
        // every eligible input for these shared mixer-wide switches.
        let Some(members) = XAIR_TOPOLOGY
            .iter()
            .filter(|family| family.kind == openfader_core::StripKind::In)
            .flat_map(|family| family.first..family.end())
            .map(|ch| openfader_core::strip_key_for_index(&XAIR_TOPOLOGY, ch))
            .collect::<Option<Vec<_>>>()
            .filter(|keys| !keys.is_empty())
        else {
            return Vec::new();
        };
        let current = self.fresh().filter(|_| !self.pending);
        IDS.iter()
            .enumerate()
            .map(|(i, id)| DestinationControl {
                active_when: None,
                read_only: false,
                revision: Some(self.revision),
                generation: Some(self.generation),
                preset: false,
                members: members.clone(),
                target: "automix".into(),
                target_label: "Automix".into(),
                target_name: None,
                send_slot: None,
                surface: "automix_settings".into(),
                description: "Changes a shared mixer automix group.".into(),
                id: (*id).into(),
                label: ["Enable X", "Enable Y", "Lock X", "Lock Y"][i].into(),
                tap_tempo: false,
                switch: None,
                gesture: None,
                choices: ["Off", "On"]
                    .iter()
                    .enumerate()
                    .map(|(i, label)| DestinationChoice {
                        value: i as f32,
                        label: (*label).into(),
                    })
                    .collect(),
                range: None,
                current: current.map(|(values, _)| DestinationValue {
                    value: f32::from(values[i]),
                    verified: true,
                }),
            })
            .collect()
    }
}

struct Pending<'a>(&'a XAirDriver, u64);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut state = self.0.automix_settings.lock().unwrap();
        if state.generation == self.1 && state.pending {
            state.pending = false;
            state.invalidate();
        }
    }
}

struct Readback<'a> {
    driver: &'a XAirDriver,
    generation: u64,
    session: Arc<OscSession>,
    check: &'a (dyn Fn() -> bool + Send + Sync),
}

impl Readback<'_> {
    fn authorize(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.driver.known_model()
                && self.driver.connected.load(Ordering::Acquire)
                && self.driver.connection_generation.load(Ordering::Acquire) == self.generation
                && (self.check)(),
            "Automix access or session changed"
        );
        Ok(())
    }

    async fn observe(&self) -> anyhow::Result<Observation> {
        self.authorize()?;
        let mut values = [false; 4];
        let mut observed = [Instant::now(); 2];
        for (i, addr) in PARENTS.iter().enumerate() {
            let (at, msg) = self.session.query_received_timeout(addr, TIMEOUT).await?;
            let pair = pair(&msg).ok_or_else(|| anyhow::anyhow!("Invalid automix bank"))?;
            values[(2 * i)..(2 * i + 2)].copy_from_slice(&pair);
            observed[i] = at;
        }
        let state = &self.driver.automix_settings;
        let received = state.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                self.authorize()?;
                {
                    let cache = state.lock().unwrap();
                    anyhow::ensure!(
                        cache.generation == self.generation,
                        "Automix session changed"
                    );
                    if cache
                        .full_at
                        .iter()
                        .zip(observed)
                        .all(|(at, t)| at.is_some_and(|v| v >= t))
                    {
                        let current = cache
                            .fresh()
                            .filter(|s| s.0 == values)
                            .ok_or_else(|| anyhow::anyhow!("Automix changed during readback"))?;
                        return Ok(current);
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Incomplete automix observation"))?
    }

    async fn capture(&self) -> anyhow::Result<Observation> {
        let before = self.observe().await?;
        for (i, addr) in LEAVES.iter().enumerate() {
            self.authorize()?;
            let msg = self.session.query_timeout(addr, TIMEOUT).await?;
            anyhow::ensure!(
                leaf(&msg) == Some(before.0[i]),
                "Automix {} changed",
                IDS[i]
            );
        }
        anyhow::ensure!(
            self.observe().await? == before,
            "Automix changed during capture"
        );
        Ok(before)
    }

    async fn confirm(&self, before: Observation, desired: Observation) -> anyhow::Result<()> {
        // Allow delayed application only at the unchanged starting revision.
        // Never retry a write or excuse a sibling change or an ABA.
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let current = self.observe().await?;
            if current == desired {
                anyhow::ensure!(
                    self.capture().await? == desired,
                    "Automix changed during confirmation"
                );
                return Ok(());
            }
            anyhow::ensure!(current == before, "Automix changed after dispatch");
        }
        anyhow::bail!("Automix readback did not match")
    }
}

impl XAirDriver {
    pub(super) fn start_automix_settings(&self, session: Arc<OscSession>, generation: u64) {
        let cache = self.automix_settings.clone();
        *cache.lock().unwrap() = Cache {
            generation,
            ..Cache::default()
        };
        if !self.known_model() {
            return;
        }
        let mut rx = session.subscribe_received_updates();
        let active = self.connection_generation.clone();
        let since = self.receive_since.clone();
        let task = tokio::spawn(async move {
            loop {
                let event = rx.recv().await;
                if active.load(Ordering::Acquire) != generation {
                    break;
                }
                match event {
                    Ok((at, msg)) => {
                        if !msg.addr.starts_with("/config/amix") || at < *since.lock().unwrap() {
                            continue;
                        }
                        let mut state = cache.lock().unwrap();
                        if state.generation != generation {
                            break;
                        }
                        state.record(at, &msg);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let mut state = cache.lock().unwrap();
                        if state.generation != generation {
                            break;
                        }
                        state.invalidate();
                    }
                    Err(_) => break,
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        self.refresh_automix_settings(session, generation);
    }

    pub(super) fn refresh_automix_settings(&self, session: Arc<OscSession>, generation: u64) {
        if !self.known_model() {
            return;
        }
        {
            let mut state = self.automix_settings.lock().unwrap();
            if state.generation != generation {
                return;
            }
            state.invalidate();
        }
        let active = self.connection_generation.clone();
        let task = tokio::spawn(async move {
            for addr in PARENTS {
                if active.load(Ordering::Acquire) != generation {
                    break;
                }
                let _ = session.query_timeout(addr, TIMEOUT).await;
            }
        });
        self.tasks.lock().unwrap().push(task);
    }

    pub(super) fn automix_setting_controls(&self) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        if !self.known_model() || !self.connected.load(Ordering::Acquire) {
            return Vec::new();
        }
        let state = self.automix_settings.lock().unwrap();
        if state.generation != generation {
            return Vec::new();
        }
        state.controls()
    }

    pub(super) async fn read_automix_snapshot(&self) -> anyhow::Result<Bank> {
        let _lane = self.automix_settings_write.lock().await;
        let reader = Readback {
            driver: self,
            generation: self.connection_generation.load(Ordering::Acquire),
            session: self.session().await?.as_ref().unwrap().clone(),
            check: &|| true,
        };
        let captured = reader.capture().await?;
        reader.authorize()?;
        let state = self.automix_settings.lock().unwrap();
        anyhow::ensure!(
            !state.pending
                && state.generation == reader.generation
                && state.fresh() == Some(captured),
            "Automix snapshot changed"
        );
        Ok(captured.0)
    }

    pub(super) async fn set_automix_setting(
        &self,
        target: &str,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let index = IDS
            .iter()
            .position(|s| *s == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown automix setting"))?;
        anyhow::ensure!(
            target == "automix" && matches!(value, 0.0 | 1.0),
            "Invalid automix setting"
        );
        let _lane = self.automix_settings_write.lock().await;
        let reader = Readback {
            driver: self,
            generation: self.connection_generation.load(Ordering::Acquire),
            session: self.session().await?.as_ref().unwrap().clone(),
            check,
        };
        reader.authorize()?;
        anyhow::ensure!(
            snapshot.len() == IDS.len()
                && snapshot == self.automix_setting_controls()
                && snapshot[index]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Automix settings changed. Reopen the control."
        );
        let before = reader.capture().await?;
        {
            let mut state = self.automix_settings.lock().unwrap();
            anyhow::ensure!(
                !state.pending
                    && state.generation == reader.generation
                    && state.fresh() == Some(before)
                    && snapshot == state.controls(),
                "Automix changed before dispatch"
            );
            if expected == value {
                return Ok(snapshot[index].clone());
            }
            state.pending = true;
        }
        let _pending = Pending(self, reader.generation);
        reader
            .session
            .send_checked(LEAVES[index], vec![OscType::Int(value as i32)], &|| {
                reader.authorize()?;
                let state = self.automix_settings.lock().unwrap();
                anyhow::ensure!(
                    state.pending
                        && state.generation == reader.generation
                        && state.fresh() == Some(before),
                    "Automix changed before dispatch"
                );
                Ok(())
            })
            .await?;
        let mut desired = before.0;
        desired[index] = value == 1.;
        let after = (desired, before.1.wrapping_add(1));
        reader
            .confirm(before, after)
            .await
            .map_err(|e| anyhow::anyhow!("Automix result uncertain. {e}"))?;
        reader.authorize()?;
        let mut state = self.automix_settings.lock().unwrap();
        anyhow::ensure!(
            state.pending && state.generation == reader.generation && state.fresh() == Some(after),
            "Automix result uncertain. Check the mixer."
        );
        state.pending = false;
        Ok(state.controls().swap_remove(index))
    }
}
