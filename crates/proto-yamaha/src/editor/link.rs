//! The binary editor connection: link, keep-alive, snapshot readback and writes.

use super::params::{self, Store};
use super::wire::{self, Message};
use crate::models::ModelFacts;
use crate::YamahaDriver;
use anyhow::{anyhow, bail};
use openfader_core::{ParamUpdate, ParamValue, StripId};
use openfader_transport::read_only::Traffic;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const READY_LIMIT: Duration = Duration::from_secs(10);
const SILENCE_LIMIT: Duration = Duration::from_secs(3);
const KEEPALIVE_EVERY: Duration = Duration::from_millis(50);
const BACKOFF: [u64; 5] = [2, 3, 5, 8, 10];
const MAX_OUTBOUND: usize = 256;
const MAX_PENDING: usize = 128;

/// The editor port on the same host as the text connection.
pub(crate) fn editor_addr(text_addr: &str) -> Option<String> {
    port_addr(text_addr, wire::PORT)
}

pub(crate) fn port_addr(text_addr: &str, port: u16) -> Option<String> {
    if let Ok(addr) = text_addr.parse::<std::net::SocketAddr>() {
        return Some(std::net::SocketAddr::new(addr.ip(), port).to_string());
    }
    let (host, _) = text_addr.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    Some(format!("{host}:{port}"))
}

pub(crate) struct Outbound {
    queue: Mutex<VecDeque<(Option<u32>, Vec<u8>)>>,
    pub(crate) wake: Notify,
}

impl Outbound {
    pub(crate) fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Notify::new(),
        }
    }

    pub(crate) fn queue(&self, key: Option<u32>, bytes: Vec<u8>) -> bool {
        let mut queue = self.queue.lock().unwrap();
        if let Some(index) =
            key.and_then(|key| queue.iter_mut().position(|(known, _)| *known == Some(key)))
        {
            queue[index].1 = bytes;
            self.wake.notify_one();
            return true;
        }
        if queue.len() >= MAX_OUTBOUND {
            return false;
        }
        queue.push_back((key, bytes));
        self.wake.notify_one();
        true
    }

    pub(crate) fn take(&self) -> Option<Vec<u8>> {
        self.queue
            .lock()
            .unwrap()
            .pop_front()
            .map(|(_, bytes)| bytes)
    }

    pub(crate) fn clear(&self) {
        self.queue.lock().unwrap().clear();
    }
}

struct Shared {
    store: Mutex<Store>,
    out: Mutex<Option<Arc<Outbound>>>,
    traffic: Arc<Traffic>,
    ready: Arc<Notify>,
}

pub(crate) struct BinaryEditor {
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for BinaryEditor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl BinaryEditor {
    pub fn spawn(
        addr: String,
        facts: ModelFacts,
        updates: broadcast::Sender<ParamUpdate>,
        traffic: Arc<Traffic>,
        stop: watch::Receiver<bool>,
    ) -> Self {
        let shared = Arc::new(Shared {
            store: Mutex::new(Store::new(facts, updates)),
            out: Mutex::new(None),
            traffic,
            ready: Arc::new(Notify::new()),
        });
        let task_shared = shared.clone();
        let wake = shared.ready.clone();
        let task = tokio::spawn(async move {
            let connect_shared = task_shared.clone();
            let ready_shared = task_shared.clone();
            let clear_shared = task_shared.clone();
            supervise(
                stop,
                move |session_stop| {
                    let addr = addr.clone();
                    let shared = connect_shared.clone();
                    async move { connect_session(&addr, &shared, &session_stop).await }
                },
                move || ready_shared.store.lock().unwrap().ready(),
                wake,
                move || clear_session(&clear_shared),
            )
            .await;
        });
        Self { shared, task }
    }

    pub fn revision(&self) -> u64 {
        self.shared.store.lock().unwrap().revision()
    }

    pub fn capabilities(&self) -> &'static [&'static str] {
        self.shared.store.lock().unwrap().capabilities()
    }

    pub fn applicable(&self, param: &str) -> Vec<u16> {
        self.shared.store.lock().unwrap().applicable(param)
    }

    pub fn read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.shared.store.lock().unwrap().read_value(strip, param)
    }

    pub fn write(&self, strip: StripId, param: &str, value: &ParamValue) -> anyhow::Result<()> {
        let frames = self
            .shared
            .store
            .lock()
            .unwrap()
            .write_frames(strip, param, value)?;
        if frames.is_empty() {
            return Ok(());
        }
        let outbound = self
            .shared
            .out
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("yamaha: editor connection is not ready"))?;
        let param_key = u32::from(
            params::param_key(param)
                .ok_or_else(|| anyhow!("yamaha: {param} is not a dynamics control"))?,
        );
        for (index, frame) in frames.into_iter().enumerate() {
            let key = (u32::from(strip.0) << 12) | (param_key << 4) | (index as u32 & 0x0f);
            if !outbound.queue(Some(key), frame) {
                bail!("yamaha: editor write queue is full");
            }
        }
        Ok(())
    }
}

