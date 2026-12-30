//! Channel table of the protocol, and the strips that a mixer has.

use openfader_core::{StripFamily, StripId, StripKind};
use std::collections::HashMap;

/// A channel on the wire: MIDI channel above the base channel, and note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Addr {
    pub offset: u8,
    pub note: u8,
}

pub(crate) struct Family {
    pub key: &'static str,
    kind: StripKind,
    label: &'static str,
    prefix: &'static str,
    color: u8,
    offset: u8,
    /// First note and size of the mono channels.
    mono: (u8, u8),
    /// The same for the stereo channels.
    stereo: (u8, u8),
}

const fn family(
    (key, kind): (&'static str, StripKind),
    (label, prefix): (&'static str, &'static str),
    color: u8,
    offset: u8,
    mono: (u8, u8),
    stereo: (u8, u8),
) -> Family {
    Family { key, kind, label, prefix, color, offset, mono, stereo }
}

const NONE: (u8, u8) = (0, 0);
static FAMILIES: [Family; 12] = [
    family(("ch", StripKind::In), ("Inputs", "Ch"), 2, 0, (0x00, 128), NONE),
    family(("grp", StripKind::Custom("grp")), ("Groups", "Grp"), 4, 1, (0x00, 62), (0x40, 31)),
    family(("bus", StripKind::Bus), ("Auxes", "Aux"), 4, 2, (0x00, 62), (0x40, 31)),
    family(("fxsnd", StripKind::FxSnd), ("FX sends", "FXS"), 6, 4, (0x00, 16), (0x10, 16)),
    family(("mtx", StripKind::Mtx), ("Matrices", "Mtx"), 4, 3, (0x00, 62), (0x40, 31)),
    family(("main", StripKind::Main), ("Main", "Main"), 7, 4, (0x30, 1), NONE),
    family(("mains", StripKind::Custom("mains")), ("Mains", "Main"), 7, 4, (0x31, 5), NONE),
    family(("fxret", StripKind::Custom("fxret")), ("FX returns", "FX"), 6, 4, (0x20, 16), NONE),
    family(("dca", StripKind::Dca), ("DCA", "DCA"), 5, 4, (0x36, 24), NONE),
    family(("mgroup", StripKind::Custom("mgroup")), ("Mute groups", "Mute"), 1, 4, (0x4E, 8), NONE),
    family(("ufxsnd", StripKind::Custom("ufxsnd")), ("UFX sends", "UFXS"), 6, 4, NONE, (0x56, 8)),
    family(("ufxret", StripKind::Custom("ufxret")), ("UFX returns", "UFXR"), 6, 4, NONE, (0x5E, 8)),
];

pub(crate) struct Strip {
    pub family: &'static Family,
    pub addr: Addr,
    pub stereo: bool,
    /// Number among the mono or the stereo channels of the family.
    pub number: u16,
}

impl Strip {
    pub fn title(&self) -> String {
        let stereo = if self.stereo && self.family.mono.1 > 0 { "St " } else { "" };
        format!("{stereo}{} {}", self.family.prefix, self.number)
    }

    pub fn is(&self, families: &[&str]) -> bool {
        families.contains(&self.family.key)
    }
}

/// Every channel that the protocol can name.
pub(crate) fn all() -> impl Iterator<Item = Strip> {
    FAMILIES.iter().flat_map(|family| {
        [(family.mono, false), (family.stereo, true)].into_iter().flat_map(move |((first, count), stereo)| {
            // The first main is a family of its own.
            let from = if family.key == "mains" { 2 } else { 1 };
            (0..count).map(move |n| Strip {
                family,
                addr: Addr { offset: family.offset, note: first + n },
                stereo,
                number: u16::from(n + from),
            })
        })
    })
}

/// The strips of one mixer. How the buses are divided is set on the mixer.
pub(crate) struct Layout {
    pub strips: Vec<Strip>,
    places: HashMap<Addr, u16>,
    /// Strips that sends go to, in the order of the sends.
    pub sends: Vec<u16>,
    pub auxes: usize,
}

impl Layout {
    pub fn new(exists: impl Fn(&Strip) -> bool) -> Self {
        let strips: Vec<Strip> = all().filter(exists).collect();
        let places = (0..).zip(&strips).map(|(at, strip)| (strip.addr, at)).collect();
        let of = |key: &str| (0..).zip(&strips).filter(|(_, strip)| strip.family.key == key).map(|(at, _)| at).collect::<Vec<u16>>();
        let auxes = of("bus").len();
        let sends = ["bus", "fxsnd", "mtx", "ufxsnd"].into_iter().flat_map(of).collect();
        Self { places, sends, auxes, strips }
    }

    /// What every mixer has, before one is connected.
    pub fn fixed() -> Self {
        Self::new(|strip| strip.is(&["ch", "main", "mains", "dca", "mgroup"]))
    }

    pub fn strip(&self, id: StripId) -> Option<&Strip> {
        self.strips.get(usize::from(id.0))
    }

    pub fn place(&self, addr: Addr) -> Option<u16> {
        self.places.get(&addr).copied()
    }

    /// Strip number of the first strip of a family, and how many there are.
    pub fn span(&self, key: &str) -> (usize, usize) {
        let first = self.strips.iter().position(|strip| strip.family.key == key).unwrap_or(0);
        (first, self.strips.iter().filter(|strip| strip.family.key == key).count())
    }

    pub fn topology(&self) -> Vec<StripFamily> {
        FAMILIES
            .iter()
            .map(|family| (family, self.span(family.key)))
            .filter(|(_, (_, count))| *count > 0)
            .map(|(family, (first, count))| StripFamily {
                key: family.key,
                kind: family.kind,
                label: family.label,
                first,
                count,
                name_prefix: family.prefix,
                color_default: family.color,
            })
            .collect()
    }
}
