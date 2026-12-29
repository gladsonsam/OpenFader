//! Group assignments and the mute group masters.

use crate::link::WriteKey;
use crate::midi;
use crate::models;
use crate::numbers::{self, Mute as NumberMute, Number, Target};
use crate::params::{self, row, Codec, Key, MidiField, Row, Value, Wire};
use crate::strips::Family;
use crate::SqDriver;
use anyhow::{anyhow, bail};
use openfader_core::{ParamValue, StripId};

const ASSIGN_SOURCES: &[Family] = &[Family::Ch, Family::FxRet];
const RETURN_SOURCES: &[Family] = &[Family::FxRet];

const fn subgroup(
    id: &'static str,
    group: u8,
    families: &'static [Family],
    models: u8,
) -> Row {
    row(
        id,
        Wire::Midi(MidiField::GroupAssign(group)),
        Codec::Switch,
        families,
    )
    .models(models)
    .internal()
}

pub static ROWS: &[Row] = &[
    subgroup("_sg1", 0, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg2", 1, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg3", 2, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg4", 3, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg5", 4, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg6", 5, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg7", 6, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg8", 7, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg9", 8, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg10", 9, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg11", 10, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg12", 11, ASSIGN_SOURCES, models::SQ_MODELS),
    subgroup("_sg1", 0, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg2", 1, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg3", 2, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg4", 3, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg5", 4, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg6", 5, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg7", 6, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg8", 7, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg9", 8, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg10", 9, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg11", 10, RETURN_SOURCES, models::QU_MODELS),
    subgroup("_sg12", 11, RETURN_SOURCES, models::QU_MODELS),
];

const SUBGROUP_IDS: [&str; 12] = [
    "_sg1", "_sg2", "_sg3", "_sg4", "_sg5", "_sg6", "_sg7", "_sg8", "_sg9", "_sg10", "_sg11",
    "_sg12",
];

fn subgroup_id(group: u8) -> anyhow::Result<&'static str> {
    SUBGROUP_IDS
        .get(usize::from(group))
        .copied()
        .ok_or_else(|| anyhow!("sq: group {} out of range", u16::from(group) + 1))
}

fn check_mute_group(group: u8, facts: &crate::models::ModelFacts) -> anyhow::Result<()> {
    if u16::from(group) >= facts.mute_groups {
        bail!("sq: mute group {} out of range", u16::from(group) + 1);
    }
    Ok(())
}

fn mute_group_key(group: u8) -> Key {
    Key {
        strip: u16::from(group),
        field: "_mute_group",
    }
}

fn mute_group_number(group: u8) -> anyhow::Result<Number> {
    numbers::target_number(Target::Mute(NumberMute::MuteGroup(usize::from(group))))
        .ok_or_else(|| anyhow!("sq: mute group {} has no number", u16::from(group) + 1))
}

impl SqDriver {
    pub(crate) fn mute_group_read(&self, group: u8) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        check_mute_group(group, live.facts)?;
        let state = live.state();
        let key = mute_group_key(group);
        if state.failed.contains(&key) {
            bail!("sq: mute group {} not reported", u16::from(group) + 1);
        }
        match state.values.get(&key) {
            Some(Value::Switch(on)) => Ok(*on),
            _ => bail!("sq: mute group {} not reported", u16::from(group) + 1),
        }
    }

    pub(crate) fn mute_group_write(&self, group: u8, muted: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        check_mute_group(group, live.facts)?;
        let number = mute_group_number(group)?;
        let key = mute_group_key(group);
        live.admit_write()?;
        let bytes = midi::nrpn_set(0, number.msb, number.lsb, 0, u8::from(muted));
        live.queue_write(WriteKey::State(key), bytes)?;
        {
            let mut state = live.state();
            state.failed.remove(&key);
            state.raw.remove(&key);
            state.values.insert(key, Value::Switch(muted));
        }
        let found = vec![(
            StripId(u16::from(group)),
            "_mute_group",
            ParamValue::Bool(muted),
        )];
        params::announce(
            &self.updates,
            found,
            Some((StripId(u16::from(group)), "_mute_group")),
        );
        Ok(())
    }

    pub(crate) fn subgroup_assign_read(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        let id = subgroup_id(group)?;
        let (row_id, _, _) = params::lookup(id, ch, live.facts)?;
        let state = live.state();
        match params::read_row(&state, ch, row_id)? {
            ParamValue::Bool(member) => Ok(member),
            _ => bail!("sq: expected a switch"),
        }
    }

    pub(crate) fn subgroup_assign_write(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("sq: not connected"))?;
        let id = subgroup_id(group)?;
        let (row_id, _, _) = params::lookup(id, ch, live.facts)?;
        params::write_row(
            live,
            &self.updates,
            ch,
            row_id,
            ParamValue::Bool(member),
            Some((ch, row_id.id)),
        )
    }
}
