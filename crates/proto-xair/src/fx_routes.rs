//! XR18 FX-return feedback interlock. Never infer silence from a fader,
//! mute, tap, USB bank or insert bypass. The only absent edge is level(161)
//! zero with the subgroup switch off. Every proof is scoped to one write.
use super::{fx, insert, mix, return_routing::ReturnRoute, sync_decode, OscSession, XAirDriver};
use anyhow::{bail, ensure, Context, Result};
use rosc::{OscMessage, OscType};
use std::collections::HashMap;
use std::sync::{atomic::Ordering, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

mod monitor;
pub(super) use monitor::{MonitorRoute, MonitorSlot};

pub(super) const REVIEW_LIMIT: Duration = Duration::from_millis(1500);
const TIMEOUT: Duration = Duration::from_millis(350);
const COUNT: usize = mix::FX_SENDS as usize;
const INTERVALS: f32 = super::mix_copy::SEND_INTERVALS;

pub(super) struct Assignment {
    pub expected: std::collections::BTreeMap<String, i32>,
    pub writes: Vec<String>,
    pub slots: Vec<u8>,
}

fn native_level(wire: f32) -> f32 {
    (wire * INTERVALS).round() / INTERVALS
}

pub(super) enum Change<'a> {
    Cross {
        source: u8,
        destination: u8,
        expected: Option<f32>,
    },
    // A change of processor or return source can enable a dormant path.
    Slot(u8),
    ReviewedSlot {
        slot: u8,
        effect: u8,
        inserted: bool,
        owners: &'a ModeOwners,
    },
    Insert(Option<[i32; 2]>),
    Assignment(Assignment),
    Return(u8, ReturnRoute, &'a mut bool),
}

type Sample = HashMap<String, OscType>;

async fn read(session: &OscSession, address: &str) -> Result<OscType> {
    let msg = session.query_timeout(address, TIMEOUT).await?;
    let [value] = msg.args.as_slice() else {
        bail!("Invalid FX route readback at {address}");
    };
    Ok(value.clone())
}

// Bound concurrent UDP probes. Dropping the JoinSet on timeout cancels
// outstanding reads and, in particular, never schedules a delayed write.
async fn sample(session: &Arc<OscSession>, paths: &[String]) -> Result<Sample> {
    let mut pending = tokio::task::JoinSet::new();
    let mut result = Sample::new();
    let mut paths = paths.iter();
    loop {
        while pending.len() < 8 {
            let Some(path) = paths.next() else { break };
            let path = path.clone();
            let session = session.clone();
            pending.spawn(async move {
                let value = read(&session, &path).await?;
                Ok::<_, anyhow::Error>((path, value))
            });
        }
        let Some(row) = pending.join_next().await else {
            break;
        };
        let (path, value) = row??;
        result.insert(path, value);
    }
    Ok(result)
}

struct Watch(Mutex<broadcast::Receiver<(Instant, OscMessage)>>);

// A fast read can still see the pre-write value. Only the changed leaf
// may report that exact preimage, and only until the first new observation.
// The ordered receive stream includes each query reply before its caller
// resumes, so a later reversal is a conflict even if it changes back again.
struct Echo<'a> {
    path: &'a str,
    old: &'a OscType,
    confirmed: bool,
}

impl Echo<'_> {
    fn matches(
        echo: &mut Option<&mut Self>,
        path: &str,
        actual: Option<&OscType>,
        wanted: &OscType,
    ) -> bool {
        let Some(echo) = echo.as_mut().filter(|e| e.path == path) else {
            return actual == Some(wanted);
        };
        if actual == Some(wanted) {
            echo.confirmed = true;
            return true;
        }
        !echo.confirmed && actual == Some(echo.old)
    }
}

impl Watch {
    fn check(&self, sample: &Sample) -> Result<()> {
        self.drain(sample, None)
    }

    fn drain(&self, sample: &Sample, echo: Option<&mut Echo<'_>>) -> Result<()> {
        self.drain_from(sample, echo, None)
    }

