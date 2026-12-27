//! Mute group masters and names. DCA strips use the normal strip rows.

use crate::link::StateKey;
use crate::models::{self, ModelFacts};
use crate::params::{self, row, Address, Codec, ParamDef, Row, YPositions};
use crate::strips::Family;
use crate::YamahaDriver;
use anyhow::{anyhow, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope};
use openfader_core::{ParamValue, StripKind};

const DCA_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::Bus,
    Family::Mtx,
    Family::Sub,
    Family::Main,
];

const DCA_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Custom("st"),
    StripKind::Bus,
    StripKind::Mtx,
    StripKind::Custom("sub"),
    StripKind::Main,
];

const DM7_DCA_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Bus,
    StripKind::Mtx,
    StripKind::Custom("sub"),
    StripKind::Main,
];

macro_rules! dca_row {
    ($id:literal, $group:literal) => {
        row(
            $id,
            Address::Tail("DCA/Assign"),
            Codec::Switch,
            DCA_FAMILIES,
        )
        .models(models::CLQL_MODELS)
        .y(YPositions::One($group))
        .later()
    };
}

macro_rules! dm7_dca_row {
    ($id:literal, $group:literal) => {
        row(
            $id,
            Address::Tail("DCA/Assign"),
            Codec::Switch,
            DCA_FAMILIES,
        )
        .models(models::DM7_MODELS)
        .y(YPositions::One($group))
        .later()
    };
}

macro_rules! dca_def {
    ($id:literal, $label:literal) => {
        ParamDef {
            id: $id,
            kind: ParamKind::Bool,
            scope: ParamScope::Channel,
            scopes: DCA_SCOPES,
            min: 0.0,
            max: 0.0,
            unit: "",
            default: ParamDefault::Bool(false),
            label: $label,
        }
    };
}

macro_rules! dm7_dca_def {
    ($id:literal, $label:literal) => {
        ParamDef {
            id: $id,
            kind: ParamKind::Bool,
            scope: ParamScope::Channel,
            scopes: DM7_DCA_SCOPES,
            min: 0.0,
            max: 0.0,
            unit: "",
            default: ParamDefault::Bool(false),
            label: $label,
        }
    };
}

static DCA_DEFS: &[ParamDef] = &[
    dca_def!("dca5_assign", "DCA 5"),
    dca_def!("dca6_assign", "DCA 6"),
    dca_def!("dca7_assign", "DCA 7"),
    dca_def!("dca8_assign", "DCA 8"),
    dca_def!("dca9_assign", "DCA 9"),
    dca_def!("dca10_assign", "DCA 10"),
    dca_def!("dca11_assign", "DCA 11"),
    dca_def!("dca12_assign", "DCA 12"),
    dca_def!("dca13_assign", "DCA 13"),
    dca_def!("dca14_assign", "DCA 14"),
    dca_def!("dca15_assign", "DCA 15"),
    dca_def!("dca16_assign", "DCA 16"),
];

static DM7_DCA_DEFS: &[ParamDef] = &[
    dm7_dca_def!("dca5_assign", "DCA 5"),
    dm7_dca_def!("dca6_assign", "DCA 6"),
    dm7_dca_def!("dca7_assign", "DCA 7"),
    dm7_dca_def!("dca8_assign", "DCA 8"),
    dm7_dca_def!("dca9_assign", "DCA 9"),
    dm7_dca_def!("dca10_assign", "DCA 10"),
    dm7_dca_def!("dca11_assign", "DCA 11"),
    dm7_dca_def!("dca12_assign", "DCA 12"),
    dm7_dca_def!("dca13_assign", "DCA 13"),
    dm7_dca_def!("dca14_assign", "DCA 14"),
    dm7_dca_def!("dca15_assign", "DCA 15"),
    dm7_dca_def!("dca16_assign", "DCA 16"),
    dm7_dca_def!("dca17_assign", "DCA 17"),
    dm7_dca_def!("dca18_assign", "DCA 18"),
    dm7_dca_def!("dca19_assign", "DCA 19"),
    dm7_dca_def!("dca20_assign", "DCA 20"),
    dm7_dca_def!("dca21_assign", "DCA 21"),
    dm7_dca_def!("dca22_assign", "DCA 22"),
    dm7_dca_def!("dca23_assign", "DCA 23"),
    dm7_dca_def!("dca24_assign", "DCA 24"),
];

pub fn defs(facts: &ModelFacts) -> &'static [ParamDef] {
    if facts.model.bit() & models::CLQL_MODELS != 0 {
        DCA_DEFS
    } else if facts.model.bit() & models::DM7_MODELS != 0 {
        DM7_DCA_DEFS
    } else {
        &[]
    }
}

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
    row(
        "_mute_group",
        Address::Fixed("MIXER:Current/MuteMaster/On"),
        Codec::Switch,
        &[],
    )
    .models(models::CLQL_MODELS)
    .internal(),
    row(
        "_mute_group_name",
        Address::Fixed("MIXER:Current/MuteMaster/Label/Name"),
        Codec::Name,
        &[],
    )
    .models(models::CLQL_MODELS)
    .internal(),
    row(
        "_mute_group",
        Address::MuteGroup("On"),
        Codec::Switch,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal(),
    row(
        "_mute_group_name",
        Address::MuteGroup("Label/Name"),
        Codec::Name,
        &[],
    )
    .models(models::DM7_MODELS)
    .internal(),
    dca_row!("dca1_assign", 0),
    dca_row!("dca2_assign", 1),
    dca_row!("dca3_assign", 2),
    dca_row!("dca4_assign", 3),
    dca_row!("dca5_assign", 4),
    dca_row!("dca6_assign", 5),
    dca_row!("dca7_assign", 6),
    dca_row!("dca8_assign", 7),
    dca_row!("dca9_assign", 8),
    dca_row!("dca10_assign", 9),
    dca_row!("dca11_assign", 10),
    dca_row!("dca12_assign", 11),
    dca_row!("dca13_assign", 12),
    dca_row!("dca14_assign", 13),
    dca_row!("dca15_assign", 14),
    dca_row!("dca16_assign", 15),
    dm7_dca_row!("dca1_assign", 0),
    dm7_dca_row!("dca2_assign", 1),
    dm7_dca_row!("dca3_assign", 2),
    dm7_dca_row!("dca4_assign", 3),
    dm7_dca_row!("dca5_assign", 4),
    dm7_dca_row!("dca6_assign", 5),
    dm7_dca_row!("dca7_assign", 6),
    dm7_dca_row!("dca8_assign", 7),
    dm7_dca_row!("dca9_assign", 8),
    dm7_dca_row!("dca10_assign", 9),
    dm7_dca_row!("dca11_assign", 10),
    dm7_dca_row!("dca12_assign", 11),
    dm7_dca_row!("dca13_assign", 12),
    dm7_dca_row!("dca14_assign", 13),
    dm7_dca_row!("dca15_assign", 14),
    dm7_dca_row!("dca16_assign", 15),
    dm7_dca_row!("dca17_assign", 16),
    dm7_dca_row!("dca18_assign", 17),
    dm7_dca_row!("dca19_assign", 18),
    dm7_dca_row!("dca20_assign", 19),
    dm7_dca_row!("dca21_assign", 20),
    dm7_dca_row!("dca22_assign", 21),
    dm7_dca_row!("dca23_assign", 22),
    dm7_dca_row!("dca24_assign", 23),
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
