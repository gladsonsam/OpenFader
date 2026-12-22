//! Checks for stored mute-group masters and memberships.
use super::*;

// The snapshot validator already enforces supported strip families, mask
// widths and unique targets. Scope the same rows for review and restore.
pub(super) fn selected_mute_members<'a>(
    groups: &'a StoredMuteGroups,
    scope: Option<&RecallScope>,
    topo: &[openfader_core::StripFamily],
) -> anyhow::Result<Vec<(u16, &'a StoredMuteGroupMembership)>> {
    let mut members = Vec::new();
    if scope.is_some_and(|sc| !sc.allows_group("config")) {
        return Ok(members);
    }
    for member in &groups.memberships {
        let index = resolve_mute_group_strip(topo, &member.key).ok_or_else(|| {
            anyhow::anyhow!("mute-group snapshot strip {} unavailable", member.key)
        })?;
        if scope.is_none_or(|sc| {
            sc.strip_keys.as_ref().is_some_and(|keys| keys.contains(&member.key))
                || sc.matches_strip(index as u16, topo)
        }) {
            members.push((index as u16, member));
        }
    }
    Ok(members)
}

pub(super) fn validate_mute_group_snapshot(
    groups: &StoredMuteGroups,
    topo: &[openfader_core::StripFamily],
    drv: &dyn DynDriver,
) -> anyhow::Result<()> {
    let count = usize::from(drv.mute_group_count());
    anyhow::ensure!(
        drv.mute_group_snapshot_supported()
            && count > 0
            && count <= 32
            && groups.masters.len() == count,
        "mute-group snapshot is incompatible with this mixer"
    );
    let max_mask = if count == 32 {
        u32::MAX
    } else {
        (1u32 << count) - 1
    };
    let expected_count: usize = topo
        .iter()
        .filter(|f| drv.mute_group_snapshot_applies(f.kind))
        .map(|f| f.count)
        .sum();
    anyhow::ensure!(
        groups.memberships.len() == expected_count,
        "mute-group snapshot has incomplete memberships"
    );
    let mut seen = std::collections::HashSet::new();
    for member in &groups.memberships {
        anyhow::ensure!(member.mask <= max_mask, "invalid mute-group snapshot mask");
        let index = resolve_mute_group_strip(topo, &member.key).ok_or_else(|| {
            anyhow::anyhow!("mute-group snapshot strip {} unavailable", member.key)
        })?;
        let family = topo
            .iter()
            .find(|f| index >= f.first && index < f.first + f.count)
            .ok_or_else(|| {
                anyhow::anyhow!("mute-group snapshot strip {} unavailable", member.key)
            })?;
        anyhow::ensure!(
            drv.mute_group_snapshot_applies(family.kind) && seen.insert(index),
            "mute-group snapshot strip {} is invalid or duplicated",
            member.key
        );
    }
    Ok(())
}

fn resolve_mute_group_strip(topo: &[openfader_core::StripFamily], key: &str) -> Option<usize> {
    topo.iter()
        .flat_map(|family| family.first..family.first + family.count)
        .find(|&index| openfader_core::strip_key_for_index(topo, index).as_deref() == Some(key))
        .or_else(|| openfader_core::strip_index_for_key(topo, key))
}
