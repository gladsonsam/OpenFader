//! Scenes saved on one X32 or M32 and recalled on another. All models share
//! one address tree, so a scene keeps its shape; only connectors differ.
//! Settings for a connector this model lacks are left out and reported.
use super::scene_skips::Skipped;
use crate::drivers::{DynDriver, FittedScene};
use crate::engine::{RecallScope, StoredScene};
use anyhow::{ensure, Result};
use openfader_core::{StripFamily, StripId, StripKind};
use openfader_proto_x32::{groups::is_group_param, routing, X32Driver};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The preamp that a saved gain belongs to.
pub(crate) fn saved_headamp(params: &HashMap<String, serde_json::Value>) -> Option<i64> {
    let state: serde_json::Value =
        serde_json::from_str(params.get("x32:preamp_state")?.as_str()?).ok()?;
    state["headamp"].as_i64()
}

pub(crate) async fn fit(
    driver: &X32Driver,
    provider: &str,
    scene: &StoredScene,
    scope: Option<&RecallScope>,
    topo: &[StripFamily],
) -> Result<Option<FittedScene>> {
    let model = driver.model_facts();
    let routes = scope.is_none_or(|s| s.allows_global("routing"));
    let mut scene = scene.clone();
    let mut skipped = Skipped::default();

    if let Some(taps) = scene.output_taps.as_mut().filter(|t| t.provider == provider) {
        // Every model stores the outputs that all of them have.
        let saved: HashSet<_> = taps.values.iter().map(|t| t.target.as_str()).collect();
        ensure!(
            driver
                .read_output_taps_snapshot()
                .await?
                .iter()
                .all(|live| live.target.starts_with("outputs/aes/")
                    || saved.contains(live.target.as_str())),
            "snapshot output tap roster incomplete"
        );
        taps.values
            .retain(|t| routing::destination_fits(model, &t.target));
    }

    let destinations: BTreeMap<_, _> = DynDriver::routing_planes(driver)
        .into_iter()
        .flat_map(|plane| plane.destinations)
        .filter(|d| d.output)
        .map(|d| (d.id.clone(), d))
        .collect();
    scene.routing.retain(|row| {
        // Channels read an input bank, and every model has those.
        if row.target.is_empty() {
            return true;
        }
        let label = routing::route_dest_label(&row.target).unwrap_or_else(|_| row.target.clone());
        if !routing::destination_fits(model, &row.target) {
            if routes {
                skipped.output(&label);
            }
            return false;
        }
        let missing = destinations.get(&row.target).is_some_and(|d| {
            d.source_groups
                .iter()
                .any(|g| g.key == row.group && g.unavailable.contains(&row.index.into()))
        });
        let unchanged = || {
            driver
                .output_route_sync(&row.target)
                .is_ok_and(|live| live.source == format!("{} {}", row.group, row.index))
        };
        if !missing || unchanged() {
            return true;
        }
        if routes {
            skipped.output(&format!("Source of {label}"));
        }
        false
    });

    for strip in &mut scene.strips {
        let index = strip
            .key
            .as_deref()
            .and_then(|key| openfader_core::strip_index_for_key(topo, key))
            .map_or(strip.strip, |index| index as u16);
        if driver.has_groups(StripId(index)) {
            continue;
        }
        let family = topo.iter().find(|family| family.contains(index.into()));
        let Some(family) = family.filter(|family| family.kind != StripKind::Dca) else {
            continue;
        };
        let selected = scope.is_none_or(|s| s.matches_strip(index, topo));
        for (kind, prefix) in [("DCA groups", "dca"), ("Mute groups", "_mg")] {
            let mut lost = false;
            strip.params.retain(|id, value| {
                let group = is_group_param(id) && id.starts_with(prefix);
                lost |= group
                    && *value == serde_json::json!(true)
                    && scope.is_none_or(|s| s.allows_param_for(driver, id));
                !group
            });
            if lost && selected {
                let number = (family.count > 1).then(|| index - family.first as u16 + 1);
                skipped.add(&format!("{kind} of {}", family.name_prefix), number);
            }
        }
    }

    let wants_preamps = scope.is_none_or(|s| s.allows_param("gain"));
    for strip in &mut scene.strips {
        let index = strip
            .key
            .as_deref()
            .and_then(|key| openfader_core::strip_index_for_key(topo, key))
            .map_or(strip.strip, |index| index as u16);
        let selected = wants_preamps && scope.is_none_or(|s| s.matches_strip(index, topo));
        let Some(saved) = saved_headamp(&strip.params).filter(|_| selected) else {
            continue;
        };
        // Local preamps come first, then the ones on both AES50 ports.
        let kind = if (i64::from(model.local_inputs)..32).contains(&saved) {
            "Preamp settings for input"
        } else if !routes && driver.live_headamp(StripId(index)).await? != Some(saved) {
            // The routing stays, so this gain would reach another preamp.
            "Preamp settings for channel"
        } else {
            continue;
        };
        let had_gain = strip.params.remove("gain").is_some();
        if strip.params.remove("phantom").is_some() || had_gain {
            let number = if kind.ends_with("input") { saved } else { index.into() };
            skipped.add(kind, Some(number as u16 + 1));
        }
    }
    Ok(Some(FittedScene {
        scene,
        skipped: skipped.labels(),
    }))
}
