//! One reviewed input-level adjustment. The channel's signal and monitor
//! sends share an exact, provider-supplied grid. No relative command may
//! fall back to an ordinary gain, master or fader write.
use serde::Serialize;

/// One provider-owned destination setting required by a candidate source.
/// Clients must observe a verified current setting, never write it here.
#[derive(Clone, Debug, Serialize)]
pub struct SourceControl {
    pub target: &'static str,
    pub surface: &'static str,
    pub id: &'static str,
    pub value: f32,
    pub reason: &'static str,
}

/// One physical send write. A linked destination has multiple observed legs.
#[derive(Clone, Debug, Serialize)]
pub struct Monitor {
    pub destination: String,
    pub members: Vec<String>,
    pub send_fields: Vec<String>,
    pub tap: String,
    pub send_db: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub source: String,
    pub field: String,
    pub trim_db: f32,
    // Keep the original single-mix wire shape. Additional monitors require
    // explicit agreement on both preview and apply.
    #[serde(flatten)]
    pub primary: Monitor,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_monitors: Vec<Monitor>,
    /// Signed input changes. The send moves by exactly the opposite amount.
    /// The absolute change is also the maximum intended intermediate drop.
    pub deltas_db: Vec<f32>,
}

impl Preview {
    pub fn monitors(&self) -> impl Iterator<Item = &Monitor> {
        std::iter::once(&self.primary).chain(&self.additional_monitors)
    }

    pub fn total(&self) -> usize {
        2 + self.additional_monitors.len()
    }
}

#[derive(Default, Debug, Serialize)]
pub struct Progress {
    pub attempted: usize,
    pub confirmed: usize,
    /// The command can be in flight even if no readback was obtained.
    pub pending: Option<String>,
    pub trim_db: Option<f32>,
    pub send_db: Option<f32>,
    /// Only confirmed endpoints, keyed by the provider's controlling bus.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub monitor_levels: std::collections::BTreeMap<String, f32>,
    /// Validate exact input, fields, values and freshness before publication.
    #[serde(skip)]
    pub readbacks: Vec<crate::mix_copy::Readback>,
}
