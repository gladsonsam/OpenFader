//! Which preamps each input strip goes by. A gain or phantom edit changes what
//! every other strip with the same preamp hears, so their access counts too.
//! One reading of all inputs serves the moves of a gesture for a moment.
use crate::{
    changes::settings,
    mapping::{mapping, root},
    shared_reads::is_value,
    WingDriver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use futures::future::try_join_all;
use openfader_core::{ParamValue, StripId};
use openfader_transport::{edit, OscSession};
use rosc::{OscMessage, OscType};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

/// Channels 1 to 40 and the aux inputs 1 to 8.
const INPUTS: u16 = 48;
/// Source groups with preamps that can be set.
const PREAMPS: [&str; 4] = ["LCL", "A", "B", "C"];
/// Signals that can pass on another input.
const PATCHES: &str = "USR";

/// How long edits go by one reading. The mixer does not report a new source.
const KNOWN: Duration = Duration::from_secs(1);
/// A reading of this age is made again, so that no move has to wait.
const RENEW: Duration = Duration::from_millis(700);
/// A reading that began this long ago also serves the edits beside it.
const JUST_READ: Duration = Duration::from_millis(100);
/// How long sources may still move after a scene load.
const UNSETTLED: Duration = Duration::from_secs(2);

pub(crate) type Check<'a> = &'a (dyn for<'b> Fn(&'b [StripId]) -> anyhow::Result<()> + Send + Sync);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Socket {
    group: &'static str,
    index: u8,
}

impl Socket {
    fn new(group: &str, index: u8) -> Option<Self> {
        let group = *PREAMPS.iter().find(|known| **known == group)?;
        Some(Self { group, index })
    }

    /// From the address of a preamp setting.
    fn at(path: &str) -> Option<Self> {
        let (group, rest) = path.strip_prefix("/io/in/")?.split_once('/')?;
        Self::new(group, rest.split('/').next()?.parse().ok()?)
    }
}

/// Behind the main and the alternate source. The alternate can come in at any
/// time, so both count.
type Sockets = [Option<Socket>; 2];
type Inputs = Arc<[Sockets]>;

struct Reading {
    session: Weak<OscSession>,
    began: Instant,
    inputs: Inputs,
}

#[derive(Default)]
struct State {
    reading: Option<Reading>,
    /// Counts what may have changed a source.
    changes: u64,
    unsettled: Option<Instant>,
    renewing: bool,
    /// This mixer or network does not tell a node as one text.
    single: bool,
}

#[derive(Default)]
pub(crate) struct PreampUsers {
    state: Mutex<State>,
    /// Edits that need a reading at the same time make one.
    turn: tokio::sync::Mutex<()>,
}

impl PreampUsers {
    /// Forget what an earlier connection told.
    pub(crate) fn begin(&self) {
        let mut state = self.state.lock().unwrap();
        *state = State {
            changes: state.changes + 1,
            ..State::default()
        };
    }

    /// We changed this. The mixer does not report it back to us.
    pub(crate) fn wrote(&self, addr: &str) {
        let loads = addr.starts_with("/$ctl/");
        // A whole strip or more can hold a source.
        let whole = addr.matches('/').count() <= 2;
        let source = addr.contains("/in/conn") || addr.starts_with("/io/in/USR/");
        if loads || whole || source {
            let mut state = self.state.lock().unwrap();
            state.reading = None;
            state.changes += 1;
            if loads {
                state.unsettled = Some(Instant::now() + UNSETTLED);
            }
        }
    }

    fn known(&self, session: &Arc<OscSession>) -> Option<Inputs> {
        let state = self.state.lock().unwrap();
        let last = state.reading.as_ref()?;
        let age = last.began.elapsed();
        let unsettled = state.unsettled.is_some_and(|until| last.began < until);
        let limit = if unsettled { JUST_READ } else { KNOWN };
        let current = last.session.ptr_eq(&Arc::downgrade(session));
        (current && age <= limit).then(|| last.inputs.clone())
    }

    /// Whether the reading should be made again now. True once.
    fn renews(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        let old = state.reading.as_ref();
        let due = !state.renewing && old.is_some_and(|last| last.began.elapsed() > RENEW);
        state.renewing |= due;
        due
    }

    fn forget(&self) {
        self.state.lock().unwrap().reading = None;
    }

    async fn read(&self, session: &Arc<OscSession>) -> anyhow::Result<Inputs> {
        let began = Instant::now();
        let (changes, single) = {
            let state = self.state.lock().unwrap();
            (state.changes, state.single)
        };
        let strips = (0..INPUTS).map(StripId);
        let reads: Vec<_> = strips
            .map(|strip| sockets(session, strip, single))
            .collect();
        let read = try_join_all(reads).await?;
        let texts = read.iter().any(|(_, text)| *text);
        let inputs: Inputs = read.into_iter().map(|(sockets, _)| sockets).collect();
        let mut state = self.state.lock().unwrap();
        if state.changes == changes {
            state.single = !texts;
            state.reading = Some(Reading {
                session: Arc::downgrade(session),
                began,
                inputs: inputs.clone(),
            });
        }
        Ok(inputs)
    }
}

fn is_text(msg: &OscMessage) -> bool {
    matches!(msg.args.as_slice(), [OscType::String(text)] if text.contains("grp="))
}

