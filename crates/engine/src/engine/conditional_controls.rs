//! Conditional toggles check the state that their key showed, on a pinned
//! provider. Like any mute they do not wait for a recall or another command.
//! Other clients still follow the desk's last-writer rules; no host can promise
//! a native atomic operation the provider does not expose.
use super::*;

/// A toggle that had to wait longer than this is not wanted any more.
const LATEST: Duration = Duration::from_secs(3);

impl Engine {
    pub async fn conditional_mute_toggle(
        &self,
        writer: &str,
        epoch: u64,
        target: &str,
        expected_muted: bool,
        made: Instant,
    ) -> anyhow::Result<Value> {
        let _session = self.command_session.read().await;
        anyhow::ensure!(self.has_client(writer), "Automation client detached");
        anyhow::ensure!(
            self.connection_gen.load(Ordering::Acquire) == epoch
                && !self.reads_suspended.load(Ordering::Acquire),
            "Mixer session changed or unavailable"
        );
        let driver = self.active_drv();
        let policy = self.policy_of(writer);
        let desired = !expected_muted;
        let (command, before) = if let Some(group) = target.strip_prefix("mgroup/") {
            let group: u8 = group
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid mute-group key"))?;
            anyhow::ensure!(
                group > 0 && group <= driver.mute_group_count(),
                "Mute group unavailable"
            );
            policy.allow_master_mute()?;
            let group = group - 1;
            (
                Cmd::MuteGroup {
                    group,
                    muted: desired,
                },
                driver.get_mute_group(group).await?,
            )
        } else if target == "main" {
            policy.allow_master_mute()?;
            (
                Cmd::MainMute { muted: desired },
                driver.get_main_mute().await?,
            )
        } else {
            let ch = self.resolve_strip(0, Some(target))?;
            policy.allow_mute(StripId(ch))?;
            anyhow::ensure!(
                self.lock_holder(ch).is_none_or(|holder| holder == writer),
                "Strip locked by another client"
            );
            let relationship =
                self.output_relationship_witness(&self.active_driver(), target, "master")?;
            (
                Cmd::Mute {
                    ch,
                    key: Some(target.into()),
                    muted: desired,
                    output_relationship: relationship,
                },
                driver.get_mute(StripId(ch)).await?,
            )
        };
        anyhow::ensure!(
            before == expected_muted,
            "Mute state changed before toggle; refresh feedback and do not replay the old action"
        );
        anyhow::ensure!(
            made.elapsed() < LATEST,
            "The mixer was busy for too long; nothing was changed"
        );
        self.dispatch_expiring(writer, command, made).await;
        let after = if let Some(group) = target.strip_prefix("mgroup/") {
            match group.parse::<u8>() {
                Ok(group) => driver.get_mute_group(group - 1).await.ok(),
                Err(_) => None,
            }
        } else if target == "main" {
            driver.get_main_mute().await.ok()
        } else {
            match self.resolve_strip(0, Some(target)) {
                Ok(ch) => driver.get_mute(StripId(ch)).await.ok(),
                Err(_) => None,
            }
        };
        let verified = driver.readback_confirms_writes() && after == Some(desired);
        Ok(
            json!({"before":before,"desired_muted":desired,"host_serialized":false,
            "observed_after":after,"mixer_atomic":false,"hardware_verified":verified,
            "note":"Expected state checked just before the write, in one mixer session. Other clients retain last-writer behavior; inspect observed feedback after the write."}),
        )
    }
}
