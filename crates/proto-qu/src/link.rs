//! TCP link, state store, keep-alive, end detection and identification.

use crate::midi::{self, Message};
use crate::models::{self, ModelFacts};
use crate::params::{self, Key, State};
use crate::QuDriver;
use anyhow::{anyhow, bail};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate};
use openfader_transport::discovery::DiscoveredDevice;
use openfader_transport::read_only::{Access, Traffic};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

/// Control port of the Qu network MIDI interface.
pub const PORT: u16 = 51325;

const ONE_CONNECTION: &str =
    "The mixer accepts one MIDI connection. Close other MIDI control first.";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const STATE_LIMIT: Duration = Duration::from_secs(8);
const HEALTH_SILENCE: Duration = Duration::from_secs(5);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(1);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const IDENTITY_WAIT: Duration = Duration::from_secs(2);
/// Extra time for name replies after the state is complete.
const NAMES_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum WriteKey {
    State(Key),
    Mute(u8),
    Name(u8),
    Request(u8),
}

struct Outbound {
    pending: Mutex<HashMap<WriteKey, Vec<u8>>>,
    ready: Notify,
}

impl Default for Outbound {
    fn default() -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            ready: Notify::new(),
        }
    }
}

impl Outbound {
    fn queue(&self, key: WriteKey, bytes: Vec<u8>) {
        self.pending.lock().unwrap().insert(key, bytes);
        self.ready.notify_one();
    }

    fn take(&self) -> Option<(WriteKey, Vec<u8>)> {
        let mut pending = self.pending.lock().unwrap();
        let key = *pending.keys().next()?;
        let bytes = pending.remove(&key)?;
        Some((key, bytes))
    }

    fn clear(&self) {
        self.pending.lock().unwrap().clear();
    }
}

struct Session {
    channel: AtomicU8,
    facts: OnceLock<&'static ModelFacts>,
    firmware: OnceLock<String>,
    error: OnceLock<String>,
    end_sync: AtomicBool,
}

