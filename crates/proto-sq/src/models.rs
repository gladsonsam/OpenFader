//! Physical facts for the Allen & Heath SQ models.

/// Family name used in error text.
pub const FAMILY: &str = "Allen & Heath SQ";
/// Shown for a mixer whose model the MIDI protocol does not report.
pub const UNKNOWN_MODEL: &str = "SQ";

pub const SQ5: u8 = 1;
pub const SQ6: u8 = 2;
pub const SQ7: u8 = 4;
pub const ALL_MODELS: u8 = SQ5 | SQ6 | SQ7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    Sq5,
    Sq6,
    Sq7,
}

impl Model {
    pub const fn bit(self) -> u8 {
        match self {
            Model::Sq5 => SQ5,
            Model::Sq6 => SQ6,
            Model::Sq7 => SQ7,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub model: Model,
    pub name: &'static str,
    pub label: &'static str,
    pub brand: &'static str,
    pub inputs: u16,
    pub fx_returns: u16,
    pub groups: u16,
    pub mixes: u16,
    pub fx_sends: u16,
    pub matrices: u16,
    pub dcas: u16,
    pub mute_groups: u16,
    pub scenes: u16,
    pub soft_keys: u16,
    pub soft_rotaries: u8,
}

static SQ5_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq5,
    name: "sq5",
    label: "SQ-5",
    brand: "Allen & Heath",
    inputs: 48,
    fx_returns: 8,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 8,
    soft_rotaries: 0,
};

static SQ6_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq6,
    name: "sq6",
    label: "SQ-6",
    brand: "Allen & Heath",
    inputs: 48,
    fx_returns: 8,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 16,
    soft_rotaries: 4,
};

static SQ7_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq7,
    name: "sq7",
    label: "SQ-7",
    brand: "Allen & Heath",
    inputs: 48,
    fx_returns: 8,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 16,
    soft_rotaries: 8,
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 3] = [&SQ5_FACTS, &SQ6_FACTS, &SQ7_FACTS];

/// Facts for a model id, label or display name.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let text = model.trim();
    let lower = text.to_ascii_lowercase();
    ALL.iter().copied().find(|facts| {
        facts.name == lower
            || facts.label.eq_ignore_ascii_case(text)
            || format!("{} {}", facts.brand, facts.label).eq_ignore_ascii_case(text)
    })
}

/// Facts for a mixer before it connects: the SQ-6.
pub fn offline() -> &'static ModelFacts {
    &SQ6_FACTS
}

/// Name shown for a model or a discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}
