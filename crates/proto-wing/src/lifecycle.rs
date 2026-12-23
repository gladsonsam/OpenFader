//! Session lifecycle, correlated reads, discovery identity validation and meters.
use crate::{
    mapping::{mapping, root, Mapping, STRIPS, TOPOLOGY},
    models,
    WingDriver,
};
use anyhow::{ensure, Context};
use openfader_core::{MixerInfo, ParamUpdate, ParamValue, StripId};
use openfader_transport::{discovery::parse_info_reply, OscSession};
use rosc::OscType;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::broadcast, task::JoinHandle};
pub(crate) struct Link {
    pub(crate) session: Arc<OscSession>,
    pub(crate) info: MixerInfo,
    pub(crate) facts: &'static models::ModelFacts,
    pub(crate) updates: JoinHandle<()>,
    pub(crate) meters: Option<openfader_transport::wing::WingMeterSession>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.updates.abort();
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
        let generation = self.generation.load(std::sync::atomic::Ordering::Acquire);
        let native_revision = self
            .native_revision
            .load(std::sync::atomic::Ordering::Acquire);
        let msg = self.shared_reads.read(&session, &m.path).await?;
        self.ensure_current(&session)?;
        let value = if m.path.ends_with("/col")
            && matches!(m.kind, crate::mapping::WireKind::Int(..))
        {
            let cached = self.color_domains.lock().unwrap().get(&m.path).copied();
            let (min, max) = match cached {
                Some(domain) => domain,
                None => {
                    let def = self.parameter_definition(&m.path).await?;
                    let crate::native::Kind::Integer { min, max } = def.kind else {
                        anyhow::bail!("WING: color definition is not integer");
                    };
                    self.ensure_current(&session)?;
                    let mut domains = self.color_domains.lock().unwrap();
                    ensure!(
                        self.generation.load(std::sync::atomic::Ordering::Acquire) == generation
                            && self
                                .native_revision
                                .load(std::sync::atomic::Ordering::Acquire)
                                == native_revision,
                        "WING: session or native state changed during color definition read"
                    );
                    domains.insert(m.path.clone(), (min, max));
                    (min, max)
                }
            };
            let value = Mapping {
                path: m.path.clone(),
                kind: crate::mapping::WireKind::Int(min, max),
                model: None,
            }
            .decode(&msg)?;
            if let ParamValue::Float(v) = value {
                ensure!(
                    (1.0..=12.0).contains(&v),
                    "WING: color {v} is outside the curated palette; use native console controls"
                );
            }
            value
        } else {
            m.decode(&msg)?
        };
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
        self.color_domains.lock().unwrap().clear();
        self.link.write().unwrap().take();
        *self.last_control.lock().unwrap() = None;
    }
    pub(crate) async fn connect_session(&self, addr: &str) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let peer = openfader_transport::resolve_peer(addr, 2223)?;
        // WING allows ONE global OSC event subscriber, so use query polling
        // by default: connecting must not steal another client's subscription.
        let session = Arc::new(OscSession::connect(peer, None).await?);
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
        let offered = crate::catalogue::capabilities_for(&info.firmware);
        let updates = tokio::spawn(async move {
            loop {
                let (at, msg) = match received.recv().await {
                    Ok(v) => v,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                // The foreground query path performs model checks. Only
                // unambiguous, model-independent events enter the push plane.
                for strip in 0..STRIPS as u16 {
                    let Ok((r, _)) = root(StripId(strip)) else {
                        continue;
                    };
                    if !msg.addr.starts_with(&format!("{r}/")) {
                        continue;
                    }
                    for &id in offered {
                        if let Ok(m) = mapping(StripId(strip), id) {
                            if m.model.is_none() && m.path == msg.addr {
                                if let Ok(value) = m.decode(&msg) {
                                    *last_control.lock().unwrap() = Some(at);
                                    let _ = tx.send(ParamUpdate {
                                        received_at: at,
                                        strip: StripId(strip),
                                        param: id.into(),
                                        value,
                                    });
                                }
                            }
                        }
                    }
                    break;
                }
            }
        });
        let meters = match openfader_transport::wing::WingMeterSession::connect(
            std::net::SocketAddr::new(peer.ip(), 2222),
            meter_specs(),
        )
        .await
        {
            Ok(meters) => Some(meters),
            Err(error) => {
                openfader_core::diagnostic!("WING: native meters unavailable: {error}");
                None
            }
        };
        *self.link.write().unwrap() = Some(Link {
            session,
            info,
            facts,
            updates,
            meters,
        });
        *self.last_control.lock().unwrap() = Some(Instant::now());
        Ok(())
    }
    pub(crate) async fn refresh_meter_streams(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let addr = {
            let mut link = self.link.write().unwrap();
            let link = link.as_mut().context("WING: not connected")?;
            link.meters.take();
            openfader_transport::resolve_peer(&link.info.addr, 2223)?
        };
        let meters = openfader_transport::wing::WingMeterSession::connect(
            std::net::SocketAddr::new(addr.ip(), 2222),
            meter_specs(),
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
        self.drop_link();
        Ok(())
    }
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

fn meter_specs() -> Vec<openfader_transport::wing::WingMeterSpec> {
    TOPOLOGY
        .iter()
        .enumerate()
        .flat_map(|(family, f)| {
            (0..metered_strips(f)).map(move |index| openfader_transport::wing::WingMeterSpec {
                token: 0xa0 + family as u8,
                index: index as u8,
            })
        })
        .collect()
}
