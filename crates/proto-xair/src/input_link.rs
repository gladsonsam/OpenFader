//! Reviewed direct stereo-link changes on verified XR18 consoles.
use super::*;
use anyhow::{bail, ensure, Context, Result};
use openfader_core::ParamUpdate;
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(crate) mod changes;
pub(crate) mod sample;
use sample::{capture, Sample};

pub(crate) type Receives = broadcast::Receiver<(Instant, OscMessage)>;
type Check<'a> = &'a (dyn Fn(&[StripId]) -> Result<()> + Send + Sync);

// During a reviewed input link, fader and mute traffic on unrelated
// channel pairs can use the same dispatch permit. Every such send keeps
// the writer alive. This prevents a later global policy or bus-link write
// from racing a surface command, even if the link future is cancelled.
type Permit = Arc<tokio::sync::OwnedRwLockWriteGuard<()>>;

#[derive(Default)]
pub(super) struct SurfaceWindow {
    active: std::sync::Mutex<Option<ActivePair>>,
}
struct ActivePair {
    generation: u64,
    members: [StripId; 2],
    permit: Permit,
}
pub(crate) struct WindowGuard<'a>(&'a SurfaceWindow);
impl Drop for WindowGuard<'_> {
    fn drop(&mut self) {
        self.0.active.lock().unwrap().take();
    }
}
impl SurfaceWindow {
    pub(crate) fn open(
        &self,
        generation: u64,
        members: [StripId; 2],
        permit: Permit,
    ) -> WindowGuard<'_> {
        *self.active.lock().unwrap() = Some(ActivePair {
            generation,
            members,
            permit,
        });
        WindowGuard(self)
    }
    pub(super) fn share(&self, strip: StripId, generation: u64) -> Option<Permit> {
        let window = self.active.lock().unwrap();
        let active = window.as_ref()?;
        (active.generation == generation && !active.members.contains(&strip))
            .then(|| active.permit.clone())
    }
}

pub struct Change {
    pub key: String,
    pub field: String,
    pub label: String,
    pub before: String,
    pub after: String,
}

pub struct Review {
    driver: Arc<XAirDriver>,
    generation: u64,
    pub members: [StripId; 2],
    mix_revisions: [u64; 2],
    pub changes: Vec<Change>,
    linked: bool,
    address: String,
    before: Arc<Sample>,
    after: Sample,
    observer: Observer,
}

pub(crate) struct Observer {
    stop: Option<oneshot::Sender<()>>,
    monitor: tokio::task::JoinHandle<Result<Receives>>,
}

impl Observer {
    pub(crate) fn start(rx: Receives, sample: Arc<Sample>) -> Self {
        let (stop, stopped) = oneshot::channel();
        let monitor = tokio::spawn(watch(rx, sample, stopped));
        Self {
            stop: Some(stop),
            monitor,
        }
    }

    pub(crate) async fn finish(mut self) -> Result<Receives> {
        let _ = self.stop.take().unwrap().send(());
        (&mut self.monitor).await?
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.monitor.abort();
    }
}

pub(crate) fn drain(rx: &mut Receives, sample: &Sample) -> Result<()> {
    loop {
        match rx.try_recv() {
            Ok((_, msg)) => sample.agrees(&msg)?,
            Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
            Err(_) => bail!("Lost stereo pair updates. Review again."),
        }
    }
}

// Keep up with ordered query replies and pushes while the operator reads
// the preview. Changing a setting back does not resurrect an old review.
async fn watch(
    mut rx: Receives,
    sample: Arc<Sample>,
    mut stop: oneshot::Receiver<()>,
) -> Result<Receives> {
    let deadline = tokio::time::sleep(Duration::from_secs(60));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            _=&mut stop=>return Ok(rx),
            _=&mut deadline=>bail!("Stereo pair review expired"),
            msg=rx.recv()=>sample.agrees(&msg.context("Lost stereo pair updates")?.1)?,
        }
    }
}

impl XAirDriver {
    pub fn supports_input_link_review(&self) -> bool {
        self.known_model() && self.connected.load(Ordering::Acquire)
    }

    fn link_session(&self, generation: u64) -> Result<()> {
        ensure!(
            self.supports_input_link_review()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.link_policy_pending.load(Ordering::Acquire) == 0
                && self.bus_link_pending.load(Ordering::Acquire) == 0,
            "Mixer session or link settings changed"
        );
        Ok(())
    }

