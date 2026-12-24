//! Sources and destinations of the routing pages, as the protocol names them.
use crate::{addrs, models::ModelFacts};
use openfader_core::routing::OutputPlane;

/// Input-bank feeds (wire int `0..23`). Document v4.09-02 §routing.
pub const ROUTING_IN: &[&str] = &[
    "AN1-8",
    "AN9-16",
    "AN17-24",
    "AN25-32",
    "A1-8",
    "A9-16",
    "A17-24",
    "A25-32",
    "A33-40",
    "A41-48",
    "B1-8",
    "B9-16",
    "B17-24",
    "B25-32",
    "B33-40",
    "B41-48",
    "CARD1-8",
    "CARD9-16",
    "CARD17-24",
    "CARD25-32",
    "UIN1-8",
    "UIN9-16",
    "UIN17-24",
    "UIN25-32",
];
/// Aux-bank feeds (wire int `0..15`). Index 0 stays `AUX1-4` for backward
/// compatibility even though it feeds AUX 1..6 (document footnote).
pub const ROUTING_IN_AUX: &[&str] = &[
    "AUX1-4", "AN1-2", "AN1-4", "AN1-6", "A1-2", "A1-4", "A1-6", "B1-2", "B1-4", "B1-6", "CARD1-2",
    "CARD1-4", "CARD1-6", "UIN1-2", "UIN1-4", "UIN1-6",
];
/// AES50 port feeds (wire int `0..35`). Document v4.09-02 §routing.
pub const ROUTING_AES: &[&str] = &[
    "AN1-8",
    "AN9-16",
    "AN17-24",
    "AN25-32",
    "A1-8",
    "A9-16",
    "A17-24",
    "A25-32",
    "A33-40",
    "A41-48",
    "B1-8",
    "B9-16",
    "B17-24",
    "B25-32",
    "B33-40",
    "B41-48",
    "CARD1-8",
    "CARD9-16",
    "CARD17-24",
    "CARD25-32",
    "OUT1-8",
    "OUT9-16",
    "P161-8",
    "P169-16",
    "AUX1-6/Mon",
    "AuxIN1-6/TB",
    "UOUT1-8",
    "UOUT9-16",
    "UOUT17-24",
    "UOUT25-32",
    "UOUT33-40",
    "UOUT41-48",
    "UIN1-8",
    "UIN9-16",
    "UIN17-24",
    "UIN25-32",
];
/// Physical-output bank feeds, low nibbles (wire int `0..35`).
pub const ROUTING_OUT_A: &[&str] = &[
    "AN1-4",
    "AN9-12",
    "AN17-20",
    "AN25-28",
    "A1-4",
    "A9-12",
    "A17-20",
    "A25-28",
    "A33-36",
    "A41-44",
    "B1-4",
    "B9-12",
    "B17-20",
    "B25-28",
    "B33-36",
    "B41-44",
    "CARD1-4",
    "CARD9-12",
    "CARD17-20",
    "CARD25-28",
    "OUT1-4",
    "OUT9-12",
    "P161-4",
    "P169-12",
    "AUX/CR",
    "AUX/TB",
    "UOUT1-4",
    "UOUT9-12",
    "UOUT17-20",
    "UOUT25-28",
    "UOUT33-36",
    "UOUT41-44",
    "UIN1-4",
    "UIN9-12",
    "UIN17-20",
    "UIN25-28",
];
/// Physical-output bank feeds, high nibbles (wire int `0..35`).
pub const ROUTING_OUT_B: &[&str] = &[
    "AN5-8",
    "AN13-16",
    "AN21-24",
    "AN29-32",
    "A5-8",
    "A13-16",
    "A21-24",
    "A29-32",
    "A37-40",
    "A45-48",
    "B5-8",
    "B13-16",
    "B21-24",
    "B29-32",
    "B37-40",
    "B45-48",
    "CARD5-8",
    "CARD13-16",
    "CARD21-24",
    "CARD29-32",
    "OUT5-8",
    "OUT13-16",
    "P165-8",
    "P1613-16",
    "AUX/CR",
    "AUX/TB",
    "UOUT5-8",
    "UOUT13-16",
    "UOUT21-24",
    "UOUT29-32",
    "UOUT37-40",
    "UOUT45-48",
    "UIN5-8",
    "UIN13-16",
    "UIN21-24",
    "UIN29-32",
];

