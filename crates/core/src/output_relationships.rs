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

#[derive(Clone, Debug, Eq, Serialize, Deserialize)]
pub struct OutputRelationship {
    pub id: String,
    pub label: String,
    /// Exactly two distinct stable provider destination keys.
    pub members: Vec<String>,
    pub state: OutputRelationshipState,
    /// Exact opaque control-family ID to authoritative member key.
    /// Empty for unlinked/unknown; linked values must belong to members.
    pub canonical: BTreeMap<String, String>,
    /// Send settings that have no value of their own now, with the reason. The
    /// mixer may still hold an old value for them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unavailable_sends: BTreeMap<String, String>,
    pub generation: u64,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

/// `unavailable_sends` is left out: it cannot change without a new revision, and
/// an app that does not know the field returns a relationship without it.
impl PartialEq for OutputRelationship {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.label == other.label
            && self.members == other.members
            && self.state == other.state
            && self.canonical == other.canonical
            && self.generation == other.generation
            && self.revision == other.revision
            && self.unavailable_reason == other.unavailable_reason
    }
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
