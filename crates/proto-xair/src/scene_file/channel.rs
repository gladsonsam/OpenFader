//! Relative gate and compressor documents in the X AIR Edit 1.8 factory
//! channel presets. They describe a processor, never a physical strip.
use super::processing::{self, Choice, Format};
use super::{Codec, Layout, SceneFile};
use crate::gate;
use anyhow::{ensure, Context, Result};
use openfader_core::StripKind;
use serde_json::Value;
use std::{collections::HashSet, sync::LazyLock};

pub const FORMAT: &str = crate::models::CHANNEL_FORMAT;
pub const LABEL: &str = "X AIR gate or compressor preset";

/// Only the two validated factory document shapes name a single processor.
pub(super) fn processor(path: &str) -> Option<&'static str> {
    match path {
        "/gate" => Some("Gate"),
        "/dyn" => Some("Dynamics"),
        _ => None,
    }
}

pub(super) fn local_label(label: &str, processor: &str) -> String {
    let Some(short) = label
        .strip_prefix(processor)
        .and_then(|s| s.strip_prefix(' '))
    else {
        return label.to_owned();
    };
    let mut text = short.to_owned();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}
pub const EXTENSIONS: &[&str] = &["chn"];
pub(super) const UNSUPPORTED: &str =
    "Unsupported channel preset. Choose a gate or compressor with its key filter.";

// Some built-in compressor presets use shorter millisecond literals than
// the same controls in a scene. Keep those four exact native spellings as
// file-only choices. Do not round arbitrary times or infer a wire position.
fn preset_times(min: f32, max: f32, extra: [f64; 2]) -> Vec<Choice> {
    let mut options = processing::times(min, max);
    for value in extra {
        if options.iter().all(|c| c.value != value) {
            options.push(Choice {
                value,
                label: format!("{value} ms"),
                token: value.to_string(),
            });
        }
    }
    options.sort_by(|a, b| a.value.total_cmp(&b.value));
    options
}

static COMP_HOLD: LazyLock<Vec<Choice>> =
    LazyLock::new(|| preset_times(gate::GATE_HOLD_MIN_MS, gate::GATE_HOLD_MAX_MS, [0.32, 0.63]));
static COMP_RELEASE: LazyLock<Vec<Choice>> =
    LazyLock::new(|| preset_times(gate::GATE_REL_MIN_MS, gate::GATE_REL_MAX_MS, [18., 77.]));

pub fn inspect(bytes: &[u8]) -> Result<Value> {
    preview(bytes, &Value::Array(Vec::new()))
}

pub fn preview(bytes: &[u8], edits: &Value) -> Result<Value> {
    SceneFile::parse_format(bytes, FORMAT)?.report(edits)
}

pub(super) fn layout(path: &str, count: usize, last: &str, seen: &HashSet<&str>) -> Result<Layout> {
    // Each embedded *_chn resource has one root and its matching filter.
    // A 13-column dynamics preset ends with key source. A main mix scene
    // of the same width ends with Auto, so width alone is insufficient.
    let width = match (seen.len(), path, count) {
        (1, "/gate", 8) => 8,
        (1, "/dyn", 13) => 14,
        (2, "/gate/filter", 3) if seen.contains("/gate") => 3,
        (2, "/dyn/filter", 3) if seen.contains("/dyn") => 3,
        _ => anyhow::bail!(UNSUPPORTED),
    };
    let mut row = processing::layout("channel", Some(StripKind::In), &path[1..], width)
        .context(UNSUPPORTED)?;
    if path == "/dyn" {
        row.columns.retain(|(_, id, _)| id != "comp_auto");
        for (_, id, codec) in &mut row.columns {
            if let Codec::Processing(control) = codec {
                match id.as_str() {
                    "comp_hold" => control.format = Format::Choice(&COMP_HOLD),
                    "comp_rel" => control.format = Format::Choice(&COMP_RELEASE),
                    _ => {}
                }
            }
        }
    }
    ensure!(row.columns.len() == count, UNSUPPORTED);
    if seen.len() == 1 {
        let (column, _, source) = row.columns.last().context(UNSUPPORTED)?;
        ensure!(
            *column + 1 == count && source.decode(last).is_ok(),
            UNSUPPORTED
        );
    }
    Ok(row)
}
