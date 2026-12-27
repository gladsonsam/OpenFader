//! Mute groups, subgroups and VCAs.
use crate::link::Live;
use crate::models::{ModelFacts, UI24};
use crate::params::{row, Codec, ParamDef, Row};
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::params::{ParamDefault, ParamKind, ParamScope, SCOPES_DCAASSIGN};
use openfader_core::{ParamValue, StripId, StripKind};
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
/// Bits that silence every strip, and every effect.
const ALL: u32 = 1 << 23;
const ALL_EFFECTS: u32 = 1 << 22;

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

pub fn snapshot_applies(kind: StripKind) -> bool {
    strips::ALL_FAMILIES
        .iter()
        .any(|family| family.kind() == kind)
}

fn membership_bits(facts: &ModelFacts) -> u32 {
    let groups = u32::from(facts.mute_groups);
    if groups >= 32 {
        u32::MAX
    } else {
        (1_u32 << groups) - 1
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

/// Whether something else than its own mute silences a strip.
fn held(strip: StripId, active: u32, facts: &ModelFacts, state: &State) -> bool {
    let number = |strip: StripId, field: &str| {
        match state.get(&strips::key(strip, field, facts)?)? {
            Value::Number(number) => Some(*number),
            Value::Text(_) => None,
        }
    };
    let on = |strip, field| number(strip, field).is_some_and(|value| value != 0.0);
    let grouped = |strip| {
        let family = strips::resolve(strip, facts).map(|(family, _)| family);
        number(strip, "mgmask").is_some_and(|groups| groups as u32 & active != 0)
            || active & ALL != 0
            || family == Some(Family::FxRet) && active & ALL_EFFECTS != 0
    };
    let vca = number(strip, "vca").filter(|vca| *vca >= 0.0 && facts.vca > 0);
    let vca = vca.and_then(|vca| strips::strip_of(Family::Dca, vca as usize, facts));
    grouped(strip)
        || vca.is_some_and(|vca| !on(vca, "forceunmute") && (on(vca, "mute") || grouped(vca)))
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

    pub fn snapshot_mute_group_mask(&self, strip: StripId) -> anyhow::Result<u32> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let state = live.state();
        let key = strips::key(strip, "mgmask", live.facts)
            .ok_or_else(|| anyhow!("soundcraft-ui: strip {} does not exist", strip.0))?;
        let reported = mask(&state, &key)?;
        ensure!(
            reported <= membership_bits(live.facts),
            "soundcraft-ui: {key} mute group mask {reported} out of range"
        );
        Ok(reported)
    }

    pub fn restore_mute_group_mask(
        &self,
        strip: StripId,
        membership: u32,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let bits = membership_bits(live.facts);
        ensure!(
            membership <= bits,
            "soundcraft-ui: mute group mask {membership} out of range"
        );
        let key = strips::key(strip, "mgmask", live.facts)
            .ok_or_else(|| anyhow!("soundcraft-ui: strip {} does not exist", strip.0))?;
        let current = {
            let state = live.state();
            mask(&state, &key)?
        };
        let wanted = (current & !bits) | membership;
        if wanted == current {
            return Ok(());
        }
        check(&[strip])?;
        live.write_value(&key, &Value::Number(f64::from(wanted)))?;
        Ok(())
    }

    pub fn restore_mute_group_master(
        &self,
        group: u8,
        muted: bool,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.write_mute_group_checked(group, muted, check)
    }

    /// What was opened by hand on the mixer ends with the group: a new group
    /// closes its members, and the last one that goes leaves them open.
    pub(crate) fn write_mute_group(&self, group: u8, on: bool) -> anyhow::Result<()> {
        self.write_mute_group_checked(group, on, &|| -> anyhow::Result<()> { Ok(()) })
    }

    fn write_mute_group_checked(
        &self,
        group: u8,
        on: bool,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        self.with_groups(group, |live| {
            let state = live.state();
            let bit = 1 << group;
            let active = mask(&state, ACTIVE)?;
            let active = if on { active | bit } else { active & !bit };
            let strips = if on {
                members(group, live.facts, &state)
            } else {
                let all = (0..strips::strip_count(live.facts) as u16).map(StripId);
                all.filter(|strip| !held(*strip, active, live.facts, &state)).collect()
            };
            let key = |strip: &StripId, field| strips::key(*strip, field, live.facts);
            let opened = |key: &String| {
                matches!(state.get(key), Some(Value::Number(n)) if *n != 0.0)
            };
            let mut closed = Vec::new();
            for strip in &strips {
                let Some(by_hand) = key(strip, "forceunmute").filter(opened) else {
                    continue;
                };
                closed.push(by_hand);
                closed.extend(key(strip, "mute").filter(|key| !on && opened(key)));
            }
            drop(state);
            check()?;
            live.write_value(ACTIVE, &Value::Number(active.into()))?;
            for key in closed.iter().rev() {
                check()?;
                live.write_value(key, &Value::Number(0.0))?;
            }
            for key in &closed {
                self.announce(live, key, None);
            }
            Ok(())
        })
    }
}
