//! Settings that a scene from another model leaves out, for the report.
use std::collections::BTreeSet;

/// Skipped items by kind, reported as "Aux out 5-6".
#[derive(Default)]
pub(super) struct Skipped(Vec<(String, BTreeSet<u16>)>);

impl Skipped {
    pub(super) fn add(&mut self, kind: &str, number: Option<u16>) {
        let at = match self.0.iter().position(|(name, _)| name == kind) {
            Some(at) => at,
            None => {
                self.0.push((kind.to_owned(), BTreeSet::new()));
                self.0.len() - 1
            }
        };
        self.0[at].1.extend(number);
    }

    pub(super) fn output(&mut self, label: &str) {
        match label.rsplit_once(' ') {
            Some((kind, n)) if n.parse::<u16>().is_ok() => self.add(kind, n.parse().ok()),
            _ => self.add(label, None),
        }
    }

    pub(super) fn labels(self) -> Vec<String> {
        self.0
            .into_iter()
            .map(|(kind, numbers)| {
                let mut ranges: Vec<(u16, u16)> = Vec::new();
                for n in numbers {
                    match ranges.last_mut() {
                        Some((_, end)) if *end + 1 == n => *end = n,
                        _ => ranges.push((n, n)),
                    }
                }
                let list: Vec<_> = ranges
                    .into_iter()
                    .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                    .collect();
                format!("{kind} {}", list.join(", ")).trim_end().to_owned()
            })
            .collect()
    }
}