    fn drain_from(
        &self,
        sample: &Sample,
        mut echo: Option<&mut Echo<'_>>,
        mut first: Option<(Instant, OscMessage)>,
    ) -> Result<()> {
        let mut rx = self.0.lock().unwrap();
        loop {
            let msg = match first.take().map_or_else(|| rx.try_recv(), Ok) {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => bail!("FX route update stream interrupted"),
            };
            if msg.addr == "/node" {
                // Display-unit updates cannot certify a normalized value.
                let [OscType::String(text)] = msg.args.as_slice() else {
                    bail!("Unrecognized FX route update");
                };
                for path in text
                    .lines()
                    .filter_map(|line| line.split_whitespace().next())
                {
                    ensure!(
                        !sample.contains_key(path)
                            && !sample.keys().any(|p| p
                                .strip_prefix(path)
                                .is_some_and(|suffix| suffix.starts_with('/'))),
                        "FX route refreshed at {path}"
                    );
                }
                continue;
            }
            if let Some(expected) = sample.get(&msg.addr) {
                let actual = match msg.args.as_slice() {
                    [v] => Some(v),
                    _ => None,
                };
                ensure!(
                    Echo::matches(&mut echo, &msg.addr, actual, expected),
                    "FX routing changed at {}",
                    msg.addr
                );
                continue;
            }
            // A peer can send a container instead of a leaf. An incomplete
            // or unknown representation cannot certify an unchanged route.
            if !msg.addr.starts_with("/rtn/")
                && !msg.addr.starts_with("/fx/")
                && !msg.addr.ends_with("/insert")
            {
                continue;
            }
            // /rtn/N/mix contains only strip controls. Send levels are
            // children of the distinct /rtn/N/mix/MM container.
            let mut children = sample
                .iter()
                .filter(|(path, _)| {
                    path.rsplit_once('/')
                        .is_some_and(|(parent, _)| parent == msg.addr)
                })
                .peekable();
            if children.peek().is_none() {
                continue;
            }
            if msg.addr.ends_with("/insert") {
                ensure!(
                    matches!(msg.args.as_slice(), [OscType::Int(_), OscType::Int(_)]),
                    "Invalid insert update at {}",
                    msg.addr
                );
            }
            let expanded = sync_decode::expand(&msg);
            for (path, expected) in children {
                let actual = if msg.addr.starts_with("/fx/") && msg.args.len() == 2 {
                    msg.args.get(usize::from(path.ends_with("/insert")))
                } else {
                    expanded
                        .iter()
                        .find(|c| c.addr == *path)
                        .and_then(|c| c.args.first())
                };
                ensure!(
                    Echo::matches(&mut echo, path, actual, expected),
                    "FX route container changed at {path}"
                );
            }
        }
    }
}

fn send(source: u8, destination: u8) -> String {
    format!("/rtn/{source}/mix/{:02}", mix::AUX_SENDS + destination)
}

fn level(value: &OscType) -> Result<f32> {
    match value {
        OscType::Float(v) if (0. ..=1.).contains(v) => Ok(*v),
        _ => bail!("Unknown FX send level"),
    }
}

fn integer(value: &OscType, max: i32) -> Result<u8> {
    match value {
        OscType::Int(v) if (0..=max).contains(v) => Ok(*v as u8),
        _ => bail!("Unknown FX routing selector"),
    }
}

// X AIR Edit 1.8 Cchinsert registers OFF,Fx1A,Fx1B,...,Fx4A,Fx4B
// for input/bus (0x1006b0490) and OFF,Fx1,...,Fx4 for LR (0x1006b04d8).
// Reserve both sides together. No assumption about stereo DSP isolation.
fn assigned(value: &OscType) -> Result<u8> {
    Ok(integer(value, insert::INSERT_SEL_MAX)?.div_ceil(2))
}

pub(super) fn insert_roots() -> impl Iterator<Item = String> {
    (1..=super::addrs::INPUT_CHANNELS)
        .map(|n| format!("/ch/{n:02}"))
        .chain((1..=mix::AUX_SENDS).map(|n| format!("/bus/{n}")))
        .chain(std::iter::once("/lr".to_owned()))
}

