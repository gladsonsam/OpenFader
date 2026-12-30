//! Physical facts of the dLive. The MIDI protocol is the same for every rack,
//! so one entry covers the family.

pub struct ModelFacts {
    pub name: &'static str,
    pub label: &'static str,
    pub brand: &'static str,
    pub scenes: u16,
}

pub static DLIVE: ModelFacts = ModelFacts {
    name: "dlive",
    label: "dLive",
    brand: "Allen & Heath",
    scenes: 500,
};

pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    model.trim().eq_ignore_ascii_case(DLIVE.name).then_some(&DLIVE)
}

pub fn display_name(model: &str) -> String {
    facts(model).map_or_else(|| model.to_string(), |facts| format!("{} {}", facts.brand, facts.label))
}