/// REC/PLAY bank selector (wire int `0..1`).
pub const ROUTSWITCH: &[&str] = &["REC", "PLAY"];

/// Input source selector groups behind the routing plane
/// (`(key, label, 1-based socket count)`; wire int is the running sum with
/// `0` = cleared). Canonical patch labels are `{Group} {index}`.
pub const INPUT_SOURCE_GROUPS: &[(&str, &str, usize)] = &[
    ("In", "Channels", 32),
    ("Aux", "Aux inputs", 6),
    ("USB", "USB returns", 2),
    ("Fx", "FX returns", 8),
    ("Bus", "Mix buses", 16),
];

/// What the mixer calls each input source, in the order of `INPUT_SOURCE_GROUPS`.
pub fn input_source_names(group: &str, count: usize) -> Vec<String> {
    (1..=count)
        .map(|n| match group {
            "In" => format!("In {n:02}"),
            "Bus" => format!("Bus {n:02}"),
            "USB" => format!("USB {}", if n == 1 { "L" } else { "R" }),
            "Fx" => format!("Fx {}{}", n.div_ceil(2), if n % 2 == 1 { "L" } else { "R" }),
            _ => format!("{group} {n}"),
        })
        .collect()
}

/// The socket at `offset` in a bank such as `A17-24`, as the routing pages of the
/// mixer name it. `None` where the bank is too short.
pub(super) fn bank_socket(bank: &str, offset: usize) -> Option<(&'static str, usize)> {
    let digits = bank.find(|c: char| c.is_ascii_digit())?;
    let (first, last) = bank[digits..].split_once('-')?;
    let (first, mut last) = (first.parse::<usize>().ok()?, last.parse::<usize>().ok()?);
    let kind = match &bank[..digits] {
        "AN" => "Local In",
        "A" => "AES50 A",
        "B" => "AES50 B",
        "CARD" => "Card",
        "UIN" => "User In",
        "AUX" => {
            // The document calls it AUX1-4 but it holds all six.
            last = 6;
            "Aux In"
        }
        _ => return None,
    };
    let socket = first + offset;
    (socket <= last).then_some((kind, socket))
}

/// Canonical label for an input-source wire int (`0` = cleared).
pub fn input_source_label(index: i32) -> anyhow::Result<String> {
    if index == 0 {
        return Ok("-".to_string());
    }
    anyhow::ensure!(index > 0, "x32: input source {index} out of range 0..64");
    let mut raw = index;
    for (key, _, count) in INPUT_SOURCE_GROUPS {
        if raw <= *count as i32 {
            return Ok(format!("{key} {raw}"));
        }
        raw -= *count as i32;
    }
    anyhow::bail!("x32: input source {index} out of range 0..64")
}

/// Wire int for a canonical input-source patch (`group` + 1-based `index`).
pub fn input_source_index(group: &str, index: u8) -> anyhow::Result<i32> {
    let mut base = 0;
    for (key, _, count) in INPUT_SOURCE_GROUPS {
        if *key == group {
            anyhow::ensure!(
                (1..=*count as u8).contains(&index),
                "x32: source index out of range"
            );
            return Ok(base + i32::from(index));
        }
        base += *count as i32;
    }
    anyhow::bail!("x32: unknown source group {group:?}")
}

/// `/config/userrout/out/NN` label (wire int `0..208`).
pub fn userrout_out_label(index: i32) -> anyhow::Result<String> {
    grouped_source_label(USERROUT_OUT_GROUPS, index)
        .ok_or_else(|| anyhow::anyhow!("x32: userrout out {index} out of range 0..208"))
}

/// `/config/userrout/in/NN` label (wire int `0..168`).
pub fn userrout_in_label(index: i32) -> anyhow::Result<String> {
    grouped_source_label(USERROUT_IN_GROUPS, index)
        .ok_or_else(|| anyhow::anyhow!("x32: userrout in {index} out of range 0..168"))
}

/// Canonical `{Group} {index}` label for a wire int in a running-sum group
/// table whose first group starts at wire `0`. The shared capture/recall
/// path parses every output source as `{Group} {index}`.
pub(crate) fn grouped_source_label(groups: &[(&str, &str, usize)], index: i32) -> Option<String> {
    let mut raw = usize::try_from(index).ok()?;
    for (key, _, count) in groups {
        if raw < *count {
            return Some(format!("{key} {}", raw + 1));
        }
        raw -= count;
    }
    None
}

