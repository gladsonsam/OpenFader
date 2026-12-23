//! Which preamp each input goes by, for the moves of a gain control and for a
//! recall. They only need it to know who else shares a preamp, so one reading of
//! all inputs serves them until something may have changed a route. The input
//! that is written asks for its own preamp every time.
use anyhow::ensure;
use openfader_transport::{edit, OscSession};
use rosc::OscMessage;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// Channels 1 to 32 and the aux inputs 1 to 8.
pub(crate) const INPUTS: usize = 40;

pub(crate) type Indexes = [i32; INPUTS];

/// A reading that began this long ago still decides for an edit that was made
/// before it.
const JUST_READ: Duration = Duration::from_millis(100);
/// How long the moves of a gesture go by one reading. The mixer reports a
/// change by itself, so this only matters when that report gets lost.
const KNOWN: Duration = Duration::from_secs(1);
/// A reading of this age is made again, so that no move has to wait.
const RENEW: Duration = Duration::from_millis(700);
/// How long routes may still move after a scene load or a new source.
const UNSETTLED: Duration = Duration::from_secs(2);
/// The same for a single route during a recall, which writes many of them.
const ROUTED: Duration = Duration::from_millis(300);
/// How long a recall goes by one reading.
const RECALLED: Duration = Duration::from_secs(10);

/// Which readings can serve.
#[derive(Clone, Copy)]
pub(crate) enum Since {
    /// Only one that began after this question came up.
    Asked(Instant),
    /// The move of a control, made at that time.
    Edit(Instant),
    /// A recall is running. This question came up at that time.
    Recall(Instant),
}

#[derive(Clone, Copy)]
struct Reading {
    began: Instant,
    indexes: Indexes,
}

#[derive(Default)]
struct State {
    reading: Option<Reading>,
    /// Counts what may have changed a route.
    changes: u64,
    /// A reading that began earlier does not serve later moves.
    unsettled: Option<Instant>,
    renewing: bool,
    recalling: bool,
}

/// A reading of all inputs that is under way.
pub(crate) struct Begun {
    at: Instant,
    changes: u64,
}

pub(crate) struct HeadampTable {
    state: Mutex<State>,
    renew: UnboundedSender<()>,
    /// Edits that need a reading at the same time make one.
    pub(crate) turn: tokio::sync::Mutex<()>,
}

/// Whether a setting decides which preamp an input goes by, or loads others
/// that do.
fn moves_routes(addr: &str) -> bool {
    is_route(addr)
        || ["/-show/", "/-action/", "/-prefs/"]
            .iter()
            .any(|branch| addr.starts_with(branch))
}

/// A setting that is part of a route itself.
fn is_route(addr: &str) -> bool {
    addr.ends_with("/config/source")
        || ["/-ha/", "/config/routing/", "/config/userrout/"]
            .iter()
            .any(|branch| addr.starts_with(branch))
}

fn input_of(addr: &str) -> Option<usize> {
    let input = addr.strip_prefix("/-ha/")?.strip_suffix("/index")?;
    input.parse().ok().filter(|input| *input < INPUTS)
}

impl State {
    fn unsettle(&mut self, time: Duration) {
        self.reading = None;
        self.changes += 1;
        self.unsettled = self.unsettled.max(Some(Instant::now() + time));
    }
}

impl HeadampTable {
    pub(crate) fn new(renew: UnboundedSender<()>) -> Self {
        Self {
            state: Mutex::default(),
            renew,
            turn: tokio::sync::Mutex::new(()),
        }
    }

    /// The mixer told this without being asked.
    pub(crate) fn reported(&self, msg: &OscMessage) {
        if !moves_routes(&msg.addr) {
            return;
        }
        // The second answer to a repeated question comes this way too.
        if let (Some(input), Ok(index)) = (input_of(&msg.addr), crate::mapping::strict_int(msg)) {
            let state = self.state.lock().unwrap();
            if state
                .reading
                .is_some_and(|last| last.indexes[input] == index)
            {
                return;
            }
        }
        self.moved(&msg.addr);
    }

