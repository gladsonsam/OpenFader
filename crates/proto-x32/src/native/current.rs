//! Follows which scene, cue or snippet was loaded last, for the markers of a
//! recording. `/-show/prepos/current` counts scenes, cues or snippets, as the
//! show control of the mixer is set. -1 is none.
//!
//! The mixer pushes a change. The position is also read every two seconds, in case
//! a message was lost. Loading the current one again shows only when this
//! connection asked for it.

use super::*;
use openfader_core::snapshot_history::SnapshotFollower;
use rosc::OscMessage;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const POSITION: &str = "/-show/prepos/current";
const CONTROL: &str = "/-prefs/show_control";
const PERIOD: Duration = Duration::from_secs(2);
const REPLY_LIMIT: Duration = Duration::from_millis(500);
/// Other reads can go first, such as those of a mixer that was just connected.
const NAME_LIMIT: Duration = Duration::from_secs(3);
/// How long the position may take to follow a load or save of this connection.
const OWN_LIMIT: Duration = Duration::from_secs(3);
const SILENCE_LIMIT: Duration = Duration::from_secs(8);

pub(crate) enum News {
    Heard(Instant, OscMessage),
    /// The mixer confirmed a scene load that was sent at this time.
    Loaded(Instant, u8),
    /// This connection sends a scene save.
    Saving(Instant, u8),
    Unanswered,
}

#[derive(Default)]
pub(crate) struct Ear(Mutex<Option<UnboundedSender<News>>>);

impl Ear {
    pub(crate) fn tell(&self, news: News) {
        if let Some(sender) = self.0.lock().unwrap().as_ref() {
            let _ = sender.send(news);
        }
    }
    pub(crate) fn hear(&self, at: Instant, msg: &OscMessage) {
        if msg.addr == POSITION || msg.addr == CONTROL {
            self.tell(News::Heard(at, msg.clone()));
        }
    }
    pub(crate) fn open(&self) -> UnboundedReceiver<News> {
        let (sender, news) = unbounded_channel();
        *self.0.lock().unwrap() = Some(sender);
        news
    }
    pub(crate) fn close(&self) {
        self.0.lock().unwrap().take();
    }
}

pub(crate) async fn follow_position(
    session: Arc<OscSession>,
    names: Arc<Mutex<SceneNames>>,
    log: SnapshotFollower,
    ear: Arc<Ear>,
    news: UnboundedReceiver<News>,
) {
    tokio::select! {
        () = ask(&session, &ear) => {}
        () = follow(&session, &names, log, news) => {}
    }
}

/// The answers come back with everything else that is received, in order.
async fn ask(session: &OscSession, ear: &Ear) {
    loop {
        for _ in 0..5 {
            if session.query_timeout(POSITION, REPLY_LIMIT).await.is_err() {
                ear.tell(News::Unanswered);
            }
            tokio::time::sleep(PERIOD).await;
        }
        let _ = session.query_timeout(CONTROL, REPLY_LIMIT).await;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Counts {
    Cues,
    Scenes,
    Snippets,
}

impl Counts {
    fn from_arg(args: &[OscType]) -> Option<Self> {
        match args {
            [OscType::Int(0)] => Some(Self::Cues),
            [OscType::Int(1)] => Some(Self::Scenes),
            [OscType::Int(2)] => Some(Self::Snippets),
            _ => None,
        }
    }
    fn dataset(self) -> &'static str {
        match self {
            Self::Cues => "cue",
            Self::Scenes => "scene",
            Self::Snippets => "snippet",
        }
    }
    /// What the marker calls it, if it is not a snapshot of the mixer.
    fn item(self) -> Option<&'static str> {
        (self != Self::Scenes).then(|| self.dataset())
    }
}

async fn follow(
    session: &Arc<OscSession>,
    names: &Mutex<SceneNames>,
    log: SnapshotFollower,
    mut news: UnboundedReceiver<News>,
) {
    let mut counts: Option<Counts> = None;
    let mut current: Option<Option<u32>> = None;
    // The last scene load that was told, and until when it covers a change.
    let mut told: Option<(u32, Instant)> = None;
    let mut saving: Option<(u32, Instant)> = None;
    let mut heard = Instant::now();
    while let Some(news) = news.recv().await {
        let (at, msg) = match news {
            News::Heard(at, msg) => (at, msg),
            News::Loaded(at, slot) => {
                let slot = u32::from(slot);
                if !told.is_some_and(|(told, until)| told == slot && until > at + OWN_LIMIT) {
                    let name = name_of(session, names, Counts::Scenes, slot).await;
                    log.loaded(slot, name, None, at);
                }
                told = Some((slot, Instant::now() + OWN_LIMIT));
                continue;
            }
            News::Saving(at, slot) => {
                saving = Some((u32::from(slot), at + OWN_LIMIT));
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
        if msg.addr == CONTROL {
            let now = Counts::from_arg(&msg.args);
            if now.is_some() && now != counts {
                // The position now counts something else.
                counts = now;
                current = None;
            }
            continue;
        }
        let [OscType::Int(position)] = msg.args.as_slice() else {
            continue;
        };
        let position = u32::try_from(*position).ok();
        let known = current.replace(position);
        if known == Some(position) {
            continue;
        }
        let before = counts;
        if let Ok(control) = session.query_timeout(CONTROL, REPLY_LIMIT).await {
            counts = Counts::from_arg(&control.args).or(counts);
        }
        let covered = |own: Option<(u32, Instant)>| {
            counts == Some(Counts::Scenes)
                && own.is_some_and(|(slot, until)| position == Some(slot) && at < until)
        };
        match (position, counts) {
            (Some(slot), Some(kind))
                if known.is_some() && counts == before && !covered(told) && !covered(saving) =>
            {
                let name = name_of(session, names, kind, slot).await;
                log.loaded(slot, name, kind.item(), at);
                if kind == Counts::Scenes {
                    told = Some((slot, at + OWN_LIMIT));
                }
            }
            _ => log.settle(position, at),
        }
    }
}

async fn name_of(
    session: &Arc<OscSession>,
    names: &Mutex<SceneNames>,
    counts: Counts,
    slot: u32,
) -> Option<String> {
    let path = format!("/-show/showfile/{}/{slot:03}/name", counts.dataset());
    let read = tokio::time::timeout(NAME_LIMIT, read_string(session, &path)).await;
    let name = match read {
        Ok(Ok(name)) => Some(name),
        _ if counts == Counts::Scenes => names.lock().unwrap().name_of(slot),
        _ => None,
    };
    name.filter(|name| !name.is_empty())
}
