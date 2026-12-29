//! Physical facts for the Soundcraft Ui models.

/// Family name used in error text.
pub const FAMILY: &str = "Soundcraft Ui";

/// Model wire names for bit masks in the parameter table.
pub const UI12: u8 = 1;
pub const UI16: u8 = 2;
pub const UI24: u8 = 4;
pub const ALL_MODELS: u8 = UI12 | UI16 | UI24;
/// Models with a fixed input per channel and the shorter setting lists.
pub const SMALL: u8 = UI12 | UI16;
/// Models with a patchable input per channel and every setting.
pub const LARGE: u8 = UI24;
/// Models with six aux mixes or more.
pub const SIX_AUXES: u8 = UI16 | UI24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Ui12,
    Ui16,
    Ui24,
}

impl Model {
    pub const fn bit(self) -> u8 {
        match self {
            Model::Ui12 => UI12,
            Model::Ui16 => UI16,
            Model::Ui24 => UI24,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct ModelFacts {
    pub model: Model,
    /// Wire name reported in `model`.
    pub name: &'static str,
    /// Name shown to a person.
    pub label: &'static str,
    pub brand: &'static str,
    pub inputs: u16,
    pub line: u16,
    pub player: u16,
    pub fx: u16,
    pub subs: u16,
    pub aux: u16,
    pub vca: u16,
    pub matrix: bool,
    pub mute_groups: u8,
    pub fx_processors: u8,
    pub hpf_slopes: bool,
    pub lpf: bool,
    /// Aux sends report a separate pre/post processing key.
    pub postproc: bool,
    /// Automix groups, weights and the VUA gain frame are present.
    pub automix: bool,
    pub multitrack: bool,
    pub master_dim: bool,
    /// Any input can play any socket. The preamp belongs to the socket then.
    pub patched: bool,
    /// Preamp gain follows the mixer's 64-step table.
    pub gain_table: bool,
    /// Gain law bounds in dB.
    pub gain_min_db: f32,
    pub gain_max_db: f32,
}

static UI12_FACTS: ModelFacts = ModelFacts {
    model: Model::Ui12,
    name: "ui12",
    label: "Ui12",
    brand: "Soundcraft",
    inputs: 8,
    line: 2,
    player: 2,
    fx: 4,
    subs: 4,
    aux: 4,
    vca: 0,
    matrix: false,
    mute_groups: 6,
    fx_processors: 4,
    hpf_slopes: false,
    lpf: false,
    postproc: false,
    automix: false,
    multitrack: false,
    master_dim: false,
    patched: false,
    gain_table: false,
    gain_min_db: -40.0,
    gain_max_db: 50.0,
};

static UI16_FACTS: ModelFacts = ModelFacts {
    model: Model::Ui16,
    name: "ui16",
    label: "Ui16",
    brand: "Soundcraft",
    inputs: 12,
    line: 2,
    player: 2,
    fx: 4,
    subs: 4,
    aux: 6,
    vca: 0,
    matrix: false,
    mute_groups: 6,
    fx_processors: 4,
    hpf_slopes: false,
    lpf: false,
    postproc: false,
    automix: false,
    multitrack: false,
    master_dim: false,
    patched: false,
    gain_table: false,
    gain_min_db: -40.0,
    gain_max_db: 50.0,
};

static UI24_FACTS: ModelFacts = ModelFacts {
    model: Model::Ui24,
    name: "ui24",
    label: "Ui24R",
    brand: "Soundcraft",
    inputs: 24,
    line: 2,
    player: 2,
    fx: 4,
    subs: 6,
    aux: 10,
    vca: 6,
    matrix: true,
    mute_groups: 6,
    fx_processors: 4,
    hpf_slopes: true,
    lpf: true,
    postproc: true,
    automix: true,
    multitrack: true,
    master_dim: true,
    patched: true,
    gain_table: true,
    gain_min_db: -6.0,
    gain_max_db: 57.0,
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 3] = [&UI12_FACTS, &UI16_FACTS, &UI24_FACTS];

/// Facts for the model string that the mixer reports.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let name = model.trim().to_ascii_lowercase();
    ALL.iter().copied().find(|facts| facts.name == name)
}

/// Facts for a mixer before it connects: the Ui24R.
pub fn offline() -> &'static ModelFacts {
    &UI24_FACTS
}

/// Name shown for a model or discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}