/// Tells one connection from the next.
static CONNECTIONS: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Live {
    pub(crate) generation: u64,
    pub(crate) facts: &'static ModelFacts,
    pub(crate) info: MixerInfo,
    pub(crate) addr: String,
    store: Arc<Mutex<State>>,
    session: Arc<Session>,
    last_received: Arc<Mutex<Instant>>,
    ended: Arc<AtomicBool>,
    outbound: Arc<Outbound>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
    stop: watch::Sender<bool>,
    traffic: Arc<Traffic>,
    access: Access,
    hold: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.read_task.abort();
        self.write_task.abort();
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
        let mut stream = match tokio::time::timeout(
            CONNECT_TIMEOUT,
            TcpStream::connect(&authority),
        )
        .await
        {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => bail!("qu: {ONE_CONNECTION} ({error})"),
            Err(_) => bail!("qu: no answer from {authority}. {ONE_CONNECTION}"),
        };
        let traffic = Arc::new(Traffic::default());
        let request = midi::get_system_state();
        match tokio::time::timeout(SEND_LIMIT, stream.write_all(&request)).await {
            Ok(Ok(())) => traffic.count_sent(),
            Ok(Err(error)) => {
                bail!("qu: cannot send to {authority}: {error}. {ONE_CONNECTION}")
            }
            Err(_) => bail!("qu: no answer from {authority}. {ONE_CONNECTION}"),
        }
        let (read_half, write_half) = stream.into_split();
        let store = Arc::new(Mutex::new(State::default()));
        let session = Arc::new(Session {
            channel: AtomicU8::new(0),
            facts: OnceLock::new(),
            firmware: OnceLock::new(),
            error: OnceLock::new(),
            end_sync: AtomicBool::new(false),
        });
        let last_received = Arc::new(Mutex::new(Instant::now()));
        let ended = Arc::new(AtomicBool::new(false));
        let outbound = Arc::new(Outbound::default());
        let ready = Arc::new(AtomicBool::new(false));
        let (stop_tx, stop_rx) = watch::channel(false);
        let write_task = tokio::spawn(writer_task(
            write_half,
            outbound.clone(),
            ended.clone(),
            stop_rx.clone(),
            stop_tx.clone(),
            traffic.clone(),
        ));
        let read_task = tokio::spawn(reader_task(
            read_half,
            store.clone(),
            session.clone(),
            last_received.clone(),
            ended.clone(),
            updates,
            ready.clone(),
            stop_rx,
            stop_tx.clone(),
        ));

        let mut live = Live {
            generation: CONNECTIONS.fetch_add(1, Ordering::AcqRel),
            facts: models::offline(),
            info: MixerInfo {
                name: models::display_name(models::offline().name),
                model: models::offline().name.to_string(),
                firmware: String::new(),
                addr: authority.clone(),
            },
            addr: authority,
            store,
            session,
            last_received,
            ended,
            outbound,
            read_task,
            write_task,
            stop: stop_tx,
            traffic,
            access,
            hold,
            ready,
        };
        live.wait_ready().await?;
        let facts = live
            .session
            .facts
            .get()
            .copied()
            .ok_or_else(|| anyhow!("qu: model not reported"))?;
        let firmware = live.session.firmware.get().cloned().unwrap_or_default();
        live.facts = facts;
        live.info = MixerInfo {
            name: models::display_name(facts.name),
            model: facts.name.to_string(),
            firmware,
            addr: live.addr.clone(),
        };
        live.ready.store(true, Ordering::Release);
        Ok(live)
    }

    async fn wait_ready(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + STATE_LIMIT;
        let mut names_sent = false;
        let mut synced: Option<Instant> = None;
        loop {
            if let Some(error) = self.session.error.get() {
                bail!("{error}");
            }
            if self.ended.load(Ordering::Acquire) {
                if let Some(error) = self.session.error.get() {
                    bail!("{error}");
                }
                if self.session.facts.get().is_none() {
                    bail!("qu: {ONE_CONNECTION}");
                }
                bail!("qu: connection closed before the mixer state arrived");
            }
            if let Some(facts) = self.session.facts.get().copied() {
                if !names_sent {
                    let midi_channel = self.session.channel.load(Ordering::Acquire);
                    for ch in crate::names::channels(facts) {
                        let bytes = crate::names::request(midi_channel, ch);
                        self.queue_write(WriteKey::Request(ch), bytes)?;
                    }
                    names_sent = true;
                }
                if self.session.end_sync.load(Ordering::Acquire) {
                    let since = *synced.get_or_insert_with(Instant::now);
                    let named = self.state().names.len();
                    if named >= crate::names::channels(facts).len()
                        || since.elapsed() >= NAMES_WAIT
                    {
                        return Ok(());
                    }
                }
            }
            if Instant::now() >= deadline {
                if self.session.facts.get().is_none() {
                    bail!("qu: no answer from {}. {ONE_CONNECTION}", self.addr);
                }
                bail!(
                    "qu: initial state incomplete after {} s",
                    STATE_LIMIT.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.store.lock().unwrap()
    }

    pub(crate) fn channel(&self) -> u8 {
        self.session.channel.load(Ordering::Acquire)
    }

    pub(crate) fn admit_write(&self) -> anyhow::Result<()> {
        if self.hold.load(Ordering::Acquire) {
            bail!("qu: writes are held until the mixer is confirmed");
        }
        if self.ended.load(Ordering::Acquire) {
            bail!("qu: connection is closed; reconnect first");
        }
        if self.access == Access::ReadOnly {
            self.traffic.count_refused();
            bail!("qu: this connection only reads the mixer");
        }
        Ok(())
    }

    pub(crate) fn queue_write(
        &self,
        key: WriteKey,
        bytes: Vec<u8>,
    ) -> anyhow::Result<()> {
        if self.ended.load(Ordering::Acquire) {
            bail!("qu: connection is closed; reconnect first");
        }
        self.outbound.queue(key, bytes);
        Ok(())
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn silent_for(&self) -> Duration {
        self.last_received.lock().unwrap().elapsed()
    }
}

async fn send_bytes(
    sink: &mut OwnedWriteHalf,
    bytes: &[u8],
    traffic: &Traffic,
) -> bool {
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
    outbound: Arc<Outbound>,
    ended: Arc<AtomicBool>,
    mut stop_rx: watch::Receiver<bool>,
    stop: watch::Sender<bool>,
    traffic: Arc<Traffic>,
) {
    if send_bytes(&mut sink, &[midi::ACTIVE_SENSE], &traffic).await {
        let mut next_keepalive = tokio::time::Instant::now() + KEEPALIVE_EVERY;
        'write: loop {
            tokio::select! {
                _ = tokio::time::sleep_until(next_keepalive) => {
                    if !send_bytes(&mut sink, &[midi::ACTIVE_SENSE], &traffic).await {
                        break 'write;
                    }
                    next_keepalive = tokio::time::Instant::now() + KEEPALIVE_EVERY;
                }
                _ = outbound.ready.notified() => {
                    while let Some((_key, bytes)) = outbound.take() {
                        if !send_bytes(&mut sink, &bytes, &traffic).await {
                            break 'write;
                        }
                        next_keepalive = tokio::time::Instant::now() + KEEPALIVE_EVERY;
                    }
                }
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() {
                        break 'write;
                    }
                }
            }
        }
    }
    ended.store(true, Ordering::Release);
    outbound.clear();
    let _ = stop.send(true);
    let _ = tokio::time::timeout(SEND_LIMIT, sink.shutdown()).await;
}

#[allow(clippy::too_many_arguments)]
async fn reader_task(
    mut stream: OwnedReadHalf,
    store: Arc<Mutex<State>>,
    session: Arc<Session>,
    last_received: Arc<Mutex<Instant>>,
    ended: Arc<AtomicBool>,
    updates: broadcast::Sender<ParamUpdate>,
    ready: Arc<AtomicBool>,
    mut stop_rx: watch::Receiver<bool>,
    stop: watch::Sender<bool>,
) {
    let mut parser = midi::Parser::new();
    let mut buffer = [0_u8; 2048];
    let mut nrpn_ch = 0_u8;
    let mut nrpn_id = 0_u8;
    let mut nrpn_va = 0_u8;
    let mut keep = true;
    while keep {
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
            read = tokio::time::timeout(HEALTH_SILENCE, stream.read(&mut buffer)) => {
                match read {
                    Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                    Ok(Ok(count)) => {
                        *last_received.lock().unwrap() = Instant::now();
                        for message in parser.push(&buffer[..count]) {
                            match message {
                                Message::SysEx(bytes) => {
                                    if !handle_sysex(
                                        &bytes,
                                        &store,
                                        &session,
                                        &updates,
                                        &ready,
                                    ) {
                                        keep = false;
                                        break;
                                    }
                                }
                                Message::NoteOn { channel, note, velocity } => {
                                    if velocity == 0
                                        || channel != session.channel.load(Ordering::Acquire)
                                    {
                                        continue;
                                    }
                                    let Some(facts) = session.facts.get().copied() else {
                                        continue;
                                    };
                                    let on = velocity >= 0x40;
                                    let found = {
                                        let mut state = store.lock().unwrap();
                                        params::apply_mute(
                                            &mut state,
                                            facts,
                                            note,
                                            on,
                                        )
                                    };
                                    if ready.load(Ordering::Acquire) {
                                        params::announce(&updates, found, None);
                                    }
                                }
                                Message::ControlChange {
                                    channel,
                                    controller,
                                    value,
                                } => {
                                    if session.facts.get().is_none()
                                        || channel != session.channel.load(Ordering::Acquire)
                                    {
                                        continue;
                                    }
                                    match controller {
                                        0x63 => nrpn_ch = value,
                                        0x62 => nrpn_id = value,
                                        0x06 => nrpn_va = value,
                                        0x26 => {
                                            let Some(facts) =
                                                session.facts.get().copied()
                                            else {
                                                continue;
                                            };
                                            let found = {
                                                let mut state = store.lock().unwrap();
                                                params::apply_nrpn(
                                                    &mut state,
                                                    facts,
                                                    nrpn_ch,
                                                    nrpn_id,
                                                    nrpn_va,
                                                    value,
                                                )
                                            };
                                            if ready.load(Ordering::Acquire) {
                                                params::announce(&updates, found, None);
                                            }
                                        }
                                        _ => {}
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
    ended.store(true, Ordering::Release);
    let _ = stop.send(true);
}

fn handle_sysex(
    message: &[u8],
    store: &Mutex<State>,
    session: &Session,
    updates: &broadcast::Sender<ParamUpdate>,
    ready: &AtomicBool,
) -> bool {
    if let Some(reply) = midi::parse_identity(message) {
        let Some(facts) = models::from_box_id(reply.box_id) else {
            let error = openfader_core::unsupported_model(
                models::FAMILY,
                &format!("BoxID {}", reply.box_id),
            );
            let _ = session.error.set(error);
            return false;
        };
        session.channel.store(reply.channel & 0x0F, Ordering::Release);
        let _ = session.facts.set(facts);
        let _ = session
            .firmware
            .set(format!("{}.{}", reply.major, reply.minor));
        return true;
    }
    if let Some(channel) = midi::parse_end_sync(message) {
        let is_end = session.facts.get().is_some()
            && channel == session.channel.load(Ordering::Acquire);
        if is_end {
            session.end_sync.store(true, Ordering::Release);
        }
        return true;
    }
    if let Some((ch, name)) = crate::names::reply(message) {
        let Some(facts) = session.facts.get().copied() else {
            return true;
        };
        let found = {
            let mut state = store.lock().unwrap();
            state.names.insert(ch, name.clone());
            crate::names::updates_for_name(facts, ch, &name)
        };
        if ready.load(Ordering::Acquire) {
            params::announce(updates, found, None);
        }
    }
    true
}

fn normalize_addr(addr: &str) -> anyhow::Result<String> {
    let text = addr.trim();
    if text.is_empty() {
        bail!("qu: empty mixer address");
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
    let mut stream = match tokio::time::timeout_at(
        deadline,
        TcpStream::connect(&authority),
    )
    .await
    {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => bail!("qu: cannot connect to {authority}: {error}"),
        Err(_) => bail!("qu: no answer from {authority}"),
    };
    let request = midi::get_system_state();
    match tokio::time::timeout_at(deadline, stream.write_all(&request)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => bail!("qu: cannot send to {authority}: {error}"),
        Err(_) => bail!("qu: no answer from {authority}"),
    }
    let mut parser = midi::Parser::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let read = tokio::time::timeout_at(deadline, stream.read(&mut buffer)).await;
        match read {
            Ok(Ok(0)) | Err(_) => bail!("qu: no identity from {authority}"),
            Ok(Err(error)) => bail!("qu: connection to {authority} failed: {error}"),
            Ok(Ok(count)) => {
                for message in parser.push(&buffer[..count]) {
                    let Message::SysEx(bytes) = message else {
                        continue;
                    };
                    let Some(reply) = midi::parse_identity(&bytes) else {
                        continue;
                    };
                    let facts = models::from_box_id(reply.box_id).ok_or_else(|| {
                        anyhow!(
                            "{}",
                            openfader_core::unsupported_model(
                                models::FAMILY,
                                &format!("BoxID {}", reply.box_id),
                            )
                        )
                    })?;
                    return Ok(MixerIdentity {
                        model: facts.name.to_string(),
                        firmware: format!("{}.{}", reply.major, reply.minor),
                    });
                }
            }
        }
    }
}

impl QuDriver {
    pub(crate) async fn connect_access(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        *self.link.write().unwrap() = None;
        let live = Live::open(addr, access, self.hold.clone(), self.updates.clone())
            .await?;
        let traffic = live.traffic.clone();
        *self.link.write().unwrap() = Some(live);
        Ok(traffic)
    }

    pub async fn connect_read_only(
        &self,
        addr: &str,
    ) -> anyhow::Result<Arc<Traffic>> {
        self.connect_access(addr, Access::ReadOnly).await
    }

    pub(crate) async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        *self.link.write().unwrap() = None;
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
                .ok_or_else(|| anyhow!("qu: not connected"))?;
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
        probe_identity(&addr, IDENTITY_WAIT).await
    }

    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        if live.ended() {
            bail!("qu: connection is closed");
        }
        let silent = live.silent_for();
        if silent >= HEALTH_SILENCE {
            bail!(
                "qu: no message from the mixer for {:.1} s",
                silent.as_secs_f32()
            );
        }
        Ok(())
    }

    /// Answers from the open connection when it is to this address, because
    /// the mixer accepts only one.
    pub async fn identify(
        &self,
        ip: IpAddr,
        budget: Duration,
    ) -> Option<DiscoveredDevice> {
        let addr = SocketAddr::new(ip, PORT);
        let connected = {
            let guard = self.link.read().unwrap();
            guard
                .as_ref()
                .filter(|live| !live.ended() && live.addr == addr.to_string())
                .map(|live| MixerIdentity {
                    model: live.facts.name.to_string(),
                    firmware: live.info.firmware.clone(),
                })
        };
        let identity = match connected {
            Some(identity) => identity,
            None => probe_identity(&addr.to_string(), budget).await.ok()?,
        };
        Some(DiscoveredDevice {
            driver: "qu",
            addr,
            model: identity.model,
            raw: identity.firmware,
        })
    }

    pub async fn discover(&self, budget: Duration) -> Vec<DiscoveredDevice> {
        openfader_transport::discovery::discover_local(
            budget,
            |ip: IpAddr, wait: Duration| async move { self.identify(ip, wait).await },
        )
        .await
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
        guard
            .as_ref()
            .map_or(Duration::ZERO, Live::silent_for)
    }

    pub fn hold_writes(&self, hold: bool) {
        self.hold.store(hold, Ordering::Release);
    }
}
