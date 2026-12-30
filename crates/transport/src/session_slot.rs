//! The one live connection of a driver: connect, identity and health.

use crate::read_only::{Access, Traffic};
use anyhow::{bail, ensure, Context};
use openfader_core::{MixerIdentity, ParamUpdate};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::time::Duration;
use tokio::sync::broadcast;

const IDENTITY_WAIT: Duration = Duration::from_secs(2);

/// An open connection to a mixer. Dropping it closes it.
pub trait LiveLink: Sized + Send + Sync {
    const NAME: &'static str;
    const PORT: u16;
    const HEALTH_SILENCE: Duration;
    /// Connect and read what the app needs first.
    fn open(
        addr: String,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
    ) -> impl Future<Output = anyhow::Result<Self>> + Send;
    fn addr(&self) -> &str;
    fn identity(&self) -> MixerIdentity;
    fn traffic(&self) -> Arc<Traffic>;
    fn ended(&self) -> bool;
    fn silent_for(&self) -> Duration;
    /// Ask which mixer answers there, over a connection of its own.
    fn probe_identity(
        addr: &str,
        budget: Duration,
    ) -> impl Future<Output = anyhow::Result<MixerIdentity>> + Send;
}

pub struct SessionSlot<L> {
    link: RwLock<Option<L>>,
    lifecycle: tokio::sync::Mutex<()>,
    hold: Arc<AtomicBool>,
    updates: broadcast::Sender<ParamUpdate>,
    generation: AtomicU64,
}

impl<L> Default for SessionSlot<L> {
    fn default() -> Self {
        Self {
            link: RwLock::new(None),
            lifecycle: tokio::sync::Mutex::new(()),
            hold: Arc::default(),
            updates: broadcast::channel(8192).0,
            generation: AtomicU64::new(0),
        }
    }
}

impl<L: LiveLink> SessionSlot<L> {
    pub fn read(&self) -> RwLockReadGuard<'_, Option<L>> {
        self.link.read().unwrap()
    }

    pub fn updates(&self) -> broadcast::Receiver<ParamUpdate> {
        self.updates.subscribe()
    }

    /// Another number for every connection.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn hold_writes(&self, hold: bool) {
        self.hold.store(hold, Ordering::Release);
    }

    pub async fn connect(&self, addr: &str, access: Access) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        drop(self.link.write().unwrap().take());
        let addr = normalize_addr(L::NAME, addr, L::PORT)?;
        let live = L::open(addr, access, self.hold.clone(), self.updates.clone()).await?;
        let traffic = live.traffic();
        let mut link = self.link.write().unwrap();
        // What was held back belonged to the connection before.
        self.hold.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        *link = Some(live);
        Ok(traffic)
    }

    pub async fn disconnect(&self) {
        let _guard = self.lifecycle.lock().await;
        drop(self.link.write().unwrap().take());
    }

    pub fn identity(&self) -> Option<MixerIdentity> {
        self.read().as_ref().map(L::identity)
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let addr = {
            let guard = self.read();
            let live = guard.as_ref().with_context(|| format!("{}: not connected", L::NAME))?;
            if !live.ended() {
                return Ok(live.identity());
            }
            live.addr().to_string()
        };
        L::probe_identity(&addr, IDENTITY_WAIT).await
    }

    pub fn check_health(&self) -> anyhow::Result<()> {
        let guard = self.read();
        let live = guard.as_ref().with_context(|| format!("{}: not connected", L::NAME))?;
        ensure!(!live.ended(), "{}: connection is closed", L::NAME);
        let silent = live.silent_for();
        ensure!(
            silent < L::HEALTH_SILENCE,
            "{}: no message from the mixer for {:.1} s",
            L::NAME,
            silent.as_secs_f32()
        );
        Ok(())
    }

    pub fn ended(&self) -> bool {
        self.read().as_ref().is_some_and(L::ended)
    }

    pub fn silent_for(&self) -> Duration {
        self.read().as_ref().map_or(Duration::ZERO, L::silent_for)
    }
}

pub fn normalize_addr(driver: &str, addr: &str, port: u16) -> anyhow::Result<String> {
    let text = addr.trim();
    if text.is_empty() {
        bail!("{driver}: empty mixer address");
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
        return Ok(SocketAddr::new(ip, port).to_string());
    }
    Ok(format!("{text}:{port}"))
}
