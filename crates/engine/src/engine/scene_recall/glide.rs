//! The levels of a recall that takes its time. Everything else is recalled
//! first, in the usual time. Then the levels move on their own, without any
//! lock, so that nobody has to wait for them. A fader that somebody takes
//! leaves the fade and stays where the hand puts it.
use super::hands::{same, Hand, RESTS, SAME};
use super::*;
use std::collections::BTreeSet;

const STEP: Duration = Duration::from_millis(50);
/// How often clients see a level on its way.
const SHOWN: Duration = Duration::from_millis(90);
/// The coarsest step it may round to.
const ROUNDED: f32 = 0.01;
/// Mixer writes at the same time.
pub(super) const AT_ONCE: usize = 8;

/// One level on its way.
pub(in crate::engine) struct Row {
    strip: u16,
    start: f32,
    target: f32,
    /// The strips this fader moves, with its own.
    members: Vec<u16>,
    /// Checked by the mixer driver before each write.
    guarded: bool,
    context: Option<String>,
    /// A linked partner writes this level.
    follows: bool,
    state: std::sync::Mutex<State>,
    /// Held while a step is on its way to the mixer.
    writing: Mutex<()>,
}

#[derive(Default)]
struct State {
    hand: Hand,
    /// How often a hand moved the fader.
    moves: usize,
    shown: Option<Instant>,
}

impl Row {
    pub(super) fn new(
        strip: u16,
        (start, target): (f32, f32),
        members: &[StripId],
        guarded: bool,
        context: Option<String>,
        follows: bool,
    ) -> Self {
        let mut members: Vec<u16> = members.iter().map(|member| member.0).collect();
        if !members.contains(&strip) {
            members.push(strip);
        }
        let state = State {
            hand: Hand::from(start),
            ..Default::default()
        };
        Self {
            strip,
            start,
            target,
            members,
            guarded,
            context,
            follows,
            state: std::sync::Mutex::new(state),
            writing: Mutex::new(()),
        }
    }

    fn taken(&self) -> bool {
        self.state.lock().unwrap().hand.taken()
    }

    fn take(&self, seen: Option<f32>) {
        let mut state = self.state.lock().unwrap();
        state.hand.take(seen);
        state.moves += 1;
    }

    fn moves(&self) -> usize {
        self.state.lock().unwrap().moves
    }

    fn sends(&self, value: f32) -> bool {
        self.state.lock().unwrap().hand.sends(value)
    }

    fn sent(&self, value: f32) -> bool {
        self.state.lock().unwrap().hand.sent(value)
    }

    fn moved(&self, value: f32) {
        let mut state = self.state.lock().unwrap();
        state.hand.moved(value);
        state.moves += 1;
    }

    fn rests(&self) -> Option<f32> {
        self.state.lock().unwrap().hand.rests()
    }

    fn settled(&self) -> bool {
        self.state.lock().unwrap().hand.settled()
    }

    fn last_sent(&self) -> Option<f32> {
        self.state.lock().unwrap().hand.last_sent()
    }

    fn due_to_show(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        if state.shown.is_some_and(|at| now.duration_since(at) < SHOWN) {
            return false;
        }
        state.shown = Some(now);
        true
    }
}

/// The levels of one recall on their way.
pub(in crate::engine) struct Glide {
    rows: BTreeMap<u16, Row>,
    began: Instant,
    /// Another recall started.
    replaced: AtomicBool,
    pause: std::sync::Mutex<Pause>,
    goes_on: Notify,
}

/// The time that the levels stood still for another recall.
#[derive(Default)]
struct Pause {
    since: Option<Instant>,
    total: Duration,
}

/// The levels stand still as long as this is held.
pub(super) struct Standstill(Vec<Arc<Glide>>);

impl Drop for Standstill {
    fn drop(&mut self) {
        for glide in &self.0 {
            {
                let mut pause = glide.pause.lock().unwrap();
                if let Some(since) = pause.since.take() {
                    pause.total += since.elapsed();
                }
            }
            glide.goes_on.notify_waiters();
        }
    }
}

