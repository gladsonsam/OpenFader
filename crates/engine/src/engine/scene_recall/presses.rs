//! Mutes that somebody presses while a scene is recalled. Such a mute wins on
//! its channel: the recall leaves it closed and opens the others. A mute that
//! may have been pressed is treated the same, and the channel is named.
use super::*;
use std::collections::BTreeSet;

/// How long an open that is on its way holds up a mute that somebody presses.
const GRACE: Duration = Duration::from_millis(50);
/// How often the open of one strip may go out.
const OPENS: usize = 5;
/// How long after an open a strip that still reads muted shows that the open
/// got lost. Later than this, somebody may have muted it again.
const LOST: Duration = Duration::from_millis(500);
/// Strips that open and are read back at the same time.
const OPEN_AT_ONCE: usize = 8;
/// How long after a mute of the recall the linked partner reports a copy.
const COPIED: Duration = Duration::from_millis(500);
/// The coarsest step a mixer may round a level to.
const ROUNDED: f32 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::engine) enum Muted {
    Strip(u16),
    Group(u16),
}

#[derive(Default)]
struct State {
    /// Muted with a command of this app.
    hands: BTreeSet<Muted>,
    /// Muted at the mixer or with another app.
    reported: BTreeSet<Muted>,
    /// Muted, and nobody knows why.
    left: BTreeSet<u16>,
    /// Seen open since the recall began, and the time of that answer.
    open: BTreeMap<u16, Instant>,
    /// Whether a mute group was open when the recall began, or later.
    groups: BTreeMap<u16, bool>,
    /// How often the recall sent these an open, and when it last did.
    sent: BTreeMap<u16, (usize, Instant)>,
    /// Strips that an open can have reached, with linked partners, and when.
    reached: BTreeMap<u16, Instant>,
    /// Muted when they were last read, and the time of that answer.
    shut: BTreeMap<u16, Instant>,
    /// A link that the recall sets can copy a mute to these.
    copying: BTreeSet<u16>,
    /// Reports after this are no copies any more.
    copied: Option<Instant>,
    /// Linked partners of what the recall muted, and when that was.
    followed: BTreeMap<u16, Instant>,
    /// What an open on its way to the mixer reaches.
    leaving: Vec<Muted>,
    /// Somebody presses one of `leaving` and waits.
    hurried: bool,
    /// Strips that somebody muted and that a released mute group may open.
    held: Option<BTreeSet<u16>>,
}

impl State {
    fn stays(&self, which: Muted) -> bool {
        self.hands.contains(&which)
            || self.reported.contains(&which)
            || matches!(which, Muted::Strip(strip) if self.left.contains(&strip) || self.holds(strip))
    }

    /// The report of a copy can be handled after the copying ends.
    fn copies(&self, strip: u16, received: Instant) -> bool {
        self.copying.contains(&strip) && self.copied.is_none_or(|end| received <= end)
    }

    /// The recall muted the linked partner of this strip a moment ago.
    fn follows(&self, strip: u16, received: Instant) -> bool {
        self.followed
            .get(&strip)
            .is_some_and(|at| received.duration_since(*at) < COPIED)
    }

    fn by_hand(&self, which: Muted) -> bool {
        self.hands.contains(&which) || self.reported.contains(&which)
    }

    fn holds(&self, strip: u16) -> bool {
        self.held.as_ref().is_some_and(|held| held.contains(&strip))
    }

    fn hold(&mut self, which: Muted) {
        if let (Some(held), Muted::Strip(strip)) = (&mut self.held, which) {
            held.insert(strip);
        }
    }
}

/// What is known about the mutes during one recall.
#[derive(Default)]
pub(in crate::engine) struct Presses {
    state: std::sync::Mutex<State>,
    /// Held while an open is on its way to the mixer.
    opening: Mutex<()>,
    hurry: Notify,
    /// Faders that somebody moves.
    pub(super) levels: Arc<Levels>,
    /// The same for other numbers, by their name.
    numbers: std::sync::Mutex<BTreeMap<String, Arc<Levels>>>,
}

