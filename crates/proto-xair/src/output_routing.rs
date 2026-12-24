//! Physical output source and tap controls. OSC has no atomic compare-and-swap.
//! Every model answers the whole output tree, so the model table decides which
//! outputs and sources are offered.
use super::*;
use crate::models::ModelFacts;
mod write;
use openfader_core::destinations::{DestinationChoice, DestinationControl, DestinationValue};
use openfader_core::routing::{OutputPlane, RouteState};
use std::sync::atomic::Ordering;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

pub(super) const TAP_LABELS: [&str; 11] = [
    "Analog input",
    "Analog input + mute",
    "Input",
    "Input + mute",
    "Pre EQ",
    "Pre EQ + mute",
    "Post EQ",
    "Post EQ + mute",
    "Pre fader",
    "Pre fader + mute",
    "Post fader",
];
/// Pause between two outputs that are read again.
const REREAD: Duration = Duration::from_millis(250);
type SourceGroups = &'static [(&'static str, &'static str, usize)];
const SHARED: SourceGroups = &[
    ("Ch", "Ch", 16),
    ("Aux", "Aux", 2),
    ("FxReturn", "FX returns", 8),
    ("Bus", "Bus", 6),
    ("FxSend", "FX send", 4),
    ("Main", "Main L/R", 2),
    ("USB", "USB", 18),
];
const STEREO: SourceGroups = &[
    ("Main", "Main L/R", 1),
    ("Monitor", "Monitor L/R", 1),
    ("USBPair", "USB pairs", 9),
];
// USB sends omit the USB-return source family.
const MONO: [(&str, &str, u16, SourceGroups); 3] = [
    ("physical/aux", "Aux out", 6, SHARED),
    ("physical/p16", "P16", 16, SHARED),
    (
        "physical/usb",
        "USB send",
        18,
        SHARED.split_at(SHARED.len() - 1).0,
    ),
];

/// Outputs of one plane that have a connector on this model.
fn fitted(model: &ModelFacts, plane: &str, count: u16) -> u16 {
    match plane {
        "physical/aux" => model.aux_outputs.min(count),
        "physical/p16" if !model.ultranet => 0,
        "physical/usb" if !model.usb_audio() => 0,
        _ => count,
    }
}

/// Sources of one group that this model has. Every model keeps the same source
/// numbers on the wire.
fn source_count(model: &ModelFacts, group: &str, count: usize) -> usize {
    match group {
        "Ch" => count.min(model.inputs.into()),
        "USB" | "USBPair" if !model.usb_audio() => 0,
        _ => count,
    }
}

/// `number` counts from 1.
fn source_fitted(model: &ModelFacts, group: &str, number: usize) -> bool {
    source_count(model, group, number) >= number
}

fn fitted_sources(
    model: &ModelFacts,
    groups: SourceGroups,
) -> Vec<(&'static str, &'static str, usize)> {
    groups
        .iter()
        .map(|&(group, label, count)| (group, label, source_count(model, group, count)))
        .filter(|(.., count)| *count > 0)
        .collect()
}

pub fn planes(model: &ModelFacts) -> Vec<OutputPlane> {
    MONO.into_iter()
        .map(|(key, label, count, sources)| OutputPlane {
            key,
            label,
            count: fitted(model, key, count),
            clearable: false,
            sources: fitted_sources(model, sources),
        })
        .filter(|plane| plane.count > 0)
        .collect()
}

/// The outputs this model has, in plane order.
pub fn ids(model: &ModelFacts) -> Vec<String> {
    targets()
        .iter()
        .filter(|target| target.fits(model))
        .map(|target| target.id.clone())
        .collect()
}

pub fn stereo_sources(model: &ModelFacts) -> Vec<(&'static str, &'static str, usize)> {
    fitted_sources(model, STEREO)
}

/// Every output and source in the shared address tree, for stored files.
pub(crate) fn family_planes() -> Vec<OutputPlane> {
    MONO.into_iter()
        .map(|(key, label, count, sources)| OutputPlane {
            key,
            label,
            count,
            clearable: false,
            sources: sources.to_vec(),
        })
        .collect()
}

pub(crate) fn family_stereo_sources() -> Vec<(&'static str, &'static str, usize)> {
    STEREO.to_vec()
}

