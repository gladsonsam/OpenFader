//! Physical facts for the Allen & Heath SQ and Qu-5/6/7 models.

/// Family name used in error text.
pub const FAMILY: &str = "Allen & Heath SQ / Qu";
/// Shown for a mixer whose model the MIDI protocol does not report.
pub const UNKNOWN_MODEL: &str = "SQ";

pub const SQ5: u8 = 1;
pub const SQ6: u8 = 2;
pub const SQ7: u8 = 4;
pub const QU5: u8 = 8;
pub const QU6: u8 = 16;
pub const QU7: u8 = 32;
pub const SQ_MODELS: u8 = SQ5 | SQ6 | SQ7;
pub const QU_MODELS: u8 = QU5 | QU6 | QU7;
pub const ALL_MODELS: u8 = SQ_MODELS | QU_MODELS;

/// Which mixer family a model belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelFamily {
    Sq,
    Qu,
}

impl ModelFamily {
    pub const fn name(self) -> &'static str {
        match self {
            ModelFamily::Sq => "SQ",
            ModelFamily::Qu => "Qu",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    Sq5,
    Sq6,
    Sq7,
    Qu5,
    Qu6,
    Qu7,
}

impl Model {
    pub const fn bit(self) -> u8 {
        match self {
            Model::Sq5 => SQ5,
            Model::Sq6 => SQ6,
            Model::Sq7 => SQ7,
            Model::Qu5 => QU5,
            Model::Qu6 => QU6,
            Model::Qu7 => QU7,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub model: Model,
    pub family: ModelFamily,
    pub name: &'static str,
    pub label: &'static str,
    pub brand: &'static str,
    pub inputs: u16,
    pub stereo: u16,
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
    /// The app protocol on port 51326 is captured for this model.
    pub has_app: bool,
    /// Group strips carry their own mute number.
    pub group_mute: bool,
    /// Input to group assignment has its own number table.
    pub input_group_assign: bool,
    /// FX returns can be assigned to group strips.
    pub fx_group_assign: bool,
    /// Strips have an output balance number.
    pub output_balance: bool,
    /// A group can feed its own mix.
    pub group_to_own_mix: bool,
}

impl ModelFacts {
    pub const fn family_name(&self) -> &'static str {
        self.family.name()
    }

    /// The name shown when the MIDI connection cannot report the model.
    pub const fn discovered_model(&self) -> &'static str {
        self.family.name()
    }
}

static SQ5_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq5,
    family: ModelFamily::Sq,
    name: "sq5",
    label: "SQ-5",
    brand: "Allen & Heath",
    inputs: 48,
    stereo: 0,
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
    has_app: true,
    group_mute: true,
    input_group_assign: true,
    fx_group_assign: true,
    output_balance: true,
    group_to_own_mix: true,
};

static SQ6_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq6,
    family: ModelFamily::Sq,
    name: "sq6",
    label: "SQ-6",
    brand: "Allen & Heath",
    inputs: 48,
    stereo: 0,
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
    has_app: true,
    group_mute: true,
    input_group_assign: true,
    fx_group_assign: true,
    output_balance: true,
    group_to_own_mix: true,
};

static SQ7_FACTS: ModelFacts = ModelFacts {
    model: Model::Sq7,
    family: ModelFamily::Sq,
    name: "sq7",
    label: "SQ-7",
    brand: "Allen & Heath",
    inputs: 48,
    stereo: 0,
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
    has_app: false,
    group_mute: true,
    input_group_assign: true,
    fx_group_assign: true,
    output_balance: true,
    group_to_own_mix: true,
};

static QU5_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu5,
    family: ModelFamily::Qu,
    name: "qu5",
    label: "Qu-5",
    brand: "Allen & Heath",
    inputs: 32,
    stereo: 3,
    fx_returns: 6,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 16,
    soft_rotaries: 0,
    has_app: false,
    group_mute: false,
    input_group_assign: false,
    fx_group_assign: true,
    output_balance: false,
    group_to_own_mix: false,
};

static QU6_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu6,
    family: ModelFamily::Qu,
    name: "qu6",
    label: "Qu-6",
    brand: "Allen & Heath",
    inputs: 32,
    stereo: 3,
    fx_returns: 6,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 16,
    soft_rotaries: 0,
    has_app: false,
    group_mute: false,
    input_group_assign: false,
    fx_group_assign: true,
    output_balance: false,
    group_to_own_mix: false,
};

static QU7_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu7,
    family: ModelFamily::Qu,
    name: "qu7",
    label: "Qu-7",
    brand: "Allen & Heath",
    inputs: 32,
    stereo: 3,
    fx_returns: 6,
    groups: 12,
    mixes: 12,
    fx_sends: 4,
    matrices: 3,
    dcas: 8,
    mute_groups: 8,
    scenes: 300,
    soft_keys: 16,
    soft_rotaries: 0,
    has_app: false,
    group_mute: false,
    input_group_assign: false,
    fx_group_assign: true,
    output_balance: false,
    group_to_own_mix: false,
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 6] = [
    &SQ5_FACTS,
    &SQ6_FACTS,
    &SQ7_FACTS,
    &QU5_FACTS,
    &QU6_FACTS,
    &QU7_FACTS,
];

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

/// Default facts for a detected family when the model is not planned.
pub fn family_default(family: ModelFamily) -> &'static ModelFacts {
    match family {
        ModelFamily::Sq => &SQ6_FACTS,
        ModelFamily::Qu => &QU6_FACTS,
    }
}

/// Whether the text names a family shown before its model is known.
pub fn is_unknown_model(model: &str) -> bool {
    model.eq_ignore_ascii_case(ModelFamily::Sq.name())
        || model.eq_ignore_ascii_case(ModelFamily::Qu.name())
}

/// Name shown for a model or a discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}
