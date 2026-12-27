//! Scenes on mixers whose input patch is read but not set from here.
//! Preamp settings saved for another input are left out and reported.
use super::scene_skips::Skipped;
use crate::drivers::{DynDriver, FittedScene};
use crate::engine::{RecallScope, StoredScene};
use anyhow::Result;
use openfader_core::{ParamValue, StripFamily, StripId};

pub(crate) async fn fit(
    drv: &dyn DynDriver,
    scene: &StoredScene,
    scope: Option<&RecallScope>,
    topo: &[StripFamily],
) -> Result<Option<FittedScene>> {
    let mut scene = scene.clone();
    let mut skipped = Skipped::default();
    for strip in &mut scene.strips {
        let index = strip
            .key
            .as_deref()
            .and_then(|key| openfader_core::strip_index_for_key(topo, key))
            .map_or(strip.strip, |index| index as u16);
        let Some(saved) = strip.params.get("source").and_then(|value| value.as_str()) else {
            continue;
        };
        if scope.is_some_and(|scope| !scope.matches_strip(index, topo)) {
            continue;
        }
        if drv.get_param(StripId(index), "source").await? == ParamValue::Text(saved.to_string()) {
            continue;
        }
        let mut lost = false;
        strip.params.retain(|id, _| {
            let own = drv.input_params().contains(&id.as_str());
            lost |= own && scope.is_none_or(|scope| scope.allows_param_for(drv, id));
            !own
        });
        if lost {
            skipped.add("Preamp settings for channel", Some(index + 1));
        }
    }
    Ok(Some(FittedScene {
        scene,
        skipped: skipped.labels(),
    }))
}
