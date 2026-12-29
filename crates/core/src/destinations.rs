//! Controls shared by every send feeding a destination, separate from
//! strip-local send parameters. Providers own target IDs and value domains.

#[derive(Clone, Debug, PartialEq)]
pub struct DestinationChoice {
    pub value: f32,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DestinationValue {
    pub value: f32,
    /// An accepted write is display continuity, never mixer readback.
    pub verified: bool,
}

/// Continuous engineering-unit domain; never an implicit normalized law.
#[derive(Clone, Debug, PartialEq)]
pub struct DestinationRange {
    pub min: f32,
    pub max: f32,
    pub unit: String,
    pub decimals: u8,
    /// Optional quantization step in engineering units, relative to min.
    pub step: Option<f32>,
}

/// One non-recursive choice dependency in the same target and surface.
/// The descriptor remains fixed when the dependency changes: dormant values
/// and revisions still witness the complete block during guarded writes.
#[derive(Clone, Debug, PartialEq)]
pub struct DestinationCondition {
    pub control: String,
    pub values: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestinationSwitch {
    /// On silences something.
    Mute,
    /// On makes something work.
    On,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DestinationControl {
    pub active_when: Option<DestinationCondition>,
    /// Observed state only: choices describe display values, never write permission.
    pub read_only: bool,
    /// Monotonic observed-state revision, required for guarded processor recall.
    pub revision: Option<u64>,
    /// Provider connection generation; prevents revision reuse after reconnect.
    pub generation: Option<u64>,
    /// Provider opt-in: local processor snapshots may store this control.
    pub preset: bool,
    /// Conservative affected stable targets; never synthetic input strip IDs.
    pub members: Vec<String>,
    pub target: String,
    pub target_label: String,
    pub target_name: Option<String>,
    /// Corresponding 1-based generic send slot, when one exists.
    pub send_slot: Option<u16>,
    /// Generic presentation surface, e.g. `send` or `fx`.
    pub surface: String,
    /// Provider describes the scope/impact of this shared control.
    pub description: String,
    pub id: String,
    pub label: String,
    /// This numeric control accepts a tapped period in ms/s, or a tempo
    /// in BPM. Providers opt in only where tapping is supported.
    pub tap_tempo: bool,
    /// What 1 means, where 0 and 1 are off and on. None for a choice between
    /// two values, such as pre and post fader.
    pub switch: Option<DestinationSwitch>,
    /// Explicit provider opt-in to control interactions. `talkback` and
    /// `insert_power` are separate verified 0/1 switches. `signal` is such a
    /// switch for a sound that ends with the client that turned it on. `insert_source`
    /// is a selector only. `insert_source_pairs` presents the unassigned
    /// choice first, followed by adjacent pairs of independent choices.
    /// `tap_mute_pairs` presents each tap immediately before its mute-aware
    /// variant. An odd final choice is standalone. `press` does something when
    /// 1 is written and always reads 0. Only the advertised
    /// choice values are valid writes, never the index or a separate mute.
    pub gesture: Option<&'static str>,
    pub choices: Vec<DestinationChoice>,
    pub range: Option<DestinationRange>,
    pub current: Option<DestinationValue>,
}

impl DestinationControl {
    /// Unknown, malformed or recursive dependencies fail closed.
    pub fn active_in(&self, controls: &[DestinationControl]) -> Option<bool> {
        let Some(condition) = &self.active_when else {
            return Some(true);
        };
        let mut parents = controls.iter().filter(|row| {
            row.target == self.target && row.surface == self.surface && row.id == condition.control
        });
        let parent = parents.next()?;
        if parents.next().is_some()
            || parent.id == self.id
            || parent.active_when.is_some()
            || parent.read_only
            || parent.choices.is_empty()
            || condition.values.is_empty()
            || condition.values.iter().enumerate().any(|(i, value)| {
                !parent.allows_value(*value) || condition.values[..i].contains(value)
            })
        {
            return None;
        }
        let current = parent
            .current
            .as_ref()
            .filter(|v| v.verified && parent.allows_value(v.value))?;
        Some(condition.values.contains(&current.value))
    }

    pub fn allows_value(&self, value: f32) -> bool {
        !self.read_only
            && value.is_finite()
            && (self.choices.iter().any(|choice| choice.value == value)
                || self.range.as_ref().is_some_and(|range| {
                    range.min.is_finite()
                        && range.max.is_finite()
                        && range.min < range.max
                        && (range.min..=range.max).contains(&value)
                        && range.step.is_none_or(|step| {
                            step.is_finite()
                                && step > 0.0
                                && (((value - range.min) / step).round()
                                    - (value - range.min) / step)
                                    .abs()
                                    < 1e-4
                        })
                }))
    }
}
