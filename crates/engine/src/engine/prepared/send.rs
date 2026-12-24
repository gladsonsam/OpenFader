//! Put chosen settings on the connected mixer, what makes it quieter first.
//!
//! Only the rows themselves are written. Each one is read again right before,
//! so that what somebody does at the mixer meanwhile stays. A mute pressed
//! meanwhile always wins, and so does a fader that somebody moves.
use super::transfer::{
    agrees, arrived, effect_arrived, same_effect, same_position, EffectRow, Place, Row,
};
use super::*;
use crate::drivers::recall_group;
use anyhow::ensure;
use futures::future::{BoxFuture, FutureExt};
use futures::stream::{self, StreamExt};
use scene_recall::{Presses, Protected, RecallProgress, SceneRecallAccess};
use std::collections::BTreeSet;

pub(super) const MOVED: &str = "Changed on the mixer in the meantime";
pub(super) const SILENT: &str = "The mixer did not answer";
pub(super) const KEPT: &str = "Protected in the open show";
const BASIS: &str = "What it belongs to changed on the mixer";
const PAIRED: &str = "A stereo link changed on the mixer";
const BY_HAND: &str = "Somebody muted it";
const HELD: &str = "Somebody moved it";
const CUT: &str = "The connection to the mixer was lost";
const LOST: &str = "The connection to the mixer changed. Check the mixer";
const STOPPED: &str = "Stopped";
/// How many settings are read together, right before they are written.
const BATCH: usize = 16;
/// How long a mixer may take to show a value it was sent.
const ARRIVES: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(150),
    Duration::from_millis(400),
    Duration::from_millis(900),
];

/// The order of a send. Nothing gets louder before the rest is in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Step {
    /// Mutes that close and levels that go down.
    Quiet,
    Settings,
    /// Levels that go up, gain and sends.
    Loud,
    /// Mutes that open.
    Open,
}

/// Something of the send that nobody did, with the reason.
#[derive(Clone, Debug)]
pub(super) struct Left {
    pub(super) reason: String,
    /// The row that was not there for this one.
    pub(super) because: Option<usize>,
}

impl Left {
    pub(super) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            because: None,
        }
    }
}

/// What became of each part of a send.
#[derive(Default)]
pub(super) struct Board {
    /// Rows that are there, with what each strip holds now.
    pub(super) done: HashMap<usize, Vec<ParamValue>>,
    pub(super) left: HashMap<usize, Left>,
    /// Rows that may have reached the mixer.
    pub(super) sent: HashSet<usize>,
    errors: HashMap<usize, String>,
    pub(super) effects_done: HashMap<u8, OfflineEffect>,
    pub(super) effects_left: HashMap<u8, Left>,
    pub(super) effects_sent: HashSet<u8>,
    pub(super) locks: BTreeSet<u16>,
}

impl Board {
    /// Whether it is known what became of this row.
    pub(super) fn settled(&self, row: &Row) -> bool {
        self.done.contains_key(&row.id) || self.left.contains_key(&row.id)
    }

    /// How much of a send is behind it.
    pub(super) fn touched(&self, rows: &[Row], effects: &[EffectRow]) -> usize {
        let rows = rows
            .iter()
            .filter(|row| self.settled(row) || self.sent.contains(&row.id));
        let effects = effects.iter().filter(|row| self.effect_settled(row.slot));
        rows.count() + effects.count()
    }

    pub(super) fn effect_settled(&self, slot: u8) -> bool {
        self.effects_done.contains_key(&slot) || self.effects_left.contains_key(&slot)
    }
}

/// One send.
pub(super) struct Run<'a> {
    pub(super) access: &'a SceneRecallAccess<'a>,
    pub(super) progress: &'a RecallProgress<'a>,
    pub(super) drv: Arc<dyn DynDriver>,
    presses: Arc<Presses>,
    /// The mixer stopped answering.
    silent: AtomicBool,
    /// Held by a write that goes the way of a scene recall.
    recall: Mutex<()>,
    pub(super) board: std::sync::Mutex<Board>,
}

