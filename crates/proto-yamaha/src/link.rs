//! TCP link, state store, sync, heartbeats, end detection and identification.

use crate::editor::Editor;
use crate::library::{self, Library};
use crate::meters::{self, MeterPath, Meters};
use crate::models::{self, ModelFacts};
use crate::params::{self, State, SyncPart};
use crate::wire::{self, Incoming, Lines};
use crate::YamahaDriver;
use anyhow::{anyhow, bail};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate};
use openfader_transport::discovery::DiscoveredDevice;
use openfader_transport::read_only::{Access, Traffic};
use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

/// Control port of the Yamaha text protocol.
pub const PORT: u16 = 49280;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const INFO_LIMIT: Duration = Duration::from_secs(5);
const PROBE_LIMIT: Duration = Duration::from_secs(5);
const SYNC_LIMIT: Duration = Duration::from_secs(10);
const HEALTH_SILENCE: Duration = Duration::from_secs(15);
/// A quiet mixer is asked whether it is still there.
const ASK_AFTER_SILENCE: Duration = Duration::from_millis(400);
/// It also hears from us while it talks all the time.
const ASK_AFTER_LAST_SENT: Duration = Duration::from_secs(5);
/// An answer that takes longer is not expected any more.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
const IDENTITY_WAIT: Duration = Duration::from_secs(2);
const START_ATTEMPTS: u32 = 10;
const START_RETRY: Duration = Duration::from_secs(1);
const MAX_UNANSWERED: usize = 16;
/// Meter streams stop after 10 s without a request.
const METER_EVERY: Duration = Duration::from_secs(8);
/// Ranks of waiting commands.
const RANKS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StateKey {
    pub address: &'static str,
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InfoField {
    ProductName,
    Version,
    DeviceName,
}

impl InfoField {
    fn index(self) -> usize {
        match self {
            InfoField::ProductName => 0,
            InfoField::Version => 1,
            InfoField::DeviceName => 2,
        }
    }

    fn command(self) -> &'static str {
        match self {
            InfoField::ProductName => "productname",
            InfoField::Version => "version",
            InfoField::DeviceName => "devicename",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeField {
    Clql,
    Dm7,
    Input119,
    Input71,
    Input63,
    Input47,
    Mix23,
    Dca,
    Input40,
    Gain,
    Matrices,
}

impl ProbeField {
    fn index(self) -> usize {
        match self {
            ProbeField::Clql => 0,
            ProbeField::Dm7 => 1,
            ProbeField::Input119 => 2,
            ProbeField::Input71 => 3,
            ProbeField::Input63 => 4,
            ProbeField::Input47 => 5,
            ProbeField::Mix23 => 6,
            ProbeField::Dca => 7,
            ProbeField::Input40 => 8,
            ProbeField::Gain => 9,
            ProbeField::Matrices => 10,
        }
    }

    fn place(self) -> (&'static str, u16) {
        match self {
            ProbeField::Clql => ("MIXER:Current/MuteMaster/On", 7),
            ProbeField::Dm7 => ("MIXER:Current/MuteGrpCtrl/On", 11),
            ProbeField::Input119 => ("MIXER:Current/InCh/Fader/Level", 119),
            ProbeField::Input71 => ("MIXER:Current/InCh/Fader/Level", 71),
            ProbeField::Input63 => ("MIXER:Current/InCh/Fader/Level", 63),
            ProbeField::Input47 => ("MIXER:Current/InCh/Fader/Level", 47),
            ProbeField::Mix23 => ("MIXER:Current/Mix/Fader/Level", 23),
            ProbeField::Dca => ("MIXER:Current/DCA/Fader/On", 0),
            ProbeField::Input40 => ("MIXER:Current/InCh/Fader/On", 39),
            ProbeField::Gain => ("IO:Current/InCh/HAGain", 0),
            ProbeField::Matrices => ("MIXER:Current/Mtrx/Fader/On", 0),
        }
    }
}

/// When the answer about the current scene makes us read every value again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneCurrentRead {
    Quiet,
    Always,
    /// Only when it is another scene than this one.
    IfChanged(Option<u32>),
}

#[derive(Clone, Debug)]
enum Pending {
    Get {
        key: StateKey,
        initial: bool,
    },
    Set {
        key: StateKey,
    },
    Info(InfoField),
    Probe(ProbeField),
    Meter(MeterPath),
    RunMode,
    ScpMode,
    SceneInfo {
        command: &'static str,
        name: &'static str,
        number: u16,
        slot: u16,
        text: bool,
    },
    SceneCurrent {
        command: &'static str,
        name: &'static str,
        read: SceneCurrentRead,
    },
    SceneRecall {
        command: &'static str,
        name: &'static str,
        number: u16,
        slot: u16,
        banks: &'static [&'static str],
        text: bool,
    },
    SceneStore {
        command: &'static str,
        name: &'static str,
        number: u16,
        slot: u16,
        banks: &'static [&'static str],
        text: bool,
    },
}

fn scene_bank(facts: &ModelFacts, name: &str) -> Option<usize> {
    facts.scene_names.iter().position(|known| *known == name)
}

fn scene_number_matches(token: &str, number: u16, text: bool) -> bool {
    if text {
        token
            .strip_suffix(".00")
            .and_then(|whole| whole.parse::<u16>().ok())
            == Some(number)
    } else {
        token.parse::<u16>().ok() == Some(number)
    }
}

fn scene_answer_matches(
    fields: &[String],
    name: &str,
    number: u16,
    banks: &[&str],
    text: bool,
) -> bool {
    let Some(first) = fields.first() else {
        return true;
    };
    if !banks.contains(&first.as_str()) {
        return true;
    }
    first.as_str() == name
        && fields
            .get(1)
            .is_some_and(|token| scene_number_matches(token, number, text))
}

impl Pending {
    fn key(&self) -> Option<StateKey> {
        match self {
            Pending::Get { key, .. } | Pending::Set { key, .. } => Some(*key),
            _ => None,
        }
    }

