//! Mute groups and DCA membership.

use crate::models::Facts;
use crate::params::{self, row, Codec, ParamDef, Row, Tail};
use crate::strips::{self, Family};
use crate::StudioLiveDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope};
use openfader_core::{ParamValue, StripId, StripKind};
use std::collections::HashMap;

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

pub static ROWS: &[Row] = &[
    row("_mute_group", Tail::MuteGroup, Codec::Switch, &[]).internal(),
    row("_mute_group_name", Tail::MuteGroupName, Codec::Text, &[]).internal(),
];

macro_rules! dca_table {
    ($($plain:literal),* ; $($defined:literal),*) => {
        pub static DCA_PLAIN: &[Row] = &[$(
            row(
                concat!("dca", stringify!($plain), "_assign"),
                Tail::DcaMember { group: $plain },
                Codec::Switch,
                DCA_MEMBER_FAMILIES,
            )
            .flags([0, 1]),
        )*];
        pub static DCA_DEFINED: &[Row] = &[$(
            row(
                concat!("dca", stringify!($defined), "_assign"),
                Tail::DcaMember { group: $defined },
                Codec::Switch,
                DCA_MEMBER_FAMILIES,
            )
            .flags([0, 1])
            .def(dca_def(
                concat!("dca", stringify!($defined), "_assign"),
                concat!("DCA ", stringify!($defined)),
            )),
        )*];
        static DCA_IDS: [&str; 24] = [
            $(concat!("dca", stringify!($plain), "_assign")),*,
            $(concat!("dca", stringify!($defined), "_assign")),*
        ];
    };
}

dca_table!(
    1, 2, 3, 4 ;
    5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24
);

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
pub fn dca_member_path(group: u8, family: Family, index: usize, facts: &Facts) -> Option<String> {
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
    /// Subgroup membership for every routable strip and group.
    pub fn sub_assign_bulk(&self) -> Option<HashMap<(u16, u8), bool>> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        let facts = live.facts();
        let state = live.state();
        let groups = u8::try_from(facts.counts.sub).ok()?;
        let mut out = HashMap::new();
        for index in 0..strips::strip_count(&facts) as u16 {
            let strip = StripId(index);
            let Some((family, _)) = strips::resolve(strip, &facts) else {
                continue;
            };
            for group in 0..groups {
                let id = format!("_sg{}", group + 1);
                let Some(row) = params::row_for(&id, family) else {
                    continue;
                };
                if let Ok(ParamValue::Bool(on)) =
                    params::read(row, strip, &facts, &state.values)
                {
                    out.insert((index, group), on);
                }
            }
        }
        Some(out)
    }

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
            let (key, value) =
                params::encode_write(row, strip, &facts, &state.values, &ParamValue::Bool(muted))?;
            let flags = params::write_flags(row, &key);
            (key, value, flags)
        };
        live.write_value_with(&key, &value, flags)
    }
}