impl<'a> Run<'a> {
    pub(super) fn new(
        engine: &Engine,
        access: &'a SceneRecallAccess<'a>,
        progress: &'a RecallProgress<'a>,
        board: Board,
    ) -> Self {
        // Mutes pressed and faders moved from now on win.
        engine.begin_presses();
        Self {
            access,
            progress,
            drv: engine.drv(&access.driver),
            presses: engine.recall_presses(),
            silent: AtomicBool::new(false),
            recall: Mutex::new(()),
            board: std::sync::Mutex::new(board),
        }
    }

    /// Whether another write may leave.
    pub(super) fn check(&self, engine: &Engine) -> anyhow::Result<()> {
        ensure!(
            engine.session_live(&self.access.driver, self.access.generation),
            LOST
        );
        ensure!(!self.silent(), CUT);
        ensure!((self.progress.active)(), STOPPED);
        engine
            .check_scene_recall(self.access)
            .map_err(|_| anyhow::anyhow!("Your access or a stereo link changed"))
    }

    /// Whether the mixer can still be asked what it has.
    fn reads(&self, engine: &Engine) -> bool {
        engine.session_live(&self.access.driver, self.access.generation)
            && !self.silent()
            && !engine.prepared.leaving()
    }

    pub(super) fn silent(&self) -> bool {
        self.silent.load(Ordering::Acquire)
    }

    /// Whether the mixer is gone, asked after something had no answer.
    async fn gone(&self) -> bool {
        if self.drv.control_health().await.is_err() {
            self.silent.store(true, Ordering::Release);
        }
        self.silent()
    }

    fn leave(&self, row: &Row, left: Left) {
        self.board
            .lock()
            .unwrap()
            .left
            .entry(row.id)
            .or_insert(left);
    }

    fn open(&self, row: &Row) -> bool {
        !self.board.lock().unwrap().settled(row)
    }
}

pub(super) fn why(error: &anyhow::Error) -> String {
    if is_timeout_error(error) {
        SILENT.into()
    } else {
        error.to_string()
    }
}

fn is_level(param: &str) -> bool {
    param == "fader" || param == "gain" || param.ends_with("trim") || param.ends_with("_level")
}

/// Whether this row lets something through that was closed.
fn opens(drv: &dyn DynDriver, row: &Row) -> bool {
    let sends = recall_group(drv, row.param).starts_with("sends_");
    match row.legs.first().map(|leg| &leg.to) {
        Some(ParamValue::Bool(on)) if row.param == "mute" => !on,
        Some(ParamValue::Bool(on)) if sends => row.param.ends_with("_mute") != *on,
        _ => false,
    }
}

fn step_of(drv: &dyn DynDriver, row: &Row) -> Step {
    let group = recall_group(drv, row.param);
    if row.param == "mute" {
        return if opens(drv, row) {
            Step::Open
        } else {
            Step::Quiet
        };
    }
    // A DCA brings its own level along.
    let grouped = row.param.starts_with("dca") && row.param.ends_with("_assign");
    let sends = group.starts_with("sends_");
    if !(sends || grouped || matches!(group, "fader_pan" | "input")) {
        return Step::Settings;
    }
    let lower = row.legs.iter().all(|leg| {
        matches!((&leg.from, &leg.to), (ParamValue::Float(from), ParamValue::Float(to)) if to < from)
    });
    match row.legs.first().map(|leg| &leg.to) {
        Some(ParamValue::Bool(_)) if group == "input" => Step::Settings,
        Some(ParamValue::Bool(_)) if sends && !opens(drv, row) => Step::Quiet,
        Some(ParamValue::Float(_)) if lower && is_level(row.param) => Step::Quiet,
        _ => Step::Loud,
    }
}

/// The strips of the mixes that a send goes to.
fn mixes(topology: &[StripFamily], row: &Row) -> Vec<u16> {
    let strips = row.into.iter().filter_map(|key| {
        openfader_core::strip_index_for_key(topology, key).map(|index| index as u16)
    });
    let mut strips: Vec<_> = strips.collect();
    strips.sort_unstable();
    strips
}

