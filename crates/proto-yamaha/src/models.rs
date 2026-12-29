//! Physical facts for the Yamaha models.
//!
//! Every model difference lives here or in the parameter table. Names reported
//! over the wire come from `devinfo productname`; until that is known the
//! driver describes a TF5.

/// Family name used in error text.
pub const FAMILY: &str = "Yamaha";

/// Model bits used in parameter rows.
pub const TF1: u16 = 1;
pub const TF3: u16 = 2;
pub const TF5: u16 = 4;
pub const TFRACK: u16 = 8;
pub const DM3: u16 = 16;
pub const CL1: u16 = 32;
pub const CL3: u16 = 64;
pub const CL5: u16 = 128;
pub const QL1: u16 = 256;
pub const QL5: u16 = 512;
pub const DM7: u16 = 1024;
pub const DM7COMPACT: u16 = 2048;
pub const TF_MODELS: u16 = TF1 | TF3 | TF5 | TFRACK;
pub const CL_MODELS: u16 = CL1 | CL3 | CL5;
pub const QL_MODELS: u16 = QL1 | QL5;
pub const CLQL_MODELS: u16 = CL_MODELS | QL_MODELS;
pub const DM7_MODELS: u16 = DM7 | DM7COMPACT;
pub const ALL_MODELS: u16 = TF_MODELS | DM3 | CLQL_MODELS | DM7_MODELS;
pub const COUNT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    Tf1,
    Tf3,
    Tf5,
    TfRack,
    Dm3,
    Cl1,
    Cl3,
    Cl5,
    Ql1,
    Ql5,
    Dm7,
    Dm7Compact,
}

impl Model {
    pub const fn bit(self) -> u16 {
        match self {
            Model::Tf1 => TF1,
            Model::Tf3 => TF3,
            Model::Tf5 => TF5,
            Model::TfRack => TFRACK,
            Model::Dm3 => DM3,
            Model::Cl1 => CL1,
            Model::Cl3 => CL3,
            Model::Cl5 => CL5,
            Model::Ql1 => QL1,
            Model::Ql5 => QL5,
            Model::Dm7 => DM7,
            Model::Dm7Compact => DM7COMPACT,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// A scene place as the mixer names it: a bank and a number inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneRef {
    pub bank: u8,
    pub number: u16,
}

/// One colour of a model's palette: the word written to the mixer, the word
/// it reports, and the label people see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSwatch {
    pub word: &'static str,
    pub report: &'static str,
    pub label: &'static str,
    pub rgb: Option<u32>,
}

/// How a meter byte turns into dB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeterScale {
    /// Two hex digits, dB = value - 126, 127 counts as 0 dB.
    Standard,
    /// Two hex digits on the wider scale of the DM7.
    Wide,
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
    /// Address family of the mono master: its own `Mono` channel or `St`.
    pub mono_path: &'static str,
    /// X position of the mono master inside [`Self::mono_path`].
    pub mono_x: u16,
    /// Number of wire positions of the mono master strip.
    pub mono_positions: u16,
    /// Name shown for the mono master strip.
    pub mono_label: &'static str,
    /// Whether a send can go to the mono master.
    pub mono_send: bool,
    /// Address family of the mute group controls below `MIXER:Current/`.
    pub mute_group_path: &'static str,
    /// Scene bank names in order. One name is a single list.
    pub scene_names: &'static [&'static str],
    /// Places in one scene bank.
    pub scenes_per_bank: u16,
    /// First scene number in a bank; whole numbers when [`Self::scene_text`].
    pub scene_start: u16,
    /// Last scene number offered in a bank.
    pub scene_last: u16,
    /// Scene numbers are text such as `1.00`.
    pub scene_text: bool,
    /// Command names for the scene operations.
    pub scene_current: &'static str,
    pub scene_info: &'static str,
    pub scene_recall: &'static str,
    pub scene_store: &'static str,
    /// Notice of a scene change that carries a 0-based index instead of a number.
    pub scene_index_notice: Option<&'static str>,
    /// Whether a store notice may announce a scene change on the mixer.
    pub scene_store_notice: bool,
    /// Longest strip name that may be written.
    pub name_chars: u16,
    /// Whether head amp gain keeps whole dB steps.
    pub gain_whole_db: bool,
    /// Scale of the meter bytes.
    pub meter_scale: MeterScale,
}

