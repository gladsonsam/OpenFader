//! Per-switch authority within the mixer's shared solo bank. A normal
//! release is valid only while this writer's activation remains observed.
use super::*;
use std::time::Instant;

pub(super) const SIZE: usize = 54;
pub(super) const MAPPED: u64 = ((1 << 21) - 1) | (((1 << 15) - 1) << 39);
const PAIRS: usize = 11; // Eight input pairs, then three bus pairs.

pub(super) fn pair(index: usize) -> Option<(usize, usize)> {
    match index {
        0..=15 => Some((index / 2, index & !1)),
        39..=44 => Some((8 + (index - 39) / 2, 39 + ((index - 39) & !1))),
        _ => None,
    }
}

pub(super) struct State {
    pub revisions: [u64; SIZE],
    links: [Option<(Instant, bool)>; PAIRS],
    owners: std::collections::HashMap<u64, (String, u64)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            revisions: [0; SIZE],
            links: [None; PAIRS],
            owners: Default::default(),
        }
    }
}

impl State {
    pub fn claim(&mut self, mask: u64, writer: &str, epoch: u64) {
        self.owners.insert(mask, (writer.into(), epoch));
    }

    pub fn owns(&self, mask: u64, writer: &str, epoch: u64) -> bool {
        self.owners
            .get(&mask)
            .is_some_and(|(who, session)| who == writer && *session == epoch)
    }

    pub fn claimed(&self, bit: u64) -> bool {
        self.owners.keys().any(|mask| mask & bit != 0)
    }

    pub fn changed(&mut self, mask: u64) {
        self.owners.retain(|bits, _| bits & mask == 0);
        for (i, revision) in self.revisions.iter_mut().enumerate() {
            if mask & (1 << i) != 0 {
                *revision = revision.wrapping_add(1);
            }
        }
    }

    pub fn revision(&self, mask: u64) -> u64 {
        self.revisions
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .fold(0u64, |v, (_, n)| v.wrapping_add(*n))
    }

    pub fn mask(&self, index: usize) -> Option<u64> {
        if let Some((pair, first)) = pair(index) {
            let (at, linked) = self.links[pair]?;
            if at.elapsed() > super::exclusive_solo::FRESH {
                return None;
            }
            if linked {
                return Some(3 << first);
            }
        }
        Some(1 << index)
    }

    fn observe(&mut self, pair: usize, at: Instant, value: Option<bool>) {
        let prior = self.links[pair];
        if prior.map(|(_, linked)| linked) != value
            || prior.is_some_and(|(t, _)| at.duration_since(t) > super::exclusive_solo::FRESH)
        {
            let first = if pair < 8 {
                pair * 2
            } else {
                39 + (pair - 8) * 2
            };
            self.changed(3 << first);
        }
        self.links[pair] = value.map(|linked| (at, linked));
    }

    pub fn record_link(&mut self, msg: &OscMessage, at: Instant) {
        if msg.addr.starts_with("/config/chlink") {
            if let Some((pair, linked)) = assignments::parse_channel_link(msg) {
                self.observe(pair, at, Some(linked));
            } else {
                let flags = assignments::channel_links(msg);
                for pair in 0..8 {
                    self.observe(pair, at, flags.map(|links| links[pair]));
                }
            }
        } else if let Some((pair, linked)) = assignments::parse_bus_link(msg) {
            self.observe(pair + 8, at, Some(linked));
        } else {
            let links = match (msg.addr.as_str(), msg.args.as_slice()) {
                (
                    "/config/buslink",
                    [OscType::Int(a @ 0..=1), OscType::Int(b @ 0..=1), OscType::Int(c @ 0..=1)],
                ) => Some([a, b, c]),
                _ => None,
            };
            for pair in 0..3 {
                self.observe(pair + 8, at, links.map(|flags| *flags[pair] == 1));
            }
        }
    }
}