/// The step of each row. None comes before the ones that decide about it.
pub(super) fn steps_of(drv: &dyn DynDriver, rows: &[Row]) -> HashMap<usize, Step> {
    let own: HashMap<_, _> = rows.iter().map(|row| (row.id, step_of(drv, row))).collect();
    rows.iter()
        .map(|row| {
            let deciding = row.needs.iter().filter_map(|id| own.get(id));
            let step = deciding.copied().fold(own[&row.id], Step::max);
            (row.id, step)
        })
        .collect()
}

/// A recall of this one effect slot, or of this one setting, and nothing else.
fn only(
    strips: Vec<StoredStrip>,
    fx: Vec<StoredFx>,
    group: Option<&str>,
) -> (StoredScene, RecallScope) {
    let scope = RecallScope {
        strips: Some(strips.iter().map(|strip| strip.strip).collect()),
        strip_keys: None,
        groups: Some(group.into_iter().map(String::from).collect()),
        globals: Some(fx.iter().take(1).map(|_| "fx".to_string()).collect()),
    };
    let scene = StoredScene {
        number: 0,
        name: String::new(),
        saved_at: now_unix(),
        main_fader: None,
        strips,
        fx,
        routing: Vec::new(),
        mute_groups: None,
        automix: None,
        output_taps: None,
        monitor: None,
        rta: None,
        output_eq: None,
        link_settings: None,
        native_processors: None,
    };
    (scene, scope)
}

/// These mixers have no on or bypass for a slot, only a switch among the
/// values of some effects and the inserts of the strips. What does not differ
/// is not sent, so both stay as they are on the mixer.
fn stored_effect(row: &EffectRow) -> StoredFx {
    let params = row.to.params.iter().filter(|(id, value)| {
        let held = row.from.params.get(*id);
        row.from.fx_type != row.to.fx_type || held.is_none_or(|held| !same_position(*held, **value))
    });
    StoredFx {
        slot: row.slot,
        fx_type: row.to.fx_type.clone(),
        on: true,
        bypass: false,
        params: params.map(|(id, value)| (id.clone(), *value)).collect(),
        insert: None,
    }
}

impl Engine {
    /// Send the rows whose step is `wanted`, one step after the other.
    pub(super) async fn send_rows(
        &self,
        run: &Run<'_>,
        rows: &[Row],
        steps: &HashMap<usize, Step>,
        wanted: fn(Step) -> bool,
    ) {
        let mut groups = BTreeMap::<_, Vec<&Row>>::new();
        for row in rows.iter().filter(|row| wanted(steps[&row.id])) {
            // `needs` holds the whole chain, so it is longer for what comes
            // later. Something opens after the levels around it.
            let turn = (
                steps[&row.id],
                opens(run.drv.as_ref(), row),
                row.needs.len(),
            );
            groups.entry(turn).or_default().push(row);
        }
        for group in groups.into_values() {
            for batch in group.chunks(BATCH) {
                if run.check(self).is_err() {
                    break;
                }
                let Some(ready) = self.ready_rows(run, rows, steps, batch).await else {
                    break;
                };
                self.write_ready(run, ready).await;
            }
            self.settle_rows(run, &group).await;
            if run.check(self).is_err() {
                return;
            }
        }
    }

    /// Why a row must wait for another one that did not get there.
    fn held_back(
        &self,
        run: &Run<'_>,
        rows: &[Row],
        steps: &HashMap<usize, Step>,
        row: &Row,
    ) -> Option<Left> {
        let board = run.board.lock().unwrap();
        let after = |id: usize| {
            let left = board.left.get(&id)?;
            Some(Left {
                reason: left.reason.clone(),
                because: Some(id),
            })
        };
        if let Some(left) = row.needs.iter().find_map(|id| after(*id)) {
            return Some(left);
        }
        if steps[&row.id] <= Step::Settings {
            return None;
        }
        if board.left.values().all(|left| left.reason == KEPT) {
            return None;
        }
        // What should have made this strip quieter, and before it opens also
        // its levels, has to be in place.
        let opens = opens(run.drv.as_ref(), row);
        rows.iter()
            .filter(|other| steps[&other.id] == Step::Quiet || (opens && is_level(other.param)))
            .filter(|other| {
                other
                    .members
                    .iter()
                    .any(|strip| row.members.contains(strip))
            })
            .filter(|other| {
                board
                    .left
                    .get(&other.id)
                    .is_some_and(|left| left.reason != KEPT)
            })
            .find_map(|other| after(other.id))
    }

