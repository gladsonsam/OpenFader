//! Strip families, their wire positions and default places.

use crate::models::ModelFacts;
use openfader_core::{StripFamily, StripId, StripKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Ch,
    St,
    FxRet,
    Bus,
    Sub,
    FxSnd,
    Mtx,
    Dca,
    Main,
}

pub const ALL_FAMILIES: [Family; 9] = [
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Bus,
    Family::Sub,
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
            Family::Bus => "bus",
            Family::Sub => "sub",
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
            Family::Bus => StripKind::Bus,
            Family::Sub => StripKind::Custom("sub"),
            Family::FxSnd => StripKind::FxSnd,
            Family::Mtx => StripKind::Mtx,
            Family::Dca => StripKind::Dca,
            Family::Main => StripKind::Main,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Family::Ch => "Inputs",
            Family::St => "Stereo inputs",
            Family::FxRet => "FX returns",
            Family::Bus => "Mixes",
            Family::Sub => "Sub",
            Family::FxSnd => "FX sends",
            Family::Mtx => "Matrix",
            Family::Dca => "DCA",
            Family::Main => "Main",
        }
    }

    pub const fn name_prefix(self) -> &'static str {
        match self {
            Family::Ch => "Ch",
            Family::St => "ST",
            Family::FxRet => "FX",
            Family::Bus => "Mix",
            Family::Sub => "Sub",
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
            Family::Bus => 4,
            Family::Sub => 4,
            Family::FxSnd => 6,
            Family::Mtx => 4,
            Family::Dca => 11,
            Family::Main => 4,
        }
    }

    /// Address root below `MIXER:Current/`.
    pub fn address_path(self, facts: &ModelFacts) -> &'static str {
        match self {
            Family::Ch => "InCh",
            Family::St => "StInCh",
            Family::FxRet => "FxRtnCh",
            Family::Bus => "Mix",
            Family::Sub => facts.mono_path,
            Family::FxSnd => "Fx",
            Family::Mtx => "Mtrx",
            Family::Dca => "DCA",
            Family::Main => "St",
        }
    }

    pub fn label_for(self, facts: &ModelFacts) -> &'static str {
        match self {
            Family::Sub => facts.mono_label,
            _ => self.label(),
        }
    }

    pub fn name_prefix_for(self, facts: &ModelFacts) -> &'static str {
        match self {
            Family::Sub => facts.mono_label,
            _ => self.name_prefix(),
        }
    }

    /// Number of wire X positions in this family.
    pub fn positions(self, facts: &ModelFacts) -> usize {
        usize::from(match self {
            Family::Ch => facts.inputs,
            Family::St => facts.stereo_positions,
            Family::FxRet => facts.fx_returns,
            Family::Bus => facts.mono_mixes + 2 * facts.stereo_mixes,
            Family::Sub => facts.mono,
            Family::FxSnd => facts.fx_sends,
            Family::Mtx => facts.matrices,
            Family::Dca => facts.dcas,
            Family::Main => facts.main_positions,
        })
    }

    /// Number of strips in this family. Stereo families have two X positions
    /// per strip; stem mixes have one strip per mono or stereo mix.
    pub fn count(self, facts: &ModelFacts) -> usize {
        match self {
            Family::St | Family::FxRet | Family::Main => self.positions(facts) / 2,
            Family::Bus => {
                usize::from(facts.mono_mixes) + usize::from(facts.stereo_mixes)
            }
            _ => self.positions(facts),
        }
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
            label: family.label_for(facts),
            first,
            count,
            name_prefix: family.name_prefix_for(facts),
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

/// Wire X positions of one strip, in side order.
pub fn positions_of(family: Family, index: usize, facts: &ModelFacts) -> Option<Vec<u16>> {
    if index >= family.count(facts) {
        return None;
    }
    if family == Family::Sub {
        if facts.mono == 0 || facts.mono_positions == 0 {
            return None;
        }
        let end = facts.mono_x.checked_add(facts.mono_positions)?;
        return Some((facts.mono_x..end).collect());
    }
    let positions = match family {
        Family::St | Family::FxRet | Family::Main => {
            let first = u16::try_from(index.checked_mul(2)?).ok()?;
            vec![first, first.checked_add(1)?]
        }
        Family::Bus => {
            let mono = usize::from(facts.mono_mixes);
            if index < mono {
                vec![u16::try_from(index).ok()?]
            } else {
                let first = mono
                    .checked_add(index.checked_sub(mono)?.checked_mul(2)?)?;
                let first = u16::try_from(first).ok()?;
                vec![first, first.checked_add(1)?]
            }
        }
        _ => vec![u16::try_from(index).ok()?],
    };
    (positions.len() == 1 || positions[0] < positions[1])
        .then_some(positions)
        .filter(|positions| {
            positions
                .last()
                .is_some_and(|last| usize::from(*last) < family.positions(facts))
        })
}

/// Whether a wire X position belongs to this family on this model.
pub fn owns_x(family: Family, x: u16, facts: &ModelFacts) -> bool {
    if family == Family::Sub {
        facts.mono > 0
            && x >= facts.mono_x
            && usize::from(x - facts.mono_x) < usize::from(facts.mono_positions)
    } else {
        usize::from(x) < family.positions(facts)
    }
}

/// First wire X position of one strip.
pub fn first_x(family: Family, index: usize, facts: &ModelFacts) -> Option<u16> {
    positions_of(family, index, facts).and_then(|positions| positions.first().copied())
}

/// Global strip that owns one wire X position.
pub fn strip_of_x(family: Family, x: u16, facts: &ModelFacts) -> Option<StripId> {
    if family == Family::Sub {
        return owns_x(family, x, facts)
            .then(|| strip_of(family, 0, facts))
            .flatten();
    }
    if usize::from(x) >= family.positions(facts) {
        return None;
    }
    let index = match family {
        Family::St | Family::FxRet | Family::Main => usize::from(x) / 2,
        Family::Bus => {
            let mono = facts.mono_mixes;
            if x < mono {
                usize::from(x)
            } else {
                usize::from(mono) + usize::from(x - mono) / 2
            }
        }
        _ => usize::from(x),
    };
    strip_of(family, index, facts)
}

/// What the desk prints on a strip: TF mixes are Aux groups, DM3 mixes are
/// numbered mixes, and stereo mixes name both channels.
pub fn place(family: &str, offset: usize, facts: &ModelFacts) -> Option<String> {
    if family == Family::Sub.key() && facts.mono > 0 && facts.mono_x != 0 {
        return Some(facts.mono_label.to_string());
    }
    if family != Family::Bus.key() {
        return None;
    }
    let mono = usize::from(facts.mono_mixes);
    if offset < mono {
        Some(format!("{} {}", facts.mix_prefix, offset + 1))
    } else {
        let pair = offset - mono;
        let first = mono + pair * 2 + 1;
        Some(format!("{} {first}-{}", facts.mix_prefix, first + 1))
    }
}
