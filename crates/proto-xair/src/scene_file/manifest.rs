//! Shared, fixed XR18 reference. Live capture uses only these paths in
//! this order. A file may contain a different set of records. Its paths
//! are never copied into the capture list.
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

pub(crate) const ROWS: usize = 693;
type Node = (String, usize);

/// Path order and positional field counts from the XR18 X AIR Edit 1.8
/// document, independently read on firmware 1.20. An unknown layout must
/// not silently turn into a shorter backup.
pub(crate) fn nodes() -> Vec<Node> {
    let mut rows = Vec::with_capacity(ROWS);
    let mut add = |path: String, fields| rows.push((path, fields));
    for (name, fields) in [
        ("chlink", 8),
        ("buslink", 3),
        ("linkcfg", 4),
        ("solo", 10),
        ("amixenable", 2),
        ("amixlock", 2),
        ("mute", 4),
    ] {
        add(format!("/config/{name}"), fields);
    }
    let inputs = (1..=16).map(|ch| format!("/ch/{ch:02}"));
    let returns =
        std::iter::once("/rtn/aux".to_owned()).chain((1..=4).map(|n| format!("/rtn/{n}")));
    for root in inputs.chain(returns) {
        let input = root.starts_with("/ch/");
        add(format!("{root}/config"), if input { 4 } else { 3 });
        add(format!("{root}/preamp"), if input { 5 } else { 2 });
        if input {
            add(format!("{root}/gate"), 8);
            add(format!("{root}/gate/filter"), 3);
            add(format!("{root}/dyn"), 14);
            add(format!("{root}/dyn/filter"), 3);
            add(format!("{root}/insert"), 2);
        }
        add(format!("{root}/eq"), 1);
        for band in 1..=4 {
            add(format!("{root}/eq/{band}"), 4);
        }
        add(format!("{root}/mix"), 4);
        for send in 1..=10 {
            let fields = if matches!(send, 1 | 3 | 5) { 4 } else { 3 };
            add(format!("{root}/mix/{send:02}"), fields);
        }
        add(format!("{root}/grp"), 2);
        if input {
            add(format!("{root}/automix"), 2);
        }
    }
    let buses = (1..=6).map(|n| format!("/bus/{n}"));
    let sends = (1..=4).map(|n| format!("/fxsend/{n}"));
    for root in buses.chain(sends).chain(std::iter::once("/lr".to_owned())) {
        let main = root == "/lr";
        let send = root.starts_with("/fxsend/");
        add(format!("{root}/config"), 2);
        if !send {
            add(format!("{root}/dyn"), if main { 13 } else { 14 });
            add(format!("{root}/dyn/filter"), 3);
            add(format!("{root}/insert"), 2);
            add(format!("{root}/eq"), 2);
            for band in 1..=6 {
                add(format!("{root}/eq/{band}"), 4);
            }
            add(format!("{root}/geq"), 31);
        }
        add(
            format!("{root}/mix"),
            if send {
                2
            } else if main {
                3
            } else {
                4
            },
        );
        if !main {
            add(format!("{root}/grp"), 2);
        }
    }
    for n in 1..=4 {
        add(format!("/dca/{n}"), 2);
        add(format!("/dca/{n}/config"), 2);
    }
    for n in 1..=4 {
        add(format!("/fx/{n}"), 2);
        add(format!("/fx/{n}/par"), 64);
    }
    for (route, count) in [("main", 2), ("aux", 6), ("p16", 16), ("usb", 18)] {
        for n in 1..=count {
            add(
                format!("/routing/{route}/{n:02}"),
                if route == "main" { 1 } else { 2 },
            );
        }
    }
    for n in 1..=24 {
        add(format!("/headamp/{n:02}"), if n <= 16 { 2 } else { 1 });
    }
    rows
}

static WIDTHS: LazyLock<BTreeMap<String, usize>> = LazyLock::new(|| nodes().into_iter().collect());

pub(super) fn width(path: &str) -> Option<usize> {
    WIDTHS.get(path).copied()
}

/// A comparison with one real export, not a declaration of which records
/// other editor versions must include. Absent paths have no source line
/// and are deliberately kept separate from preserved values.
#[derive(Default, PartialEq, Eq)]
pub(super) struct Comparison {
    absent: Vec<&'static str>,
    different: usize,
    extra: usize,
}

impl Comparison {
    pub(super) fn compare(&mut self, path: &str, width: usize) -> Option<String> {
        match WIDTHS.get(path) {
            Some(&expected) if expected == width => None,
            Some(expected) => {
                self.different += 1;
                Some(format!(
                    "Preserved {width} values. The reference has {expected}."
                ))
            }
            None => {
                self.extra += 1;
                Some("Additional record preserved without conversion".to_owned())
            }
        }
    }

    pub(super) fn finish(&mut self, seen: &HashSet<&str>) {
        self.absent = WIDTHS
            .keys()
            .map(String::as_str)
            .filter(|p| !seen.contains(p))
            .collect();
    }

    pub(super) fn report(&self) -> Option<Value> {
        if self.absent.is_empty() && self.different == 0 && self.extra == 0 {
            return None;
        }
        Some(json!({
            "label": "XR18 · X AIR Edit 1.8",
            "records": WIDTHS.len(),
            "absent": self.absent,
            "different": self.different,
            "extra": self.extra,
        }))
    }
}
