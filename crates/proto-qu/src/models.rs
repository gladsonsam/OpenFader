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
pub const FOUR_GROUPS: u8 = QU32 | QUPAC | QUSB;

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

const fn make(model: Model) -> ModelFacts {
    let (name, label, inputs, fx_sends, groups, matrices, pad_firmware) = match model {
        Model::Qu16 => ("qu16", "Qu-16", 16, 2, 0, 0, None),
        Model::Qu24 => ("qu24", "Qu-24", 24, 4, 2, 2, None),
        Model::Qu32 => ("qu32", "Qu-32", 32, 4, 4, 2, None),
        Model::QuPac => ("qupac", "Qu-Pac", 32, 4, 4, 2, None),
        Model::QuSb => ("qusb", "Qu-SB", 32, 4, 4, 2, Some("1.97")),
    };
    ModelFacts {
        model,
        name,
        label,
        brand: "Allen & Heath",
        box_id: model.index() as u8 + 1,
        inputs,
        stereo: 3,
        fx_returns: 4,
        fx_sends,
        mono_mixes: 4,
        stereo_mixes: 3,
        groups,
        matrices,
        dcas: 4,
        mute_groups: 4,
        pad_firmware,
    }
}

static QU16_FACTS: ModelFacts = make(Model::Qu16);
static QU24_FACTS: ModelFacts = make(Model::Qu24);
static QU32_FACTS: ModelFacts = make(Model::Qu32);
static QUPAC_FACTS: ModelFacts = make(Model::QuPac);
static QUSB_FACTS: ModelFacts = make(Model::QuSb);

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