/// What this model lacks from a saved output row. `None` means it fits. The
/// source number counts from 1.
pub fn missing_route(model: &ModelFacts, id: &str, group: &str, number: usize) -> Option<String> {
    let target = targets().iter().find(|t| t.id == id)?;
    if !target.fits(model) {
        return Some(target.label.clone());
    }
    let kind = if group == "Ch" { "channel" } else { "USB" };
    (!source_fitted(model, group, number)).then(|| format!("{} {kind} source", target.label))
}

/// A complete capture names every tapped output of one known model.
pub fn complete_roster<'a>(ids: impl Iterator<Item = &'a str>) -> bool {
    let saved: std::collections::BTreeSet<_> = ids.collect();
    crate::models::ALL.iter().any(|model| {
        let tapped: std::collections::BTreeSet<_> = tapped(model).map(|t| t.id.as_str()).collect();
        tapped == saved
    })
}

struct Target {
    plane: &'static str,
    number: u16,
    id: String,
    label: String,
    src: String,
    tap: Option<String>,
    groups: SourceGroups,
}
fn targets() -> &'static [Target] {
    static ALL: std::sync::LazyLock<Vec<Target>> = std::sync::LazyLock::new(build_targets);
    &ALL
}
fn build_targets() -> Vec<Target> {
    let mut all = vec![
        Target {
            plane: "physical/stereo",
            number: 1,
            id: "physical/main".into(),
            label: "Main output".into(),
            src: "/routing/main/01/src".into(),
            tap: None,
            groups: STEREO,
        },
        Target {
            plane: "physical/stereo",
            number: 2,
            id: "physical/phones".into(),
            label: "Phones output".into(),
            src: "/routing/main/02/src".into(),
            tap: None,
            groups: STEREO,
        },
    ];
    for (plane, label, count, groups) in MONO {
        let wire = plane.strip_prefix("physical/").unwrap();
        for n in 1..=count {
            let root = format!("/routing/{wire}/{n:02}");
            all.push(Target {
                plane,
                number: n,
                id: format!("{plane}/{n:02}"),
                label: format!("{label} {n}"),
                src: format!("{root}/src"),
                tap: Some(format!("{root}/pos")),
                groups,
            });
        }
    }
    all
}
fn tapped(model: &ModelFacts) -> impl Iterator<Item = &'static Target> + '_ {
    targets()
        .iter()
        .filter(|t| t.tap.is_some() && t.fits(model))
}

/// Review the complete routable mono inventory. A direct input route
/// can bypass a compensated monitor contribution at several tap points.
/// Without a known model, review every output.
pub(crate) fn direct_paths(model: Option<&ModelFacts>) -> impl Iterator<Item = &'static str> + '_ {
    targets()
        .iter()
        .filter(move |t| t.tap.is_some() && model.is_none_or(|m| t.fits(m)))
        .map(Target::root)
}

pub(crate) fn require_no_direct_input(
    root: &str,
    source: i32,
    strip: StripId,
) -> anyhow::Result<()> {
    let target = targets()
        .iter()
        .find(|t| t.root() == root)
        .ok_or_else(|| anyhow::anyhow!("Unknown physical output"))?;
    let label =
        decode(target.groups, source).ok_or_else(|| anyhow::anyhow!("Unknown output source"))?;
    anyhow::ensure!(
        label != format!("Ch {}", strip.0 + 1),
        "Direct output · {}",
        target.label
    );
    Ok(())
}