    /// Read this batch, and leave out what is no longer as it was compared.
    /// Returns the strips of each row that still have to change. None when
    /// the mixer cannot be asked.
    async fn ready_rows<'r>(
        &self,
        run: &Run<'_>,
        rows: &'r [Row],
        steps: &HashMap<usize, Step>,
        batch: &[&'r Row],
    ) -> Option<Vec<(&'r Row, Vec<u16>)>> {
        let mut going = HashSet::new();
        for row in batch.iter().filter(|row| run.open(row)) {
            match self.held_back(run, rows, steps, row) {
                Some(left) => run.leave(row, left),
                None => {
                    going.insert(row.id);
                }
            }
        }
        // What a setting decides about is looked at before that setting
        // changes, because afterwards the mixer may show other values.
        let watched: Vec<_> = rows
            .iter()
            .filter(|row| going.contains(&row.id) || row.needs.iter().any(|id| going.contains(id)))
            .filter(|row| run.open(row))
            .collect();
        let mut places = HashSet::new();
        for row in &watched {
            places.extend(row.places());
            places.extend(row.given.iter().map(|(id, _)| (row.strip(), *id)));
        }
        let (driver, epoch) = (&run.access.driver, run.access.generation);
        let topology = self.driver_topology(driver);
        let mut members = HashSet::new();
        for row in watched.iter().filter(|row| going.contains(&row.id)) {
            members.insert((row.strip(), row.param));
            members.extend(mixes(&topology, row).first().map(|mix| (*mix, "fader")));
        }
        let reads = futures::future::join(
            self.read_settings(driver, epoch, places.into_iter().collect(), false),
            self.members_of(driver, members.into_iter().collect()),
        );
        let (now, members) = self.unless_leaving(reads).await?;
        let now = now.ok()?;
        let quiet = now
            .values()
            .any(|read| read.as_ref().is_err_and(is_timeout_error))
            || members
                .values()
                .any(|read| read.as_ref().is_err_and(is_timeout_error));
        if quiet && self.unless_leaving(run.gone()).await? {
            return None;
        }

        let mut ready = Vec::new();
        for row in watched {
            let decided = {
                let board = run.board.lock().unwrap();
                row.needs.iter().any(|id| board.sent.contains(id))
            };
            let mut change = Vec::new();
            let mut held = Vec::new();
            let mut left = None;
            for (id, value) in row.given.iter().filter(|_| !decided) {
                match &now[&(row.strip(), *id)] {
                    Ok(now) if agrees(run.drv.as_ref(), id, now, value) => {}
                    Ok(_) => left = Some(BASIS.to_string()),
                    Err(error) => left = Some(why(error)),
                }
            }
            for leg in &row.legs {
                match &now[&(leg.strip, row.param)] {
                    Ok(now) => {
                        if let ("mute", ParamValue::Bool(muted), ParamValue::Bool(false)) =
                            (row.param, now, &leg.to)
                        {
                            run.presses.look(leg.strip, *muted);
                        }
                        held.push(now.clone());
                        if agrees(run.drv.as_ref(), row.param, now, &leg.to) {
                            continue;
                        }
                        if decided || agrees(run.drv.as_ref(), row.param, now, &leg.from) {
                            change.push(leg.strip);
                        } else {
                            left = Some(MOVED.into());
                        }
                    }
                    Err(error) => left = Some(why(error)),
                }
            }
            match members.get(&(row.strip(), row.param)) {
                Some(Ok(now)) if *now != row.members => left = Some(PAIRED.into()),
                Some(Err(error)) => left = Some(why(error)),
                _ => {}
            }
            // The same for the mixes that a send goes to.
            let into = mixes(&topology, row);
            match into.first().and_then(|mix| members.get(&(*mix, "fader"))) {
                Some(Ok(now)) if *now != into => left = Some(PAIRED.into()),
                Some(Err(error)) => left = Some(why(error)),
                _ => {}
            }
            let changes = left.is_some() || !change.is_empty();
            if changes && run.presses.moved(row.param, &row.members) {
                left = Some(HELD.into());
            }
            if let Some(reason) = left {
                run.leave(row, Left::new(reason));
                continue;
            }
            if !going.contains(&row.id) {
                continue;
            }
            if change.is_empty() {
                let mut board = run.board.lock().unwrap();
                if decided {
                    // Its value came with the setting that decides about it.
                    board.sent.insert(row.id);
                }
                board.done.insert(row.id, held);
                continue;
            }
            ready.push((row, change));
        }
        // One of these can have lost what it needs just now.
        ready.retain(|(row, _)| {
            let left = self.held_back(run, rows, steps, row);
            let goes = left.is_none();
            if let Some(left) = left {
                run.leave(row, left);
            }
            goes
        });
        Some(ready)
    }

