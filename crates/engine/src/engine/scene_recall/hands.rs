//! Faders that somebody moves while a scene is recalled. Such a fader stays
//! where the hand puts it, and the recall sets the others.
use super::*;

/// How long a report of an own step can take. The hand needs less than this
/// to leave the way again.
const REMEMBERED: Duration = Duration::from_secs(2);
/// How long the report of the last step can still come after a hand.
const CROSSED: Duration = Duration::from_millis(300);
/// A mixer rounds a level to its own steps.
pub(super) const SAME: f32 = 0.002;
/// After its last report, a hand rests.
pub(super) const RESTS: Duration = Duration::from_millis(200);

pub(super) fn same(a: f32, b: f32) -> bool {
    (a - b).abs() <= SAME
}

/// What a recall sent to one fader, and whether somebody has it.
#[derive(Default)]
pub(super) struct Hand {
    sent: VecDeque<(Instant, f32)>,
    taken: Option<Taken>,
}

struct Taken {
    /// Where the mixer last reported the fader.
    seen: Option<f32>,
    at: Instant,
    settled: bool,
}

impl Hand {
    pub(super) fn from(start: f32) -> Self {
        Self {
            sent: [(Instant::now(), start)].into(),
            taken: None,
        }
    }

    pub(super) fn taken(&self) -> bool {
        self.taken.is_some()
    }

    pub(super) fn take(&mut self, seen: Option<f32>) {
        if self.taken.is_none() {
            self.taken = Some(Taken {
                seen,
                at: Instant::now(),
                settled: seen.is_none(),
            });
        }
    }

    /// Note a step that goes out now, unless the fader was taken.
    pub(super) fn sends(&mut self, value: f32) -> bool {
        if self.taken.is_some() {
            return false;
        }
        let now = Instant::now();
        while self.sent.len() > 1 && now.duration_since(self.sent[0].0) > REMEMBERED {
            self.sent.pop_front();
        }
        self.sent.push_back((now, value));
        true
    }

    /// Whether a report of this level is that of an own step.
    pub(super) fn sent(&self, value: f32) -> bool {
        let taken = self.taken.is_some();
        self.sent
            .iter()
            .any(|(at, step)| same(*step, value) && (!taken || at.elapsed() < CROSSED))
    }

    /// A hand moved the fader here.
    pub(super) fn moved(&mut self, value: f32) {
        // Nothing crossed a hand that this engine moves the fader for.
        if self
            .taken
            .as_ref()
            .is_some_and(|taken| taken.seen.is_none())
        {
            return;
        }
        self.taken = Some(Taken {
            seen: Some(value),
            at: Instant::now(),
            settled: false,
        });
    }

    /// Where a hand left the fader a moment ago, once.
    pub(super) fn rests(&mut self) -> Option<f32> {
        let taken = self.taken.as_mut()?;
        if taken.settled || taken.at.elapsed() < RESTS {
            return None;
        }
        taken.settled = true;
        taken.seen
    }

    pub(super) fn last_sent(&self) -> Option<f32> {
        self.sent.back().map(|(_, step)| *step)
    }
}

/// The faders of one recall.
pub(in crate::engine) struct Levels {
    faders: std::sync::Mutex<BTreeMap<u16, Fader>>,
    /// Shared by the levels on their way to the mixer.
    leaving: tokio::sync::RwLock<()>,
    began: Instant,
    /// The mixer reports what a hand does, and not all of it is an echo.
    follows: AtomicBool,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            faders: Default::default(),
            leaving: Default::default(),
            began: Instant::now(),
            follows: AtomicBool::new(false),
        }
    }
}

#[derive(Default)]
struct Fader {
    hand: Hand,
    leaving: usize,
}

/// A level may leave as long as this is held.
pub(super) struct LevelTurn<'a> {
    levels: &'a Levels,
    strip: u16,
    _leaving: tokio::sync::RwLockReadGuard<'a, ()>,
}

impl Drop for LevelTurn<'_> {
    fn drop(&mut self) {
        if let Some(fader) = self.levels.faders.lock().unwrap().get_mut(&self.strip) {
            fader.leaving -= 1;
        }
    }
}

impl Levels {
    /// Whether a level that the mixer reports from now on can be a hand's.
    pub(super) fn follow(&self, follows: bool) {
        self.follows.store(follows, Ordering::Release);
    }

    pub(super) fn taken(&self, strip: u16) -> bool {
        let faders = self.faders.lock().unwrap();
        faders.get(&strip).is_some_and(|fader| fader.hand.taken())
    }

