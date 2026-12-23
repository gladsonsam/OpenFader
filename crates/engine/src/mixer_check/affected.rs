//! What a person notices of the problems: one line per group of functions,
//! without addresses. The report holds those.
use openfader_core::StripFamily;
use std::collections::BTreeSet;

/// More strips than this are counted, not listed.
const NAMED: usize = 3;

/// Functions that cannot be relied on, each with its strips.
#[derive(Default)]
pub(super) struct Affected(Vec<(String, BTreeSet<u16>)>);

/// Settings that a person sees as one function share its name.
fn function<'a>(id: &str, label: &'a str) -> &'a str {
    let numbered = |prefix: &str| {
        id.strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    if numbered("_mg") {
        "Mute groups"
    } else if numbered("dca") {
        "DCA groups"
    } else if numbered("send") {
        "Sends"
    } else if numbered("eq") || id.starts_with("eq_") {
        "EQ"
    } else if id.starts_with("gate_") {
        "Gate"
    } else if id.starts_with("comp_") {
        "Compressor"
    } else {
        label
    }
}

/// The strips by name while they are few, else as a family.
fn place(family: &StripFamily, strips: &BTreeSet<u16>) -> Option<String> {
    let range = family.first..family.first + family.count;
    let found: Vec<_> = strips
        .iter()
        .map(|s| usize::from(*s))
        .filter(|s| range.contains(s))
        .collect();
    if found.is_empty() {
        None
    } else if found.len() == family.count {
        Some(family.label.to_string())
    } else if found.len() <= NAMED {
        let name = |s: &usize| format!("{} {}", family.name_prefix, s - family.first + 1);
        Some(found.iter().map(name).collect::<Vec<_>>().join(", "))
    } else {
        Some(format!("{} strips of {}", found.len(), family.label))
    }
}

impl Affected {
    pub(super) fn add(&mut self, id: &str, label: &str, strips: &[u16]) {
        let name = function(id, label);
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, known)) => known.extend(strips),
            None => self.0.push((name.into(), strips.iter().copied().collect())),
        }
    }

    pub(super) fn lines(&self, families: &[StripFamily]) -> Vec<String> {
        let line = |(name, strips): &(String, BTreeSet<u16>)| {
            let places: Vec<_> = families.iter().filter_map(|f| place(f, strips)).collect();
            if places.is_empty() {
                name.clone()
            } else {
                format!("{name} of {}", places.join(", "))
            }
        };
        self.0.iter().map(line).collect()
    }
}
