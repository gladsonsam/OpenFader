//! XR18 exclusive audition. The bank is shared, so an operator may replace
//! only their own continuously observed switch. Never issue a global clear.

use super::*;
use openfader_core::{
    destinations::{DestinationChoice, DestinationControl, DestinationValue},
    strip_key_for_index,
};
use std::{
    sync::{atomic::Ordering, Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

mod manual;
use super::target_solo::{MAPPED, SIZE};
const SOURCES: usize = 21; // Inputs, stereo Aux, then four stereo FX returns.
pub(super) const FRESH: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_millis(350);
const SURFACE: &str = "exclusive_solo";

fn strip(index: usize) -> Option<StripId> {
    super::monitor::solo_strip(index, addrs::XAirModel::Xr18).map(StripId)
}

fn key(index: usize) -> Option<String> {
    strip_key_for_index(&XAIR_TOPOLOGY, strip(index)?.0 as usize)
}

pub(super) fn decode_bank(msg: &OscMessage) -> Option<u64> {
    if msg.addr != addrs::SOLO_SW || msg.args.len() != SIZE {
        return None;
    }
    let mut bank = 0;
    for (i, arg) in msg.args.iter().enumerate() {
        bank |= u64::from(super::monitor::solo_value(Some(arg), i).ok()?) << i;
    }
    Some(bank)
}

struct Owner {
    writer: String,
    epoch: u64,
    bank: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    generation: u64,
    revision: u64,
    bank: Option<u64>,
    manual: super::target_solo::State,
    full_at: Option<Instant>,
    key_at: Option<Instant>,
    key_idle: bool,
    pending: u64,
    owner: Option<Owner>,
    received: Arc<tokio::sync::Notify>,
}

impl Cache {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            generation,
            ..Self::default()
        }
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.owner = None;
    }

    fn invalidate(&mut self) {
        self.changed();
        self.manual.changed(MAPPED);
        self.bank = None;
        self.full_at = None;
        self.key_at = None;
        self.key_idle = false;
        self.pending = 0;
        self.received.notify_waiters();
    }

    fn fresh(&self) -> bool {
        self.key_idle
            && self.key_at.is_some_and(|t| t.elapsed() <= FRESH)
            && self.full_at.is_some_and(|t| t.elapsed() <= FRESH)
    }

    fn control(&self, index: usize) -> Option<DestinationControl> {
        let target = key(index)?;
        let mut members = vec![target.clone()];
        if let Some(owner) = &self.owner {
            let other = key(owner.bank.trailing_zeros() as usize)?;
            if other != target {
                members.push(other);
            }
        }
        let current = self
            .bank
            .filter(|&bank| {
                self.pending == 0
                    && self.fresh()
                    && (bank == 0 || self.owner.as_ref().is_some_and(|owner| owner.bank == bank))
            })
            .map(|bank| DestinationValue {
                value: f32::from(bank == 1 << index),
                verified: true,
            });
        Some(DestinationControl {
            active_when: None,
            read_only: false,
            target_label: target.clone(),
            target,
            members,
            revision: Some(self.revision),
            generation: Some(self.generation),
            target_name: None,
            preset: false,
            send_slot: None,
            surface: SURFACE.into(),
            id: SURFACE.into(),
            label: "Exclusive solo".into(),
            description: "Replace your last solo. Other operators’ solos block this action.".into(),
            choices: vec![
                DestinationChoice {
                    value: 0.,
                    label: "Off".into(),
                },
                DestinationChoice {
                    value: 1.,
                    label: "On".into(),
                },
            ],
            gesture: None,
            tap_tempo: false,
            range: None,
            current,
        })
    }
}

pub(super) fn invalidate(cache: &StdMutex<Cache>, generation: u64) {
    let mut c = cache.lock().unwrap();
    if c.generation == generation {
        c.invalidate();
    }
}

