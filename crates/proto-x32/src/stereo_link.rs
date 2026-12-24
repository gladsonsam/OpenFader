//! Stereo links: `/config/chlink/1-2`, `auxlink`, `fxlink`,
//! `buslink`, `mtxlink` (`1` = linked). 35 pairs: ch 16, aux 4, fxrtn
//! 4, bus 8, mtx 3. Main/DCA have no link leaf.
//!
//! A linked pair shares the desk control surface; linked members are
//! reported together so the engine authorizes every affected strip
//! before any write. An unreadable link state rejects the operation.
use crate::{
    mapping::{Mapping, WireKind},
    X32Driver,
};
use anyhow::Context;
use openfader_core::StripId;
use openfader_transport::{edit, OscSession};
use rosc::OscMessage;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// How long after it arrived a link reading still decides for an edit that was
/// made before it.
const LINK_READING: Duration = Duration::from_millis(100);
/// How long the moves of a gesture go by one answer. The mixer reports a change
/// of a link by itself, so this only matters when that report gets lost.
const LINK_KNOWN: Duration = Duration::from_secs(1);
/// An answer of this age is asked for again, so that no move has to wait.
const LINK_RENEW: Duration = Duration::from_millis(500);
/// How long a mixer may still change links after it loaded a scene.
const LINK_UNSETTLED: Duration = Duration::from_secs(2);

/// Whether linked inputs share their fader and mute.
const LINKED_MUTES: &str = "/config/linkcfg/fdrmute";
/// Channels, aux inputs and effect returns come before it.
const FIRST_BUS: u16 = 48;

struct Reading {
    at: Instant,
    linked: bool,
    /// The mixer said so when it was asked, and reported no change since.
    answered: bool,
    renewing: bool,
}

#[derive(Default)]
struct Links {
    pairs: HashMap<String, Reading>,
    /// Until then every edit asks.
    unsettled: Option<Instant>,
}

/// The stereo links as the mixer reported them last, and when.
pub(crate) struct ReportedLinks {
    links: Mutex<Links>,
    renew: UnboundedSender<String>,
}

impl ReportedLinks {
    pub(crate) fn new(renew: UnboundedSender<String>) -> Self {
        Self {
            links: Mutex::default(),
            renew,
        }
    }

    pub(crate) fn note(&self, at: Instant, msg: &OscMessage) {
        let leaf = msg.addr.strip_prefix("/config/");
        let family = leaf.and_then(|leaf| leaf.split_once('/'));
        if !family.is_some_and(|(family, _)| family.ends_with("link")) {
            return;
        }
        let mut links = self.links.lock().unwrap();
        let Ok(linked) = crate::mapping::strict_bool(msg) else {
            links.pairs.remove(&msg.addr);
            return;
        };
        let last = links.pairs.entry(msg.addr.clone()).or_insert(Reading {
            at,
            linked,
            answered: false,
            renewing: false,
        });
        if at >= last.at {
            last.at = at;
            last.answered &= last.linked == linked;
            last.linked = linked;
        }
    }

    /// Take the answer to a question. Returns what the mixer said last, which
    /// may be a change that it reported after this answer.
    fn answer(&self, at: Instant, msg: &OscMessage) -> anyhow::Result<bool> {
        let linked = crate::mapping::strict_bool(msg)
            .map_err(|_| anyhow::anyhow!("x32: invalid stereo link state"))?;
        self.note(at, msg);
        let mut links = self.links.lock().unwrap();
        let Some(last) = links.pairs.get_mut(&msg.addr) else {
            return Ok(linked);
        };
        if last.at == at || last.linked == linked {
            last.answered = true;
            last.renewing = false;
        }
        Ok(last.linked)
    }

    pub(crate) fn clear(&self) {
        self.links.lock().unwrap().pairs.clear();
    }

    /// A scene load changes any link, and not all at once.
    pub(crate) fn unsettle(&self) {
        let mut links = self.links.lock().unwrap();
        links.pairs.clear();
        links.unsettled = Some(Instant::now() + LINK_UNSETTLED);
    }

    /// A reading that arrived after `made` and only just now.
    fn since(&self, path: &str, made: Instant) -> Option<bool> {
        let links = self.links.lock().unwrap();
        let last = links.pairs.get(path)?;
        (last.at >= made && last.at.elapsed() <= LINK_READING).then_some(last.linked)
    }

