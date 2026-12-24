//! A live edit must not reach the mixer long after it was made.
//!
//! Each session notes when the mixer leaves a request unanswered. An edit runs
//! in an [`EditWindow`]. Its writes are refused once the mixer was silent for
//! [`EDIT_LIMIT`] during the life of the edit.
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest silence after which an edit may still be sent.
pub const EDIT_LIMIT: Duration = Duration::from_secs(1);

/// The silence after which a TCP connection that still holds an edit is cut.
/// After a gap, lost data is sent again 0.2, 0.6, 1.4 and 3 s after it first
/// left, so a connection that survives a gap of 2 s is heard only after 3 s.
pub(crate) const CUT_LIMIT: Duration = Duration::from_millis(3500);

/// Longer than the pause between two packets of a mixer that is heard.
const PAUSE: Duration = Duration::from_millis(150);

/// When the mixer did not answer.
#[derive(Default)]
pub struct Silence(Mutex<Gaps>);

#[derive(Default)]
struct Gaps {
    waiting: Option<Instant>,
    ended: Option<Instant>,
    heard: Option<Instant>,
    pause: Option<(Instant, Instant)>,
}

impl Silence {
    /// A request that needs an answer leaves now.
    pub(crate) fn asked(&self) {
        self.0
            .lock()
            .unwrap()
            .waiting
            .get_or_insert_with(Instant::now);
    }

    /// True when this packet ends a silence.
    pub(crate) fn heard(&self) -> bool {
        let now = Instant::now();
        let mut gaps = self.0.lock().unwrap();
        if let Some(before) = gaps.heard.replace(now) {
            if now - before >= PAUSE {
                gaps.pause = Some((before, now));
            }
        }
        let ended = gaps.waiting.take().is_some_and(|at| now - at >= EDIT_LIMIT);
        if ended {
            gaps.ended = Some(now);
        }
        ended
    }

    /// How long the oldest request has waited without any packet since.
    pub fn silent_for(&self) -> Duration {
        let waiting = self.0.lock().unwrap().waiting;
        waiting.map_or(Duration::ZERO, |at| at.elapsed())
    }

    /// Whether the mixer was heard all the time since then, so that nothing it
    /// reported can have been missed in a gap.
    pub fn unbroken_since(&self, at: Instant) -> bool {
        let gaps = self.0.lock().unwrap();
        gaps.heard.is_some_and(|heard| heard.elapsed() < PAUSE)
            && gaps.pause.is_none_or(|(from, _)| from < at)
    }

    /// Ends when no packet came for the limit after a request.
    pub(crate) async fn lasted(&self, limit: Duration) {
        loop {
            let left = limit.saturating_sub(self.silent_for());
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left).await;
        }
    }

    /// Whether a silence that goes on now reaches the limit.
    pub(crate) async fn reaches(&self, limit: Duration) -> bool {
        loop {
            let silent = self.silent_for();
            if silent.is_zero() || silent >= limit {
                return !silent.is_zero();
            }
            tokio::time::sleep((limit - silent).min(PAUSE)).await;
        }
    }

    fn since(&self, made: Instant) -> bool {
        let gaps = self.0.lock().unwrap();
        gaps.ended.is_some_and(|at| at >= made)
            || gaps.waiting.is_some_and(|at| at.elapsed() >= EDIT_LIMIT)
    }

    fn paused_since(&self, made: Instant) -> bool {
        let gaps = self.0.lock().unwrap();
        gaps.pause.is_some_and(|(_, to)| to >= made)
    }

    /// Whether the mixer was not heard around that moment.
    fn around(&self, at: Instant) -> bool {
        let gaps = self.0.lock().unwrap();
        gaps.pause.is_some_and(|(from, to)| from <= at && at <= to)
            || gaps
                .heard
                .is_none_or(|heard| heard <= at && heard.elapsed() >= PAUSE)
    }
}

#[derive(Default)]
struct Progress {
    silence: Option<Arc<Silence>>,
    /// The last write that left.
    wrote: Option<Instant>,
}

/// One live edit, from the moment it was made.
#[derive(Clone)]
pub struct EditWindow {
    made: Instant,
    progress: Arc<Mutex<Progress>>,
    refused: Arc<AtomicBool>,
    unanswered: Arc<AtomicBool>,
    contradicted: Arc<AtomicBool>,
    shown: Arc<Mutex<Option<(Instant, f32)>>>,
    left: Arc<tokio::sync::Notify>,
    replaced: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Woken by every newer move.
    moved: Arc<tokio::sync::Notify>,
}

tokio::task_local! {
    static EDIT: EditWindow;
}

impl EditWindow {
    pub fn new(made: Instant) -> Self {
        Self {
            made,
            progress: Arc::default(),
            refused: Arc::default(),
            unanswered: Arc::default(),
            contradicted: Arc::default(),
            shown: Arc::default(),
            left: Arc::default(),
            replaced: None,
            moved: Arc::default(),
        }
    }

    /// Tell whether a newer move of the same control waits. After a pause of
    /// the mixer only that one is sent. `moved` wakes on every newer move.
    pub fn replaced_when(
        mut self,
        moved: Arc<tokio::sync::Notify>,
        replaced: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        self.moved = moved;
        self.replaced = Some(Arc::new(replaced));
        self
    }

    pub async fn run<F: Future>(&self, work: F) -> F::Output {
        EDIT.scope(self.clone(), work).await
    }

    pub fn made(&self) -> Instant {
        self.made
    }

    /// Whether a write of this edit left for the mixer.
    pub fn wrote(&self) -> bool {
        self.progress.lock().unwrap().wrote.is_some()
    }

