//! Local monitor preset v1. Only engineering values and logical compatibility
//! keys cross the boundary. Session identities and native guards stay private.
use super::{Capabilities, Contribution, Plan};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Live(String),
    Capture,
    Saved(Preset),
}

impl Source {
    pub fn live_key(&self) -> Option<&str> {
        match self {
            Self::Live(key) => Some(key),
            Self::Capture | Self::Saved(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub version: u8,
    pub layout: String,
    pub stereo: bool,
    pub width: usize,
    pub rows: Vec<Send>,
}

// Missing is not silence. Explicit null is required for Off and for fields
// the provider does not expose (for example pan on a mono destination).
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Send {
    pub key: String,
    pub level_members: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub level_db: Option<f32>,
    #[serde(deserialize_with = "nullable")]
    pub pan: Option<f32>,
    /// The native number of the choice, as its name can change. Older files
    /// hold the name.
    #[serde(deserialize_with = "nullable")]
    pub tap: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub subgroup: Option<bool>,
    /// The switch of the send, only where the provider has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// Provider-declared logical active source, never a device identifier.
    pub route: String,
}

impl Send {
    /// Whether the saved tap is the one of `now`.
    pub fn tap_is(&self, now: &Contribution) -> bool {
        match (&self.tap, now.tap_value) {
            (None, None) => true,
            (Some(saved), Some(value)) => {
                *saved == value.to_string() || now.tap.as_ref() == Some(saved)
            }
            _ => false,
        }
    }
}

fn token(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}

impl Preset {
    /// Build a fresh document from the provider's verified send paths. A
    /// review must reproduce the entire stored document, including Off.
    pub fn from_plan(caps: &Capabilities, plan: &Plan) -> anyhow::Result<Self> {
        let layout = caps
            .preset_layout
            .ok_or_else(|| anyhow::anyhow!("Mix presets unavailable"))?;
        let rows = plan
            .rows
            .iter()
            .map(|row| {
                anyhow::ensure!(
                    row.omissions.is_empty() && !row.quantized && row.after == row.source,
                    "Cannot reproduce the preset on {}",
                    row.key
                );
                Ok(Send {
                    key: row.key.clone(),
                    level_members: row.level_scope().to_vec(),
                    level_db: row.after.level_db,
                    pan: row.after.pan,
                    tap: row.after.tap_value.map(|value| value.to_string()),
                    subgroup: row.after.subgroup,
                    on: row.after.on,
                    route: row
                        .route
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("Missing preset route"))?,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        let preset = Self {
            version: 1,
            layout: layout.to_owned(),
            stereo: plan.destination.stereo,
            width: plan.destination.members.len(),
            rows,
        };
        preset.validate(caps)?;
        Ok(preset)
    }

    /// Whether `plan` ends in exactly this mix.
    pub fn is_made_by(&self, caps: &Capabilities, plan: &Plan) -> anyhow::Result<bool> {
        let mut made = Self::from_plan(caps, plan)?;
        for ((made, saved), row) in made.rows.iter_mut().zip(&self.rows).zip(&plan.rows) {
            if saved.tap_is(&row.after) {
                made.tap.clone_from(&saved.tap);
            }
        }
        Ok(made == *self)
    }

    pub fn validate(&self, caps: &Capabilities) -> anyhow::Result<()> {
        let mut keys = HashSet::new();
        let switched = caps.parts.iter().any(|parts| parts.on.is_some());
        anyhow::ensure!(
            self.version == 1
                && token(&self.layout)
                && caps.preset_layout == Some(self.layout.as_str())
                && (1..=caps.destinations.len()).contains(&self.width)
                && !self.rows.is_empty()
                && self.rows.len() == caps.strips.len()
                && caps.min_db.is_finite()
                && caps.max_db.is_finite()
                && caps.min_db < caps.max_db
                && caps.off_db.is_finite(),
            "Incompatible monitor preset"
        );
        for (row, key) in self.rows.iter().zip(&caps.strips) {
            let mut members = HashSet::new();
            anyhow::ensure!(
                &row.key == key
                    && keys.insert(key)
                    && token(key)
                    && token(&row.route)
                    && row.tap.as_deref().is_none_or(token)
                    && row.level_db.is_none_or(|v| v.is_finite()
                        && v != caps.off_db
                        && (caps.min_db..=caps.max_db).contains(&v))
                    && row.on.is_some() == switched
                    && row.pan.is_some() == self.stereo
                    && row.pan.is_none_or(|v| v.is_finite()
                        && caps
                            .pan_range
                            .is_some_and(|[lo, hi]| (lo..=hi).contains(&v)))
                    && row.level_members.contains(key)
                    && row.level_members.len() <= self.rows.len()
                    && row.level_members.iter().all(|member| {
                        members.insert(member)
                            && self
                                .rows
                                .iter()
                                .find(|r| &r.key == member)
                                .is_some_and(|peer| {
                                    peer.level_members == row.level_members
                                        && peer.level_db == row.level_db
                                })
                    }),
                "Invalid monitor preset at {key}"
            );
        }
        Ok(())
    }
}
