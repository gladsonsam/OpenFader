//! Physical facts for the Yamaha models.
//!
//! Every model difference lives here or in the parameter table. Names reported
//! over the wire come from `devinfo productname`; until that is known the
//! driver describes a TF5.

/// Family name used in error text.
pub const FAMILY: &str = "Yamaha";

/// Model bits used in parameter rows.
pub const TF1: u8 = 1;
pub const TF3: u8 = 2;
pub const TF5: u8 = 4;
pub const TFRACK: u8 = 8;
pub const DM3: u8 = 16;
pub const TF_MODELS: u8 = TF1 | TF3 | TF5 | TFRACK;
pub const ALL_MODELS: u8 = TF_MODELS | DM3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    Tf1,
    Tf3,
    Tf5,
    TfRack,
    Dm3,
}

impl Model {
    pub const fn bit(self) -> u8 {
        match self {
            Model::Tf1 => TF1,
            Model::Tf3 => TF3,
            Model::Tf5 => TF5,
            Model::TfRack => TFRACK,
            Model::Dm3 => DM3,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// One colour word of a model's palette. An unknown word reads as off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSwatch {
    pub word: &'static str,
    pub rgb: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub model: Model,
    pub name: &'static str,
    pub label: &'static str,
    pub brand: &'static str,
    pub inputs: u16,
    pub stereo_positions: u16,
    pub fx_returns: u16,
    pub mono_mixes: u16,
    pub stereo_mixes: u16,
    pub fx_sends: u16,
    pub matrices: u16,
    pub mono: u16,
    pub main_positions: u16,
    pub dcas: u16,
    pub mute_groups: u16,
    pub colors: &'static [ColorSwatch],
    pub mix_prefix: &'static str,
}

static TF_COLORS: [ColorSwatch; 9] = [
    ColorSwatch {
        word: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "SkyBlue",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Pink",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "Off",
        rgb: None,
    },
];

static DM3_COLORS: [ColorSwatch; 11] = [
    ColorSwatch {
        word: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Pink",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "SkyBlue",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Cyan",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Magenta",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Off",
        rgb: None,
    },
];

static TF1_FACTS: ModelFacts = ModelFacts {
    model: Model::Tf1,
    name: "tf1",
    label: "TF1",
    brand: "Yamaha",
    inputs: 32,
    stereo_positions: 4,
    fx_returns: 4,
    mono_mixes: 8,
    stereo_mixes: 6,
    fx_sends: 0,
    matrices: 4,
    mono: 1,
    main_positions: 2,
    dcas: 8,
    mute_groups: 6,
    colors: &TF_COLORS,
    mix_prefix: "Aux",
};

static TF3_FACTS: ModelFacts = ModelFacts {
    model: Model::Tf3,
    name: "tf3",
    label: "TF3",
    brand: "Yamaha",
    inputs: 40,
    stereo_positions: 4,
    fx_returns: 4,
    mono_mixes: 8,
    stereo_mixes: 6,
    fx_sends: 0,
    matrices: 4,
    mono: 1,
    main_positions: 2,
    dcas: 8,
    mute_groups: 6,
    colors: &TF_COLORS,
    mix_prefix: "Aux",
};

static TF5_FACTS: ModelFacts = ModelFacts {
    model: Model::Tf5,
    name: "tf5",
    label: "TF5",
    brand: "Yamaha",
    inputs: 40,
    stereo_positions: 4,
    fx_returns: 4,
    mono_mixes: 8,
    stereo_mixes: 6,
    fx_sends: 0,
    matrices: 4,
    mono: 1,
    main_positions: 2,
    dcas: 8,
    mute_groups: 6,
    colors: &TF_COLORS,
    mix_prefix: "Aux",
};

static TFRACK_FACTS: ModelFacts = ModelFacts {
    model: Model::TfRack,
    name: "tfrack",
    label: "TF-RACK",
    brand: "Yamaha",
    inputs: 32,
    stereo_positions: 4,
    fx_returns: 4,
    mono_mixes: 8,
    stereo_mixes: 6,
    fx_sends: 0,
    matrices: 4,
    mono: 1,
    main_positions: 2,
    dcas: 8,
    mute_groups: 6,
    colors: &TF_COLORS,
    mix_prefix: "Aux",
};

static DM3_FACTS: ModelFacts = ModelFacts {
    model: Model::Dm3,
    name: "dm3",
    label: "DM3",
    brand: "Yamaha",
    inputs: 16,
    stereo_positions: 2,
    fx_returns: 4,
    mono_mixes: 6,
    stereo_mixes: 0,
    fx_sends: 2,
    matrices: 2,
    mono: 0,
    main_positions: 2,
    dcas: 0,
    mute_groups: 6,
    colors: &DM3_COLORS,
    mix_prefix: "Mix",
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 5] = [
    &TF1_FACTS,
    &TF3_FACTS,
    &TF5_FACTS,
    &TFRACK_FACTS,
    &DM3_FACTS,
];

/// Facts for the model string that our own interfaces use.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let trimmed = model.trim();
    let name = trimmed.to_ascii_lowercase();
    ALL.iter()
        .copied()
        .find(|facts| facts.name == name.as_str() || facts.label.eq_ignore_ascii_case(trimmed))
}

/// Model named by the product name the mixer reports. Exact strings are not
/// documented, so only the distinguishable letters and digits are used.
pub fn identify(productname: &str) -> Option<&'static ModelFacts> {
    let normalized: String = productname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let candidates: [(&str, &'static ModelFacts); 5] = [
        ("TFRACK", &TFRACK_FACTS),
        ("DM3", &DM3_FACTS),
        ("TF1", &TF1_FACTS),
        ("TF3", &TF3_FACTS),
        ("TF5", &TF5_FACTS),
    ];
    for (token, facts) in candidates {
        let ends_with_digit = token.as_bytes().last().is_some_and(|b| b.is_ascii_digit());
        let mut start = 0;
        while let Some(offset) = normalized[start..].find(token) {
            let end = start + offset + token.len();
            let followed_by_digit = normalized
                .as_bytes()
                .get(end)
                .is_some_and(|b| b.is_ascii_digit());
            if !ends_with_digit || !followed_by_digit {
                return Some(facts);
            }
            start = end;
        }
    }
    None
}

/// A TF whose input count was measured by asking the mixer.
pub fn from_tf_inputs(inputs_40: bool) -> &'static ModelFacts {
    if inputs_40 {
        &TF5_FACTS
    } else {
        &TF1_FACTS
    }
}

/// The DM3 facts used by the probe fallback.
pub fn dm3() -> &'static ModelFacts {
    &DM3_FACTS
}

/// Facts for a mixer before it connects: the TF5.
pub fn offline() -> &'static ModelFacts {
    &TF5_FACTS
}

/// Name shown for a model or discovered mixer.
pub fn display_name(model: &str) -> String {
    match facts(model) {
        Some(facts) => format!("{} {}", facts.brand, facts.label),
        None => model.to_string(),
    }
}

impl ModelFacts {
    pub fn color_index(&self, word: &str) -> Option<usize> {
        self.colors.iter().position(|color| color.word == word)
    }

    pub fn off_index(&self) -> usize {
        self.color_index("Off").unwrap_or(self.colors.len().saturating_sub(1))
    }
}
