//! Talkback, oscillator and key listen go off with the client that turned them
//! on. The engine does that itself: it asks for no right of that client.
use super::*;
use openfader_core::{destinations::DestinationControl, shared_controls::SIGNAL};

/// A client on the network that says nothing for this long is gone.
const QUIET: Duration = Duration::from_secs(4);
/// The mixer did not take the change. It is tried again while it can work.
const AGAIN: Duration = Duration::from_secs(2);
const RELEASE_WITHIN: Duration = Duration::from_secs(3);

struct Held {
    writer: String,
    driver: String,
    epoch: u64,
    /// The driver knows whose key listen it is.
    key_listen: bool,
    target: String,
    control: String,
    /// The row after the change. Another change means that somebody else took over.
    revision: Option<u64>,
    generation: Option<u64>,
    /// The last answer of a client that is asked for one.
    heard: Option<Instant>,
    /// Set after a release that did not work.
    again: Option<Instant>,
    /// Its client may not hold it any more.
    revoked: bool,
}

impl Held {
    fn due(&self) -> bool {
        self.revoked
            || self.heard.is_some_and(|at| at.elapsed() > QUIET)
            || self.again.is_some_and(|at| at.elapsed() > AGAIN)
    }
}

#[derive(Default)]
pub(crate) struct Signals {
    /// A change must be complete before its client can leave.
    lane: Mutex<()>,
    held: std::sync::Mutex<Vec<Held>>,
}

type SignalLane<'a> = tokio::sync::MutexGuard<'a, ()>;

/// Whether a control is heard for as long as it is on.
pub(super) fn is_signal(row: &DestinationControl) -> bool {
    matches!(row.gesture, Some(SIGNAL | "talkback"))
}

impl Engine {
    pub(super) async fn write_signal(
        &self,
        driver: &dyn DynDriver,
        row: &DestinationControl,
        (value, expected): (f32, f32),
        block: &[DestinationControl],
        (writer, policy_revision): (&str, u64),
        epoch: u64,
    ) -> anyhow::Result<Option<DestinationControl>> {
        let _lane = self.signal_lane().await;
        anyhow::ensure!(
            self.client_policy_revision(writer) == Some(policy_revision),
            "Destination access changed"
        );
        let key_listen = row.surface == "key_listen";
        let receipt = if key_listen {
            let written = self.write_key_listen(row, value, writer, epoch, policy_revision);
            Some(written.await?)
        } else {
            driver
                .set_destination_control_guarded(&row.target, &row.id, value, expected, block)
                .await?
        };
        // The client may have left or lost its rights during the change.
        let revoked = self.client_policy_revision(writer) != Some(policy_revision);
        let mut held = self.signals.held.lock().unwrap();
        held.retain(|h| h.target != row.target || h.control != row.id);
        if let Some(receipt) = receipt.as_ref().filter(|_| value != 0.) {
            held.push(Held {
                writer: writer.into(),
                driver: driver.name().into(),
                epoch,
                key_listen,
                target: row.target.clone(),
                control: row.id.clone(),
                revision: receipt.revision,
                generation: receipt.generation,
                heard: None,
                again: None,
                revoked,
            });
        }
        Ok(receipt)
    }

    /// Whether this client holds a signal and has to answer from time to time.
    pub fn probe_signal(&self, id: &str) -> bool {
        let mut held = self.signals.held.lock().unwrap();
        let mut found = false;
        for held in held.iter_mut().filter(|h| h.writer == id) {
            held.heard.get_or_insert_with(Instant::now);
            found = true;
        }
        found
    }

    pub fn note_heard(&self, id: &str) {
        let mut held = self.signals.held.lock().unwrap();
        for held in held.iter_mut().filter(|h| h.writer == id) {
            if let Some(heard) = &mut held.heard {
                *heard = Instant::now();
            }
        }
    }

    /// Turned off soon by the watch, because this can be called with locks held.
    pub(in crate::engine) fn revoke_signals(&self, id: &str) {
        let mut held = self.signals.held.lock().unwrap();
        for held in held.iter_mut().filter(|h| h.writer == id) {
            held.revoked = true;
        }
    }

