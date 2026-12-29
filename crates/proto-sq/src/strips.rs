//! Strip families and their order.

use crate::models::ModelFacts;
use openfader_core::{StripFamily, StripId, StripKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Ch,
    St,
    FxRet,
    Grp,
    Bus,
    FxSnd,
    Mtx,
    Dca,
    Main,
}

pub const ALL_FAMILIES: [Family; 9] = [
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Grp,
    Family::Bus,
    Family::FxSnd,
    Family::Mtx,
    Family::Dca,
    Family::Main,
];

impl Family {
    pub const fn key(self) -> &'static str {
        match self {
            Family::Ch => "ch",
            Family::St => "st",
            Family::FxRet => "fxret",
            Family::Grp => "grp",
            Family::Bus => "bus",
            Family::FxSnd => "fxsnd",
            Family::Mtx => "mtx",
            Family::Dca => "dca",
            Family::Main => "main",
        }
    }

    pub const fn kind(self) -> StripKind {
        match self {
            Family::Ch => StripKind::In,
            Family::St => StripKind::Custom("st"),
            Family::FxRet => StripKind::Custom("fxret"),
            Family::Grp => StripKind::Custom("grp"),
            Family::Bus => StripKind::Bus,
            Family::FxSnd => StripKind::FxSnd,
            Family::Mtx => StripKind::Mtx,
            Family::Dca => StripKind::Dca,
            Family::Main => StripKind::Main,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Family::Ch => "In",
            Family::St => "Stereo inputs",
            Family::FxRet => "FX returns",
            Family::Grp => "Groups",
            Family::Bus => "Aux",
            Family::FxSnd => "FX sends",
            Family::Mtx => "Mtx",
            Family::Dca => "DCA",
            Family::Main => "Main",
        }
    }

    pub const fn name_prefix(self) -> &'static str {
        match self {
            Family::Ch => "Ch",
            Family::St => "ST",
            Family::FxRet => "FX",
            Family::Grp => "Grp",
            Family::Bus => "Aux",
            Family::FxSnd => "FXS",
            Family::Mtx => "Mtx",
            Family::Dca => "DCA",
            Family::Main => "Main",
        }
    }

    pub const fn color_default(self) -> u8 {
        match self {
            Family::Ch => 2,
            Family::St => 3,
            Family::FxRet => 6,
            Family::Grp => 4,
            Family::Bus => 4,
            Family::FxSnd => 6,
            Family::Mtx => 4,
            Family::Dca => 8,
            Family::Main => 11,
        }
    }

    pub fn count(self, facts: &ModelFacts) -> usize {
        usize::from(match self {
            Family::Ch => facts.inputs,
            Family::St => facts.stereo,
            Family::FxRet => facts.fx_returns,
            Family::Grp => facts.groups,
            Family::Bus => facts.mixes,
            Family::FxSnd => facts.fx_sends,
            Family::Mtx => facts.matrices,
            Family::Dca => facts.dcas,
            Family::Main => 1,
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

/// Ordered strip families of one model.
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
            color_default: family.color_default(),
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

/// What the desk calls the strip at this offset, where the family prefix
/// and number would say something else.
pub fn place(family: &str, offset: usize, facts: &ModelFacts) -> Option<String> {
    if family == Family::St.key() && offset < usize::from(facts.stereo) {
        return Some(match offset {
            0 => "ST1".to_string(),
            1 => "ST2".to_string(),
            2 => "USB".to_string(),
            _ => return None,
        });
    }
    None
}
