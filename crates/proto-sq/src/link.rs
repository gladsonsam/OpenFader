//! MIDI connection, reader, paced questions, state store and end detection.

use crate::library::Library;
use crate::midi::{self, Message};
use crate::models::{self, ModelFacts};
use crate::pad;
use crate::numbers::Number;
use crate::params::{self, Key, State};
use crate::SqDriver;
use anyhow::{anyhow, bail};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate, StripId};
use openfader_transport::discovery::DiscoveredDevice;
use openfader_transport::read_only::{Access, Traffic};
use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

/// Control port of the SQ network MIDI interface.
pub const PORT: u16 = 51325;
/// UDP port that the mixer answers on discovery.
pub const DISCOVERY_PORT: u16 = 51320;
const FIND_PAYLOAD: &[u8] = b"SQ Find";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const STARTUP_DRAIN: Duration = Duration::from_millis(500);
const READY_LIMIT: Duration = Duration::from_secs(8);
const QUESTION_BATCH: usize = 20;
const QUESTION_PAUSE: Duration = Duration::from_millis(50);
const ANSWER_WAIT: Duration = Duration::from_secs(1);
const MAX_RETRIES: u8 = 3;
/// The app reports a mixer that is silent for two seconds.
const PROBE_SILENCE: Duration = Duration::from_millis(700);
const LOST_SILENCE: Duration = Duration::from_secs(10);
const HEALTH_SILENCE: Duration = LOST_SILENCE;
const IDENTITY_WAIT: Duration = Duration::from_secs(2);
const MAX_WRITES: usize = 1024;
const DISCOVERY_ANSWER: Duration = Duration::from_secs(2);
const FAMILY_PROBE: Duration = Duration::from_millis(500);
const IDENTITY_PROBE_SETTLE: Duration = Duration::from_millis(200);
const SQ_PROBES: [(u8, u8); 4] = [(0x00, 0x2F), (0x00, 0x30), (0x00, 0x42), (0x00, 0x43)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum WriteKey {
    State(Key),
    Scene,
}

struct Outbound {
    writes: Mutex<VecDeque<(WriteKey, Vec<u8>)>>,
}

impl Outbound {
    fn queue(&self, key: WriteKey, bytes: Vec<u8>) {
        let mut writes = self.writes.lock().unwrap();
        if let Some(found) = writes.iter_mut().find(|(waiting, _)| *waiting == key) {
            found.1 = bytes;
            return;
        }
        if writes.len() >= MAX_WRITES {
            writes.pop_front();
        }
        writes.push_back((key, bytes));
    }

    fn take(&self) -> Option<Vec<u8>> {
        self.writes
            .lock()
            .unwrap()
            .pop_front()
            .map(|(_, bytes)| bytes)
    }

    fn clear_state_writes(&self) {
        self.writes
            .lock()
            .unwrap()
            .retain(|(key, _)| !matches!(key, WriteKey::State(_)));
    }

    fn clear(&self) {
        self.writes.lock().unwrap().clear();
    }
}

struct Wave {
    all: Vec<Number>,
    known: HashSet<Number>,
    answered: HashSet<Number>,
    open: HashSet<Number>,
    queue: VecDeque<Number>,
    retries: u8,
    ready_stage: bool,
    check_at: Option<Instant>,
}

impl Wave {
    fn new(all: Vec<Number>, ready_stage: bool) -> Self {
        let known = all.iter().copied().collect();
        let queue = all.iter().copied().collect();
        Self {
            all,
            known,
            answered: HashSet::new(),
            open: HashSet::new(),
            queue,
            retries: 0,
            ready_stage,
            check_at: None,
        }
    }

    fn unanswered(&self) -> Vec<Number> {
        self.all
            .iter()
            .copied()
            .filter(|number| !self.answered.contains(number))
            .collect()
    }
}

// The active question wave is managed below with the facts kept by the shared
// connection, so that a scene notice can ask everything again.

struct QuestionState {
    active: Option<Wave>,
    background: Option<Vec<Number>>,
    all: Vec<Number>,
    started: bool,
    ready_done: bool,
    start_failed: bool,
}

impl QuestionState {
    fn new(facts: &ModelFacts) -> Self {
        let ready = params::ready_questions(facts);
        let background = params::background_questions(facts);
        let mut all = ready.clone();
        all.extend(background.iter().copied());
        Self {
            active: None,
            background: Some(background),
            all,
            started: false,
            ready_done: false,
            start_failed: false,
        }
    }

    fn start_ready(&mut self, facts: &ModelFacts) {
        if self.started {
            return;
        }
        self.started = true;
        let ready = params::ready_questions(facts);
        self.active = Some(Wave::new(ready, true));
    }

    fn start_background(&mut self) {
        if !self.ready_done || self.active.is_some() {
            return;
        }
        if let Some(background) = self.background.take() {
            self.active = Some(Wave::new(background, false));
        }
    }

    fn restart_all(&mut self) {
        self.background = None;
        let ready_stage = !self.ready_done;
        let all = self.all.clone();
        self.active = Some(Wave::new(all, ready_stage));
    }

    fn is_ready_done(&self) -> bool {
        self.ready_done
    }

    fn start_failed(&self) -> bool {
        self.start_failed
    }

    fn take_next(&mut self, now: Instant) -> Option<Number> {
        let wave = self.active.as_mut()?;
        loop {
            let number = wave.queue.pop_front()?;
            if wave.answered.contains(&number) {
                continue;
            }
            wave.open.insert(number);
            if wave.queue.is_empty() {
                wave.check_at = Some(now + ANSWER_WAIT);
            }
            return Some(number);
        }
    }

    fn answer(&mut self, number: Number) {
        let Some(wave) = self.active.as_mut() else {
            return;
        };
        if !wave.known.contains(&number) {
            return;
        }
        if !wave.answered.insert(number) {
            return;
        }
        wave.open.remove(&number);
        wave.queue.retain(|queued| *queued != number);
        if wave.open.is_empty() && wave.queue.is_empty() {
            let ready_stage = wave.ready_stage;
            self.active = None;
            if ready_stage {
                self.ready_done = true;
            }
        } else if wave.queue.is_empty() && wave.check_at.is_none() && !wave.open.is_empty() {
            wave.check_at = Some(Instant::now() + ANSWER_WAIT);
        }
    }

    fn check_due(&mut self, now: Instant) -> Vec<Number> {
        let Some(wave) = self.active.as_mut() else {
            return Vec::new();
        };
        if wave.check_at.is_none_or(|at| now < at) {
            return Vec::new();
        }
        let unanswered = wave.unanswered();
        if unanswered.is_empty() {
            let ready_stage = wave.ready_stage;
            self.active = None;
            if ready_stage {
                self.ready_done = true;
            }
            return Vec::new();
        }
        if wave.answered.len() * 2 < wave.all.len() && wave.retries < MAX_RETRIES {
            wave.retries += 1;
            wave.queue = unanswered.into_iter().collect();
            wave.open.clear();
            wave.check_at = None;
            return Vec::new();
        }
        let ready_stage = wave.ready_stage;
        let failed_start = ready_stage && wave.answered.len() * 2 < wave.all.len();
        self.active = None;
        if ready_stage {
            if failed_start {
                self.start_failed = true;
            } else {
                self.ready_done = true;
            }
        }
        unanswered
    }
}

pub(crate) struct Shared {
    store: Mutex<State>,
    library: Mutex<Library>,
    questions: Mutex<QuestionState>,
    outbound: Outbound,
    last_received: Mutex<Instant>,
    ended: AtomicBool,
    ready: AtomicBool,
    stop: watch::Sender<bool>,
    updates: broadcast::Sender<ParamUpdate>,
    traffic: Arc<Traffic>,
    facts: &'static ModelFacts,
    wake: Notify,
}

impl Shared {
    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::Release);
        self.outbound.clear();
        let _ = self.stop.send(true);
        self.set_app_health(false);
    }

    pub(crate) fn facts(&self) -> &'static ModelFacts {
        self.facts
    }

    pub(crate) fn stopping(&self) -> bool {
        self.ended.load(Ordering::Acquire) || *self.stop.borrow()
    }

    pub(crate) fn stop_receiver(&self) -> watch::Receiver<bool> {
        self.stop.subscribe()
    }

    pub(crate) fn set_app_health(&self, healthy: bool) {
        let changed = {
            let mut state = self.store.lock().unwrap();
            if state.app_healthy == healthy {
                false
            } else {
                state.app_healthy = healthy;
                state.revision = state.revision.wrapping_add(1);
                true
            }
        };
        if changed {
            self.library.lock().unwrap().health_changed();
        }
    }

    pub(crate) fn apply_app_values(
        &self,
        values: Vec<(StripId, &'static str, params::Value)>,
    ) {
        let found = {
            let mut state = self.store.lock().unwrap();
            let mut found = Vec::new();
            for (strip, field, value) in values {
                let key = Key {
                    strip: strip.0,
                    field,
                };
                found.extend(params::apply_logical(&mut state, self.facts, key, value));
            }
            found
        };
        if self.ready.load(Ordering::Acquire) {
            params::announce(&self.updates, found, None);
        }
    }

    pub(crate) fn notice_scene(&self, slot: u32) {
        self.library.lock().unwrap().scene_noticed(slot);
    }

    pub(crate) fn set_scene_names(&self, names: Vec<String>) {
        self.library.lock().unwrap().set_names(names);
    }
}

