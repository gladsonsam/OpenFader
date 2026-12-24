//! Routing operations.

use super::*;

/// Display-reader input snapshot: (strip, target) -> (label, value).
type InputBulkMap = std::collections::HashMap<(u16, String), (String, Value)>;

impl Engine {
    pub(super) async fn patch_input_guarded(
        &self,
        strip: u16,
        target: &str,
        source: Option<(&str, u8)>,
        context: &Option<(String, u64, String, Option<Value>)>,
        writer: &str,
        policy_revision: u64,
    ) -> anyhow::Result<crate::drivers::RoutingPatch> {
        let (driver, generation, _, guard) = context
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("input route requires a current routing selection"))?;
        let check = |members: &[StripId]| -> anyhow::Result<()> {
            anyhow::ensure!(
                self.session_live(driver, *generation),
                "routing session changed"
            );
            let policy = self.policy_of(writer);
            policy.allow_patch()?;
            for member in std::iter::once(StripId(strip)).chain(members.iter().copied()) {
                policy.allow_strip(member)?;
                self.ensure_unlocked(member.0, writer)?;
            }
            anyhow::ensure!(
                self.client_policy_revision(writer) == Some(policy_revision),
                "Input routing access changed"
            );
            Ok(())
        };
        let patch = self
            .active_drv()
            .patch_target_guarded(StripId(strip), target, source, guard.as_ref(), &check)
            .await?;
        check(&[]).map_err(|e| anyhow::anyhow!("{e}; routing result uncertain"))?;
        self.apply_inbound(strip, "_preamp_routes_dirty", &ParamValue::Bool(true));
        Ok(patch)
    }
    /// Sample native revisions on the existing shell/control cadence. No new ticker.
    pub(super) fn output_routing_fingerprint(
        &self,
        driver: &str,
    ) -> Vec<(String, Option<openfader_core::routing::RouteState>)> {
        let drv = self.drv(driver);
        drv.output_destination_ids()
            .into_iter()
            .map(|id| {
                let state = drv.output_route(&id).ok();
                (id, state)
            })
            .collect()
    }

    /// Resolve only provider-owned stable IDs. Positional routing remains a
    /// compatibility write adapter, never the source of advertised destinations.
    pub(super) fn routing_command(
        &self,
        driver: &str,
        epoch: u64,
        destination: &str,
        source: Option<crate::protocol::RoutingSource>,
    ) -> anyhow::Result<Cmd> {
        anyhow::ensure!(
            driver == self.active_driver() && epoch == self.connection_gen.load(Ordering::Acquire),
            "routing session changed"
        );
        let dest = self
            .drv(driver)
            .routing_planes()
            .into_iter()
            .flat_map(|p| p.destinations)
            .find(|d| d.id == destination)
            .ok_or_else(|| anyhow::anyhow!("unknown routing destination"))?;
        anyhow::ensure!(!dest.output, "output requires guarded stable command");
        Ok(if let Some(source) = source {
            // The shared write guard checks the destination-specific allowlist.
            Cmd::PatchSet {
                strip: dest.strip,
                key: Some(dest.key),
                target: dest.target,
                group: source.group,
                index: source.index,
            }
        } else {
            Cmd::PatchClear {
                strip: dest.strip,
                key: Some(dest.key),
                target: dest.target,
            }
        })
    }

    pub(super) fn validate_routing_context(
        &self,
        context: &Option<(String, u64, String, Option<Value>)>,
        current: &Value,
        writer: &str,
        policy_revision: u64,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.client_policy_revision(writer) == Some(policy_revision),
            "Input routing access changed"
        );
        if let Some((driver, epoch, expected, _)) = context {
            anyhow::ensure!(
                *driver == self.active_driver()
                    && *epoch == self.connection_gen.load(Ordering::Acquire),
                "routing session changed"
            );
            let current = current
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("routing state unknown"))?;
            anyhow::ensure!(
                current == expected
                    || (parse_source(current).is_some()
                        && parse_source(current) == parse_source(expected)),
                "routing source changed; select the destination again"
            );
        }
        Ok(())
    }

    /// Validate legacy and identity-addressed writes against the same provider contract.
    pub(super) async fn guard_routing_write(
        &self,
        strip: u16,
        target: &str,
        source: Option<(&str, u8)>,
        writer: &str,
    ) -> anyhow::Result<u64> {
        let policy_revision = self
            .client_policy_revision(writer)
            .ok_or_else(|| anyhow::anyhow!("Input routing client disconnected"))?;
        let policy = self.policy_of(writer);
        policy.allow_strip(StripId(strip))?;
        policy.allow_patch()?;
        let drv = self.active_drv();
        let dest = drv
            .routing_planes()
            .into_iter()
            .flat_map(|p| p.destinations)
            .find(|d| {
                !d.output && d.strip == strip && d.target == drv.canonical_routing_target(target)
            })
            .ok_or_else(|| {
                anyhow::anyhow!("legacy patch requires advertised input strips and targets")
            })?;
        if let Some((group, index)) = source {
            let allowed = dest
                .source_groups
                .iter()
                .find(|g| g.key == group)
                .ok_or_else(|| {
                    anyhow::anyhow!("unknown patch group {group:?} for routing destination")
                })?;
            anyhow::ensure!(
                index > 0 && usize::from(index) <= allowed.count,
                "patch index {index} out of range 1..={}",
                allowed.count
            );
        } else {
            anyhow::ensure!(dest.clearable, "destination cannot be cleared");
        }
        for member in drv
            .control_members(StripId(strip), drv.routing_control(target))
            .await?
        {
            policy.allow_strip(member)?;
            self.ensure_unlocked(member.0, writer)?;
        }
        Ok(policy_revision)
    }

    /// True when the FX cache needs no fill: design racks are in-memory
    /// complete and rack-less rows are honest placeholders; only a numbered
    /// row with a known type but a short param set wants the worker.
    pub(super) fn fx_cache_complete(&self) -> bool {
        if self.active_drv().fx_flavor() != FxFlavor::Numbered {
            return true;
        }
        self.fx_cache.read().unwrap().iter().all(|row| {
            match self
                .active_drv()
                .fx_type_index_for_slot(row.slot, &row.fx_type)
            {
                None => true,
                Some(index) => {
                    let used = self
                        .active_drv()
                        .fx_type_param_count_for_slot(row.slot, index)
                        .unwrap_or(0);
                    row.params.len() >= used
                }
            }
        })
    }

    pub(super) async fn project_param_dependents(
        &self,
        strip: u16,
        field: &str,
        writer: &str,
        out: &mut Vec<Event>,
    ) {
        let drv = self.active_drv();
        let ids = drv.param_dependents(field);
        for id in ids {
            self.evict_param_unless_fresh(StripId(strip), id, Instant::now());
        }
        let reads = ids.iter().map(|id| drv.get_param_display(StripId(strip), id));
        for (id, value) in ids.iter().zip(futures::future::join_all(reads).await) {
            if let Ok(value) = value {
                out.push(Event::Param {
                    ch: strip,
                    field: id.to_string(),
                    value: param_value_json(&value),
                    by: Some(writer.to_string()),
                    key: self.active_strip_key(strip),
                    authority: Some("accepted".to_string()),
                });
            }
        }
    }

    /// Share the parameter projection for patch and clear writes without
    /// promoting an acknowledged cache word into mixer verification.
    pub(super) async fn project_routing_patch(
        &self,
        strip: u16,
        writer: &str,
        patch: &crate::drivers::RoutingPatch,
        out: &mut Vec<Event>,
    ) {
        if let Some((field, written)) = &patch.param {
            let written = param_value_json(written);
            self.settle_read(strip, field);
            let refreshed = self.refresh_param(StripId(strip), field, &written).await;
            let (value, authority) = match refreshed {
                Some(v) => (v, "verified"),
                None => (written, "accepted"),
            };
            out.push(Event::Param {
                ch: strip,
                field: field.to_string(),
                value,
                by: Some(writer.to_string()),
                key: self.active_strip_key(strip),
                authority: Some(authority.to_string()),
            });
            self.project_param_dependents(strip, field, writer, out)
                .await;
        }
    }

    /// Current routing display: one row per input and named patch target.
    /// Providers may retain accepted-write continuity; this is not verified
    /// parameter evidence (that remains in the provenance-aware param plane).
    pub(super) async fn routing_message(&self) -> Event {
        let driver = self.active_driver();
        let drv = self.drv(&driver);
        let catalog = drv.routing_planes();
        let mut destinations: Vec<PatchEntry> = Vec::new();
        let input_bulk = input_routes_bulk(drv.as_ref(), &catalog).await;
        for r in self.routing_snapshot_on(&driver, input_bulk.as_ref()).await {
            let guard = if drv.input_patch_requires_guard() {
                input_bulk
                    .as_ref()
                    .and_then(|m| m.get(&(r.strip, r.target.clone())))
                    .map(|(_, guard)| guard.clone())
            } else {
                None
            };
            if drv.input_patch_requires_guard()
                && !guard.as_ref().is_some_and(|guard| {
                    drv.input_route_guard_matches(&r.target, &r.group, r.index, guard)
                })
            {
                continue;
            }
            destinations.push(PatchEntry {
                guard,
                destination: catalog
                    .iter()
                    .flat_map(|p| &p.destinations)
                    .find(|d| d.strip == r.strip && d.target == r.target)
                    .map(|d| d.id.clone()),
                // Provider display may include accepted writes. Never label it verified.
                authority: Some("provider_display".to_string()),
                target: r.target,
                strip: r.strip,
                key: r.key,
                label: if r.group.is_empty() && r.index == 0 {
                    "-".to_string()
                } else {
                    format!("{} {:02}", r.group, r.index)
                },
                group: r.group,
                index: r.index,
            });
        }
        // Routes the provider reports but does not offer as a destination.
        let topology = drv.topology();
        let mut read_only: Vec<_> = input_bulk
            .iter()
            .flatten()
            .filter(|(_, (_, guard))| guard["read_only"] == true)
            .collect();
        read_only.sort_by_key(|(id, _)| *id);
        for ((strip, target), (label, guard)) in read_only {
            let Some((group, index)) = parse_route_label(label) else {
                continue;
            };
            destinations.push(PatchEntry {
                guard: Some(guard.clone()),
                destination: None,
                authority: Some("provider_display".to_string()),
                target: target.clone(),
                strip: *strip,
                key: openfader_core::strip_key_for_index(&topology, usize::from(*strip)),
                label: format!("{group} {index:02}"),
                group,
                index,
            });
        }
        for dest in catalog
            .iter()
            .flat_map(|p| &p.destinations)
            .filter(|d| d.output)
        {
            let Ok(state) = drv.output_route(&dest.id) else {
                continue;
            };
            let (group, index) = if state.source == "-" {
                (String::new(), 0)
            } else if let Some(source) = parse_source(&state.source) {
                source
            } else {
                continue;
            };
            destinations.push(PatchEntry {
                guard: Some(route_guard(&state)),
                destination: Some(dest.id.clone()),
                authority: Some("verified".into()),
                target: dest.target.clone(),
                strip: dest.strip,
                key: Some(dest.key.clone()),
                group,
                index,
                label: state.source,
            });
        }
        let patches = destinations
            .iter()
            // Preserve legacy absence-as-unpatched behavior for single-target clients.
            .filter(|r| {
                r.guard.is_none() && (!r.target.is_empty() || !r.group.is_empty() || r.index != 0)
            })
            .cloned()
            .collect();
        Event::Routing {
            patches,
            destinations,
            sockets: drv.source_sockets(),
        }
    }

    /// Best-effort input rows for display frames. Durable captures use the
    /// strict reader below, including output ports under stable destination IDs.
    pub(super) async fn routing_snapshot_on(
        &self,
        driver: &str,
        input_bulk: Option<&InputBulkMap>,
    ) -> Vec<StoredRoute> {
        let drv = self.drv(driver);
        let planes = drv.routing_planes();
        if planes.is_empty() {
            return Vec::new();
        }
        // The executable provider contract owns the destination universe; input
        // topology is only used by the compatibility adapter, never by this reader.
        let bulk = drv.source_bulk();
        let mut out = Vec::new();
        let inputs: Vec<_> = planes
            .into_iter()
            .flat_map(|p| p.destinations)
            .filter(|d| !d.output)
            .collect();
        let labels = input_route_labels(drv.as_ref(), &inputs, input_bulk, &bulk).await;
        for (dest, label) in inputs.into_iter().zip(labels) {
            let Some(label) = label else {
                continue;
            };
            let route = parse_route_label(&label);
            if let Some((group, index)) = route {
                out.push(StoredRoute {
                    target: dest.target,
                    strip: dest.strip,
                    key: Some(dest.key),
                    group,
                    index,
                });
            }
        }
        out
    }

    /// Read every advertised route on the pinned provider. Output IDs are saved
    /// in `target` with no strip key; recall obtains a fresh provider guard.
    pub(super) async fn capture_routing_on(
        &self,
        driver: &str,
    ) -> anyhow::Result<Vec<StoredRoute>> {
        let drv = self.drv(driver);
        let planes = drv.routing_planes();
        if planes.is_empty() {
            return Ok(Vec::new());
        }
        // The executable provider contract owns the destination universe; input
        // topology is only used by the compatibility adapter, never by this reader.
        let bulk = drv.source_bulk();
        let input_bulk = input_routes_bulk(drv.as_ref(), &planes).await;
        let mut out = Vec::new();
        let destinations: Vec<_> = planes.into_iter().flat_map(|p| p.destinations).collect();
        let labels =
            input_route_labels(drv.as_ref(), &destinations, input_bulk.as_ref(), &bulk).await;
        if destinations.iter().any(|dest| dest.output) {
            drv.refresh_output_routes().await?;
        }
        for (dest, label) in destinations.into_iter().zip(labels) {
            let label = if dest.output {
                Some(match drv.output_route(&dest.id) {
                    Ok(route) => route.source,
                    Err(_) => drv.read_output_route(&dest.id).await?.source,
                })
            } else {
                label
            };
            let label = label.ok_or_else(|| {
                anyhow::anyhow!("snapshot capture incomplete: route {} unavailable", dest.id)
            })?;
            let route = parse_route_label(&label);
            let (group, index) = route.ok_or_else(|| {
                anyhow::anyhow!(
                    "snapshot capture incomplete: route {} source {label:?} unsupported",
                    dest.id
                )
            })?;
            out.push(StoredRoute {
                target: if dest.output { dest.id } else { dest.target },
                strip: dest.strip,
                key: if dest.output { None } else { Some(dest.key) },
                group,
                index,
            });
        }
        Ok(out)
    }

    /// Recall routing snapshot rows (routing-capable drivers only;
    /// skipped elsewhere). Rows resolve their stable key first (desk-switch
    /// survival) and fall back to the positional strip.
    pub(super) async fn recall_routing(
        &self,
        routing: &[StoredRoute],
        writer: &str,
        out: &mut Vec<Event>,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let drv = self.active_drv();
        let planes = drv.routing_planes();
        if planes.is_empty() {
            return Ok(());
        }
        let outputs: HashMap<&str, &crate::protocol::RoutingDestinationCaps> = planes
            .iter()
            .flat_map(|plane| &plane.destinations)
            .filter(|destination| destination.output)
            .map(|destination| (destination.id.as_str(), destination))
            .collect();
        let driver = self.active_driver();
        let topo = self.driver_topology(&driver);
        let strip_of = |row: &StoredRoute| {
            row.key
                .as_deref()
                .and_then(|k| openfader_core::strip_index_for_key(&topo, k))
                .map_or(row.strip, |i| i as u16)
        };
        let fresh = !routing.is_empty() && drv.refresh_output_routes().await?;
        // Leave routes alone that already play the saved source.
        let in_place = futures::future::join_all(routing.iter().map(|row| async {
            let output = drv.output_route(&row.target).ok();
            if !(drv.scene_reads_first() && output.is_none() || fresh && output.is_some()) {
                return false;
            }
            let wanted = if row.group.is_empty() && row.index == 0 {
                "-".to_string()
            } else {
                format!("{} {}", row.group, row.index)
            };
            if let Some(state) = output {
                return state.source == wanted;
            }
            let live = drv.routing_source(StripId(strip_of(row)), &row.target);
            live.await.is_ok_and(|label| label == wanted)
        }))
        .await;
        // Routes that can move each other stay in order, and so do the two of a
        // stereo pair. The others do not wait for them.
        let at_once = drv.scene_strips_at_once().max(1);
        let mut lanes = BTreeMap::<String, Vec<(usize, &StoredRoute)>>::new();
        for (place, (row, in_place)) in routing.iter().zip(in_place).enumerate() {
            if in_place {
                continue;
            }
            let lane = if at_once == 1 {
                String::new()
            } else if outputs.contains_key(row.target.as_str()) {
                drv.scene_route_group(&row.target).to_string()
            } else {
                format!("strips {}", strip_of(row) / 2)
            };
            lanes.entry(lane).or_default().push((place, row));
        }
        let unchanged = std::sync::Mutex::new(Vec::new());
        let events = std::sync::Mutex::new(BTreeMap::new());
        let turn = tokio::sync::Mutex::new(());
        let mut work = Vec::<Vec<crate::side_by_side::Step<'_>>>::new();
        for rows in lanes.into_values() {
            let (drv, outputs, strip_of) = (drv.as_ref(), &outputs, &strip_of);
            let (unchanged, events, turn) = (&unchanged, &events, &turn);
            let mut lane = Vec::<crate::side_by_side::Step<'_>>::new();
            for (place, row) in rows {
                lane.push(Box::pin(async move {
                    check()?;
                    if let Some(dest) = outputs.get(row.target.as_str()) {
                        let source = if row.group.is_empty() && row.index == 0 {
                            anyhow::ensure!(dest.clearable, "snapshot output cannot be cleared");
                            "-".to_string()
                        } else {
                            anyhow::ensure!(
                                dest.source_groups.iter().any(|g| g.key == row.group
                                    && row.index > 0
                                    && usize::from(row.index) <= g.count),
                                "snapshot output source unavailable"
                            );
                            format!("{} {}", row.group, row.index)
                        };
                        let state = drv.read_output_route(&row.target).await?;
                        if state.source == source {
                            unchanged.lock().unwrap().push((row, state));
                            return Ok(());
                        }
                        drv.set_output_route(&row.target, &source, &state, &|| check().is_ok())
                            .await?;
                        return Ok(());
                    }
                    anyhow::ensure!(
                        !row.target.starts_with("output/") && !row.target.starts_with("physical/"),
                        "snapshot output {} unavailable",
                        row.target
                    );
                    let strip = strip_of(row);
                    // Look again after the wait, as somebody may have stopped it.
                    let alone = match drv.scene_sources_together() {
                        true => None,
                        false => Some(turn.lock().await),
                    };
                    check()?;
                    let patch = if row.group.is_empty() && row.index == 0 {
                        drv.patch_target_clear(StripId(strip), &row.target).await?
                    } else {
                        drv.patch_target_set(StripId(strip), &row.target, &row.group, row.index)
                            .await?
                    };
                    drop(alone);
                    let mut told = Vec::new();
                    self.project_routing_patch(strip, writer, &patch, &mut told).await;
                    events.lock().unwrap().insert(place, told);
                    Ok(())
                }));
            }
            work.push(lane);
        }
        let set = crate::side_by_side::side_by_side(work, at_once).await;
        // The clients hear of these also when another route fails.
        out.extend(events.into_inner().unwrap().into_values().flatten());
        set?;
        let unchanged = unchanged.into_inner().unwrap();
        let live = || check().is_ok();
        futures::future::try_join_all(unchanged.iter().map(|(row, state)| {
            drv.set_output_route(&row.target, &state.source, state, &live)
        }))
        .await?;
        out.push(self.routing_message().await);
        Ok(())
    }
}