static TF_COLORS: [ColorSwatch; 9] = [
    ColorSwatch {
        word: "Blue",
        report: "Blue",
        label: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Orange",
        report: "Orange",
        label: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Yellow",
        report: "Yellow",
        label: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Purple",
        report: "Purple",
        label: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "SkyBlue",
        report: "SkyBlue",
        label: "SkyBlue",
        rgb: Some(0x40b0ff),
    },
    ColorSwatch {
        word: "Pink",
        report: "Pink",
        label: "Pink",
        rgb: Some(0xff70b0),
    },
    ColorSwatch {
        word: "Red",
        report: "Red",
        label: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "Green",
        report: "Green",
        label: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "Off",
        report: "Off",
        label: "Off",
        rgb: None,
    },
];

static DM3_COLORS: [ColorSwatch; 11] = [
    ColorSwatch {
        word: "Blue",
        report: "Blue",
        label: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Green",
        report: "Green",
        label: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "Orange",
        report: "Orange",
        label: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Pink",
        report: "Pink",
        label: "Pink",
        rgb: Some(0xff70b0),
    },
    ColorSwatch {
        word: "Purple",
        report: "Purple",
        label: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "Red",
        report: "Red",
        label: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "SkyBlue",
        report: "SkyBlue",
        label: "SkyBlue",
        rgb: Some(0x40b0ff),
    },
    ColorSwatch {
        word: "Yellow",
        report: "Yellow",
        label: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Cyan",
        report: "Cyan",
        label: "Cyan",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Magenta",
        report: "Magenta",
        label: "Magenta",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Off",
        report: "Off",
        label: "Off",
        rgb: None,
    },
];

static CLQL_COLORS: [ColorSwatch; 9] = [
    ColorSwatch {
        word: "Blue",
        report: "Blue",
        label: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Orange",
        report: "Orange",
        label: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Yellow",
        report: "Yellow",
        label: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Purple",
        report: "Purple",
        label: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "Cyan",
        report: "Cyan",
        label: "Cyan",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Magenta",
        report: "Magenta",
        label: "Magenta",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Red",
        report: "Red",
        label: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "Green",
        report: "Green",
        label: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "Off",
        report: "Off",
        label: "Off",
        rgb: None,
    },
];

static DM7_COLORS: [ColorSwatch; 11] = [
    ColorSwatch {
        word: "Blue",
        report: "Blue",
        label: "Blue",
        rgb: Some(0x0000ff),
    },
    ColorSwatch {
        word: "Orange",
        report: "Orange",
        label: "Orange",
        rgb: Some(0xffa000),
    },
    ColorSwatch {
        word: "Yellow",
        report: "Yellow",
        label: "Yellow",
        rgb: Some(0xffff00),
    },
    ColorSwatch {
        word: "Purple",
        report: "Purple",
        label: "Purple",
        rgb: Some(0x800080),
    },
    ColorSwatch {
        word: "SkyBlue",
        report: "SkyBlue",
        label: "Cyan",
        rgb: Some(0x00ffff),
    },
    ColorSwatch {
        word: "Pink",
        report: "Pink",
        label: "Magenta",
        rgb: Some(0xff00ff),
    },
    ColorSwatch {
        word: "Red",
        report: "Red",
        label: "Red",
        rgb: Some(0xff0000),
    },
    ColorSwatch {
        word: "Green",
        report: "Green",
        label: "Green",
        rgb: Some(0x00e000),
    },
    ColorSwatch {
        word: "LightGreen",
        report: "LightGreen",
        label: "Lt Green",
        rgb: Some(0x80ff80),
    },
    ColorSwatch {
        word: "White",
        report: "White",
        label: "White",
        rgb: Some(0xffffff),
    },
    ColorSwatch {
        word: "Off",
        report: "OFF",
        label: "Off",
        rgb: None,
    },
];

