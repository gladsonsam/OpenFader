//! Session lifecycle, correlated reads, discovery identity validation and meters.
use crate::{
    mapping::{self, mapping, root, Mapping, STRIPS, TOPOLOGY},
    models,
    WingDriver,
};
use anyhow::{ensure, Context};
use openfader_core::{MixerInfo, ParamUpdate, ParamValue, StripId};
use openfader_transport::{
    discovery::parse_info_reply,
    read_only::{Access, Traffic},
    OscSession,
};
use rosc::OscType;
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{sync::broadcast, task::JoinHandle};
pub(crate) struct Link {
    pub(crate) session: Arc<OscSession>,
    pub(crate) info: MixerInfo,
    pub(crate) facts: &'static models::ModelFacts,
    pub(crate) updates: JoinHandle<()>,
    pub(crate) shared: Option<JoinHandle<()>>,
    pub(crate) meters: Option<openfader_transport::wing::WingMeterSession>,
    pub(crate) gate_scales: crate::gain_reduction::GateScales,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.updates.abort();
        if let Some(shared) = &self.shared {
            shared.abort();
        }
    }
}

impl WingDriver {
    pub fn meter_sample(&self) -> Option<openfader_transport::wing::WingMeterSample> {
        self.link
            .read()
            .unwrap()
            .as_ref()?
            .meters
            .as_ref()?
            .latest()
            .filter(|s| s.received.elapsed() < Duration::from_secs(1))
    }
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
    pub(crate) async fn read(&self, m: &Mapping) -> anyhow::Result<ParamValue> {
        let session = self.session()?;
        let msg = self.shared_reads.read(&session, &m.path).await?;
        self.ensure_current(&session)?;
        let value = m.decode(&msg)?;
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(value)
    }
    /// Whether the mixer still answers, whatever else is being read.
    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let session = self.session()?;
        let main = crate::mapping::mapping(openfader_core::StripId(64), "fader")?;
        let reply = session
            .query_health(&main.path, crate::QUERY_TIMEOUT, crate::shared_reads::is_value)
            .await?;
        self.ensure_current(&session)?;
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
        let (model, _) = parse_info_reply(raw.as_bytes(), "WING").context("WING: invalid identity")?;
        Ok(openfader_core::MixerIdentity {
            model,
            firmware: raw.split(',').nth(5).unwrap_or_default().into(),
        })
    }

    /// Retire the current link and its generation-scoped state.
    fn drop_link(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.link.write().unwrap().take();
        self.key_listen.reset();
        self.shared.end();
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
        let response = session
            .query_timeout("/?", Duration::from_secs(2))
            .await
            .map_err(|_| {
                anyhow::anyhow!(
                    "no reply from {peer} - check the mixer is powered, on this network, and the IP is correct"
                )
            })?;
        let [OscType::String(raw)] = response.args.as_slice() else {
            anyhow::bail!("WING: invalid identity response")
        };
        let (model, _) =
            parse_info_reply(raw.as_bytes(), "WING").context("WING: invalid identity")?;
        let facts = models::facts(&model)
            .with_context(|| openfader_core::unsupported_model("WING", &model))?;
        // A refused mixer must not end the session that is in use.
        self.stop_rta().await;
        self.stop_signals().await;
        self.drop_link();
        let fields: Vec<_> = raw.split(',').collect();
        let info = MixerInfo {
            name: fields[2].into(),
            model,
            firmware: fields[5].into(),
            addr: peer.to_string(),
        };
        let mut received = session.subscribe_received_updates();
        let tx = self.updates.clone();
        let last_control = self.last_control.clone();
        let firmware = info.firmware.clone();
        let gate_scales = crate::gain_reduction::GateScales::default();
        let reported_gates = gate_scales.clone();
        let note_shared = self.note_shared();
        let updates = tokio::spawn(async move {
            let told = told_by_address(&firmware);
            loop {
                let (at, msg) = match received.recv().await {
                    Ok(v) => v,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                reported_gates.note(&msg);
                note_shared(at, &msg);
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
        let meters = match openfader_transport::wing::WingMeterSession::connect(
            std::net::SocketAddr::new(peer.ip(), 2222),
            meter_specs(session.reads_only()),
            session.guard(),
        )
        .await
        {
            Ok(meters) => Some(meters),
            Err(error) => {
                openfader_core::diagnostic!("WING: native meters unavailable: {error}");
                None
            }
        };
        let generation = self
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        self.shared.begin(generation, &info.addr);
        // A connection that only reads offers nothing to change.
        let shared = (access == Access::Full).then(|| {
            let desk = crate::shared::SharedDesk::new(session.clone(), self.shared_defs.clone());
            tokio::spawn(self.shared.clone().follow(desk, generation))
        });
        self.start_rta(session.clone(), peer, generation);
        *self.link.write().unwrap() = Some(Link {
            session,
            info,
            facts,
            updates,
            shared,
            meters,
            gate_scales,
        });
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(traffic)
    }
    pub(crate) async fn refresh_meter_streams(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let (addr, session) = {
            let mut link = self.link.write().unwrap();
            let link = link.as_mut().context("WING: not connected")?;
            link.meters.take();
            let addr = openfader_transport::resolve_peer(&link.info.addr, 2223)?;
            (addr, link.session.clone())
        };
        let meters = openfader_transport::wing::WingMeterSession::connect(
            std::net::SocketAddr::new(addr.ip(), 2222),
            meter_specs(session.reads_only()),
            session.guard(),
        )
        .await?;
        self.link
            .write()
            .unwrap()
            .as_mut()
            .context("WING: not connected")?
            .meters = Some(meters);
        Ok(())
    }
    pub(crate) async fn disconnect_session(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        self.stop_rta().await;
        self.stop_signals().await;
        self.drop_link();
        Ok(())
    }
}

type Told = HashMap<String, Vec<(StripId, &'static str, Mapping)>>;

/// The settings that a message to each address tells. The foreground query
/// path performs model checks. Only unambiguous, model-independent events
/// enter the push plane. Built once, because every reply is looked up here.
fn told_by_address(firmware: &str) -> &'static Told {
    static TABLES: [OnceLock<Told>; 2] = [OnceLock::new(), OnceLock::new()];
    let legacy = crate::catalogue::has_legacy_dynamics_selectors(firmware);
    TABLES[usize::from(legacy)].get_or_init(|| {
        let mut told = Told::new();
        for strip in (0..STRIPS as u16).map(StripId) {
            let Ok((r, _)) = root(strip) else {
                continue;
            };
            let own = format!("{r}/");
            for &id in crate::catalogue::capabilities_for(firmware) {
                let Some(m) = mapping::shown(strip, id).or_else(|| mapping(strip, id).ok()) else {
                    continue;
                };
                if m.model.is_none() && m.path.starts_with(&own) {
                    told.entry(m.path.clone()).or_default().push((strip, id, m));
                }
            }
        }
        told
    })
}

/// The published native meter table exposes DCA 1–8 only, although all 16 DCA
/// strips remain controllable.
pub(crate) fn metered_strips(family: &openfader_core::StripFamily) -> usize {
    if family.key == "dca" {
        family.count.min(8)
    } else {
        family.count
    }
}

/// The most meters that share one connection to the mixer.
const FEW_METERS: usize = 16;

/// All meters, or only as many as show that they arrive. The mixer has places
/// for a few connections, and other devices need them.
fn meter_specs(few: bool) -> Vec<openfader_transport::wing::WingMeterSpec> {
    TOPOLOGY
        .iter()
        .enumerate()
        .flat_map(|(family, f)| {
            (0..metered_strips(f)).map(move |index| openfader_transport::wing::WingMeterSpec {
                token: 0xa0 + family as u8,
                index: index as u8,
            })
        })
        .take(if few { FEW_METERS } else { usize::MAX })
        .collect()
}