pub(crate) struct Live {
    pub(crate) facts: &'static ModelFacts,
    pub(crate) info: MixerInfo,
    pub(crate) addr: String,
    shared: Arc<Shared>,
    read_task: JoinHandle<()>,
    write_task: Option<JoinHandle<()>>,
    access: Access,
    hold: Arc<AtomicBool>,
    pad: Option<pad::Pad>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.shared.stop.send(true);
        self.read_task.abort();
        if let Some(task) = self.write_task.take() {
            task.abort();
        }
        if let Some(pad) = self.pad.take() {
            pad.abort();
        }
    }
}

impl Live {
    pub(crate) async fn open(
        addr: &str,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
        facts: &'static ModelFacts,
        model_known: bool,
    ) -> anyhow::Result<Self> {
        let authority = normalize_addr(addr)?;
        let stream = match tokio::time::timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect(&authority),
        )
        .await
        {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => bail!("sq: cannot connect to {authority}: {error}"),
            Err(_) => bail!("sq: no answer from {authority}"),
        };
        let (mut read_half, mut write_half) = stream.into_split();
        let (facts, drained) = if model_known {
            (facts, false)
        } else {
            drain_stream(&mut read_half, STARTUP_DRAIN).await?;
            let family = detect_family(&mut read_half, &mut write_half).await?;
            (models::family_default(family), true)
        };
        let traffic = Arc::new(Traffic::default());
        let (stop, stop_rx) = watch::channel(false);
        let shared = Arc::new(Shared {
            store: Mutex::new(State::default()),
            library: Mutex::new(Library::new()),
            questions: Mutex::new(QuestionState::new(facts)),
            outbound: Outbound {
                writes: Mutex::new(VecDeque::new()),
            },
            last_received: Mutex::new(Instant::now()),
            ended: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            stop,
            updates,
            traffic: traffic.clone(),
            facts,
            wake: Notify::new(),
        });
        let write_task = tokio::spawn(writer_task(write_half, shared.clone(), stop_rx.clone()));
        let read_task = tokio::spawn(reader_task(read_half, shared.clone(), stop_rx));
        let model = if model_known {
            facts.name.to_string()
        } else {
            facts.discovered_model().to_string()
        };
        let name = if model_known {
            models::display_name(facts.name)
        } else {
            facts.discovered_model().to_string()
        };
        let mut live = Live {
            facts,
            info: MixerInfo {
                name,
                model,
                firmware: String::new(),
                addr: authority.clone(),
            },
            addr: authority,
            shared,
            read_task,
            write_task: Some(write_task),
            access,
            hold,
            pad: None,
        };
        if !drained {
            tokio::time::sleep(STARTUP_DRAIN).await;
        }
        if live.shared.ended.load(Ordering::Acquire) {
            bail!("sq: connection closed before the mixer answered");
        }
        live.shared
            .questions
            .lock()
            .unwrap()
            .start_ready(facts);
        live.shared.wake.notify_one();
        live.wait_ready().await?;
        live.shared.ready.store(true, Ordering::Release);
        live.shared.questions.lock().unwrap().start_background();
        live.shared.wake.notify_one();
        if facts.has_app {
            live.pad = Some(pad::Pad::spawn(live.shared.clone(), live.addr.clone()));
        }
        Ok(live)
    }

    async fn wait_ready(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + READY_LIMIT;
        loop {
            if self.shared.ended.load(Ordering::Acquire) {
                bail!("sq: connection closed before the mixer state arrived");
            }
            let (failed, done) = {
                let questions = self.shared.questions.lock().unwrap();
                (questions.start_failed(), questions.is_ready_done())
            };
            if failed {
                bail!("sq: the mixer did not answer the start questions");
            }
            if done {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!(
                    "sq: initial state incomplete after {} s",
                    READY_LIMIT.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(crate) fn library(&self) -> &Mutex<Library> {
        &self.shared.library
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.shared.store.lock().unwrap()
    }

    pub(crate) fn admit_write(&self) -> anyhow::Result<()> {
        if self.hold.load(Ordering::Acquire) {
            bail!("sq: writes are held until the mixer is confirmed");
        }
        if self.shared.ended.load(Ordering::Acquire) {
            bail!("sq: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly {
            self.shared.traffic.count_refused();
            bail!("sq: this connection only reads the mixer");
        }
        Ok(())
    }

    pub(crate) fn queue_write(&self, key: WriteKey, bytes: Vec<u8>) -> anyhow::Result<()> {
        if self.shared.ended.load(Ordering::Acquire) {
            bail!("sq: connection is closed; reconnect first");
        }
        self.shared.outbound.queue(key, bytes);
        self.shared.wake.notify_one();
        Ok(())
    }

    pub(crate) fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::Acquire)
    }

    pub(crate) fn silent_for(&self) -> Duration {
        self.shared.last_received.lock().unwrap().elapsed()
    }

    pub(crate) fn app_healthy(&self) -> bool {
        self.state().app_healthy
    }

    pub(crate) fn set_app_health(&self, healthy: bool) {
        self.shared.set_app_health(healthy);
    }

    pub(crate) fn pad_send(&self, bytes: Vec<u8>) -> anyhow::Result<()> {
        let pad = self
            .pad
            .as_ref()
            .ok_or_else(|| anyhow!("sq: the app connection is not available"))?;
        pad.send(bytes)
    }

    pub(crate) fn catalogue_revision(&self) -> u64 {
        self.state().revision
    }

    pub(crate) fn recall_scene(&self, scene: u16) -> anyhow::Result<()> {
        self.admit_write()?;
        self.shared.outbound.clear_state_writes();
        let bytes = midi::scene_recall(0, scene);
        self.queue_write(WriteKey::Scene, bytes)
    }

    pub(crate) async fn close(mut self) {
        self.shared.end();
        self.read_task.abort();
        if let Some(pad) = self.pad.take() {
            pad.abort();
        }
        if let Some(task) = self.write_task.take() {
            let _ = tokio::time::timeout(SEND_LIMIT, task).await;
        }
    }
}

async fn send_bytes(sink: &mut OwnedWriteHalf, bytes: &[u8], traffic: &Traffic) -> bool {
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
    let mut sent_in_batch = 0_usize;
    let mut pause_until = Instant::now();
    let mut last_probe = Instant::now();
    'write: loop {
        let mut worked = false;
        while let Some(bytes) = shared.outbound.take() {
            if !send_bytes(&mut sink, &bytes, &shared.traffic).await {
                break 'write;
            }
            worked = true;
        }
        let now = Instant::now();
        let failed = shared.questions.lock().unwrap().check_due(now);
        if !failed.is_empty() {
            let mut state = shared.store.lock().unwrap();
            params::mark_failed(&mut state, shared.facts, &failed);
        }
        let question = {
            let mut questions = shared.questions.lock().unwrap();
            if now >= pause_until {
                questions.take_next(now)
            } else {
                None
            }
        };
        if let Some(number) = question {
            let bytes = midi::nrpn_get(0, number.msb, number.lsb);
            if !send_bytes(&mut sink, &bytes, &shared.traffic).await {
                break 'write;
            }
            worked = true;
            sent_in_batch += 1;
            if sent_in_batch >= QUESTION_BATCH {
                sent_in_batch = 0;
                pause_until = Instant::now() + QUESTION_PAUSE;
            }
        }
        let silent = shared.last_received.lock().unwrap().elapsed();
        if silent >= LOST_SILENCE {
            break 'write;
        }
        if silent >= PROBE_SILENCE && last_probe.elapsed() >= PROBE_SILENCE {
            last_probe = Instant::now();
            let bytes = midi::nrpn_get(0, 0x00, 0x44);
            if !send_bytes(&mut sink, &bytes, &shared.traffic).await {
                break 'write;
            }
            worked = true;
        }
        if worked && Instant::now() >= pause_until {
            continue;
        }
        let left = pause_until.saturating_duration_since(Instant::now());
        let wait = if left.is_zero() {
            Duration::from_millis(20)
        } else {
            left.min(Duration::from_millis(20))
        };
        tokio::select! {
            _ = shared.wake.notified() => {}
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break 'write;
                }
            }
            _ = tokio::time::sleep(wait) => {}
        }
    }
    shared.end();
    let _ = tokio::time::timeout(SEND_LIMIT, sink.shutdown()).await;
}

