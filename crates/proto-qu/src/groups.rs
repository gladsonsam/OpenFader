//! DCA, mute group and subgroup assignments and mute group masters.

use crate::models::{ModelFacts, QU24, QU32, QUPAC, QUSB};
use crate::params::{self, row, Codec, Row, Vx, Wire};
use crate::strips::{self, Family};
use crate::QuDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::{ParamValue, StripId, StripKind};

const ASSIGN_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxSnd,
    Family::FxRet,
    Family::Bus,
    Family::Grp,
    Family::Main,
];
const TO_GROUP: &[Family] = &[Family::Ch, Family::St, Family::FxRet];
const GROUP_MODELS: u8 = QU24 | QU32 | QUPAC | QUSB;

const fn dca(id: &'static str, group: u8) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: 0x40,
            vx: Vx::Group(group),
        },
        Codec::Switch,
        ASSIGN_FAMILIES,
    )
}

const fn mute_group(id: &'static str, group: u8) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: 0x5C,
            vx: Vx::Group(group),
        },
        Codec::Switch,
        ASSIGN_FAMILIES,
    )
    .internal()
}

const fn subgroup(id: &'static str, group: u8) -> Row {
    row(
        id,
        Wire::Nrpn {
            id: 0x55,
            vx: Vx::Keyed(0x08 + group),
        },
        Codec::Switch,
        TO_GROUP,
    )
    .models(GROUP_MODELS)
    .internal()
}

pub static ROWS: &[Row] = &[
    dca("dca1_assign", 0),
    dca("dca2_assign", 1),
    dca("dca3_assign", 2),
    dca("dca4_assign", 3),
    mute_group("_mg1", 0),
    mute_group("_mg2", 1),
    mute_group("_mg3", 2),
    mute_group("_mg4", 3),
    subgroup("_sg1", 0),
    subgroup("_sg2", 1),
    subgroup("_sg3", 2),
    subgroup("_sg4", 3),
];

pub fn snapshot_applies(kind: StripKind) -> bool {
    ASSIGN_FAMILIES.iter().any(|family| family.kind() == kind)
}

fn membership_bits(facts: &ModelFacts) -> u32 {
    let groups = u32::from(facts.mute_groups);
    if groups >= 32 {
        u32::MAX
    } else {
        (1u32 << groups) - 1
    }
}

fn check_group(group: u8, facts: &ModelFacts) -> anyhow::Result<()> {
    ensure!(
        u16::from(group) < facts.mute_groups,
        "qu: mute group {group} out of range"
    );
    Ok(())
}

fn check_subgroup(group: u8, facts: &ModelFacts) -> anyhow::Result<()> {
    ensure!(
        u16::from(group) < facts.groups,
        "qu: subgroup {group} out of range"
    );
    Ok(())
}

fn boolean(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(on) => Ok(on),
        _ => bail!("qu: expected a switch"),
    }
}

impl QuDriver {
    pub(crate) fn mute_group_read(&self, group: u8) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        check_group(group, live.facts)?;
        let state = live.state();
        state
            .mutes
            .get(&(strips::MUTE_GROUP_CH + group))
            .copied()
            .ok_or_else(|| anyhow!("qu: mute group {} not reported", group + 1))
    }

    pub(crate) fn mute_group_write(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        check_group(group, live.facts)?;
        params::write_mute(
            live,
            &self.updates,
            strips::MUTE_GROUP_CH + group,
            muted,
            Some((StripId(u16::from(group)), "_mute_group")),
        )
    }

    pub(crate) fn mute_group_name_read(&self, group: u8) -> anyhow::Result<String> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        check_group(group, live.facts)?;
        let state = live.state();
        state
            .names
            .get(&(strips::MUTE_GROUP_CH + group))
            .cloned()
            .ok_or_else(|| anyhow!("qu: name of mute group {} not reported", group + 1))
    }

    pub fn snapshot_mute_group_mask(&self, ch: StripId) -> anyhow::Result<u32> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        let state = live.state();
        let mut mask = 0u32;
        for group in 0..facts.mute_groups {
            let id = format!("_mg{}", group + 1);
            let (row, wire_ch) = params::lookup(&id, ch, facts)?;
            if boolean(params::read_row(row, wire_ch, &state)?)? {
                mask |= 1u32 << u32::from(group);
            }
        }
        Ok(mask)
    }

    pub fn restore_mute_group_mask(
        &self,
        ch: StripId,
        mask: u32,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        ensure!(
            mask <= membership_bits(facts),
            "qu: mute group mask {mask} out of range"
        );
        let mut writes = Vec::new();
        {
            let state = live.state();
            for group in 0..facts.mute_groups {
                let id = format!("_mg{}", group + 1);
                let (row, wire_ch) = params::lookup(&id, ch, facts)?;
                let member = mask & (1u32 << u32::from(group)) != 0;
                if boolean(params::read_row(row, wire_ch, &state)?)? != member {
                    writes.push((row, wire_ch, member));
                }
            }
        }
        for (row, wire_ch, member) in writes {
            check(&[ch])?;
            params::write_row(
                row,
                wire_ch,
                &ParamValue::Bool(member),
                live,
                &self.updates,
                Some((ch, row.id)),
            )?;
        }
        Ok(())
    }

    pub fn restore_mute_group_master(
        &self,
        group: u8,
        muted: bool,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        check_group(group, live.facts)?;
        check()?;
        params::write_mute(
            live,
            &self.updates,
            strips::MUTE_GROUP_CH + group,
            muted,
            Some((StripId(u16::from(group)), "_mute_group")),
        )
    }

    pub(crate) fn mute_group_assign_read(
        &self,
        ch: StripId,
        group: u8,
    ) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        check_group(group, facts)?;
        let id = format!("_mg{}", group + 1);
        let (row, wire_ch) = params::lookup(&id, ch, facts)?;
        let state = live.state();
        boolean(params::read_row(row, wire_ch, &state)?)
    }

    pub(crate) fn mute_group_assign_write(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        check_group(group, facts)?;
        let id = format!("_mg{}", group + 1);
        let (row, wire_ch) = params::lookup(&id, ch, facts)?;
        params::write_row(
            row,
            wire_ch,
            &ParamValue::Bool(member),
            live,
            &self.updates,
            Some((ch, row.id)),
        )
    }

    pub(crate) fn subgroup_assign_read(
        &self,
        ch: StripId,
        group: u8,
    ) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        check_subgroup(group, facts)?;
        let id = format!("_sg{}", group + 1);
        let (row, wire_ch) = params::lookup(&id, ch, facts)?;
        let state = live.state();
        boolean(params::read_row(row, wire_ch, &state)?)
    }

    pub(crate) fn subgroup_assign_write(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let facts = live.facts;
        check_subgroup(group, facts)?;
        let id = format!("_sg{}", group + 1);
        let (row, wire_ch) = params::lookup(&id, ch, facts)?;
        params::write_row(
            row,
            wire_ch,
            &ParamValue::Bool(member),
            live,
            &self.updates,
            Some((ch, row.id)),
        )
    }
}
