//! Latest connection intent wins, including disconnect during a slow handshake.
//! Mixer writes do not enter this lane and are never retried here.
use std::{
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::sync::{Mutex, Notify};

#[derive(Default)]
pub(crate) struct ConnectionLifecycle {
    intent: AtomicU64,
    changed: Notify,
    lane: Mutex<()>,
}

// Also unwind admission when the adapter drops its connection future,
// e.g. a host-side timeout with no later connection command.
struct Cancel<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for Cancel<F> {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            cancel();
        }
    }
}

impl ConnectionLifecycle {
    /// No connection work runs or waits.
    pub(crate) fn idle(&self) -> bool {
        self.lane.try_lock().is_ok()
    }

    /// How many connection changes were asked for so far.
    pub(crate) fn intents(&self) -> u64 {
        self.intent.load(Ordering::Acquire)
    }

    /// Cancel older connection work before waiting for its lane. Dropping the
    /// old future retires its temporary provider session; the winning intent
    /// owns normal engine generation/cache cleanup and status publication.
    pub(crate) async fn run<T>(
        &self,
        work: impl Future<Output = T>,
        on_cancel: impl FnOnce(),
    ) -> Option<T> {
        let intent = self.intent.fetch_add(1, Ordering::AcqRel) + 1;
        self.changed.notify_waiters();
        let _lane = self.lane.lock().await;
        let changed = self.changed.notified();
        tokio::pin!(changed);
        // Register before comparing, so a new intent cannot hide between the
        // comparison and the first poll of the cancellation notification.
        changed.as_mut().enable();
        if self.intent.load(Ordering::Acquire) != intent {
            return None;
        }
        let mut cancel = Cancel(Some(on_cancel));
        tokio::select! {
            biased;
            _ = changed => None,
            result = work => {
                cancel.0 = None;
                Some(result)
            },
        }
    }
}