/// Bulk input-route display read, only when the catalogue has input rows.
async fn input_routes_bulk(
    drv: &dyn DynDriver,
    planes: &[crate::protocol::RoutingPlaneCaps],
) -> Option<InputBulkMap> {
    if planes
        .iter()
        .flat_map(|p| &p.destinations)
        .any(|d| !d.output)
    {
        drv.input_routes_bulk().await
    } else {
        None
    }
}

/// Labels of the input routes, read at the same time. Outputs have none here.
async fn input_route_labels(
    drv: &dyn DynDriver,
    destinations: &[crate::protocol::RoutingDestinationCaps],
    input_bulk: Option<&InputBulkMap>,
    bulk: &Option<std::collections::HashMap<u16, String>>,
) -> Vec<Option<String>> {
    let reads: Vec<_> = destinations
        .iter()
        .map(|dest| async move {
            if dest.output {
                return None;
            }
            input_route_label(drv, dest, input_bulk, bulk).await
        })
        .collect();
    futures::future::join_all(reads).await
}

/// Input route label from the bulk read, the bulk source map (default
/// target only) or a per-destination provider read.
async fn input_route_label(
    drv: &dyn DynDriver,
    dest: &crate::protocol::RoutingDestinationCaps,
    input_bulk: Option<&InputBulkMap>,
    bulk: &Option<std::collections::HashMap<u16, String>>,
) -> Option<String> {
    if let Some(input_bulk) = input_bulk {
        input_bulk
            .get(&(dest.strip, dest.target.clone()))
            .map(|(label, _)| label.clone())
    } else if let Some(map) = bulk.as_ref().filter(|_| dest.target.is_empty()) {
        map.get(&dest.strip).cloned()
    } else {
        drv.routing_source(StripId(dest.strip), &dest.target)
            .await
            .ok()
    }
}

/// Route label to `(group, index)`; `-` is the cleared route.
fn parse_route_label(label: &str) -> Option<(String, u8)> {
    if label == "-" {
        Some((String::new(), 0))
    } else {
        parse_source(label)
    }
}

/// Parse a patch label (`Lcl 01`, `Net 12`, `USB 03`) into (group, 1-based
/// index). The design's unpatched tile (` `) and anything else → `None`.
pub(super) fn parse_source(label: &str) -> Option<(String, u8)> {
    let (group, num) = label.split_once(' ')?;
    if group.is_empty() || group.len() > 64 {
        return None;
    }
    let index: u8 = num.parse().ok()?;
    (index > 0).then(|| (group.to_string(), index))
}

/// Exact provider snapshot serialized for the client roundtrip.
pub(super) fn route_guard(state: &openfader_core::routing::RouteState) -> Value {
    json!({ "source": state.source, "revision": state.revision, "generation": state.generation })
}