pub(crate) struct Session {
    tasks: Vec<JoinHandle<()>>,
    cancel: watch::Sender<bool>,
    lost: Arc<Notify>,
}

impl Session {
    pub(crate) fn new(
        tasks: Vec<JoinHandle<()>>,
        cancel: watch::Sender<bool>,
        lost: Arc<Notify>,
    ) -> Self {
        Self {
            tasks,
            cancel,
            lost,
        }
    }

    async fn stop(self) {
        let _ = self.cancel.send(true);
        for task in &self.tasks {
            task.abort();
        }
        for task in self.tasks {
            let _ = task.await;
        }
    }
}

pub(crate) async fn supervise<C, Fut, R, L>(
    mut stop: watch::Receiver<bool>,
    mut connect: C,
    ready: R,
    wake: Arc<Notify>,
    clear: L,
) where
    C: FnMut(watch::Receiver<bool>) -> Fut,
    Fut: std::future::Future<Output = Result<Session, ()>>,
    R: Fn() -> bool,
    L: Fn(),
{
    let mut attempt = 0usize;
    loop {
        if *stop.borrow() {
            break;
        }
        let session = match connect(stop.clone()).await {
            Ok(session) => session,
            Err(()) => {
                clear();
                let wait = BACKOFF[attempt.min(BACKOFF.len() - 1)];
                wait_backoff(&mut stop, wait).await;
                attempt = (attempt + 1).min(BACKOFF.len() - 1);
                continue;
            }
        };
        let mut is_ready = false;
        let deadline = tokio::time::Instant::now() + READY_LIMIT;
        loop {
            if *stop.borrow() {
                break;
            }
            if ready() {
                is_ready = true;
                break;
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break;
            }
            tokio::select! {
                _ = stop.changed() => break,
                _ = session.lost.notified() => break,
                _ = wake.notified() => {}
                _ = tokio::time::sleep(left) => break,
            }
        }
        if is_ready {
            attempt = 0;
            tokio::select! {
                _ = stop.changed() => {}
                _ = session.lost.notified() => {}
            }
        }
        session.stop().await;
        clear();
        if *stop.borrow() {
            break;
        }
        let wait = BACKOFF[attempt.min(BACKOFF.len() - 1)];
        wait_backoff(&mut stop, wait).await;
        attempt = (attempt + 1).min(BACKOFF.len() - 1);
    }
    clear();
}

async fn wait_backoff(stop: &mut watch::Receiver<bool>, seconds: u64) {
    if *stop.borrow() {
        return;
    }
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
        _ = stop.changed() => {}
    }
}

fn clear_session(shared: &Shared) {
    if let Some(out) = shared.out.lock().unwrap().take() {
        out.clear();
    }
    shared.store.lock().unwrap().reset();
}

async fn connect_session(
    addr: &str,
    shared: &Arc<Shared>,
    stop: &watch::Receiver<bool>,
) -> Result<Session, ()> {
    let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
        Ok(Ok(stream)) => stream,
        _ => return Err(()),
    };
    let _ = stream.set_nodelay(true);
    let (read_half, write_half) = stream.into_split();
    let outbound = Arc::new(Outbound::new());
    shared.store.lock().unwrap().reset();
    shared.out.lock().unwrap().replace(outbound.clone());
    for frame in wire::subscription_frames() {
        if !outbound.queue(None, frame) {
            shared.out.lock().unwrap().take();
            return Err(());
        }
    }
    let (cancel, cancel_rx) = watch::channel(false);
    let lost = Arc::new(Notify::new());
    let writer = tokio::spawn(writer_task(
        write_half,
        outbound.clone(),
        cancel_rx.clone(),
        stop.clone(),
        shared.traffic.clone(),
        lost.clone(),
    ));
    let reader = tokio::spawn(reader_task(
        read_half,
        shared.clone(),
        outbound,
        cancel_rx,
        stop.clone(),
        lost.clone(),
    ));
    Ok(Session::new(vec![writer, reader], cancel, lost))
}