fn selectors() -> impl Iterator<Item = String> {
    insert_roots().map(|root| insert::insert_sel(&root))
}

fn owner_paths() -> impl Iterator<Item = String> {
    insert_roots().flat_map(|root| [insert::insert_on(&root), insert::insert_sel(&root)])
}

fn owner_slot(state: &Sample, root: &str) -> Result<u8> {
    integer(&state[&insert::insert_on(root)], 1)?;
    let selector = &state[&insert::insert_sel(root)];
    if root == "/lr" {
        integer(selector, i32::from(fx::SLOT_MAX))
    } else {
        assigned(selector)
    }
}

/// Keep watching through the final slot barrier, even after the route
/// lane has completed its independent leaf readbacks.
pub(super) struct ModeOwners {
    expected: Sample,
    watch: Watch,
}

impl ModeOwners {
    pub(super) fn new(
        session: &OscSession,
        values: &std::collections::BTreeMap<String, i32>,
    ) -> Result<Self> {
        let watch = Watch(Mutex::new(session.subscribe_received_updates()));
        let mut expected = Sample::new();
        for path in owner_paths() {
            let value = *values
                .get(&path)
                .context("Insert assignments unavailable")?;
            expected.insert(path, OscType::Int(value));
        }
        Ok(Self { expected, watch })
    }

    pub(super) fn check(&self) -> Result<()> {
        self.watch.check(&self.expected)
    }

    pub(super) fn ensure_vacant(&self, slot: u8) -> Result<()> {
        for root in insert_roots() {
            ensure!(
                owner_slot(&self.expected, &root)? != slot,
                "FX {slot} is assigned. Review its insert owners first."
            );
        }
        Ok(())
    }

    pub(super) async fn confirm_scene(&self, session: &Arc<OscSession>) -> Result<()> {
        let paths = self.expected.keys().cloned().collect::<Vec<_>>();
        ensure!(
            sample(session, &paths).await? == self.expected,
            "Insert assignments changed during recall"
        );
        self.confirm(session).await
    }

    // The desk reports a second, paired representation of each strip.
    // Require it to agree with both observed leaves on both sides of a write.
    pub(super) async fn confirm(&self, session: &OscSession) -> Result<()> {
        let roots: Vec<_> = insert_roots().collect();
        let paths: Vec<_> = roots.iter().map(|root| format!("{root}/insert")).collect();
        let replies = session.query_all(&paths, TIMEOUT).await?;
        for (root, (_, msg)) in roots.iter().zip(replies) {
            ensure!(
                matches!(msg.args.as_slice(), [on, sel]
                    if *on == self.expected[&insert::insert_on(root)]
                        && *sel == self.expected[&insert::insert_sel(root)]),
                "Insert assignments changed at {root}"
            );
        }
        self.check()
    }
}

fn matrix_paths(slot: Option<u8>) -> Vec<String> {
    let mut names = Vec::new();
    for source in fx::SLOT_MIN..=fx::SLOT_MAX {
        for dest in fx::SLOT_MIN..=fx::SLOT_MAX {
            if slot.is_some_and(|n| n != source && n != dest) {
                continue;
            }
            let root = send(source, dest);
            for leaf in ["level", "tap", "grpon"] {
                names.push(format!("{root}/{leaf}"));
            }
        }
    }
    names
}

// The desk and scene codec use different value domains. Both must prove
// the same endpoint isolation and absence of direct or transitive cycles.
#[derive(Default)]
pub(super) struct Graph {
    reserved: [bool; COUNT],
    output_insert: bool,
    reach: [u8; COUNT],
}

impl Graph {
    pub(super) fn reserve(&mut self, slot: u8) {
        self.reserved[usize::from(slot - 1)] = true;
    }

    pub(super) fn assign(&mut self, channel: bool, slot: u8) {
        if slot != 0 {
            // A return can also reach any mix bus and LR. Until the
            // processor's internal cross-feed is verified, assume any
            // selected output insert can bridge back to another send.
            if channel {
                self.reserve(slot);
            } else {
                self.output_insert = true;
            }
        }
    }

