//! What the app, the host program and the plugin host say to each other.
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A chain carries this many channels at most.
pub const MAX_CHAIN_CHANNELS: usize = 8;
/// Largest block a chain processes at once.
pub const MAX_BLOCK: usize = 4096;
/// Plugins in one chain.
pub const MAX_SLOTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Clap,
    Vst3,
}

/// The format a file name stands for.
pub fn format_of(path: &Path) -> Option<Format> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "clap" => Some(Format::Clap),
        "vst3" => Some(Format::Vst3),
        _ => None,
    }
}

/// Names one plugin. `path` is where it was last seen; `format` and `id`
/// identify it when the file has moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRef {
    pub format: Format,
    /// The CLAP id, or the VST3 processor class id as 32 upper-case hex digits.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub version: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    #[serde(flatten)]
    pub plugin: PluginRef,
    /// Feature or category words as the plugin gives them.
    pub categories: Vec<String>,
    /// It takes audio and returns audio. Instruments are listed but not offered.
    pub effect: bool,
}

/// One parameter. Values are 0 to 1 in every format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub value: f64,
    pub default: f64,
    /// Number of steps between 0 and 1; 0 is continuous, 1 is a switch.
    pub steps: u32,
    /// The value as the plugin writes it, unit included.
    pub text: String,
    pub read_only: bool,
    /// The texts of all steps in order, when they are names to choose from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

/// One place in a chain, as the plugin host is told about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotSpec {
    /// Stays the same when the slot moves.
    pub slot: String,
    pub plugin: PluginRef,
    #[serde(default)]
    pub bypass: bool,
    /// File with the state to load when the plugin is created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SlotStatus {
    pub slot: String,
    pub loaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub latency: u32,
    /// Share of the time available for a block, 0 to 1 and above.
    pub load: f32,
    pub has_window: bool,
    pub window_open: bool,
    /// The plugin's settings changed since its state was last saved.
    pub dirty: bool,
}
