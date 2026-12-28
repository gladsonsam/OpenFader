//! Strip families and their channel numbers.

use crate::models::ModelFacts;
use openfader_core::{StripFamily, StripId, StripKind};

/// Channel number of Main LR.
pub const MAIN_CH: u8 = 0x67;
/// Mute group master mutes use the first four channels from here.
pub const MUTE_GROUP_CH: u8 = 0x50;
/// The send index of Main LR.
pub const LR_SEND_VX: u8 = 0x07;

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
            Family::Ch => "Inputs",
            Family::St => "Stereo inputs",
            Family::FxRet => "FX returns",
            Family::Grp => "Stereo groups",
            Family::Bus => "Mixes",
            Family::FxSnd => "FX sends",
            Family::Mtx => "Matrix",
            Family::Dca => "DCA",
            Family::Main => "Main LR",
        }
    }

    pub const fn name_prefix(self) -> &'static str {
        match self {
            Family::Ch => "Ch",
            Family::St => "ST",
            Family::FxRet => "FX",
            Family::Grp => "Grp",
            Family::Bus => "Mix",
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
            Family::Bus => facts.mono_mixes + facts.stereo_mixes,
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

/// Channel number on the wire for a family slot.
pub fn ch_of_family(family: Family, index: usize) -> Option<u8> {
    let base: u8 = match family {
        Family::Ch => 0x20,
        Family::St => 0x40,
        Family::FxRet => 0x08,
        Family::Grp => 0x68,
        Family::Bus => 0x60,
        Family::FxSnd => 0x00,
        Family::Mtx => 0x6C,
        Family::Dca => 0x10,
        Family::Main => {
            if index != 0 {
                return None;
            }
            MAIN_CH
        }
    };
    u8::try_from(index)
        .ok()
        .and_then(|offset| base.checked_add(offset))
}

/// Channel number on the wire for a global strip.
pub fn ch_of(strip: StripId, facts: &ModelFacts) -> Option<u8> {
    let (family, index) = resolve(strip, facts)?;
    ch_of_family(family, index)
}

/// Global strip that a wire channel belongs to on this model.
pub fn strip_of_ch(ch: u8, facts: &ModelFacts) -> Option<StripId> {
    let (family, index) = match ch {
        0x00..=0x03 => (Family::FxSnd, usize::from(ch)),
        0x08..=0x0B => (Family::FxRet, usize::from(ch - 0x08)),
        0x10..=0x13 => (Family::Dca, usize::from(ch - 0x10)),
        0x20..=0x3F => (Family::Ch, usize::from(ch - 0x20)),
        0x40..=0x42 => (Family::St, usize::from(ch - 0x40)),
        0x60..=0x66 => (Family::Bus, usize::from(ch - 0x60)),
        0x67 => (Family::Main, 0),
        0x68..=0x6B => (Family::Grp, usize::from(ch - 0x68)),
        0x6C..=0x6D => (Family::Mtx, usize::from(ch - 0x6C)),
        _ => return None,
    };
    strip_of(family, index, facts)
}

/// Send index VX of a destination family slot.
pub fn send_vx(family: Family, index: usize, facts: &ModelFacts) -> Option<u8> {
    match family {
        Family::Bus if index < Family::Bus.count(facts) => u8::try_from(index).ok(),
        Family::Grp if index < Family::Grp.count(facts) => u8::try_from(index)
            .ok()
            .and_then(|n| 0x08_u8.checked_add(n)),
        Family::Mtx if index < Family::Mtx.count(facts) => u8::try_from(index)
            .ok()
            .and_then(|n| 0x0C_u8.checked_add(n)),
        Family::FxSnd if index < Family::FxSnd.count(facts) => u8::try_from(index)
            .ok()
            .and_then(|n| 0x10_u8.checked_add(n)),
        _ => None,
    }
}

/// Both numbers of a stereo strip counted from 1, such as "3-4".
pub(crate) fn pair(number: u16) -> String {
    format!("{}-{}", number * 2 - 1, number * 2)
}

/// What the desk prints on a strip: stereo mixes, groups and matrices carry
/// both of their numbers.
pub fn place(family: &str, offset: usize, facts: &ModelFacts) -> Option<String> {
    let number = u16::try_from(offset).ok()? + 1;
    match family {
        key if key == Family::Bus.key() => Some(crate::sends::mix_label(number, facts)),
        key if key == Family::Grp.key() => Some(format!("Group {}", pair(number))),
        key if key == Family::Mtx.key() => Some(format!("Matrix {}", pair(number))),
        _ => None,
    }
}
