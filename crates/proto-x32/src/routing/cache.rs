//! Routes and output settings that were read from the mixer, per connection.
use super::{
    all_route_ids, is_single_leaf_id, route_addr, route_ids_for_addr, RouteAddr, RouteRefresh,
};
use crate::{
    addrs,
    mapping::{Mapping, WireKind},
    models::ModelFacts,
    observed::Observed,
};
use openfader_core::routing::RouteState;

fn revision_of(src: i32, tap: i32, invert: i32) -> u64 {
    // Content signature only. Public revisions are monotonic counters below.
    let mut hash = 0xcbf29ce484222325u64;
    for word in [src as u64, tap as u64, invert as u64] {
        for byte in word.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

/// A route that was read, by connection and destination. The shell looks at
/// every destination on each tick and cannot wait for the network, so it reads
/// from here. Only a reading of the mixer gets in, never our own write, and it
/// counts for a few seconds. The numbers of the mixer stay beside the labels,
/// because a write compares numbers.
pub(super) struct CachedRoute {
    pub(super) state: RouteState,
    pub(super) signature: u64,
    pub(super) src: i32,
    pub(super) tap: i32,
    pub(super) invert: i32,
    pub(super) seen: Observed,
}

pub(super) static ROUTE_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(u64, String), CachedRoute>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

type RouteSessions =
    std::collections::HashMap<u64, std::sync::Weak<openfader_transport::OscSession>>;
static ROUTE_SESSIONS: std::sync::LazyLock<std::sync::Mutex<RouteSessions>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(RouteSessions::new()));
static NEXT_ROUTE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static NEXT_ROUTE_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

// Independent reads started before a console-wide write may not repopulate
// routing or solo caches after those proofs were retired. The lock is never
// held across an await: only the final cache insertion is protected.
static PROOF_EPOCH: std::sync::RwLock<u64> = std::sync::RwLock::new(1);

pub(crate) fn proof_stamp() -> anyhow::Result<u64> {
    PROOF_EPOCH
        .read()
        .map(|v| *v)
        .map_err(|_| anyhow::anyhow!("x32: proof epoch unavailable"))
}

pub(crate) fn with_proof<T>(
    stamp: u64,
    f: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let guard = PROOF_EPOCH
        .read()
        .map_err(|_| anyhow::anyhow!("x32: proof epoch unavailable"))?;
    anyhow::ensure!(*guard == stamp, "x32: observation retired during refresh");
    f()
}

pub(crate) fn retire_console_proof(generation: u64) -> anyhow::Result<()> {
    let mut guard = PROOF_EPOCH
        .write()
        .map_err(|_| anyhow::anyhow!("x32: proof epoch unavailable"))?;
    *guard = guard
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("x32: proof epoch exhausted"))?;
    invalidate_all_routes(generation);
    crate::solo::invalidate_all_solos(generation);
    Ok(())
}

/// Invert or delay of an output that was read, under the same rules as a route.
/// Each setting counts its own changes, so moving a delay does not void a change
/// of the source, nor the other way round.
pub(super) struct CachedOutputControl {
    pub(super) value: f32,
    pub(super) revision: u64,
    pub(super) generation: u64,
    pub(super) seen: Observed,
}

/// Cache key for one extra-control observation.
type OutputCtlKey = (u64, String, String);

pub(super) static OUTPUT_CTL_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<OutputCtlKey, CachedOutputControl>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Keep what was read of one output. All of it appears at once, because a change
/// is checked against every row of the output. What was read before `begun` may be
/// older than what is kept meanwhile, so that stays.
pub(super) fn remember_output_controls(
    id: &str,
    generation: u64,
    begun: std::time::Instant,
    values: &[(&str, f32)],
) -> anyhow::Result<()> {
    let mut cache = OUTPUT_CTL_CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("x32: output control cache unavailable"))?;
    if cache.len() > 512 {
        cache.retain(|_, entry| entry.seen.shown(ROUTE_CACHE_TTL));
    }
    for (control, value) in values {
        let key = (generation, id.to_string(), control.to_string());
        let revision = match cache.get(&key) {
            Some(previous) if previous.seen.newer_than(begun) => continue,
            // Float-bit equality: delay readback agrees within a step, but the
            // cached descriptor value is the exact observed float, so only a
            // bitwise-identical observation keeps the revision.
            Some(previous)
                if previous.value.to_bits() == value.to_bits()
                    && previous.generation == generation =>
            {
                previous.revision
            }
            _ => next_counter(&NEXT_ROUTE_REVISION)?,
        };
        cache.insert(
            key,
            CachedOutputControl {
                value: *value,
                revision,
                generation,
                seen: Observed::now(),
            },
        );
    }
    Ok(())
}

