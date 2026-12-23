//! Level and gain reduction meters, over connections of their own.
use crate::{mapping::TOPOLOGY, WingDriver};
use anyhow::Context;
use openfader_core::StripFamily;
use openfader_transport::{
    wing::{WingMeterSample, WingMeterSession, WingMeterSpec},
    OscSession,
};
use std::{net::SocketAddr, time::Duration};

/// The published native meter table exposes DCA 1–8 only, although all 16 DCA
/// strips remain controllable.
pub(crate) fn metered_strips(family: &StripFamily) -> usize {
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
fn meter_specs(few: bool) -> Vec<WingMeterSpec> {
    TOPOLOGY
        .iter()
        .enumerate()
        .flat_map(|(family, f)| {
            (0..metered_strips(f)).map(move |index| WingMeterSpec {
                token: 0xa0 + family as u8,
                index: index as u8,
            })
        })
        .take(if few { FEW_METERS } else { usize::MAX })
        .collect()
}

/// Open the meter streams on their own connections, beside the settings.
pub(crate) async fn connect(
    peer: SocketAddr,
    session: &OscSession,
) -> anyhow::Result<WingMeterSession> {
    let mixer = SocketAddr::new(peer.ip(), 2222);
    WingMeterSession::connect(mixer, meter_specs(session.reads_only()), session.guard()).await
}

impl WingDriver {
    pub fn meter_sample(&self) -> Option<WingMeterSample> {
        self.link
            .read()
            .unwrap()
            .as_ref()?
            .meters
            .as_ref()?
            .latest()
            .filter(|s| s.received.elapsed() < Duration::from_secs(1))
    }

    pub(crate) async fn refresh_meter_streams(&self) -> anyhow::Result<()> {
        let _guard = self.lifecycle.lock().await;
        let (peer, session) = {
            let mut link = self.link.write().unwrap();
            let link = link.as_mut().context("WING: not connected")?;
            link.meters.take();
            let peer = openfader_transport::resolve_peer(&link.info.addr, 2223)?;
            (peer, link.session.clone())
        };
        let meters = connect(peer, &session).await?;
        self.link
            .write()
            .unwrap()
            .as_mut()
            .context("WING: not connected")?
            .meters = Some(meters);
        Ok(())
    }
}