async fn reader_task(
    mut stream: OwnedReadHalf,
    shared: Arc<Shared>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut parser = midi::Parser::new();
    let mut buffer = [0_u8; 2048];
    let mut nrpn_msb = 0_u8;
    let mut nrpn_lsb = 0_u8;
    let mut nrpn_vc = 0_u8;
    let mut bank: Option<u8> = None;
    loop {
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
                        for message in parser.push(&buffer[..count]) {
                            match message {
                                Message::ControlChange { channel, controller, value } => {
                                    if channel != 0 {
                                        continue;
                                    }
                                    let value = value & 0x7F;
                                    match controller {
                                        0x63 => nrpn_msb = value,
                                        0x62 => nrpn_lsb = value,
                                        0x06 => nrpn_vc = value,
                                        0x26 => {
                                            let number = Number::new(nrpn_msb, nrpn_lsb);
                                            let found = {
                                                let mut state = shared.store.lock().unwrap();
                                                params::apply_nrpn(
                                                    &mut state,
                                                    shared.facts,
                                                    number,
                                                    nrpn_vc,
                                                    value,
                                                )
                                            };
                                            shared.questions.lock().unwrap().answer(number);
                                            shared.wake.notify_one();
                                            if shared.ready.load(Ordering::Acquire) {
                                                params::announce(
                                                    &shared.updates,
                                                    found,
                                                    None,
                                                );
                                            }
                                        }
                                        0x00 => bank = Some(value),
                                        _ => {}
                                    }
                                }
                                Message::ProgramChange { channel, program } => {
                                    if channel != 0 {
                                        continue;
                                    }
                                    let program = program & 0x7F;
                                    if let Some(bank_value) = bank.take() {
                                        let scene = ((u32::from(bank_value & 0x03) << 7)
                                            + u32::from(program))
                                            + 1;
                                        if (1..=300).contains(&scene) {
                                            shared.library.lock().unwrap().scene_noticed(scene);
                                            shared.outbound.clear_state_writes();
                                            shared.questions.lock().unwrap().restart_all();
                                            shared.wake.notify_one();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                if shared.last_received.lock().unwrap().elapsed() >= LOST_SILENCE {
                    break;
                }
            }
        }
    }
    shared.end();
}

async fn drain_stream(
    read_half: &mut OwnedReadHalf,
    duration: Duration,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + duration;
    let mut buffer = [0_u8; 2048];
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, read_half.read(&mut buffer)).await {
            Ok(Ok(0)) => bail!("sq: connection closed before the mixer answered"),
            Ok(Err(error)) => bail!("sq: connection closed: {error}"),
            Ok(Ok(_)) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

async fn detect_family(
    read_half: &mut OwnedReadHalf,
    write_half: &mut OwnedWriteHalf,
) -> anyhow::Result<models::ModelFamily> {
    let mut request = Vec::new();
    for (msb, lsb) in SQ_PROBES {
        request.extend(midi::nrpn_get(0, msb, lsb));
    }
    match tokio::time::timeout(SEND_LIMIT, write_half.write_all(&request)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => bail!("sq: cannot send to the mixer: {error}"),
        Err(_) => bail!("sq: cannot send to the mixer"),
    }
    let deadline = tokio::time::Instant::now() + FAMILY_PROBE;
    let mut parser = midi::Parser::new();
    let mut buffer = [0_u8; 1024];
    let mut msb = 0_u8;
    let mut lsb = 0_u8;
    loop {
        let read = tokio::time::timeout_at(deadline, read_half.read(&mut buffer)).await;
        match read {
            Err(_) => return Ok(models::ModelFamily::Qu),
            Ok(Ok(0)) => bail!("sq: connection closed before the mixer answered"),
            Ok(Err(error)) => bail!("sq: connection closed: {error}"),
            Ok(Ok(count)) => {
                for message in parser.push(&buffer[..count]) {
                    if let Message::ControlChange {
                        channel: 0,
                        controller,
                        value,
                    } = message
                    {
                        match controller {
                            0x63 => msb = value & 0x7F,
                            0x62 => lsb = value & 0x7F,
                            0x26 if SQ_PROBES.contains(&(msb, lsb)) => {
                                return Ok(models::ModelFamily::Sq);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}

fn normalize_addr(addr: &str) -> anyhow::Result<String> {
    let text = addr.trim();
    if text.is_empty() {
        bail!("sq: empty mixer address");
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

async fn probe_identity(addr: &str, budget: Duration) -> anyhow::Result<MixerIdentity> {
    let authority = normalize_addr(addr)?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut stream = match tokio::time::timeout_at(deadline, TcpStream::connect(&authority)).await
    {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => bail!("sq: cannot connect to {authority}: {error}"),
        Err(_) => bail!("sq: no answer from {authority}"),
    };
    let drain = STARTUP_DRAIN.min(budget / 3);
    let drain_until = tokio::time::Instant::now() + drain;
    let mut discard = [0_u8; 1024];
    while tokio::time::Instant::now() < drain_until {
        match tokio::time::timeout_at(drain_until, stream.read(&mut discard)).await {
            Ok(Ok(0)) | Ok(Err(_)) => bail!("sq: connection to {authority} closed during start"),
            Ok(Ok(_)) => {}
            Err(_) => break,
        }
    }
    let mut request = midi::nrpn_get(0, 0x00, 0x44);
    for (msb, lsb) in SQ_PROBES {
        request.extend(midi::nrpn_get(0, msb, lsb));
    }
    match tokio::time::timeout_at(deadline, stream.write_all(&request)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => bail!("sq: cannot send to {authority}: {error}"),
        Err(_) => bail!("sq: no answer from {authority}"),
    }
    let mut parser = midi::Parser::new();
    let mut buffer = [0_u8; 1024];
    let mut msb = 0_u8;
    let mut lsb = 0_u8;
    let mut vc = 0_u8;
    let mut got_main = false;
    let mut got_sq = false;
    let mut main_at: Option<tokio::time::Instant> = None;
    loop {
        if got_main && got_sq {
            return Ok(MixerIdentity {
                model: models::ModelFamily::Sq.name().to_string(),
                firmware: String::new(),
            });
        }
        let until = main_at
            .map_or(deadline, |at| (at + IDENTITY_PROBE_SETTLE).min(deadline));
        let read = tokio::time::timeout_at(until, stream.read(&mut buffer)).await;
        match read {
            Ok(Ok(0)) | Err(_) => {
                if got_sq {
                    return Ok(MixerIdentity {
                        model: models::ModelFamily::Sq.name().to_string(),
                        firmware: String::new(),
                    });
                }
                if got_main {
                    return Ok(MixerIdentity {
                        model: models::ModelFamily::Qu.name().to_string(),
                        firmware: String::new(),
                    });
                }
                bail!("sq: no answer from {authority}");
            }
            Ok(Err(error)) => bail!("sq: connection to {authority} failed: {error}"),
            Ok(Ok(count)) => {
                for message in parser.push(&buffer[..count]) {
                    if let Message::ControlChange {
                        channel: 0,
                        controller,
                        value,
                    } = message
                    {
                        let value = value & 0x7F;
                        match controller {
                            0x63 => msb = value,
                            0x62 => lsb = value,
                            0x06 => vc = value,
                            0x26 => {
                                let number = Number::new(msb, lsb);
                                if number.msb == 0x00 && number.lsb == 0x44 && vc == 0 {
                                    got_main = true;
                                    if main_at.is_none() {
                                        main_at = Some(tokio::time::Instant::now());
                                    }
                                }
                                if SQ_PROBES.contains(&(number.msb, number.lsb)) {
                                    got_sq = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}

fn push_target(targets: &mut Vec<String>, target: String) {
    if !targets.contains(&target) {
        targets.push(target);
    }
}

fn find_targets() -> Vec<String> {
    let mut targets = Vec::new();
    push_target(
        &mut targets,
        format!("255.255.255.255:{DISCOVERY_PORT}"),
    );
    for address in openfader_transport::discovery::subnet_broadcasts() {
        push_target(&mut targets, format!("{address}:{DISCOVERY_PORT}"));
    }
    for iface in openfader_transport::discovery::local_ipv4_interfaces() {
        if let Some(broadcast) = iface.broadcast() {
            push_target(&mut targets, format!("{broadcast}:{DISCOVERY_PORT}"));
        }
        if iface.ip.is_loopback() {
            push_target(&mut targets, format!("{}:{DISCOVERY_PORT}", iface.ip));
        }
    }
    targets
}

fn push_device(devices: &mut Vec<DiscoveredDevice>, device: DiscoveredDevice) {
    if !devices.iter().any(|known| known.addr == device.addr) {
        devices.push(device);
    }
}

impl SqDriver {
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
        let live = Live::open(
            addr,
            access,
            self.hold.clone(),
            self.updates.clone(),
            self.planned,
            self.planned_known,
        )
        .await?;
        let traffic = live.shared.traffic.clone();
        let mut link = self.link.write().unwrap();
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
            model: live.info.model.clone(),
            firmware: live.info.firmware.clone(),
        })
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let (addr, identity) = {
            let guard = self.link.read().unwrap();
            let live = guard
                .as_ref()
                .ok_or_else(|| anyhow!("sq: not connected"))?;
            (
                live.addr.clone(),
                MixerIdentity {
                    model: live.info.model.clone(),
                    firmware: live.info.firmware.clone(),
                },
            )
        };
        if !self.connection_ended() {
            return Ok(identity);
        }
        probe_identity(&addr, IDENTITY_WAIT).await
    }

    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        if live.ended() {
            bail!("sq: connection is closed");
        }
        let silent = live.silent_for();
        if silent >= HEALTH_SILENCE {
            bail!(
                "sq: no message from the mixer for {:.1} s",
                silent.as_secs_f32()
            );
        }
        Ok(())
    }

    pub async fn identify(&self, ip: IpAddr, budget: Duration) -> Option<DiscoveredDevice> {
        let addr = SocketAddr::new(ip, PORT);
        let identity = probe_identity(&addr.to_string(), budget).await.ok()?;
        Some(DiscoveredDevice {
            driver: "sq",
            addr,
            model: if self.planned_known {
                self.planned.name.to_string()
            } else {
                identity.model
            },
            raw: identity.firmware,
        })
    }

    pub async fn discover(&self, budget: Duration) -> Vec<DiscoveredDevice> {
        if budget.is_zero() {
            return Vec::new();
        }
        let Ok(peer) = openfader_transport::session::UdpPeer::ephemeral().await else {
            return Vec::new();
        };
        let targets = find_targets();
        let deadline = Instant::now() + budget;
        let mut next_send = Instant::now();
        let mut seen = HashSet::new();
        let mut devices = Vec::new();
        let mut buffer = [0_u8; 512];
        while Instant::now() < deadline {
            let now = Instant::now();
            if now >= next_send {
                for target in &targets {
                    let _ = peer.send_to(FIND_PAYLOAD, target).await;
                }
                next_send = now + Duration::from_millis(300);
            }
            let wake = next_send.min(deadline);
            let wait = wake.saturating_duration_since(Instant::now());
            match peer.recv_from_timeout(&mut buffer, wait).await {
                Ok((_len, from)) => {
                    let ip = from.ip();
                    if !seen.insert(ip) {
                        continue;
                    }
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        continue;
                    }
                    let probe = left.min(DISCOVERY_ANSWER);
                    if let Some(device) = self.identify(ip, probe).await {
                        push_device(&mut devices, device);
                    }
                }
                Err(_) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }
        devices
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

    pub fn set_app_health(&self, healthy: bool) {
        let guard = self.link.read().unwrap();
        if let Some(live) = guard.as_ref() {
            live.set_app_health(healthy);
        }
    }

    pub fn app_healthy(&self) -> bool {
        let guard = self.link.read().unwrap();
        guard
            .as_ref()
            .is_some_and(|live| live.app_healthy())
    }

    pub fn state_revision(&self) -> u64 {
        let guard = self.link.read().unwrap();
        guard
            .as_ref()
            .map_or(0, |live| live.catalogue_revision())
    }
}
