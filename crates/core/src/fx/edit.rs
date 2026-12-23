//! A numbered FX editor is tied to a session, an algorithm and one observed
//! parameter. Changes to unrelated knobs do not cancel an in-progress edit.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    /// Different slots can have identical algorithms, values and revisions.
    /// Legacy editors echo the opaque guard. An incomplete echo is never
    /// sufficient for a slot-scoped operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    pub driver: String,
    pub epoch: u64,
    pub generation: u64,
    pub revision: u64,
    pub scope_revision: u64,
    pub params: BTreeMap<String, u64>,
    /// Editor-only control pairs, ordered by the provider. This advertises
    /// equivalent parameters, never a desk link or a persistent setting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<[String; 2]>,
    /// Ordered controls safe to store and replay for this algorithm. Empty
    /// means the provider has no guarded preset path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preset_fields: Vec<String>,
}

/// Replacing an algorithm discards every knob, so the full observed slot
/// must still match, including the scope that owns the processor.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replace {
    pub request_id: String,
    pub slot: u8,
    pub algorithm: String,
    pub next: String,
    pub guard: Guard,
    pub expected: BTreeMap<String, f32>,
}

/// The complete slot a preset or a reset was opened on.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub slot: u8,
    pub algorithm: String,
    pub guard: Guard,
    pub expected: BTreeMap<String, f32>,
}

/// The same for a mixer whose slots carry no revisions. What the user saw is
/// compared with the present values only.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlainSlot {
    pub slot: u8,
    pub algorithm: String,
    pub expected: BTreeMap<String, f32>,
}

/// A driver samples all three fields under the same lock. Empty parameter
/// maps leave an unavailable or just-replaced algorithm uneditable.
#[derive(PartialEq)]
pub struct View {
    pub algorithm: String,
    pub params: BTreeMap<String, f32>,
    pub guard: Guard,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub generation: u64,
    pub revision: u64,
    pub param_revision: u64,
    pub slot: u8,
    pub algorithm: String,
    pub id: String,
    pub expected: f32,
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired: Option<Paired>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PresetStep>,
}

/// An explicit read barrier or one confirmed control change. Neither the
/// ownership proof nor the slot guard belongs in a saved preset.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetStep {
    pub guard: Guard,
    pub expected: BTreeMap<String, f32>,
    pub mode_revision: u64,
    pub mode: bool,
    pub verify_only: bool,
}

/// One mirrored gesture carries both independent observed values, even
/// when the two banks initially differ. The desired value belongs to Edit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paired {
    pub id: String,
    pub expected: f32,
    pub param_revision: u64,
    pub scope_revision: u64,
}

/// Exact observation from the provider before releasing its write lane.
pub struct Receipt {
    pub value: f32,
    pub param_revision: u64,
    pub paired_revision: Option<u64>,
}