    /// Strips do not depend on each other, but the two of a pair do.
    async fn write_ready(&self, run: &Run<'_>, ready: Vec<(&Row, Vec<u16>)>) {
        let mut pairs = BTreeMap::<u16, Vec<_>>::new();
        for (row, strips) in ready {
            pairs
                .entry(row.strip() / 2)
                .or_default()
                .push((row, strips));
        }
        let mut work = Vec::<BoxFuture<'_, ()>>::new();
        for pair in pairs.into_values() {
            work.push(
                async move {
                    for (row, strips) in pair {
                        self.write_row(run, row, &strips).await;
                    }
                }
                .boxed(),
            );
        }
        stream::iter(work)
            .buffer_unordered(run.drv.scene_strips_at_once().max(1))
            .collect::<Vec<()>>()
            .await;
    }

    async fn write_row(&self, run: &Run<'_>, row: &Row, strips: &[u16]) {
        let members: Vec<_> = row.members.iter().copied().map(StripId).collect();
        for (index, &strip) in strips.iter().enumerate() {
            if run.check(self).is_err() {
                return;
            }
            let Some(leg) = row.legs.iter().find(|leg| leg.strip == strip) else {
                continue;
            };
            if index > 0 {
                // The mixer may have set the second one with the first.
                let place = (strip, row.param);
                let (driver, epoch) = (&run.access.driver, run.access.generation);
                let now = self.read_setting(driver, epoch, place, false).await;
                if now.is_ok_and(|now| agrees(run.drv.as_ref(), row.param, &now, &leg.to)) {
                    continue;
                }
            }
            let write = self.write_value(run, row, strip, &leg.to);
            let presses = &run.presses;
            let mut wins = HELD;
            let sent = if row.param == "mute" && opens(run.drv.as_ref(), row) {
                wins = BY_HAND;
                presses
                    .open_once(run.drv.as_ref(), StripId(strip), &members, write)
                    .await
            } else if let ParamValue::Float(value) = leg.to {
                presses
                    .set_unless_moved(row.param, StripId(strip), &row.members, value, write)
                    .await
            } else {
                write.await.map(|()| true)
            };
            match sent {
                Ok(true) => {}
                Ok(false) => {
                    let sent = run.board.lock().unwrap().sent.contains(&row.id);
                    if !sent {
                        run.leave(row, Left::new(wins));
                    }
                    return;
                }
                Err(error) => {
                    if is_timeout_error(&error) {
                        run.gone().await;
                    }
                    let reason = why(&error);
                    let sent = {
                        let mut board = run.board.lock().unwrap();
                        board.errors.insert(row.id, reason.clone());
                        board.sent.contains(&row.id)
                    };
                    if !sent && run.check(self).is_ok() {
                        run.leave(row, Left::new(reason));
                    }
                }
            }
        }
    }

