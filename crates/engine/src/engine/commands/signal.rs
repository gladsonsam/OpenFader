//! Talkback and oscillator go off with the client that turned them on.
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
    ) -> anyhow::Result<Option<DestinationControl>> {
        let _lane = self.signals.lane.lock().await;
        anyhow::ensure!(
            self.client_policy_revision(writer) == Some(policy_revision),
            "Destination access changed"
        );
        let receipt = driver
            .set_destination_control_guarded(&row.target, &row.id, value, expected, block)
            .await?;
        // The client may have left or lost its rights during the change.
        let revoked = self.client_policy_revision(writer) != Some(policy_revision);
        let mut held = self.signals.held.lock().unwrap();
        held.retain(|h| h.target != row.target || h.control != row.id);
        if let Some(receipt) = receipt.as_ref().filter(|_| value != 0.) {
            held.push(Held {
                writer: writer.into(),
                driver: driver.name().into(),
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

    pub(in crate::engine) fn holds_signal(&self, id: &str) -> bool {
        let held = self.signals.held.lock().unwrap();
        held.iter().any(|h| h.writer == id)
    }

    /// Turn off the signals of a client that left, or all of them.
    pub(in crate::engine) async fn finish_signals(&self, departing: Option<&str>) {
        self.release_signals(|held| departing.is_none_or(|id| held.writer == id))
            .await;
    }

    pub(in crate::engine) async fn finish_quiet_signals(&self) {
        self.release_signals(Held::due).await;
    }

    pub(in crate::engine) fn signals_due(&self) -> bool {
        self.signals.held.lock().unwrap().iter().any(Held::due)
    }

    async fn release_signals(&self, over: impl Fn(&Held) -> bool + Send + Sync) {
        if !self.signals.held.lock().unwrap().iter().any(&over) {
            return;
        }
        let _lane = self.signals.lane.lock().await;
        let ended: Vec<Held> = {
            let mut held = self.signals.held.lock().unwrap();
            let (ended, kept) = std::mem::take(&mut *held).into_iter().partition(&over);
            *held = kept;
            ended
        };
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
}
