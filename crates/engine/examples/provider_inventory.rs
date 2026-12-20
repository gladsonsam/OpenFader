//! Offline mixer-lab inventory. Only query static driver declarations.
//! Connection-dependent controls and negotiated capabilities require a live session.
use anyhow::{ensure, Context, Result};
use openfader_engine::drivers::registered_drivers;
use serde_json::json;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let name = args.next().context("expected a registered driver name")?;
    ensure!(args.next().is_none(), "expected one driver name");
    let registered = registered_drivers(None)
        .into_iter()
        .find(|driver| driver.name == name)
        .with_context(|| format!("unknown driver {name}"))?;
    let driver = &registered.driver;
    let mut registry = registered.param_registry();
    for (id, scopes) in driver.scope_restrictions() {
        registry.restrict_scopes(id, scopes);
    }

    let mut params = Vec::new();
    let mut unresolved = Vec::new();
    for &id in driver.capabilities() {
        let Some(def) = registry.find(id) else {
            unresolved.push(id);
            continue;
        };
        let choices: Vec<_> = driver
            .param_presentations()
            .iter()
            .filter(|p| p.id == id && !p.choices.is_empty())
            .map(|p| {
                let options: Vec<_> = p
                    .choices
                    .iter()
                    .map(|c| json!({"value": c.value, "label": c.label}))
                    .collect();
                json!({"conditional": p.when.is_some(), "options": options})
            })
            .collect();
        let destination = id
            .strip_prefix("send")
            .and_then(|s| s.strip_suffix("_level"))
            .and_then(|s| s.parse().ok())
            .and_then(|slot| driver.send_destination(slot));
        let scopes = driver.param_scope_tags(def);
        params.push(json!({
            "id": id, "kind": def.kind.as_str(), "scopes": scopes,
            "min": def.min, "max": def.max, "unit": def.unit,
            "read_only": driver.param_read_only(id), "choice_sets": choices,
            "destination": destination,
        }));
    }
    let topology: Vec<_> = driver
        .topology()
        .iter()
        .map(|f| {
            json!({
                "family": f.key, "kind": f.kind.as_str(), "first": f.first, "count": f.count,
                "params_scope": driver.family_scope_tags(f),
            })
        })
        .collect();
    let inventory = json!({
        "driver": name, "topology": topology, "params": params, "unresolved_ids": unresolved,
        "buses": driver.bus_count(), "mute_groups": driver.mute_group_count(),
        "routing_planes": driver.routing_planes(), "meter_targets": driver.output_meter_targets(),
        "fx_slots": driver.fx_slot_count(), "fx_types": driver.fx_type_caps(),
        "fx_insert": driver.fx_insert_supported(), "file_transfer": driver.file_transfer(),
        "native_library": driver.native_library(),
    });
    serde_json::to_writer(std::io::stdout().lock(), &inventory)?;
    Ok(())
}
