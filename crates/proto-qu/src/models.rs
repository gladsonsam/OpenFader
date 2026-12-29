//! Physical facts for the Allen & Heath Qu models.

/// Family name used in error text.
pub const FAMILY: &str = "Allen & Heath Qu";

/// Model wire names for bit masks in parameter rows.
pub const QU16: u8 = 1;
pub const QU24: u8 = 2;
pub const QU32: u8 = 4;
pub const QUPAC: u8 = 8;
pub const QUSB: u8 = 16;
pub const ALL_MODELS: u8 = QU16 | QU24 | QU32 | QUPAC | QUSB;
/// Models with groups, matrices and four effect sends.
pub const LARGE: u8 = QU24 | QU32 | QUPAC | QUSB;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    Qu16,
    Qu24,
    Qu32,
    QuPac,
    QuSb,
}

impl Model {
    pub const fn bit(self) -> u8 {
        match self {
            Model::Qu16 => QU16,
            Model::Qu24 => QU24,
            Model::Qu32 => QU32,
            Model::QuPac => QUPAC,
            Model::QuSb => QUSB,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub model: Model,
    /// Wire name reported in `model`.
    pub name: &'static str,
    /// Name shown to a person.
    pub label: &'static str,
    pub brand: &'static str,
    /// Model number in the mixer's identity reply.
    pub box_id: u8,
    pub inputs: u16,
    pub stereo: u16,
    pub fx_returns: u16,
    pub fx_sends: u16,
    pub mono_mixes: u16,
    pub stereo_mixes: u16,
    pub groups: u16,
    pub matrices: u16,
    pub dcas: u16,
    pub mute_groups: u16,
    /// Firmware measured with the extra mixer connection, where one was.
    pub pad_firmware: Option<&'static str>,
}

static QU16_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu16,
    name: "qu16",
    label: "Qu-16",
    brand: "Allen & Heath",
    box_id: 1,
    inputs: 16,
    stereo: 3,
    fx_returns: 4,
    fx_sends: 2,
    mono_mixes: 4,
    stereo_mixes: 3,
    groups: 0,
    matrices: 0,
    dcas: 4,
    mute_groups: 4,
    pad_firmware: None,
};

static QU24_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu24,
    name: "qu24",
    label: "Qu-24",
    brand: "Allen & Heath",
    box_id: 2,
    inputs: 24,
    stereo: 3,
    fx_returns: 4,
    fx_sends: 4,
    mono_mixes: 4,
    stereo_mixes: 3,
    groups: 2,
    matrices: 2,
    dcas: 4,
    mute_groups: 4,
    pad_firmware: None,
};

static QU32_FACTS: ModelFacts = ModelFacts {
    model: Model::Qu32,
    name: "qu32",
    label: "Qu-32",
    brand: "Allen & Heath",
    box_id: 3,
    inputs: 32,
    stereo: 3,
    fx_returns: 4,
    fx_sends: 4,
    mono_mixes: 4,
    stereo_mixes: 3,
    groups: 4,
    matrices: 2,
    dcas: 4,
    mute_groups: 4,
    pad_firmware: None,
};

static QUPAC_FACTS: ModelFacts = ModelFacts {
    model: Model::QuPac,
    name: "qupac",
    label: "Qu-Pac",
    brand: "Allen & Heath",
    box_id: 4,
    inputs: 32,
    stereo: 3,
    fx_returns: 4,
    fx_sends: 4,
    mono_mixes: 4,
    stereo_mixes: 3,
    groups: 4,
    matrices: 2,
    dcas: 4,
    mute_groups: 4,
    pad_firmware: None,
};

static QUSB_FACTS: ModelFacts = ModelFacts {
    model: Model::QuSb,
    name: "qusb",
    label: "Qu-SB",
    brand: "Allen & Heath",
    box_id: 5,
    inputs: 32,
    stereo: 3,
    fx_returns: 4,
    fx_sends: 4,
    mono_mixes: 4,
    stereo_mixes: 3,
    groups: 4,
    matrices: 2,
    dcas: 4,
    mute_groups: 4,
    pad_firmware: Some("1.97"),
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 5] = [
    &QU16_FACTS,
    &QU24_FACTS,
    &QU32_FACTS,
    &QUPAC_FACTS,
    &QUSB_FACTS,
];

/// Facts for the model string that the mixer reports.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let name = model.trim().to_ascii_lowercase();
    ALL.iter()
        .copied()
        .find(|facts| facts.name == name || facts.label.eq_ignore_ascii_case(model.trim()))
}

/// Facts for the BoxID of the identity reply.
pub fn from_box_id(box_id: u8) -> Option<&'static ModelFacts> {
    ALL.iter().copied().find(|facts| facts.box_id == box_id)
}

/// Facts for a mixer before it connects: the Qu-32.
pub fn offline() -> &'static ModelFacts {
    &QU32_FACTS
}

/// Name shown for a model or discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}