    /// We changed this. The mixer does not report it back to us.
    pub(crate) fn wrote(&self, addr: &str) {
        // `/load`, `/copy` and the like have a single part.
        if moves_routes(addr) || addr.rfind('/') == Some(0) {
            self.moved(addr);
        }
    }

    fn moved(&self, addr: &str) {
        let mut state = self.state.lock().unwrap();
        let single = state.recalling && is_route(addr);
        state.unsettle(if single { ROUTED } else { UNSETTLED });
    }

    pub(crate) fn unsettle(&self) {
        self.state.lock().unwrap().unsettle(UNSETTLED);
    }

    /// A recall starts with a reading of its own. After it, edits do too.
    pub(crate) fn recall(&self, on: bool) {
        let mut state = self.state.lock().unwrap();
        state.recalling = on;
        state.unsettle(if on { Duration::ZERO } else { UNSETTLED });
    }

    pub(crate) fn begin(&self) -> Begun {
        Begun {
            at: Instant::now(),
            changes: self.state.lock().unwrap().changes,
        }
    }

    /// Keep a reading, unless a route may have changed while it was made.
    pub(crate) fn keep(&self, begun: Begun, indexes: Indexes) {
        let mut state = self.state.lock().unwrap();
        if state.changes == begun.changes && state.reading.is_none_or(|last| last.began < begun.at)
        {
            state.reading = Some(Reading {
                began: begun.at,
                indexes,
            });
        }
    }

    /// A reading to go by. `input` was just read and goes by `index`. A reading
    /// that says otherwise is out of date.
    pub(crate) fn known(
        &self,
        since: Since,
        (input, index): (usize, i32),
        silence: &edit::Silence,
    ) -> Option<Indexes> {
        let mut state = self.state.lock().unwrap();
        let last = state.reading?;
        if last.indexes.get(input) != Some(&index) {
            state.reading = None;
            return None;
        }
        let age = last.began.elapsed();
        let (new, limit) = match since {
            Since::Asked(at) => (last.began >= at, Duration::ZERO),
            Since::Edit(made) => (last.began >= made && age <= JUST_READ, KNOWN),
            Since::Recall(at) => (last.began >= at, RECALLED),
        };
        if new {
            return Some(last.indexes);
        }
        if state.unsettled.is_some_and(|until| last.began < until)
            || age > limit
            || !silence.unbroken_since(last.began)
        {
            return None;
        }
        if matches!(since, Since::Edit(_)) && age > RENEW && !state.renewing {
            state.renewing = self.renew.send(()).is_ok();
        }
        Some(last.indexes)
    }
}

/// Ask for the preamp of every input.
pub(crate) async fn read_indexes(session: &OscSession) -> anyhow::Result<Indexes> {
    let paths: Vec<_> = (0..INPUTS).map(|i| format!("/-ha/{i:02}/index")).collect();
    let mut reads = Vec::with_capacity(INPUTS);
    for path in &paths {
        reads.push(session.query_timeout(path, crate::QUERY_TIMEOUT));
    }
    let mut indexes = [-1; INPUTS];
    let replies = futures::future::try_join_all(reads).await?;
    for (index, reply) in indexes.iter_mut().zip(&replies) {
        *index = crate::mapping::strict_int(reply).map_err(|e| anyhow::anyhow!("x32: {e}"))?;
        ensure!(
            (-1..=127).contains(index),
            "x32: invalid routed headamp index"
        );
    }
    Ok(indexes)
}

/// Read again what moves still go by. Ends with the connection.
pub(crate) async fn renew_indexes(
    session: Arc<OscSession>,
    table: Arc<HeadampTable>,
    mut wanted: UnboundedReceiver<()>,
) {
    while wanted.recv().await.is_some() {
        let begun = table.begin();
        // Without an answer the next move reads for itself.
        if let Ok(indexes) = read_indexes(&session).await {
            table.keep(begun, indexes);
        }
        table.state.lock().unwrap().renewing = false;
    }
}