impl Glide {
    pub(super) fn begin(rows: BTreeMap<u16, Row>, levels: &Levels) -> Arc<Self> {
        for row in rows.values() {
            // Somebody was faster than the rest of the recall.
            if row.members.iter().any(|member| levels.taken(*member)) {
                row.take(None);
            }
        }
        Arc::new(Self {
            rows,
            began: Instant::now(),
            replaced: AtomicBool::new(false),
            pause: Default::default(),
            goes_on: Notify::new(),
        })
    }

    fn stands_still(&self) -> bool {
        self.pause.lock().unwrap().since.is_some() && !self.replaced()
    }

    /// How long the levels have been on their way.
    fn elapsed(&self, since: Instant) -> Duration {
        let pause = self.pause.lock().unwrap();
        let still = pause.since.map_or(Duration::ZERO, |since| since.elapsed());
        since.elapsed().saturating_sub(pause.total + still)
    }

    /// Permission to write this level, as soon as the levels move.
    async fn turn<'a>(&self, row: &'a Row) -> tokio::sync::MutexGuard<'a, ()> {
        loop {
            let goes_on = self.goes_on.notified();
            if self.stands_still() {
                goes_on.await;
                continue;
            }
            let writing = row.writing.lock().await;
            if !self.stands_still() {
                return writing;
            }
        }
    }

    pub(in crate::engine) fn replaced(&self) -> bool {
        self.replaced.load(Ordering::Acquire)
    }

    pub(in crate::engine) fn strips(&self) -> HashSet<usize> {
        self.rows.keys().map(|strip| usize::from(*strip)).collect()
    }

    /// The levels that somebody took over. A linked pair counts once.
    pub(in crate::engine) fn kept(&self) -> u16 {
        let first = |row: &Row| {
            !row.members
                .iter()
                .any(|member| *member < row.strip && self.rows.contains_key(member))
        };
        self.rows
            .values()
            .filter(|row| !row.follows && row.taken() && first(row))
            .count() as u16
    }

    /// Levels that arrived without a hand on them.
    pub(in crate::engine) fn arrived(&self, strip: u16) -> bool {
        self.rows.contains_key(&strip)
            && !self
                .rows
                .values()
                .any(|row| row.taken() && row.members.contains(&strip))
    }

    fn moving(&self) -> Vec<&Row> {
        self.rows
            .values()
            .filter(|row| !row.follows && !row.taken())
            .collect()
    }

    /// The levels that move this strip.
    fn moving_strip(&self, strip: u16) -> impl Iterator<Item = &Row> {
        self.rows
            .values()
            .filter(move |row| !row.follows && row.members.contains(&strip))
    }

    /// Whether a hand has every level and none has to be put back.
    fn left(&self) -> bool {
        self.rows.values().all(|row| row.follows || row.settled())
    }
}

/// The mixer reports this level of a strip. True for an own step.
fn reported(glides: &[Arc<Glide>], strip: u16, value: f32) -> bool {
    let rows = || glides.iter().flat_map(|glide| glide.moving_strip(strip));
    if rows().any(|row| row.sent(value)) {
        return true;
    }
    for row in rows() {
        row.moved(value);
    }
    false
}

/// Which levels can go their way after the rest of the recall: those of strips
/// that are open in the end. A muted one that would open louder than it was
/// saved goes to its level first, and so does one that goes down while its gain
/// or a send gets louder. Linked strips move together or not at all.
pub(super) fn choose(rows: &BTreeMap<u16, Candidate<'_>>) -> BTreeSet<u16> {
    let mut chosen: BTreeSet<u16> = rows
        .iter()
        .filter(|(_, row)| {
            row.start != row.target
                && !row.target_mute
                && (row.start < row.target || !(row.muted || row.louder))
        })
        .map(|(strip, _)| *strip)
        .collect();
    loop {
        let apart: Vec<u16> = chosen
            .iter()
            .copied()
            .filter(|strip| {
                let row = &rows[strip];
                row.members.iter().any(|member| {
                    rows.get(&member.0).is_some_and(|peer| {
                        !chosen.contains(&member.0)
                            || peer.start != row.start
                            || peer.target != row.target
                    })
                })
            })
            .collect();
        if apart.is_empty() {
            return chosen;
        }
        for strip in apart {
            chosen.remove(&strip);
        }
    }
}