/// An open may leave as long as this is held.
pub(super) struct Turn<'a> {
    presses: &'a Presses,
    _opening: tokio::sync::MutexGuard<'a, ()>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.presses.state.lock().unwrap();
        state.leaving.clear();
        state.hurried = false;
    }
}

impl Turn<'_> {
    /// Do the write of this turn. When somebody presses one of its strips, a
    /// write that `may_stop` has a moment to finish. Then it is dropped, and
    /// with it the wait for an answer and every lock of the driver. `None`
    /// when that happened: it may have left before.
    pub(super) async fn run<T>(
        &self,
        write: impl std::future::Future<Output = T>,
        may_stop: bool,
    ) -> Option<T> {
        let pressed = async {
            loop {
                let hurry = self.presses.hurry.notified();
                tokio::pin!(hurry);
                hurry.as_mut().enable();
                let hurried = self.presses.state.lock().unwrap().hurried;
                if hurried && may_stop {
                    break;
                }
                hurry.await;
            }
            tokio::time::sleep(GRACE).await;
        };
        tokio::select! {
            biased;
            done = write => Some(done),
            () = pressed => None,
        }
    }
}

/// Whether a write to this mixer can be dropped at any point. On a stream it
/// could leave half a message behind, and there it does not wait for answers.
pub(super) fn sends_packets(driver: &dyn DynDriver) -> bool {
    driver.reports_can_get_lost() || !driver.reports_changes()
}

impl Presses {
    /// Somebody mutes or opens these now. An open that is already on its way
    /// goes first, so the command that follows this call has the last word.
    async fn pressed(&self, which: &[Muted], muted: bool) {
        let wait = {
            let mut state = self.state.lock().unwrap();
            for &one in which {
                if muted {
                    state.hands.insert(one);
                    state.hold(one);
                    continue;
                }
                state.hands.remove(&one);
                state.reported.remove(&one);
                if let Muted::Strip(strip) = one {
                    state.left.remove(&strip);
                    if let Some(held) = &mut state.held {
                        held.remove(&strip);
                    }
                }
            }
            let wait = which.iter().any(|one| state.leaving.contains(one));
            state.hurried |= wait;
            wait
        };
        if wait {
            self.hurry.notify_waiters();
            drop(self.opening.lock().await);
        }
    }

    /// The master of a mute group as the mixer had it when the recall began.
    /// What was known before can be old. See `look`.
    pub(super) fn group_starts(&self, group: u16, muted: bool) {
        let mut state = self.state.lock().unwrap();
        if muted {
            state.reported.remove(&Muted::Group(group));
        }
        state.groups.insert(group, !muted);
    }

    /// The mixer sent this mute. That can be a report of somebody's hand, or
    /// the answer to a read of this app, which may say nothing new. So only a
    /// strip that was open in an earlier answer was muted by somebody.
    /// `reports` when this mixer tells what hands do.
    fn reported(
        &self,
        which: Muted,
        muted: bool,
        (was_open, reports): (bool, bool),
        received: Instant,
    ) {
        let mut state = self.state.lock().unwrap();
        let strip = match which {
            Muted::Strip(strip) => strip,
            Muted::Group(group) => {
                let was_open = state.groups.get(&group).copied().unwrap_or(was_open);
                if !muted {
                    state.groups.insert(group, true);
                    state.reported.remove(&which);
                } else if was_open {
                    state.reported.insert(which);
                }
                return;
            }
        };
        if state.copies(strip, received) {
            return;
        }
        if muted && state.follows(strip, received) {
            state.shut.insert(strip, received);
            return;
        }
        let shut = state.shut.get(&strip).copied();
        if !muted {
            // An answer from before the last look says nothing new.
            if shut.is_none_or(|shut| received > shut) {
                state.shut.remove(&strip);
                state.left.remove(&strip);
                state.reported.remove(&which);
                state.open.insert(strip, received);
            }
            return;
        }
        if let Some(open) = state.open.get(&strip) {
            if received > *open {
                state.reported.insert(which);
                state.hold(which);
            }
        } else if let Some(sent) = state.reached.get(&strip) {
            // The open got lost, or somebody muted the strip right after it.
            // A mixer that does not tell is asked again, and the open may go
            // out once more. Otherwise the strip stays closed and is named.
            if reports && received > *sent {
                state.left.insert(strip);
                state.hold(which);
            }
        } else if shut.is_none() && was_open {
            state.reported.insert(which);
            state.hold(which);
        }
    }