static BANKED_SCENES: [&str; 2] = ["scene_a", "scene_b"];
static SINGLE_SCENE: [&str; 1] = ["MIXER:Lib/Scene"];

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
    mono_path: "Mono",
    mono_x: 0,
    mono_positions: 1,
    mono_label: "Sub",
    mono_send: true,
    mute_group_path: "MuteMaster",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 100,
    scene_start: 0,
    scene_last: 99,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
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
    mono_path: "Mono",
    mono_x: 0,
    mono_positions: 1,
    mono_label: "Sub",
    mono_send: true,
    mute_group_path: "MuteMaster",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 100,
    scene_start: 0,
    scene_last: 99,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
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
    mono_path: "Mono",
    mono_x: 0,
    mono_positions: 1,
    mono_label: "Sub",
    mono_send: true,
    mute_group_path: "MuteMaster",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 100,
    scene_start: 0,
    scene_last: 99,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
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
    mono_path: "Mono",
    mono_x: 0,
    mono_positions: 1,
    mono_label: "Sub",
    mono_send: true,
    mute_group_path: "MuteMaster",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 100,
    scene_start: 0,
    scene_last: 99,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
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
    mono_path: "Mono",
    mono_x: 0,
    mono_positions: 1,
    mono_label: "Sub",
    mono_send: false,
    mute_group_path: "MuteGrpCtrl",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 100,
    scene_start: 0,
    scene_last: 99,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: true,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static CL1_FACTS: ModelFacts = ModelFacts {
    model: Model::Cl1,
    name: "cl1",
    label: "CL1",
    brand: "Yamaha",
    inputs: 48,
    stereo_positions: 16,
    fx_returns: 0,
    mono_mixes: 24,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 8,
    mono: 1,
    main_positions: 2,
    dcas: 16,
    mute_groups: 8,
    colors: &CLQL_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 1,
    mono_label: "Mono",
    mono_send: false,
    mute_group_path: "MuteMaster",
    scene_names: &SINGLE_SCENE,
    scenes_per_bank: 301,
    scene_start: 0,
    scene_last: 300,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static CL3_FACTS: ModelFacts = ModelFacts {
    model: Model::Cl3,
    name: "cl3",
    label: "CL3",
    brand: "Yamaha",
    inputs: 64,
    stereo_positions: 16,
    fx_returns: 0,
    mono_mixes: 24,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 8,
    mono: 1,
    main_positions: 2,
    dcas: 16,
    mute_groups: 8,
    colors: &CLQL_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 1,
    mono_label: "Mono",
    mono_send: false,
    mute_group_path: "MuteMaster",
    scene_names: &SINGLE_SCENE,
    scenes_per_bank: 301,
    scene_start: 0,
    scene_last: 300,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static CL5_FACTS: ModelFacts = ModelFacts {
    model: Model::Cl5,
    name: "cl5",
    label: "CL5",
    brand: "Yamaha",
    inputs: 72,
    stereo_positions: 16,
    fx_returns: 0,
    mono_mixes: 24,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 8,
    mono: 1,
    main_positions: 2,
    dcas: 16,
    mute_groups: 8,
    colors: &CLQL_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 1,
    mono_label: "Mono",
    mono_send: false,
    mute_group_path: "MuteMaster",
    scene_names: &SINGLE_SCENE,
    scenes_per_bank: 301,
    scene_start: 0,
    scene_last: 300,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static QL1_FACTS: ModelFacts = ModelFacts {
    model: Model::Ql1,
    name: "ql1",
    label: "QL1",
    brand: "Yamaha",
    inputs: 32,
    stereo_positions: 16,
    fx_returns: 0,
    mono_mixes: 16,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 8,
    mono: 1,
    main_positions: 2,
    dcas: 16,
    mute_groups: 8,
    colors: &CLQL_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 1,
    mono_label: "Mono",
    mono_send: false,
    mute_group_path: "MuteMaster",
    scene_names: &SINGLE_SCENE,
    scenes_per_bank: 301,
    scene_start: 0,
    scene_last: 300,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static QL5_FACTS: ModelFacts = ModelFacts {
    model: Model::Ql5,
    name: "ql5",
    label: "QL5",
    brand: "Yamaha",
    inputs: 64,
    stereo_positions: 16,
    fx_returns: 0,
    mono_mixes: 16,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 8,
    mono: 1,
    main_positions: 2,
    dcas: 16,
    mute_groups: 8,
    colors: &CLQL_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 1,
    mono_label: "Mono",
    mono_send: false,
    mute_group_path: "MuteMaster",
    scene_names: &SINGLE_SCENE,
    scenes_per_bank: 301,
    scene_start: 0,
    scene_last: 300,
    scene_text: false,
    scene_current: "sscurrent_ex",
    scene_info: "ssinfo_ex",
    scene_recall: "ssrecall_ex",
    scene_store: "ssupdate_ex",
    scene_index_notice: None,
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: false,
    meter_scale: MeterScale::Standard,
};

static DM7_FACTS: ModelFacts = ModelFacts {
    model: Model::Dm7,
    name: "dm7",
    label: "DM7",
    brand: "Yamaha",
    inputs: 120,
    stereo_positions: 0,
    fx_returns: 0,
    mono_mixes: 48,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 12,
    mono: 1,
    main_positions: 2,
    dcas: 24,
    mute_groups: 12,
    colors: &DM7_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 2,
    mono_label: "Stereo B",
    mono_send: false,
    mute_group_path: "MuteGrpCtrl",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 500,
    scene_start: 1,
    scene_last: 499,
    scene_text: true,
    scene_current: "sscurrentt_ex",
    scene_info: "ssinfot_ex",
    scene_recall: "ssrecallt_ex",
    scene_store: "ssupdatet_ex",
    scene_index_notice: Some("sscurrent_ex"),
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: true,
    meter_scale: MeterScale::Wide,
};

static DM7COMPACT_FACTS: ModelFacts = ModelFacts {
    model: Model::Dm7Compact,
    name: "dm7compact",
    label: "DM7 Compact",
    brand: "Yamaha",
    inputs: 72,
    stereo_positions: 0,
    fx_returns: 0,
    mono_mixes: 48,
    stereo_mixes: 0,
    fx_sends: 0,
    matrices: 12,
    mono: 1,
    main_positions: 2,
    dcas: 24,
    mute_groups: 12,
    colors: &DM7_COLORS,
    mix_prefix: "Mix",
    mono_path: "St",
    mono_x: 2,
    mono_positions: 2,
    mono_label: "Stereo B",
    mono_send: false,
    mute_group_path: "MuteGrpCtrl",
    scene_names: &BANKED_SCENES,
    scenes_per_bank: 500,
    scene_start: 1,
    scene_last: 499,
    scene_text: true,
    scene_current: "sscurrentt_ex",
    scene_info: "ssinfot_ex",
    scene_recall: "ssrecallt_ex",
    scene_store: "ssupdatet_ex",
    scene_index_notice: Some("sscurrent_ex"),
    scene_store_notice: false,
    name_chars: 8,
    gain_whole_db: true,
    meter_scale: MeterScale::Wide,
};

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; COUNT] = [
    &TF1_FACTS,
    &TF3_FACTS,
    &TF5_FACTS,
    &TFRACK_FACTS,
    &DM3_FACTS,
    &CL1_FACTS,
    &CL3_FACTS,
    &CL5_FACTS,
    &QL1_FACTS,
    &QL5_FACTS,
    &DM7_FACTS,
    &DM7COMPACT_FACTS,
];

/// Facts for the model string that our own interfaces use.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let trimmed = model.trim();
    let name = trimmed.to_ascii_lowercase();
    ALL.iter()
        .copied()
        .find(|facts| facts.name == name.as_str() || facts.label.eq_ignore_ascii_case(trimmed))
}

fn normalized_product(productname: &str) -> String {
    productname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Whether the product name only says DM7, so the input count has to choose.
pub fn dm7_probe_needed(productname: &str) -> bool {
    let normalized = normalized_product(productname);
    normalized.contains("DM7")
        && !normalized.contains("DM7C")
        && !normalized.contains("COMPACT")
}

/// Model named by the product name the mixer reports. Exact strings are not
/// documented, so only the distinguishable letters and digits are used.
pub fn identify(productname: &str) -> Option<&'static ModelFacts> {
    let normalized = normalized_product(productname);
    if normalized.contains("DM7") {
        if normalized.contains("DM7C") || normalized.contains("COMPACT") {
            return Some(&DM7COMPACT_FACTS);
        }
        return None;
    }
    let candidates: [(&str, &'static ModelFacts); 10] = [
        ("TFRACK", &TFRACK_FACTS),
        ("DM3", &DM3_FACTS),
        ("CL1", &CL1_FACTS),
        ("CL3", &CL3_FACTS),
        ("CL5", &CL5_FACTS),
        ("QL1", &QL1_FACTS),
        ("QL5", &QL5_FACTS),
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

/// The CL or QL named by the probe answers.
pub fn from_clql_probe(
    inputs_71: bool,
    inputs_63: bool,
    inputs_47: bool,
    mix_23: bool,
) -> &'static ModelFacts {
    if inputs_71 {
        &CL5_FACTS
    } else if inputs_63 {
        if mix_23 {
            &CL3_FACTS
        } else {
            &QL5_FACTS
        }
    } else if inputs_47 {
        &CL1_FACTS
    } else {
        &QL1_FACTS
    }
}

/// The DM7 named by the probe answer about its last input.
pub fn from_dm7_inputs(inputs_119: bool) -> &'static ModelFacts {
    if inputs_119 {
        &DM7_FACTS
    } else {
        &DM7COMPACT_FACTS
    }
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
        self.colors
            .iter()
            .position(|color| color.word == word || color.report == word)
    }

    fn scene_numbers_per_bank(&self) -> u16 {
        self.scene_last
            .checked_sub(self.scene_start)
            .and_then(|span| span.checked_add(1))
            .unwrap_or(0)
    }

    pub fn scene_count(&self) -> u16 {
        u16::try_from(self.scene_names.len())
            .ok()
            .and_then(|banks| banks.checked_mul(self.scene_numbers_per_bank()))
            .unwrap_or(0)
    }

    /// Bank and number of one place in the shared scene list.
    pub fn scene_ref(&self, slot: u16) -> Option<SceneRef> {
        let per_bank = self.scene_numbers_per_bank();
        if slot >= self.scene_count() || per_bank == 0 {
            return None;
        }
        Some(SceneRef {
            bank: u8::try_from(slot / per_bank).ok()?,
            number: self.scene_start.checked_add(slot % per_bank)?,
        })
    }

    pub fn scene_slot(&self, scene: SceneRef) -> Option<u16> {
        let offset = scene.number.checked_sub(self.scene_start)?;
        if usize::from(scene.bank) >= self.scene_names.len()
            || offset >= self.scene_numbers_per_bank()
        {
            return None;
        }
        u16::from(scene.bank)
            .checked_mul(self.scene_numbers_per_bank())?
            .checked_add(offset)
    }

    /// Scene number as the wire carries it.
    pub fn scene_number_text(&self, number: u16) -> String {
        if self.scene_text {
            format!("\"{number}.00\"")
        } else {
            number.to_string()
        }
    }

    /// Parse the number field of a scene answer or notice.
    pub fn parse_scene_number(&self, token: &str) -> Option<u16> {
        if self.scene_text {
            let whole = token.strip_suffix(".00")?;
            if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            whole.parse::<u16>().ok()
        } else {
            token.parse::<u16>().ok()
        }
    }

    pub fn scene_target(&self, bank: u8) -> Option<&'static str> {
        self.scene_names.get(usize::from(bank)).copied()
    }

    /// The place named by the fields after a scene command.
    pub fn scene_from_fields(&self, fields: &[String]) -> Option<SceneRef> {
        let name = fields.first()?.as_str();
        let bank = u8::try_from(self.scene_names.iter().position(|known| *known == name)?).ok()?;
        let number = self.parse_scene_number(fields.get(1)?)?;
        let offset = number.checked_sub(self.scene_start)?;
        (offset < self.scene_numbers_per_bank()).then_some(SceneRef { bank, number })
    }
}