    /// No signal goes on while this is held.
    pub(in crate::engine) async fn signal_lane(&self) -> SignalLane<'_> {
        self.signals.lane.lock().await
    }

    pub(in crate::engine) async fn finish_signals(&self, lane: &SignalLane<'_>) {
        self.release_signals(lane, |_| true).await;
    }

    /// The driver knows an owner only for one session.
    pub(in crate::engine) async fn finish_key_listen(&self, lane: &SignalLane<'_>) {
        self.release_signals(lane, |held| held.key_listen).await;
    }

    /// Turn off the signals whose client left, went quiet or may not hold them.
    pub(in crate::engine) async fn finish_due_signals(&self) {
        if self.signals_due() {
            let lane = self.signal_lane().await;
            self.release_signals(&lane, Held::due).await;
        }
    }

    pub(in crate::engine) fn signals_due(&self) -> bool {
        self.signals.held.lock().unwrap().iter().any(Held::due)
    }

    async fn release_signals(
        &self,
        _lane: &SignalLane<'_>,
        over: impl Fn(&Held) -> bool + Send + Sync,
    ) {
        let ended: Vec<Held> = {
            let mut held = self.signals.held.lock().unwrap();
            let (ended, kept) = std::mem::take(&mut *held).into_iter().partition(&over);
            *held = kept;
            ended
        };
        if ended.is_empty() {
            return;
        }
        for mut signal in ended {
            let released = tokio::time::timeout(RELEASE_WITHIN, self.release_signal(&signal));
            if released.await.is_ok_and(|done| done) {
                continue;
            }
            signal.heard = None;
            signal.revoked = false;
            signal.again = Some(Instant::now());
            self.signals.held.lock().unwrap().push(signal);
        }
        self.request_destination_refresh();
    }

    /// True when nothing is left to do.
    async fn release_signal(&self, signal: &Held) -> bool {
        if self.active_driver() != signal.driver {
            return true;
        }
        let driver = self.drv(&signal.driver);
        if signal.key_listen {
            return self.release_key_listen(driver.as_ref(), signal).await;
        }
        let block: Vec<_> = driver
            .destination_controls()
            .into_iter()
            .filter(|row| row.target == signal.target)
            .collect();
        let row = block.iter().find(|row| {
            row.id == signal.control
                && row.revision == signal.revision
                && row.generation == signal.generation
        });
        // Gone, or changed by somebody else.
        let Some(row) = row else { return true };
        let surface = row.surface.clone();
        let on = row.current.as_ref().map_or(1., |now| now.value);
        if on == 0. {
            return true;
        }
        let block: Vec<_> = block.into_iter().filter(|r| r.surface == surface).collect();
        let _write = WriteGuard::new(&self.writes_in_flight, &self.writes_begun);
        match driver
            .set_destination_control_guarded(&signal.target, &signal.control, 0., on, &block)
            .await
        {
            Ok(_) => true,
            Err(error) => {
                openfader_core::diagnostic!("engine: a signal stays on for now: {error:#}");
                false
            }
        }
    }

    async fn release_key_listen(&self, driver: &dyn DynDriver, signal: &Held) -> bool {
        let (writer, epoch) = (signal.writer.as_str(), signal.epoch);
        let current = || {
            epoch == self.connection_gen.load(Ordering::Acquire)
                && self.active_driver() == signal.driver
                && !self.reads_suspended.load(Ordering::Acquire)
        };
        if !current() {
            return true;
        }
        // None when it is off, or when somebody else took over.
        let Some(row) = driver.owned_key_listen(writer, epoch).await else {
            return true;
        };
        self.confirm_mixer().await;
        let _write = WriteGuard::new(&self.writes_in_flight, &self.writes_begun);
        let written = driver.set_key_listen_guarded(&row, 0., writer, epoch, &current);
        let Err(error) = written.await else {
            return true;
        };
        self.unicast(
            writer,
            Event::Error {
                message: format!("Check key listen on the mixer. {error}"),
                locked_by: None,
                ch: None,
                request_id: None,
            },
        );
        false
    }
}