    /// One write, the way the driver wants it from a recall.
    async fn write_value(
        &self,
        run: &Run<'_>,
        row: &Row,
        strip: u16,
        value: &ParamValue,
    ) -> anyhow::Result<()> {
        let (drv, id, target) = (run.drv.as_ref(), row.param, StripId(strip));
        let writer = run.access.writer;
        let driver = run.access.driver.as_str();
        let sends = recall_group(drv, id).starts_with("sends_");
        let scope = self.send_output_scope(driver, id)?;
        if let Some((mix, Some(relationship), family)) = &scope {
            ensure!(
                relationship.canonical_target(mix, family) == Some(mix.as_str()),
                "It is set on the linked mix"
            );
        }
        let check = |members: &[StripId]| -> anyhow::Result<()> {
            run.check(self)?;
            self.check_send_output_scope(driver, &scope, writer)?;
            for member in members.iter().chain([&target]) {
                self.policy_of(writer).allow_strip(*member)?;
                // For a send these can be its mix, which was looked at before.
                if !sends {
                    ensure!(row.members.contains(&member.0), PAIRED);
                }
            }
            Ok(())
        };
        check(&[target])?;
        {
            let mut board = run.board.lock().unwrap();
            board.sent.insert(row.id);
            for &member in &row.members {
                if self
                    .lock_holder(member)
                    .is_some_and(|holder| holder != writer)
                {
                    board.locks.insert(member);
                }
            }
        }
        run.progress.dispatch.store(true, Ordering::Release);

        let bus = drv.guarded_bus_writes()
            && strip_is_kind(&self.driver_topology(driver), StripKind::Bus, strip.into());
        if matches!(id, "fader" | "mute") {
            let input = drv.linked_control(id).is_some()
                && drv.stereo_pairs().iter().any(|pair| pair.contains(&strip));
            let none = BTreeMap::new();
            return match value {
                _ if bus || input => {
                    drv.set_param_guarded_checked(target, id, value.clone(), &none, &check)
                        .await
                }
                ParamValue::Float(level) => drv.set_fader(target, *level).await,
                ParamValue::Bool(muted) => drv.set_mute(target, *muted).await,
                _ => anyhow::bail!("This value does not fit"),
            };
        }
        if drv.guarded_insert_fields().contains(&id) {
            return self.recall_one(run, row, strip, value).await;
        }
        let routed = drv.route_guarded_params().contains(&id);
        let expected = if routed {
            let wanted = param_value_json(value);
            drv.scene_route_param_context(target, id, &[], Some(&wanted))
                .await?
        } else {
            let context = drv.param_write_context(id);
            let given = row.given.iter().filter(|(id, _)| context.contains(id));
            given
                .map(|(id, value)| (id.to_string(), value.clone()))
                .collect()
        };
        let preamp = drv.guarded_preamp_writes() && id == "gain" && !expected.is_empty();
        // A destination can have neither a strip nor a link.
        let known = scope
            .as_ref()
            .is_some_and(|(_, link, family)| link.is_some() || family != "assignment");
        let send = drv.guarded_send_writes() && (known || !row.into.is_empty());
        if routed || preamp || send || bus {
            drv.recall_param_guarded_checked(target, id, value.clone(), &expected, &check)
                .await
        } else if expected.is_empty() {
            drv.set_param(target, id, value.clone()).await
        } else {
            drv.set_param_guarded(target, id, value.clone(), &expected)
                .await
        }
    }