    fn command(&self) -> &'static str {
        match self {
            Pending::Get { .. } | Pending::Probe(_) => "get",
            Pending::Set { .. } => "set",
            Pending::Info(_) => "devinfo",
            Pending::Meter(_) => "mtrstart",
            Pending::RunMode => "devstatus",
            Pending::ScpMode => "scpmode",
            Pending::SceneInfo { command, .. }
            | Pending::SceneCurrent { command, .. }
            | Pending::SceneRecall { command, .. }
            | Pending::SceneStore { command, .. } => command,
        }
    }

    /// Whether an answer with these words belongs to this command.
    fn answered_by(&self, action: &str, fields: &[String]) -> bool {
        let word = |n: usize| fields.get(n).map_or("", String::as_str);
        let at = |address: &str, x: u16| word(0) == address && word(1).parse() == Ok(x);
        action == self.command()
            && match self {
                Pending::Get { key, .. } | Pending::Set { key } => {
                    at(key.address, key.x) && word(2).parse() == Ok(key.y)
                }
                Pending::Probe(field) => at(field.place().0, field.place().1),
                Pending::Info(field) => word(0) == field.command(),
                Pending::Meter(path) => fields
                    .first()
                    .is_none_or(|field| field.as_str() == path.address()),
                Pending::RunMode | Pending::ScpMode => true,
                Pending::SceneInfo {
                    name, number, text, ..
                } => word(0) == *name && scene_number_matches(word(1), *number, *text),
                Pending::SceneCurrent { name, .. } => word(0) == *name,
                Pending::SceneRecall {
                    name,
                    number,
                    banks,
                    text,
                    ..
                }
                | Pending::SceneStore {
                    name,
                    number,
                    banks,
                    text,
                    ..
                } => scene_answer_matches(fields, name, *number, banks, *text),
            }
    }

    /// Changes go first, names of scenes last.
    fn rank(&self) -> usize {
        match self {
            Pending::Meter(_) => 1,
            Pending::Get { .. } => 2,
            Pending::SceneInfo { .. } => 3,
            _ => 0,
        }
    }

    fn read_only_allowed(&self) -> bool {
        !matches!(
            self,
            Pending::Set { .. } | Pending::SceneRecall { .. } | Pending::SceneStore { .. }
        )
    }
}

struct Queued {
    pending: Pending,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct OutboundInner {
    /// What waits, one queue for each rank.
    pending: [VecDeque<Queued>; RANKS],
    /// The values that wait to be asked for or changed.
    waiting: HashSet<StateKey>,
    outstanding: VecDeque<(Instant, Pending)>,
}

struct Outbound {
    inner: Mutex<OutboundInner>,
    ready: Notify,
}

impl Default for Outbound {
    fn default() -> Self {
        Self {
            inner: Mutex::new(OutboundInner::default()),
            ready: Notify::new(),
        }
    }
}

impl Outbound {
    /// Puts a command behind everything of the same or an earlier rank.
    fn insert(inner: &mut OutboundInner, pending: Pending, bytes: Vec<u8>) {
        inner.waiting.extend(pending.key());
        inner.pending[pending.rank()].push_back(Queued { pending, bytes });
    }

    fn queue(&self, pending: Pending, bytes: Vec<u8>) {
        Self::insert(&mut self.inner.lock().unwrap(), pending, bytes);
        self.ready.notify_one();
    }

    fn queue_get(&self, key: StateKey, initial: bool, bytes: Vec<u8>) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.waiting.contains(&key) {
            return false;
        }
        Self::insert(&mut inner, Pending::Get { key, initial }, bytes);
        drop(inner);
        self.ready.notify_one();
        true
    }

    /// The newest value takes the place of one that still waits, and makes
    /// asking for the old one needless.
    fn queue_set(&self, key: StateKey, bytes: Vec<u8>) {
        let mut inner = self.inner.lock().unwrap();
        let set = Pending::Set { key };
        let rank = set.rank();
        let same = |queued: &Queued| queued.pending.key() == Some(key);
        if let Some(index) = inner.pending[rank].iter().position(same) {
            inner.pending[rank][index].bytes = bytes;
        } else {
            if inner.waiting.contains(&key) {
                inner
                    .pending
                    .iter_mut()
                    .for_each(|queue| queue.retain(|queued| !same(queued)));
            }
            Self::insert(&mut inner, set, bytes);
        }
        drop(inner);
        self.ready.notify_one();
    }

    fn queue_meter(&self, path: MeterPath, bytes: Vec<u8>) {
        let mut inner = self.inner.lock().unwrap();
        let same = |pending: &Pending| matches!(pending, Pending::Meter(queued) if *queued == path);
        if inner
            .pending
            .iter()
            .flatten()
            .any(|queued| same(&queued.pending))
            || inner.outstanding.iter().any(|(_, pending)| same(pending))
        {
            return;
        }
        Self::insert(&mut inner, Pending::Meter(path), bytes);
        drop(inner);
        self.ready.notify_one();
    }

    fn next_to_send(&self) -> Option<Vec<u8>> {
        let mut inner = self.inner.lock().unwrap();
        if inner.outstanding.len() >= MAX_UNANSWERED {
            return None;
        }
        let queued = inner.pending.iter_mut().find_map(VecDeque::pop_front)?;
        if let Some(key) = queued.pending.key() {
            inner.waiting.remove(&key);
        }
        inner
            .outstanding
            .push_back((Instant::now(), queued.pending));
        Some(queued.bytes)
    }

