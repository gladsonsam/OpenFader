//! Strip families, their path roots and counts.

use crate::models::{Counts, Facts};
use crate::tree::Tree;
use openfader_core::{StripFamily, StripId, StripKind};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Ch,
    Ret,
    FxRet,
    Sub,
    Bus,
    FxSnd,
    Mono,
    Dca,
    Main,
}

pub const ALL_FAMILIES: [Family; 9] = [
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Mono,
    Family::Dca,
    Family::Main,
];

impl Family {
    pub const fn key(self) -> &'static str {
        match self {
            Family::Ch => "ch",
            Family::Ret => "ret",
            Family::FxRet => "fxret",
            Family::Sub => "sub",
            Family::Bus => "bus",
            Family::FxSnd => "fxsnd",
            Family::Mono => "mono",
            Family::Dca => "dca",
            Family::Main => "main",
        }
    }

    pub const fn root(self) -> &'static str {
        match self {
            Family::Ch => "line",
            Family::Ret => "return",
            Family::FxRet => "fxreturn",
            Family::Sub => "sub",
            Family::Bus => "aux",
            Family::FxSnd => "fxbus",
            Family::Mono => "mono",
            Family::Dca => "filtergroup",
            Family::Main => "main",
        }
    }

    pub fn from_root(root: &str) -> Option<Family> {
        ALL_FAMILIES
            .iter()
            .copied()
            .find(|family| family.root() == root)
    }

    pub const fn kind(self) -> StripKind {
        match self {
            Family::Ch => StripKind::In,
            Family::Ret => StripKind::Custom("ret"),
            Family::FxRet => StripKind::Custom("fxret"),
            Family::Sub => StripKind::Custom("sub"),
            Family::Bus => StripKind::Bus,
            Family::FxSnd => StripKind::FxSnd,
            Family::Mono => StripKind::Custom("mono"),
            Family::Dca => StripKind::Dca,
            Family::Main => StripKind::Main,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Family::Ch => "Inputs",
            Family::Ret => "Return",
            Family::FxRet => "FX returns",
            Family::Sub => "Subgroups",
            Family::Bus => "Aux",
            Family::FxSnd => "FX",
            Family::Mono => "Mono",
            Family::Dca => "DCA",
            Family::Main => "Main",
        }
    }

    pub const fn name_prefix(self) -> &'static str {
        match self {
            Family::Ch => "Ch",
            Family::Ret => "Return",
            Family::FxRet => "FX",
            Family::Sub => "Sub",
            Family::Bus => "Aux",
            Family::FxSnd => "FX",
            Family::Mono => "Mono",
            Family::Dca => "DCA",
            Family::Main => "Main",
        }
    }

    pub const fn color_default(self) -> u8 {
        match self {
            Family::Ch => 9,
            Family::Ret => 3,
            Family::FxRet => 10,
            Family::Sub => 5,
            Family::Bus => 5,
            Family::FxSnd => 10,
            Family::Mono => 3,
            Family::Dca => 4,
            Family::Main => 1,
        }
    }

    pub const fn max_count(self) -> usize {
        match self {
            Family::Ch => 64,
            Family::Ret => 8,
            Family::FxRet => 8,
            Family::Sub => 8,
            Family::Bus => 32,
            Family::FxSnd => 8,
            Family::Mono => 1,
            Family::Dca => 24,
            Family::Main => 1,
        }
    }

    pub fn count(self, facts: &Facts) -> usize {
        match self {
            Family::Ch => facts.counts.line,
            Family::Ret => facts.counts.ret,
            Family::FxRet => facts.counts.fxreturn,
            Family::Sub => facts.counts.sub,
            Family::Bus => facts.counts.aux,
            Family::FxSnd => facts.counts.fxbus,
            Family::Mono => facts.counts.mono,
            Family::Dca => facts.counts.dcas,
            Family::Main => 1,
        }
        .min(self.max_count())
    }

    pub fn first(self, facts: &Facts) -> usize {
        ALL_FAMILIES
            .iter()
            .take_while(|family| **family != self)
            .map(|family| family.count(facts))
            .sum()
    }

    /// Prefix of a DCA member switch of a strip of this family.
    pub const fn member_prefix(self) -> Option<&'static str> {
        match self {
            Family::Ch => Some("line"),
            Family::Ret => Some("return"),
            Family::FxRet => Some("fxreturn"),
            Family::Bus => Some("aux"),
            Family::FxSnd => Some("fx"),
            _ => None,
        }
    }

    pub fn from_member_prefix(prefix: &str) -> Option<Family> {
        ALL_FAMILIES
            .iter()
            .copied()
            .find(|family| family.member_prefix() == Some(prefix))
    }
}

