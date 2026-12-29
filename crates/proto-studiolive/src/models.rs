//! Model table and the facts read from a connected mixer.

/// Family name used in error text.
pub const FAMILY: &str = "PreSonus StudioLive";
pub const BRAND: &str = "PreSonus";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counts {
    pub line: usize,
    pub ret: usize,
    pub fxreturn: usize,
    pub sub: usize,
    pub aux: usize,
    pub fxbus: usize,
    pub mono: usize,
    pub dcas: usize,
}

pub const COUNTS_24R: Counts = Counts {
    line: 32,
    ret: 3,
    fxreturn: 4,
    sub: 4,
    aux: 16,
    fxbus: 4,
    mono: 0,
    dcas: 24,
};

pub const COUNTS_32R: Counts = Counts {
    line: 32,
    ret: 4,
    fxreturn: 4,
    sub: 4,
    aux: 16,
    fxbus: 4,
    mono: 0,
    dcas: 24,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableModel {
    pub name: &'static str,
    pub label: &'static str,
    pub counts: Option<Counts>,
}

static MODELS: [TableModel; 10] = [
    TableModel {
        name: "studiolive-16r",
        label: "StudioLive 16R",
        counts: None,
    },
    TableModel {
        name: "studiolive-24r",
        label: "StudioLive 24R",
        counts: Some(COUNTS_24R),
    },
    TableModel {
        name: "studiolive-32r",
        label: "StudioLive 32R",
        counts: Some(COUNTS_32R),
    },
    TableModel {
        name: "studiolive-16",
        label: "StudioLive 16",
        counts: None,
    },
    TableModel {
        name: "studiolive-24",
        label: "StudioLive 24",
        counts: None,
    },
    TableModel {
        name: "studiolive-32",
        label: "StudioLive 32",
        counts: None,
    },
    TableModel {
        name: "studiolive-32s",
        label: "StudioLive 32S",
        counts: None,
    },
    TableModel {
        name: "studiolive-32sx",
        label: "StudioLive 32SX",
        counts: None,
    },
    TableModel {
        name: "studiolive-32sc",
        label: "StudioLive 32SC",
        counts: Some(COUNTS_32R),
    },
    TableModel {
        name: "studiolive-64s",
        label: "StudioLive 64S",
        counts: None,
    },
];

/// Every known model, in the order people choose from.
pub static ALL: [&TableModel; 10] = [
    &MODELS[0],
    &MODELS[1],
    &MODELS[2],
    &MODELS[3],
    &MODELS[4],
    &MODELS[5],
    &MODELS[6],
    &MODELS[7],
    &MODELS[8],
    &MODELS[9],
];

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Known model whose label appears in a reported name, longest label first.
pub fn identify(raw: &str) -> Option<&'static TableModel> {
    let name = normalize(raw);
    if name.is_empty() {
        return None;
    }
    ALL.iter()
        .copied()
        .filter(|model| name.contains(&normalize(model.label)))
        .max_by_key(|model| normalize(model.label).len())
}

pub fn facts(model: &str) -> Option<&'static TableModel> {
    let key = normalize(model);
    if key.is_empty() {
        return None;
    }
    ALL.iter()
        .copied()
        .find(|model| normalize(model.name) == key || normalize(model.label) == key)
        .or_else(|| identify(model))
}

/// Whether a reported name belongs to the StudioLive family.
pub fn is_studio_live(raw: &str) -> bool {
    normalize(raw).starts_with("STUDIOLIVE")
}

/// Models that have counts for offline use.
pub fn offline_models() -> impl Iterator<Item = &'static TableModel> {
    ALL.iter().copied().filter(|model| model.counts.is_some())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Key of a known model, or the name the mixer gave.
    pub name: String,
    /// Label of a known model, or the name the mixer gave.
    pub label: String,
    pub brand: &'static str,
    pub known: bool,
    pub counts: Counts,
}

impl Facts {
    fn from_table(model: &TableModel, counts: Counts) -> Self {
        Self {
            name: model.name.to_string(),
            label: model.label.to_string(),
            brand: BRAND,
            known: true,
            counts,
        }
    }

    pub fn display_name(&self) -> String {
        if self.known {
            format!("{} {}", self.brand, self.label)
        } else {
            self.name.clone()
        }
    }
}

/// Facts for a connected mixer, with the counts read from its state.
pub fn session_facts(reported: &str, counts: Counts) -> Facts {
    if let Some(model) = identify(reported) {
        return Facts::from_table(model, counts);
    }
    let name = reported.trim();
    let name = if name.is_empty() { "StudioLive" } else { name };
    Facts {
        name: name.to_string(),
        label: name.to_string(),
        brand: BRAND,
        known: false,
        counts,
    }
}

/// Facts for a mixer before it connects: the StudioLive 32SC.
pub fn offline() -> Facts {
    Facts::from_table(&MODELS[8], COUNTS_32R)
}

/// Facts for a model with offline counts, by model key or label.
pub fn offline_facts(model: &str) -> Option<Facts> {
    let found = facts(model)?;
    let counts = found.counts?;
    Some(Facts::from_table(found, counts))
}

/// Name shown for a model or discovered mixer.
pub fn display_name(model: &str) -> String {
    match identify(model) {
        Some(found) => format!("{} {}", BRAND, found.label),
        None => model.to_string(),
    }
}

/// Label for the text a mixer reports about itself.
pub fn model_name(model: &str) -> String {
    identify(model).map_or_else(|| model.to_string(), |found| found.label.to_string())
}