pub(super) struct Candidate<'a> {
    pub(super) start: f32,
    pub(super) target: f32,
    pub(super) muted: bool,
    pub(super) target_mute: bool,
    /// The recall raises its gain or a send, or changes its input.
    pub(super) louder: bool,
    pub(super) members: &'a [StripId],
}

impl ScopedSceneFade<'_> {
    /// Choose the levels that move later, on a mixer whose strips are not
    /// checked one by one before the recall.
    pub(super) async fn choose_glides(
        &mut self,
        strips: &[(&StoredStrip, u16)],
        want_mute: bool,
    ) -> anyhow::Result<()> {
        (self.check)()?;
        let now = self.read_before(strips).await?;
        let groups = strips
            .iter()
            .map(|(_, strip)| self.driver.control_members(StripId(*strip), "fader"));
        let groups = futures::future::join_all(groups).await;
        (self.check)()?;
        // A strip whose links are not known takes the usual time.
        let members: BTreeMap<u16, Option<Vec<StripId>>> = strips
            .iter()
            .zip(groups)
            .map(|((_, strip), group)| (*strip, group.ok()))
            .collect();
        let rows: BTreeMap<u16, Candidate<'_>> = strips
            .iter()
            .map(|(saved, strip)| {
                let (start, muted) = now[strip];
                let group = members[strip].as_deref();
                let row = Candidate {
                    start,
                    target: if group.is_some() { saved.fader } else { start },
                    muted,
                    target_mute: if want_mute { saved.mute } else { muted },
                    louder: self.louder.contains(strip),
                    members: group.unwrap_or_default(),
                };
                (*strip, row)
            })
            .collect();
        for strip in choose(&rows) {
            let row = &rows[&strip];
            let guarded = self.checked_buses.contains(&strip);
            let context = self
                .driver
                .interactive_send_context(StripId(strip), "fader")?;
            self.glides.insert(
                strip,
                Row::new(
                    strip,
                    (row.start, row.target),
                    row.members,
                    guarded,
                    context,
                    false,
                ),
            );
        }
        Ok(())
    }
}

impl Engine {
    /// The strip whose fader or mute this value is.
    pub(in crate::engine) fn master_strip(&self, ch: u16, param: &str) -> Option<u16> {
        let master = ["fader", "mute"]
            .into_iter()
            .find_map(|field| param.strip_suffix(field))?;
        let family = match master {
            "" => return Some(ch),
            "_bus_" => "bus",
            "_subgroup_" => "subgroup",
            "_main_" => {
                let topology = self.driver_topology(&self.active_driver());
                let main = topology
                    .iter()
                    .find(|family| family.kind == openfader_core::StripKind::Main)?;
                return u16::try_from(main.first).ok();
            }
            _ => return None,
        };
        let topology = self.driver_topology(&self.active_driver());
        let key = openfader_core::strip_key(family, ch + 1);
        openfader_core::strip_index_for_key(&topology, &key)
            .and_then(|strip| u16::try_from(strip).ok())
    }

    /// The mixer reported a value. `asked` is the time of the question.
    pub(in crate::engine) fn note_level_report(
        &self,
        ch: u16,
        param: &str,
        value: &ParamValue,
        received: Instant,
        asked: Option<Instant>,
    ) {
        if !param.ends_with("fader") {
            return;
        }
        let ParamValue::Float(value) = value else {
            return;
        };
        let mut glides = self.glides.lock().unwrap().clone();
        glides.retain(|glide| asked.is_none_or(|at| at >= glide.began));
        let recall = asked.is_none() && self.pressed_during_recall().is_some();
        if glides.is_empty() && !recall {
            return;
        }
        let Some(strip) = self.master_strip(ch, param) else {
            return;
        };
        let own = reported(&glides, strip, *value);
        if recall && !own {
            self.note_hand((ch, param), strip, *value, received);
        }
    }