    /// The answer to an earlier move, unless anything speaks against it.
    fn known(&self, path: &str, silence: &edit::Silence) -> Option<bool> {
        let mut links = self.links.lock().unwrap();
        if links.unsettled.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let last = links.pairs.get_mut(path)?;
        let age = last.at.elapsed();
        if !last.answered || age > LINK_KNOWN || !silence.unbroken_since(last.at) {
            return None;
        }
        if age > LINK_RENEW && !last.renewing {
            last.renewing = self.renew.send(path.to_string()).is_ok();
        }
        Some(last.linked)
    }
}

/// Ask again for links that moves still go by. Ends with the connection.
pub(crate) async fn renew_links(
    session: Arc<OscSession>,
    links: Arc<ReportedLinks>,
    mut wanted: UnboundedReceiver<String>,
) {
    while let Some(path) = wanted.recv().await {
        // Without an answer the next move asks for itself.
        if let Ok((at, msg)) = session
            .query_received_timeout(&path, crate::QUERY_TIMEOUT)
            .await
        {
            let _ = links.answer(at, &msg);
        }
    }
}

/// All linked-pair members, in strip-index order.
pub const STEREO_PAIRS: &[[u16; 2]] = &{
    let mut pairs = [[0u16; 2]; 35];
    let mut n = 0;
    // ch 1-2 .. 31-32 (strips 0..32)
    let mut left = 0u16;
    while left < 32 {
        pairs[n] = [left, left + 1];
        n += 1;
        left += 2;
    }
    // auxin 1-2 .. 7-8 (strips 32..40)
    left = 32;
    while left < 40 {
        pairs[n] = [left, left + 1];
        n += 1;
        left += 2;
    }
    // fxrtn 1-2 .. 7-8 (strips 40..48)
    left = 40;
    while left < 48 {
        pairs[n] = [left, left + 1];
        n += 1;
        left += 2;
    }
    // bus 1-2 .. 15-16 (strips 48..64)
    left = 48;
    while left < 64 {
        pairs[n] = [left, left + 1];
        n += 1;
        left += 2;
    }
    // mtx 1-2 .. 5-6 (strips 64..70)
    left = 64;
    while left < 70 {
        pairs[n] = [left, left + 1];
        n += 1;
        left += 2;
    }
    pairs
};

/// Link leaf + pair base for a strip, or `None` when the family has no
/// link leaf (main, DCA).
fn link_leaf(strip: StripId) -> anyhow::Result<Option<(String, StripId)>> {
    let i = strip.0 as usize;
    let fam = crate::addrs::X32_TOPOLOGY
        .iter()
        .find(|f| f.contains(i))
        .ok_or_else(|| anyhow::anyhow!("x32: strip out of range"))?;
    let (leaf, base) = match fam.key {
        "ch" => ("chlink", 0),
        "auxin" => ("auxlink", 32),
        "fxrtn" => ("fxlink", 40),
        "bus" => ("buslink", 48),
        "mtx" => ("mtxlink", 64),
        _ => return Ok(None),
    };
    let local = i - base;
    let pair = local / 2;
    let first_wire = pair * 2 + 1;
    Ok(Some((
        format!("/config/{leaf}/{}-{}", first_wire, first_wire + 1),
        StripId((base + pair * 2) as u16),
    )))
}

/// One canonical boolean maps to the same native leaf on both members.
/// Building the provider's reverse map from this mapping also fans native
/// link pushes out to both observed channel rows.
pub(crate) fn link_mapping(strip: StripId) -> anyhow::Result<Mapping> {
    let Some((path, _)) = link_leaf(strip)? else {
        anyhow::bail!("x32: stereo linking unavailable on this strip")
    };
    Ok(Mapping {
        path,
        kind: WireKind::Bool,
    })
}