/// A reply starts with its value as the mixer shows it.
async fn word(session: &OscSession, path: &str) -> anyhow::Result<String> {
    let reply = session.read_with_args_timeout(path, vec![], QUERY_TIMEOUT, is_value);
    match reply.await?.args.into_iter().next() {
        Some(OscType::String(word)) => Ok(word),
        _ => anyhow::bail!("WING: unexpected reply for {path}"),
    }
}

/// The preamp of a source, also when a user patch passes it on.
async fn socket(session: &OscSession, group: &str, index: &str) -> anyhow::Result<Option<Socket>> {
    let number = |index: &str| {
        let index = index.trim().parse::<u8>();
        index.context("WING: invalid source number")
    };
    if group != PATCHES {
        if !PREAMPS.contains(&group) {
            return Ok(None);
        }
        return Ok(Socket::new(group, number(index)?));
    }
    let patch = format!("/io/in/{PATCHES}/{}/user", number(index)?);
    let group = word(session, &format!("{patch}/grp")).await?;
    if !PREAMPS.contains(&group.as_str()) {
        return Ok(None);
    }
    let index = word(session, &format!("{patch}/in")).await?;
    Ok(Socket::new(&group, number(&index)?))
}

/// The preamps of one strip, and whether one text told its sources.
async fn sockets(
    session: &OscSession,
    strip: StripId,
    single: bool,
) -> anyhow::Result<(Sockets, bool)> {
    let node = format!("{}/in/conn", root(strip)?.0);
    let text = if single {
        None
    } else {
        let all = vec![OscType::String("*".into())];
        let reply = session.read_with_args_timeout(&node, all, QUERY_TIMEOUT, is_text);
        match reply.await.ok().and_then(|msg| msg.args.into_iter().next()) {
            Some(OscType::String(text)) => Some(text),
            _ => None,
        }
    };
    if let Some(told) = text.as_deref().and_then(settings) {
        let at = |leaf: &str| told.get(leaf).copied();
        if let (Some(main), Some(input), Some(alt), Some(alt_input)) =
            (at("grp"), at("in"), at("altgrp"), at("altin"))
        {
            let main = socket(session, main, input);
            let (main, alt) = futures::try_join!(main, socket(session, alt, alt_input))?;
            return Ok(([main, alt], true));
        }
    }
    let side = |alt: &'static str| {
        let (group, index) = (format!("{node}/{alt}grp"), format!("{node}/{alt}in"));
        async move {
            let (group, index) = futures::try_join!(word(session, &group), word(session, &index))?;
            socket(session, &group, &index).await
        }
    };
    let (main, alt) = futures::try_join!(side(""), side("alt"))?;
    Ok(([main, alt], false))
}

fn members(inputs: &Inputs, strip: StripId, socket: Socket) -> Vec<StripId> {
    let strips = (0..INPUTS).map(StripId).zip(inputs.iter());
    strips
        .filter(|(other, sockets)| *other == strip || sockets.contains(&Some(socket)))
        .map(|(other, _)| other)
        .collect()
}

impl WingDriver {
    async fn preamp_inputs(&self, session: &Arc<OscSession>) -> anyhow::Result<Inputs> {
        let users = &self.preamp_users;
        if let Some(inputs) = users.known(session) {
            if edit::made().is_some() && users.renews() {
                let (users, session) = (users.clone(), session.clone());
                tokio::spawn(async move {
                    // Without an answer the next move reads for itself.
                    let _ = users.read(&session).await;
                    users.state.lock().unwrap().renewing = false;
                });
            }
            return Ok(inputs);
        }
        let _turn = tokio::time::timeout(edit::EDIT_LIMIT, users.turn.lock())
            .await
            .ok();
        match users.known(session) {
            Some(inputs) => Ok(inputs),
            None => users.read(session).await,
        }
    }

    /// Every strip that goes by the preamp of this one, itself included.
    pub(crate) async fn preamp_members(&self, strip: StripId) -> anyhow::Result<Vec<StripId>> {
        if strip.0 >= INPUTS {
            return Ok(vec![strip]);
        }
        let session = self.session()?;
        let inputs = self.preamp_inputs(&session).await?;
        let socket = match inputs[usize::from(strip.0)] {
            [Some(main), Some(alt)] if main != alt => {
                let select = self.read(&mapping(strip, "source_select")?).await?;
                if select == ParamValue::Float(1.) {
                    Some(alt)
                } else {
                    Some(main)
                }
            }
            [main, alt] => main.or(alt),
        };
        self.ensure_current(&session)?;
        Ok(match socket {
            Some(socket) => members(&inputs, strip, socket),
            None => vec![strip],
        })
    }

    /// Check who else goes by the preamp at this address, right before a write.
    pub(crate) async fn check_preamp(
        &self,
        session: &Arc<OscSession>,
        strip: StripId,
        path: &str,
        check: Check<'_>,
    ) -> anyhow::Result<()> {
        let socket = Socket::at(path).context("WING: unknown preamp address")?;
        let own = usize::from(strip.0);
        let holds = |inputs: &Inputs| {
            let sockets = inputs.get(own);
            sockets.is_some_and(|sockets| sockets.contains(&Some(socket)))
        };
        if path.ends_with("/vph") {
            // Power goes by what the mixer tells now.
            self.preamp_users.forget();
        }
        let mut inputs = self.preamp_inputs(session).await?;
        if !holds(&inputs) {
            // It has another source since then, and others may have one too.
            self.preamp_users.forget();
            inputs = self.preamp_inputs(session).await?;
            ensure!(holds(&inputs), "Input source changed; reopen the control.");
        }
        self.ensure_current(session)?;
        check(&members(&inputs, strip, socket))
    }
}
