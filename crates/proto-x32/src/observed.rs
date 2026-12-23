//! How far a value that was read from the mixer still counts.
//!
//! When the mixer reports a change, the old value may no longer decide about a
//! write. It stays on the screen until the new one is read, so that a control
//! does not disappear for a moment.
use std::time::{Duration, Instant};

/// A new reading normally arrives well before this.
const READ_SOON: Duration = Duration::from_millis(500);
/// How old a value is read again while nobody looks, and how long it stays.
pub(crate) const REST_RENEW_AFTER: Duration = Duration::from_secs(20);
const REST_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(crate) struct Observed {
    at: Instant,
    doubted: Option<Instant>,
    /// Nobody looks, so it is read again later than usual.
    resting: bool,
}

impl Observed {
    pub(crate) fn now() -> Self {
        Self {
            at: Instant::now(),
            doubted: None,
            resting: false,
        }
    }

    pub(crate) fn age(&self) -> Duration {
        self.at.elapsed()
    }

    /// Something was heard of this value after `begun`.
    pub(crate) fn newer_than(&self, begun: Instant) -> bool {
        self.at > begun || self.doubted.is_some_and(|doubted| doubted > begun)
    }

    pub(crate) fn is_doubted(&self) -> bool {
        self.doubted.is_some()
    }

    /// Recent, and nothing speaks against it.
    pub(crate) fn proven(&self, ttl: Duration) -> bool {
        self.doubted.is_none() && self.at.elapsed() < ttl
    }

    /// While nobody looks, a value stays longer than its time. It still decides
    /// about no write then.
    pub(crate) fn rest(&mut self, resting: bool) {
        self.resting = resting;
    }

    /// Good enough to show while it is read again.
    pub(crate) fn shown(&self, ttl: Duration) -> bool {
        let ttl = if self.resting { ttl.max(REST_TTL) } else { ttl };
        self.doubted.unwrap_or(self.at).elapsed() < ttl
    }

    /// False when the new reading takes unusually long. The app then marks the
    /// value as not confirmed.
    pub(crate) fn confirmed(&self) -> bool {
        self.doubted.is_none_or(|since| since.elapsed() < READ_SOON)
    }

    /// The value may have changed. False when it was too old to be shown.
    pub(crate) fn doubt(&mut self, ttl: Duration) -> bool {
        let shown = self.shown(ttl);
        self.doubted.get_or_insert_with(Instant::now);
        shown
    }
}
