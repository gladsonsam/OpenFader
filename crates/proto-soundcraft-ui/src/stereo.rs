//! Strips that are linked in stereo. The mixer only remembers which strips are
//! a pair: whoever changes one side has to change the other too.
use crate::models::ModelFacts;
use crate::params::{self, Row, State};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, ensure};
use openfader_core::StripId;
use std::collections::BTreeMap;

pub(crate) const LINKABLE: &[Family] = &[Family::Ch, Family::Line, Family::Player, Family::Bus];

/// What a change of a setting reaches in a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Both strips, and both buses when it is a send to a pair of buses.
    Pair,
    /// One strip, and both buses: the pan of a send.
    Buses,
    /// One strip.
    Own,
}

/// The other side of a linked strip.
pub(crate) fn partner(strip: StripId, facts: &ModelFacts, state: &State) -> Option<StripId> {
    let (family, index) = strips::resolve(strip, facts)?;
    let side = strips::key(strip, "stereoIndex", facts)?;
    let other = match state.get(&side) {
        Some(Value::Number(side)) if *side == 0.0 => Some(index + 1),
        Some(Value::Number(side)) if *side == 1.0 => index.checked_sub(1),
        _ => None,
    };
    strips::strip_of(family, other?, facts)
}

/// The strips that are a pair or can become one, left first. A pair starts at
/// an odd channel number, unless the mixer has linked others.
pub(crate) fn pairs(facts: &ModelFacts, state: &State) -> Vec<[u16; 2]> {
    let mut found = Vec::new();
    for &family in LINKABLE {
        let strip = |index: usize| StripId((family.first(facts) + index) as u16);
        let is_left = |index| partner(strip(index), facts, state) == Some(strip(index + 1));
        let mut index = 0;
        while index + 1 < family.count(facts) {
            if is_left(index) || (index % 2 == 0 && !is_left(index + 1)) {
                found.push([strip(index).0, strip(index + 1).0]);
                index += 2;
            } else {
                index += 1;
            }
        }
    }
    found
}

/// Whether a change of this setting goes to both strips of a pair.
fn is_paired(row: &Row, facts: &ModelFacts) -> bool {
    row.reach == Reach::Pair && !(row.at_socket && facts.patched)
}

/// Every setting that is written when this one is changed.
pub(crate) fn targets(
    row: &'static Row,
    strip: StripId,
    facts: &ModelFacts,
    state: &State,
) -> Vec<(StripId, &'static Row)> {
    let other_bus = || {
        let (kind, place) = row.suffix.split_once('.').filter(|(kind, _)| matches!(*kind, "aux" | "mtx"))?;
        let (bus, field) = place.split_once('.')?;
        let bus = strips::strip_of(Family::Bus, bus.parse().ok()?, facts)?;
        let (_, other) = strips::resolve(partner(bus, facts, state)?, facts)?;
        let (family, _) = strips::resolve(strip, facts)?;
        params::row_at(&format!("{kind}.{other}.{field}"), family, facts)
    };
    let rows = [Some(row), other_bus().filter(|_| row.reach != Reach::Own)];
    let other = partner(strip, facts, state).filter(|_| is_paired(row, facts));
    [Some(strip), other]
        .into_iter()
        .flatten()
        .flat_map(|strip| rows.into_iter().flatten().map(move |row| (strip, row)))
        .collect()
}

/// Settings of a strip that stay its own when it is linked.
fn stays(setting: &str) -> bool {
    const OWN: [&str; 18] = [
        ".iosyscmd",
        ".iosysname",
        ".disablegain",
        "amix",
        "color",
        "mtkrec",
        "instrument",
        ".name",
        ".defname",
        ".stereo",
        ".slave",
        ".digitech",
        ".safe",
        ".src",
        ".scsrc",
        ".phantom",
        ".invert",
        ".hiz",
    ];
    OWN.iter().any(|own| setting.contains(own))
        || (setting.contains(".gain") && !setting.contains(".eq."))
}

/// What changes when two strips are linked or separated: the right side takes
/// the settings of the left one, and the pans go to the sides.
fn link_writes(
    [left, right]: [StripId; 2],
    linked: bool,
    facts: &ModelFacts,
    state: &State,
) -> Option<BTreeMap<String, Value>> {
    let (family, bus) = strips::resolve(left, facts)?;
    let left = strips::root_key(left, facts)?;
    let right = strips::root_key(right, facts)?;
    let mut writes = BTreeMap::new();
    if linked {
        for (key, value) in state {
            let setting = key.strip_prefix(left.as_str());
            if let Some(setting) = setting.filter(|s| s.starts_with('.') && !stays(s)) {
                writes.insert(format!("{right}{setting}"), value.clone());
            }
        }
    }
    if linked && family == Family::Bus {
        for (kind, fields) in [
            ("aux", ["value", "mute", "post", "postproc"].as_slice()),
            ("mtx", ["value", "mute"].as_slice()),
        ] {
            let (from, to) = (format!(".{kind}.{bus}."), format!(".{kind}.{}.", bus + 1));
            for (key, value) in state.iter().filter(|(key, _)| key.contains(&from)) {
                if fields.contains(&key.rsplit('.').next()?) {
                    let value = writes.get(key).unwrap_or(value).clone();
                    writes.insert(key.replacen(&from, &to, 1), value);
                }
            }
        }
    }
    let sides = if linked { [0.0, 1.0] } else { [-1.0, -1.0] };
    let pans = if linked { [0.0, 1.0] } else { [0.5, 0.5] };
    let sends = if family == Family::Bus { "mtx" } else { "aux" };
    for (root, (side, pan)) in [&left, &right].into_iter().zip(sides.into_iter().zip(pans)) {
        writes.insert(format!("{root}.stereoIndex"), Value::Number(side));
        if linked && family != Family::Bus {
            writes.insert(format!("{root}.pan"), Value::Number(pan));
        }
        for bus in 0..facts.aux {
            writes.insert(format!("{root}.{sends}.{bus}.pan"), Value::Number(pan));
        }
    }
    writes.retain(|key, value| state.get(key).is_some_and(|now| now != value));
    Some(writes)
}

impl SoundcraftUiDriver {
    pub(crate) fn link_pairs(&self) -> Vec<[u16; 2]> {
        let guard = self.link.read().unwrap();
        match guard.as_ref() {
            Some(live) => pairs(live.facts, &live.state()),
            None => pairs(self.planned, &State::new()),
        }
    }

    /// Links or separates the pair of this strip. `check` sees both first.
    pub fn write_link(
        &self,
        strip: StripId,
        linked: bool,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let find = |pairs: Vec<[u16; 2]>| pairs.into_iter().find(|p| p.contains(&strip.0));
        let pair = find(self.link_pairs())
            .ok_or_else(|| anyhow!("soundcraft-ui: this strip has no partner"))?;
        let strips = pair.map(StripId);
        check(&strips)?;
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let writes = {
            let state = live.state();
            ensure!(
                find(pairs(live.facts, &state)) == Some(pair),
                "soundcraft-ui: the pair changed on the mixer"
            );
            if partner(strips[0], live.facts, &state).is_some() == linked {
                return Ok(());
            }
            link_writes(strips, linked, live.facts, &state)
        };
        for (key, value) in writes.iter().flatten() {
            live.write_value(key, value)?;
        }
        for (key, _) in writes.iter().flatten() {
            self.announce(live, key, None);
        }
        Ok(())
    }
}
