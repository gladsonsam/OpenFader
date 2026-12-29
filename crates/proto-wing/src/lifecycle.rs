//! Connecting, identity, and reads that belong to one connection.
use crate::{
    mapping::{Mapping, WireKind},
    models, WingDriver,
};
use anyhow::{ensure, Context};
use openfader_core::{MixerInfo, ParamUpdate, ParamValue};
use openfader_transport::{
    discovery::wing_reply,
    read_only::{Access, Traffic},
    OscSession,
};
use rosc::OscType;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::broadcast, task::JoinHandle};
/// By then the search for changes has told the inserts of every strip. Only a
/// mixer without that search needs a request for each.
const INSERTS_AFTER: Duration = Duration::from_secs(20);
const REMOTE_LOCK: &str = "/$ctl/osc/ronly";

fn remote_lock_mapping() -> Mapping {
    Mapping {
        path: REMOTE_LOCK.into(),
        kind: WireKind::Int(0, 1),
        model: None,
    }
}

fn parse_remote_lock(msg: &rosc::OscMessage) -> Option<bool> {
    match remote_lock_mapping().decode(msg).ok()? {
        ParamValue::Float(0.) => Some(false),
        ParamValue::Float(1.) => Some(true),
        _ => None,
    }
}

async fn read_remote_lock(session: &Arc<OscSession>) -> Option<bool> {
    let msg = session
        .query_optional_timeout(REMOTE_LOCK, crate::QUERY_TIMEOUT)
        .await
        .ok()?;
    parse_remote_lock(&msg)
}

pub(crate) struct Link {
    pub(crate) session: Arc<OscSession>,
    pub(crate) info: MixerInfo,
    pub(crate) facts: &'static models::ModelFacts,
    pub(crate) updates: JoinHandle<()>,
    pub(crate) shared: Option<JoinHandle<()>>,
    pub(crate) inserts: Option<JoinHandle<()>>,
    pub(crate) scene: Option<JoinHandle<()>>,
    pub(crate) meters: Option<openfader_transport::wing::WingMeterSession>,
    pub(crate) push: Option<openfader_transport::wing_push::WingPushSession>,
    pub(crate) gate_scales: crate::gain_reduction::GateScales,
    pub(crate) color_count: u8,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.updates.abort();
        for task in [&self.shared, &self.inserts, &self.scene].into_iter().flatten() {
            task.abort();
        }
    }
}

