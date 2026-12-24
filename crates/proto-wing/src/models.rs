//! Physical facts for each WING console.
//!
//! All models share one DSP and one parameter tree. They differ in connectors.
//! A model string says what was connected; it does not prove that a feature was
//! checked on that hardware.

#[derive(Debug, PartialEq)]
pub struct ModelFacts {
    /// The model as a person knows it.
    pub name: &'static str,
    /// Mic preamps on the console itself. Stagebox preamps are separate.
    pub local_inputs: u8,
    /// Line inputs in the `AUX` source group.
    pub aux_inputs: u8,
    /// Line outputs in the `AUX` output group.
    pub aux_outputs: u8,
    /// Lowest and highest gain of the local preamps and their step, in dB, where
    /// a console of this model told them.
    pub local_gain: Option<[f32; 3]>,
}

static WING: ModelFacts = ModelFacts {
    name: "WING",
    local_inputs: 8,
    aux_inputs: 8,
    aux_outputs: 8,
    local_gain: None,
};
static WING_BK: ModelFacts = ModelFacts {
    name: "WING Black",
    local_inputs: 8,
    aux_inputs: 8,
    aux_outputs: 8,
    local_gain: None,
};
static COMPACT: ModelFacts = ModelFacts {
    name: "WING Compact",
    local_inputs: 24,
    aux_inputs: 0,
    aux_outputs: 0,
    local_gain: Some([-2.5, 45., 2.5]),
};
static RACK: ModelFacts = ModelFacts {
    name: "WING Rack",
    local_inputs: 24,
    aux_inputs: 0,
    aux_outputs: 0,
    local_gain: None,
};

/// Every model with the name it reports, in the order people choose from.
pub static ALL: [(&str, &ModelFacts); 4] = [
    ("ngc-full", &WING),
    ("wing-bk", &WING_BK),
    ("wing-compact", &COMPACT),
    ("wing-rack", &RACK),
];

/// Facts for the model string in an identity reply. An unknown model has none,
/// and the driver refuses it.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    ALL.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(model))
        .map(|(_, facts)| *facts)
}

impl ModelFacts {
    /// Inputs of a source group. Only the console's own connectors differ
    /// between models.
    pub(crate) fn sources(&self, group: &str, shared: u8) -> u8 {
        match group {
            "LCL" => self.local_inputs,
            "AUX" => self.aux_inputs,
            _ => shared,
        }
    }

    /// Outputs of an output group.
    pub(crate) fn outputs(&self, group: &str, shared: u8) -> u8 {
        match group {
            "AUX" => self.aux_outputs,
            _ => shared,
        }
    }
}