/// Source groups for the `/outputs/*` patch planes (counts sum to 77).
pub const OUTPUT_SOURCE_GROUPS: &[(&str, &str, usize)] = &[
    ("Off", "Off", 1),
    ("Main", "Main L/R/M-C", 3),
    ("MixBus", "Mix buses", 16),
    ("Matrix", "Matrices", 6),
    ("DirCh", "Direct out channels", 32),
    ("DirAux", "Direct out aux", 8),
    ("DirFx", "Direct out FX", 8),
    ("Monitor", "Monitor", 2),
    ("Talkback", "Talkback", 1),
];

/// Source groups for `/config/userrout/out/*` (counts sum to 209).
pub const USERROUT_OUT_GROUPS: &[(&str, &str, usize)] = &[
    ("Off", "Off", 1),
    ("Local", "Local inputs", 32),
    ("AesA", "AES50-A", 48),
    ("AesB", "AES50-B", 48),
    ("Card", "Card inputs", 32),
    ("AuxIn", "Aux inputs", 6),
    ("Talkback", "Talkback", 2),
    ("Output", "Outputs", 16),
    ("P16", "P16", 16),
    ("AuxOut", "Aux outputs", 6),
    ("Monitor", "Monitor", 2),
];

/// Source groups for `/config/userrout/in/*` (counts sum to 169).
pub const USERROUT_IN_GROUPS: &[(&str, &str, usize)] = &[
    ("Off", "Off", 1),
    ("Local", "Local inputs", 32),
    ("AesA", "AES50-A", 48),
    ("AesB", "AES50-B", 48),
    ("Card", "Card inputs", 32),
    ("AuxIn", "Aux inputs", 6),
    ("Talkback", "Talkback", 2),
];

/// Source groups for the `/fx/N/source/l|r` insert-source selectors
/// (slots 1..4 × sides L/R = 8 routes). Canonical labels are 1-based
/// `{Source} {index}` (`Source 1` = native `INS` = wire `0`); the
/// `options` list carries the native desk-facing labels
/// (`crate::addrs::FX_SOURCES`) for display.
pub const FX_SOURCE_GROUPS: &[(&str, &str, usize)] =
    &[("Source", "FX source", addrs::FX_SOURCES.len())];

/// Every FX insert-source route id (`fx/source/NN/l|r`, 8 total).
pub fn fx_source_ids() -> Vec<String> {
    let mut ids = Vec::with_capacity(8);
    for slot in 1..=addrs::FX_SOURCE_SLOTS {
        for side in ["l", "r"] {
            ids.push(format!("fx/source/{slot:02}/{side}"));
        }
    }
    ids
}

/// Output-patch + user planes for the engine `output_planes` helper.
/// Routing *bank* planes (`routing/*`) are described separately by
/// [`BANK_PLANES`]: their sockets take one bank enum each, so the engine
/// registry builds their caps by hand (with explicit option labels)
/// instead of the numbered-socket helper.
pub fn planes() -> Vec<OutputPlane> {
    let mut planes: Vec<OutputPlane> = addrs::OUTPUT_PLANES
        .iter()
        .map(|(plane, label, count, _)| OutputPlane {
            key: match *plane {
                "main" => "outputs/main",
                "aux" => "outputs/aux",
                "p16" => "outputs/p16",
                "aes" => "outputs/aes",
                _ => "outputs/rec",
            },
            label,
            count: *count,
            clearable: false,
            sources: OUTPUT_SOURCE_GROUPS.to_vec(),
        })
        .collect();
    planes.extend(
        [
            ("userrout/out", "User outputs", 48, USERROUT_OUT_GROUPS),
            ("userrout/in", "User inputs", 32, USERROUT_IN_GROUPS),
        ]
        .into_iter()
        .map(|(key, label, count, groups)| OutputPlane {
            key,
            label,
            count,
            clearable: false,
            sources: groups.to_vec(),
        }),
    );
    planes
}

