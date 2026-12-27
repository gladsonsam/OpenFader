//! PAFL switches used as solo.

use crate::params::{self, row, Codec, Row, Vx, Wire};
use crate::strips::{self, Family};
use crate::QuDriver;
use anyhow::{anyhow, bail};
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const ALL_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::St,
    Family::FxRet,
    Family::Grp,
    Family::Bus,
    Family::FxSnd,
    Family::Mtx,
    Family::Dca,
    Family::Main,
];

pub static ROWS: &[Row] = &[row(
    "solo",
    Wire::Nrpn {
        id: 0x51,
        vx: Vx::Fixed(0x07),
    },
    Codec::Switch,
    ALL_FAMILIES,
)
.internal()];

fn boolean(value: ParamValue) -> anyhow::Result<bool> {
    match value {
        ParamValue::Bool(on) => Ok(on),
        _ => bail!("qu: expected a switch"),
    }
}

impl QuDriver {
    pub(crate) fn solo_read(&self, strip: StripId) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let (row, ch) = params::lookup("solo", strip, live.facts)?;
        let state = live.state();
        boolean(params::read_row(row, ch, &state)?)
    }

    pub(crate) fn solo_write(&self, strip: StripId, on: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        let (row, ch) = params::lookup("solo", strip, live.facts)?;
        params::write_row(
            row,
            ch,
            &ParamValue::Bool(on),
            live,
            &self.updates,
            None,
        )
    }

    /// Every strip whose PAFL switch the mixer reported.
    pub fn solos(&self) -> Option<HashMap<u16, bool>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let facts = live.facts;
        let row = params::row_for("solo", Family::Ch, facts)?;
        let state = live.state();
        let mut out = HashMap::new();
        for index in 0..strips::strip_count(facts) {
            let strip = StripId(index as u16);
            let Some(ch) = strips::ch_of(strip, facts) else {
                continue;
            };
            let Some(key) = row.key(ch) else {
                continue;
            };
            let Some(&raw) = state.values.get(&key) else {
                continue;
            };
            if let Ok(ParamValue::Bool(on)) = row.codec.decode(raw) {
                out.insert(strip.0, on);
            }
        }
        Some(out)
    }

    /// Turn off every PAFL switch that is on in the reported state.
    pub fn clear_solos(&self) -> anyhow::Result<()> {
        let solos = self
            .solos()
            .ok_or_else(|| anyhow!("qu: not connected"))?;
        for strip in solos
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(strip, _)| StripId(strip))
        {
            self.solo_write(strip, false)?;
        }
        Ok(())
    }
}
