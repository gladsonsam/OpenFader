//! Mute group masters and names. DCA strips use the normal strip rows.

use crate::link::StateKey;
use crate::models::{self, ModelFacts};
use crate::params::{self, row, Address, Codec, Row};
use crate::YamahaDriver;
use anyhow::{anyhow, ensure};
use openfader_core::ParamValue;

pub static ROWS: &[Row] = &[
    row(
        "_mute_group",
        Address::Fixed("MIXER:Current/MuteMaster/On"),
        Codec::Switch,
        &[],
    )
    .models(models::TF_MODELS)
    .internal(),
    row(
        "_mute_group",
        Address::Fixed("MIXER:Current/MuteGrpCtrl/On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM3)
    .internal(),
    row(
        "_mute_group_name",
        Address::Fixed("MIXER:Current/MuteMaster/Label/Name"),
        Codec::Name,
        &[],
    )
    .models(models::TF_MODELS)
    .internal(),
    row(
        "_mute_group_name",
        Address::Fixed("MIXER:Current/MuteGrpCtrl/Label/Name"),
        Codec::Name,
        &[],
    )
    .models(models::DM3)
    .internal(),
];

fn check_group(group: u8, facts: &ModelFacts) -> anyhow::Result<()> {
    ensure!(
        u16::from(group) < facts.mute_groups,
        "yamaha: mute group {group} out of range"
    );
    Ok(())
}

fn group_key(id: &str, group: u8, facts: &ModelFacts) -> anyhow::Result<(StateKey, params::ResolvedRow)> {
    let row = params::fixed_row(id, facts)
        .ok_or_else(|| anyhow!("yamaha: {id} is not available"))?;
    Ok((
        StateKey {
            address: row.address,
            x: u16::from(group),
            y: 0,
        },
        row,
    ))
}

impl YamahaDriver {
    pub(crate) fn mute_group_read(&self, group: u8) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        let facts = live.facts;
        check_group(group, &facts)?;
        let (key, row) = group_key("_mute_group", group, &facts)?;
        let state = live.state();
        match params::read_raw(&state, row.row, &facts, key)? {
            ParamValue::Bool(muted) => Ok(muted),
            _ => anyhow::bail!("yamaha: mute group {group} is not a switch"),
        }
    }

    pub(crate) fn mute_group_write(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        let facts = live.facts;
        check_group(group, &facts)?;
        let (_, row) = group_key("_mute_group", group, &facts)?;
        params::write_resolved(
            row,
            &[u16::from(group)],
            &ParamValue::Bool(muted),
            live,
        )
    }

    pub(crate) fn mute_group_name_read(&self, group: u8) -> anyhow::Result<String> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        let facts = live.facts;
        check_group(group, &facts)?;
        let (key, row) = group_key("_mute_group_name", group, &facts)?;
        let state = live.state();
        match params::read_raw(&state, row.row, &facts, key)? {
            ParamValue::Text(name) => Ok(name),
            _ => anyhow::bail!("yamaha: mute group {group} has no name"),
        }
    }
}