    /// The levels start on their way. A fader that somebody takes from now on
    /// leaves it, and one that somebody took during the recall stays.
    pub(in crate::engine) fn begin_glide(&self, rows: BTreeMap<u16, Row>) -> Arc<Glide> {
        let presses = self.recall_presses();
        let mut running = self.glides.lock().unwrap();
        let glide = Glide::begin(rows, &presses.levels);
        // The glide looks after the hands from here.
        presses.levels.follow(false);
        running.push(glide.clone());
        glide
    }

    /// One level starts on its way, on its own.
    pub(in crate::engine) fn begin_fade(
        &self,
        strip: u16,
        levels: (f32, f32),
        members: &[StripId],
        guarded: bool,
    ) -> Arc<Glide> {
        let row = Row::new(strip, levels, members, guarded, None, false);
        let glide = Glide::begin([(strip, row)].into(), &Levels::default());
        self.glides.lock().unwrap().push(glide.clone());
        glide
    }

    /// The levels are there, or do not go on.
    pub(in crate::engine) fn finish_glide(&self, glide: &Arc<Glide>) {
        let mut running = self.glides.lock().unwrap();
        running.retain(|other| !Arc::ptr_eq(other, glide));
    }

    /// Somebody moves these faders now. The fade lets them go, and no step of
    /// it reaches the mixer after this.
    pub(in crate::engine) async fn take_levels(&self, strips: &[StripId]) {
        if let Some(presses) = self.pressed_during_recall() {
            presses.levels.take(strips).await;
        }
        let glides = self.glides.lock().unwrap().clone();
        for glide in &glides {
            for row in glide.rows.values() {
                if strips.iter().any(|strip| row.members.contains(&strip.0)) {
                    row.take(None);
                    drop(row.writing.lock().await);
                }
            }
        }
    }

    /// The same for a master that has its own command.
    pub(in crate::engine) async fn take_master(&self, ch: u16, param: &str) {
        if let Some(strip) = self.master_strip(ch, param) {
            self.take_levels(&[StripId(strip)]).await;
        }
    }

    /// For a change that is reviewed first. The next step of the fade would
    /// undo it.
    pub(in crate::engine) fn levels_rest(&self, strips: &[StripId]) -> anyhow::Result<()> {
        let glides = self.glides.lock().unwrap().clone();
        let moving = glides.iter().any(|glide| {
            glide
                .moving()
                .iter()
                .any(|row| strips.iter().any(|strip| row.members.contains(&strip.0)))
        });
        anyhow::ensure!(
            !moving,
            "The levels are still moving. Try again in a moment"
        );
        Ok(())
    }

    /// Another recall is reviewed. The levels on their way stand still, and go
    /// on when it is refused.
    pub(super) async fn pause_glide(&self) -> Standstill {
        let glides = self.glides.lock().unwrap().clone();
        for glide in &glides {
            glide.pause.lock().unwrap().since = Some(Instant::now());
        }
        let still = Standstill(glides);
        for glide in &still.0 {
            for row in glide.rows.values() {
                drop(row.writing.lock().await);
            }
        }
        still
    }

    /// Another recall starts. The levels on their way stop where they are.
    pub(in crate::engine) async fn end_glide(&self) {
        let glides = std::mem::take(&mut *self.glides.lock().unwrap());
        for glide in &glides {
            glide.replaced.store(true, Ordering::Release);
            glide.goes_on.notify_waiters();
        }
        for glide in &glides {
            for row in glide.rows.values() {
                drop(row.writing.lock().await);
            }
        }
    }

