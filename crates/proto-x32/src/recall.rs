//! What a scene recall needs from a network that loses packets.
use crate::X32Driver;
use openfader_core::link_settings::{SceneLinkState, StereoLinkSettings};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::sync::Arc;

/// At 15% loss a write is still missing after all of them about once in
/// 90 000.
const RECALL_SENDS: usize = 6;

impl X32Driver {
    /// Write one leaf and return a fresh read of it. A recall writes absolute
    /// values, so it sends a lost one again. `None` means that another client
    /// set the leaf meanwhile. The recall then leaves it as it is.
    pub(crate) async fn send_and_read(
        &self,
        session: &Arc<OscSession>,
        path: &str,
        arg: OscType,
        agrees: &(dyn Fn(&OscMessage) -> bool + Send + Sync),
    ) -> anyhow::Result<Option<OscMessage>> {
        let recall = session.logging_writes();
        let theirs = || {
            recall
                && session
                    .reported_since_write(path)
                    .is_some_and(|value| value != [arg.clone()])
        };
        let mut left = if recall { RECALL_SENDS } else { 1 };
        loop {
            if theirs() {
                return Ok(None);
            }
            session.send(path, vec![arg.clone()]).await?;
            let reply = session.query_timeout(path, crate::QUERY_TIMEOUT).await?;
            self.ensure_current(session)?;
            left -= 1;
            if agrees(&reply) || (left == 0 && !theirs()) {
                return Ok(Some(reply));
            }
        }
    }

    /// The stereo links right now, for a recall that has to start again. The
    /// desk's link preferences are not part of a scene.
    pub async fn read_scene_link_state(&self) -> anyhow::Result<SceneLinkState> {
        let session = self.session()?;
        let mut paths = Vec::new();
        for [left, _] in crate::STEREO_PAIRS {
            paths.push(crate::link::link_mapping(openfader_core::StripId(*left))?.path);
        }
        let replies = session.query_all(&paths, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        let inputs = replies
            .iter()
            .map(|(_, reply)| crate::mapping::strict_bool(reply))
            .collect::<anyhow::Result<_>>()?;
        Ok(SceneLinkState {
            settings: StereoLinkSettings {
                bus_links: [false; 3],
                policies: [false; 4],
            },
            inputs,
        })
    }

    pub fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        self.session()?.log_writes(on);
        Ok(())
    }

    /// The preamp a strip plays now, or `None` when it has none.
    pub async fn live_headamp(&self, strip: openfader_core::StripId) -> anyhow::Result<Option<i64>> {
        let state: serde_json::Value = serde_json::from_str(&self.preamp_state_text(strip).await?)?;
        Ok(state["headamp"].as_i64())
    }
}