    /// Permission to send this level, unless somebody has the fader.
    pub(super) async fn turn(&self, strip: u16, value: f32) -> Option<LevelTurn<'_>> {
        let leaving = self.leaving.read().await;
        let mut faders = self.faders.lock().unwrap();
        let fader = faders.entry(strip).or_default();
        if !fader.hand.sends(value) {
            return None;
        }
        fader.leaving += 1;
        drop(faders);
        Some(LevelTurn {
            levels: self,
            strip,
            _leaving: leaving,
        })
    }

    /// Somebody moves these with this app. A level that is already on its way
    /// goes first, so the command that follows this call has the last word.
    pub(super) async fn take(&self, strips: &[StripId]) {
        let wait = {
            let mut faders = self.faders.lock().unwrap();
            let mut wait = false;
            for strip in strips {
                let fader = faders.entry(strip.0).or_default();
                fader.hand.take(None);
                wait |= fader.leaving > 0;
            }
            wait
        };
        if wait {
            drop(self.leaving.write().await);
        }
    }

    /// The mixer reported this level of a strip. A linked `partner` moves with
    /// it, and `peers` are strips whose steps it may repeat.
    fn reported(&self, strip: u16, partner: Option<u16>, peers: &[u16], value: f32, at: Instant) {
        if !self.follows.load(Ordering::Acquire) || at < self.began {
            return;
        }
        let mut faders = self.faders.lock().unwrap();
        let own = |strip: &u16| {
            faders
                .get(strip)
                .is_some_and(|fader| fader.hand.sent(value))
        };
        if own(&strip) || peers.iter().any(own) {
            return;
        }
        for strip in [Some(strip), partner].into_iter().flatten() {
            faders.entry(strip).or_default().hand.moved(value);
        }
    }

    /// Whether a hand that the mixer reported has not been looked after.
    fn restless(&self) -> bool {
        let faders = self.faders.lock().unwrap();
        faders.values().any(|fader| {
            let taken = fader.hand.taken.as_ref();
            taken.is_some_and(|taken| !taken.settled)
        })
    }

    /// Where hands left faders that this recall had moved before.
    fn rest(&self) -> Vec<(u16, f32, f32)> {
        let mut faders = self.faders.lock().unwrap();
        faders
            .iter_mut()
            .filter_map(|(strip, fader)| {
                Some((*strip, fader.hand.rests()?, fader.hand.last_sent()?))
            })
            .collect()
    }
}

impl ScopedSceneFade<'_> {
    /// A step that crossed the hand on its way to the mixer may have moved the
    /// fader once more. Put it back where the hand left it.
    pub(super) async fn leave_to_hands(&self) -> anyhow::Result<()> {
        let levels = &self.presses.levels;
        if !self.positions.is_empty() || !levels.restless() {
            return Ok(());
        }
        tokio::time::sleep(RESTS).await;
        for (index, seen, sent) in levels.rest() {
            (self.check)()?;
            let strip = StripId(index);
            let Ok(now) = self.driver.get_fader(strip).await else {
                continue;
            };
            if same(now, seen) || !same(now, sent) {
                continue;
            }
            (self.check)()?;
            let value = ParamValue::Float(seen);
            let put_back = if self.checked_buses.contains(&index) {
                let context = BTreeMap::new();
                let check = |_: &[StripId]| (self.check)();
                self.driver
                    .set_param_guarded_checked(strip, "fader", value, &context, &check)
                    .await
            } else {
                self.driver.set_fader(strip, seen).await
            };
            if let Err(error) = put_back {
                openfader_core::diagnostic!("level of strip {index} not put back: {error}");
            }
        }
        Ok(())
    }
}

impl Engine {
    /// The other half of a linked pair, as the mixer last reported the link.
    pub(super) fn linked_partner(&self, strip: u16) -> Option<u16> {
        let partner = self.stereo_partner(strip)?;
        let cache = self.param_cache.read().unwrap();
        [strip, partner]
            .iter()
            .any(|half| {
                let link = cache.get(half).and_then(|values| values.get("link"));
                link.and_then(Value::as_bool) == Some(true)
            })
            .then_some(partner)
    }

    fn stereo_partner(&self, strip: u16) -> Option<u16> {
        self.active_drv()
            .stereo_pairs()
            .into_iter()
            .find(|pair| pair.contains(&strip))
            .map(|[left, right]| if left == strip { right } else { left })
    }

    /// The mixer reported a level by itself. Call this before the value goes
    /// into the cache: the same level once more is no hand.
    pub(super) fn note_hand(
        &self,
        (ch, param): (u16, &str),
        strip: u16,
        value: f32,
        received: Instant,
    ) {
        let Some(presses) = self.pressed_during_recall() else {
            return;
        };
        if presses.copying(strip, received) {
            return;
        }
        let known = {
            let cache = self.param_cache.read().unwrap();
            let known = cache.get(&ch).and_then(|values| values.get(param));
            known.and_then(Value::as_f64)
        };
        if known.is_none_or(|known| same(known as f32, value)) {
            return;
        }
        let peers: Vec<u16> = self.stereo_partner(strip).into_iter().collect();
        let partner = self.linked_partner(strip);
        let levels = &presses.levels;
        levels.reported(strip, partner, &peers, value, received);
    }
}
