//! Scenes saved on one WING model and recalled on another. The models share
//! one parameter tree; only their own connectors differ. Sources that this
//! model lacks are left out and reported.
use super::scene_skips::Skipped;
use crate::drivers::FittedScene;
use crate::engine::{RecallScope, StoredScene};
use anyhow::Result;
use openfader_core::{
    input_processors::same_capture, MixerDriver, StripFamily, StripId, StripKind,
};
use openfader_proto_wing::{WingDriver, ROUTING_GROUPS};

/// Group and number of a saved source, which is stored as one number.
fn saved_source(value: Option<&serde_json::Value>) -> Option<(&'static str, u8)> {
    let id = value?.as_f64()? as usize;
    let (group, _, _) = ROUTING_GROUPS.get(id / 1000)?;
    Some((group, u8::try_from(id % 1000).ok()?))
}

pub(crate) async fn fit(
    driver: &WingDriver,
    scene: &StoredScene,
    scope: Option<&RecallScope>,
    topo: &[StripFamily],
) -> Result<Option<FittedScene>> {
    let groups = driver.source_groups();
    let missing = |group: &str, index: u8| {
        matches!(group, "LCL" | "AUX" | "USR")
            && !groups
                .iter()
                .any(|(key, _, count)| *key == group && index <= *count)
    };
    let mut scene = scene.clone();
    let mut skipped = Skipped::default();
    let resolve = |key: Option<&str>, position: u16| {
        key.and_then(|key| openfader_core::strip_index_for_key(topo, key))
            .map_or(position, |index| index as u16)
    };
    let mut source = |strip: u16| {
        let family = topo.iter().find(|family| family.contains(strip.into()));
        if let Some(family) = family.filter(|_| scope.is_none_or(|s| s.matches_strip(strip, topo))) {
            let kind = match family.kind {
                StripKind::Ret => "Source of aux input",
                _ => "Source of channel",
            };
            skipped.add(kind, Some(strip - family.first as u16 + 1));
        }
    };
    let routing = scope.is_none_or(|s| s.allows_global("routing"));
    let outputs: std::collections::HashMap<String, String> = driver
        .output_planes()
        .iter()
        .flat_map(|plane| {
            (1..=plane.count).map(|n| (format!("{}/{n:02}", plane.key), format!("{} {n}", plane.label)))
        })
        .collect();
    let mut lost_outputs = Vec::new();
    scene.routing.retain(|row| {
        if row.target.starts_with("output/") {
            let label = outputs.get(&row.target);
            let keep = label.is_some() && !missing(&row.group, row.index);
            // An output that played nothing is not missed.
            if !keep && routing && !row.group.is_empty() {
                lost_outputs.push(match label {
                    Some(label) => format!("Source of {label}"),
                    None => "Outputs this model does not have".into(),
                });
            }
            return keep;
        }
        let keep = !missing(&row.group, row.index);
        if !keep && routing {
            source(resolve(row.key.as_deref(), row.strip));
        }
        keep
    });
    let sources = scope.is_none_or(|s| s.allows_param_for(driver, "source_a"));
    let gains = scope.is_none_or(|s| s.allows_param_for(driver, "gain"));
    let mut preamps = Vec::new();
    for saved in &mut scene.strips {
        let strip = resolve(saved.key.as_deref(), saved.strip);
        let params = &mut saved.params;
        let alternate = params.get("source_select").and_then(|v| v.as_f64()) == Some(1.);
        let mut lost = false;
        for (id, playing) in [("source_a", !alternate), ("source_b", alternate)] {
            if saved_source(params.get(id)).is_some_and(|(group, index)| missing(group, index)) {
                params.remove(id);
                if sources {
                    source(strip);
                }
                lost |= playing;
            }
        }
        // The gain of a source that stays out would reach another preamp.
        if !lost && !sources && gains && params.contains_key("gain") {
            for id in ["source_a", "source_b", "source_select"] {
                let live = driver.get_param(StripId(strip), id).await?;
                let live = crate::local_library::param_value_json(&live);
                lost |= params
                    .get(id)
                    .is_some_and(|saved| !same_capture(saved, &live));
            }
        }
        if !lost {
            continue;
        }
        params.remove("wing:source_mode");
        let had_gain = params.remove("gain").is_some();
        if (params.remove("phantom").is_some() || had_gain)
            && gains
            && scope.is_none_or(|s| s.matches_strip(strip, topo))
        {
            preamps.push(strip);
        }
    }
    for strip in preamps {
        let family = topo.iter().find(|family| family.contains(strip.into()));
        if let Some(family) = family {
            let kind = match family.kind {
                StripKind::Ret => "Preamp settings for aux input",
                _ => "Preamp settings for channel",
            };
            skipped.add(kind, Some(strip - family.first as u16 + 1));
        }
    }
    for label in lost_outputs {
        skipped.output(&label);
    }
    Ok(Some(FittedScene {
        scene,
        skipped: skipped.labels(),
    }))
}
