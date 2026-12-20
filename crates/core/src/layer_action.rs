//! A reviewed strip plan. Only the serving engine may construct a step.
//! The driver supplies the native value labels and private source identity.
use crate::{ParamValue, StripId};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Mute,
    Fader,
    Pan,
}

impl Control {
    pub fn field(self) -> &'static str {
        match self {
            Self::Mute => "mute",
            Self::Fader => "fader",
            Self::Pan => "pan",
        }
    }
}

/// Canonical parameter value alongside its driver-rendered native units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Number {
    pub value: f32,
    pub label: String,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Setting {
    Mute(bool),
    Fader(Number),
    Pan(Number),
}

impl Setting {
    pub fn control(&self) -> Control {
        match self {
            Self::Mute(_) => Control::Mute,
            Self::Fader(_) => Control::Fader,
            Self::Pan(_) => Control::Pan,
        }
    }

    pub fn parameter(&self) -> ParamValue {
        match self {
            Self::Mute(muted) => ParamValue::Bool(*muted),
            Self::Fader(value) | Self::Pan(value) => ParamValue::Float(value.value),
        }
    }
}

/// The provider's live pairing, restricted to the current scene policy.
/// A missing strip in SceneLinks means unavailable. An explicit None means
/// the provider verified this strip is unlinked.
pub type SceneLinks = std::collections::HashMap<StripId, Option<ScenePair>>;

#[derive(Clone, PartialEq)]
pub struct ScenePair {
    pub partner: StripId,
    pub shared: Vec<Control>,
    pub revision: u64,
}

/// Private scene identity, derived from validated provider-owned selectors.
/// No client can supply this or substitute a displayed source label.
#[derive(Clone)]
pub struct SceneInput {
    pub pair: Option<ScenePair>,
    pub selectors: std::collections::BTreeMap<&'static str, i32>,
}

impl SceneInput {
    pub fn shared(&self, field: Control) -> bool {
        self.pair
            .as_ref()
            .is_some_and(|pair| pair.shared.contains(&field))
    }
}

#[derive(Clone, PartialEq)]
pub struct State {
    pub setting: Setting,
    pub companion: Option<Setting>,
    pub name: String,
    pub source: String,
    pub identity: serde_json::Value,
}

/// A read-only pair of independent Main controls. Identity is private to
/// the provider and never contains the observed level or mute.
#[derive(Clone, PartialEq)]
pub struct DraftInput {
    pub name: String,
    pub source: String,
    pub identity: serde_json::Value,
    /// Optional, bounded description of the source that can be compared
    /// across fresh pulls. No connection token, live revision or authority.
    pub source_witness: Option<String>,
    pub fader: Number,
    pub mute: bool,
}

pub struct Readback {
    pub state: State,
    pub received: Instant,
}

pub struct Step<'a> {
    pub expected: &'a [State],
    pub index: usize,
    pub desired: &'a Setting,
}

/// Pass true only at the physical write boundary. All other invocations
/// verify current session, access, target ownership and cancellation.
pub type Check<'a> = &'a (dyn Fn(bool) -> anyhow::Result<()> + Send + Sync);
