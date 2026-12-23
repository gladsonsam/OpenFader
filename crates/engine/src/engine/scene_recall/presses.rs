//! Mutes that somebody presses while a scene is recalled. Such a mute wins on
//! its channel: the recall leaves it closed and opens the others. A mute that
//! may have been pressed is treated the same, and the channel is named.
use super::*;
use std::collections::BTreeSet;

/// How long an open that is on its way holds up a mute that somebody presses.
const GRACE: Duration = Duration::from_millis(50);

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
    /// Seen open since the recall began.
    open: BTreeSet<u16>,
    /// The recall has sent these an open. It never sends a second one.
    sent: BTreeSet<u16>,
    /// Strips that an open can have reached, with linked partners.
    reached: BTreeSet<u16>,
    /// Muted when they were last read.
    shut: BTreeSet<u16>,
    /// A link that the recall sets can copy a mute to these.
    copying: BTreeSet<u16>,
    /// Reports after this are no copies any more.
    copied: Option<Instant>,
    /// What an open on its way to the mixer reaches.
    leaving: Vec<Muted>,
    /// Somebody presses one of `leaving` and waits.
    hurried: bool,
}

impl State {
    fn stays(&self, which: Muted) -> bool {
        self.hands.contains(&which)
            || self.reported.contains(&which)
            || matches!(which, Muted::Strip(strip) if self.left.contains(&strip))
    }
}