fn target(id: &str) -> anyhow::Result<&'static Target> {
    targets()
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| anyhow::anyhow!("Unknown physical output"))
}
fn decode(groups: &[(&str, &str, usize)], mut raw: i32) -> Option<String> {
    if raw < 0 {
        return None;
    }
    for (key, _, count) in groups {
        if raw < *count as i32 {
            return Some(format!("{key} {}", raw + 1));
        }
        raw -= *count as i32;
    }
    None
}
fn encode(groups: &[(&str, &str, usize)], label: &str) -> Option<i32> {
    let (group, index) = label.split_once(' ')?;
    let index: usize = index.parse().ok()?;
    let mut offset = 0;
    for (key, _, count) in groups {
        if *key == group && (1..=*count).contains(&index) {
            return Some(offset + index as i32 - 1);
        }
        offset += *count as i32;
    }
    None
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Fields {
    source: Option<i32>,
    tap: Option<i32>,
}

impl Fields {
    fn accepts(self, update: Fields) -> bool {
        update.source.is_none_or(|v| self.source == Some(v))
            && update.tap.is_none_or(|v| self.tap == Some(v))
    }
}

impl Target {
    fn fits(&self, model: &ModelFacts) -> bool {
        // The two stereo outputs exist on every model.
        self.number <= fitted(model, self.plane, self.number)
    }

    fn contains(&self, address: &str) -> bool {
        self.src == address || self.tap.as_deref() == Some(address) || self.root() == address
    }

    fn root(&self) -> &str {
        self.src.strip_suffix("/src").unwrap()
    }

    // XR18 1.20: main/phones report [source], all mono ports [source, tap].
    // A malformed event at a known path invalidates the whole port.
    fn packet(&self, msg: &OscMessage) -> Option<Fields> {
        let fields = match msg.args.as_slice() {
            [OscType::Int(src)]
                if msg.addr == self.src || (msg.addr == self.root() && self.tap.is_none()) =>
            {
                Fields {
                    source: Some(*src),
                    tap: None,
                }
            }
            [OscType::Int(tap)] if self.tap.as_deref() == Some(&msg.addr) => Fields {
                source: None,
                tap: Some(*tap),
            },
            [OscType::Int(src), OscType::Int(tap)]
                if msg.addr == self.root() && self.tap.is_some() =>
            {
                Fields {
                    source: Some(*src),
                    tap: Some(*tap),
                }
            }
            _ => return None,
        };
        (fields.tap.is_none_or(|v| (0..=10).contains(&v))
            && fields
                .source
                .is_none_or(|v| decode(self.groups, v).is_some()))
        .then_some(fields)
    }

    async fn read(&self, session: &OscSession) -> anyhow::Result<Fields> {
        let msg = session
            .query_timeout(self.root(), Duration::from_millis(350))
            .await?;
        self.packet(&msg)
            .ok_or_else(|| anyhow::anyhow!("Invalid output routing at {}", self.root()))
    }
}

#[derive(Default)]
struct Cell {
    fields: Fields,
    revision: u64,
    pending: bool,
    source_at: Option<Instant>,
    tap_at: Option<Instant>,
    not_before: Option<Instant>,
}

impl Cell {
    fn available(&self) -> bool {
        !self.pending && self.not_before.is_none()
    }

    fn writing(&self) -> bool {
        self.pending && self.not_before.is_none()
    }
}

#[derive(Default)]
pub(super) struct Cache {
    generation: u64,
    next_revision: u64,
    cells: BTreeMap<String, Cell>,
    refresh: Arc<tokio::sync::Notify>,
    not_before: Option<Instant>,
}

impl Cache {
    fn invalidate(&mut self) {
        let barrier = Instant::now();
        // A resume or observer overrun on this session must not upgrade an
        // interrupted edit to a verified route using only its aggregate.
        self.cells.retain(|_, cell| {
            if cell.available() {
                return false;
            }
            *cell = Cell {
                not_before: Some(barrier),
                ..Cell::default()
            };
            true
        });
        self.not_before = Some(barrier);
        self.refresh.notify_one();
    }

    fn observe(&mut self, t: &Target, when: Instant, msg: &OscMessage) {
        if self.not_before.is_some_and(|at| when < at) {
            return;
        }
        let cell = self.cells.entry(t.id.clone()).or_default();
        if cell.not_before.is_some_and(|at| when < at) {
            return;
        }
        let old = cell.fields;
        if let Some(values) = t.packet(msg) {
            if values.source.is_some() {
                cell.fields.source = values.source;
                cell.source_at = Some(when);
            }
            if values.tap.is_some() {
                cell.fields.tap = values.tap;
                cell.tap_at = Some(when);
            }
        } else {
            cell.fields = Fields::default();
            cell.source_at = None;
            cell.tap_at = None;
            if !cell.pending && old != cell.fields {
                self.refresh.notify_one();
            }
        }
        // After an interrupted edit, even a complete aggregate can be
        // stale. A later desk event can wake the existing repair worker.
        if !cell.pending && cell.not_before.is_some() {
            self.refresh.notify_one();
        }
        if cell.fields != old {
            self.next_revision = self.next_revision.wrapping_add(1);
            cell.revision = self.next_revision;
        }
    }
}

impl XAirDriver {
    /// Read the declared inventory, not the filtered presentation cache.
    /// Two matching passes include source context so a route change cannot
    /// silently combine a captured source with an unrelated tap.
    pub async fn read_output_tap_snapshot(
        &self,
    ) -> anyhow::Result<Vec<openfader_core::routing::OutputTapState>> {
        anyhow::ensure!(
            self.known_model(),
            "Output tap capture requires a known model"
        );
        let _lane = self.output_route_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let inventory: Vec<_> = self.model_facts().into_iter().flat_map(tapped).collect();
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(
                self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "Output tap capture session changed"
            );
            Ok(())
        };
        let addresses: Vec<_> = inventory
            .iter()
            .flat_map(|t| [t.src.clone(), t.tap.clone().unwrap()])
            .collect();
        let mut captured = Vec::with_capacity(inventory.len());
        let mut receipts = Vec::with_capacity(inventory.len());
        for pass in 0..2 {
            check()?;
            let replies = session
                .query_all(&addresses, Duration::from_millis(350))
                .await
                .map_err(|e| anyhow::anyhow!("Output tap capture incomplete: {e}"))?;
            check()?;
            for ((index, t), reply) in inventory.iter().enumerate().zip(replies.chunks(2)) {
                let [(source_at, source), (tap_at, tap)] = reply else {
                    anyhow::bail!("Output tap capture incomplete: {}", t.id);
                };
                let [OscType::Int(raw_source)] = source.args.as_slice() else {
                    anyhow::bail!("Output tap capture invalid source: {}", t.id);
                };
                anyhow::ensure!(
                    decode(t.groups, *raw_source).is_some(),
                    "Output tap source not advertised: {}",
                    t.id
                );
                let [OscType::Int(raw_tap @ 0..=10)] = tap.args.as_slice() else {
                    anyhow::bail!("Output tap capture invalid tap: {}", t.id);
                };
                let values = (*raw_source, *raw_tap);
                if pass == 0 {
                    captured.push(values);
                } else {
                    anyhow::ensure!(
                        captured[index] == values,
                        "Output routing changed during tap capture: {}",
                        t.id
                    );
                    receipts.push((*source_at, *tap_at));
                }
            }
        }
        // Wait for the ordered receive actor to observe the independently
        // read values. Never stamp a cached replay with a fabricated time.
        let deadline = Instant::now() + Duration::from_millis(350);
        loop {
            check()?;
            let ready = {
                let cache = self.output_routes.lock().unwrap();
                anyhow::ensure!(
                    cache.generation == generation,
                    "Output tap cache session changed"
                );
                inventory.iter().zip(&captured).zip(&receipts).all(
                    |((t, &(source, tap)), &(source_at, tap_at))| {
                        cache.cells.get(&t.id).is_some_and(|cell| {
                            cell.available()
                                && cell.fields.source == Some(source)
                                && cell.fields.tap == Some(tap)
                                && cell.source_at.is_some_and(|at| at >= source_at)
                                && cell.tap_at.is_some_and(|at| at >= tap_at)
                        })
                    },
                )
            };
            if ready {
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "Output routing changed or tap readback incomplete during capture"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        check()?;
        inventory
            .into_iter()
            .zip(captured)
            .map(|(t, (source, tap))| {
                Ok(openfader_core::routing::OutputTapState {
                    target: t.id.clone(),
                    source: decode(t.groups, source)
                        .ok_or_else(|| anyhow::anyhow!("Output source unavailable"))?,
                    tap: u8::try_from(tap)?,
                })
            })
            .collect()
    }

    pub(super) fn start_output_routing(&self, session: Arc<OscSession>, generation: u64) {
        let Some(model) = self.model_facts() else {
            return;
        };
        let cache = self.output_routes.clone();
        let refresh = Arc::new(tokio::sync::Notify::new());
        *cache.lock().unwrap() = Cache {
            generation,
            refresh: refresh.clone(),
            ..Cache::default()
        };
        let mut rx = session.subscribe_received_updates();
        let since = self.receive_since.clone();
        let active = self.connection_generation.clone();
        let writer_cache = cache.clone();
        let task = tokio::spawn(async move {
            loop {
                let packet = rx.recv().await;
                if active.load(Ordering::Acquire) != generation {
                    break;
                }
                match packet {
                    Ok((at, msg)) => {
                        if !msg.addr.starts_with("/routing/") || at < *since.lock().unwrap() {
                            continue;
                        }
                        let Some(target) = targets()
                            .iter()
                            .find(|t| t.fits(model) && t.contains(&msg.addr))
                        else {
                            continue;
                        };
                        let mut cache = writer_cache.lock().unwrap();
                        if cache.generation == generation {
                            cache.observe(target, at, &msg);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let mut cache = writer_cache.lock().unwrap();
                        if cache.generation == generation {
                            cache.invalidate();
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        self.keep_task(task);

        // One session-owned worker for initial hydration, resume and damaged
        // rows. Only missing ports are queried, with bounded read-only retries.
        // In between it reads one port after another again, for a change whose
        // update got lost.
        let active = self.connection_generation.clone();
        let worker = tokio::spawn(async move {
            let mut again = targets().iter().filter(|t| t.fits(model)).cycle();
            loop {
                tokio::select! {
                    () = refresh.notified() => {}
                    () = tokio::time::sleep(REREAD) => {
                        if active.load(Ordering::Acquire) != generation {
                            return;
                        }
                        let Some(t) = again.next() else { return };
                        let (writing, damaged) = {
                            let cache = cache.lock().unwrap();
                            cache.cells.get(&t.id).map_or((false, false), |cell| {
                                (cell.pending, cell.not_before.is_some())
                            })
                        };
                        if writing {
                            continue;
                        }
                        if !damaged {
                            // The observer above takes the answer.
                            let _ = t.read(&session).await;
                            continue;
                        }
                    }
                }
                for delay in [0, 30, 90] {
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    let mut missing = false;
                    for t in targets().iter().filter(|t| t.fits(model)) {
                        if active.load(Ordering::Acquire) != generation {
                            return;
                        }
                        let repair = {
                            let mut cache = cache.lock().unwrap();
                            match cache.cells.get_mut(&t.id) {
                                Some(cell) if cell.pending => continue,
                                Some(cell) if cell.not_before.is_some() => {
                                    cell.pending = true;
                                    cell.not_before
                                }
                                Some(cell)
                                    if cell.fields.source.is_some()
                                        && (t.tap.is_none() || cell.fields.tap.is_some()) =>
                                {
                                    continue
                                }
                                _ => None,
                            }
                        };
                        missing = true;
                        let result = t.read(&session).await;
                        let Some(barrier) = repair else { continue };
                        let confirmed = match result {
                            Ok(fields)
                                if t.confirm(&session, &cache, generation, fields)
                                    .await
                                    .is_ok() =>
                            {
                                Some(fields)
                            }
                            _ => None,
                        };
                        let mut cache = cache.lock().unwrap();
                        if let Some(cell) = cache
                            .cells
                            .get_mut(&t.id)
                            .filter(|c| c.pending && c.not_before == Some(barrier))
                        {
                            cell.pending = false;
                            cell.not_before = (confirmed != Some(cell.fields)).then(Instant::now);
                        }
                    }
                    if !missing {
                        break;
                    }
                }
            }
        });
        self.keep_task(worker);
        self.refresh_output_routing(generation);
    }

    pub(super) fn refresh_output_routing(&self, generation: u64) {
        let mut cache = self.output_routes.lock().unwrap();
        if cache.generation == generation && self.known_model() {
            cache.invalidate();
        }
    }

    fn output_target(&self, id: &str) -> anyhow::Result<&'static Target> {
        let t = target(id)?;
        if let Some(model) = self.model_facts() {
            anyhow::ensure!(t.fits(model), "{} has no {}", model.name, t.label);
        }
        Ok(t)
    }

    pub fn output_route(&self, id: &str) -> anyhow::Result<RouteState> {
        let t = self.output_target(id)?;
        let generation = self.connection_generation.load(Ordering::Acquire);
        anyhow::ensure!(
            self.known_model() && self.connected.load(Ordering::Acquire),
            "Output session unavailable"
        );
        let cache = self.output_routes.lock().unwrap();
        anyhow::ensure!(cache.generation == generation, "Output session changed");
        let cell = cache
            .cells
            .get(id)
            .filter(|c| c.available())
            .ok_or_else(|| anyhow::anyhow!("Waiting for output readback"))?;
        let src = cell
            .fields
            .source
            .and_then(|v| decode(t.groups, v))
            .ok_or_else(|| anyhow::anyhow!("Output source unavailable"))?;
        if t.tap.is_some() {
            anyhow::ensure!(cell.fields.tap.is_some(), "Output tap unavailable")
        };
        let since = *self.receive_since.lock().unwrap();
        anyhow::ensure!(
            cell.source_at.is_some_and(|at| at >= since)
                && (t.tap.is_none() || cell.tap_at.is_some_and(|at| at >= since)),
            "Waiting for current output readback"
        );
        Ok(RouteState {
            source: src,
            revision: cell.revision,
            generation,
        })
    }
    pub(super) fn routing_controls(&self) -> Vec<DestinationControl> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let Some(model) = self
            .model_facts()
            .filter(|_| self.connected.load(Ordering::Acquire))
        else {
            return vec![];
        };
        let cache = self.output_routes.lock().unwrap();
        if cache.generation != generation {
            return vec![];
        }
        let since = *self.receive_since.lock().unwrap();
        tapped(model)
            .filter_map(|t| {
                let cell = cache.cells.get(&t.id).filter(|c| {
                    c.available()
                        && c.fields.source.is_some()
                        && c.source_at.is_some_and(|at| at >= since)
                        && c.tap_at.is_some_and(|at| at >= since)
                })?;
                let value = cell.fields.tap?;
                Some(DestinationControl {
                    active_when: None,
                    read_only: false,
                    revision: Some(cell.revision),
                    generation: Some(generation),
                    preset: false,
                    members: vec![t.id.clone()],
                    target: t.id.clone(),
                    target_label: t.label.clone(),
                    target_name: None,
                    send_slot: None,
                    surface: "routing".into(),
                    description: "Select the signal tap for this physical output.".into(),
                    id: "tap".into(),
                    label: "Tap position".into(),
                    tap_tempo: false,
                    switch: None,
                    gesture: Some("tap_mute_pairs"),
                    choices: TAP_LABELS
                        .iter()
                        .enumerate()
                        .map(|(i, label)| DestinationChoice {
                            value: i as f32,
                            label: (*label).into(),
                        })
                        .collect(),
                    range: None,
                    current: Some(DestinationValue {
                        value: value as f32,
                        verified: true,
                    }),
                })
            })
            .collect()
    }
    pub async fn set_output_route_guarded(
        &self,
        id: &str,
        source: &str,
        expected: &RouteState,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        let t = self.output_target(id)?;
        let value = source
            .split_once(' ')
            .and_then(|(group, number)| Some((group, number.parse().ok()?)))
            .filter(|&(group, number)| {
                self.model_facts()
                    .is_some_and(|m| source_fitted(m, group, number))
            })
            .and_then(|_| encode(t.groups, source))
            .ok_or_else(|| anyhow::anyhow!("Output source is not advertised"))?;
        if expected.source == source {
            return self.confirm_output(t, value, expected, check).await;
        }
        self.write_output(t, false, value, expected, check)
            .await
            .map(|_| ())
    }
    /// Nothing to write. Unlike a write this needs no lane, so a scene can
    /// confirm all its unchanged outputs together.
    async fn confirm_output(
        &self,
        t: &Target,
        source: i32,
        expected: &RouteState,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        let current =
            || Ok::<_, anyhow::Error>(check() && self.output_route(&t.id)? == *expected);
        anyhow::ensure!(current()?, "Output route changed");
        let session = self.live_session().await?;
        let read = t.read(&session).await?;
        anyhow::ensure!(
            read.source == Some(source) && current()?,
            "Output source or tap changed"
        );
        Ok(())
    }

    pub(super) async fn set_routing_tap(
        &self,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
        source: Option<&str>,
    ) -> anyhow::Result<DestinationControl> {
        anyhow::ensure!(
            value.is_finite() && value.fract() == 0.0 && (0.0..=10.0).contains(&value),
            "Invalid tap"
        );
        let before = self
            .routing_controls()
            .into_iter()
            .find(|c| c.target == id)
            .ok_or_else(|| anyhow::anyhow!("Tap unavailable"))?;
        anyhow::ensure!(
            snapshot == [before.clone()]
                && before
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Output tap changed"
        );
        let route = self.output_route(id)?;
        anyhow::ensure!(
            before.revision == Some(route.revision),
            "Output source or tap changed"
        );
        // Bind the caller's source to this exact route revision. write_output
        // rechecks this complete route under its lane and against live reads.
        anyhow::ensure!(
            source.is_none_or(|s| s == route.source),
            "Output source changed"
        );
        let t = self.output_target(id)?;
        let revision = self
            .write_output(t, true, value as i32, &route, check)
            .await?;
        self.routing_controls()
            .into_iter()
            .find(|c| {
                c.target == id
                    && c.revision == Some(revision)
                    && c.generation == Some(route.generation)
                    && c.current
                        .as_ref()
                        .is_some_and(|v| v.verified && v.value == value)
            })
            .ok_or_else(|| anyhow::anyhow!("Tap write result uncertain"))
    }
}
