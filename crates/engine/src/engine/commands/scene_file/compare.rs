//! Compare decoded file values. A display token may represent several
//! physical detents, so this result must never act as a recall plan.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Key<'a> = (&'a str, &'a str);

fn fields(report: &Value) -> Result<BTreeMap<Key<'_>, &Value>> {
    let mut indexed = BTreeMap::new();
    let editable = report["fields"]
        .as_array()
        .context("Missing scene fields")?;
    let comparison = report
        .get("comparison_fields")
        .map(|rows| rows.as_array().context("Invalid comparison fields"))
        .transpose()?;
    // Both sets share one strict tuple namespace. Only the codec's editable
    // set accepts changes, even when the read-only descriptor is a choice.
    for field in editable.iter().chain(comparison.into_iter().flatten()) {
        let key = field["key"].as_str().context("Missing scene target")?;
        let id = field["id"].as_str().context("Missing scene control")?;
        ensure!(
            !key.is_empty()
                && !id.is_empty()
                && field["label"].is_string()
                && field["unit"].is_string()
                && field["kind"].is_string()
                && !field["value"].is_null()
                && indexed.insert((key, id), field).is_none(),
            "Invalid or duplicate scene control"
        );
    }
    Ok(indexed)
}

fn preserved(report: &Value) -> Result<u64> {
    let rows = report["omissions"]
        .as_array()
        .context("Missing scene omissions")?;
    rows.iter().try_fold(0_u64, |total, row| {
        total
            .checked_add(row["count"].as_u64().context("Invalid omission count")?)
            .context("Invalid scene omissions")
    })
}

// A provider may identify a one-field record as part of a larger one.
// Its source address stays intact for editing. Only this comparison uses
// the canonical address, with all other provider semantics still required.
fn comparison_path(field: &Value) -> Option<&str> {
    field
        .get("comparison_path")
        .unwrap_or(&field["path"])
        .as_str()
        .filter(|s| !s.is_empty())
}

fn compatible(left: &Value, right: &Value) -> bool {
    let (Some(a), Some(b)) = (left.as_object(), right.as_object()) else {
        return false;
    };
    let Some(path) = comparison_path(left) else {
        return false;
    };
    comparison_path(right) == Some(path)
        && a.len() - usize::from(a.contains_key("comparison_path"))
            == b.len() - usize::from(b.contains_key("comparison_path"))
        && a.iter().all(|(k, v)| match k.as_str() {
            "line" | "value" | "path" | "comparison_path" => true,
            _ => b.get(k) == Some(v),
        })
}

pub(super) fn reports(file: &Value, mixer: &Value) -> Result<Value> {
    ensure!(
        file["format"].is_string()
            && file["provider"].is_string()
            && file["format"] == mixer["format"]
            && file["provider"] == mixer["provider"],
        "Scene formats do not match"
    );
    let mut live = fields(mixer)?;
    let mut compared = 0_usize;
    let mut differences = Vec::new();
    let mut skipped = Vec::new();
    for ((key, id), field) in fields(file)? {
        let reason = match live.remove(&(key, id)) {
            None => "file_only",
            Some(other) if !compatible(field, other) => "incompatible",
            Some(other) => {
                compared += 1;
                if field["value"] != other["value"] {
                    differences.push(json!({"key":key, "id":id,
                        "file":field["value"], "mixer":other["value"]}));
                }
                continue;
            }
        };
        skipped.push(json!({"key":key,"id":id,"label":field["label"],"reason":reason}));
    }
    for ((key, id), field) in live {
        skipped.push(json!({"key":key,"id":id,"label":field["label"],"reason":"mixer_only"}));
    }
    Ok(json!({
        "provider":file["provider"], "format":file["format"], "compared":compared,
        "differences":differences, "skipped":skipped,
        "file_preserved":preserved(file)?, "mixer_preserved":preserved(mixer)?
    }))
}
