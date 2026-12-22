//! Reviewed changes to the setup a whole mixer shares.
//!
//! The provider reads the mixer and says what an action will do. Nothing is
//! sent until that exact review is confirmed.
use crate::ParamUpdate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Chosen settings by field ID. Secrets never belong in here.
pub type Values = BTreeMap<String, String>;
pub type Check<'a> = &'a (dyn Fn() -> bool + Send + Sync);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupAction {
    pub id: String,
    /// Heading the action belongs under.
    pub group: String,
    pub label: String,
    /// The action has editable fields, so read it before a preview.
    #[serde(default)]
    pub editable: bool,
    /// Why the action cannot be used on the connected mixer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Choice,
    /// Write-only. The mixer value is never read and has no `value`. A preview
    /// gets only the length of a new secret.
    Secret,
    ReadOnly,
    /// Local time of the operator's device, as `YYYY-MM-DDTHH:MM:SS`.
    DateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupField {
    pub id: String,
    pub label: String,
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupChange {
    /// Strip key, or empty for a setting of the mixer itself.
    pub target: String,
    pub label: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupReview {
    pub changes: Vec<SetupChange>,
    /// What a destructive action discards, and what it leaves alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Label of the button that applies the review.
    pub confirm: String,
    pub destructive: bool,
}

#[derive(Debug, Default)]
pub struct SetupReceipt {
    /// The mixer reported the reviewed result. Otherwise it was only sent.
    pub confirmed: bool,
    pub message: String,
    pub updates: Vec<ParamUpdate>,
    /// Everything read before the action may be out of date.
    pub reread: bool,
}

pub type Applying<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<SetupReceipt>> + Send + 'a>>;

/// Held by the engine until it is applied once or expires.
pub trait PreparedSetup: Send + Sync {
    fn review(&self) -> &SetupReview;
    /// `attempted` is set before the first message leaves.
    fn apply<'a>(
        self: Box<Self>,
        secret: Option<Secret>,
        check: Check<'a>,
        attempted: &'a mut bool,
    ) -> Applying<'a>;
}

/// A password on its way to a mixer. It has no readable form outside
/// [`Secret::expose`], so it cannot end up in a log, a file or an error.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("[hidden]")
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // A derived error would quote the rejected value.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Text(String),
            Other(serde::de::IgnoredAny),
        }
        match Input::deserialize(deserializer) {
            Ok(Input::Text(text)) => Ok(Self(text)),
            _ => Err(serde::de::Error::custom("Invalid secret")),
        }
    }
}
