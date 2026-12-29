//! Mute groups and DCA membership.

use crate::models::Facts;
use crate::params::{self, row, Codec, ParamDef, Row, Tail};
use crate::strips::{self, Family};
use crate::StudioLiveDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope};
use openfader_core::{ParamValue, StripId, StripKind};

pub const MUTE_GROUPS: u8 = 8;
pub const DCA_GROUPS: u8 = 24;

const DCA_MEMBER_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Bus,
    Family::FxSnd,
];

const DCA_SCOPES: &[StripKind] = &[
    StripKind::In,
    StripKind::Bus,
    StripKind::FxSnd,
    StripKind::Custom("ret"),
    StripKind::Custom("fxret"),
];

const fn dca_def(id: &'static str, label: &'static str) -> ParamDef {
    ParamDef {
        id,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: DCA_SCOPES,
        min: 0.0,
        max: 0.0,
        unit: "",
        default: ParamDefault::Bool(false),
        label,
    }
}

macro_rules! dca_row {
    ($id:literal, $group:literal) => {
        row(
            $id,
            Tail::DcaMember { group: $group },
            Codec::Switch,
            DCA_MEMBER_FAMILIES,
        )
        .flags([0, 1])
    };
    ($id:literal, $group:literal, $label:literal) => {
        row(
            $id,
            Tail::DcaMember { group: $group },
            Codec::Switch,
            DCA_MEMBER_FAMILIES,
        )
        .flags([0, 1])
        .def(dca_def($id, $label))
    };
}

pub static ROWS: &[Row] = &[
    row("_mute_group", Tail::MuteGroup, Codec::Switch, &[]).internal(),
    row("_mute_group_name", Tail::MuteGroupName, Codec::Text, &[]).internal(),
    dca_row!("dca1_assign", 1),
    dca_row!("dca2_assign", 2),
    dca_row!("dca3_assign", 3),
    dca_row!("dca4_assign", 4),
    dca_row!("dca5_assign", 5, "DCA 5"),
    dca_row!("dca6_assign", 6, "DCA 6"),
    dca_row!("dca7_assign", 7, "DCA 7"),
    dca_row!("dca8_assign", 8, "DCA 8"),
    dca_row!("dca9_assign", 9, "DCA 9"),
    dca_row!("dca10_assign", 10, "DCA 10"),
    dca_row!("dca11_assign", 11, "DCA 11"),
    dca_row!("dca12_assign", 12, "DCA 12"),
    dca_row!("dca13_assign", 13, "DCA 13"),
    dca_row!("dca14_assign", 14, "DCA 14"),
    dca_row!("dca15_assign", 15, "DCA 15"),
    dca_row!("dca16_assign", 16, "DCA 16"),
    dca_row!("dca17_assign", 17, "DCA 17"),
    dca_row!("dca18_assign", 18, "DCA 18"),
    dca_row!("dca19_assign", 19, "DCA 19"),
    dca_row!("dca20_assign", 20, "DCA 20"),
    dca_row!("dca21_assign", 21, "DCA 21"),
    dca_row!("dca22_assign", 22, "DCA 22"),
    dca_row!("dca23_assign", 23, "DCA 23"),
    dca_row!("dca24_assign", 24, "DCA 24"),
];

static DCA_IDS: [&str; 24] = [
    "dca1_assign",
    "dca2_assign",
    "dca3_assign",
    "dca4_assign",
    "dca5_assign",
    "dca6_assign",
    "dca7_assign",
    "dca8_assign",
    "dca9_assign",
    "dca10_assign",
    "dca11_assign",
    "dca12_assign",
    "dca13_assign",
    "dca14_assign",
    "dca15_assign",
    "dca16_assign",
    "dca17_assign",
    "dca18_assign",
    "dca19_assign",
    "dca20_assign",
    "dca21_assign",
    "dca22_assign",
    "dca23_assign",
    "dca24_assign",
];

/// Zero-based mute group index to the master switch path.
pub fn mute_group_path(group: u8) -> Option<String> {
    (group < MUTE_GROUPS).then(|| format!("mutegroup/mutegroup{}", group + 1))
}

