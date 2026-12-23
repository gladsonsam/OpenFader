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
use openfader_transport::edit;
use rosc::OscMessage;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long after it arrived a link reading still decides for an edit.
const LINK_READING: Duration = Duration::from_millis(100);

/// The stereo links as the mixer reported them last, and when.
#[derive(Default)]
pub(crate) struct ReportedLinks(Mutex<HashMap<String, (Instant, bool)>>);

impl ReportedLinks {
    pub(crate) fn note(&self, at: Instant, msg: &OscMessage) {
        let leaf = msg.addr.strip_prefix("/config/");
        let family = leaf.and_then(|leaf| leaf.split_once('/'));
        if !family.is_some_and(|(family, _)| family.ends_with("link")) {
            return;
        }
        let mut links = self.0.lock().unwrap();
        let Ok(linked) = crate::mapping::strict_bool(msg) else {
            links.remove(&msg.addr);
            return;
        };
        let last = links.entry(msg.addr.clone()).or_insert((at, linked));
        if at >= last.0 {
            *last = (at, linked);
        }
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    /// A reading that arrived after `made` and only just now.
    fn since(&self, path: &str, made: Instant) -> Option<bool> {
        let links = self.0.lock().unwrap();
        let (at, linked) = links.get(path)?;
        (*at >= made && at.elapsed() <= LINK_READING).then_some(*linked)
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
    pub async fn linked_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        let Some((path, base)) = link_leaf(strip)? else {
            return Ok(vec![strip]);
        };
        if self.pair_linked(&path, base).await? {
            Ok(vec![base, StripId(base.0 + 1)])
        } else {
            Ok(vec![strip])
        }
    }

    /// Read a pair link. An edit takes a reading that arrived since it was
    /// made, such as the one for the move before it.
    async fn pair_linked(&self, path: &str, base: StripId) -> anyhow::Result<bool> {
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
        if let Some(linked) = made.and_then(|made| links.since(path, made)) {
            self.ensure_current(&session)?;
            return Ok(linked);
        }
        let (at, msg) = session.query_received_timeout(path, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        let linked = crate::mapping::strict_bool(&msg)
            .map_err(|_| anyhow::anyhow!("x32: invalid stereo link state"))?;
        links.note(at, &msg);
        Ok(linked)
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
        session
            .send_checked(
                &mapping.path,
                vec![rosc::OscType::Int(i32::from(linked))],
                &authorize,
            )
            .await?;
        let reply = session
            .query_timeout(&mapping.path, crate::QUERY_TIMEOUT)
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
