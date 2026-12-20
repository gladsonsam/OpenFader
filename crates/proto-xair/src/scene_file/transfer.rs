//! Offline exchange between one native processor preset and one scene input.
//! Both documents are required. Only existing, mutually representable fields
//! change. In particular, compressor Auto exists only in a scene.
use super::{channel, mapping, processing, Field, SceneFile, StripKind, FORMAT, XAIR_TOPOLOGY};
use anyhow::{ensure, Context, Result};
use openfader_core::{strip_index_for_key, strip_key_for_index};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const INCOMPLETE: &str = "Choose an input with the complete processor and key filter.";

struct Slot<'a> {
    key: String,
    processor: &'static str,
    fields: BTreeMap<&'a str, &'a Field<'a>>,
    preserved: BTreeMap<&'a str, String>,
    relative: bool,
    source_reason: Option<String>,
}

impl Slot<'_> {
    fn description(&self) -> Value {
        json!({"key":self.key,"processor":&self.processor[1..],
            "label":channel::processor(self.processor),"field_count":self.fields.len(),
            "field_ids":self.fields.keys().collect::<Vec<_>>(),
            "preserved":self.preserved,
            "relative":self.relative,"can_source":self.source_reason.is_none(),
            "source_reason":self.source_reason})
    }
}

fn slot<'a>(document: &'a SceneFile<'a>, key: &str, processor: &'static str) -> Option<Slot<'a>> {
    let prefix = if document.format == channel::FORMAT {
        if key != "channel" {
            return None;
        }
        String::new()
    } else {
        let strip = strip_index_for_key(&XAIR_TOPOLOGY, key)?;
        if strip_key_for_index(&XAIR_TOPOLOGY, strip)?.as_str() != key {
            return None;
        }
        let (StripKind::In, root) = mapping::strip_root(u16::try_from(strip).ok()?).ok()? else {
            return None;
        };
        root
    };
    let root = format!("{prefix}{processor}");
    let filter = format!("{root}/filter");
    // A separate opaque leaf in the same block could override the aggregate
    // after another editor opens the file. Do not guess record precedence.
    if document.omissions.iter().any(|row| {
        row["path"].as_str().is_some_and(|path| {
            path != filter
                && path
                    .strip_prefix(&root)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }) {
        return None;
    }
    let mut fields = BTreeMap::new();
    let mut preserved = BTreeMap::new();
    let mut root_fields = 0;
    let mut filter_fields = 0;
    for field in document.fields.iter().filter(|f| f.key == key) {
        if field.path == root {
            // Show the scene-only value on the channel before import. It
            // never joins the transferable set, in either direction.
            if field.id == "comp_auto" {
                let label = channel::local_label(&field.label, channel::processor(processor)?);
                if preserved.insert(field.id.as_str(), label).is_some() {
                    return None;
                }
                continue;
            }
            root_fields += 1;
        } else if field.path == filter {
            filter_fields += 1;
        } else {
            continue;
        }
        if fields.insert(field.id.as_str(), field).is_some() {
            return None;
        }
    }
    let width = match processor {
        "/gate" => 8,
        "/dyn" => 13,
        _ => return None,
    };
    if root_fields != width || filter_fields != 3 {
        return None;
    }
    let relative = document.format == channel::FORMAT;
    if preserved.len() != usize::from(!relative && processor == "/dyn") {
        return None;
    }
    // A preset with a factory-only duration remains a valid destination.
    // Check the scene's own codecs before offering it as a source.
    let source_reason = if relative && processor == "/dyn" {
        let row = processing::layout(key, Some(StripKind::In), "dyn", width + 1)?;
        row.columns.into_iter().find_map(|(_, id, codec)| {
            let field = fields.get(id.as_str())?;
            codec
                .encode(&field.value)
                .is_err()
                .then(|| format!("{} has no exact scene value.", field.label))
        })
    } else {
        None
    };
    Some(Slot {
        key: key.to_owned(),
        processor,
        fields,
        preserved,
        relative,
        source_reason,
    })
}

fn preset<'a>(document: &'a SceneFile<'a>) -> Option<Slot<'a>> {
    ["/gate", "/dyn"]
        .into_iter()
        .find_map(|path| slot(document, "channel", path))
}

pub(super) fn slots(document: &SceneFile<'_>) -> Vec<Value> {
    if document.format == channel::FORMAT {
        return preset(document)
            .into_iter()
            .map(|s| s.description())
            .collect();
    }
    let mut out = Vec::new();
    for family in XAIR_TOPOLOGY.iter().filter(|f| f.kind == StripKind::In) {
        for index in family.first..family.first + family.count {
            let Some(key) = strip_key_for_index(&XAIR_TOPOLOGY, index) else {
                continue;
            };
            for path in ["/gate", "/dyn"] {
                if let Some(scope) = slot(document, &key, path) {
                    out.push(scope.description());
                }
            }
        }
    }
    out
}

pub fn to_scene(destination: &[u8], source: &[u8], key: &str) -> Result<Value> {
    exchange(
        SceneFile::parse(destination)?,
        SceneFile::parse_format(source, channel::FORMAT)?,
        key,
    )
}

pub fn to_preset(destination: &[u8], source: &[u8], key: &str) -> Result<Value> {
    exchange(
        SceneFile::parse_format(destination, channel::FORMAT)?,
        SceneFile::parse(source)?,
        key,
    )
}

fn exchange(destination: SceneFile<'_>, source: SceneFile<'_>, key: &str) -> Result<Value> {
    let to_scene = destination.format == FORMAT;
    let (scene, channel) = if to_scene {
        (&destination, &source)
    } else {
        (&source, &destination)
    };
    let relative = preset(channel).context("Choose a complete gate or compressor preset.")?;
    let absolute = slot(scene, key, relative.processor).context(INCOMPLETE)?;
    let (from, to) = if to_scene {
        (&relative, &absolute)
    } else {
        (&absolute, &relative)
    };
    let mut edits = Vec::with_capacity(from.fields.len());
    for (id, field) in &from.fields {
        let target = to.fields.get(id).context(INCOMPLETE)?;
        // Format-specific choices can differ, particularly native hold and
        // release times. Never transfer their option index or round them.
        ensure!(
            target.codec.encode(&field.value).is_ok(),
            "{} has no exact match in the destination.",
            field.label
        );
        edits.push(json!({"key":to.key,"id":id,"from":target.value,"value":field.value}));
    }
    let mut report = destination.report(&Value::Array(edits))?;
    let mut transfer = absolute.description();
    transfer["source_format"] = json!(source.format);
    report["transfer"] = transfer;
    Ok(report)
}