impl X32Driver {
    /// A link edit always affects both members, including the transition
    /// from unlinked to linked. This must not depend on the old link value.
    pub fn stereo_link_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        let Some((_, base)) = link_leaf(strip)? else {
            anyhow::bail!("x32: stereo linking unavailable on this strip")
        };
        Ok(vec![base, StripId(base.0 + 1)])
    }
    /// Members affected by a shared linked control: both pair members
    /// while the desk reports linked, else the strip alone. Unreadable
    /// link state rejects the operation because the partner may be affected.
    ///
    /// The moves of one gesture share an answer. It only decides whose access
    /// is checked: the mixer itself moves the partner.
    pub async fn linked_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        self.members_of_pair(strip, true).await
    }

    /// The same, but each edit asks the mixer.
    pub(crate) async fn linked_members_now(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        self.members_of_pair(strip, false).await
    }

    /// The strips whose mute moves with this one, read now. Linked inputs can
    /// keep their own faders and mutes. Whether that preference counts for
    /// buses and matrices is not known, so their link always does.
    pub async fn mute_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        let members = self.linked_members_now(strip).await?;
        let input = link_leaf(strip)?.is_some_and(|(_, base)| base.0 < FIRST_BUS);
        if members.len() < 2 || !input {
            return Ok(members);
        }
        let session = self.session()?;
        let reply = session
            .query_timeout(LINKED_MUTES, crate::QUERY_TIMEOUT)
            .await?;
        self.ensure_current(&session)?;
        Ok(if crate::mapping::strict_bool(&reply)? {
            members
        } else {
            vec![strip]
        })
    }

    async fn members_of_pair(&self, strip: StripId, gesture: bool) -> anyhow::Result<Vec<StripId>> {
        let Some((path, base)) = link_leaf(strip)? else {
            return Ok(vec![strip]);
        };
        if self.pair_linked(&path, base, gesture).await? {
            Ok(vec![base, StripId(base.0 + 1)])
        } else {
            Ok(vec![strip])
        }
    }

    /// Read a pair link. An edit takes a reading that arrived since it was
    /// made. Within a `gesture` it also takes the answer to an earlier move, and
    /// so do the settings of a recall, which ends when a link changes.
    async fn pair_linked(&self, path: &str, base: StripId, gesture: bool) -> anyhow::Result<bool> {
        let (session, links) = {
            let link = self.link.read().unwrap();
            let link = link.as_ref().context("x32: not connected")?;
            (link.session.clone(), link.pair_links.clone())
        };
        let made = edit::made();
        let _turn = match made {
            Some(_) => {
                let turn = self.link_reads[usize::from(base.0 / 2)].lock();
                tokio::time::timeout(edit::EDIT_LIMIT, turn).await.ok()
            }
            None => None,
        };
        let recall = session.logging_writes();
        let known = || {
            (gesture && !session.watched_setting_moved())
                .then(|| links.known(path, &session.silence()))
                .flatten()
        };
        let linked = match made {
            Some(made) => links.since(path, made).or_else(|| known().filter(|_| !recall)),
            None if recall => known(),
            None => None,
        };
        if let Some(linked) = linked {
            self.ensure_current(&session)?;
            return Ok(linked);
        }
        let (at, msg) = session
            .query_received_timeout(path, crate::QUERY_TIMEOUT)
            .await?;
        self.ensure_current(&session)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        links.answer(at, &msg)
    }

    /// Links and preamp routes may change now without a report that arrives in
    /// time.
    pub(crate) fn unsettle_links(&self) {
        if let Some(link) = self.link.read().unwrap().as_ref() {
            link.pair_links.unsettle();
            link.headamps.unsettle();
        }
    }

    /// Set the pair link and confirm it on the same live session.
    pub async fn write_stereo_link(
        &self,
        strip: StripId,
        linked: bool,
    ) -> anyhow::Result<Vec<(StripId, String, openfader_core::ParamValue)>> {
        self.write_stereo_link_checked(strip, linked, &|_| Ok(()))
            .await
    }

    /// Authorize the complete pair under the write lane and again at actual
    /// socket dispatch. Readback is independent and bound to the same session.
    pub async fn write_stereo_link_checked(
        &self,
        strip: StripId,
        linked: bool,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<(StripId, String, openfader_core::ParamValue)>> {
        let mapping = link_mapping(strip)?;
        let members = self.stereo_link_members(strip)?;
        let session = self.session()?;
        let _guard = self.writes.write().await;
        let authorize = || {
            self.ensure_current(&session)?;
            check(&members)
        };
        authorize()?;
        self.unsettle_links();
        session
            .send_checked(
                &mapping.path,
                vec![rosc::OscType::Int(i32::from(linked))],
                &authorize,
            )
            .await?;
        let reply = session
            .query_written(&mapping.path, crate::QUERY_TIMEOUT, &|reply: &rosc::OscMessage| {
                mapping
                    .decode(reply)
                    .is_ok_and(|read| read == openfader_core::ParamValue::Bool(linked))
            })
            .await?;
        authorize()?;
        let actual = mapping.decode(&reply)?;
        anyhow::ensure!(
            actual == openfader_core::ParamValue::Bool(linked),
            "x32: link readback did not match the requested write"
        );
        Ok(members
            .into_iter()
            .map(|member| {
                (
                    member,
                    "link".into(),
                    openfader_core::ParamValue::Bool(linked),
                )
            })
            .collect())
    }
}
