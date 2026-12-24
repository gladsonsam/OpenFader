//! What a scene recall needs from a network that loses packets.
use crate::X32Driver;
use openfader_core::link_settings::{SceneLinkState, StereoLinkSettings};
use openfader_transport::OscSession;
use rosc::{OscMessage, OscType};
use std::sync::Arc;

/// At 15% loss a write is still missing after all of them about once in
/// 90 000.
const RECALL_SENDS: usize = 6;

/// Held while one setting is written and read back.
pub(crate) enum SettingGuard<'a> {
    Alone { _all: tokio::sync::RwLockWriteGuard<'a, ()> },
    Shared {
        _all: tokio::sync::RwLockReadGuard<'a, ()>,
        one: Option<tokio::sync::MutexGuard<'a, ()>>,
    },
}

impl SettingGuard<'_> {
    /// Let the next write of the same setting go. Writes that come one by
    /// one still wait for this one.
    pub(crate) fn free_setting(&mut self) {
        if let Self::Shared { one, .. } = self {
            *one = None;
        }
    }
}

impl X32Driver {
    /// A recall writes many settings that do not depend on each other. They
    /// need not wait for each other's replies. Other writes come one by one.
    pub(crate) async fn setting_guard(
        &self,
        session: &Arc<OscSession>,
        path: &str,
    ) -> SettingGuard<'_> {
        if !session.logging_writes() {
            return SettingGuard::Alone { _all: self.writes.write().await };
        }
        self.shared_guard(path).await
    }

    /// For a setting that no other one depends on, such as a level. It waits
    /// for writes of the same setting and for writes that come one by one.
    pub(crate) async fn shared_guard(&self, path: &str) -> SettingGuard<'_> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hash);
        let lane = hash.finish() as usize % self.setting_writes.len();
        let one = self.setting_writes[lane].lock().await;
        SettingGuard::Shared { _all: self.writes.read().await, one: Some(one) }
    }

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
            left -= 1;
            let reply = if left == 0 {
                session.query_written(path, crate::QUERY_TIMEOUT, agrees).await?
            } else {
                session.query_timeout(path, crate::QUERY_TIMEOUT).await?
            };
            self.ensure_current(session)?;
            if agrees(&reply) || (left == 0 && !theirs()) {
                return Ok(Some(reply));
            }
        }
    }

    /// `send_and_read` for an int leaf that has to end up at `value`.
    pub(crate) async fn recall_int(
        &self,
        session: &Arc<OscSession>,
        path: &str,
        value: i32,
    ) -> anyhow::Result<OscMessage> {
        let agrees =
            |reply: &OscMessage| crate::mapping::strict_int(reply).is_ok_and(|read| read == value);
        self.send_and_read(session, path, OscType::Int(value), &agrees)
            .await?
            .ok_or_else(|| anyhow::anyhow!("x32: {path} changed during write"))
    }

    /// The stereo links right now, for a recall that has to start again. The
    /// desk's link preferences are not part of a scene.
    pub async fn read_scene_link_state(&self) -> anyhow::Result<SceneLinkState> {
        let inputs = self
            .read_links(&self.session()?)
            .await?
            .iter()
            .map(crate::mapping::strict_bool)
            .collect::<anyhow::Result<_>>()?;
        Ok(SceneLinkState {
            settings: StereoLinkSettings {
                bus_links: [false; 3],
                policies: [false; 4],
            },
            inputs,
        })
    }

    async fn read_links(&self, session: &Arc<OscSession>) -> anyhow::Result<Vec<OscMessage>> {
        let mut paths = Vec::new();
        for [left, _] in crate::STEREO_PAIRS {
            paths.push(crate::stereo_link::link_mapping(openfader_core::StripId(*left))?.path);
        }
        let replies = session.query_all(&paths, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(session)?;
        Ok(replies.into_iter().map(|(_, reply)| reply).collect())
    }

    /// Linking a pair copies one side to the other, so the recall has to
    /// know when that happened.
    pub async fn log_scene_writes(&self, on: bool) -> anyhow::Result<()> {
        let session = self.session()?;
        session.log_writes(on);
        if let Some(link) = self.link.read().unwrap().as_ref() {
            link.pair_links.unsettle();
            link.headamps.recall(on);
        }
        if on {
            let links = self.read_links(&session).await?;
            session.watch_settings(links.into_iter().map(|m| (m.addr, m.args)).collect());
        }
        Ok(())
    }

    pub fn scene_links_moved(&self) -> bool {
        self.session().is_ok_and(|session| session.watched_setting_moved())
    }

    /// The preamp a strip plays now, or `None` when it has none.
    pub async fn live_headamp(&self, strip: openfader_core::StripId) -> anyhow::Result<Option<i64>> {
        let state: serde_json::Value = serde_json::from_str(&self.preamp_state_text(strip).await?)?;
        Ok(state["headamp"].as_i64())
    }
}
