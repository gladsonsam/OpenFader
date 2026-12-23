//! Provider-owned relationships between stable output destination keys.
//! No native flags, addresses, strip aliases or implicit family roles cross this boundary.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputRelationshipState {
    Unlinked,
    Linked,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputRelationship {
    pub id: String,
    pub label: String,
    /// Exactly two distinct stable provider destination keys.
    pub members: Vec<String>,
    pub state: OutputRelationshipState,
    /// Exact opaque control-family ID to authoritative member key.
    /// Empty for unlinked/unknown; linked values must belong to members.
    pub canonical: BTreeMap<String, String>,
    pub generation: u64,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

impl OutputRelationship {
    /// `target` and what a change to it also changes. Without a known state
    /// that is the other member too.
    pub fn moved_with(&self, target: &str) -> Vec<String> {
        match self.state {
            OutputRelationshipState::Unlinked => vec![target.to_owned()],
            _ => self.members.clone(),
        }
    }

    /// Resolve only explicitly declared family authority. Unknown fails closed.
    pub fn canonical_target<'a>(&'a self, target: &'a str, family: &str) -> Option<&'a str> {
        if !self.members.iter().any(|member| member == target) {
            return None;
        }
        match self.state {
            OutputRelationshipState::Unlinked => Some(target),
            OutputRelationshipState::Unknown => None,
            OutputRelationshipState::Linked => self
                .canonical
                .get(family)
                .filter(|member| self.members.contains(member))
                .map(String::as_str),
        }
    }
}
