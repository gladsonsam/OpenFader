//! Map native node change hints to the sections the change search reads.
//! The pushed value is never used; it only schedules a fresh OSC read.
use crate::{
    changes,
    mapping::{TOPOLOGY, STRIPS},
    outputs, WingDriver,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// A write's echo on the native connection must not trigger an extra read.
const OWN_WRITE_GRACE: Duration = Duration::from_secs(1);
const MAX_RECENT_WRITES: usize = 4096;

#[derive(Default)]
struct Recent {
    written: HashMap<String, Instant>,
}

#[derive(Default)]
pub(crate) struct Pushes {
    recent: Mutex<Recent>,
}

impl Pushes {
    pub(crate) fn reset(&self) {
        self.recent.lock().unwrap().written.clear();
    }

    pub(crate) fn wrote(&self, addr: &str) {
        let now = Instant::now();
        let mut recent = self.recent.lock().unwrap();
        recent
            .written
            .retain(|_, at| now.duration_since(*at) < OWN_WRITE_GRACE);
        if recent.written.len() >= MAX_RECENT_WRITES {
            recent.written.clear();
        }
        recent.written.insert(addr.to_string(), now);
    }

    fn is_own(&self, path: &str, now: Instant) -> bool {
        let recent = self.recent.lock().unwrap();
        recent.written.iter().any(|(written, at)| {
            now.duration_since(*at) < OWN_WRITE_GRACE
                && (same_or_child(path, written)
                    || same_or_child(written, path)
                    || shadow_matches(path, written))
        })
    }

    pub(crate) fn parts(&self, paths: &[String]) -> Vec<usize> {
        let now = Instant::now();
        let mut parts = Vec::new();
        let mut seen = HashSet::new();
        for path in paths {
            let Some(part) = part_of_path(path) else {
                continue;
            };
            if !self.is_own(path, now) && seen.insert(part) {
                parts.push(part);
            }
        }
        parts
    }
}

fn same_or_child(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn shadow_matches(path: &str, written: &str) -> bool {
    let Some((parent, leaf)) = path.rsplit_once('/') else {
        return false;
    };
    let Some(real) = leaf.strip_prefix('$') else {
        return false;
    };
    written
        .strip_prefix(parent)
        .and_then(|rest| rest.strip_prefix('/'))
        == Some(real)
}

/// The part numbered like the change search's parts.
pub(crate) fn part_of_path(path: &str) -> Option<usize> {
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let head = parts.next()?;
    if head.eq_ignore_ascii_case("io") {
        let direction = parts.next()?;
        let group = parts.next()?;
        if direction.eq_ignore_ascii_case("in") {
            let index = changes::SOURCES
                .iter()
                .position(|known| known.eq_ignore_ascii_case(group))?;
            return Some(STRIPS + index);
        }
        if direction.eq_ignore_ascii_case("out") {
            return (0..outputs::PARTS).find_map(|part| {
                let node = outputs::node(part)?;
                let name = node.strip_prefix("/io/out/")?;
                name.eq_ignore_ascii_case(group)
                    .then_some(STRIPS + changes::SOURCES.len() + 1 + part)
            });
        }
        return None;
    }
    if head.eq_ignore_ascii_case("mgrp") {
        return Some(STRIPS + changes::SOURCES.len());
    }
    let index: usize = parts.next()?.parse().ok()?;
    let family = TOPOLOGY
        .iter()
        .find(|family| family.key.eq_ignore_ascii_case(head))?;
    if index == 0 || index > family.count {
        return None;
    }
    Some(family.first + index - 1)
}

impl WingDriver {
    /// Live report generation, hinted parts, and whether hints were lost.
    pub fn take_push_hints(&self) -> (u64, Vec<usize>, bool) {
        let link = self.link.read().unwrap();
        let Some(push) = link.as_ref().and_then(|link| link.push.as_ref()) else {
            return (0, Vec::new(), false);
        };
        let (generation, paths, overflow) = push.take();
        if generation == 0 {
            return (0, Vec::new(), overflow);
        }
        (generation, self.pushes.parts(&paths), overflow)
    }
}

pub(crate) type SharedPushes = Arc<Pushes>;