/// Observe query replies and unsolicited transitions in receive order.
/// Losing the bank, key selector or link identity retires any claim.
pub(super) fn record(cache: &StdMutex<Cache>, msg: &OscMessage, at: Instant, generation: u64) {
    let addr = msg.addr.as_str();
    if !addr.starts_with(addrs::SOLO_SW)
        && addr != key_listen::ADDRESS
        && !addr.starts_with("/config/chlink")
        && !addr.starts_with("/config/buslink")
    {
        return;
    }
    let mut c = cache.lock().unwrap();
    if c.generation != generation {
        return;
    }
    if addr.starts_with("/config/chlink") || addr.starts_with("/config/buslink") {
        c.manual.record_link(msg, at);
        if addr.starts_with("/config/buslink") {
            return;
        }
        let affected = c.pending | c.owner.as_ref().map_or(0, |owner| owner.bank);
        let conflict = |(pair, linked): (usize, bool)| linked && affected & (3 << (pair * 2)) != 0;
        let changed = if let Some(flags) = assignments::channel_links(msg) {
            flags.into_iter().enumerate().any(conflict)
        } else {
            assignments::parse_channel_link(msg).is_none_or(conflict)
        };
        if affected != 0 && changed {
            c.invalidate();
        }
        return;
    }
    if addr == key_listen::ADDRESS {
        let idle = matches!(msg.args.as_slice(), [OscType::Int(0)]);
        if idle != c.key_idle || c.key_at.is_some_and(|t| at.duration_since(t) > FRESH) {
            c.changed();
            c.manual.changed(MAPPED);
        }
        c.key_idle = idle;
        c.key_at = Some(at);
    } else if addr == addrs::SOLO_SW {
        let Some(bank) = decode_bank(msg) else {
            return c.invalidate();
        };
        let gap = c.full_at.is_some_and(|t| at.duration_since(t) > FRESH);
        if c.bank != Some(bank) || gap {
            let changed = if gap {
                MAPPED
            } else {
                c.bank.map_or(MAPPED, |prior| prior ^ bank)
            };
            c.manual.changed(changed);
            c.changed();
        }
        c.full_at = Some(at);
        c.bank = Some(bank);
    } else {
        let index = addr
            .strip_prefix("/-stat/solosw/")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| (1..=SIZE).contains(i));
        let (Some(bank), Some(number), [OscType::Int(on @ 0..=1)]) =
            (c.bank, index, msg.args.as_slice())
        else {
            return c.invalidate();
        };
        let mask = 1u64 << (number - 1);
        let updated = if *on == 1 { bank | mask } else { bank & !mask };
        // Even an explicit second ON of our bit can be a new operator.
        if updated != bank || (c.owner.is_some() && bank == mask) || c.manual.claimed(mask) {
            c.manual.changed(mask);
            c.changed();
        }
        c.bank = Some(updated);
    }
    c.received.notify_waiters();
}

struct Pending<'a>(&'a StdMutex<Cache>, u64);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut c = self.0.lock().unwrap();
        if c.generation == self.1 && c.pending != 0 {
            c.invalidate();
        }
    }
}

struct Audition<'a> {
    driver: &'a XAirDriver,
    session: Arc<OscSession>,
    generation: u64,
    mask: u64,
    check: &'a (dyn Fn() -> bool + Send + Sync),
}

impl Audition<'_> {
    fn admit(&self, bank: u64, revision: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.driver.connected.load(Ordering::Acquire)
                && self.driver.has_xr18_profile()
                && self.driver.connection_generation.load(Ordering::Acquire) == self.generation
                && (self.check)(),
            "Solo access or session changed"
        );
        for index in (0..SOURCES).filter(|i| self.mask & (1 << i) != 0) {
            let member = strip(index).ok_or_else(|| anyhow::anyhow!("Unknown Solo strip"))?;
            anyhow::ensure!(
                self.driver.stereo_control_members(member, "solo")? == [member],
                "Solo input pairing changed"
            );
        }
        let c = self.driver.exclusive_solo.lock().unwrap();
        anyhow::ensure!(
            c.generation == self.generation
                && c.revision == revision
                && c.pending == self.mask
                && c.bank == Some(bank)
                && c.fresh(),
            "Solo bank or key listen changed"
        );
        Ok(())
    }

    async fn verify(&self, bank: u64, revision: u64) -> anyhow::Result<()> {
        for _ in 0..2 {
            anyhow::ensure!(
                self.driver
                    .observe_solo_bank(&self.session, self.generation, self.mask)
                    .await?
                    == bank,
                "Solo bank changed"
            );
            self.admit(bank, revision)?;
        }
        Ok(())
    }

    async fn change(&self, before: u64, after: u64, revision: u64) -> anyhow::Result<()> {
        // Exactly one transition per write, including a stereo return.
        let delta = before ^ after;
        anyhow::ensure!(
            delta.is_power_of_two() && delta & self.mask == delta,
            "Unknown Solo transition"
        );
        let addr = format!("{}/{:02}", addrs::SOLO_SW, delta.trailing_zeros() + 1);
        self.session
            .send_checked(&addr, vec![OscType::Int(i32::from(after != 0))], &|| {
                self.admit(before, revision)
            })
            .await?;
        self.verify(after, revision.wrapping_add(1)).await
    }
}

