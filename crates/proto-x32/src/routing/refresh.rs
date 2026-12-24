//! Reads routes after connecting, after a change on the mixer, and again
//! before they get old.
use super::{
    all_route_ids,
    cache::{
        generation_for_session, invalidate_all_routes, proof_stamp, remember_output_controls,
        renew_route, rest_routes, stale_route_ids, unread_route_ids, with_proof,
    },
    destination_fits, route_addr, route_source_label, route_src_addr, RouteAddr,
};
use crate::{
    addrs,
    mapping::{Mapping, WireKind},
    models::ModelFacts,
    observed::REST_RENEW_AFTER,
};
use openfader_core::routing::RouteState;

/// Renewal cadence for the session-owned maintenance task: entries older
/// than [`ROUTE_RENEW_AFTER`] are re-read every [`ROUTE_RENEW_EVERY`], so
/// the oldest servable entry stays at most both periods plus one bounded
/// pass duration old — always under [`ROUTE_CACHE_TTL`] while connected.
/// No page timers: the shell's 80 ms poll stays the only meter clock.
const ROUTE_RENEW_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
const ROUTE_RENEW_AFTER: std::time::Duration = std::time::Duration::from_millis(2500);

/// Bounded fanout for route hydration/renewal queries.
const ROUTE_FANOUT: usize = 16;

/// Demand signal from the push plane to the session-owned maintenance
/// task (see [`route_maintenance_task`]).
#[derive(Debug)]
pub(crate) enum RouteRefresh {
    /// One desk leaf moved: re-read its full triple independently.
    One(String),
    /// Pushes were missed/lagged: drop the session view, re-read all.
    All,
}

/// Full triple read on a pinned session (no driver borrow, so worker
/// tasks need no `&self`). One [`Arc`] serves every leaf, so no reconnect
/// can mix sessions inside one triple. Fresh readback only; failures are
/// per-destination errors, never cached.
pub(crate) async fn refresh_route_on(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    generation: u64,
    id: &str,
) -> anyhow::Result<RouteState> {
    let begun = std::time::Instant::now();
    let proof = proof_stamp()?;
    let addr = route_addr(id)?;
    anyhow::ensure!(
        generation_for_session(session)? == generation,
        "x32: output session changed during route refresh"
    );
    let (src, tap, invert) = read_route_values(session, &addr).await?;
    anyhow::ensure!(
        generation_for_session(session)? == generation,
        "x32: output session changed during route refresh"
    );
    let source = route_source_label(&addr, src)?;
    with_proof(proof, || {
        renew_route(id, generation, begun, (src, tap, invert), &source)
    })
}

/// Re-read an id set on the pinned session with bounded fanout. A failed
/// destination stays unavailable and never fails the pass; one summary line
/// covers all failures. Output destinations refresh both the route triple and
/// the extra-control leaves (`invert`, `delay/on|time` on `main`); a failed
/// extra leaf only drops its own control row, never the route.
async fn refresh_ids(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    generation: u64,
    ids: &[String],
) {
    let lanes = std::sync::Arc::new(tokio::sync::Semaphore::new(ROUTE_FANOUT));
    let mut set = tokio::task::JoinSet::new();
    for id in ids {
        let session = std::sync::Arc::clone(session);
        let lanes = std::sync::Arc::clone(&lanes);
        let id = id.clone();
        set.spawn(async move {
            let _lane = lanes.acquire().await;
            let result = match refresh_route_on(&session, generation, &id).await {
                Ok(_) => refresh_output_controls_on(&session, generation, &id).await,
                Err(error) => Err(error),
            };
            result.err().map(|error| format!("{id}: {error:#}"))
        });
    }
    let mut failures = Vec::new();
    while let Some(result) = set.join_next().await {
        failures.extend(result.ok().flatten());
    }
    if let Some(first) = failures.first() {
        openfader_core::diagnostic!(
            "x32: {} of {} route reads unavailable, first {first}",
            failures.len(),
            ids.len()
        );
    }
}

/// User routing arrived with later firmware. A desk without it never answers
/// these reads, so they must not hold up the routes every desk has.
fn is_optional_route(id: &str) -> bool {
    id.starts_with("userrout/")
}

/// Reads of destinations the desk has not answered. They run beside the main
/// loop, one pass at a time, and wait longer after every pass that leaves some
/// unanswered. A missing reply stays unavailable.
struct UnansweredRoutes {
    pass: tokio::task::JoinSet<()>,
    wait: std::time::Duration,
    due: tokio::time::Instant,
}