    /// The mixer answered with this mute. One that was open before was muted
    /// by somebody: the recall only mutes what the scene has muted. One that
    /// was not seen open was muted already, whatever the clients still show.
    pub(in crate::engine) fn look(&self, strip: u16, muted: bool) {
        let mut state = self.state.lock().unwrap();
        if !muted {
            state.shut.remove(&strip);
            state.left.remove(&strip);
            state.reported.remove(&Muted::Strip(strip));
            state.open.insert(strip, Instant::now());
            return;
        }
        state.shut.insert(strip, Instant::now());
        if state.followed.contains_key(&strip) {
            // The two halves cannot differ. The recall names this one.
            return;
        }
        if state.open.contains_key(&strip) {
            state.reported.insert(Muted::Strip(strip));
            state.hold(Muted::Strip(strip));
        } else if !state.reached.contains_key(&strip) && !state.holds(strip) {
            state.reported.remove(&Muted::Strip(strip));
        }
    }

    /// The recall has set a link of these strips. A mute that shows up on one
    /// of them can be a copy, until `copied` ends that.
    pub(super) fn copies(&self, strips: impl Iterator<Item = u16>) {
        let mut state = self.state.lock().unwrap();
        if state.copied.take().is_some() {
            state.copying.clear();
        }
        for strip in strips {
            state.open.remove(&strip);
            state.reported.remove(&Muted::Strip(strip));
            state.copying.insert(strip);
        }
    }

    /// The recall mutes the linked partner of this strip now.
    pub(super) fn follow(&self, strip: u16) {
        let mut state = self.state.lock().unwrap();
        state.followed.insert(strip, Instant::now());
    }

    /// Whether what the mixer reports of this strip can come from a new link.
    pub(super) fn copying(&self, strip: u16, received: Instant) -> bool {
        self.state.lock().unwrap().copies(strip, received)
    }

    pub(super) fn copied(&self) {
        self.state
            .lock()
            .unwrap()
            .copied
            .get_or_insert_with(Instant::now);
    }

    /// Leave a muted strip closed that nobody is known to have muted.
    pub(super) fn leave(&self, strip: u16) {
        let mut state = self.state.lock().unwrap();
        if !state.stays(Muted::Strip(strip)) {
            state.left.insert(strip);
        }
    }

    /// Whether the recall must not open this strip.
    pub(super) fn stays(&self, strip: u16) -> bool {
        self.state.lock().unwrap().stays(Muted::Strip(strip))
    }

    /// Whether somebody muted this strip.
    pub(in crate::engine) fn by_hand(&self, strip: u16) -> bool {
        self.state.lock().unwrap().by_hand(Muted::Strip(strip))
    }

    /// Mute groups are released from now on. Returns the strips that somebody
    /// muted so far. Each that is still muted needs a `hold`. An attempt that
    /// failed before its groups were done has left its strips here.
    pub(super) fn begin_hold(&self) -> Vec<u16> {
        let mut state = self.state.lock().unwrap();
        state.held.get_or_insert_with(BTreeSet::new);
        let strips: BTreeSet<u16> = state
            .hands
            .iter()
            .chain(&state.reported)
            .filter_map(|which| match which {
                Muted::Strip(strip) => Some(*strip),
                Muted::Group(_) => None,
            })
            .collect();
        strips.into_iter().collect()
    }

    pub(super) fn hold(&self, strip: u16) {
        let mut state = self.state.lock().unwrap();
        if state.by_hand(Muted::Strip(strip)) {
            state.hold(Muted::Strip(strip));
        }
    }

    pub(super) fn held(&self) -> BTreeSet<u16> {
        self.state.lock().unwrap().held.clone().unwrap_or_default()
    }

    /// The groups are set. The held strips stay muted: the reports of what
    /// the groups opened say nothing about a hand.
    fn held_again(&self) {
        let mut state = self.state.lock().unwrap();
        for strip in state.held.take().unwrap_or_default() {
            // One that may only have missed its open still has to be named.
            if !state.left.contains(&strip) {
                state.reported.insert(Muted::Strip(strip));
            }
        }
    }

