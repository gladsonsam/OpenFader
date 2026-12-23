//! Mute masters can open locally muted members on release. Publish one
//! revision covering the bank, hard/soft preference, links and all masks.
use super::*;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use openfader_core::StripKind;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

mod dispatch;
mod membership;
mod observe;
mod rejoin;
pub use membership::ReviewedMemberships;
pub(super) use observe::{invalidate, record};
pub(super) use rejoin::Rejoin;

pub(super) const BANK: &str = "/config/mute";
const HARD: &str = "/-prefs/hardmute";
const POLICY: &str = "/config/linkcfg/fdrmute";
const BUS_LINKS: &str = "/config/buslink";
const COUNT: usize = addrs::MUTE_GROUPS as usize;
const FRESH: Duration = Duration::from_secs(8);
const TIMEOUT: Duration = Duration::from_millis(350);

/// Strips that carry a mute-group mask.
pub const MEMBER_KINDS: [StripKind; 4] = [
    StripKind::In,
    StripKind::Ret,
    StripKind::Bus,
    StripKind::FxSnd,
];

fn eligible() -> impl Iterator<Item = usize> {
    XAIR_TOPOLOGY
        .iter()
        .filter(|f| MEMBER_KINDS.contains(&f.kind))
        .flat_map(|f| f.first..f.first + f.count)
}

pub(super) fn mask_addresses() -> impl Iterator<Item = anyhow::Result<String>> {
    eligible().map(|s| Ok(groups::grp_mute(&strip_root(s as u16)?.1)))
}

#[derive(Clone, Copy, Default)]
struct Sample<T>(Option<(T, Instant)>);

impl<T: Copy + PartialEq> Sample<T> {
    fn fresh(self) -> Option<T> {
        self.0
            .filter(|(_, at)| at.elapsed() <= FRESH)
            .map(|(v, _)| v)
    }
    fn observe(&mut self, value: Option<T>, at: Instant) -> bool {
        let changed = value.is_none() || value != self.fresh();
        self.0 = value.map(|v| (v, at));
        changed
    }
}

pub(super) struct Cache {
    generation: u64,
    revision: u64,
    full_at: Option<Instant>,
    received: Arc<tokio::sync::Notify>,
    hard: Sample<bool>,
    linked_mute: Sample<bool>,
    channels: Sample<[bool; 8]>,
    buses: Sample<[bool; 3]>,
    bank: Sample<[bool; COUNT]>,
    masks: [Sample<i32>; XAIR_STRIPS],
    local: [Option<bool>; XAIR_STRIPS],
    group_edits: [u64; COUNT],
    pending: bool,
}

impl Default for Cache {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Cache {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            generation,
            revision: 0,
            full_at: None,
            received: Default::default(),
            hard: Sample::default(),
            linked_mute: Sample::default(),
            channels: Sample::default(),
            buses: Sample::default(),
            bank: Sample::default(),
            masks: [Sample::default(); XAIR_STRIPS],
            local: [None; XAIR_STRIPS],
            group_edits: [0; COUNT],
            pending: false,
        }
    }

    fn complete(&self) -> bool {
        let (Some(linked), Some(channels), Some(buses)) = (
            self.linked_mute.fresh(),
            self.channels.fresh(),
            self.buses.fresh(),
        ) else {
            return false;
        };
        if self.hard.fresh().is_none()
            || self.bank.fresh().is_none()
            || !eligible().all(|s| self.masks[s].fresh().is_some())
        {
            return false;
        }
        // Re-enabling linked mutes copies masks immediately. A split pair
        // while this is enabled means we have only part of the transition.
        !linked
            || [(StripKind::In, &channels[..]), (StripKind::Bus, &buses[..])]
                .into_iter()
                .all(|(kind, pairs)| {
                    XAIR_TOPOLOGY
                        .iter()
                        .find(|f| f.kind == kind)
                        .is_some_and(|family| {
                            pairs.len() * 2 == family.count
                                && pairs.iter().enumerate().all(|(pair, &on)| {
                                    let s = family.first + 2 * pair;
                                    !on || self.masks[s].fresh() == self.masks[s + 1].fresh()
                                })
                        })
                })
    }

    fn assigned(&self, group: usize) -> impl Iterator<Item = usize> + '_ {
        eligible().filter(move |&s| {
            self.masks[s]
                .fresh()
                .is_some_and(|mask| mask & (1 << group) != 0)
        })
    }

    fn row(&self, group: usize) -> DestinationControl {
        // Staggered initial and recovery reads must not publish partial
        // member lists or a changing guard before any switch is usable. While
        // one group is being switched, the others keep what was read.
        let ready = self.complete();
        let soft = ready && self.hard.fresh() == Some(false);
        let members = ready
            .then(|| {
                self.assigned(group)
                    .map(|s| openfader_core::strip_key_for_index(&XAIR_TOPOLOGY, s))
                    .collect::<Option<Vec<_>>>()
            })
            .flatten();
        let current = self
            .bank
            .fresh()
            .filter(|_| members.is_some())
            .map(|v| DestinationValue {
                value: f32::from(v[group]),
                verified: true,
            });
        DestinationControl {
            active_when: None,
            read_only: false,
            target: format!("mgroup/{:02}", group + 1),
            target_label: format!("Mute group {}", group + 1),
            target_name: None,
            members: members.unwrap_or_default(),
            revision: ready.then(|| self.revision.wrapping_add(self.group_edits[group])),
            generation: Some(self.generation),
            preset: false,
            send_slot: None,
            surface: "mute_group".into(),
            id: if soft { "member_mute" } else { "mute" }.into(),
            label: "Mute".into(),
            description: if soft {
                "Releasing the last group also opens previously muted members."
            } else {
                "Keeps individual mute switches unchanged."
            }
            .into(),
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
            switch: None,
            range: None,
            current,
        }
    }
}

impl XAirDriver {
    pub(super) fn mute_group_controls(&self) -> Vec<DestinationControl> {
        let c = self.mute_group.lock().unwrap();
        if !self.connected.load(Ordering::Acquire)
            || !self.known_model()
            || c.generation != self.connection_generation.load(Ordering::Acquire)
        {
            return vec![];
        }
        (0..COUNT).map(|g| c.row(g)).collect()
    }
}