    /// Books the question whether the mixer is there, one at a time.
    fn ask_presence(&self) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let asked = |(_, pending): &(Instant, Pending)| matches!(pending, Pending::RunMode);
        if inner.outstanding.len() >= MAX_UNANSWERED || inner.outstanding.iter().any(asked) {
            return false;
        }
        inner
            .outstanding
            .push_back((Instant::now(), Pending::RunMode));
        true
    }

    /// Takes the command that a line answers. An error only names the command,
    /// so there it is the oldest one.
    fn take_answered(&self, belongs: impl Fn(&Pending) -> bool) -> Option<Pending> {
        let mut inner = self.inner.lock().unwrap();
        let found = inner
            .outstanding
            .iter()
            .position(|(_, pending)| belongs(pending))?;
        inner.outstanding.remove(found).map(|(_, pending)| pending)
    }

    /// Whether a change of ours is on its way. What the mixer says about the
    /// value until then is older.
    fn writes(&self, address: &str, x: u16, y: u16) -> bool {
        let inner = self.inner.lock().unwrap();
        // Changes wait in the first rank.
        let queued = inner.pending[0].iter().map(|queued| &queued.pending);
        let sent = inner.outstanding.iter().map(|(_, pending)| pending);
        queued.chain(sent).any(|pending| match pending {
            Pending::Set { key } => key.address == address && key.x == x && key.y == y,
            _ => false,
        })
    }

    /// Gives up on answers that did not come and returns what expired.
    fn expire(&self) -> Vec<Pending> {
        let mut inner = self.inner.lock().unwrap();
        let current = std::mem::take(&mut inner.outstanding);
        let mut expired = Vec::new();
        for (at, pending) in current {
            if at.elapsed() < ANSWER_LIMIT {
                inner.outstanding.push_back((at, pending));
            } else {
                expired.push(pending);
            }
        }
        expired
    }

    fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.pending.iter_mut().for_each(VecDeque::clear);
        inner.waiting.clear();
        inner.outstanding.clear();
    }
}

#[derive(Default)]
struct Progress {
    info_done: [bool; 3],
    productname: Option<String>,
    version: Option<String>,
    probes: [Option<bool>; 11],
    initial_pending: usize,
    facts: Option<ModelFacts>,
}

impl Progress {
    fn arrived(&mut self, count: usize) {
        self.initial_pending = self.initial_pending.saturating_sub(count);
    }
}

/// What the connection and its two tasks work on together.
pub(crate) struct Shared {
    store: Mutex<State>,
    progress: Mutex<Progress>,
    last_received: Mutex<Instant>,
    ended: AtomicBool,
    ready: AtomicBool,
    outbound: Outbound,
    pub(crate) meters: Meters,
    pub(crate) library: Mutex<Library>,
    editor_refresh: Arc<Notify>,
    updates: broadcast::Sender<ParamUpdate>,
    traffic: Arc<Traffic>,
    stop: watch::Sender<bool>,
}

pub(crate) struct Live {
    pub(crate) facts: ModelFacts,
    pub(crate) info: MixerInfo,
    pub(crate) addr: String,
    pub(crate) editor: Option<Editor>,
    shared: Arc<Shared>,
    read_task: JoinHandle<()>,
    write_task: Option<JoinHandle<()>>,
    access: Access,
    hold: Arc<AtomicBool>,
}

impl std::ops::Deref for Live {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.read_task.abort();
        if let Some(task) = self.write_task.take() {
            task.abort();
        }
    }
}