    /// Permission to mute a held strip again, unless somebody opened it.
    async fn turn_back(&self, strip: u16) -> Option<Turn<'_>> {
        let opening = self.opening.lock().await;
        let mut state = self.state.lock().unwrap();
        if !state.holds(strip) {
            return None;
        }
        state.leaving = vec![Muted::Strip(strip)];
        state.hurried = false;
        drop(state);
        Some(Turn {
            presses: self,
            _opening: opening,
        })
    }

    /// Whether this strip is still closed, as far as anybody knows.
    pub(super) fn shut(&self, strip: u16) -> bool {
        let state = self.state.lock().unwrap();
        state.shut.contains_key(&strip) || state.stays(Muted::Strip(strip))
    }

    /// Permission to open all of these, unless one has to stay muted.
    pub(super) async fn turn(&self, which: &[Muted]) -> Option<Turn<'_>> {
        let opening = self.opening.lock().await;
        let mut state = self.state.lock().unwrap();
        if which.iter().any(|&one| state.stays(one)) {
            return None;
        }
        for one in which {
            // After the open, what the clients show is the newer knowledge.
            if let Muted::Group(group) = one {
                state.groups.remove(group);
            }
        }
        state.leaving = which.to_vec();
        state.hurried = false;
        drop(state);
        Some(Turn {
            presses: self,
            _opening: opening,
        })
    }

    /// Note an open of this strip, which also reaches `strips`. The first may
    /// always leave. Another one only makes up for a lost one: the strip was
    /// never seen open, and it was read muted shortly after the last open.
    fn sends(&self, strip: u16, strips: &BTreeSet<u16>) -> bool {
        let mut state = self.state.lock().unwrap();
        let mut opens = 0;
        if let Some(&(before, last)) = state.sent.get(&strip) {
            let read = state.shut.get(&strip);
            let lost = read.is_some_and(|read| read.duration_since(last) <= LOST);
            if before >= OPENS || !lost || state.open.contains_key(&strip) {
                return false;
            }
            opens = before;
        }
        let now = Instant::now();
        state.sent.insert(strip, (opens + 1, now));
        state.reached.extend(strips.iter().map(|strip| (*strip, now)));
        state.shut.remove(&strip);
        true
    }

    /// The last open of this strip was refused before it left.
    fn unsent(&self, strip: u16, strips: &BTreeSet<u16>) {
        let mut state = self.state.lock().unwrap();
        let sent = state.sent.remove(&strip);
        if let Some((opens @ 2.., last)) = sent {
            state.sent.insert(strip, (opens - 1, last));
        } else {
            state.reached.retain(|strip, _| !strips.contains(strip));
        }
        state.shut.insert(strip, Instant::now());
    }

    /// Open one strip with `open`, which also reaches `members`. False when
    /// it stays muted. See `sends` for an open that got lost.
    pub(in crate::engine) async fn open_once(
        &self,
        driver: &dyn DynDriver,
        strip: StripId,
        members: &[StripId],
        open: impl std::future::Future<Output = anyhow::Result<()>>,
    ) -> anyhow::Result<bool> {
        let mut reached: BTreeSet<u16> = members.iter().map(|member| member.0).collect();
        reached.insert(strip.0);
        let which: Vec<_> = reached.iter().copied().map(Muted::Strip).collect();
        let turn = self.turn(&which).await;
        let Some(turn) = turn.filter(|_| self.sends(strip.0, &reached)) else {
            self.leave(strip.0);
            return Ok(false);
        };
        let sent = turn.run(open, sends_packets(driver)).await;
        if matches!(&sent, Some(Err(error)) if !may_have_left(error)) {
            self.unsent(strip.0, &reached);
        }
        drop(turn);
        // Somebody pressed it meanwhile, and that comes after this.
        sent.map_or(Ok(false), |sent| sent.map(|()| true))
    }

    fn hands_on(&self, param: &str) -> Arc<Levels> {
        if param == "fader" {
            return self.levels.clone();
        }
        let mut numbers = self.numbers.lock().unwrap();
        numbers.entry(param.to_string()).or_default().clone()
    }

    /// Whether somebody moved this number of one of these strips.
    pub(in crate::engine) fn moved(&self, param: &str, strips: &[u16]) -> bool {
        let hands = self.hands_on(param);
        strips.iter().any(|strip| hands.taken(*strip))
    }

    /// Set a number of one strip with `set`, which also reaches `members`.
    /// False when somebody moved it, and then nothing leaves.
    pub(in crate::engine) async fn set_unless_moved(
        &self,
        param: &str,
        strip: StripId,
        members: &[u16],
        value: f32,
        set: impl std::future::Future<Output = anyhow::Result<()>>,
    ) -> anyhow::Result<bool> {
        if self.moved(param, members) {
            return Ok(false);
        }
        let hands = self.hands_on(param);
        let Some(_turn) = hands.turn(strip.0, value).await else {
            return Ok(false);
        };
        set.await.map(|()| true)
    }
}

