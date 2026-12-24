//! Follows which snapshot was loaded last, for the markers of a recording.
//!
//! The mixer tells a load as `/-snap/load`, the changed settings, `/-snap/index`
//! and `/-snap/name`, and a save as `/-snap/save`, the name of the slot and
//! `/-snap/index`. The index is also read every second, in case a message was lost.

use super::*;
use openfader_core::snapshot_history::SnapshotFollower;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const ROOT: &str = "/-snap/";
const INDEX: &str = "/-snap/index";
const PERIOD: Duration = Duration::from_secs(1);
const REPLY_LIMIT: Duration = Duration::from_millis(500);
/// Other reads can go first, such as those of a mixer that was just connected.
const NAME_LIMIT: Duration = Duration::from_secs(3);
/// How long the index may take to follow a load or a save.
const LOAD_LIMIT: Duration = Duration::from_secs(5);
const SAVE_LIMIT: Duration = Duration::from_millis(2500);
/// After this long without an answer a load may have been missed.
const SILENCE_LIMIT: Duration = Duration::from_secs(6);

pub(crate) enum News {
    Heard(Instant, OscMessage),
    /// This connection asks for a load or a save itself.
    Load(Instant, usize),
    Save(Instant),
    Unanswered,
}

/// Where the receive loop and the snapshot commands put their news.
#[derive(Clone, Default)]
pub(crate) struct Ear(Arc<Mutex<Option<UnboundedSender<News>>>>);

impl Ear {
    pub(crate) fn tell(&self, news: News) {
        if let Some(sender) = self.0.lock().unwrap().as_ref() {
            let _ = sender.send(news);
        }
    }
    pub(crate) fn hear(&self, at: Instant, msg: &OscMessage) {
        // Slot 64 can hold something private, see `RESERVED_SLOT`.
        if msg.addr.starts_with(ROOT) && !msg.addr.starts_with("/-snap/64/") {
            self.tell(News::Heard(at, msg.clone()));
        }
    }
    pub(crate) fn close(&self) {
        self.0.lock().unwrap().take();
    }
    /// The task that follows this session.
    pub(crate) fn follow(
        &self,
        session: Arc<OscSession>,
        log: SnapshotFollower,
    ) -> impl std::future::Future<Output = ()> {
        let (sender, news) = unbounded_channel();
        *self.0.lock().unwrap() = Some(sender.clone());
        async move {
            tokio::select! {
                () = ask(&session, sender) => {}
                () = follow(&session, log, news) => {}
            }
        }
    }
}

/// The answers come back with everything else that is received, in order.
async fn ask(session: &OscSession, news: UnboundedSender<News>) {
    loop {
        if session.query_timeout(INDEX, REPLY_LIMIT).await.is_err() {
            let _ = news.send(News::Unanswered);
        }
        tokio::time::sleep(PERIOD).await;
    }
}

/// A load or save under way.
struct Step {
    at: Instant,
    load: bool,
    /// The slot, if this connection asked for the load.
    slot: Option<usize>,
    indexed: bool,
}

impl Step {
    fn new(at: Instant, load: bool, slot: Option<usize>) -> Self {
        Self {
            at,
            load,
            slot,
            indexed: false,
        }
    }
}

async fn follow(session: &OscSession, log: SnapshotFollower, mut news: UnboundedReceiver<News>) {
    let mut current: Option<usize> = None;
    let mut step: Option<Step> = None;
    let mut heard = Instant::now();
    while let Some(news) = news.recv().await {
        let (at, msg) = match news {
            News::Heard(at, msg) => (at, msg),
            News::Load(at, slot) => {
                step = Some(Step::new(at, true, Some(slot)));
                continue;
            }
            News::Save(at) => {
                step = Some(Step::new(at, false, None));
                continue;
            }
            News::Unanswered => {
                if heard.elapsed() > SILENCE_LIMIT && current.take().is_some() {
                    log.lost();
                }
                continue;
            }
        };
        heard = at;
        step = step.filter(|step| {
            let limit = if step.load { LOAD_LIMIT } else { SAVE_LIMIT };
            at.saturating_duration_since(step.at) < limit
        });
        let loaded = match (msg.addr.as_str(), msg.args.as_slice()) {
            ("/-snap/load", _) => {
                // The first news of a load has its time.
                if !step.as_ref().is_some_and(|step| step.load && !step.indexed) {
                    step = Some(Step::new(at, true, None));
                }
                None
            }
            ("/-snap/save", _) => {
                step = Some(Step::new(at, false, None));
                None
            }
            (INDEX, [OscType::Int(slot @ 1..=64)]) => {
                let slot = *slot as usize;
                let known = current.replace(slot);
                match &mut step {
                    _ if known.is_none() => {
                        log.settle(Some(slot as u32), at);
                        None
                    }
                    Some(step) if !step.load => {
                        log.settle(Some(slot as u32), at);
                        None
                    }
                    Some(step) if known == Some(slot) && step.slot != Some(slot) => {
                        step.indexed = true;
                        None
                    }
                    Some(step) => Some((slot, step.at)),
                    None => (known != Some(slot)).then_some((slot, at)),
                }
            }
            // The name follows the index of a load only, so the same snapshot
            // was loaded again.
            ("/-snap/name", [OscType::String(_)]) => step
                .as_ref()
                .filter(|step| step.load && step.indexed)
                .and_then(|step| Some((current?, step.at))),
            _ => None,
        };
        if let Some((slot, at)) = loaded {
            step = None;
            log.loaded(slot as u32, name_of(session, slot).await, None, at);
        }
    }
}

async fn name_of(session: &OscSession, slot: usize) -> Option<String> {
    if slot == RESERVED_SLOT {
        return None;
    }
    let name = tokio::time::timeout(NAME_LIMIT, read_name(session, slot)).await;
    name.ok()?.ok().filter(|name| !name.is_empty())
}
