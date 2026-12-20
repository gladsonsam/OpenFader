//! Optional live console identity. Saved connection aliases belong to the client.
use serde::{Deserialize, Serialize};

/// An unsolicited console notification is only a hint to verify, never a
/// source of display data. A lost notification or resume has no known name.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub endpoint: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub generation: u64,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Read,
    Rename { expected: Snapshot, name: String },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Rules {
    pub max_utf8_bytes: usize,
    pub allowed_characters: Option<&'static str>,
}

impl Rules {
    pub fn accepts(self, name: &str) -> bool {
        name.len() <= self.max_utf8_bytes
            && !name.trim().is_empty()
            && name.chars().all(|ch| {
                !ch.is_control() && self.allowed_characters.is_none_or(|set| set.contains(ch))
            })
    }
}

/// A rename is verified only after independent readback of the requested name.
/// Once a write may have reached the console, any failure must be Uncertain.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Receipt {
    Unsupported,
    Rejected,
    Uncertain,
    Verified {
        snapshot: Snapshot,
        rules: Rules,
        /// Scope a label change to the matching discovery row. This is not
        /// client-supplied data and never enters a rename request.
        #[serde(skip)]
        model: &'static str,
    },
}