impl WingDriver {
    pub(crate) fn session(&self) -> anyhow::Result<Arc<OscSession>> {
        self.link
            .read()
            .unwrap()
            .as_ref()
            .map(|l| l.session.clone())
            .context("WING: not connected")
    }
    pub(crate) fn ensure_current(&self, session: &Arc<OscSession>) -> anyhow::Result<()> {
        ensure!(
            Arc::ptr_eq(session, &self.session()?),
            "WING: connection changed during operation"
        );
        Ok(())
    }
    pub(crate) fn ensure_writable(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self
                .remote_locked
                .load(std::sync::atomic::Ordering::Acquire),
            "Remote control is locked on the mixer"
        );
        Ok(())
    }
    pub(crate) async fn read(&self, m: &Mapping) -> anyhow::Result<ParamValue> {
        let session = self.session()?;
        let msg = self.shared_reads.read(&session, &m.path).await?;
        self.ensure_current(&session)?;
        let value = m.decode(&msg)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(value)
    }
    /// Read a setting that was just written. See `OscSession::query_written`.
    pub(crate) async fn read_written(
        &self,
        m: &Mapping,
        agrees: impl Fn(&ParamValue) -> bool + Send + Sync,
    ) -> anyhow::Result<ParamValue> {
        let session = self.session()?;
        let msg = session
            .query_written(&m.path, crate::QUERY_TIMEOUT, &|reply: &rosc::OscMessage| {
                m.decode(reply).is_ok_and(|read| agrees(&read))
            })
            .await?;
        self.ensure_current(&session)?;
        let value = m.decode(&msg)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(value)
    }
    /// Whether the mixer still answers, whatever else is being read.
    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let session = self.session()?;
        let main = crate::mapping::mapping(openfader_core::StripId(64), "fader")?;
        let polls_lock = self
            .remote_lock_supported
            .load(std::sync::atomic::Ordering::Acquire);
        let lock_read = async {
            if !polls_lock {
                return None;
            }
            read_remote_lock(&session).await
        };
        let (reply, lock) = tokio::join!(
            session.query_health(&main.path, crate::QUERY_TIMEOUT, crate::shared_reads::is_value),
            lock_read,
        );
        let reply = reply?;
        self.ensure_current(&session)?;
        if let Some(locked) = lock {
            self.remote_locked
                .store(locked, std::sync::atomic::Ordering::Release);
        }
        main.decode(&reply)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(())
    }
    pub fn session_identity(&self) -> Option<openfader_core::MixerIdentity> {
        let link = self.link.read().unwrap();
        link.as_ref().map(|link| openfader_core::MixerIdentity {
            model: link.info.model.clone(),
            firmware: link.info.firmware.clone(),
        })
    }

    /// How long this mixer has left a request without any answer.
    pub fn silent_for(&self) -> Duration {
        let link = self.link.read().unwrap();
        link.as_ref()
            .map_or(Duration::ZERO, |link| link.session.silence().silent_for())
    }

    /// Whether the connection to this mixer cannot work any more.
    pub fn connection_ended(&self) -> bool {
        let link = self.link.read().unwrap();
        link.as_ref().is_some_and(|link| link.session.address_changed())
    }

    pub fn hold_writes(&self, hold: bool) {
        if let Some(link) = self.link.read().unwrap().as_ref() {
            link.session.hold_writes(hold);
        }
    }

    pub async fn read_identity(&self) -> anyhow::Result<openfader_core::MixerIdentity> {
        let reply = self
            .session()?
            .query_health("/?", Duration::from_secs(1), |_| true)
            .await?;
        let [OscType::String(raw)] = reply.args.as_slice() else {
            anyhow::bail!("WING: invalid identity response")
        };
        let told = wing_reply(raw).context("WING: invalid identity")?;
        Ok(openfader_core::MixerIdentity {
            model: told.model.into(),
            firmware: told.firmware.into(),
        })
    }

    /// Retire the current link and its generation-scoped state.
    fn drop_link(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.link.write().unwrap().take();
        self.key_listen.reset();
        self.shared.end();
        self.inserts.end();
        self.snapshot_log.end();
        self.preamp_users.begin();
        self.pushes.reset();
        self.observed.reset();
        self.reset_send_pan_links();
        self.remote_locked
            .store(false, std::sync::atomic::Ordering::Release);
        self.remote_lock_supported
            .store(false, std::sync::atomic::Ordering::Release);
        *self.last_control.lock().unwrap() = None;
    }
    /// Connect over a session that refuses everything but reads.
    pub async fn connect_read_only(&self, addr: &str) -> anyhow::Result<Arc<Traffic>> {
        self.connect_session(addr, Access::ReadOnly).await
    }

    pub(crate) async fn connect_session(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<Arc<Traffic>> {
        let _guard = self.lifecycle.lock().await;
        let peer = openfader_transport::resolve_peer(addr, 2223)?;
        // WING allows ONE global OSC event subscriber, so use query polling
        // by default: connecting must not steal another client's subscription.
        let session = Arc::new(OscSession::connect_as(peer, None, access).await?);
        let traffic = session.traffic();
        session.retry_reads();
        let (response, lock) = tokio::join!(
            session.query_timeout("/?", Duration::from_secs(2)),
            read_remote_lock(&session),
        );
        let response = response.map_err(|_| {
            anyhow::anyhow!(
                "no reply from {peer} - check the mixer is powered, on this network, and the IP is correct"
            )
        })?;
        let [OscType::String(raw)] = response.args.as_slice() else {
            anyhow::bail!("WING: invalid identity response")
        };
        let told = wing_reply(raw).context("WING: invalid identity")?;
        let facts = models::facts(told.model)
            .with_context(|| openfader_core::unsupported_model("WING", told.model))?;
        // A refused mixer must not end the session that is in use.
        self.rta.stop().await;
        self.stop_signals().await;
        self.drop_link();
        self.remote_locked
            .store(lock == Some(true), std::sync::atomic::Ordering::Release);
        self.remote_lock_supported
            .store(lock.is_some(), std::sync::atomic::Ordering::Release);
        let color_count = if crate::catalogue::has_legacy_dynamics_selectors(told.firmware) {
            12
        } else {
            crate::catalogue::color_count(&session).await
        };
        let info = MixerInfo {
            name: told.name.into(),
            model: told.model.into(),
            firmware: told.firmware.into(),
            addr: peer.to_string(),
        };
        let mut received = session.subscribe_received_updates();
        let tx = self.updates.clone();
        let last_control = self.last_control.clone();
        let firmware = info.firmware.clone();
        let gate_scales = crate::gain_reduction::GateScales::default();
        let reported_gates = gate_scales.clone();
        let note_shared = self.note_shared();
        let note_inserts = self.note_inserts();
        let preamp_users = self.preamp_users.clone();
        let pushes = self.pushes.clone();
        let observed = self.observed.clone();
        session.set_write_observer(move |addr| {
            preamp_users.wrote(addr);
            pushes.wrote(addr);
        })?;
        let updates = tokio::spawn(async move {
            let told = crate::told::told_by_address(&firmware);
            loop {
                let (at, msg) = match received.recv().await {
                    Ok(v) => v,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                reported_gates.note(&msg);
                observed.note(at, &msg);
                note_shared(at, &msg);
                note_inserts(at, &msg);
                for (strip, id, m) in told.get(&msg.addr).into_iter().flatten() {
                    if let Ok(value) = m.decode(&msg) {
                        *last_control.lock().unwrap() = Some(at);
                        let _ = tx.send(ParamUpdate {
                            received_at: at,
                            strip: *strip,
                            param: (*id).into(),
                            value,
                        });
                    }
                }
            }
        });
        let meters = match crate::meters::connect(peer, &session).await {
            Ok(meters) => Some(meters),
            Err(error) => {
                openfader_core::diagnostic!("WING: native meters unavailable: {error}");
                None
            }
        };
        let push = (access == Access::Full).then(|| {
            openfader_transport::wing_push::WingPushSession::spawn(
                std::net::SocketAddr::new(peer.ip(), 2222),
                session.guard(),
            )
        });
        let generation = self
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        self.shared.begin(generation, &info.addr);
        self.inserts
            .begin(generation, crate::effect_inserts::points());
        // A connection that only reads offers nothing to change.
        let shared = (access == Access::Full).then(|| {
            let desk = crate::shared::SharedDesk::new(session.clone(), self.shared_defs.clone());
            tokio::spawn(self.shared.clone().follow(desk, generation))
        });
        let inserts = (access == Access::Full).then(|| {
            let rack = crate::effect_inserts::InsertRack::new(session.clone());
            tokio::spawn(self.inserts.clone().follow(rack, generation, INSERTS_AFTER))
        });
        let scene = (access == Access::Full).then(|| {
            let log = self.snapshot_log.begin("mixer-show");
            tokio::spawn(crate::current_scene::follow(session.clone(), log))
        });
        self.start_rta(session.clone(), peer, generation);
        *self.link.write().unwrap() = Some(Link {
            session,
            info,
            facts,
            updates,
            shared,
            inserts,
            scene,
            meters,
            push,
            gate_scales,
            color_count,
        });
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(traffic)
    }
    pub(crate) async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        self.rta.stop().await;
        self.stop_signals().await;
        self.drop_link();
        Ok(())
    }
}