fn unmuted(strip: u16, why: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "snapshot recall incomplete: strip {} was muted during the recall, a mute group opened it, and it could not be muted again: {why}; mixer may be partly changed",
        usize::from(strip) + 1
    )
}

/// Whether a write that failed can have reached the mixer.
fn may_have_left(error: &anyhow::Error) -> bool {
    is_timeout_error(error) || format!("{error:#}").contains("readback")
}

impl ScopedSceneFade<'_> {
    /// Send the open of one strip, which also reaches `members`. False when
    /// it stays muted. See `Presses::sends` for an open that got lost.
    pub(super) async fn send_open(
        &self,
        strip: StripId,
        members: &[StripId],
    ) -> anyhow::Result<bool> {
        let open = self.write(strip, "mute", ParamValue::Bool(false));
        let driver = self.driver.as_ref();
        self.presses.open_once(driver, strip, members, open).await
    }

    /// The strips that the scene opens and that are closed now, or may be. Only
    /// for a mixer whose surface is not checked one by one.
    pub(super) async fn waiting(
        &self,
        strips: &[(&StoredStrip, u16)],
    ) -> anyhow::Result<BTreeSet<u16>> {
        if !self.recall_mutes {
            return Ok(BTreeSet::new());
        }
        (self.check)()?;
        let looks = strips
            .iter()
            .filter(|(saved, _)| !saved.mute)
            .map(|&(_, index)| async move {
                let muted = match self.before.get(&index) {
                    Some((_, muted)) => Some(*muted),
                    None => self.look_now(index).await,
                };
                (muted != Some(false)).then_some(index)
            });
        let closed = futures::future::join_all(looks).await;
        Ok(closed.into_iter().flatten().collect())
    }

    async fn look_now(&self, strip: u16) -> Option<bool> {
        let muted = self.driver.get_mute(StripId(strip)).await.ok()?;
        self.presses.look(strip, muted);
        Some(muted)
    }

    /// Open the strips that waited until everything else of the scene is set:
    /// nobody may hear them with the old settings. Each is only opened when it
    /// is still muted. A mixer that reports no changes is asked right after the
    /// open, and a lost open goes out again.
    ///
    /// `main` is the main strip and its level, which a scene can hold twice.
    pub(super) async fn open_last(
        &self,
        strips: &[(&StoredStrip, u16)],
        waiting: &BTreeSet<u16>,
        want_fader: bool,
        main: Option<(u16, f32)>,
    ) -> anyhow::Result<()> {
        if waiting.is_empty() {
            return Ok(());
        }
        let halves = self.halves_of_closed(strips).await;
        for &index in &halves {
            self.presses.leave(index);
        }
        let opens: Vec<(u16, Option<f32>)> = strips
            .iter()
            .filter(|(_, index)| waiting.contains(index) && !halves.contains(index))
            .map(|(saved, index)| {
                let level = match main {
                    Some((main, level)) if main == *index => Some(level),
                    _ => want_fader.then_some(saved.fader),
                };
                (*index, level)
            })
            .collect();
        for group in opens.chunks(OPEN_AT_ONCE) {
            (self.check)()?;
            let opened = group
                .iter()
                .map(|&(index, target)| self.open_one(index, target));
            futures::future::try_join_all(opened).await?;
        }
        if !self.driver.reports_changes() {
            let sent: Vec<_> = opens
                .iter()
                .map(|(index, _)| (*index, None, Some(false)))
                .collect();
            self.confirm_sent(&sent).await?;
        }
        Ok(())
    }

    /// Strips of the scene whose open would open their linked other half too,
    /// although that one is to stay muted. The two cannot differ, so both stay
    /// closed and the recall names these. An answer that is missing counts as
    /// linked.
    async fn halves_of_closed(&self, strips: &[(&StoredStrip, u16)]) -> BTreeSet<u16> {
        let wanted: BTreeMap<u16, bool> = strips
            .iter()
            .map(|(saved, index)| (*index, saved.mute))
            .collect();
        let mut looks = Vec::new();
        for [left, right] in self.driver.stereo_pairs() {
            for (index, other) in [(left, right), (right, left)] {
                let known = wanted.get(&other).copied();
                // One that is open already gets no open.
                let open = self.before.get(&index).is_some_and(|(_, muted)| !muted);
                if open || wanted.get(&index) != Some(&false) || known == Some(false) {
                    continue;
                }
                looks.push(async move {
                    // One outside the recall stays as it is.
                    let closed = known.is_some()
                        || self.driver.get_mute(StripId(other)).await.unwrap_or(true);
                    let linked = closed
                        && self
                            .driver
                            .mute_members(StripId(index))
                            .await
                            .map_or(true, |members| members.contains(&StripId(other)));
                    linked.then_some(index)
                });
            }
        }
        futures::future::join_all(looks)
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    /// The fade has set the level. A strip that is louder than that must not be
    /// heard, unless a hand put it there.
    async fn open_one(&self, index: u16, target: Option<f32>) -> anyhow::Result<()> {
        let strip = StripId(index);
        if self.look_now(index).await == Some(false) {
            return Ok(());
        }
        if let Some(target) = target.filter(|_| !self.by_hand(index)) {
            let level = self.driver.get_fader(strip).await.ok();
            if level.is_none_or(|level| level > target + ROUNDED)
                && !self.lower(strip, level, target).await?
            {
                self.presses.leave(index);
                return Ok(());
            }
        }
        while self.send_open(strip, &[]).await? {
            if self.driver.reports_changes() {
                break;
            }
            match self.settles(strip, false).await {
                Ok(true) => break,
                Ok(false) => {}
                // Nothing is known. `confirm_sent` looks again.
                Err(error) if is_timeout_error(&error) => break,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Bring a closed strip down to this level. False when the mixer does not
    /// confirm it, or when somebody moves the fader up meanwhile.
    async fn lower(&self, strip: StripId, from: Option<f32>, to: f32) -> anyhow::Result<bool> {
        for _ in 0..OPENS {
            self.write(strip, "fader", ParamValue::Float(to)).await?;
            for wait in [0, 20] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                (self.check)()?;
                match self.driver.get_fader(strip).await {
                    Ok(level) if level <= to + ROUNDED => return Ok(true),
                    Ok(level) if from.is_some_and(|from| level > from + ROUNDED) => {
                        return Ok(false)
                    }
                    Ok(_) => {}
                    Err(error) if is_timeout_error(&error) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(false)
    }
}

impl Engine {
    /// A released mute group can open its members. Mute those again that
    /// somebody muted during the recall, once, and read them back.
    pub(super) async fn mute_held_again(
        &self,
        drv: &dyn DynDriver,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
        out: &mut Vec<Event>,
    ) -> anyhow::Result<()> {
        let presses = self.recall_presses();
        let mut done = BTreeSet::new();
        for wait in [0, 20, 100] {
            if presses.held().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let left: Vec<u16> = presses.held().difference(&done).copied().collect();
            for index in left {
                check(&[])?;
                let strip = StripId(index);
                if drv.get_mute(strip).await? {
                    continue;
                }
                done.insert(index);
                let Some(turn) = presses.turn_back(index).await else {
                    continue;
                };
                let context = BTreeMap::new();
                let mute = ParamValue::Bool(true);
                let write = drv.set_param_guarded_checked(strip, "mute", mute, &context, check);
                let written = turn.run(write, sends_packets(drv)).await;
                drop(turn);
                // Somebody pressed it meanwhile, and that comes after this.
                let Some(written) = written else { continue };
                written.map_err(|error| unmuted(index, &error.to_string()))?;
                let mut muted = false;
                for wait in [0, 20, 100] {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    muted = drv.get_mute(strip).await?;
                    if muted || !presses.held().contains(&index) {
                        break;
                    }
                }
                if !presses.held().contains(&index) {
                    continue;
                }
                anyhow::ensure!(muted, unmuted(index, "the mixer did not confirm it"));
                self.evict_param_unless_fresh(strip, "mute", Instant::now());
                out.push(Event::Param {
                    ch: index,
                    field: "mute".into(),
                    value: json!(true),
                    by: None,
                    key: self.active_strip_key(index),
                    authority: Some("verified".into()),
                });
            }
        }
        presses.held_again();
        Ok(())
    }

    /// A recall begins. Mutes pressed from now on win over its scene.
    pub(in crate::engine) fn begin_presses(&self) {
        *self.presses.lock().unwrap() = Some(Arc::default());
    }

    pub(in crate::engine) fn recall_presses(&self) -> Arc<Presses> {
        self.presses
            .lock()
            .unwrap()
            .get_or_insert_with(Arc::default)
            .clone()
    }

    pub(super) fn pressed_during_recall(&self) -> Option<Arc<Presses>> {
        self.presses.lock().unwrap().clone()
    }

    /// Somebody mutes or opens these strips now. Call this before the write.
    pub(in crate::engine) async fn press_mutes(&self, strips: &[StripId], muted: bool) {
        if let Some(presses) = self.pressed_during_recall() {
            let which: Vec<_> = strips.iter().map(|strip| Muted::Strip(strip.0)).collect();
            presses.pressed(&which, muted).await;
        }
    }

    /// Somebody sets this number of these strips now, such as a send level.
    /// Call this before the write. `take_levels` does it for a fader.
    pub(in crate::engine) async fn take_number(&self, strips: &[StripId], param: &str) {
        if self.registry(&self.active_driver()).find(param).is_none() {
            return;
        }
        if let Some(presses) = self.pressed_during_recall() {
            presses.hands_on(param).take(strips).await;
        }
    }

    /// The same for a master that has its own command.
    pub(in crate::engine) async fn press_master(&self, ch: u16, param: &str, muted: bool) {
        if self.pressed_during_recall().is_none() {
            return;
        }
        let Some(strip) = self.master_strip(ch, param).map(StripId) else {
            return;
        };
        self.press_mutes(&[strip], muted).await;
        if let Ok(members) = self.active_drv().control_members(strip, "mute").await {
            self.press_mutes(&members, muted).await;
        }
    }

    pub(in crate::engine) async fn press_group(&self, group: u16, muted: bool) {
        if let Some(presses) = self.pressed_during_recall() {
            presses.pressed(&[Muted::Group(group)], muted).await;
        }
    }

    /// The mixer reported a value. `asked` is the time of the question. Call
    /// this before the value goes into the cache.
    pub(in crate::engine) fn note_mute_report(
        &self,
        ch: u16,
        param: &str,
        value: &ParamValue,
        received: Instant,
        asked: Option<Instant>,
    ) {
        let group = param == "_mute_group";
        if asked.is_some() || !(group || param.ends_with("mute")) {
            return;
        }
        let ParamValue::Bool(muted) = value else {
            return;
        };
        let Some(presses) = self.pressed_during_recall() else {
            return;
        };
        let which = if group {
            Some(Muted::Group(ch))
        } else {
            self.master_strip(ch, param).map(Muted::Strip)
        };
        let was_open = self
            .param_cache
            .read()
            .unwrap()
            .get(&ch)
            .and_then(|values| values.get(param))
            .and_then(Value::as_bool)
            == Some(false);
        if let Some(which) = which {
            let reports = self.active_drv().reports_changes();
            presses.reported(which, *muted, (was_open, reports), received);
        }
    }
}
