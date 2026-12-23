//! Explicitly selected contributors to a single destination. The provider
//! supplies ordinary tap choices and excludes assignment changes.
use crate::mix_copy::{Contribution, Endpoint};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub value: u16,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Destination {
    pub key: String,
    pub field: String,
    pub choices: Vec<Choice>,
    /// Other mixes that always have the same tap.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub destinations: Vec<Destination>,
    pub strips: Vec<String>,
    pub destination_mute: bool,
    /// The destination stays open while its sends change.
    pub live: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub destination: String,
    pub strips: Vec<String>,
    pub tap: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub muted: bool,
    /// Complete write scope, with the controller first, even if the
    /// participant order in the review is different.
    pub members: Vec<String>,
    pub before: Contribution,
    pub tap: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<&'static str>,
    #[serde(skip)]
    pub identity: serde_json::Value,
}

impl Row {
    pub fn changes(&self, tap: u16) -> bool {
        self.blocked.is_none() && self.tap != tap
    }

    pub fn writes(&self, tap: u16) -> bool {
        self.changes(tap) && self.members.first() == Some(&self.key)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub destination: Endpoint,
    pub tap: u16,
    pub rows: Vec<Row>,
    #[serde(skip)]
    pub generation: u64,
}

impl Plan {
    pub fn writes(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| r.writes(self.tap))
    }
}

/// Covers the interval between preview and application, including edits
/// that return a field to its original value. Never crosses the wire.
pub struct Review {
    pub plan: Plan,
    pub unchanged: Box<dyn Fn() -> anyhow::Result<()> + Send + Sync>,
}
