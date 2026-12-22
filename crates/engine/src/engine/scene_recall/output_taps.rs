//! Checks for stored output taps against the live routing.
use super::*;

pub(super) fn validate_scene_output_taps(
    saved: &[openfader_core::routing::OutputTapState],
    live: &[openfader_core::routing::OutputTapState],
    routes: &[StoredRoute],
    drv: &dyn DynDriver,
) -> anyhow::Result<()> {
    let mut live_targets = std::collections::HashSet::new();
    for row in live {
        anyhow::ensure!(
            live_targets.insert(&row.target),
            "duplicate live output tap target"
        );
    }
    anyhow::ensure!(
        !live.is_empty() && saved.len() == live.len(),
        "snapshot output tap roster incomplete"
    );
    let planes = drv.routing_planes();
    let controls = drv.destination_controls();
    let mut seen = std::collections::HashSet::new();
    for row in saved {
        anyhow::ensure!(
            seen.insert(&row.target) && live_targets.contains(&row.target),
            "invalid snapshot output tap target or value"
        );
        let tap_controls: Vec<_> = controls
            .iter()
            .filter(|c| c.surface == "routing" && c.id == "tap" && c.target == row.target)
            .collect();
        anyhow::ensure!(
            tap_controls.len() == 1
                && !tap_controls[0].read_only
                && tap_controls[0]
                    .choices
                    .iter()
                    .any(|choice| choice.value == f32::from(row.tap)),
            "snapshot output tap value is not advertised for {}",
            row.target
        );
        let destinations: Vec<_> = planes
            .iter()
            .flat_map(|p| &p.destinations)
            .filter(|d| d.output && d.id == row.target)
            .collect();
        let matching: Vec<_> = routes.iter().filter(|r| r.target == row.target).collect();
        anyhow::ensure!(
            destinations.len() == 1 && matching.len() == 1,
            "snapshot output route missing or duplicated for {}",
            row.target
        );
        let route = matching[0];
        anyhow::ensure!(
            destinations[0]
                .source_groups
                .iter()
                .any(|g| g.key == route.group
                    && route.index > 0
                    && usize::from(route.index) <= g.count)
                && row.source == format!("{} {}", route.group, route.index),
            "snapshot output source invalid for {}",
            row.target
        );
    }
    Ok(())
}