impl XAirDriver {
    /// Wait for the ordered receiver to pass our query. A direct reply
    /// alone could miss a queued change and reversal by another client.
    async fn observe_solo_bank(
        &self,
        session: &OscSession,
        generation: u64,
        pending: u64,
    ) -> anyhow::Result<u64> {
        let key = session.query_timeout(key_listen::ADDRESS, TIMEOUT).await?;
        anyhow::ensure!(
            key.addr == key_listen::ADDRESS && matches!(key.args.as_slice(), [OscType::Int(0)]),
            "Key listen is in use or unavailable"
        );
        let (at, reply) = session
            .query_received_timeout(addrs::SOLO_SW, TIMEOUT)
            .await?;
        let bank = decode_bank(&reply).ok_or_else(|| anyhow::anyhow!("Invalid Solo bank"))?;
        let received = self.exclusive_solo.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                {
                    let c = self.exclusive_solo.lock().unwrap();
                    anyhow::ensure!(
                        c.generation == generation && c.pending == pending,
                        "Solo session changed"
                    );
                    if c.full_at.is_some_and(|t| t >= at) {
                        anyhow::ensure!(
                            c.bank == Some(bank) && c.fresh(),
                            "Solo bank or key listen changed"
                        );
                        return Ok(bank);
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Incomplete Solo observation"))?
    }

    pub(super) fn exclusive_solo_controls(&self) -> Vec<DestinationControl> {
        let c = self.exclusive_solo.lock().unwrap();
        if !self.connected.load(Ordering::Acquire)
            || !self.has_xr18_profile()
            || c.generation != self.connection_generation.load(Ordering::Acquire)
        {
            return vec![];
        }
        (0..SOURCES).filter_map(|index| c.control(index)).collect()
    }

    /// A raw diagnostic write has no client identity. Never let a previous
    /// owner keep a claim, even when the same bit was reasserted.
    pub(super) fn retire_exclusive_solo(&self) {
        let mut c = self.exclusive_solo.lock().unwrap();
        c.manual.changed(MAPPED);
        if c.owner.is_some() {
            c.changed();
        }
    }

    pub async fn set_exclusive_solo_checked(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let _solo = self.target_solo_write.lock().await;
        let _key = self.key_listen_write.lock().await;
        let _links = self.preamp_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let index = (0..SOURCES)
            .find(|&i| key(i).as_ref() == Some(&row.target))
            .ok_or_else(|| anyhow::anyhow!("Unsupported exclusive Solo strip"))?;
        anyhow::ensure!(
            self.connected.load(Ordering::Acquire)
                && self.has_xr18_profile()
                && row.generation == Some(generation)
                && check()
                && matches!(value, 0. | 1.)
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == 1. - value),
            "Exclusive Solo unavailable"
        );
        let (before, mut revision) = {
            let c = self.exclusive_solo.lock().unwrap();
            anyhow::ensure!(c.control(index).as_ref() == Some(row), "Solo state changed");
            let before = c
                .bank
                .ok_or_else(|| anyhow::anyhow!("Solo bank unavailable"))?;
            anyhow::ensure!(
                before == 0
                    || c.owner.as_ref().is_some_and(|owner| owner.bank == before
                        && owner.writer == writer
                        && owner.epoch == epoch),
                "Another operator owns this solo"
            );
            (before, c.revision)
        };
        let mask = before | (1 << index);
        let session = self.session().await?.as_ref().unwrap().clone();
        let info = session.query_timeout(addrs::INFO, TIMEOUT).await?;
        anyhow::ensure!(
            osc::string_args(&info)
                .get(2)
                .is_some_and(|m| m.eq_ignore_ascii_case("XR18")),
            "Solo mixer identity changed"
        );
        for i in (0..addrs::XR18_CHANNELS as usize).filter(|i| mask & (1 << i) != 0) {
            anyhow::ensure!(
                !self.read_stereo_link(StripId(i as u16)).await?,
                "Exclusive Solo requires unlinked inputs"
            );
        }
        let audition = Audition {
            driver: self,
            session,
            generation,
            mask,
            check,
        };
        {
            let mut c = self.exclusive_solo.lock().unwrap();
            anyhow::ensure!(
                c.generation == generation && c.control(index).as_ref() == Some(row),
                "Solo changed before dispatch"
            );
            c.pending = mask;
        }
        let _pending = Pending(&self.exclusive_solo, generation);
        audition.verify(before, revision).await?;
        if before != 0 {
            audition
                .change(before, 0, revision)
                .await
                .map_err(|e| anyhow::anyhow!("Solo release uncertain. {e}"))?;
            revision = revision.wrapping_add(1);
        }
        let after = if value == 1. { 1 << index } else { 0 };
        if after != 0 {
            audition.change(0, after, revision).await.map_err(|e| {
                if before == 0 {
                    anyhow::anyhow!("Solo activation uncertain. {e}")
                } else {
                    anyhow::anyhow!("Previous solo released. Next solo unconfirmed. {e}")
                }
            })?;
            revision = revision.wrapping_add(1);
        }
        audition.admit(after, revision)?;
        let mut c = self.exclusive_solo.lock().unwrap();
        anyhow::ensure!(
            c.generation == generation
                && c.pending == mask
                && c.fresh()
                && c.revision == revision
                && c.bank == Some(after),
            "Solo confirmation changed"
        );
        c.pending = 0;
        c.owner = (after != 0).then(|| Owner {
            writer: writer.into(),
            epoch,
            bank: after,
        });
        c.control(index)
            .ok_or_else(|| anyhow::anyhow!("Solo confirmation unavailable"))
    }
}