    /// Move the levels to the places the scene has for them.
    pub(in crate::engine) async fn run_glide(
        &self,
        glide: &Glide,
        fade_ms: u64,
        driver: &str,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let drv = self.drv(driver);
        let fade = Duration::from_millis(fade_ms);
        let began = Instant::now();
        let mut last = began;
        loop {
            check()?;
            let way = (glide.elapsed(began).as_secs_f32() / fade.as_secs_f32()).min(1.0);
            self.glide_step(glide, way, drv.as_ref(), check).await?;
            self.leave_to_hands(glide, drv.as_ref(), check).await?;
            if glide.left() {
                return Ok(());
            }
            if way >= 1.0 {
                break;
            }
            last = Instant::now();
            tokio::time::sleep(STEP.min(fade.saturating_sub(glide.elapsed(began)))).await;
        }
        self.confirm_glide(glide, drv.as_ref(), check).await?;
        if presses::sends_packets(drv.as_ref()) {
            self.outlast_glide(glide, last, drv.as_ref(), check).await?;
        }
        // The last hand may have come just now.
        tokio::time::sleep(RESTS).await;
        self.leave_to_hands(glide, drv.as_ref(), check).await
    }

    async fn glide_step(
        &self,
        glide: &Glide,
        way: f32,
        drv: &dyn DynDriver,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        for rows in glide.moving().chunks(AT_ONCE) {
            let mut writes = Vec::new();
            for &row in rows {
                let value = if way >= 1.0 {
                    row.target
                } else {
                    openfader_core::clamp_fader(row.start + (row.target - row.start) * way)
                };
                writes.push(self.glide_write(glide, row, value, drv, check));
            }
            futures::future::try_join_all(writes).await?;
        }
        Ok(())
    }

    /// One step of one level. A lost answer is no failure: the next step is
    /// absolute, and the last one is read back.
    async fn glide_write(
        &self,
        glide: &Glide,
        row: &Row,
        value: f32,
        drv: &dyn DynDriver,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let _writing = glide.turn(row).await;
        check()?;
        if !row.sends(value) {
            return Ok(());
        }
        let strip = StripId(row.strip);
        let written = if row.guarded {
            drv.set_param_guarded_checked(
                strip,
                "fader",
                ParamValue::Float(value),
                &BTreeMap::new(),
                &|members| {
                    check()?;
                    anyhow::ensure!(!row.taken(), "Fader taken");
                    anyhow::ensure!(
                        row.context == drv.interactive_send_context(strip, "fader")?,
                        "Scene send mode or effect changed"
                    );
                    anyhow::ensure!(
                        members.iter().all(|member| row.members.contains(&member.0)),
                        "Scene control links changed"
                    );
                    Ok(())
                },
            )
            .await
        } else {
            drv.set_fader(strip, value).await
        };
        if row.taken() {
            return Ok(());
        }
        match written {
            Err(error) if !is_timeout_error(&error) => return Err(error),
            Err(_) => return Ok(()),
            Ok(()) => {}
        }
        if row.due_to_show() {
            for &strip in &row.members {
                self.broadcast(Event::Param {
                    ch: strip,
                    field: "fader".to_string(),
                    value: json!(value),
                    by: None,
                    key: self.active_strip_key(strip),
                    authority: Some("accepted".to_string()),
                });
            }
        }
        Ok(())
    }

    /// A step that crossed the hand on its way to the mixer may have moved the
    /// fader once more. Put it back where the hand left it.
    async fn leave_to_hands(
        &self,
        glide: &Glide,
        drv: &dyn DynDriver,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        for row in glide.rows.values() {
            let moves = row.moves();
            let Some(seen) = row.rests() else { continue };
            // A command of this app waits for this, and has the last word.
            let _writing = glide.turn(row).await;
            let strip = StripId(row.strip);
            let Ok(now) = drv.get_fader(strip).await else {
                continue;
            };
            if same(now, seen) || row.last_sent().is_none_or(|step| !same(step, now)) {
                continue;
            }
            check()?;
            if row.moves() != moves {
                // It moved on.
                continue;
            }
            let put_back = if row.guarded {
                drv.set_param_guarded_checked(
                    strip,
                    "fader",
                    ParamValue::Float(seen),
                    &BTreeMap::new(),
                    &|_| {
                        check()?;
                        anyhow::ensure!(row.moves() == moves, "Fader taken");
                        Ok(())
                    },
                )
                .await
            } else {
                drv.set_fader(strip, seen).await
            };
            if let Err(error) = put_back {
                openfader_core::diagnostic!("level of strip {} not put back: {error}", row.strip);
            }
        }
        Ok(())
    }

