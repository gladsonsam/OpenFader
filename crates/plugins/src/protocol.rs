//! Control protocol of the plugin host: one JSON object per line.
//!
//! Requests arrive on stdin and are answered in order. Events carry no `seq`.
//! One process can hold several chains; each has its own link, audio thread
//! and slots, and `chain` says which one is meant.
use crate::{
    link::LinkInfo,
    model::{ParamInfo, SlotSpec, SlotStatus},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub seq: u64,
    #[serde(default)]
    pub chain: u32,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// First request: create the audio link and prepare for this rate.
    Open {
        sample_rate: u32,
        max_block: u32,
        channels: u16,
    },
    /// Same process and plugins, new rate or block. The link is replaced.
    Reopen {
        sample_rate: u32,
        max_block: u32,
        channels: u16,
    },
    /// The whole chain in order. Slots already loaded are kept and moved.
    SetChain {
        slots: Vec<SlotSpec>,
    },
    SetBypass {
        slot: String,
        bypass: bool,
    },
    Params {
        slot: String,
    },
    SetParam {
        slot: String,
        param: u32,
        value: f64,
    },
    /// Write the state to this file (whole and synced, then renamed).
    SaveState {
        slot: String,
        path: String,
    },
    LoadState {
        slot: String,
        path: String,
    },
    OpenWindow {
        slot: String,
        title: String,
    },
    CloseWindow {
        slot: String,
    },
    Status,
    /// End one chain and its link; the process stays.
    Close,
    Quit,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reply {
    pub seq: u64,
    #[serde(default)]
    pub chain: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<ParamInfo>>,
    /// The value of `SetParam` as the plugin writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ChainStatus>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChainStatus {
    pub latency: u32,
    pub load: f32,
    /// The audio thread is stuck in a plugin. The chain can only be closed.
    #[serde(default)]
    pub hung: bool,
    /// The audio side wants no more of this link; it needs a new one.
    #[serde(default)]
    pub given_up: bool,
    pub slots: Vec<SlotStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    #[serde(default)]
    pub chain: u32,
    #[serde(flatten)]
    pub event: Event,
}

/// Something that happened without a request.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Turned in the plugin's own window.
    ParamEdited {
        slot: String,
        param: u32,
        value: f64,
        text: String,
    },
    /// The list of parameters or their texts changed; ask again.
    ParamsChanged {
        slot: String,
    },
    Status {
        status: ChainStatus,
    },
    WindowClosed {
        slot: String,
    },
}

/// Every second while a dialog or menu of a plugin keeps a request waiting.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Busy {
    pub busy: bool,
}

/// Answer of `openfader-plugin-host --scan <file>`: one line on stdout.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanReply {
    pub plugins: Vec<crate::model::PluginInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