pub(crate) async fn wait_stop(stop: &mut watch::Receiver<bool>, cancel: &mut watch::Receiver<bool>) {
    if *stop.borrow() || *cancel.borrow() {
        return;
    }
    tokio::select! {
        _ = stop.changed() => {}
        _ = cancel.changed() => {}
    }
}

async fn send_frame(sink: &mut OwnedWriteHalf, bytes: &[u8], traffic: &Traffic) -> bool {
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
    mut cancel: watch::Receiver<bool>,
    mut stop: watch::Receiver<bool>,
    traffic: Arc<Traffic>,
    lost: Arc<Notify>,
) {
    let mut ticker = tokio::time::interval_at(
        tokio::time::Instant::now() + KEEPALIVE_EVERY,
        KEEPALIVE_EVERY,
    );
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    'write: loop {
        while let Some(bytes) = outbound.take() {
            if !send_frame(&mut sink, &bytes, &traffic).await {
                break 'write;
            }
        }
        tokio::select! {
            _ = ticker.tick() => {
                let bytes = wire::keepalive();
                if !send_frame(&mut sink, &bytes, &traffic).await {
                    break 'write;
                }
            }
            _ = outbound.wake.notified() => {}
            _ = wait_stop(&mut stop, &mut cancel) => break 'write,
        }
    }
    let _ = tokio::time::timeout(SEND_LIMIT, sink.shutdown()).await;
    lost.notify_one();
}

async fn reader_task(
    mut stream: OwnedReadHalf,
    shared: Arc<Shared>,
    outbound: Arc<Outbound>,
    mut cancel: watch::Receiver<bool>,
    mut stop: watch::Receiver<bool>,
    lost: Arc<Notify>,
) {
    let mut frames = wire::FrameStream::new();
    let mut buffer = [0u8; 8192];
    let mut last_received = Instant::now();
    let mut pending: Vec<Message> = Vec::new();
    'read: loop {
        let read = tokio::select! {
            _ = wait_stop(&mut stop, &mut cancel) => break 'read,
            result = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buffer)) => result,
        };
        match read {
            Err(_) => {
                if last_received.elapsed() >= SILENCE_LIMIT {
                    break 'read;
                }
                continue;
            }
            Ok(Ok(0)) | Ok(Err(_)) => break 'read,
            Ok(Ok(count)) => {
                last_received = Instant::now();
                let got = match frames.push(&buffer[..count]) {
                    Ok(frames) => frames,
                    Err(()) => break 'read,
                };
                for frame in got {
                    let Some(message) = wire::decode(&frame.body) else {
                        continue;
                    };
                    if let Some(ack) = wire::ack(&frame) {
                        let _ = outbound.queue(None, ack);
                    }
                    if let Some(blob) = params::snapshot_blob(&message) {
                        let applied = {
                            let mut store = shared.store.lock().unwrap();
                            store.apply_snapshot(blob).is_ok()
                        };
                        if applied {
                            shared.ready.notify_one();
                            let old = std::mem::take(&mut pending);
                            for message in old {
                                let mut store = shared.store.lock().unwrap();
                                store.apply_delta(&message);
                            }
                        }
                        continue;
                    }
                    let mut waiting = false;
                    {
                        let mut store = shared.store.lock().unwrap();
                        if store.ready() {
                            store.apply_delta(&message);
                        } else {
                            waiting = true;
                        }
                    }
                    if waiting && pending.len() < MAX_PENDING {
                        pending.push(message);
                    }
                }
            }
        }
    }
    lost.notify_one();
}

impl YamahaDriver {
    pub fn editor_revision(&self) -> u64 {
        let guard = self.link.read().unwrap();
        guard
            .as_ref()
            .and_then(|live| live.editor.as_ref())
            .map_or(0, |editor| editor.revision())
    }

    pub(crate) fn editor_capabilities(&self) -> Option<&'static [&'static str]> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let editor = live.editor.as_ref()?;
        Some(editor.capabilities())
    }

    pub(crate) fn editor_applicable(&self, param: &str) -> Option<Vec<u16>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let editor = live.editor.as_ref()?;
        Some(editor.applicable(param))
    }

    pub(crate) fn editor_read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        if !live.facts.editor_connection && !live.facts.sysex_connection {
            bail!("yamaha: {param} is not available on this model");
        }
        let editor = live
            .editor
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: editor connection is not available"))?;
        editor.read(strip, param)
    }

    pub(crate) fn editor_write(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        if !live.facts.editor_connection && !live.facts.sysex_connection {
            bail!("yamaha: {param} is not available on this model");
        }
        live.admit_write()?;
        let editor = live
            .editor
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: editor connection is not available"))?;
        editor.write(strip, param, &value)
    }
}
