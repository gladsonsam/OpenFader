//! Strip families and the key prefix of each strip.
//!
//! Sources: `PROTOCOL-core.md` section 4; `DRIVER.md`.
use crate::models::ModelFacts;
use openfader_core::{StripFamily, StripId, StripKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Ch,
    Line,
    Player,
    FxRet,
    Sub,
    Bus,
    Dca,
}

pub const ALL_FAMILIES: [Family; 7] = [
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::Dca,
];

impl Family {
    pub const fn key(self) -> &'static str {
        match self {
            Family::Ch => "ch",
            Family::Line => "line",
            Family::Player => "player",
            Family::FxRet => "fxret",
            Family::Sub => "sub",
            Family::Bus => "bus",
            Family::Dca => "dca",
        }
    }

    pub const fn kind(self) -> StripKind {
        match self {
            Family::Ch => StripKind::In,
            Family::Line => StripKind::Custom("line"),
            Family::Player => StripKind::Custom("player"),
            Family::FxRet => StripKind::Custom("fxret"),
            Family::Sub => StripKind::Custom("sub"),
            Family::Bus => StripKind::Bus,
            Family::Dca => StripKind::Dca,
        }
    }

    pub const fn prefix(self) -> &'static str {
        match self {
            Family::Ch => "i",
            Family::Line => "l",
            Family::Player => "p",
            Family::FxRet => "f",
            Family::Sub => "s",
            Family::Bus => "a",
            Family::Dca => "v",
        }
    }

    pub fn from_prefix(prefix: &str) -> Option<Family> {
        ALL_FAMILIES
            .iter()
            .copied()
            .find(|family| family.prefix() == prefix)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Family::Ch => "Inputs",
            Family::Line => "Line",
            Family::Player => "Player",
            Family::FxRet => "FX returns",
            Family::Sub => "Subgroups",
            Family::Bus => "Aux buses",
            Family::Dca => "VCA",
        }
    }

    pub const fn name_prefix(self) -> &'static str {
        match self {
            Family::Ch => "Ch",
            Family::Line => "Line",
            Family::Player => "Player",
            Family::FxRet => "FX",
            Family::Sub => "Sub",
            Family::Bus => "Aux",
            Family::Dca => "VCA",
        }
    }

    pub fn count(self, facts: &ModelFacts) -> usize {
        usize::from(match self {
            Family::Ch => facts.inputs,
            Family::Line => facts.line,
            Family::Player => facts.player,
            Family::FxRet => facts.fx,
            Family::Sub => facts.subs,
            Family::Bus => facts.aux,
            Family::Dca => facts.vca,
        })
    }

    /// Number of strips before this family.
    pub fn first(self, facts: &ModelFacts) -> usize {
        ALL_FAMILIES
            .iter()
            .take_while(|family| **family != self)
            .map(|family| family.count(facts))
            .sum()
    }
}

/// Ordered strip families of one model. Families with no strips are omitted.
pub fn topology(facts: &ModelFacts) -> Vec<StripFamily> {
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
            color_default: match family {
                Family::Ch => 2,
                Family::Line => 3,
                Family::Player => 3,
                Family::FxRet => 6,
                Family::Sub => 4,
                Family::Bus => 4,
                Family::Dca => 8,
            },
        });
        first += count;
    }
    out
}

pub fn strip_count(facts: &ModelFacts) -> usize {
    ALL_FAMILIES.iter().map(|family| family.count(facts)).sum()
}

/// Family and zero-based index inside that family for a global strip.
pub fn resolve(strip: StripId, facts: &ModelFacts) -> Option<(Family, usize)> {
    let index = usize::from(strip.0);
    ALL_FAMILIES.into_iter().find_map(|family| {
        let first = family.first(facts);
        let end = first + family.count(facts);
        (index >= first && index < end).then_some((family, index - first))
    })
}

/// Global strip of a family slot.
pub fn strip_of(family: Family, index: usize, facts: &ModelFacts) -> Option<StripId> {
    (index < family.count(facts)).then(|| StripId((family.first(facts) + index) as u16))
}

/// Wire root such as `i.0` or `a.2`.
pub fn root_key(strip: StripId, facts: &ModelFacts) -> Option<String> {
    let (family, index) = resolve(strip, facts)?;
    Some(format!("{}.{}", family.prefix(), index))
}

/// Full wire key of a strip suffix such as `mix`.
pub fn key(strip: StripId, suffix: &str, facts: &ModelFacts) -> Option<String> {
    Some(format!("{}.{suffix}", root_key(strip, facts)?))
}

pub const MAIN_ROOT: &str = "m";

/// Root of an incoming key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Strip {
        strip: StripId,
        family: Family,
        index: usize,
    },
    Main,
}

/// Split an incoming state key into its root and suffix. Keys outside the
/// model's strip table, including a Ui24R's extra `i.24`/`i.25`, return `None`.
pub fn parse<'a>(key: &'a str, facts: &ModelFacts) -> Option<(Root, &'a str)> {
    if let Some(suffix) = key.strip_prefix("m.") {
        return Some((Root::Main, suffix));
    }
    let (prefix, rest) = key.split_once('.')?;
    let (index, suffix) = rest.split_once('.')?;
    let index: usize = index.parse().ok()?;
    let family = Family::from_prefix(prefix)?;
    let strip = strip_of(family, index, facts)?;
    Some((
        Root::Strip {
            strip,
            family,
            index,
        },
        suffix,
    ))
}
