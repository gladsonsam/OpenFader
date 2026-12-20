//! XR18 sidechain audition. The firmware's /-stat/keysolo enumeration is
//! OFF, G01..G16, D01..D16, DB1..DB6, DLR. It is a single monitor selector,
//! independent of the channel solo bank. Never restore an earlier selection.
use super::*;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use std::{
    sync::{atomic::Ordering, Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

pub(super) const ADDRESS: &str = "/-stat/keysolo";
const TIMEOUT: Duration = Duration::from_millis(350);
const FRESH: Duration = Duration::from_secs(5);

fn decode(message: &OscMessage) -> Option<u8> {
    match message.args.as_slice() {
        [OscType::Int(value @ 0..=39)] if message.addr == ADDRESS => Some(*value as u8),
        _ => None,
    }
}

struct Owner {
    writer: String,
    epoch: u64,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    enabled: bool,
    generation: u64,
    revision: u64,
    selected: Option<u8>,
    observed: Option<Instant>,
    pending: bool,
    owner: Option<Owner>,
    received: Arc<tokio::sync::Notify>,
}

impl Cache {
    pub(super) fn new(generation: u64, enabled: bool) -> Self {
        Self {
            generation,
            enabled,
            ..Self::default()
        }
    }

    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.observed = Some(Instant::now());
        self.selected = None;
        self.pending = false;
        self.owner = None;
        self.received.notify_waiters();
    }

    fn fresh(&self) -> bool {
        self.enabled
            && self.selected.is_some()
            && self.observed.is_some_and(|at| at.elapsed() <= FRESH)
    }

    fn owned_by(&self, writer: &str, epoch: u64) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|o| o.writer == writer && o.epoch == epoch && o.revision == self.revision)
    }

    fn control(&self, selector: u8) -> DestinationControl {
        let (target, target_label) = match selector {
            1..=32 => {
                let n = (selector - 1) % 16 + 1;
                (openfader_core::strip_key("ch", n.into()), format!("Ch {n}"))
            }
            33..=38 => {
                let n = selector - 32;
                (
                    openfader_core::strip_key("bus", n.into()),
                    format!("Bus {n}"),
                )
            }
            39 => ("main".into(), "Main LR".into()),
            _ => unreachable!("not a key listen processor"),
        };
        let (id, label) = if selector <= 16 {
            ("gate_key_listen", "Gate key")
        } else {
            ("comp_key_listen", "Compressor key")
        };
        // While in use, no other processor may replace this selection.
        let current = self
            .selected
            .filter(|&s| !self.pending && self.fresh() && (s == 0 || s == selector))
            .map(|s| DestinationValue {
                value: f32::from(s == selector),
                verified: true,
            });
        DestinationControl {
            active_when: None,
            read_only: false,
            revision: Some(self.revision),
            generation: Some(self.generation),
            preset: false,
            members: vec![target.clone()],
            target,
            target_label,
            target_name: None,
            send_slot: None,
            surface: "key_listen".into(),
            description: "Listen to the sidechain in the monitor mix.".into(),
            id: id.into(),
            label: label.into(),
            tap_tempo: false,
            gesture: None,
            choices: vec![
                DestinationChoice {
                    value: 0.0,
                    label: "Off".into(),
                },
                DestinationChoice {
                    value: 1.0,
                    label: "On".into(),
                },
            ],
            range: None,
            current,
        }
    }
}

pub(super) fn invalidate(cache: &StdMutex<Cache>, generation: u64) {
    let mut cache = cache.lock().unwrap();
    if cache.generation == generation {
        cache.invalidate();
    }
}

pub(super) fn record(cache: &StdMutex<Cache>, msg: &OscMessage, at: Instant, generation: u64) {
    if msg.addr != ADDRESS {
        return;
    }
    let mut c = cache.lock().unwrap();
    if !c.enabled || c.generation != generation || c.observed.is_some_and(|prev| at < prev) {
        return;
    }
    let selected = decode(msg);
    // An observation gap loses ownership even if the next value matches.
    if selected != c.selected
        || c.observed
            .is_some_and(|prev| at.duration_since(prev) > FRESH)
    {
        c.revision = c.revision.wrapping_add(1);
        c.owner = None;
    }
    c.selected = selected;
    c.observed = Some(at);
    c.received.notify_waiters();
}

struct Pending<'a>(&'a StdMutex<Cache>, u64);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut c = self.0.lock().unwrap();
        if c.generation == self.1 && c.pending {
            c.invalidate();
        }
    }
}

