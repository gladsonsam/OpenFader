//! Physical facts for each X32 and M32 console.
//!
//! All eight models share one DSP and one OSC address tree. They differ in
//! connectors. A model string says what was plugged in; it does not prove that
//! a feature was checked on that hardware. The numbers are from the makers'
//! product pages and manuals.

/// What the app calls these mixers when it refuses another one.
pub const FAMILY: &str = "X32 or M32";

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    /// The model as the console reports it.
    pub name: &'static str,
    /// The model as a person knows it.
    pub label: &'static str,
    pub brand: &'static str,
    /// Mic preamps on the console itself, counted from local input 1. Preamps
    /// on a stagebox are separate and exist on every model.
    pub local_inputs: u16,
    /// XLR outputs on the console itself.
    pub local_outputs: u16,
    /// Line inputs that feed the aux input bank.
    pub aux_inputs: u16,
    /// AES/EBU outputs. `None` when the maker's documents disagree.
    pub aes_outputs: Option<u16>,
}

const fn console(
    (name, label): (&'static str, &'static str),
    brand: &'static str,
    (local_inputs, local_outputs, aux_inputs): (u16, u16, u16),
    aes_outputs: Option<u16>,
) -> ModelFacts {
    ModelFacts {
        name,
        label,
        brand,
        local_inputs,
        local_outputs,
        aux_inputs,
        aes_outputs,
    }
}

const FULL: (u16, u16, u16) = (32, 16, 6);
const HALF: (u16, u16, u16) = (16, 8, 6);
/// No analog inputs or outputs: everything arrives over AES50 or the card.
const CORE: (u16, u16, u16) = (0, 0, 0);

static X32: ModelFacts = console(("X32", "X32"), "Behringer", FULL, Some(1));
static X32C: ModelFacts = console(("X32C", "X32C"), "Behringer", HALF, Some(1));
static X32P: ModelFacts = console(("X32P", "X32P"), "Behringer", HALF, None);
static X32RACK: ModelFacts = console(("X32RACK", "X32 Rack"), "Behringer", HALF, Some(0));
static X32CORE: ModelFacts = console(("X32CORE", "X32 Core"), "Behringer", CORE, Some(0));
static M32: ModelFacts = console(("M32", "M32"), "Midas", FULL, Some(1));
static M32R: ModelFacts = console(("M32R", "M32R"), "Midas", HALF, None);
static M32C: ModelFacts = console(("M32C", "M32C"), "Midas", CORE, Some(0));

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 8] =
    [&X32, &X32C, &X32P, &X32RACK, &X32CORE, &M32, &M32R, &M32C];

/// Facts for the model string in an `/info` reply. An unknown model has none,
/// and the driver refuses it.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let name: String = model
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_lowercase();
    Some(match name.as_str() {
        "x32" => &X32,
        "x32c" => &X32C,
        "x32p" => &X32P,
        "x32rack" => &X32RACK,
        "x32core" => &X32CORE,
        "m32" => &M32,
        "m32r" => &M32R,
        "m32c" => &M32C,
        _ => return None,
    })
}

/// Facts for a console before it connects.
pub(crate) fn offline() -> &'static ModelFacts {
    &X32
}

/// First firmware with DCA and mute group assignments on the matrix and main
/// strips, on every model. Older firmware never answers those addresses.
const OUTPUT_GROUPS_SINCE: (u16, u16) = (4, 6);

/// Whether this firmware assigns matrix and main strips to groups. A version
/// that cannot be read counts as one without them.
pub fn has_output_groups(firmware: &str) -> bool {
    let mut parts = firmware.trim().split(['.', '-']).map(|part| part.parse::<u16>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) >= OUTPUT_GROUPS_SINCE,
        _ => false,
    }
}

/// Name shown for a discovered or connected console.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}

impl ModelFacts {
    /// The console has an AES output, and the maker's documents agree on it.
    pub(crate) fn has_aes_output(&self) -> bool {
        self.aes_outputs.is_some_and(|count| count > 0)
    }

    /// Why an output plane is off although the desk answers for it.
    pub fn plane_unavailable(&self, plane: &str) -> Option<&'static str> {
        (plane == "outputs/aes" && self.aes_outputs.is_none())
            .then_some("Documents for this model disagree on its AES output, so it is not offered.")
    }
}
