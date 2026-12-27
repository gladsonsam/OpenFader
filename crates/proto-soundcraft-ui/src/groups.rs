//! Mute groups, subgroups and VCAs.
use crate::link::Live;
use crate::models::{ModelFacts, UI24};
use crate::params::{row, Codec, ParamDef, Row};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_DCAASSIGN};
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const MUTED: &[Family] = &strips::ALL_FAMILIES;
const TO_SUBGROUP: &[Family] = &[Family::Ch, Family::Line, Family::Player, Family::FxRet];
const TO_VCA: &[Family] = &[
    Family::Ch,
    Family::Line,
    Family::Player,
    Family::FxRet,
    Family::Bus,
];
/// Groups that are on, one bit each. The mixer has more bits of its own.
const ACTIVE: &str = "mgmask";

const fn vca(id: &'static str, number: u8) -> Row {
    row(id, "vca", Codec::Member { number }, TO_VCA).models(UI24)
}

const fn own_vca(id: &'static str, label: &'static str, number: u8) -> Row {
    vca(id, number).def(ParamDef {
        id,
        label,
        kind: ParamKind::Bool,
        scope: ParamScope::Channel,
        scopes: SCOPES_DCAASSIGN,
        min: 0.0,
        max: 1.0,
        unit: "",
        default: ParamDefault::Bool(false),
    })
}

const fn mute_group(id: &'static str, bit: u8) -> Row {
    row(id, "mgmask", Codec::Bit { bit }, MUTED)
}

const fn subgroup(id: &'static str, number: u8) -> Row {
    row(id, "subgroup", Codec::Member { number }, TO_SUBGROUP)
}

pub static ROWS: &[Row] = &[
    mute_group("_mg1", 0),
    mute_group("_mg2", 1),
    mute_group("_mg3", 2),
    mute_group("_mg4", 3),
    mute_group("_mg5", 4),
    mute_group("_mg6", 5),
    subgroup("_sg1", 0),
    subgroup("_sg2", 1),
    subgroup("_sg3", 2),
    subgroup("_sg4", 3),
    subgroup("_sg5", 4).models(UI24),
    subgroup("_sg6", 5).models(UI24),
    vca("dca1_assign", 0),
    vca("dca2_assign", 1),
    vca("dca3_assign", 2),
    vca("dca4_assign", 3),
    own_vca("dca5_assign", "VCA 5", 4),
    own_vca("dca6_assign", "VCA 6", 5),
];

type State = HashMap<String, Value>;

fn mask(state: &State, key: &str) -> anyhow::Result<u32> {
    match state.get(key) {
        Some(Value::Number(n)) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(n) => {
            Ok(*n as u32)
        }
        Some(_) => bail!("soundcraft-ui: {key} out of range"),
        None => bail!("soundcraft-ui: {key} not reported"),
    }
}

fn name(state: &State, group: u8) -> Option<String> {
    match state.get(&format!("mg.{group}.name")) {
        Some(Value::Text(name)) => Some(name.clone()),
        _ => None,
    }
}

pub(crate) fn updates_for_key(
    key: &str,
    facts: &ModelFacts,
    state: &State,
) -> Vec<(StripId, String, ParamValue)> {
    let groups = 0..facts.mute_groups;
    if key == ACTIVE {
        let Ok(active) = mask(state, ACTIVE) else {
            return Vec::new();
        };
        let update = |group| {
            let on = ParamValue::Bool(active & (1_u32 << group) != 0);
            (StripId(u16::from(group)), "_mute_group".to_string(), on)
        };
        return groups.map(update).collect();
    }
    let group = key.strip_prefix("mg.").and_then(|k| k.strip_suffix(".name"));
    let group = group.and_then(|n| n.parse().ok()).filter(|n| groups.contains(n));
    let update = |group: u8| {
        let name = ParamValue::Text(name(state, group)?);
        Some((StripId(group.into()), "_mute_group_name".to_string(), name))
    };
    group.and_then(update).into_iter().collect()
}

/// Strips that a mute group silences, with the inputs of a VCA in it.
fn members(group: u8, facts: &ModelFacts, state: &State) -> Vec<StripId> {
    let strips = (0..strips::strip_count(facts) as u16).map(StripId);
    let number = |strip: StripId, field: &str| {
        match state.get(&strips::key(strip, field, facts)?)? {
            Value::Number(number) => Some(*number),
            Value::Text(_) => None,
        }
    };
    let mut members: Vec<StripId> = strips
        .filter(|strip| number(*strip, "mgmask").is_some_and(|m| m as u32 & (1 << group) != 0))
        .collect();
    for vca in 0..usize::from(facts.vca) {
        if strips::strip_of(Family::Dca, vca, facts).is_some_and(|strip| members.contains(&strip)) {
            let inputs = (0..facts.inputs).map(StripId);
            members.extend(inputs.filter(|strip| number(*strip, "vca") == Some(vca as f64)));
        }
    }
    members
}

impl SoundcraftUiDriver {
    fn with_groups<T>(
        &self,
        group: u8,
        run: impl FnOnce(&Live) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref();
        let live = live.ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        ensure!(
            group < live.facts.mute_groups,
            "soundcraft-ui: mute group {group} out of range"
        );
        run(live)
    }

    pub(crate) fn mute_group(&self, group: u8) -> anyhow::Result<bool> {
        self.with_groups(group, |live| {
            Ok(mask(&live.state(), ACTIVE)? & (1 << group) != 0)
        })
    }

    pub(crate) fn mute_group_name(&self, group: u8) -> anyhow::Result<String> {
        self.with_groups(group, |live| {
            Ok(name(&live.state(), group).unwrap_or_default())
        })
    }

    /// A member that was opened by hand on the mixer is closed again.
    pub(crate) fn write_mute_group(&self, group: u8, on: bool) -> anyhow::Result<()> {
        self.with_groups(group, |live| {
            let (active, opened) = {
                let state = live.state();
                let mut opened = Vec::new();
                if on {
                    let keys = members(group, live.facts, &state).into_iter();
                    opened.extend(
                        keys.filter_map(|strip| strips::key(strip, "forceunmute", live.facts)),
                    );
                    opened.retain(|key| matches!(state.get(key), Some(Value::Number(n)) if *n != 0.0));
                }
                (mask(&state, ACTIVE)?, opened)
            };
            for key in opened {
                live.write_value(&key, &Value::Number(0.0))?;
            }
            let bit = 1 << group;
            let active = if on { active | bit } else { active & !bit };
            live.write_value(ACTIVE, &Value::Number(active.into()))
        })
    }

    /// Membership of every strip in every group, for rows such as `_mg1`.
    pub fn memberships(&self, prefix: &str) -> Option<HashMap<(u16, u8), bool>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let state = live.state();
        let mut found = HashMap::new();
        for strip in 0..strips::strip_count(live.facts) as u16 {
            let (family, _) = strips::resolve(StripId(strip), live.facts)?;
            for row in ROWS.iter().filter(|row| row.applies(family, live.facts)) {
                let group = row.id.strip_prefix(prefix).and_then(|n| n.parse::<u8>().ok());
                let value = crate::params::read(row, StripId(strip), live.facts, &state);
                if let (Some(group), Ok(ParamValue::Bool(member))) = (group, value) {
                    found.insert((strip, group - 1), member);
                }
            }
        }
        Some(found)
    }
}