pub fn mute_group_name_path(group: u8) -> Option<String> {
    (group < MUTE_GROUPS).then(|| format!("mutegroup/mutegroup{}username", group + 1))
}

/// Strip and row id of an incoming mute group path.
pub fn mute_group_parse(key: &str) -> Option<(StripId, &'static str)> {
    let rest = key.strip_prefix("mutegroup/mutegroup")?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let number: u8 = rest[..digits].parse().ok()?;
    let group = number.checked_sub(1)?;
    if group >= MUTE_GROUPS {
        return None;
    }
    match &rest[digits..] {
        "" => Some((StripId(u16::from(group)), "_mute_group")),
        "username" => Some((StripId(u16::from(group)), "_mute_group_name")),
        _ => None,
    }
}

/// Path of one DCA member switch; `group` is counted from 1.
pub fn dca_member_path(
    group: u8,
    family: Family,
    index: usize,
    facts: &Facts,
) -> Option<String> {
    if group == 0 || group > DCA_GROUPS || usize::from(group) > facts.counts.dcas {
        return None;
    }
    let prefix = family.member_prefix()?;
    if index >= family.count(facts) {
        return None;
    }
    Some(format!("filtergroup/ch{group}/{prefix}{}", index + 1))
}

fn member_tail(tail: &str) -> Option<(Family, usize)> {
    for prefix in ["fxreturn", "return", "line", "aux", "fx"] {
        if let Some(rest) = tail.strip_prefix(prefix) {
            if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let number = rest.parse::<usize>().ok()?;
            if number == 0 {
                return None;
            }
            let family = Family::from_member_prefix(prefix)?;
            return Some((family, number));
        }
    }
    None
}

/// Strip and parameter id of an incoming DCA member path.
pub fn dca_member_parse(key: &str, facts: &Facts) -> Option<(StripId, &'static str)> {
    let rest = key.strip_prefix("filtergroup/ch")?;
    let (channel, tail) = rest.split_once('/')?;
    let group: u8 = channel.parse().ok()?;
    if group == 0 || group > DCA_GROUPS || usize::from(group) > facts.counts.dcas {
        return None;
    }
    let (family, number) = member_tail(tail)?;
    let strip = strips::strip_of(family, number.checked_sub(1)?, facts)?;
    let id = *DCA_IDS.get(usize::from(group - 1))?;
    Some((strip, id))
}

impl StudioLiveDriver {
    pub(crate) fn mute_group(&self, group: u8) -> anyhow::Result<bool> {
        ensure!(
            group < MUTE_GROUPS,
            "studiolive: mute group {} out of range",
            u16::from(group) + 1
        );
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let state = live.state();
        let row = params::row_by_id("_mute_group")
            .ok_or_else(|| anyhow!("studiolive: mute group not available"))?;
        let value = params::read(row, StripId(u16::from(group)), &facts, &state.values)?;
        let ParamValue::Bool(on) = value else {
            bail!("studiolive: invalid mute group state");
        };
        Ok(on)
    }

    pub(crate) fn mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        ensure!(
            group < MUTE_GROUPS,
            "studiolive: mute group {} out of range",
            u16::from(group) + 1
        );
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let state = live.state();
        let row = params::row_by_id("_mute_group_name")
            .ok_or_else(|| anyhow!("studiolive: mute group name not available"))?;
        let value = params::read(row, StripId(u16::from(group)), &facts, &state.values)?;
        let ParamValue::Text(name) = value else {
            bail!("studiolive: invalid mute group name");
        };
        Ok(name)
    }

    pub(crate) fn write_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        ensure!(
            group < MUTE_GROUPS,
            "studiolive: mute group {} out of range",
            u16::from(group) + 1
        );
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let strip = StripId(u16::from(group));
        let (key, value, flags) = {
            let state = live.state();
            let row = params::row_by_id("_mute_group")
                .ok_or_else(|| anyhow!("studiolive: mute group not available"))?;
            let (key, value) = params::encode_write(
                row,
                strip,
                &facts,
                &state.values,
                &ParamValue::Bool(muted),
            )?;
            (key, value, row.pv_flags)
        };
        live.write_value_with(&key, &value, flags)
    }
}
