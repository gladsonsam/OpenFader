//! Solo switches of the strips.

use crate::params::{self, row, Codec, Row, Tail};
use crate::strips::{self, Family};
use crate::StudioLiveDriver;
use anyhow::{anyhow, bail};
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const SOLO_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::Dca,
];

pub static ROWS: &[Row] = &[row(
    "solo",
    Tail::Strip("solo"),
    Codec::Switch,
    SOLO_FAMILIES,
)
.internal()];

impl StudioLiveDriver {
    /// Every strip whose solo the mixer reported.
    pub fn solos(&self) -> Option<HashMap<u16, bool>> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        let facts = live.facts();
        let state = live.state();
        let mut out = HashMap::new();
        for index in 0..strips::strip_count(&facts) as u16 {
            let strip = StripId(index);
            let Some((family, _)) = strips::resolve(strip, &facts) else {
                continue;
            };
            let Some(row) = params::row_for("solo", family) else {
                continue;
            };
            let Ok(key) = params::wire_key(row, strip, &facts) else {
                continue;
            };
            let Some(value) = state.values.get(&key) else {
                continue;
            };
            if let Ok(ParamValue::Bool(on)) = row.codec.decode(value) {
                out.insert(index, on);
            }
        }
        Some(out)
    }

    pub(crate) fn solo(&self, strip: StripId) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let state = live.state();
        let (row, _) = params::lookup("solo", strip, &facts)?;
        let value = params::read(row, strip, &facts, &state.values)?;
        let ParamValue::Bool(on) = value else {
            bail!("studiolive: invalid solo state");
        };
        Ok(on)
    }

    pub(crate) fn write_solo(&self, strip: StripId, on: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        let facts = live.facts();
        let (key, value, flags) = {
            let state = live.state();
            let (row, _) = params::lookup("solo", strip, &facts)?;
            let (key, value) = params::encode_write(
                row,
                strip,
                &facts,
                &state.values,
                &ParamValue::Bool(on),
            )?;
            (key, value, row.pv_flags)
        };
        live.write_value_with(&key, &value, flags)
    }

    /// Turn off every solo switch that is on in the reported state.
    pub fn clear_solos(&self) -> anyhow::Result<()> {
        let solos = self
            .solos()
            .ok_or_else(|| anyhow!("studiolive: not connected"))?;
        for strip in solos
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(strip, _)| StripId(strip))
        {
            self.write_solo(strip, false)?;
        }
        Ok(())
    }
}