    /// A setting that only a recall can write.
    async fn recall_one(
        &self,
        run: &Run<'_>,
        row: &Row,
        strip: u16,
        value: &ParamValue,
    ) -> anyhow::Result<()> {
        let _turn = run.recall.lock().await;
        let group = recall_group(run.drv.as_ref(), row.param);
        ensure!(
            !matches!(group, "fader_pan" | "mute"),
            "This cannot be set alone"
        );
        let topology = self.driver_topology(&run.access.driver);
        let stored = StoredStrip {
            strip,
            key: openfader_core::strip_key_for_index(&topology, strip.into()),
            name: String::new(),
            // Outside the scope, so neither is written.
            fader: run.drv.get_fader(StripId(strip)).await?,
            mute: run.drv.get_mute(StripId(strip)).await?,
            params: HashMap::from([(row.param.to_string(), param_value_json(value))]),
        };
        let (scene, scope) = only(vec![stored], Vec::new(), Some(group));
        let within = Protected::within(Some(&scope));
        let mut echoes = Vec::new();
        self.recall_transaction(
            &scene,
            0,
            &within,
            run.access,
            &mut echoes,
            Some(run.progress),
        )
        .await
        .map(drop)
    }

    /// Read back what was sent. A value that got lost goes out once more, but
    /// nothing is opened twice.
    async fn settle_rows(&self, run: &Run<'_>, group: &[&Row]) {
        let (driver, epoch) = (&run.access.driver, run.access.generation);
        let drv = run.drv.as_ref();
        let mut waiting: Vec<_> = {
            let board = run.board.lock().unwrap();
            let sent = group.iter().filter(|row| board.sent.contains(&row.id));
            sent.filter(|row| !board.done.contains_key(&row.id))
                .copied()
                .collect()
        };
        let mut unread = HashSet::new();
        for (look, pause) in ARRIVES.into_iter().enumerate() {
            if waiting.is_empty() || !run.reads(self) {
                break;
            }
            if self
                .unless_leaving(tokio::time::sleep(pause))
                .await
                .is_none()
            {
                break;
            }
            let started = Instant::now();
            let places = waiting.iter().flat_map(|row| row.places()).collect();
            let read = self.read_settings(driver, epoch, places, false);
            let Some(Ok(now)) = self.unless_leaving(read).await else {
                break;
            };
            let quiet = now
                .values()
                .any(|read| read.as_ref().is_err_and(is_timeout_error));
            let mut lost = Vec::new();
            waiting.retain(|row| {
                let mut held = Vec::new();
                let (mut there, mut back) = (true, Vec::new());
                for leg in &row.legs {
                    let Ok(read) = &now[&(leg.strip, row.param)] else {
                        unread.insert(row.id);
                        return true;
                    };
                    self.apply_received(leg.strip, row.param, read, Instant::now(), Some(started));
                    held.push(read.clone());
                    let def = self.registry(driver).find(row.param);
                    if !agrees(drv, row.param, read, &leg.to) && !arrived(def, leg, read) {
                        there = false;
                        if agrees(drv, row.param, read, &leg.from) {
                            back.push(leg.strip);
                        }
                    }
                }
                unread.remove(&row.id);
                if there {
                    for &member in &row.members {
                        self.settle_read(member, row.param);
                    }
                    run.board.lock().unwrap().done.insert(row.id, held);
                } else if run.presses.moved(row.param, &row.members) {
                    run.leave(row, Left::new(HELD));
                    return false;
                } else if look == 1 && !back.is_empty() && !opens(drv, row) {
                    lost.push((*row, back));
                }
                !there
            });
            if quiet && self.unless_leaving(run.gone()).await != Some(false) {
                break;
            }
            for (row, strips) in lost {
                self.write_row(run, row, &strips).await;
            }
        }
        if !run.reads(self) {
            return;
        }
        for row in waiting {
            let by_hand = row.param == "mute"
                && opens(drv, row)
                && row.legs.iter().any(|leg| run.presses.by_hand(leg.strip));
            let error = run.board.lock().unwrap().errors.get(&row.id).cloned();
            let reason = match error {
                _ if by_hand => BY_HAND.into(),
                _ if unread.contains(&row.id) => SILENT.into(),
                Some(error) => error,
                None => "The mixer kept its own value".into(),
            };
            run.leave(row, Left::new(reason));
        }
    }