impl Live {
    pub(crate) async fn open(
        addr: &str,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
    ) -> anyhow::Result<Self> {
        let authority = normalize_addr(addr)?;
        let stream =
            match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&authority)).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => bail!("yamaha: cannot connect to {authority}: {error}"),
                Err(_) => bail!("yamaha: no answer from {authority}"),
            };
        let (mut read_half, mut write_half) = stream.into_split();
        let traffic = Arc::new(Traffic::default());
        let carry = handshake(&mut write_half, &mut read_half, &traffic).await?;
        let (stop, stop_rx) = watch::channel(false);
        let shared = Arc::new(Shared {
            store: Mutex::new(State::default()),
            progress: Mutex::new(Progress::default()),
            last_received: Mutex::new(Instant::now()),
            ended: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            outbound: Outbound::default(),
            meters: Meters::new(),
            library: Mutex::new(Library::new()),
            editor_refresh: Arc::new(Notify::new()),
            updates,
            traffic,
            stop,
        });
        let write_task = tokio::spawn(writer_task(write_half, shared.clone(), stop_rx.clone()));
        let read_task = tokio::spawn(reader_task(read_half, shared.clone(), stop_rx, carry));
        let mut live = Live {
            facts: *models::offline(),
            info: MixerInfo {
                name: models::display_name(models::offline().name),
                model: models::offline().name.to_string(),
                firmware: String::new(),
                addr: authority.clone(),
            },
            addr: authority,
            editor: None,
            shared,
            read_task,
            write_task: Some(write_task),
            access,
            hold,
        };
        live.bootstrap().await?;
        Ok(live)
    }

    async fn bootstrap(&mut self) -> anyhow::Result<()> {
        for field in [
            InfoField::ProductName,
            InfoField::Version,
            InfoField::DeviceName,
        ] {
            let bytes = wire::devinfo(field.command()).into_bytes();
            self.queue(Pending::Info(field), bytes)?;
        }
        self.wait_info(Instant::now() + INFO_LIMIT).await?;
        let productname = self
            .progress
            .lock()
            .unwrap()
            .productname
            .clone()
            .unwrap_or_default();
        let mut facts = if let Some(facts) = models::identify(&productname) {
            *facts
        } else if models::dm7_probe_needed(&productname) {
            let inputs_119 = self.probe(ProbeField::Input119).await?;
            *models::from_dm7_inputs(inputs_119)
        } else {
            self.probe_fallback(&productname).await?
        };
        let has_matrices = self.probe(ProbeField::Matrices).await?;
        if !has_matrices {
            facts.matrices = 0;
        }
        {
            let mut progress = self.progress.lock().unwrap();
            progress.facts = Some(facts);
        }
        let requests = params::sync_requests(&facts, SyncPart::Ready);
        self.progress.lock().unwrap().initial_pending = requests.len();
        for request in requests {
            let bytes = wire::get(request.resolved.address, request.x, request.y).into_bytes();
            if !self.queue_get(request.key, true, bytes)? {
                let mut progress = self.progress.lock().unwrap();
                progress.arrived(1);
            }
        }
        self.wait_initial().await?;
        let firmware = self
            .progress
            .lock()
            .unwrap()
            .version
            .clone()
            .unwrap_or_default();
        self.facts = facts;
        let binary_addr = if facts.editor_connection {
            crate::editor::link::editor_addr(&self.addr)
        } else {
            None
        };
        let sysex_addr = if facts.sysex_connection {
            crate::editor::sysex::addr(&self.addr)
        } else {
            None
        };
        let refresh = self.shared.editor_refresh.clone();
        if let Some(addr) = binary_addr {
            self.editor = Some(Editor::spawn_binary(
                addr,
                facts,
                self.updates.clone(),
                self.traffic.clone(),
                self.stop.subscribe(),
            ));
        } else if let Some(addr) = sysex_addr {
            self.editor = Some(Editor::spawn_sysex(
                addr,
                facts,
                self.updates.clone(),
                self.traffic.clone(),
                self.stop.subscribe(),
                refresh,
            ));
        }
        self.info = MixerInfo {
            name: models::display_name(facts.name),
            model: facts.name.to_string(),
            firmware,
            addr: self.addr.clone(),
        };
        self.ready.store(true, Ordering::Release);
        self.outbound.ready.notify_one();
        for request in params::sync_requests(&facts, SyncPart::Later) {
            let bytes = wire::get(request.resolved.address, request.x, request.y).into_bytes();
            self.queue_get(request.key, false, bytes)?;
        }
        self.start_library()?;
        Ok(())
    }

    fn start_library(&self) -> anyhow::Result<()> {
        if self.facts.scene_text {
            self.queue(Pending::ScpMode, b"scpmode sstype \"text\"\n".to_vec())?;
        }
        self.library.lock().unwrap().start_names(&self.facts);
        self.request_scene_currents()?;
        self.dispatch_scene_names();
        Ok(())
    }

    async fn probe_fallback(&self, productname: &str) -> anyhow::Result<ModelFacts> {
        let clql = self.probe(ProbeField::Clql).await?;
        if clql {
            let input_71 = self.probe(ProbeField::Input71).await?;
            let input_63 = !input_71 && self.probe(ProbeField::Input63).await?;
            let input_47 = !input_71 && !input_63 && self.probe(ProbeField::Input47).await?;
            let mix_23 = input_63 && self.probe(ProbeField::Mix23).await?;
            return Ok(*models::from_clql_probe(
                input_71, input_63, input_47, mix_23,
            ));
        }
        let dm7 = self.probe(ProbeField::Dm7).await?;
        if dm7 {
            let inputs_119 = self.probe(ProbeField::Input119).await?;
            return Ok(*models::from_dm7_inputs(inputs_119));
        }
        let tf = self.probe(ProbeField::Dca).await?;
        if tf {
            let forty = self.probe(ProbeField::Input40).await?;
            return Ok(*models::from_tf_inputs(forty));
        }
        let dm3 = self.probe(ProbeField::Gain).await?;
        if dm3 {
            return Ok(*models::dm3());
        }
        bail!(
            "{}",
            openfader_core::unsupported_model(models::FAMILY, productname)
        )
    }

    async fn probe(&self, field: ProbeField) -> anyhow::Result<bool> {
        let (address, x) = field.place();
        let bytes = wire::get(address, x, 0).into_bytes();
        self.queue(Pending::Probe(field), bytes)?;
        let deadline = Instant::now() + PROBE_LIMIT;
        loop {
            if let Some(result) = self.progress.lock().unwrap().probes[field.index()] {
                return Ok(result);
            }
            if self.ended.load(Ordering::Acquire) {
                bail!("yamaha: connection closed before the mixer answered");
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn wait_info(&self, deadline: Instant) -> anyhow::Result<()> {
        loop {
            if self
                .progress
                .lock()
                .unwrap()
                .info_done
                .iter()
                .all(|done| *done)
            {
                return Ok(());
            }
            if self.ended.load(Ordering::Acquire) {
                bail!("yamaha: connection closed before the mixer answered");
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn wait_initial(&self) -> anyhow::Result<()> {
        let mut before = usize::MAX;
        let mut deadline = Instant::now() + SYNC_LIMIT;
        loop {
            let left = self.progress.lock().unwrap().initial_pending;
            if left == 0 {
                return Ok(());
            }
            if left < before {
                before = left;
                deadline = Instant::now() + SYNC_LIMIT;
            }
            if self.ended.load(Ordering::Acquire) {
                bail!("yamaha: connection closed before the mixer state arrived");
            }
            if Instant::now() >= deadline {
                bail!("yamaha: initial state did not arrive in time");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.store.lock().unwrap()
    }

    pub(crate) fn admit_write(&self) -> anyhow::Result<()> {
        if self.hold.load(Ordering::Acquire) {
            bail!("yamaha: writes are held until the mixer is confirmed");
        }
        if self.ended.load(Ordering::Acquire) {
            bail!("yamaha: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly {
            self.traffic.count_refused();
            bail!("yamaha: this connection only reads the mixer");
        }
        Ok(())
    }

    fn queue(&self, pending: Pending, bytes: Vec<u8>) -> anyhow::Result<()> {
        if self.ended.load(Ordering::Acquire) {
            bail!("yamaha: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly && !pending.read_only_allowed() {
            self.traffic.count_refused();
            bail!("yamaha: this connection only reads the mixer");
        }
        self.outbound.queue(pending, bytes);
        Ok(())
    }

    fn queue_get(&self, key: StateKey, initial: bool, bytes: Vec<u8>) -> anyhow::Result<bool> {
        if self.ended.load(Ordering::Acquire) {
            bail!("yamaha: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly
            && !wire::read_only_allowed(std::str::from_utf8(&bytes).unwrap_or(""))
        {
            self.traffic.count_refused();
            bail!("yamaha: this connection only reads the mixer");
        }
        Ok(self.outbound.queue_get(key, initial, bytes))
    }

    pub(crate) fn queue_set(&self, key: StateKey, bytes: Vec<u8>) -> anyhow::Result<()> {
        if self.ended.load(Ordering::Acquire) {
            bail!("yamaha: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly {
            self.traffic.count_refused();
            bail!("yamaha: this connection only reads the mixer");
        }
        self.outbound.queue_set(key, bytes);
        Ok(())
    }

    pub(crate) fn request_scene_currents(&self) -> anyhow::Result<()> {
        let facts = self.facts;
        for &name in facts.scene_names {
            let bytes = format!("{} {name}\n", facts.scene_current).into_bytes();
            self.queue(
                Pending::SceneCurrent {
                    command: facts.scene_current,
                    name,
                    read: SceneCurrentRead::Quiet,
                },
                bytes,
            )?;
        }
        Ok(())
    }

    pub(crate) fn queue_scene_recall(&self, slot: u16) -> anyhow::Result<()> {
        let facts = self.facts;
        let place = facts
            .scene_ref(slot)
            .ok_or_else(|| anyhow!("yamaha: scene {slot} out of range"))?;
        let name = facts
            .scene_target(place.bank)
            .ok_or_else(|| anyhow!("yamaha: scene {slot} has no bank"))?;
        let number = facts.scene_number_text(place.number);
        let bytes = format!("{} {name} {number}\n", facts.scene_recall).into_bytes();
        self.queue(
            Pending::SceneRecall {
                command: facts.scene_recall,
                name,
                number: place.number,
                slot,
                banks: facts.scene_names,
                text: facts.scene_text,
            },
            bytes,
        )
    }

    pub(crate) fn queue_scene_store(&self, slot: u16) -> anyhow::Result<()> {
        let facts = self.facts;
        let place = facts
            .scene_ref(slot)
            .ok_or_else(|| anyhow!("yamaha: scene {slot} out of range"))?;
        let name = facts
            .scene_target(place.bank)
            .ok_or_else(|| anyhow!("yamaha: scene {slot} has no bank"))?;
        let number = facts.scene_number_text(place.number);
        let bytes = format!("{} {name} {number}\n", facts.scene_store).into_bytes();
        self.queue(
            Pending::SceneStore {
                command: facts.scene_store,
                name,
                number: place.number,
                slot,
                banks: facts.scene_names,
                text: facts.scene_text,
            },
            bytes,
        )
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    fn silent_for(&self) -> Duration {
        self.last_received.lock().unwrap().elapsed()
    }

    pub(crate) async fn close(mut self) {
        self.ended.store(true, Ordering::Release);
        let _ = self.stop.send(true);
        self.read_task.abort();
        if let Some(task) = self.write_task.take() {
            let _ = tokio::time::timeout(SEND_LIMIT, task).await;
        }
    }
}

async fn send_bytes<W: AsyncWrite + Unpin>(sink: &mut W, bytes: &[u8], traffic: &Traffic) -> bool {
    match tokio::time::timeout(SEND_LIMIT, sink.write_all(bytes)).await {
        Ok(Ok(())) => {
            traffic.count_sent();
            true
        }
        _ => false,
    }
}

async fn writer_task(
    mut sink: OwnedWriteHalf,
    shared: Arc<Shared>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut last_sent = Instant::now();
    let mut last_meter_request: Option<Instant> = None;
    'write: loop {
        if shared.ready.load(Ordering::Acquire)
            && last_meter_request.is_none_or(|at| at.elapsed() >= METER_EVERY)
        {
            let facts = { shared.progress.lock().unwrap().facts };
            if let Some(facts) = facts {
                for path in meters::paths(&facts) {
                    if shared.meters.refused(path) {
                        continue;
                    }
                    shared
                        .outbound
                        .queue_meter(path, path.start_command().into_bytes());
                }
                last_meter_request = Some(Instant::now());
            }
        }
        while let Some(bytes) = shared.outbound.next_to_send() {
            if !send_bytes(&mut sink, &bytes, &shared.traffic).await {
                break 'write;
            }
            last_sent = Instant::now();
        }
        let expired = shared.outbound.expire();
        let mut missed = 0;
        let mut names_expired = false;
        for pending in expired {
            match pending {
                Pending::Get { initial: true, .. } => missed += 1,
                Pending::SceneInfo { slot, .. } => {
                    shared.library.lock().unwrap().name_expired(slot);
                    names_expired = true;
                }
                _ => {}
            }
        }
        shared.progress.lock().unwrap().arrived(missed);
        if names_expired {
            shared.dispatch_scene_names();
        }
        let quiet = shared.last_received.lock().unwrap().elapsed();
        let due = quiet >= ASK_AFTER_SILENCE || last_sent.elapsed() >= ASK_AFTER_LAST_SENT;
        if due && shared.outbound.ask_presence() {
            if !send_bytes(
                &mut sink,
                wire::devstatus_runmode().as_bytes(),
                &shared.traffic,
            )
            .await
            {
                break 'write;
            }
            last_sent = Instant::now();
        }
        tokio::select! {
            _ = tokio::time::sleep(ASK_AFTER_SILENCE / 2) => {}
            _ = shared.outbound.ready.notified() => {}
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break 'write;
                }
            }
        }
    }
    shared.end();
    let _ = tokio::time::timeout(SEND_LIMIT, sink.shutdown()).await;
}

async fn reader_task(
    mut stream: OwnedReadHalf,
    shared: Arc<Shared>,
    mut stop_rx: watch::Receiver<bool>,
    initial: Vec<u8>,
) {
    let mut lines = Lines::from_pending(initial);
    let mut buffer = [0_u8; 2048];
    loop {
        while let Some(line) = lines.next_line() {
            *shared.last_received.lock().unwrap() = Instant::now();
            shared.handle_line(&line);
        }
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
            read = stream.read(&mut buffer) => {
                match read {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        *shared.last_received.lock().unwrap() = Instant::now();
                        lines.push(&buffer[..count]);
                    }
                }
            }
        }
    }
    shared.end();
}

fn state_fields(fields: &[String]) -> Option<(&str, u16, u16, &str)> {
    if fields.len() < 4 {
        return None;
    }
    let x = fields[1].parse::<u16>().ok()?;
    let y = fields[2].parse::<u16>().ok()?;
    Some((fields[0].as_str(), x, y, fields[3].as_str()))
}

impl Shared {
    /// Nothing is sent or awaited any more.
    fn end(&self) {
        self.ended.store(true, Ordering::Release);
        self.outbound.clear();
        let _ = self.stop.send(true);
    }

    fn ask_all(&self, facts: &ModelFacts) {
        self.editor_refresh.notify_one();
        for part in [SyncPart::Ready, SyncPart::Later] {
            for request in params::sync_requests(facts, part) {
                let bytes = wire::get(request.resolved.address, request.x, request.y).into_bytes();
                self.outbound.queue_get(request.key, false, bytes);
            }
        }
    }

    fn ask_scene_current(&self, facts: &ModelFacts, name: &'static str, read: SceneCurrentRead) {
        let command = facts.scene_current;
        self.outbound.queue(
            Pending::SceneCurrent {
                command,
                name,
                read,
            },
            format!("{command} {name}\n").into_bytes(),
        );
    }

    pub(crate) fn dispatch_scene_names(&self) {
        let facts = self.progress.lock().unwrap().facts;
        let Some(facts) = facts else {
            return;
        };
        loop {
            let next = self.library.lock().unwrap().next_name();
            let Some(slot) = next else {
                break;
            };
            let Some(place) = facts.scene_ref(slot) else {
                continue;
            };
            let Some(name) = facts.scene_target(place.bank) else {
                continue;
            };
            let number = facts.scene_number_text(place.number);
            let bytes = format!("{} {name} {number}\n", facts.scene_info).into_bytes();
            self.outbound.queue(
                Pending::SceneInfo {
                    command: facts.scene_info,
                    name,
                    number: place.number,
                    slot,
                    text: facts.scene_text,
                },
                bytes,
            );
        }
    }

    fn take_value(&self, facts: Option<&ModelFacts>, fields: &[String]) {
        let (Some(facts), Some((address, x, y, token))) = (facts, state_fields(fields)) else {
            return;
        };
        let Some(resolved) = params::resolved_by_address(facts, address) else {
            return;
        };
        let Some(raw) = params::parse_wire_value(resolved.row.codec, token) else {
            return;
        };
        let key = params::state_key(resolved.address, x, y);
        self.library.lock().unwrap().value_arrived(key);
        let found = {
            let mut state = self.store.lock().unwrap();
            if self.outbound.writes(address, x, y) {
                return;
            }
            params::apply_raw(&mut state, facts, resolved, x, y, raw)
        };
        if self.ready.load(Ordering::Acquire) {
            params::announce(&self.updates, found);
        }
    }

    /// The mixer says that it recalled a scene.
    fn scene_recalled(&self, facts: Option<&ModelFacts>, slot: u16) {
        let Some(facts) = facts else {
            return;
        };
        if self.library.lock().unwrap().scene_named(facts, slot) {
            self.ask_all(facts);
        }
    }

    fn handle_line(&self, line: &str) {
        let facts = self.progress.lock().unwrap().facts;
        let facts = facts.as_ref();
        if self.meters.accept_line(line, facts) {
            return;
        }
        match wire::parse(line) {
            Some(Incoming::Answer { action, fields }) => self.answered(facts, &action, &fields),
            Some(Incoming::Error { command }) => self.refused(&command),
            Some(Incoming::Notify { action, fields }) => {
                if action == "set" {
                    self.take_value(facts, &fields);
                } else if let Some(facts) = facts {
                    if action == facts.scene_current {
                        let place = library::parse_scene_ref(facts, &fields);
                        let bank = place
                            .map(|scene| usize::from(scene.bank))
                            .or_else(|| {
                                fields
                                    .first()
                                    .and_then(|word| scene_bank(facts, word.as_str()))
                            });
                        let slot = place.and_then(|scene| facts.scene_slot(scene));
                        {
                            let mut library = self.library.lock().unwrap();
                            if let Some(bank) = bank {
                                if slot.is_some() || facts.scene_text {
                                    library.scene_loaded(bank, slot.map(u32::from));
                                }
                            }
                            if let Some(slot) = slot {
                                library.scene_named(facts, slot);
                            }
                        }
                        self.ask_all(facts);
                    } else if action == facts.scene_recall {
                        if let Some(scene) = library::parse_scene_ref(facts, &fields) {
                            if let Some(slot) = facts.scene_slot(scene) {
                                self.scene_recalled(Some(facts), slot);
                            }
                        }
                    } else if facts.scene_index_notice == Some(action.as_str()) {
                        let bank = fields.first().and_then(|word| {
                            facts
                                .scene_names
                                .iter()
                                .copied()
                                .find(|known| *known == word.as_str())
                        });
                        if let Some(name) = bank {
                            self.ask_scene_current(facts, name, SceneCurrentRead::Always);
                        }
                    } else if facts.scene_store_notice && action == facts.scene_store {
                        let before = {
                            let mut library = self.library.lock().unwrap();
                            let before = library.shown_current();
                            library.begin_refresh();
                            before
                        };
                        for &name in facts.scene_names {
                            self.ask_scene_current(
                                facts,
                                name,
                                SceneCurrentRead::IfChanged(before),
                            );
                        }
                        self.dispatch_scene_names();
                    }
                }
            }
            None => {}
        }
    }

    fn answered(&self, facts: Option<&ModelFacts>, action: &str, fields: &[String]) {
        let pending = self
            .outbound
            .take_answered(|pending| pending.answered_by(action, fields));
        self.outbound.ready.notify_one();
        if matches!(action, "get" | "set") {
            self.take_value(facts, fields);
        }
        match pending {
            Some(Pending::Get { initial: true, .. }) => self.progress.lock().unwrap().arrived(1),
            Some(Pending::Probe(field)) => {
                self.progress.lock().unwrap().probes[field.index()] = Some(true);
            }
            Some(Pending::Info(field)) => {
                let text = fields.get(1).cloned();
                let mut progress = self.progress.lock().unwrap();
                match field {
                    InfoField::ProductName => progress.productname = text,
                    InfoField::Version => progress.version = text,
                    InfoField::DeviceName => {}
                }
                progress.info_done[field.index()] = true;
            }
            Some(Pending::SceneInfo { slot, .. }) => {
                let name = library::parse_scene_name(fields);
                self.library.lock().unwrap().name_received(slot, name);
                self.dispatch_scene_names();
            }
            Some(Pending::SceneCurrent { name, read, .. }) => {
                if let Some(facts) = facts {
                    let bank = scene_bank(facts, name);
                    let slot = library::parse_scene_ref(facts, fields)
                        .and_then(|scene| facts.scene_slot(scene));
                    let current = {
                        let mut library = self.library.lock().unwrap();
                        if let Some(bank) = bank {
                            let slot = slot.map(u32::from);
                            let updated = slot.is_some() || facts.scene_text;
                            match read {
                                SceneCurrentRead::Quiet => {
                                    if updated {
                                        library.scene_current(bank, slot);
                                    }
                                }
                                SceneCurrentRead::Always => {
                                    if updated {
                                        library.scene_loaded(bank, slot);
                                    }
                                }
                                SceneCurrentRead::IfChanged(_) => {
                                    if updated && library.scene_current(bank, slot) {
                                        library.scene_loaded(bank, slot);
                                    }
                                }
                            }
                        }
                        library.shown_current()
                    };
                    match read {
                        SceneCurrentRead::Quiet => {}
                        SceneCurrentRead::Always => self.ask_all(facts),
                        SceneCurrentRead::IfChanged(before) => {
                            if current != before {
                                self.ask_all(facts);
                            }
                        }
                    }
                }
            }
            Some(Pending::SceneRecall { slot, .. }) => self.scene_recalled(facts, slot),
            Some(Pending::SceneStore { slot, .. }) => {
                self.library.lock().unwrap().store_confirmed(slot);
                self.dispatch_scene_names();
            }
            _ => {}
        }
    }

    fn refused(&self, command: &str) {
        let pending = self
            .outbound
            .take_answered(|pending| pending.command() == command);
        self.outbound.ready.notify_one();
        match pending {
            Some(Pending::Get { key, initial }) => {
                params::refuse_key(&mut self.store.lock().unwrap(), key);
                self.library.lock().unwrap().value_arrived(key);
                self.progress.lock().unwrap().arrived(usize::from(initial));
            }
            // The mixer kept its own value.
            Some(Pending::Set { key }) => {
                let bytes = wire::get(key.address, key.x, key.y).into_bytes();
                self.outbound.queue_get(key, false, bytes);
            }
            Some(Pending::Info(field)) => {
                self.progress.lock().unwrap().info_done[field.index()] = true;
            }
            Some(Pending::Probe(field)) => {
                self.progress.lock().unwrap().probes[field.index()] = Some(false);
            }
            Some(Pending::Meter(path)) => self.meters.refuse(path),
            Some(Pending::SceneInfo { slot, .. }) => {
                let name = String::new();
                self.library.lock().unwrap().name_received(slot, name);
                self.dispatch_scene_names();
            }
            Some(Pending::SceneRecall { .. }) => {
                let message = "The mixer refused the scene recall.";
                self.library.lock().unwrap().recall_refused(message);
            }
            Some(Pending::SceneStore { .. }) => {
                let message = "The mixer refused the scene store.";
                self.library.lock().unwrap().store_refused(message);
            }
            Some(Pending::SceneCurrent { .. } | Pending::ScpMode | Pending::RunMode) | None => {}
        }
    }
}

async fn handshake(
    sink: &mut OwnedWriteHalf,
    source: &mut OwnedReadHalf,
    traffic: &Traffic,
) -> anyhow::Result<Vec<u8>> {
    let mut lines = Lines::new();
    let mut buffer = [0_u8; 2048];
    for _ in 0..START_ATTEMPTS {
        if !send_bytes(sink, wire::devstatus_runmode().as_bytes(), traffic).await {
            bail!("yamaha: cannot send to the mixer");
        }
        let retry_at = tokio::time::Instant::now() + START_RETRY;
        let mut other = false;
        loop {
            while let Some(line) = lines.next_line() {
                match wire::parse(&line) {
                    Some(Incoming::Answer { action, fields, .. })
                        if action == "devstatus"
                            && fields.first().map(String::as_str) == Some("runmode") =>
                    {
                        let mode = fields.get(1).map(String::as_str).unwrap_or("");
                        if mode == "normal" {
                            return Ok(lines.into_pending());
                        }
                        other = true;
                    }
                    Some(Incoming::Error { command }) if command == "devstatus" => {
                        other = true;
                    }
                    _ => {}
                }
            }
            if other {
                let now = tokio::time::Instant::now();
                if now < retry_at {
                    tokio::time::sleep_until(retry_at).await;
                }
                break;
            }
            let now = tokio::time::Instant::now();
            if now >= retry_at {
                break;
            }
            let remaining = retry_at - now;
            match tokio::time::timeout(remaining, source.read(&mut buffer)).await {
                Ok(Ok(0)) => bail!("yamaha: connection closed during start"),
                Ok(Ok(count)) => lines.push(&buffer[..count]),
                Ok(Err(error)) => bail!("yamaha: cannot read from the mixer: {error}"),
                Err(_) => break,
            }
        }
    }
    bail!("yamaha: mixer is busy")
}

struct ProbeReply {
    facts: &'static ModelFacts,
    product: String,
    version: String,
}

async fn probe_write<W: AsyncWrite + Unpin>(
    sink: &mut W,
    text: &str,
    deadline: tokio::time::Instant,
) -> bool {
    if tokio::time::Instant::now() >= deadline {
        return false;
    }
    matches!(
        tokio::time::timeout_at(deadline, sink.write_all(text.as_bytes())).await,
        Ok(Ok(()))
    )
}

async fn probe_identity(
    addr: &str,
    budget: Duration,
    want_version: bool,
) -> anyhow::Result<ProbeReply> {
    let authority = normalize_addr(addr)?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut stream = match tokio::time::timeout_at(deadline, TcpStream::connect(&authority)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => bail!("yamaha: cannot connect to {authority}: {error}"),
        Err(_) => bail!("yamaha: no answer from {authority}"),
    };
    let mut lines = Lines::new();
    let mut buffer = [0_u8; 1024];
    let mut normal = false;
    let mut sent_product = false;
    let mut sent_version = false;
    let mut sent_probe = false;
    let mut next_run = tokio::time::Instant::now();
    let mut product: Option<String> = None;
    let mut version: Option<String> = None;
    let mut inputs_119: Option<bool> = None;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        if !normal && now >= next_run {
            if !probe_write(&mut stream, wire::devstatus_runmode(), deadline).await {
                break;
            }
            next_run = tokio::time::Instant::now() + START_RETRY;
        }
        if normal && !sent_product {
            let command = wire::devinfo("productname");
            if !probe_write(&mut stream, &command, deadline).await {
                break;
            }
            sent_product = true;
        }
        if normal && sent_product && want_version && product.is_some() && !sent_version {
            let command = wire::devinfo("version");
            if !probe_write(&mut stream, &command, deadline).await {
                break;
            }
            sent_version = true;
        }
        if normal
            && sent_product
            && !sent_probe
            && product.as_deref().is_some_and(models::dm7_probe_needed)
        {
            let command = wire::get("MIXER:Current/InCh/Fader/Level", 119, 0);
            if !probe_write(&mut stream, &command, deadline).await {
                break;
            }
            sent_probe = true;
        }
        while let Some(line) = lines.next_line() {
            match wire::parse(&line) {
                Some(Incoming::Answer { action, fields, .. })
                    if action == "devstatus"
                        && fields.first().map(String::as_str) == Some("runmode") =>
                {
                    if fields.get(1).map(String::as_str) == Some("normal") {
                        normal = true;
                    }
                }
                Some(Incoming::Answer { action, fields, .. })
                    if action == "devinfo"
                        && fields.first().map(String::as_str) == Some("productname") =>
                {
                    product = fields.get(1).cloned();
                }
                Some(Incoming::Answer { action, fields, .. })
                    if action == "devinfo"
                        && fields.first().map(String::as_str) == Some("version") =>
                {
                    version = fields.get(1).cloned();
                }
                // Only the name of the mixer is needed.
                Some(Incoming::Error { command }) if command == "devinfo" && product.is_some() => {
                    version = Some(String::new());
                }
                Some(Incoming::Error { command }) if command == "devinfo" => {
                    return Err(anyhow!("yamaha: devinfo refused by {authority}"));
                }
                Some(Incoming::Answer { action, fields, .. })
                    if action == "get"
                        && fields.first().map(String::as_str)
                            == Some("MIXER:Current/InCh/Fader/Level")
                        && fields.get(1).and_then(|token| token.parse::<u16>().ok())
                            == Some(119) =>
                {
                    inputs_119 = Some(true);
                }
                Some(Incoming::Error { command }) if command == "get" && sent_probe => {
                    inputs_119 = Some(false);
                }
                _ => {}
            }
        }
        let probe_done =
            !product.as_deref().is_some_and(models::dm7_probe_needed) || inputs_119.is_some();
        if product.is_some() && (!want_version || version.is_some()) && probe_done {
            break;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let wake = if normal {
            deadline
        } else {
            next_run.min(deadline)
        };
        match tokio::time::timeout_at(wake, stream.read(&mut buffer)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(count)) => lines.push(&buffer[..count]),
            Err(_) => continue,
        }
    }
    let product = product.ok_or_else(|| anyhow!("yamaha: no product name from {authority}"))?;
    let facts = match models::identify(&product) {
        Some(facts) => facts,
        None if models::dm7_probe_needed(&product) => {
            models::from_dm7_inputs(inputs_119.unwrap_or(false))
        }
        None => {
            return Err(anyhow!(
                "{}",
                openfader_core::unsupported_model(models::FAMILY, &product)
            ));
        }
    };
    Ok(ProbeReply {
        facts,
        product,
        version: version.unwrap_or_default(),
    })
}

fn normalize_addr(addr: &str) -> anyhow::Result<String> {
    let text = addr.trim();
    if text.is_empty() {
        bail!("yamaha: empty mixer address");
    }
    if text.parse::<SocketAddr>().is_ok() {
        return Ok(text.to_string());
    }
    if let Some((host, port)) = text.rsplit_once(':') {
        if !host.is_empty() && !host.contains(':') && port.parse::<u16>().is_ok() {
            return Ok(text.to_string());
        }
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, PORT).to_string());
    }
    Ok(format!("{text}:{PORT}"))
}

impl YamahaDriver {
    pub(crate) async fn connect_access(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        let previous = self.link.write().unwrap().take();
        if let Some(previous) = previous {
            previous.close().await;
        }
        let live = Live::open(addr, access, self.hold.clone(), self.updates.clone()).await?;
        let traffic = live.traffic.clone();
        let mut link = self.link.write().unwrap();
        // What was held back belonged to the connection before.
        self.hold.store(false, Ordering::Release);
        *link = Some(live);
        Ok(traffic)
    }

    pub async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<Traffic>> {
        self.connect_access(addr, Access::ReadOnly).await
    }

    pub(crate) async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let live = self.link.write().unwrap().take();
        if let Some(live) = live {
            live.close().await;
        }
        Ok(())
    }

    pub fn session_identity(&self) -> Option<MixerIdentity> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        Some(MixerIdentity {
            model: live.facts.name.to_string(),
            firmware: live.info.firmware.clone(),
        })
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let (addr, ended, identity) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("yamaha: not connected"))?;
            (
                live.addr.clone(),
                live.ended(),
                MixerIdentity {
                    model: live.facts.name.to_string(),
                    firmware: live.info.firmware.clone(),
                },
            )
        };
        if !ended {
            return Ok(identity);
        }
        let reply = probe_identity(&addr, IDENTITY_WAIT, true).await?;
        Ok(MixerIdentity {
            model: reply.facts.name.to_string(),
            firmware: reply.version,
        })
    }

    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        if live.ended() {
            bail!("yamaha: connection is closed");
        }
        let silent = live.silent_for();
        if silent >= HEALTH_SILENCE {
            bail!(
                "yamaha: no message from the mixer for {:.1} s",
                silent.as_secs_f32()
            );
        }
        Ok(())
    }

    pub async fn identify(&self, ip: IpAddr, budget: Duration) -> Option<DiscoveredDevice> {
        let addr = SocketAddr::new(ip, PORT);
        let reply = probe_identity(&addr.to_string(), budget, false)
            .await
            .ok()?;
        Some(DiscoveredDevice {
            driver: "yamaha",
            addr,
            model: reply.facts.name.to_string(),
            raw: reply.product,
        })
    }

    pub async fn discover(&self, _budget: Duration) -> Vec<DiscoveredDevice> {
        Vec::new()
    }

    pub fn discovered_name(device: &DiscoveredDevice) -> String {
        models::display_name(&device.model)
    }

    pub fn connection_ended(&self) -> bool {
        let guard = self.link.read().unwrap();
        guard.as_ref().is_some_and(Live::ended)
    }

    pub fn silent_for(&self) -> Duration {
        let guard = self.link.read().unwrap();
        guard.as_ref().map_or(Duration::ZERO, Live::silent_for)
    }

    pub fn hold_writes(&self, hold: bool) {
        self.hold.store(hold, Ordering::Release);
    }
}
