//! DCA / mute-group bitmask membership and mute-group masters.
//!
//! `{root}/grp/dca` is an 8-bit bitmask (DCA 1..8), `{root}/grp/mute`
//! a 6-bit bitmask (mute groups 1..6). Both are read-modify-write:
//! the desk has no per-group leaf. Masters live at
//! `/config/mute/1..6` (`1` = group muted).
use crate::{mapping::fam_of, X32Driver};
use anyhow::ensure;
use openfader_core::{ParamValue, StripId};

fn dca_group(param: &str) -> anyhow::Result<u8> {
    param
        .strip_prefix("dca")
        .and_then(|s| s.strip_suffix("_assign"))
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| (1..=crate::addrs::DCA_GROUPS).contains(n))
        .ok_or_else(|| anyhow::anyhow!("x32: invalid DCA assignment"))
}

fn mg_group(param: &str) -> anyhow::Result<u8> {
    param
        .strip_prefix("_mg")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| (1..=crate::addrs::MUTE_GROUPS).contains(n))
        .ok_or_else(|| anyhow::anyhow!("x32: invalid mute-group assignment"))
}

fn mask_bit(mask: i32, group: u8) -> bool {
    mask & (1 << (group - 1)) != 0
}

fn mask_edit(mask: i32, group: u8, member: bool, bits: u32) -> i32 {
    let bit = 1 << (group - 1);
    let next = if member { mask | bit } else { mask & !bit };
    next & ((1 << bits) - 1)
}

/// A DCA or mute group membership of a strip.
pub fn is_group_param(param: &str) -> bool {
    param.starts_with("_mg") || param.starts_with("dca") && param.ends_with("_assign")
}

/// Names the section of an input's preamp. No mixer address starts like this.
const PREAMP: &str = "preamp ";