impl UnansweredRoutes {
    const FIRST_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const LAST_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

    fn new() -> Self {
        Self {
            pass: tokio::task::JoinSet::new(),
            wait: Self::FIRST_WAIT,
            due: tokio::time::Instant::now(),
        }
    }

    /// Read again now, for example after a desk change.
    fn restart(&mut self) {
        self.wait = Self::FIRST_WAIT;
        self.due = tokio::time::Instant::now();
    }

    fn poll(
        &mut self,
        session: &std::sync::Arc<openfader_transport::OscSession>,
        model: &ModelFacts,
        generation: u64,
    ) {
        while self.pass.try_join_next().is_some() {}
        if !self.pass.is_empty() || tokio::time::Instant::now() < self.due {
            return;
        }
        let ids = unread_route_ids(model, generation);
        if ids.is_empty() {
            self.wait = Self::FIRST_WAIT;
            return;
        }
        self.due = tokio::time::Instant::now() + self.wait;
        self.wait = (self.wait * 2).min(Self::LAST_WAIT);
        let session = std::sync::Arc::clone(session);
        self.pass
            .spawn(async move { refresh_ids(&session, generation, &ids).await });
    }
}

/// Read invert and delay of an output. A setting that does not answer loses only
/// its own row. Recorder outputs have neither, so they are not asked.
pub(crate) async fn refresh_output_controls_on(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    generation: u64,
    id: &str,
) -> anyhow::Result<()> {
    let begun = std::time::Instant::now();
    let proof = proof_stamp()?;
    let addr = route_addr(id)?;
    let RouteAddr::OutputPatch { plane, slot } = &addr else {
        return Ok(());
    };
    anyhow::ensure!(
        generation_for_session(session)? == generation,
        "x32: output session changed during control refresh"
    );
    // Recorder outputs have neither invert nor delay.
    if *plane == "rec" {
        return Ok(());
    }
    let invert = async {
        let invert = read_output_invert(session, plane, *slot).await?;
        anyhow::ensure!((0..=1).contains(&invert), "x32: output invert invalid");
        anyhow::Ok(invert as f32)
    };
    let mut read = vec![("invert", invert.await)];
    if *plane == "main" {
        read.push(("delay_on", read_delay_switch(session, *slot).await));
        read.push(("delay_time", read_delay_time(session, *slot).await));
    }
    anyhow::ensure!(
        generation_for_session(session)? == generation,
        "x32: output session changed during control refresh"
    );
    let mut failed = None;
    let mut values = Vec::with_capacity(read.len());
    for (control, value) in read {
        match value {
            Ok(value) => values.push((control, value)),
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    with_proof(proof, || {
        remember_output_controls(id, generation, begun, &values)
    })?;
    failed.map_or(Ok(()), Err)
}

async fn read_delay_switch(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    slot: u16,
) -> anyhow::Result<f32> {
    let on = read_route_int(session, &addrs::output_addr("main", slot, "delay/on")?).await?;
    anyhow::ensure!((0..=1).contains(&on), "x32: output delay switch invalid");
    Ok(on as f32)
}

async fn read_delay_time(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    slot: u16,
) -> anyhow::Result<f32> {
    let mapping = Mapping {
        path: addrs::output_addr("main", slot, "delay/time")?,
        kind: WireKind::Linf(addrs::OUTPUT_DELAY_MIN_MS, addrs::OUTPUT_DELAY_MAX_MS),
    };
    let reply = session
        .query_timeout(&mapping.path, crate::QUERY_TIMEOUT)
        .await?;
    match mapping.decode(&reply)? {
        openfader_core::ParamValue::Float(ms) => Ok(ms),
        _ => anyhow::bail!("x32: invalid delay readback"),
    }
}

/// Re-read every route that all firmware has. [`UnansweredRoutes`] reads the
/// rest without delaying these.
async fn hydrate_core_routes(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    model: &ModelFacts,
    generation: u64,
) {
    let mut ids = all_route_ids(model);
    ids.retain(|id| !is_optional_route(id));
    refresh_ids(session, generation, &ids).await;
}

/// Session-owned route maintenance: initial hydration, then desk-push refresh
/// plus TTL renewal. Aborted with the link (see `Link::Drop`); every
/// [`tokio::task::JoinSet`] drops its query children with the task, so no query
/// task outlives the connection.
pub(crate) async fn route_maintenance_task(
    session: std::sync::Arc<openfader_transport::OscSession>,
    generation: u64,
    model: &'static ModelFacts,
    mut dirty: tokio::sync::mpsc::UnboundedReceiver<RouteRefresh>,
    mut resting: tokio::sync::watch::Receiver<bool>,
) {
    let mut rested = false;
    let mut unanswered = UnansweredRoutes::new();
    hydrate_core_routes(&session, model, generation).await;
    unanswered.poll(&session, model, generation);
    let mut ticker = tokio::time::interval(ROUTE_RENEW_EVERY);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Skip the immediate tick: hydration just stamped every row.
    ticker.tick().await;
    loop {
        tokio::select! {
            // Somebody looks again, and old values are read at once.
            Ok(()) = resting.changed() => ticker.reset_immediately(),
            msg = dirty.recv() => {
                let Some(first) = msg else { break };
                // Coalesce bursts: drain what's already queued.
                let mut ids = Vec::new();
                let mut full = matches!(first, RouteRefresh::All);
                if let RouteRefresh::One(id) = first {
                    ids.push(id);
                }
                while let Ok(msg) = dirty.try_recv() {
                    match msg {
                        RouteRefresh::All => {
                            full = true;
                            break;
                        }
                        RouteRefresh::One(id) => ids.push(id),
                    }
                }
                if full {
                    invalidate_all_routes(generation);
                    hydrate_core_routes(&session, model, generation).await;
                    unanswered.restart();
                    unanswered.poll(&session, model, generation);
                } else {
                    ids.sort();
                    ids.dedup();
                    ids.retain(|id| destination_fits(model, id));
                    refresh_ids(&session, generation, &ids).await;
                }
            }
            _ = ticker.tick() => {
                let rest = *resting.borrow();
                let mut after = ROUTE_RENEW_AFTER;
                if rest {
                    rest_routes(generation, true);
                    after = REST_RENEW_AFTER;
                }
                let stale = stale_route_ids(generation, after);
                if !stale.is_empty() {
                    refresh_ids(&session, generation, &stale).await;
                }
                if std::mem::replace(&mut rested, rest) && !rest {
                    rest_routes(generation, false);
                }
                unanswered.poll(&session, model, generation);
            }
        }
    }
}

/// Source, tap and invert of a route, asked for at the same time. Only outputs
/// have the last two.
pub(super) async fn read_route_values(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    addr: &RouteAddr,
) -> anyhow::Result<(i32, i32, i32)> {
    let src_path = route_src_addr(addr);
    if let RouteAddr::OutputPatch { plane, slot } = addr {
        let tap_path = format!("/outputs/{plane}/{slot:02}/pos");
        let (src, tap, invert) = futures::try_join!(
            read_route_int(session, &src_path),
            read_route_int(session, &tap_path),
            read_output_invert(session, plane, *slot)
        )?;
        anyhow::ensure!((0..=8).contains(&tap), "x32: output tap not advertised");
        anyhow::ensure!((0..=1).contains(&invert), "x32: output invert invalid");
        return Ok((src, tap, invert));
    }
    let src = read_route_int(session, &src_path).await?;
    anyhow::ensure!(
        !matches!(addr, RouteAddr::FxSource { .. }) || (0..addrs::FX_SOURCE_COUNT).contains(&src),
        "x32: FX source out of range"
    );
    Ok((src, 0, 0))
}

/// Independent int read against an explicit session (routing/patch plane).
/// Fresh readback, never a cache: a successful write is not confirmation.
pub(crate) async fn read_route_int(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    path: &str,
) -> anyhow::Result<i32> {
    // Old firmware may never answer these.
    let optional = path.starts_with("/config/userrout/") || path.starts_with("/outputs/aes/");
    let reply = if optional {
        session.query_optional_timeout(path, crate::QUERY_TIMEOUT).await?
    } else {
        session.query_timeout(path, crate::QUERY_TIMEOUT).await?
    };
    crate::mapping::strict_int(&reply).map_err(|e| anyhow::anyhow!("x32: {e}"))
}

// An absent recorder invert leaf contributes a fixed sentinel to the
// internal route signature. It is never returned as an observed control.
async fn read_output_invert(
    session: &std::sync::Arc<openfader_transport::OscSession>,
    plane: &str,
    slot: u16,
) -> anyhow::Result<i32> {
    if plane == "rec" {
        return Ok(0);
    }
    read_route_int(session, &addrs::output_addr(plane, slot, "invert")?).await
}
