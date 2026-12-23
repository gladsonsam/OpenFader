//! The live analyzer of a mixer as its clients see it. Only one of them can
//! use it at a time. A driver runs one task that answers their requests in
//! turn and puts the newest bands here.
use crate::{
    rta::{SpectrumAction, SpectrumAuthorization, SpectrumSelection},
    AudioSpectrum, StripId,
};
use anyhow::ensure;
use std::{
    collections::HashSet,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

/// Older bands are not shown.
const FRESH: Duration = Duration::from_millis(750);

/// Whether a client still may use the analyzer.
pub type Authorization = Arc<dyn Fn() -> bool + Send + Sync>;

/// A client asks for a strip, or ends its use without one.
pub struct Request {
    pub owner: String,
    pub strip: Option<StripId>,
    pub action: SpectrumAction,
    pub authorize: Authorization,
    reply: oneshot::Sender<Result<Option<SpectrumSelection>, String>>,
}

impl Request {
    /// Whether the client still waits and still has the right.
    pub fn stands(&self) -> bool {
        !self.reply.is_closed() && (self.authorize)()
    }

    /// Whether this client may use the analyzer now. `user` is who has it,
    /// and `suspended` are clients whose source somebody else changed.
    pub fn admit(
        &self,
        user: Option<(&str, &Authorization)>,
        suspended: &HashSet<String>,
        newest: &Newest,
        positions: &[&str],
    ) -> anyhow::Result<()> {
        ensure!(
            !self.owner.is_empty() && (self.authorize)(),
            "RTA session changed"
        );
        if let Some((owner, authorize)) = user {
            ensure!(owner == self.owner, "RTA in use");
            ensure!(authorize(), "RTA session changed");
        }
        let resume = matches!(self.action, SpectrumAction::Resume);
        ensure!(
            resume || !suspended.contains(&self.owner),
            "RTA source changed"
        );
        let shown = newest.shown_to(&self.owner);
        match &self.action {
            SpectrumAction::Follow => Ok(()),
            // An old menu must not move an analyzer that runs again.
            SpectrumAction::Resume => {
                ensure!(shown.is_none(), "RTA already active");
                Ok(())
            }
            // A choice belongs to the measurement that it was made on.
            SpectrumAction::Retarget {
                epoch,
                solo_priority: false,
            } => {
                ensure!(
                    shown.is_some_and(|(e, _)| e == *epoch),
                    "RTA source changed"
                );
                Ok(())
            }
            SpectrumAction::Position(epoch, label) => {
                ensure!(
                    positions.contains(&label.as_str()),
                    "RTA position unavailable"
                );
                ensure!(shown == Some((*epoch, self.strip)), "RTA source changed");
                Ok(())
            }
            _ => anyhow::bail!("Solo priority unavailable"),
        }
    }

    pub fn answer(self, result: anyhow::Result<Option<SpectrumSelection>>) {
        let _ = self.reply.send(result.map_err(|e| e.to_string()));
    }
}

type Frame = (String, AudioSpectrum, Authorization);

/// The newest bands, and the client they are for.
#[derive(Clone, Default)]
pub struct Newest(Arc<Mutex<Option<Frame>>>);

impl Newest {
    pub fn put(&self, owner: &str, frame: AudioSpectrum, authorize: &Authorization) {
        *self.0.lock().unwrap() = Some((owner.into(), frame, authorize.clone()));
    }

    pub fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }

    /// Epoch and strip of the bands that this client sees.
    fn shown_to(&self, client: &str) -> Option<(u64, Option<StripId>)> {
        let newest = self.0.lock().unwrap();
        let (owner, frame, _) = newest.as_ref()?;
        let shown = owner == client && frame.received_at.elapsed() < FRESH;
        shown.then_some((frame.epoch, frame.strip))
    }

    fn poll(&self) -> Option<AudioSpectrum> {
        // Never run the callback under the lock.
        let (_, frame, authorize) = self.0.lock().unwrap().clone()?;
        (frame.received_at.elapsed() < FRESH && authorize()).then_some(frame)
    }
}

struct Running {
    requests: mpsc::Sender<Request>,
    newest: Newest,
    task: tokio::task::JoinHandle<()>,
}

/// The analyzer of the connected mixer, or nothing.
#[derive(Default)]
pub struct Analyzer(Mutex<Option<Running>>);

impl Analyzer {
    /// Run this task until [`Self::stop`]. It ends when its requests do.
    pub fn start<F>(&self, task: impl FnOnce(mpsc::Receiver<Request>, Newest) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (requests, received) = mpsc::channel(16);
        let newest = Newest::default();
        let task = tokio::spawn(task(received, newest.clone()));
        *self.0.lock().unwrap() = Some(Running {
            requests,
            newest,
            task,
        });
    }

    /// Wait until the task gave the source back and ended.
    pub async fn stop(&self) {
        let running = self.0.lock().unwrap().take();
        if let Some(Running { requests, task, .. }) = running {
            drop(requests);
            let _ = task.await;
        }
    }

    pub fn frames(&self) -> Vec<AudioSpectrum> {
        let running = self.0.lock().unwrap();
        let newest = running.as_ref().and_then(|r| r.newest.poll());
        newest.into_iter().collect()
    }

    pub async fn select(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: SpectrumAction,
        authorize: SpectrumAuthorization,
    ) -> anyhow::Result<Option<SpectrumSelection>> {
        let requests = self.0.lock().unwrap().as_ref().map(|r| r.requests.clone());
        let Some(requests) = requests else {
            ensure!(strip.is_none(), "RTA unavailable");
            return Ok(None);
        };
        let (reply, answer) = oneshot::channel();
        let request = Request {
            owner: owner.into(),
            strip,
            action,
            authorize: Arc::from(authorize),
            reply,
        };
        let closed = || anyhow::anyhow!("RTA session closed");
        requests.send(request).await.map_err(|_| closed())?;
        drop(requests);
        answer
            .await
            .map_err(|_| closed())?
            .map_err(anyhow::Error::msg)
    }
}
