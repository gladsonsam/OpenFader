//! Checks for stored RTA and monitor settings against the live controls.
use super::*;

pub(super) fn stored_rta_from_controls(
    provider: &str,
    block: &[openfader_core::destinations::DestinationControl],
) -> anyhow::Result<StoredRta> {
    anyhow::ensure!(block.len() == 2, "RTA snapshot roster incomplete");
    let generation = block[0]
        .generation
        .ok_or_else(|| anyhow::anyhow!("RTA snapshot generation unavailable"))?;
    for control in block {
        anyhow::ensure!(
            control.target == "rta"
                && control.surface == "output_rta"
                && control.generation == Some(generation)
                && control.revision.is_some()
                && control
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && snapshot_control_allows(control, v.value)),
            "RTA snapshot metadata or readback invalid"
        );
    }
    let value = |id| -> anyhow::Result<f32> {
        let rows: Vec<_> = block.iter().filter(|c| c.id == id).collect();
        anyhow::ensure!(rows.len() == 1, "RTA snapshot ID missing or duplicated");
        Ok(rows[0].current.as_ref().unwrap().value)
    };
    let detector = value("detector")?;
    anyhow::ensure!(
        detector.fract() == 0.0 && (0.0..=255.0).contains(&detector),
        "RTA snapshot detector invalid"
    );
    let rta = StoredRta {
        provider: provider.to_string(),
        detector: detector as u8,
        decay: value("decay")?,
    };
    crate::local_library::validate_stored_rta(&rta, "RTA snapshot").map_err(anyhow::Error::msg)?;
    Ok(rta)
}

pub(super) fn validate_rta_recall(
    saved: &StoredRta,
    block: &[openfader_core::destinations::DestinationControl],
) -> anyhow::Result<StoredRta> {
    crate::local_library::validate_stored_rta(saved, "RTA snapshot").map_err(anyhow::Error::msg)?;
    let live = stored_rta_from_controls(&saved.provider, block)?;
    for (id, desired) in [
        ("detector", f32::from(saved.detector)),
        ("decay", saved.decay),
    ] {
        anyhow::ensure!(
            block
                .iter()
                .any(|c| c.id == id && snapshot_control_allows(c, desired)),
            "RTA snapshot value not advertised: {}",
            id
        );
    }
    Ok(live)
}

pub(in crate::engine) fn snapshot_control_allows(
    control: &openfader_core::destinations::DestinationControl,
    value: f32,
) -> bool {
    if !value.is_finite() {
        return false;
    }
    if !control.choices.is_empty() {
        return control.choices.iter().any(|c| c.value == value);
    }
    control.range.as_ref().is_some_and(|range| {
        range.min.is_finite()
            && range.max.is_finite()
            && range.min <= range.max
            && (range.min..=range.max).contains(&value)
            && range.step.is_none_or(|step| {
                step.is_finite() && step > 0.0 && {
                    let n = (value - range.min) / step;
                    (n - n.round()).abs() <= 0.001
                }
            })
    })
}

pub(super) fn stored_monitor_from_controls(
    provider: &str,
    block: &[openfader_core::destinations::DestinationControl],
) -> anyhow::Result<StoredMonitor> {
    anyhow::ensure!(
        !block.is_empty() && block.len() <= 128,
        "monitor snapshot roster incomplete"
    );
    let generation = block[0]
        .generation
        .ok_or_else(|| anyhow::anyhow!("monitor snapshot generation unavailable"))?;
    let mut values = Vec::new();
    for control in block {
        let current = control
            .current
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("monitor snapshot readback unavailable"))?;
        anyhow::ensure!(
            control.target == "monitor"
                && control.surface == "output_monitor"
                && control.generation == Some(generation)
                && control.revision.is_some()
                && current.verified
                && snapshot_control_allows(control, current.value),
            "monitor snapshot metadata or readback invalid"
        );
        values.push(StoredMonitorValue {
            id: control.id.clone(),
            value: current.value,
        });
    }
    let monitor = StoredMonitor {
        provider: provider.to_string(),
        values,
    };
    crate::local_library::validate_stored_monitor(&monitor, "monitor snapshot")
        .map_err(anyhow::Error::msg)?;
    Ok(monitor)
}

pub(super) fn validate_monitor_recall(
    saved: &StoredMonitor,
    block: &[openfader_core::destinations::DestinationControl],
) -> anyhow::Result<()> {
    crate::local_library::validate_stored_monitor(saved, "monitor snapshot")
        .map_err(anyhow::Error::msg)?;
    let live = stored_monitor_from_controls(&saved.provider, block)?;
    anyhow::ensure!(
        saved.values.len() == live.values.len(),
        "monitor snapshot roster mismatch"
    );
    for row in &saved.values {
        anyhow::ensure!(
            block
                .iter()
                .any(|c| c.id == row.id && snapshot_control_allows(c, row.value)),
            "monitor snapshot ID or value not advertised: {}",
            row.id
        );
    }
    Ok(())
}