    pub(super) async fn send_effects(
        &self,
        run: &Run<'_>,
        desk: &OfflineDesk,
        effects: &[EffectRow],
        out: &mut Vec<Event>,
    ) {
        let drv = run.drv.as_ref();
        for row in effects {
            if run.check(self).is_err() {
                return;
            }
            if run
                .board
                .lock()
                .unwrap()
                .effects_left
                .contains_key(&row.slot)
            {
                continue;
            }
            let leave = |reason: String| {
                let mut board = run.board.lock().unwrap();
                board.effects_left.insert(row.slot, Left::new(reason));
            };
            let Some(now) = self
                .unless_leaving(self.live_effect(drv, desk, row.slot))
                .await
            else {
                return;
            };
            match now {
                Ok(now) if same_effect(&now, &row.from) => {}
                Ok(now) if same_effect(&now, &row.to) => {
                    run.board.lock().unwrap().effects_done.insert(row.slot, now);
                    continue;
                }
                Ok(_) => {
                    leave(MOVED.into());
                    continue;
                }
                Err(error) => {
                    if self.unless_leaving(run.gone()).await != Some(false) {
                        return;
                    }
                    leave(why(&error));
                    continue;
                }
            }
            let (scene, scope) = only(Vec::new(), vec![stored_effect(row)], None);
            let within = Protected::within(Some(&scope));
            run.board.lock().unwrap().effects_sent.insert(row.slot);
            run.progress.dispatch.store(true, Ordering::Release);
            let sent = self
                .recall_transaction(&scene, 0, &within, run.access, out, Some(run.progress))
                .await;
            let error = match sent {
                Ok(done) => {
                    run.board.lock().unwrap().locks.extend(done.locks);
                    None
                }
                Err(error) => {
                    if is_timeout_error(&error) {
                        run.gone().await;
                    }
                    Some(why(&error))
                }
            };
            if !run.reads(self) {
                return;
            }
            let Some(now) = self
                .unless_leaving(self.live_effect(drv, desk, row.slot))
                .await
            else {
                return;
            };
            if now.is_err() && self.unless_leaving(run.gone()).await != Some(false) {
                return;
            }
            match now.map(|now| (effect_arrived(row, &now), now)) {
                Ok((true, now)) => {
                    run.board.lock().unwrap().effects_done.insert(row.slot, now);
                }
                Ok(_) => leave(error.unwrap_or_else(|| "The mixer kept its own values".into())),
                Err(read) => leave(error.unwrap_or_else(|| why(&read))),
            }
        }
    }

    /// The strips that change together with each of these, asked now.
    pub(super) async fn members_of(
        &self,
        driver: &str,
        places: Vec<Place>,
    ) -> HashMap<Place, anyhow::Result<Vec<u16>>> {
        let drv = self.drv(driver);
        let controls: Vec<_> = places
            .iter()
            .map(|(strip, id)| (StripId(*strip), *id))
            .collect();
        let mut asked = drv.renew_members(&controls).await;
        if asked.as_ref().is_err_and(is_timeout_error) {
            asked = drv.renew_members(&controls).await;
        }
        if let Err(error) = asked {
            let failed = |place| (place, Err(anyhow::anyhow!("{error:#}")));
            return places.into_iter().map(failed).collect();
        }
        let most = self.load_inflight(driver).max(1);
        let mut reads = Vec::<BoxFuture<'_, _>>::with_capacity(places.len());
        for (strip, id) in places {
            let drv = drv.clone();
            reads.push(
                async move {
                    let members = drv
                        .control_members(StripId(strip), id)
                        .await
                        .map(|members| {
                            let mut strips: Vec<_> =
                                members.iter().map(|member| member.0).collect();
                            strips.push(strip);
                            strips.sort_unstable();
                            strips.dedup();
                            strips
                        });
                    ((strip, id), members)
                }
                .boxed(),
            );
        }
        stream::iter(reads).buffer_unordered(most).collect().await
    }

    /// `None` when somebody changes the connection meanwhile. Only for reads.
    pub(super) async fn unless_leaving<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut waiting = self.prepared.waiting.subscribe();
        let left = async {
            let _ = waiting.wait_for(|count| *count > 0).await.map(|_| ());
        };
        tokio::select! {
            biased;
            () = left => None,
            done = work => Some(done),
        }
    }
}
