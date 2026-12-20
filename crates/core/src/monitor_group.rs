//! App-owned monitor groups. A capture describes actual send contributions,
//! never a hardware control group, its members, or its fader.

use crate::mix_copy::{Contribution, Endpoint};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Capabilities {
    pub destinations: Vec<String>,
    pub strips: Vec<String>,
    pub min_db: f32,
    pub max_db: f32,
    pub shared_levels: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub destination: String,
    pub strips: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Member {
    /// Canonical order, controller first, as in the mix-copy preview.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub level_members: Vec<String>,
    pub key: String,
    pub name: String,
    pub muted: bool,
    pub before: Contribution,
    /// Includes the routing and input coupling used to verify this strip.
    #[serde(skip)]
    pub identity: serde_json::Value,
}

impl Member {
    pub fn level_scope(&self) -> &[String] {
        if self.level_members.is_empty() {
            std::slice::from_ref(&self.key)
        } else {
            &self.level_members
        }
    }

    pub fn controls_level(&self) -> bool {
        self.level_scope()[0] == self.key
    }
}

/// Read-only witnesses from the provider's reviewed send. Kept separate
/// from the normal monitor group and from private native selector data.
#[derive(Debug, Serialize)]
pub struct TargetIdentity {
    pub inputs: Vec<TargetInput>,
    pub outputs: Vec<TargetOutput>,
}

#[derive(Debug, Serialize)]
pub struct TargetInput {
    pub key: String,
    /// Same active label as the strip's source parameter. Name and mute
    /// are already attached to the corresponding member of the capture.
    pub source: String,
    /// A routed source is bound to this provider row. The opaque
    /// revision covers changes to dormant selectors too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<TargetRoute>,
    /// A wet return must still belong to this exact Send-mode rack row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processor: Option<TargetProcessor>,
    /// Other observed send dependencies, in the parameter API's units.
    pub params: std::collections::BTreeMap<String, TargetParam>,
}

#[derive(Debug, Serialize)]
pub struct TargetProcessor {
    pub target: String,
    pub name: String,
    pub generation: u64,
    pub revision: u64,
}

#[derive(Debug, Serialize)]
pub struct TargetRoute {
    pub target: &'static str,
    pub generation: u64,
    pub revision: u64,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum TargetParam {
    Number(f32),
    Switch(bool),
}

#[derive(Debug, Serialize)]
pub struct TargetOutput {
    pub key: String,
    pub name: String,
    pub muted: bool,
    /// Observed master position, in provider-native units.
    pub position: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub db: f32,
    /// Provider-native gain used for the individual member's role limit.
    pub normalized: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub offset_db: f32,
    /// One per member in capture order. Silent sends remain silent and
    /// have no target. The caller can never supply these values.
    pub targets: Vec<Option<Target>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Capture {
    pub destination: Endpoint,
    pub members: Vec<Member>,
    #[serde(skip)]
    pub generation: u64,
    /// All nonzero offsets exactly representable on every audible member.
    /// The engine exposes only the intersection with the client's access.
    #[serde(skip)]
    pub steps: Vec<Step>,
}
