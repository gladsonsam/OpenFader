//! Provider-described mix copying. Only the server retains the native guards.
//! Only contributions transfer. Protecting the destination may additionally
//! require an explicitly approved master mute. Never restore it automatically.

use serde::Serialize;

pub mod preset;
pub use preset::{Preset, Source};

pub type Check<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);

/// The settings of the sends to one mix, by the names of the provider. What
/// is missing here, its sends do not have.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SendParts {
    pub key: String,
    pub level: String,
    pub on: Option<String>,
    pub pan: Option<String>,
    pub tap: Option<String>,
    /// Other mixes that always have the same tap.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tap_with: Vec<String>,
}

impl SendParts {
    pub fn field(&self, leaf: &str) -> Option<&str> {
        match leaf {
            "level" => Some(&self.level),
            "on" => self.on.as_deref(),
            "pan" => self.pan.as_deref(),
            "tap" => self.tap.as_deref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Capabilities {
    pub sources: Vec<String>,
    pub destinations: Vec<String>,
    pub strips: Vec<String>,
    pub min_db: f32,
    pub max_db: f32,
    /// Provider value reported by a level parameter when the send is Off.
    pub off_db: f32,
    /// An open destination can be muted with explicit consent. Copies must
    /// always verify the entire destination is muted, even without a write.
    pub destination_mute: bool,
    pub pan_range: Option<[f32; 2]>,
    /// The destination stays open during a copy, because its sends have a
    /// switch that is closed first and opened last. No mute is needed then.
    pub live: bool,
    /// One for each destination.
    pub parts: Vec<SendParts>,
    /// Only providers with a complete capture and recall contract opt in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_layout: Option<&'static str>,
}

impl Capabilities {
    pub fn parts_of(&self, key: &str) -> Option<&SendParts> {
        self.parts.iter().find(|parts| parts.key == key)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub source: Source,
    pub destination: String,
    pub strips: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Endpoint {
    pub key: String,
    /// A linked mix always starts with its controlling member, including
    /// when the user selected the other side of the pair.
    pub members: Vec<String>,
    pub stereo: bool,
    /// Uniform local master state, required for copy destinations. Group
    /// moves and live copies use their normal, independent live contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    #[serde(skip)]
    pub identity: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Contribution {
    /// Silence is distinct from every finite dB value.
    pub level_db: Option<f32>,
    pub pan: Option<f32>,
    pub tap: Option<String>,
    /// The native choice behind the name of the tap.
    pub tap_value: Option<u16>,
    /// The switch of the send, where it has one of its own.
    pub on: Option<bool>,
    pub subgroup: Option<bool>,
    /// The provider's actual normalized gain for role limits.
    #[serde(skip)]
    pub normalized: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub key: String,
    /// Ordered contributors sharing the level, the switch and the tap. The
    /// first member controls them. Pan remains independent on every strip.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub level_members: Vec<String>,
    pub name: String,
    pub muted: bool,
    pub source: Contribution,
    pub before: Contribution,
    pub after: Contribution,
    pub quantized: bool,
    pub omissions: Vec<&'static str>,
    /// Logical source for portable preset compatibility. Only a dedicated
    /// capture serializes this field, never the underlying native identity.
    #[serde(skip)]
    pub route: Option<String>,
    /// Includes routing and coupling states even for omitted rows.
    #[serde(skip)]
    pub identity: serde_json::Value,
}

impl Row {
    pub fn level_scope(&self) -> &[String] {
        if self.level_members.is_empty() {
            std::slice::from_ref(&self.key)
        } else {
            &self.level_members
        }
    }

    pub fn changed(&self, leaf: &str) -> bool {
        match leaf {
            "level" => self.before.level_db != self.after.level_db,
            "on" => self.before.on != self.after.on,
            "pan" => self.before.pan != self.after.pan,
            "tap" => self.before.tap_value != self.after.tap_value,
            _ => false,
        }
    }

    /// The parts that linked inputs share.
    fn shared_changes(&self) -> usize {
        let changed = ["level", "on", "tap"].into_iter();
        changed.filter(|leaf| self.changed(leaf)).count()
    }

    pub fn changes(&self) -> usize {
        self.shared_changes() + usize::from(self.changed("pan"))
    }

    pub fn writes(&self) -> usize {
        let shared = if self.level_scope()[0] == self.key {
            self.shared_changes()
        } else {
            0
        };
        shared + usize::from(self.changed("pan"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    /// Presets have no live source mix to read or authorize.
    pub source: Option<Endpoint>,
    pub destination: Endpoint,
    pub rows: Vec<Row>,
    #[serde(skip)]
    pub generation: u64,
}

#[derive(Debug, Serialize)]
pub struct Readback {
    pub key: String,
    pub field: String,
    pub value: f32,
    /// A later desk event must win while the rest of the mix is checked.
    #[serde(skip)]
    pub started: std::time::Instant,
}

#[derive(Default, Debug, Serialize)]
pub struct Progress {
    /// Physical writes. A coupled write can have several readbacks.
    pub attempted: usize,
    pub confirmed: usize,
    pub pending: Option<(String, String)>,
    pub readbacks: Vec<Readback>,
}

/// Track protection separately so a mute-only interruption cannot appear
/// rejected or inflate the number of confirmed contribution writes.
#[derive(Default, Debug, Serialize)]
pub struct CopyProgress {
    #[serde(flatten)]
    pub sends: Progress,
    pub mute_attempted: bool,
    /// Only true after the final independent destination verification.
    pub destination_muted: Option<bool>,
    /// A verified local mute observation for every destination member.
    /// Timestamp before the read, so newer desk events always win.
    #[serde(skip)]
    pub mute_observed: Option<std::time::Instant>,
}