    pub async fn review_input_link(
        self: Arc<Self>,
        strip: StripId,
        linked: bool,
        check: Check<'_>,
    ) -> Result<Review> {
        let (index, address) = assignments::channel_link_address(strip)?;
        let members = [StripId(index as u16 * 2), StripId(index as u16 * 2 + 1)];
        let generation = self.connection_generation.load(Ordering::Acquire);
        self.link_session(generation)?;
        check(&members)?;
        let model = self.model_facts().context("Unknown mixer model")?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut rx = session.subscribe_received_updates();
        let mix_revisions = members.map(|m| self.input_mix_lanes[usize::from(m.0)].revision());
        let before = Arc::new(capture(&session, members, &address, linked, model).await?);
        let (after, changes) = changes::predict(&self, members, &address, linked, &before, model)?;
        drain(&mut rx, &before)?;
        self.link_session(generation)?;
        check(&members)?;
        let observer = Observer::start(rx, before.clone());
        Ok(Review {
            driver: self,
            generation,
            members,
            mix_revisions,
            changes,
            linked,
            address,
            before,
            after,
            observer,
        })
    }
}

impl Review {
    pub async fn commit(self, check: Check<'_>, attempted: &mut bool) -> Result<Vec<ParamUpdate>> {
        let Self {
            driver,
            generation,
            members,
            mix_revisions,
            linked,
            address,
            before,
            after,
            observer,
            ..
        } = self;
        let authorize = || {
            driver.link_session(generation)?;
            check(&members)
        };
        authorize()?;
        let model = driver.model_facts().context("Unknown mixer model")?;
        let permit = Arc::new(driver.bus_dispatch.clone().write_owned().await);
        let _window = driver.input_link_window.open(generation, members, permit);
        let _processor = driver.processor_lane.write().await;
        let _preamp = driver.preamp_write.lock().await;
        // The desk may not echo edits made by this same sender. Require the
        // original mix revisions and keep both lanes in channel order.
        let [left, right] = members.map(|m| &driver.input_mix_lanes[usize::from(m.0)]);
        let _left = left.reviewed(mix_revisions[0]).await?;
        let _right = right.reviewed(mix_revisions[1]).await?;
        let session = driver.session().await?.as_ref().unwrap().clone();
        authorize()?;
        ensure!(
            !observer.monitor.is_finished(),
            "Stereo pair changed. Review again."
        );
        ensure!(
            capture(&session, members, &address, linked, model).await? == *before,
            "Pair changed. Review again."
        );
        // Retain the session lock only for the final check and dispatch.
        let guard = driver.session().await?;
        ensure!(
            Arc::ptr_eq(&session, guard.as_ref().unwrap()),
            "Mixer session changed"
        );
        let rx = std::sync::Mutex::new(observer.finish().await?);
        let checked = || {
            authorize()?;
            drain(&mut rx.lock().unwrap(), &before)
        };
        checked()?;
        {
            // Invalidate the old observation before dispatch. A missing ACK
            // must not unlock single-strip edits on a possibly linked pair.
            let index = usize::from(members[0].0 / 2);
            let mut writes = driver.link_writes.lock().unwrap();
            writes[index] = Some(Instant::now());
            driver.link_cache.lock().unwrap()[index] = None;
        }
        session
            .send_checked(&address, vec![OscType::Int(i32::from(linked))], &checked)
            .await?;
        *attempted = true;
        drop(guard);
        driver.preamp_routes_changed();
        authorize()?;
        let mut rx = rx.into_inner().unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = Instant::now();
        ensure!(
            capture(&session, members, &address, linked, model).await? == after,
            "Stereo pair readback differs. Check both inputs."
        );
        let read = session
            .query_timeout(&address, Duration::from_millis(350))
            .await?;
        after.agrees(&read)?;
        drain(&mut rx, &after)?;
        authorize()?;
        let mut updates = Vec::new();
        for (path, value) in &after.values {
            if before.values.get(path) == Some(value) || path.starts_with("/headamp/") {
                continue;
            }
            let msg = OscMessage {
                addr: path.clone(),
                args: vec![value.clone()],
            };
            for (strip, param, value) in parse_inbound(&msg) {
                if members.contains(&StripId(strip)) {
                    updates.push(ParamUpdate {
                        received_at: started,
                        strip: StripId(strip),
                        param: param.into(),
                        value,
                    });
                }
            }
        }
        Ok(updates)
    }
}