    pub(super) fn check(&self, source: u8, dest: u8) -> Result<()> {
        ensure!(
            !self.output_insert,
            "Clear bus and main inserts before linking FX returns"
        );
        ensure!(
            !self.reserved[usize::from(source - 1)] && !self.reserved[usize::from(dest - 1)],
            "Both effects must use local returns and unassigned send slots"
        );
        Ok(())
    }

    pub(super) fn connect(&mut self, source: u8, dest: u8) -> Result<()> {
        self.check(source, dest)?;
        self.reach[usize::from(source - 1)] |= 1 << (dest - 1);
        Ok(())
    }

    pub(super) fn validate(self) -> Result<()> {
        let mut reach = self.reach;
        // Transitive closure catches longer cycles as well as a reverse send.
        for k in 0..COUNT {
            let via = reach[k];
            for row in &mut reach {
                if *row & (1 << k) != 0 {
                    *row |= via;
                }
            }
        }
        ensure!(
            reach.iter().enumerate().all(|(i, row)| row & (1 << i) == 0),
            "FX return feedback loop. Lower an existing send first."
        );
        Ok(())
    }
}

fn validate_edges(state: &Sample, isolated: Option<u8>, cross: Option<(u8, u8)>) -> Result<()> {
    let mut graph = Graph::default();
    if let Some((source, dest)) = cross {
        for slot in fx::SLOT_MIN..=fx::SLOT_MAX {
            integer(&state[&fx::fx_type(slot)?], i32::from(fx::FX_TYPE_MAX))?;
            let inserted = integer(&state[&fx::fx_insert(slot)?], 1)?;
            let usb = integer(&state[&format!("/rtn/{slot}/preamp/rtnsw")], 1)?;
            if inserted != 0 || usb != 0 {
                graph.reserve(slot);
            }
        }
        for path in selectors() {
            graph.assign(path.starts_with("/ch/"), assigned(&state[&path])?);
        }
        graph.check(source, dest)?;
    }
    for src in fx::SLOT_MIN..=fx::SLOT_MAX {
        for dst in fx::SLOT_MIN..=fx::SLOT_MAX {
            if isolated.is_some_and(|n| n != src && n != dst) {
                continue;
            }
            let root = send(src, dst);
            integer(&state[&format!("{root}/tap")], mix::TAP_MAX - 1)?;
            ensure!(
                integer(&state[&format!("{root}/grpon")], 1)? == 0,
                "Unexpected FX subgroup assignment"
            );
            if level(&state[&format!("{root}/level")])? == 0. {
                continue;
            }
            ensure!(
                cross.is_some(),
                "Lower the affected FX return sends to silence first"
            );
            graph.connect(src, dst)?;
        }
    }
    graph.validate()
}

impl XAirDriver {
    /// Read-only scene review. The same interlock runs again inside each
    /// actual assignment write, after restoring the requested link settings.
    pub(super) async fn review_insert_routes(
        &self,
        expected: &std::collections::BTreeMap<String, i32>,
        proofs: &[Option<u8>],
    ) -> Result<()> {
        let _lane = self.fx_route_write.lock().await;
        let session = self.session().await?.as_ref().unwrap().clone();
        let watch = Watch(Mutex::new(session.subscribe_received_updates()));
        let mut paths: Vec<_> = expected.keys().cloned().collect();
        for &slot in proofs {
            paths.extend(matrix_paths(slot));
        }
        paths.sort_unstable();
        paths.dedup();
        let state = sample(&session, &paths).await?;
        ensure!(
            expected.iter().all(|(p, n)| state[p] == OscType::Int(*n)),
            "Insert assignments changed during scene review"
        );
        for &slot in proofs {
            validate_edges(&state, slot, None)?;
        }
        watch.check(&state)
    }