pub(super) fn cached_output_control_value(generation: u64, id: &str, control: &str) -> Option<(f32, u64)> {
    OUTPUT_CTL_CACHE.lock().ok().and_then(|cache| {
        cache
            .get(&(generation, id.to_string(), control.to_string()))
            .filter(|hit| hit.generation == generation && hit.seen.proven(ROUTE_CACHE_TTL))
            .map(|hit| (hit.value, hit.revision))
    })
}

/// Doubt every extra-control row for one destination (route pushes,
/// delay pushes and guarded writes all converge here so no stale
/// value authorizes a write after its leaf moved).
pub(crate) fn invalidate_output_controls(generation: u64, id: &str) {
    if let Ok(mut cache) = OUTPUT_CTL_CACHE.lock() {
        cache.retain(|(gen, cached_id, _), entry| {
            *gen != generation || cached_id != id || entry.seen.doubt(ROUTE_CACHE_TTL)
        });
    }
}

fn next_counter(counter: &std::sync::atomic::AtomicU64) -> anyhow::Result<u64> {
    let mut current = counter.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let next = current
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("x32: route identity counter exhausted"))?;
        match counter.compare_exchange_weak(
            current,
            next,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => return Ok(next),
            Err(actual) => current = actual,
        }
    }
}

/// How long a verified route state stays servable to sync readers.
pub const ROUTE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// Keep a route that was read in the background since `begun`. A write or a report
/// of the mixer meanwhile is newer than that reading and stays.
pub(super) fn renew_route(
    id: &str,
    generation: u64,
    begun: std::time::Instant,
    (src, tap, invert): (i32, i32, i32),
    source: &str,
) -> anyhow::Result<RouteState> {
    let newer = ROUTE_CACHE.lock().ok().and_then(|cache| {
        cache
            .get(&(generation, id.to_string()))
            .filter(|entry| entry.seen.newer_than(begun))
            .map(|entry| entry.state.clone())
    });
    match newer {
        Some(state) => Ok(state),
        None => remember_route(id, generation, src, tap, invert, source),
    }
}

pub(super) fn remember_route(
    id: &str,
    generation: u64,
    src: i32,
    tap: i32,
    invert: i32,
    source: &str,
) -> anyhow::Result<RouteState> {
    let mut cache = ROUTE_CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("x32: route cache unavailable"))?;
    if cache.len() > 512 {
        cache.retain(|_, entry| entry.seen.shown(ROUTE_CACHE_TTL));
    }
    let key = (generation, id.to_string());
    let signature = revision_of(src, tap, invert);
    let revision = match cache.get(&key) {
        // The same route read again leaves the revision, even if the mixer had
        // reported something in between. A write reads the mixer anyway.
        Some(previous) if previous.signature == signature => previous.state.revision,
        _ => next_counter(&NEXT_ROUTE_REVISION)?,
    };
    let state = RouteState {
        source: source.to_string(),
        revision,
        generation,
    };
    cache.insert(
        key,
        CachedRoute {
            state: state.clone(),
            signature,
            src,
            tap,
            invert,
            seen: Observed::now(),
        },
    );
    Ok(state)
}

/// Sync cache read for the engine `output_route` contract. A state that is
/// being read again still counts, because a write checks it on the mixer.
pub(super) fn shown_route_state(session_ptr: Option<u64>, id: &str) -> anyhow::Result<RouteState> {
    route_hit(session_ptr, id, Observed::shown, |hit| hit.state.clone())
}

/// The numbers behind `shown_route_state`. A write compares them with the mixer.
pub(super) fn shown_route_raws(session_ptr: Option<u64>, id: &str) -> anyhow::Result<(i32, i32, i32)> {
    route_hit(session_ptr, id, Observed::shown, |hit| (hit.src, hit.tap, hit.invert))
}

fn route_hit<T>(
    session_ptr: Option<u64>,
    id: &str,
    counts: fn(&Observed, std::time::Duration) -> bool,
    read: impl FnOnce(&CachedRoute) -> T,
) -> anyhow::Result<T> {
    let generation = session_ptr.ok_or_else(|| anyhow::anyhow!("x32: not connected"))?;
    let cache = ROUTE_CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("x32: route cache unavailable"))?;
    let hit = cache
        .get(&(generation, id.to_string()))
        .ok_or_else(|| anyhow::anyhow!("x32: waiting for independent route readback at {id}"))?;
    anyhow::ensure!(
        hit.state.generation == generation && counts(&hit.seen, ROUTE_CACHE_TTL),
        "x32: waiting for independent route readback at {id}"
    );
    Ok(read(hit))
}