    /// Ends when the first write of this edit leaves.
    pub async fn left(&self) {
        let left = self.left.notified();
        if !self.wrote() {
            left.await;
        }
    }

    /// The mixer did not answer and nothing was sent.
    pub fn not_sent(&self) -> bool {
        !self.wrote() && (self.refused() || self.unanswered.load(Ordering::Acquire))
    }

    /// A write left while the mixer was not heard, and no reading shows it.
    pub fn maybe_lost(&self) -> bool {
        let doubt = self.refused()
            || self.unanswered.load(Ordering::Acquire)
            || self.contradicted.load(Ordering::Acquire);
        let progress = self.progress.lock().unwrap();
        doubt
            && match (&progress.silence, progress.wrote) {
                (Some(silence), Some(at)) => silence.around(at),
                _ => false,
            }
    }

    /// When the last write of this edit left, if a reading after it showed
    /// another value.
    pub fn contradicted_since(&self) -> Option<Instant> {
        let wrote = self.progress.lock().unwrap().wrote;
        wrote.filter(|_| self.contradicted.load(Ordering::Acquire))
    }

    /// The level that the driver read back, if nobody took it.
    pub fn take_shown(&self) -> Option<f32> {
        self.shown.lock().unwrap().take().map(|(_, level)| level)
    }

    /// When the last write of this edit left.
    pub fn wrote_at(&self) -> Option<Instant> {
        self.progress.lock().unwrap().wrote
    }

    /// Whether the mixer was silent for too long since the edit was made.
    pub fn too_late(&self) -> bool {
        let silence = self.progress.lock().unwrap().silence.clone();
        self.refused() || silence.is_some_and(|silence| silence.since(self.made))
    }

    fn refused(&self) -> bool {
        self.refused.load(Ordering::Acquire)
    }

    fn admit(&self, silence: &Arc<Silence>) -> anyhow::Result<()> {
        self.progress.lock().unwrap().silence = Some(silence.clone());
        if self.refused() || silence.since(self.made) {
            if !self.refused.swap(true, Ordering::AcqRel) {
                openfader_core::diagnostic!(
                    "edit not sent: mixer silent for {:?}, edit made {:?} ago",
                    silence.silent_for(),
                    self.made.elapsed()
                );
            }
            anyhow::bail!("The mixer did not answer. The change was not sent.");
        }
        Ok(())
    }
}

/// The edit this task works on, if it is one.
pub(crate) fn current() -> Option<EditWindow> {
    EDIT.try_with(Clone::clone).ok()
}

/// Call right before bytes that change the mixer leave.
pub(crate) fn admit_write(silence: &Arc<Silence>) -> anyhow::Result<()> {
    if let Some(edit) = current() {
        edit.admit(silence)?;
        if silence.paused_since(edit.made) && edit.replaced.as_ref().is_some_and(|r| r()) {
            edit.refused.store(true, Ordering::Release);
            anyhow::bail!("A newer change replaced this one.");
        }
        edit.progress.lock().unwrap().wrote = Some(Instant::now());
        // `notify_one` keeps the permit for a waiter that comes later.
        edit.left.notify_one();
    }
    Ok(())
}

/// Wait for the answer to a read. An edit that has sent nothing yet gives up
/// when its own read stays unanswered for the limit.
pub(crate) async fn read<T>(
    addr: &str,
    silence: &Arc<Silence>,
    work: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let Some(edit) = current() else {
        return work.await;
    };
    if edit.wrote() {
        return work.await;
    }
    edit.admit(silence)?;
    // Another request may hold the address until long after the limit.
    match tokio::time::timeout(EDIT_LIMIT, work).await {
        Ok(result) => result,
        Err(_) => {
            edit.refused.store(true, Ordering::Release);
            openfader_core::diagnostic!(
                "edit not sent: no value for {addr} in time, mixer silent for {:?}",
                silence.silent_for()
            );
            anyhow::bail!("The mixer did not answer. The change was not sent.")
        }
    }
}

/// The control does not show the value that this edit wrote.
pub fn contradicted() {
    if let Some(edit) = current() {
        edit.contradicted.store(true, Ordering::Release);
    }
}

/// The driver has read this level back after its write. `asked` is when that
/// read began. It may be another level than the one that was written.
pub fn shown(asked: Instant, level: f32) {
    if let Some(edit) = current() {
        *edit.shown.lock().unwrap() = Some((asked, level));
    }
}

/// What the driver has read back, so that nobody has to ask again.
pub fn take_shown() -> Option<(Instant, f32)> {
    current()?.shown.lock().unwrap().take()
}

/// Whether this edit has left and a newer move of the same control waits.
pub(crate) fn replaced() -> bool {
    current().is_some_and(|edit| edit.wrote() && edit.replaced.as_ref().is_some_and(|r| r()))
}

/// When the edit that this task works on was made.
pub fn made() -> Option<Instant> {
    current().map(|edit| edit.made)
}

/// Ends when a newer move of the same control waits. Call it only after the
/// write of this edit left.
pub async fn until_replaced() {
    let Some(edit) = current().filter(|edit| edit.replaced.is_some()) else {
        return std::future::pending().await;
    };
    loop {
        let moved = edit.moved.notified();
        tokio::pin!(moved);
        moved.as_mut().enable();
        if replaced() {
            return;
        }
        moved.await;
    }
}

pub(crate) fn unanswered() {
    if let Some(edit) = current() {
        edit.unanswered.store(true, Ordering::Release);
    }
}