    /// Compact runs of exactly equally spaced positions, derived from the
    /// same decoder as desk readback. Each run starts at the previous end.
    pub fn send_level_detents(&self, field: &str) -> Vec<(f32, u16)> {
        if !field.starts_with("send")
            || !self.known_model()
            || !matches!(super::generic_send(field), Ok((_, "level")))
        {
            return vec![];
        }
        let mut runs: Vec<(f32, u16)> = Vec::new();
        let mut previous = mix::SEND_MIN_DB;
        let mut step = 0.0;
        for index in 1..=INTERVALS as u16 {
            let Ok(db) = mix::wire_to_send_db(f32::from(index) / INTERVALS) else {
                return vec![];
            };
            let delta = db - previous;
            if let Some((end, count)) = runs.last_mut().filter(|_| delta == step) {
                *end = db;
                *count += 1;
            } else {
                runs.push((db, 1));
                step = delta;
            }
            previous = db;
        }
        runs
    }

    /// Aux and FX sends are level(161), with nonuniform dB spacing. A continuous
    /// gesture and its exact physical detent are the same mixer setting.
    pub fn send_level_matches(&self, field: &str, read: f32, written: f32) -> Option<bool> {
        if !self.known_model() || !matches!(super::generic_send(field), Ok((_, "level"))) {
            return None;
        }
        let actual = mix::send_db_to_wire(read).ok()?;
        let desired = mix::send_db_to_wire(written).ok()?;
        Some((actual - native_level(desired)).abs() <= f32::EPSILON)
    }