/// 1-based positions of the sources in one group whose connectors this model
/// does not have. The desk still accepts them and plays silence.
pub fn missing_sources(model: &ModelFacts, group: &str, options: &[String]) -> Vec<usize> {
    let after = |have: u16, all: u16| (usize::from(have) + 1..=usize::from(all)).collect();
    match group {
        "Local" => after(model.local_inputs, 32),
        "AuxIn" => after(model.aux_inputs, 6),
        "Bank" => options
            .iter()
            .enumerate()
            .filter(|(_, option)| !bank_fits(model, option))
            .map(|(index, _)| index + 1)
            .collect(),
        _ => Vec::new(),
    }
}

/// The words for a bank, an effect source or a routing mode, whose short names are
/// the ones of the protocol. An unknown name shows as it is.
pub fn source_words(name: &str) -> String {
    let words = match name {
        "INS" => "Insert",
        "M/C" => "Main M/C",
        "REC" => "Record",
        "PLAY" => "Playback",
        // The document calls it AUX1-4 but it holds all six.
        "AUX1-4" => "Aux In 1-6",
        "AUX1-6/Mon" => "Aux Out 1-6, monitor",
        "AuxIN1-6/TB" => "Aux In 1-6, talkback",
        "AUX/CR" => "Aux, control room",
        "AUX/TB" => "Aux, talkback",
        _ => "",
    };
    if !words.is_empty() {
        return words.into();
    }
    // The name of these ends with a digit.
    if let Some(range) = name.strip_prefix("P16") {
        return format!("P16 {range}");
    }
    let Some(at) = name.find(|c: char| c.is_ascii_digit()) else {
        return name.into();
    };
    let (kind, range) = name.split_at(at);
    let kind = match kind {
        "MIX" => "Bus",
        "AN" => "Local In",
        "A" => "AES50 A",
        "B" => "AES50 B",
        "CARD" => "Card",
        "UIN" => "User In",
        "OUT" => "Out",
        "UOUT" => "User Out",
        _ => return name.into(),
    };
    format!("{kind} {range}")
}

/// False when a bank starts past the last local input of this model.
fn bank_fits(model: &ModelFacts, option: &str) -> bool {
    if option == "AUX1-4" {
        return model.aux_inputs > 0;
    }
    let first = option
        .strip_prefix("AN")
        .and_then(|range| range.split('-').next()?.parse::<u16>().ok());
    first.is_none_or(|first| first <= model.local_inputs)
}

/// False for a destination whose sockets this model does not have.
pub fn destination_fits(model: &ModelFacts, id: &str) -> bool {
    match id {
        "routing/out-a/01" => model.local_outputs > 0,
        "routing/out-b/01" => model.local_outputs > 4,
        "routing/out-a/02" => model.local_outputs > 8,
        "routing/out-b/02" => model.local_outputs > 12,
        _ => !id.starts_with("outputs/aes/") || model.has_aes_output(),
    }
}

/// One routing-bank destination: the engine-facing socket identity is
/// `Bank {n}` (1-based into `options`); `options` carries the desk-facing
/// bank labels for display.
pub struct BankDest {
    pub id: &'static str,
    pub label: &'static str,
    pub target: &'static str,
    pub options: &'static [&'static str],
}

impl BankDest {
    /// Canonical group identity consumed by the shared `{Group} {index}`
    /// contract. The REC/PLAY selector uses Mode; block feeds use Bank.
    pub fn source_group(&self) -> &'static str {
        if self.id == "routing/mode/01" {
            "Mode"
        } else {
            "Bank"
        }
    }
}

/// One routing-bank plane descriptor for hand-built registry caps.
pub struct BankPlane {
    pub key: &'static str,
    pub label: &'static str,
    pub destinations: &'static [BankDest],
}