/// Raw triple behind a fresh cached route state, for exact integer guard
/// comparison (labels alone cannot distinguish wire values).
pub(crate) fn cached_route_raws(
    session_ptr: Option<u64>,
    id: &str,
) -> anyhow::Result<(i32, i32, i32)> {
    route_hit(session_ptr, id, Observed::proven, |hit| (hit.src, hit.tap, hit.invert))
}

/// The console changed a route. It is read again rather than taken from the
/// message, which may be older than our latest write. An output keeps its route
/// if the message says nothing new, and a delay casts doubt on the delay alone.
pub(crate) fn note_route_push(
    msg: &rosc::OscMessage,
    generation: u64,
    dirty: &tokio::sync::mpsc::UnboundedSender<RouteRefresh>,
) {
    let live = ROUTE_SESSIONS
        .lock()
        .map(|sessions| sessions.contains_key(&generation))
        .unwrap_or(false);
    if !live {
        return;
    }
    for id in route_ids_for_addr(&msg.addr) {
        if is_single_leaf_id(&id) {
            // The mixer repeats what was read back already, as it does after our
            // own write. That is no change.
            if let (Ok((src, _, _)), Ok(value)) = (
                cached_route_raws(Some(generation), &id),
                crate::mapping::strict_int(msg),
            ) {
                if value == src {
                    continue;
                }
            }
            // A queued push may predate a console-wide write. Retire the row
            // and perform a correlated read instead of promoting the push to
            // fresh proof on receipt.
            invalidate_route(generation, &id);
            let _ = dirty.send(RouteRefresh::One(id));
            continue;
        }
        if let Ok(RouteAddr::OutputPatch { .. }) = route_addr(&id) {
            // The mixer repeats what was read back already. That is no change.
            if let (Ok((src, tap, invert)), Ok(value)) = (
                cached_route_raws(Some(generation), &id),
                crate::mapping::strict_int(msg),
            ) {
                let unchanged = if msg.addr.ends_with("/src") {
                    value == src
                } else if msg.addr.ends_with("/pos") {
                    value == tap
                } else if msg.addr.ends_with("/invert") {
                    value == invert
                } else {
                    false
                };
                if unchanged {
                    continue;
                }
            }
            let delay_control = if msg.addr.ends_with("/delay/on") {
                Some(("delay_on", WireKind::Bool))
            } else if msg.addr.ends_with("/delay/time") {
                Some((
                    "delay_time",
                    WireKind::Linf(addrs::OUTPUT_DELAY_MIN_MS, addrs::OUTPUT_DELAY_MAX_MS),
                ))
            } else {
                None
            };
            if let Some((control, kind)) = delay_control {
                let mapping = Mapping {
                    path: msg.addr.clone(),
                    kind,
                };
                let value = match mapping.decode(msg) {
                    Ok(openfader_core::ParamValue::Bool(value)) => Some(f32::from(value)),
                    Ok(openfader_core::ParamValue::Float(value)) => Some(value),
                    _ => None,
                };
                if let Some(value) = value {
                    if cached_output_control_value(generation, &id, control)
                        .is_some_and(|(before, _)| before.to_bits() == value.to_bits())
                    {
                        continue;
                    }
                    // Delay invalidates only its own descriptor until refresh.
                    if let Ok(mut cache) = OUTPUT_CTL_CACHE.lock() {
                        let key = (generation, id.clone(), control.to_string());
                        if cache
                            .get_mut(&key)
                            .is_some_and(|entry| !entry.seen.doubt(ROUTE_CACHE_TTL))
                        {
                            cache.remove(&key);
                        }
                    }
                    let _ = dirty.send(RouteRefresh::One(id));
                    continue;
                }
            }
        }
        // Unknown or malformed values remain fail-closed. A real source,
        // tap or invert move invalidates the entire source-bound block.
        invalidate_route(generation, &id);
        let _ = dirty.send(RouteRefresh::One(id));
    }
}

/// Doubt one cached route state (single-leaf desk change invalidates the
/// whole triple; the refresh re-reads it independently). It no longer
/// authorizes a write, and readers show it until the new one is there.
/// Extra-control rows for the same destination go alongside.
pub(crate) fn invalidate_route(generation: u64, id: &str) {
    if let Ok(mut cache) = ROUTE_CACHE.lock() {
        let key = (generation, id.to_string());
        if cache
            .get_mut(&key)
            .is_some_and(|entry| !entry.seen.doubt(ROUTE_CACHE_TTL))
        {
            cache.remove(&key);
        }
    }
    invalidate_output_controls(generation, id);
}

