//! Provider-owned input processor recall. Observed revisions are not desk CAS.
use crate::ParamValue;
use serde_json::{json, Value};

/// Whether a returned capture is the one that was sent. A browser writes 1.0
/// as 1, so numbers are compared by their value.
pub fn same_capture(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            // Two whole numbers stay exact, however large they are.
            x == y || (x.is_f64() || y.is_f64()) && x.as_f64() == y.as_f64()
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_capture(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, x)| y.get(key).is_some_and(|y| same_capture(x, y)))
        }
        _ => a == b,
    }
}

/// Strip keys on which a provider supports a guarded processor operation.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardedProcessorTargets {
    pub processor: String,
    pub strip_keys: Vec<String>,
}

/// Complete processor membership, including excluded bypass witnesses.
pub fn member(processor: &str, id: &str) -> bool {
    match processor {
        "channel_processing" => ["eq", "gate", "compressor"].iter().any(|p| member(p, id)),
        "eq" => id.starts_with("eq") || id.starts_with("hpf_"),
        "gate" => id.starts_with("gate_"),
        "compressor" => id.starts_with("comp_"),
        _ => false,
    }
}
pub fn writable(processor: &str, id: &str) -> bool {
    member(processor, id) && (processor == "channel_processing" || !id.ends_with("_on"))
}
pub fn value(value: &ParamValue) -> Value {
    match value {
        ParamValue::Float(v) => json!(v),
        ParamValue::Bool(v) => json!(v),
        ParamValue::Text(v) => json!(v),
    }
}
/// Static descriptor domain; providers append native domains/mappings as needed.
pub fn domain(ids: &[&str]) -> Value {
    describe(ids.iter().filter_map(|id| crate::params::find(id)))
}
fn describe<'a>(defs: impl Iterator<Item = &'a crate::params::ParamDef>) -> Value {
    json!(defs.map(|d|
        json!({"id":d.id,"kind":format!("{:?}",d.kind),"min":d.min,"max":d.max,"scopes":format!("{:?}",d.scopes)})
    ).collect::<Vec<_>>())
}

/// Explicit opt-in for a provider whose guarded channel block can be
/// selected in parts. The provider supplies its actual strip-specific IDs.
/// Every setting, including each bypass switch, belongs to exactly one
/// selectable segment. Other processors retain their original domains.
pub fn segmented_domain(processor: &str, ids: &[&str]) -> Value {
    segmented(processor, domain(ids))
}

/// The same for a provider with settings of its own beside the shared ones.
/// A setting without a description is an error: its row would have none.
pub fn segmented_domain_with(
    processor: &str,
    ids: &[&str],
    own: &[crate::params::ParamDef],
) -> anyhow::Result<Value> {
    let defs = ids
        .iter()
        .map(|id| {
            crate::params::find(id)
                .or_else(|| own.iter().find(|def| def.id == *id))
                .ok_or_else(|| anyhow::anyhow!("Input setting {id} has no description"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(segmented(processor, describe(defs.into_iter())))
}

fn segmented(processor: &str, mut result: Value) -> Value {
    if processor == "channel_processing" {
        for row in result.as_array_mut().expect("domain is an array") {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            let segment = if id.starts_with("hpf_") {
                "hpf"
            } else if let Some(block) = ["eq", "gate", "compressor"]
                .into_iter()
                .find(|block| member(block, id))
            {
                block
            } else {
                // Never guess an unclassified setting or omit its witness.
                continue;
            };
            row["segment"] = json!(segment);
        }
    }
    result
}

/// Re-evaluate engine access, locks, descriptor and epoch under the provider's
/// serialized write lane, immediately before dispatch and after readback.
pub type RecallCheck<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);

/// A single native bell-gain move derived from a guarded provider capture.
/// Only the engine retains the writable field, exact values and full guard.
#[derive(Clone, Debug)]
pub struct FeedbackGain {
    pub field: String,
    pub band: u8,
    pub frequency_hz: f32,
    pub before_db: f32,
    pub after_db: f32,
}