/// Routing-bank planes: input/playback bank feeds, digital-port feeds,
/// physical-output bank feeds and the REC/PLAY selector. Slot→bank maps:
/// `routing/in|play/01..04` = banks `1-8..25-32`; `routing/out-a/01|02`
/// = `OUT/1-4|9-12`; `routing/out-b/01|02` = `OUT/5-8|13-16`.
pub const BANK_PLANES: &[BankPlane] = &[
    BankPlane {
        key: "routing/in",
        label: "Input banks",
        destinations: &[
            BankDest {
                id: "routing/in/01",
                label: "Inputs 1-8",
                target: "in",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/in/02",
                label: "Inputs 9-16",
                target: "in",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/in/03",
                label: "Inputs 17-24",
                target: "in",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/in/04",
                label: "Inputs 25-32",
                target: "in",
                options: ROUTING_IN,
            },
        ],
    },
    BankPlane {
        key: "routing/play",
        label: "Playback banks",
        destinations: &[
            BankDest {
                id: "routing/play/01",
                label: "Playback 1-8",
                target: "play",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/play/02",
                label: "Playback 9-16",
                target: "play",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/play/03",
                label: "Playback 17-24",
                target: "play",
                options: ROUTING_IN,
            },
            BankDest {
                id: "routing/play/04",
                label: "Playback 25-32",
                target: "play",
                options: ROUTING_IN,
            },
        ],
    },
    BankPlane {
        key: "routing/inaux",
        label: "Aux input bank",
        destinations: &[BankDest {
            id: "routing/inaux/01",
            label: "Aux inputs",
            target: "inaux",
            options: ROUTING_IN_AUX,
        }],
    },
    BankPlane {
        key: "routing/playaux",
        label: "Playback aux bank",
        destinations: &[BankDest {
            id: "routing/playaux/01",
            label: "Playback aux",
            target: "playaux",
            options: ROUTING_IN_AUX,
        }],
    },
    BankPlane {
        key: "routing/aes50a",
        label: "AES50-A banks",
        destinations: &[
            BankDest {
                id: "routing/aes50a/01",
                label: "AES50-A 1-8",
                target: "aes50a",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50a/02",
                label: "AES50-A 9-16",
                target: "aes50a",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50a/03",
                label: "AES50-A 17-24",
                target: "aes50a",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50a/04",
                label: "AES50-A 25-32",
                target: "aes50a",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50a/05",
                label: "AES50-A 33-40",
                target: "aes50a",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50a/06",
                label: "AES50-A 41-48",
                target: "aes50a",
                options: ROUTING_AES,
            },
        ],
    },
    BankPlane {
        key: "routing/aes50b",
        label: "AES50-B banks",
        destinations: &[
            BankDest {
                id: "routing/aes50b/01",
                label: "AES50-B 1-8",
                target: "aes50b",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50b/02",
                label: "AES50-B 9-16",
                target: "aes50b",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50b/03",
                label: "AES50-B 17-24",
                target: "aes50b",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50b/04",
                label: "AES50-B 25-32",
                target: "aes50b",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50b/05",
                label: "AES50-B 33-40",
                target: "aes50b",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/aes50b/06",
                label: "AES50-B 41-48",
                target: "aes50b",
                options: ROUTING_AES,
            },
        ],
    },
    BankPlane {
        key: "routing/card",
        label: "Card banks",
        destinations: &[
            BankDest {
                id: "routing/card/01",
                label: "Card 1-8",
                target: "card",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/card/02",
                label: "Card 9-16",
                target: "card",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/card/03",
                label: "Card 17-24",
                target: "card",
                options: ROUTING_AES,
            },
            BankDest {
                id: "routing/card/04",
                label: "Card 25-32",
                target: "card",
                options: ROUTING_AES,
            },
        ],
    },
    BankPlane {
        key: "routing/out-a",
        label: "Output banks 1-4/9-12",
        destinations: &[
            BankDest {
                id: "routing/out-a/01",
                label: "Outputs 1-4",
                target: "out-a",
                options: ROUTING_OUT_A,
            },
            BankDest {
                id: "routing/out-a/02",
                label: "Outputs 9-12",
                target: "out-a",
                options: ROUTING_OUT_A,
            },
        ],
    },
    BankPlane {
        key: "routing/out-b",
        label: "Output banks 5-8/13-16",
        destinations: &[
            BankDest {
                id: "routing/out-b/01",
                label: "Outputs 5-8",
                target: "out-b",
                options: ROUTING_OUT_B,
            },
            BankDest {
                id: "routing/out-b/02",
                label: "Outputs 13-16",
                target: "out-b",
                options: ROUTING_OUT_B,
            },
        ],
    },
    BankPlane {
        key: "routing/mode",
        label: "Record/play selector",
        destinations: &[BankDest {
            id: "routing/mode/01",
            label: "Routing mode",
            target: "mode",
            options: ROUTSWITCH,
        }],
    },
];
