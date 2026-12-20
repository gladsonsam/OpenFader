//! Verify the final scene as one batch. Mutes, bypass and a different
//! return bank never prove a route silent. A strict level reduction is the
//! only cross-send edit allowed without an unambiguous routing graph.
use super::{Codec, Field, SceneFile};
use crate::{fx, fx_routes, mapping, mix, XAIR_TOPOLOGY};
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, HashMap};

pub(super) fn cross(key: &str, id: &str) -> Option<(u8, u8)> {
    if !key.starts_with("fxret/") || !id.starts_with("send") {
        return None;
    }
    let strip = openfader_core::strip_index_for_key(&XAIR_TOPOLOGY, key)?;
    mapping::cross_fx_send(strip as u16, id)
}

fn assignment(f: &Field<'_>) -> bool {
    matches!(f.id.as_str(), "insert_on" | "insert_sel")
        || f.id.ends_with("_insert")
        || (f.key.starts_with("fxret/") && matches!(f.id.as_str(), "return_bank" | "return_usb"))
}

pub(super) fn validate(
    scene: &SceneFile<'_>,
    edits: &BTreeMap<usize, String>,
    output: &str,
) -> Result<()> {
    let mut changed = false;
    let mut candidates = Vec::new();
    for (&i, token) in edits {
        let field = &scene.fields[i];
        if let Some(pair) = cross(&field.key, &field.id) {
            if matches!(field.codec, Codec::Level)
                && field
                    .codec
                    .decode(token)?
                    .as_f64()
                    .zip(field.value.as_f64())
                    .is_some_and(|(after, before)| after < before)
            {
                continue;
            }
            // Even a tap change on a silent route must use free endpoints.
            candidates.push(pair);
        } else if !assignment(field) {
            continue;
        }
        changed = true;
    }
    if !changed {
        return Ok(());
    }

    let mut graph = fx_routes::Graph::default();
    let mut assignments = HashMap::new();
    for (i, f) in scene
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| assignment(f))
    {
        let token = edits.get(&i);
        let value = match token {
            Some(token) => f.codec.decode(token)?,
            None => f.value.clone(),
        };
        let id = if f.id.ends_with("_insert") {
            "mode"
        } else {
            &f.id
        };
        assignments.insert((f.path, id), (value, token.is_some()));
    }
    let lookup = |path: &str, id: &str| {
        assignments
            .get(&(path, id))
            .cloned()
            .context("Incomplete FX route assignments")
    };
    for slot in fx::SLOT_MIN..=fx::SLOT_MAX {
        let (mode, switching) = lookup(&format!("/fx/{slot}"), "mode")?;
        let (bank, changing) = lookup(&format!("/rtn/{slot}/preamp"), "return_bank")?;
        lookup(&format!("/rtn/{slot}/config"), "return_usb")?;
        // Switching to a local return or send mode can also activate a
        // dormant path. Require that slot's sends to be silent in the result.
        if switching || changing || mode.as_bool() != Some(false) || bank.as_f64() != Some(0.) {
            graph.reserve(slot);
        }
    }
    for root in fx_routes::insert_roots() {
        let path = format!("{root}/insert");
        lookup(&path, "insert_on")?;
        let selector = lookup(&path, "insert_sel")?
            .0
            .as_f64()
            .context("Unknown insert selector")? as u8;
        // Both A and B reserve the entire slot, including bypassed inserts.
        let slot = if root == "/lr" {
            selector
        } else {
            selector.div_ceil(2)
        };
        graph.assign(root.starts_with("/ch/"), slot);
    }
    for (src, dst) in candidates {
        graph.check(src, dst)?;
    }

    // Read the rendered triples, including opaque self-sends and subgroup
    // switches. Reject leaf overrides and ambiguous layouts, never fill in
    // a missing route from defaults.
    let mut sends = HashMap::new();
    for row in output.trim_start_matches('\u{feff}').lines() {
        let mut words = row.split_ascii_whitespace();
        let Some(path) = words.next() else { continue };
        if path.starts_with("/rtn/") && path.contains("/mix/") {
            sends.insert(path, words);
        } else if let Some(slot) = path.strip_prefix("/fx/") {
            let slot = slot.strip_suffix("/par").unwrap_or(slot);
            ensure!(
                (fx::SLOT_MIN..=fx::SLOT_MAX).any(|n| slot == n.to_string()),
                "Ambiguous FX slot record"
            );
        } else {
            ensure!(
                !path.contains("/insert/")
                    && (!path.ends_with("/insert")
                        || assignments.contains_key(&(path, "insert_sel")))
                    && !(path.starts_with("/rtn/")
                        && (path.contains("/preamp/") || path.contains("/config/"))),
                "Ambiguous FX assignment record"
            );
        }
    }
    for src in fx::SLOT_MIN..=fx::SLOT_MAX {
        for dst in fx::SLOT_MIN..=fx::SLOT_MAX {
            let path = format!("/rtn/{src}/mix/{:02}", mix::AUX_SENDS + dst);
            let mut words = sends
                .remove(path.as_str())
                .context("Missing FX return send")?;
            let level = words.next().context("Missing FX return level")?;
            ensure!(
                words.next() == Some("OFF"),
                "Unexpected FX subgroup assignment"
            );
            (Codec::Tap { bus: false }).decode(words.next().context("Missing FX return tap")?)?;
            ensure!(words.next().is_none(), "Ambiguous FX return send");
            if Codec::Level.decode(level)?.as_f64() != Some(f64::from(mix::SEND_MIN_DB)) {
                graph.connect(src, dst)?;
            }
        }
    }
    graph.validate()
}