impl XAirDriver {
    pub(super) fn key_listen_controls(&self) -> Vec<DestinationControl> {
        let c = self.key_listen.lock().unwrap();
        if !c.enabled
            || !self.connected.load(Ordering::Acquire)
            || c.generation != self.connection_generation.load(Ordering::Acquire)
        {
            return vec![];
        }
        (1..=39).map(|selector| c.control(selector)).collect()
    }

    /// An explicit detach can arrive while the ON write is still in flight.
    /// Wait for its receipt, then offer only that same owner's current guard.
    pub async fn owned_key_listen(&self, writer: &str, epoch: u64) -> Option<DestinationControl> {
        let _lane = self.key_listen_write.lock().await;
        let c = self.key_listen.lock().unwrap();
        if c.pending || !c.fresh() || !c.owned_by(writer, epoch) {
            return None;
        }
        Some(c.control(c.selected.filter(|&s| s != 0)?))
    }

    // Drain previous notifications before asking for the selector. The
    // ordered receive task must reach the reply so an intervening change
    // and reversal cannot be hidden by a direct query completing first.
    async fn confirm_key_listen(
        &self,
        session: &OscSession,
        generation: u64,
        expected: u8,
    ) -> anyhow::Result<()> {
        let info = session.query_timeout(addrs::INFO, TIMEOUT).await?;
        anyhow::ensure!(
            osc::string_args(&info)
                .get(2)
                .is_some_and(|m| m.eq_ignore_ascii_case("XR18")),
            "Key listen mixer changed"
        );
        let (at, reply) = session.query_received_timeout(ADDRESS, TIMEOUT).await?;
        anyhow::ensure!(
            decode(&reply) == Some(expected),
            "Key listen selection changed"
        );
        let received = self.key_listen.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                {
                    let c = self.key_listen.lock().unwrap();
                    anyhow::ensure!(c.generation == generation, "Key listen session changed");
                    if c.observed.is_some_and(|t| t >= at) {
                        anyhow::ensure!(
                            c.selected == Some(expected),
                            "Key listen selection changed"
                        );
                        return Ok(());
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Key listen readback incomplete"))?
    }

    pub async fn set_key_listen_checked(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let _lane = self.key_listen_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let valid = || {
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        anyhow::ensure!(
            !writer.is_empty()
                && valid()
                && matches!(value, 0.0 | 1.0)
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value != value),
            "Key listen unavailable"
        );
        let selector =
            self.key_listen_controls()
                .iter()
                .position(|r| r == row)
                .ok_or_else(|| anyhow::anyhow!("Key listen selection changed"))? as u8
                + 1;
        let (before, after) = if value == 1.0 {
            (0, selector)
        } else {
            (selector, 0)
        };
        let admit = |c: &Cache, pending: bool| -> anyhow::Result<()> {
            anyhow::ensure!(
                c.generation == generation
                    && Some(generation) == row.generation
                    && Some(c.revision) == row.revision
                    && c.fresh()
                    && c.pending == pending
                    && c.selected == Some(before),
                "Key listen selection changed"
            );
            anyhow::ensure!(
                before == 0 || c.owned_by(writer, epoch),
                "Key listen belongs to another session"
            );
            Ok(())
        };
        admit(&self.key_listen.lock().unwrap(), false)?;
        let session = self.session().await?.as_ref().unwrap().clone();
        self.confirm_key_listen(&session, generation, before)
            .await?;
        let guard = self.session().await?;
        anyhow::ensure!(
            valid() && guard.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)),
            "Key listen access or session changed"
        );
        {
            let mut c = self.key_listen.lock().unwrap();
            admit(&c, false)?;
            c.pending = true;
        }
        let _pending = Pending(&self.key_listen, generation);
        session
            .send_checked(ADDRESS, vec![OscType::Int(after.into())], &|| {
                anyhow::ensure!(valid(), "Key listen access or session changed");
                admit(&self.key_listen.lock().unwrap(), true)
            })
            .await?;
        drop(guard);
        self.confirm_key_listen(&session, generation, after)
            .await
            .map_err(|e| anyhow::anyhow!("Key listen result uncertain. {e}"))?;
        anyhow::ensure!(
            valid(),
            "Key listen access or session changed. Result uncertain."
        );
        let mut c = self.key_listen.lock().unwrap();
        anyhow::ensure!(
            c.generation == generation
                && c.pending
                && c.fresh()
                && c.selected == Some(after)
                && row.revision.map(|r| r.wrapping_add(1)) == Some(c.revision),
            "Key listen changed during readback. Result uncertain."
        );
        c.pending = false;
        c.owner = (after != 0).then(|| Owner {
            writer: writer.into(),
            epoch,
            revision: c.revision,
        });
        Ok(c.control(selector))
    }
}
