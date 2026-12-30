//! Physical facts for the Allen & Heath SQ, CQ and Qu-5/6/7 models.

const BRAND: &str = "Allen & Heath";

/// Which mixer family a model belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ModelFamily {
    Sq = 1,
    Qu = 2,
    Cq = 4,
}

pub const SQ: u8 = ModelFamily::Sq as u8;
pub const QU: u8 = ModelFamily::Qu as u8;
pub const ALL_FAMILIES: u8 = SQ | QU | ModelFamily::Cq as u8;

impl ModelFamily {
    /// Also shown while the exact model is not known: the mixer does not tell it.
    pub const fn name(self) -> &'static str {
        match self {
            ModelFamily::Sq => "SQ",
            ModelFamily::Qu => "Qu",
            ModelFamily::Cq => "CQ",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub family: ModelFamily,
    pub name: &'static str,
    pub label: &'static str,
    pub inputs: u16,
    /// Stereo inputs: what the desk calls them and the input number they use.
    pub stereo: &'static [(&'static str, u8)],
    pub fx_returns: u16,
    pub groups: u16,
    pub mixes: u16,
    pub fx_sends: u16,
    pub matrices: u16,
    pub dcas: u16,
    pub mute_groups: u16,
    pub scenes: u32,
    /// The app protocol on port 51326 is captured for this model.
    pub has_app: bool,
    /// A group can feed its own mix.
    pub group_to_own_mix: bool,
    /// An FX return can feed its own FX send.
    pub fx_to_own_send: bool,
    /// Sends have one pan per output pair, not one per output.
    pub pans_in_pairs: bool,
    /// The mixer answers truthfully when asked for a DCA or mute group mute.
    pub tells_group_mutes: bool,
}

const SQ6: ModelFacts = ModelFacts {
    family: ModelFamily::Sq,
    name: "sq6",
    label: "SQ-6",
    inputs: 48,
    stereo: &[],
    fx_returns: 8,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    has_app: true,
    group_to_own_mix: true,
    fx_to_own_send: true,
    pans_in_pairs: false,
    tells_group_mutes: true,
};

const QU6: ModelFacts = ModelFacts {
    family: ModelFamily::Qu,
    name: "qu6",
    label: "Qu-6",
    inputs: 32,
    stereo: &[("ST1", 0x20), ("ST2", 0x22), ("USB", 0x24)],
    fx_returns: 6,
    has_app: false,
    group_to_own_mix: false,
    ..SQ6
};

const CQ20B: ModelFacts = ModelFacts {
    family: ModelFamily::Cq,
    name: "cq20b",
    label: "CQ-20B",
    inputs: 16,
    stereo: &[("ST1", 0x18), ("ST2", 0x1A), ("USB", 0x1C), ("BT", 0x1E)],
    fx_returns: 4,
    groups: 0,
    mixes: 6,
    matrices: 0,
    dcas: 4,
    mute_groups: 4,
    scenes: 100,
    fx_to_own_send: false,
    pans_in_pairs: true,
    tells_group_mutes: false,
    ..QU6
};

const CQ18T: ModelFacts = ModelFacts {
    name: "cq18t",
    label: "CQ-18T",
    stereo: &[("ST", 0x18), ("USB", 0x1C), ("BT", 0x1E)],
    ..CQ20B
};

/// Every model, in the order people choose from.
pub static ALL: [ModelFacts; 9] = [
    ModelFacts { name: "sq5", label: "SQ-5", ..SQ6 },
    SQ6,
    ModelFacts { name: "sq7", label: "SQ-7", has_app: false, ..SQ6 },
    ModelFacts { name: "qu5", label: "Qu-5", ..QU6 },
    QU6,
    ModelFacts { name: "qu7", label: "Qu-7", ..QU6 },
    ModelFacts { name: "cq12t", label: "CQ-12T", inputs: 10, fx_returns: 2, fx_sends: 2, ..CQ18T },
    CQ18T,
    CQ20B,
];

impl ModelFacts {
    /// What a mixer of this model can be called when it did not name itself.
    pub(crate) fn told_name(&self) -> &'static str {
        match self.family {
            ModelFamily::Cq => self.name,
            family => family.name(),
        }
    }

    pub(crate) fn index(&self) -> usize {
        ALL.iter().position(|facts| facts.name == self.name).unwrap_or(0)
    }
}

/// Facts for a model id, label or display name.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let text = model.trim();
    let text = text.strip_prefix(BRAND).unwrap_or(text).trim();
    ALL.iter()
        .find(|facts| facts.name.eq_ignore_ascii_case(text) || facts.label.eq_ignore_ascii_case(text))
}

/// Facts for a mixer before it connects: the SQ-6.
pub fn offline() -> &'static ModelFacts {
    &ALL[1]
}

/// Mutes to ask a mixer for that does not name itself: input 48, input 17, input 11,
/// ST2, and the main mute last, which every model has.
pub(crate) const PROBE_MUTES: [u8; 5] = [0x2F, 0x10, 0x0A, 0x1A, 0x44];

/// The model behind the mutes it answered for. The sizes of an SQ or a Qu are the
/// same, so for those it is any model of the family.
pub(crate) fn from_mutes(answered: &[u8]) -> &'static ModelFacts {
    let has = |lsb| answered.contains(&lsb);
    let name = match () {
        () if has(0x2F) => "sq6",
        () if has(0x10) => "qu6",
        () if !has(0x0A) => "cq12t",
        () if !has(0x1A) => "cq18t",
        () => "cq20b",
    };
    facts(name).unwrap_or_else(offline)
}

/// Whether the text names a family shown before its model is known.
pub fn is_unknown_model(model: &str) -> bool {
    [ModelFamily::Sq, ModelFamily::Qu, ModelFamily::Cq]
        .iter()
        .any(|family| model.eq_ignore_ascii_case(family.name()))
}

/// Name shown for a model or a discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{BRAND} {}", facts.label),
        None => model.to_string(),
    }
}