/// Counts of the strips found in the first full state.
pub fn counts(tree: &Tree) -> Counts {
    fn children(tree: &Tree, root: &str, limit: usize) -> usize {
        let Some(names) = tree.children.get(root) else {
            return 0;
        };
        let mut present = HashSet::new();
        for name in names {
            if let Some(rest) = name.strip_prefix("ch") {
                if let Ok(number) = rest.parse::<usize>() {
                    if (1..=limit).contains(&number) {
                        present.insert(number);
                    }
                }
            }
        }
        let mut found = 0;
        while found < limit && present.contains(&(found + 1)) {
            found += 1;
        }
        found
    }
    Counts {
        line: children(tree, "line", Family::Ch.max_count()),
        ret: children(tree, "return", Family::Ret.max_count()),
        fxreturn: children(tree, "fxreturn", Family::FxRet.max_count()),
        sub: children(tree, "sub", Family::Sub.max_count()),
        aux: children(tree, "aux", Family::Bus.max_count()),
        fxbus: children(tree, "fxbus", Family::FxSnd.max_count()),
        mono: children(tree, "mono", Family::Mono.max_count()),
        dcas: children(tree, "filtergroup", Family::Dca.max_count()),
    }
}

/// Ordered strip families of one session. Families with no strips are omitted.
pub fn topology(facts: &Facts) -> Vec<StripFamily> {
    let mut first = 0;
    let mut out = Vec::new();
    for family in ALL_FAMILIES {
        let count = family.count(facts);
        if count == 0 {
            continue;
        }
        out.push(StripFamily {
            key: family.key(),
            kind: family.kind(),
            label: family.label(),
            first,
            count,
            name_prefix: family.name_prefix(),
            color_default: family.color_default(),
        });
        first += count;
    }
    out
}

pub fn strip_count(facts: &Facts) -> usize {
    ALL_FAMILIES.iter().map(|family| family.count(facts)).sum()
}

/// Family and zero-based index inside that family for a global strip.
pub fn resolve(strip: StripId, facts: &Facts) -> Option<(Family, usize)> {
    let index = usize::from(strip.0);
    ALL_FAMILIES.into_iter().find_map(|family| {
        let first = family.first(facts);
        let end = first + family.count(facts);
        (index >= first && index < end).then_some((family, index - first))
    })
}

/// Global strip of a family slot.
pub fn strip_of(family: Family, index: usize, facts: &Facts) -> Option<StripId> {
    (index < family.count(facts)).then(|| StripId((family.first(facts) + index) as u16))
}

fn root_path(family: Family, index: usize) -> Option<String> {
    match family {
        Family::Mono | Family::Main => {
            if index == 0 {
                Some(format!("{}/ch1", family.root()))
            } else {
                None
            }
        }
        _ => Some(format!("{}/ch{}", family.root(), index + 1)),
    }
}

/// Full path of a strip suffix such as `volume`.
pub fn key(strip: StripId, suffix: &str, facts: &Facts) -> Option<String> {
    let (family, index) = resolve(strip, facts)?;
    Some(format!("{}/{suffix}", root_path(family, index)?))
}

/// A parsed strip path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub strip: StripId,
    pub family: Family,
    pub index: usize,
}

/// Split an incoming strip path into its strip and suffix.
pub fn parse<'a>(key: &'a str, facts: &Facts) -> Option<(Parsed, &'a str)> {
    let (root, rest) = key.split_once('/')?;
    let family = Family::from_root(root)?;
    let (channel, suffix) = rest.split_once('/')?;
    let number = channel.strip_prefix("ch")?.parse::<usize>().ok()?;
    let index = number.checked_sub(1)?;
    let strip = strip_of(family, index, facts)?;
    Some((
        Parsed {
            strip,
            family,
            index,
        },
        suffix,
    ))
}
