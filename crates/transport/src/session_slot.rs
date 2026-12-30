//! The one live connection of a driver: connect, identity and health.

use crate::read_only::{Access, Traffic};
use anyhow::{bail, ensure, Context};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate};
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
    /// What the driver expects before the mixer has told what it is.
    type Plan: Clone + Send + Sync;
    /// Connect and read what the app needs first.
    fn open(
        addr: String,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
        plan: Self::Plan,
    ) -> impl Future<Output = anyhow::Result<Self>> + Send;
    /// Say goodbye and close.
    fn close(self) -> impl Future<Output = ()> + Send {
        async { drop(self) }
    }
    fn info(&self) -> &MixerInfo;
    fn traffic(&self) -> Arc<Traffic>;
    fn ended(&self) -> bool;
    fn end_reason(&self) -> Option<String> {
        None
    }
    fn silent_for(&self) -> Duration;
    /// Ask which mixer answers there, over a connection of its own.
    fn probe_identity(
        addr: &str,
        budget: Duration,
    ) -> impl Future<Output = anyhow::Result<MixerIdentity>> + Send;
}

pub struct SessionSlot<L: LiveLink> {
    pub plan: L::Plan,
    pub updates: broadcast::Sender<ParamUpdate>,
    link: RwLock<Option<L>>,
    lifecycle: tokio::sync::Mutex<()>,
    hold: Arc<AtomicBool>,
    generation: AtomicU64,
}

impl<L: LiveLink<Plan: Default>> Default for SessionSlot<L> {
    fn default() -> Self {
        Self::new(L::Plan::default())
    }
}

fn identity(info: &MixerInfo) -> MixerIdentity {
    MixerIdentity {
        model: info.model.clone(),
        firmware: info.firmware.clone(),
    }
}

impl<L: LiveLink> SessionSlot<L> {
    pub fn new(plan: L::Plan) -> Self {
        Self {
            plan,
            link: RwLock::new(None),
            lifecycle: tokio::sync::Mutex::new(()),
            hold: Arc::default(),
            updates: broadcast::channel(8192).0,
            generation: AtomicU64::new(0),
        }
    }

    pub fn read(&self) -> RwLockReadGuard<'_, Option<L>> {
        self.link.read().unwrap()
    }

    /// The open connection, or an error that says there is none.
    pub fn live<T>(&self, use_it: impl FnOnce(&L) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let guard = self.read();
        use_it(guard.as_ref().with_context(|| format!("{}: not connected", L::NAME))?)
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
        self.close().await;
        let addr = normalize_addr(L::NAME, addr, L::PORT)?;
        let (hold, updates) = (self.hold.clone(), self.updates.clone());
        let live = L::open(addr, access, hold, updates, self.plan.clone()).await?;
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
        self.close().await;
    }

    async fn close(&self) {
        let live = self.link.write().unwrap().take();
        if let Some(live) = live {
            live.close().await;
        }
    }

    pub fn info(&self) -> anyhow::Result<MixerInfo> {
        self.live(|live| Ok(live.info().clone()))
    }

    pub fn identity(&self) -> Option<MixerIdentity> {
        self.read().as_ref().map(|live| identity(live.info()))
    }

    pub async fn read_identity(&self) -> anyhow::Result<MixerIdentity> {
        let (info, ended) = self.live(|live| Ok((live.info().clone(), live.ended())))?;
        if !ended {
            return Ok(identity(&info));
        }
        L::probe_identity(&info.addr, IDENTITY_WAIT).await
    }

    pub fn check_health(&self) -> anyhow::Result<()> {
        self.live(|live| {
            if live.ended() {
                let reason = live.end_reason();
                bail!(reason.unwrap_or_else(|| format!("{}: connection is closed", L::NAME)));
            }
            let silent = live.silent_for();
            ensure!(
                silent < L::HEALTH_SILENCE,
                "{}: no message from the mixer for {:.1} s",
                L::NAME,
                silent.as_secs_f32()
            );
            Ok(())
        })
    }

    pub fn ended(&self) -> bool {
        self.read().as_ref().is_some_and(L::ended)
    }

    pub fn silent_for(&self) -> Duration {
        self.read().as_ref().map_or(Duration::ZERO, L::silent_for)
    }
}

pub fn normalize_addr(driver: &str, addr: &str, port: u16) -> anyhow::Result<String> {
    // Some copy the address from the browser.
    let text = addr.trim().trim_start_matches("http://").trim_end_matches('/');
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