    /// Read the levels at the end and send the lost ones again. A fader that is
    /// not on its way was moved by someone else and stays there.
    async fn confirm_glide(
        &self,
        glide: &Glide,
        drv: &dyn DynDriver,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let mut open: BTreeSet<u16> = glide.moving().iter().map(|row| row.strip).collect();
        for round in 0..=5 {
            tokio::time::sleep(Duration::from_millis(if round == 0 { 20 } else { 100 })).await;
            check()?;
            let rows: Vec<&Row> = open
                .iter()
                .filter_map(|strip| glide.rows.get(strip))
                .filter(|row| !row.taken())
                .collect();
            let reads = rows.iter().map(|row| drv.get_fader(StripId(row.strip)));
            let levels = futures::future::join_all(reads).await;
            let near = if round == 5 { ROUNDED } else { SAME };
            let mut short = Vec::new();
            for (row, level) in rows.into_iter().zip(levels) {
                match level {
                    Ok(now) if (now - row.target).abs() <= near => {}
                    Ok(now) => {
                        let way = row.start.min(row.target)..=row.start.max(row.target);
                        if way.contains(&now) || same(now, row.start) {
                            short.push(row);
                        } else {
                            row.take(None);
                        }
                    }
                    Err(error) if is_timeout_error(&error) => short.push(row),
                    Err(error) => return Err(error),
                }
            }
            let Some(first) = short.first() else {
                return Ok(());
            };
            anyhow::ensure!(
                round < 5,
                "The level of strip {} did not reach the mixer ({} strips)",
                usize::from(first.strip) + 1,
                short.len()
            );
            open = short.iter().map(|row| row.strip).collect();
            // The first look can be too early for a mixer that is still busy.
            if round > 0 {
                for row in short {
                    self.glide_write(glide, row, row.target, drv, check).await?;
                }
            }
        }
        Ok(())
    }

    /// Send a level again whose fader an older step moved back after it was
    /// confirmed. See `overtaken`.
    async fn outlast_glide(
        &self,
        glide: &Glide,
        last: Instant,
        drv: &dyn DynDriver,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let mut open: BTreeSet<u16> = glide.moving().iter().map(|row| row.strip).collect();
        for _ in 0..5 {
            let rows: Vec<&Row> = open
                .iter()
                .filter_map(|strip| glide.rows.get(strip))
                .filter(|row| !row.taken())
                .collect();
            if rows.is_empty() {
                break;
            }
            let strips: Vec<u16> = rows.iter().map(|row| row.strip).collect();
            let reads = overtaken::read_after(drv, &strips, last, check).await?;
            open.clear();
            for (row, level) in rows.into_iter().zip(reads) {
                match level {
                    // `sent` also knows the steps that left before the last.
                    Ok(now) if (now - row.target).abs() > overtaken::APART && row.sent(now) => {
                        self.glide_write(glide, row, row.target, drv, check).await?;
                        open.insert(row.strip);
                    }
                    Ok(_) => {}
                    Err(error) if is_timeout_error(&error) => {
                        open.insert(row.strip);
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        // What is still wrong is named by the look after the recall.
        Ok(())
    }

    /// Every client gets the places that were reached.
    pub(in crate::engine) async fn publish_glide(&self, glide: &Glide, writer: &str) {
        let proven = !self.active_drv().is_hardware();
        for row in glide.moving() {
            for &strip in &row.members {
                self.reconcile_scene_write(StripId(strip), "fader", &json!(row.target))
                    .await;
                self.broadcast(Event::Param {
                    ch: strip,
                    field: "fader".to_string(),
                    value: json!(row.target),
                    by: Some(writer.to_string()),
                    key: self.active_strip_key(strip),
                    authority: Some(if proven { "verified" } else { "accepted" }.to_string()),
                });
            }
        }
    }
}
