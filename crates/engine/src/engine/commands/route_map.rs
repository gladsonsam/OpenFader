//! A mapping is a series of single guarded writes. A client may advance only
//! after the provider projection agrees with the last step. Already-matching
//! destinations are witnesses too, so a batch cannot silently change scope.
use super::*;
use crate::protocol::{ReviewedRoute, RouteStepCommand};

fn read_row<'a>(frame: &'a Event, row: &ReviewedRoute) -> anyhow::Result<&'a PatchEntry> {
    let Event::Routing { destinations, .. } = frame else {
        anyhow::bail!("No routing readback");
    };
    let mut matches = destinations
        .iter()
        .filter(|d| d.destination.as_deref() == Some(row.destination.as_str()));
    let entry = matches
        .next()
        .ok_or_else(|| anyhow::anyhow!("Route unavailable"))?;
    anyhow::ensure!(matches.next().is_none(), "Ambiguous route");
    Ok(entry)
}

fn unchanged(frame: &Event, row: &ReviewedRoute) -> anyhow::Result<()> {
    let current = read_row(frame, row)?;
    anyhow::ensure!(
        current.label == row.expected && current.guard == row.guard,
        "Routing changed. Review again."
    );
    Ok(())
}

impl Engine {
    /// Called under the outer routing mutation guard. Deliberately reuse
    /// the single-write driver paths and their in-lane authorization checks.
    pub(super) async fn apply_route_step(
        &self,
        request: RouteStepCommand,
        writer: &str,
        revision: u64,
        out: &mut Vec<Event>,
    ) -> Event {
        let mut started = false;
        let result: anyhow::Result<PatchEntry> = async {
            let check = || {
                anyhow::ensure!(
                    self.client_policy_revision(writer) == Some(revision)
                        && self.active_driver() == request.driver
                        && self.connection_gen.load(Ordering::Acquire) == request.epoch
                        && !self.reads_suspended.load(Ordering::Acquire),
                    "Routing session or access changed"
                );
                Ok::<(), anyhow::Error>(())
            };
            check()?;
            let driver = self.drv(&request.driver);
            let plane = driver
                .routing_planes()
                .into_iter()
                .find(|p| p.key == request.plane)
                .ok_or_else(|| anyhow::anyhow!("Unknown routing plane"))?;
            anyhow::ensure!(
                !request.request_id.is_empty()
                    && request.request_id.len() <= 128
                    && !request.rows.is_empty()
                    && request.rows.len() <= plane.destinations.len(),
                "Invalid routing review"
            );
            let active = request
                .rows
                .iter()
                .find(|r| r.destination == request.destination)
                .ok_or_else(|| anyhow::anyhow!("Missing reviewed destination"))?;
            let mut seen = HashSet::new();
            let policy = self.policy_of(writer);
            for row in &request.rows {
                let d = plane
                    .destinations
                    .iter()
                    .find(|d| d.id == row.destination)
                    .ok_or_else(|| anyhow::anyhow!("Unknown routing destination"))?;
                let source = &row.source;
                anyhow::ensure!(
                    seen.insert(&d.id)
                        && d.source_groups.iter().any(|g| g.key == source.group
                            && source.index > 0
                            && usize::from(source.index) <= g.count),
                    "Duplicate destination or unavailable source"
                );
                if row.expected != format!("{} {}", source.group, source.index) {
                    d.check_source(&source.group, source.index)?;
                }
                if d.output {
                    policy.allow_master()?;
                } else {
                    let held = self
                        .guard_routing_write(
                            d.strip,
                            &d.target,
                            Some((&source.group, source.index)),
                            writer,
                        )
                        .await?;
                    anyhow::ensure!(held == revision, "Routing access changed");
                }
            }
            let before = self.routing_message().await;
            for row in &request.rows {
                unchanged(&before, row)?;
            }
            let previous = read_row(&before, active)?;
            let source = &active.source;
            anyhow::ensure!(
                previous.group != source.group || previous.index != source.index,
                "Route already matches"
            );
            check()?;
            let position = out.len();
            let patch = Cmd::RoutePatch {
                driver: request.driver.clone(),
                epoch: request.epoch,
                destination: request.destination.clone(),
                expected: active.expected.clone(),
                guard: active.guard.clone(),
                source: Some(source.clone()),
            };
            started = true;
            if !self.apply_output_route(&patch, writer, out).await? {
                let cmd = self.routing_command(
                    &request.driver,
                    request.epoch,
                    &request.destination,
                    Some(source.clone()),
                )?;
                let context = (
                    request.driver.clone(),
                    request.epoch,
                    active.expected.clone(),
                    active.guard.clone(),
                );
                let reply = self
                    .apply_processing(cmd, writer, out, &policy, Some(context))
                    .await?;
                anyhow::ensure!(reply.is_none(), "Routing permission changed");
            }
            check()?;
            let after = out[position..]
                .last()
                .ok_or_else(|| anyhow::anyhow!("No routing readback"))?;
            let observed = read_row(after, active)?;
            anyhow::ensure!(
                observed.group == source.group
                    && observed.index == source.index
                    && observed.key == previous.key
                    && observed.strip == previous.strip
                    && observed.target == previous.target
                    && observed.authority == previous.authority,
                "Route not confirmed"
            );
            for row in &request.rows {
                if row.destination != active.destination {
                    unchanged(after, row)?;
                }
            }
            Ok(observed.clone())
        }
        .await;
        let (status, message, observed) = match result {
            Ok(observed) => ("applied", String::new(), Some(Box::new(observed))),
            Err(error) => (
                if started { "uncertain" } else { "refused" },
                error.to_string(),
                None,
            ),
        };
        Event::RouteStepResult {
            request_id: request.request_id,
            driver: request.driver,
            epoch: request.epoch,
            destination: request.destination,
            status: status.to_string(),
            message,
            observed,
        }
    }
}