/// What is known about the mutes during one recall.
#[derive(Default)]
pub(in crate::engine) struct Presses {
    state: std::sync::Mutex<State>,
    /// Held while an open is on its way to the mixer.
    opening: Mutex<()>,
    hurry: Notify,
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
                    continue;
                }
                state.hands.remove(&one);
                state.reported.remove(&one);
                if let Muted::Strip(strip) = one {
                    state.left.remove(&strip);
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

    /// The mixer reported a mute without being asked. It does not report the
    /// writes of this app, so one that was open was muted by somebody.
    fn reported(&self, which: Muted, muted: bool, was_open: bool, received: Instant) {
        let mut state = self.state.lock().unwrap();
        if let Muted::Strip(strip) = which {
            // The report of a copy can be handled after its end.
            let copying = state.copied.is_none_or(|end| received <= end);
            if copying && state.copying.contains(&strip) {
                return;
            }
            let known = state.open.contains(&strip) || state.reached.contains(&strip);
            if muted && (known || was_open) {
                state.reported.insert(which);
            } else if !muted {
                state.open.insert(strip);
                state.reported.remove(&which);
            }
        } else if muted && was_open {
            state.reported.insert(which);
        } else if !muted {
            state.reported.remove(&which);
        }
    }

    /// The mixer answered with this mute. One that was open before was muted
    /// by somebody: the recall only mutes what the scene has muted.
    pub(super) fn look(&self, strip: u16, muted: bool) {
        let mut state = self.state.lock().unwrap();
        if !muted {
            state.shut.remove(&strip);
            state.left.remove(&strip);
            state.reported.remove(&Muted::Strip(strip));
            state.open.insert(strip);
            return;
        }
        state.shut.insert(strip);
        if state.open.contains(&strip) {
            state.reported.insert(Muted::Strip(strip));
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
    pub(super) fn by_hand(&self, strip: u16) -> bool {
        let state = self.state.lock().unwrap();
        let which = Muted::Strip(strip);
        state.hands.contains(&which) || state.reported.contains(&which)
    }

    /// Whether this strip is still closed, as far as anybody knows.
    pub(super) fn shut(&self, strip: u16) -> bool {
        let state = self.state.lock().unwrap();
        state.shut.contains(&strip) || state.stays(Muted::Strip(strip))
    }

    /// Permission to open all of these, unless one has to stay muted.
    pub(super) async fn turn(&self, which: &[Muted]) -> Option<Turn<'_>> {
        let opening = self.opening.lock().await;
        let mut state = self.state.lock().unwrap();
        if which.iter().any(|&one| state.stays(one)) {
            return None;
        }
        state.leaving = which.to_vec();
        state.hurried = false;
        drop(state);
        Some(Turn {
            presses: self,
            _opening: opening,
        })
    }

    /// Note the one open that this strip gets, which also reaches `strips`.
    /// False when it had one.
    fn sends(&self, strip: u16, strips: &BTreeSet<u16>) -> bool {
        let mut state = self.state.lock().unwrap();
        let first = state.sent.insert(strip);
        if first {
            state.reached.extend(strips);
            state.shut.remove(&strip);
        }
        first
    }

    fn unsent(&self, strip: u16) {
        let mut state = self.state.lock().unwrap();
        state.sent.remove(&strip);
        state.shut.insert(strip);
    }
}

/// Whether a write that failed can have reached the mixer.
fn may_have_left(error: &anyhow::Error) -> bool {
    is_timeout_error(error) || format!("{error:#}").contains("readback")
}

impl ScopedSceneFade<'_> {
    /// Send the open of one strip, which also reaches `members`. False when
    /// it stays muted. An open is never sent twice: after the first one, a
    /// muted strip can be a lost packet or the hand of somebody.
    pub(super) async fn send_open(
        &self,
        strip: StripId,
        members: &[StripId],
    ) -> anyhow::Result<bool> {
        let mut reached: BTreeSet<u16> = members.iter().map(|member| member.0).collect();
        reached.insert(strip.0);
        let which: Vec<_> = reached.iter().copied().map(Muted::Strip).collect();
        let turn = self.presses.turn(&which).await;
        let Some(turn) = turn.filter(|_| self.presses.sends(strip.0, &reached)) else {
            self.presses.leave(strip.0);
            return Ok(false);
        };
        let open = self.write(strip, "mute", ParamValue::Bool(false));
        let sent = turn.run(open, sends_packets(self.driver.as_ref())).await;
        if matches!(&sent, Some(Err(error)) if !may_have_left(error)) {
            self.presses.unsent(strip.0);
        }
        drop(turn);
        // Somebody pressed it meanwhile, and that comes after this.
        sent.map_or(Ok(false), |sent| sent.map(|()| true))
    }

    /// Open the strips of a mixer whose surface is not checked one by one.
    /// Each is only opened when it is muted, and then read once.
    pub(super) async fn open_first(&self, strips: &[(&StoredStrip, u16)]) -> anyhow::Result<()> {
        if !self.recall_mutes {
            return Ok(());
        }
        let mut opened = Vec::new();
        for (_, index) in strips.iter().filter(|(saved, _)| !saved.mute) {
            (self.check)()?;
            let muted = match self.before.get(index) {
                Some((_, muted)) => Some(*muted),
                None => {
                    let muted = self.driver.get_mute(StripId(*index)).await.ok();
                    if let Some(muted) = muted {
                        self.presses.look(*index, muted);
                    }
                    muted
                }
            };
            if muted != Some(false) && self.send_open(StripId(*index), &[]).await? {
                opened.push(*index);
            }
        }
        if !self.driver.reports_changes() && !opened.is_empty() {
            // Seen open now, a later mute is somebody's. A lost answer only
            // leaves that open.
            let _ = self.levels(opened.into_iter()).await;
            (self.check)()?;
        }
        Ok(())
    }
}

impl Engine {
    /// A recall begins. Mutes pressed from now on win over its scene.
    pub(in crate::engine) fn begin_presses(&self) {
        *self.presses.lock().unwrap() = Some(Arc::default());
    }

    pub(super) fn recall_presses(&self) -> Arc<Presses> {
        self.presses
            .lock()
            .unwrap()
            .get_or_insert_with(Arc::default)
            .clone()
    }

    fn pressed_during_recall(&self) -> Option<Arc<Presses>> {
        self.presses.lock().unwrap().clone()
    }

    /// Somebody mutes or opens these strips now. Call this before the write.
    pub(in crate::engine) async fn press_mutes(&self, strips: &[StripId], muted: bool) {
        if let Some(presses) = self.pressed_during_recall() {
            let which: Vec<_> = strips.iter().map(|strip| Muted::Strip(strip.0)).collect();
            presses.pressed(&which, muted).await;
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
            presses.reported(which, *muted, was_open, received);
        }
    }
}