    /// Common dispatch for direct, checked control, and recall paths.
    pub(super) async fn send_fx_route(
        &self,
        session: &Arc<OscSession>,
        change: Change<'_>,
        address: &str,
        mut value: OscType,
        authorize: &(dyn Fn() -> Result<()> + Send + Sync),
    ) -> Result<()> {
        let started = Instant::now();
        let fresh = || {
            // Never dispatch a queued cross send after a slow proof. Allow
            // time for the post-write readback within a live control gesture.
            ensure!(
                !matches!(change, Change::Cross { .. } | Change::ReviewedSlot { .. })
                    || started.elapsed() < REVIEW_LIMIT,
                "FX route check expired"
            );
            Ok::<_, anyhow::Error>(())
        };
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.fx_route_write.lock().await;
        let current = || {
            ensure!(
                self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "FX routing session changed"
            );
            Ok::<_, anyhow::Error>(())
        };
        let pinned = self.session().await?;
        ensure!(
            pinned.as_ref().is_some_and(|s| Arc::ptr_eq(s, session)),
            "FX routing session changed"
        );
        current()?;
        ensure!(
            !matches!(change, Change::Insert(_)) || !self.guarded_inserts(),
            "Insert changes require the current control guard."
        );
        if !self.known_model() {
            ensure!(
                !matches!(
                    change,
                    Change::Cross { .. } | Change::Assignment(_) | Change::ReviewedSlot { .. }
                ),
                "FX return sends unavailable"
            );
            return session
                .send_checked(address, vec![value], &|| {
                    current()?;
                    authorize()
                })
                .await;
        }
        drop(pinned);
        fresh()?;
        authorize()?;
        let watch = Watch(Mutex::new(session.subscribe_received_updates()));
        let before = read(session, address).await?;
        let mut paths = vec![address.to_owned()];
        let mut cross = None;
        let mut isolated = None;
        let mut matrix = true;
        match change {
            Change::Cross {
                source,
                destination,
                expected,
            } => {
                ensure!(source != destination, "An effect cannot feed itself");
                // Keep a reduction bound to its actual starting level, even
                // when a peer lowered the same path while this write queued.
                if let Some(expected) = expected {
                    let actual = match value {
                        OscType::Float(_) => mix::wire_to_send_db(level(&before)?)?,
                        _ => f32::from(integer(&before, mix::TAP_MAX - 1)?),
                    };
                    ensure!(
                        actual == expected,
                        "FX send changed. Check its current value."
                    );
                }
                if let OscType::Float(requested) = &mut value {
                    // Compare with the actual level(161) step. An existing
                    // unsafe patch must remain attenuable without proving
                    // the other paths, even if a different leaf is missing.
                    *requested = native_level(*requested);
                    matrix = *requested > level(&before)?;
                } else {
                    integer(&before, mix::TAP_MAX - 1)?;
                }
                if matrix {
                    cross = Some((source, destination));
                    for slot in fx::SLOT_MIN..=fx::SLOT_MAX {
                        paths.push(fx::fx_type(slot)?);
                        paths.push(fx::fx_insert(slot)?);
                        paths.push(format!("/rtn/{slot}/preamp/rtnsw"));
                    }
                    paths.extend(selectors());
                }
            }
            Change::Slot(slot) => {
                let maximum = if address.ends_with("/insert") {
                    if before != value {
                        paths.extend(owner_paths());
                        paths.push(fx::fx_type(slot)?);
                    }
                    1
                } else {
                    i32::from(fx::FX_TYPE_MAX)
                };
                integer(&before, maximum)?;
                isolated = Some(slot);
            }
            Change::ReviewedSlot {
                slot,
                inserted,
                owners,
                effect,
            } => {
                let expected = if address == fx::fx_insert(slot)? {
                    i32::from(inserted)
                } else {
                    ensure!(address == fx::fx_type(slot)?, "Invalid FX control");
                    i32::from(effect)
                };
                ensure!(
                    before == OscType::Int(expected) && before != value,
                    "FX slot changed"
                );
                paths.extend(owners.expected.keys().cloned());
                paths.push(fx::fx_type(slot)?);
                paths.push(fx::fx_insert(slot)?);
                isolated = Some(slot);
                for root in insert_roots().filter(|root| !root.starts_with("/ch/")) {
                    if owner_slot(&owners.expected, &root)? == slot {
                        // An output can reach any return, including another slot.
                        isolated = None;
                    }
                }
            }
            Change::Return(slot, expected, _) => {
                isolated = Some(slot);
                paths.push(format!("/rtn/{slot}/config/rtnsrc"));
                paths.push(format!("/rtn/{slot}/preamp/rtnsw"));
                matrix = address.ends_with("/rtnsw") || expected.bank != 0;
            }
            Change::Assignment(ref plan) => {
                paths.extend(plan.expected.keys().cloned());
                matrix = !plan.slots.is_empty();
                if address.starts_with("/ch/") && plan.slots.len() == 1 {
                    isolated = Some(plan.slots[0]);
                }
            }
            Change::Insert(_) => {
                let (root, leaf) = address.rsplit_once('/').context("Invalid insert path")?;
                if root == "/lr/insert" && leaf == "sel" {
                    integer(&value, i32::from(fx::SLOT_MAX))?;
                }
                paths.push(format!("{root}/on"));
                paths.push(format!("{root}/sel"));
                let selected = if leaf == "sel" || value == OscType::Int(0) {
                    value.clone()
                } else {
                    read(session, &format!("{root}/sel")).await?
                };
                let slot = assigned(&selected)?;
                matrix = slot != 0 && value != OscType::Int(0);
                if address.starts_with("/ch/") {
                    isolated = Some(slot);
                }
            }
        }
        if matrix && before != value {
            paths.extend(matrix_paths(isolated));
        }
        paths.sort_unstable();
        paths.dedup();
        let mut state = sample(session, &paths).await?;
        ensure!(state[address] == before, "FX control changed");
        match change {
            Change::Slot(slot) if address.ends_with("/insert") && before != value => {
                // Raw callers have no strip review. A bypassed owner still
                // owns the slot. A verified no-op needs no ownership change.
                for root in insert_roots() {
                    ensure!(
                        owner_slot(&state, &root)? != slot,
                        "FX {slot} is assigned. Review its insert owners first."
                    );
                }
            }
            Change::ReviewedSlot {
                slot,
                effect,
                owners,
                inserted,
            } => {
                ensure!(
                    state[&fx::fx_type(slot)?] == OscType::Int(i32::from(effect))
                        && state[&fx::fx_insert(slot)?] == OscType::Int(i32::from(inserted))
                        && owners.expected.iter().all(|(path, v)| state[path] == *v),
                    "FX type or insert assignments changed"
                );
                owners.confirm(session).await?;
            }
            Change::Assignment(ref plan) => {
                ensure!(
                    plan.expected
                        .iter()
                        .all(|(path, value)| state[path] == OscType::Int(*value)),
                    "Insert or link changed. Reopen the control."
                );
            }
            Change::Return(slot, expected, _) => ensure!(
                state[&format!("/rtn/{slot}/config/rtnsrc")]
                    == OscType::Int(expected.usb_pair.into())
                    && state[&format!("/rtn/{slot}/preamp/rtnsw")]
                        == OscType::Int(expected.bank.into()),
                "FX return source changed"
            ),
            Change::Insert(Some([on, sel])) => {
                let (root, _) = address.rsplit_once('/').context("Invalid insert path")?;
                ensure!(
                    state[&format!("{root}/on")] == OscType::Int(on)
                        && state[&format!("{root}/sel")] == OscType::Int(sel),
                    "Insert changed"
                );
            }
            _ => {}
        }
        watch.check(&state)?;
        ensure!(sample(session, &paths).await? == state, "FX routes changed");
        watch.check(&state)?;
        if before == value {
            current()?;
            authorize()?;
            return Ok(());
        }
        if matrix {
            state.insert(address.to_owned(), value.clone());
            validate_edges(&state, isolated, cross)?;
            state.insert(address.to_owned(), before.clone());
        }
        let pinned = self.session().await?;
        ensure!(
            pinned.as_ref().is_some_and(|s| Arc::ptr_eq(s, session)),
            "FX routing session changed"
        );
        let raw_mode = match change {
            Change::Slot(slot) if address.ends_with("/insert") => {
                let effect = integer(&state[&fx::fx_type(slot)?], i32::from(fx::FX_TYPE_MAX))?;
                let mode = integer(&value, 1)? != 0;
                // A standalone OSC session has no ordered control cache.
                // Both kinds of session still require the full wire proof.
                if self.guarded_inserts() {
                    Some((
                        self.pending_raw_mode(slot, generation)?,
                        Instant::now(),
                        mode,
                        effect,
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        session
            .send_checked(address, vec![value.clone()], &|| {
                current()?;
                fresh()?;
                authorize()?;
                watch.check(&state)
            })
            .await?;
        drop(pinned);
        if let Change::Return(_, _, sent) = change {
            // The return guard must also cover cancellation during FX readback.
            *sent = true;
        } else if let Change::Assignment(plan) = change {
            for path in plan.writes {
                state.insert(path, value.clone());
            }
        }
        state.insert(address.to_owned(), value);
        // Do not retry or compensate across a peer edit. The first packet
        // may have reached the mixer even if verification fails.
        async {
            let mut echo = Echo {
                path: address,
                old: &before,
                confirmed: false,
            };
            let mut matches = 0;
            paths.retain(|p| p != address);
            for attempt in 0..4 {
                current()?;
                let reply = read(session, address).await?;
                watch.drain(&state, Some(&mut echo))?;
                if reply == before {
                    // Leave room for two independent matching inquiries.
                    // The watch rejects a preimage after any confirmation.
                    if attempt >= 2 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(4)).await;
                    continue;
                }
                ensure!(
                    reply == state[address] && echo.confirmed,
                    "FX routing did not match at {address}"
                );
                matches += 1;
                if matches < 2 {
                    continue;
                }
                for (path, value) in sample(session, &paths).await? {
                    ensure!(value == state[&path], "FX routing changed at {path}");
                }
                watch.drain(&state, Some(&mut echo))?;
                if let Some((pending, after, mode, effect)) = raw_mode {
                    pending.finish_raw(after, mode, effect).await?;
                }
                return current();
            }
            bail!("FX routing did not settle at {address}")
        }
        .await
        .map_err(|error| anyhow::anyhow!("FX routing result uncertain. {error}"))
    }
}
