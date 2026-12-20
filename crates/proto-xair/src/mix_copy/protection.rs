//! Destination master protection for contribution copies only. A temporary
//! mute from a soft group can disappear on release and is not a local mute.
use super::*;
use std::sync::Mutex;
use std::time::Instant;

pub(super) async fn group_guard(
    session: &OscSession,
    root: &str,
) -> anyhow::Result<(i32, Option<bool>)> {
    let OscType::Int(mask @ 0..=groups::GROUP_MASK) = read(session, groups::grp_mute(root)).await?
    else {
        anyhow::bail!("Destination group membership unavailable");
    };
    if mask == 0 {
        return Ok((mask, None));
    }
    let hard = switch(session, "/-prefs/hardmute".into()).await?;
    if !hard {
        for index in 0..addrs::MUTE_GROUPS {
            if mask & (1 << index) != 0 {
                anyhow::ensure!(
                    !switch(session, addrs::mute_group(index)?).await?,
                    "An active mute group can reopen this destination"
                );
            }
        }
    }
    Ok((mask, Some(hard)))
}

/// Includes replies, so another query cannot consume a transient unmute
/// and hide it from the normal unsolicited-event watch.
pub(super) struct MuteWatch {
    updates: Mutex<broadcast::Receiver<(Instant, OscMessage)>>,
    paths: Vec<String>,
}

impl MuteWatch {
    pub(super) fn new(session: &OscSession, paths: Vec<String>) -> Self {
        Self {
            updates: Mutex::new(session.subscribe_received_updates()),
            paths,
        }
    }

    pub(super) fn is_mute_echo(&self, msg: &OscMessage) -> bool {
        self.paths.contains(&msg.addr) && matches!(msg.args.as_slice(), [OscType::Int(0)])
    }

    pub(super) fn check(&self) -> anyhow::Result<()> {
        let mut updates = self.updates.lock().unwrap();
        loop {
            let (_, msg) = match updates.try_recv() {
                Ok(update) => update,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Destination mute observation interrupted"),
            };
            if self.paths.contains(&msg.addr) {
                anyhow::ensure!(self.is_mute_echo(&msg), "Destination mute changed");
            } else if self
                .paths
                .iter()
                .any(|path| path.strip_suffix("/on") == Some(&msg.addr))
            {
                anyhow::ensure!(
                    matches!(msg.args.first(), Some(OscType::Int(0))),
                    "Destination mute changed"
                );
            }
        }
    }
}

impl MixWatch {
    pub(super) async fn confirm_muted(&self, session: &OscSession) -> anyhow::Result<()> {
        let guard = self
            .protection
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Missing destination mute guard"))?;
        for path in &guard.paths {
            anyhow::ensure!(
                !switch(session, path.clone()).await?,
                "Destination mute unconfirmed"
            );
        }
        self.check()
    }
}