/// Doubt every cached route state for a session (missed/lagged pushes make
/// the whole view suspect; the maintenance task re-reads all of it).
/// Extra-control rows go with the route rows: a lagged push makes both
/// suspect, never half-fresh.
pub(crate) fn invalidate_all_routes(generation: u64) {
    if let Ok(mut cache) = ROUTE_CACHE.lock() {
        cache.retain(|(gen, _), entry| *gen != generation || entry.seen.doubt(ROUTE_CACHE_TTL));
    }
    if let Ok(mut cache) = OUTPUT_CTL_CACHE.lock() {
        cache.retain(|(gen, _, _), entry| *gen != generation || entry.seen.doubt(ROUTE_CACHE_TTL));
    }
}

/// Cached ids older than `older_than` on one session (TTL renewal set). A write
/// may have read the route again but not the other settings of the output, so
/// those count by themselves.
pub(crate) fn stale_route_ids(generation: u64, older_than: std::time::Duration) -> Vec<String> {
    let old = |gen: &u64, seen: &Observed| *gen == generation && seen.age() > older_than;
    let mut ids = std::collections::BTreeSet::new();
    if let Ok(cache) = ROUTE_CACHE.lock() {
        let stale = cache.iter().filter(|((gen, _), entry)| old(gen, &entry.seen));
        ids.extend(stale.map(|((_, id), _)| id.clone()));
    }
    if let Ok(cache) = OUTPUT_CTL_CACHE.lock() {
        let stale = cache.iter().filter(|((gen, _, _), entry)| old(gen, &entry.seen));
        ids.extend(stale.map(|((_, id, _), _)| id.clone()));
    }
    ids.into_iter().collect()
}

/// Nobody looks at the values of this session now, or somebody does again.
pub(super) fn rest_routes(generation: u64, resting: bool) {
    if let Ok(mut cache) = ROUTE_CACHE.lock() {
        for ((gen, _), entry) in cache.iter_mut() {
            if *gen == generation {
                entry.seen.rest(resting);
            }
        }
    }
    if let Ok(mut cache) = OUTPUT_CTL_CACHE.lock() {
        for ((gen, _, _), entry) in cache.iter_mut() {
            if *gen == generation {
                entry.seen.rest(resting);
            }
        }
    }
}

/// Generation bound to one exact session [`Arc`], without borrowing the
/// driver: session-owned worker tasks pin this identity across every read
/// so a reconnect can never mix generations or sessions inside one pass.
/// Lock order is always sessions-then-cache; nothing takes them reversed.
pub(crate) fn generation_for_session(
    session: &std::sync::Arc<openfader_transport::OscSession>,
) -> anyhow::Result<u64> {
    let mut sessions = ROUTE_SESSIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("x32: route session registry unavailable"))?;
    sessions.retain(|_, value| value.strong_count() != 0);
    for (generation, weak) in sessions.iter() {
        if weak
            .upgrade()
            .is_some_and(|live| std::sync::Arc::ptr_eq(&live, session))
        {
            return Ok(*generation);
        }
    }
    let generation = next_counter(&NEXT_ROUTE_GENERATION)?;
    sessions.insert(generation, std::sync::Arc::downgrade(session));
    // Drop cache rows no live session can serve anymore (lock order is
    // always sessions-then-cache; nothing takes them reversed).
    if let Ok(mut cache) = ROUTE_CACHE.lock() {
        cache.retain(|(gen, _), entry| {
            sessions.contains_key(gen) || entry.seen.shown(ROUTE_CACHE_TTL)
        });
    }
    Ok(generation)
}

/// Whether the session with this generation still exists.
pub(crate) fn is_live(generation: u64) -> bool {
    ROUTE_SESSIONS.lock().is_ok_and(|sessions| {
        let session = sessions.get(&generation);
        session.is_some_and(|session| session.strong_count() != 0)
    })
}

/// Advertised destinations without a fresh observation on this session.
pub(super) fn unread_route_ids(model: &ModelFacts, generation: u64) -> Vec<String> {
    let cache = ROUTE_CACHE.lock();
    all_route_ids(model)
        .into_iter()
        .filter(|id| {
            !cache.as_ref().is_ok_and(|cache| {
                cache
                    .get(&(generation, id.clone()))
                    .is_some_and(|hit| !hit.seen.is_doubted() && hit.seen.shown(ROUTE_CACHE_TTL))
            })
        })
        .collect()
}