impl X32Driver {
    /// All groups of a strip sit in one mask leaf, so one read answers them.
    /// An input and its preamp share the reads that tell its route.
    pub fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        if matches!(param, "source" | "x32:preamp_state" | "gain" | "phantom") {
            let (_, fam) = fam_of(strip).ok()?;
            return (fam.is_ch || fam.is_aux).then(|| format!("{PREAMP}{}", strip.0));
        }
        (is_group_param(param) && self.check_groups(strip).is_ok())
            .then(|| crate::mapping::mapping(strip, param).ok())
            .flatten()
            .map(|m| m.path)
    }

    pub async fn read_section(
        &self,
        section: &str,
    ) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        if let Some(strip) = section.strip_prefix(PREAMP) {
            return self.read_preamp(StripId(strip.parse()?)).await;
        }
        let session = self.session()?;
        let reply = session.query_timeout(section, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        Ok(crate::inbound::parse_inbound(&reply)
            .into_iter()
            .filter_map(|(strip, param, value)| {
                let id = crate::presentation::capabilities().iter().find(|id| **id == param)?;
                Some((strip.0, *id, value))
            })
            .collect())
    }

    /// Refuse at once what this firmware would never answer.
    fn check_groups(&self, strip: StripId) -> anyhow::Result<()> {
        let (_, fam) = fam_of(strip)?;
        ensure!(!fam.is_dca, "x32: group assignment unavailable on DCA");
        ensure!(
            !(fam.is_mtx || fam.is_main) || self.has_output_groups(),
            "Groups here need mixer firmware 4.06 or later."
        );
        Ok(())
    }

    /// Whether this strip has DCA and mute group assignments.
    pub fn has_groups(&self, strip: StripId) -> bool {
        self.check_groups(strip).is_ok()
    }

    async fn group_mask(&self, strip: StripId, leaf: &str) -> anyhow::Result<(String, i32)> {
        self.check_groups(strip)?;
        let (root, _) = fam_of(strip)?;
        let path = format!("{root}/{leaf}");
        let value = self.read_int(&path).await?;
        Ok((path, value))
    }

    /// Whether a DCA or mute group also acts on this strip.
    pub async fn in_any_group(&self, strip: StripId) -> anyhow::Result<bool> {
        let (_, dca) = self.group_mask(strip, "grp/dca").await?;
        let (_, mute) = self.group_mask(strip, "grp/mute").await?;
        Ok(dca != 0 || mute != 0)
    }

    pub async fn group_member(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if param.starts_with("dca") {
            let group = dca_group(param)?;
            let (_, mask) = self.group_mask(strip, "grp/dca").await?;
            anyhow::ensure!(
                (0..=255).contains(&mask),
                "x32: DCA mask {mask} outside legal 0..255 width"
            );
            Ok(mask_bit(mask, group))
        } else {
            let group = mg_group(param)?;
            let (_, mask) = self.group_mask(strip, "grp/mute").await?;
            anyhow::ensure!(
                (0..=63).contains(&mask),
                "x32: mute mask {mask} outside legal 0..63 width"
            );
            Ok(mask_bit(mask, group))
        }
    }

    pub async fn set_group_member(
        &self,
        strip: StripId,
        param: &str,
        member: bool,
    ) -> anyhow::Result<()> {
        let session = self.session()?;
        let (leaf, group, bits) = if param.starts_with("dca") {
            ("grp/dca", dca_group(param)?, 8)
        } else {
            ("grp/mute", mg_group(param)?, 6)
        };
        self.check_groups(strip)?;
        let (root, _) = fam_of(strip)?;
        let path = format!("{root}/{leaf}");
        let _guard = self.setting_guard(&session, &path).await;
        self.ensure_current(&session)?;
        let max: i32 = (1 << bits) - 1;
        let current = {
            let msg = session.query_timeout(&path, crate::QUERY_TIMEOUT).await?;
            self.ensure_current(&session)?;
            crate::mapping::strict_int(&msg).map_err(|e| anyhow::anyhow!("x32: {e}"))?
        };
        anyhow::ensure!(
            (0..=max).contains(&current),
            "x32: group mask {current} outside legal 0..{max} width"
        );
        let desired = mask_edit(current, group, member, bits as u32);
        let agrees = |reply: &rosc::OscMessage| {
            crate::mapping::strict_int(reply).is_ok_and(|mask| mask == desired)
        };
        let Some(reply) = self
            .send_and_read(&session, &path, rosc::OscType::Int(desired), &agrees)
            .await?
        else {
            return Ok(());
        };
        let actual = crate::mapping::strict_int(&reply).map_err(|e| anyhow::anyhow!("x32: {e}"))?;
        ensure!(
            actual == desired,
            "x32: group readback did not match the requested edit"
        );
        Ok(())
    }

    async fn mute_master(&self, group: u8) -> anyhow::Result<String> {
        ensure!(
            (1..=crate::addrs::MUTE_GROUPS).contains(&group),
            "x32: mute group out of range"
        );
        Ok(format!("/config/mute/{group}"))
    }

    pub async fn get_mute_master(&self, group: u8) -> anyhow::Result<bool> {
        let path = self.mute_master(group).await?;
        let session = self.session()?;
        let msg = session.query_timeout(&path, crate::QUERY_TIMEOUT).await?;
        self.ensure_current(&session)?;
        crate::mapping::strict_bool(&msg).map_err(|e| anyhow::anyhow!("x32: {e}"))
    }

    pub async fn set_mute_master(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let path = self.mute_master(group).await?;
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        session
            .send(&path, vec![rosc::OscType::Int(i32::from(muted))])
            .await?;
        let reply = session
            .query_written(&path, crate::QUERY_TIMEOUT, &|reply: &rosc::OscMessage| {
                crate::mapping::strict_bool(reply).is_ok_and(|read| read == muted)
            })
            .await?;
        self.ensure_current(&session)?;
        let actual =
            crate::mapping::strict_bool(&reply).map_err(|e| anyhow::anyhow!("x32: {e}"))?;
        anyhow::ensure!(
            actual == muted,
            "x32: mute-group readback did not match the requested write"
        );
        Ok(())
    }
}
