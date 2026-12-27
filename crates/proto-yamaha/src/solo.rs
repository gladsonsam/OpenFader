//! Cue switches used as solo on the DM3.

use crate::link::StateKey;
use crate::models::{self, ModelFacts};
use crate::params::{self, row, Address, Codec, Row};
use crate::strips::{self, Family};
use crate::YamahaDriver;
use anyhow::{anyhow, bail};
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const CH: &[Family] = &[Family::Ch];
const ST: &[Family] = &[Family::St];
const FX_RET: &[Family] = &[Family::FxRet];
const BUS: &[Family] = &[Family::Bus];
const FX_SND: &[Family] = &[Family::FxSnd];
const MTRX: &[Family] = &[Family::Mtx];
const SUB: &[Family] = &[Family::Sub];
const DCA: &[Family] = &[Family::Dca];
const MAIN: &[Family] = &[Family::Main];

pub static ROWS: &[Row] = &[
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/InCh/On"),
        Codec::Switch,
        CH,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/StInCh/On"),
        Codec::Switch,
        ST,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/FxRtnCh/On"),
        Codec::Switch,
        FX_RET,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/Mix/On"),
        Codec::Switch,
        BUS,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/Fx/On"),
        Codec::Switch,
        FX_SND,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/Mtrx/On"),
        Codec::Switch,
        MTRX,
    )
    .models(models::DM3)
    .internal(),
    row(
        "solo",
        Address::Fixed("MIXER:Current/Cue/St/On"),
        Codec::Switch,
        MAIN,
    )
    .models(models::DM3)
    .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, CH)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, ST)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, BUS)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, MTRX)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, SUB)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, DCA)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, MAIN)
        .models(models::CLQL_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, CH)
        .models(models::DM7_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, BUS)
        .models(models::DM7_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, MTRX)
        .models(models::DM7_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, SUB)
        .models(models::DM7_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, DCA)
        .models(models::DM7_MODELS)
        .internal(),
    row("solo", Address::Cue("On"), Codec::Switch, MAIN)
        .models(models::DM7_MODELS)
        .internal(),
];

pub(crate) fn supported(facts: &ModelFacts) -> bool {
    params::row_for("solo", Family::Ch, facts).is_some()
}

impl YamahaDriver {
    pub fn solo_supported(&self) -> bool {
        let guard = self.link.read().unwrap();
        let facts = guard.as_ref().map_or(*self.planned, |live| live.facts);
        supported(&facts)
    }

    pub(crate) fn solo_read(&self, strip: StripId) -> anyhow::Result<bool> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        if !supported(&live.facts) {
            bail!("yamaha: solo is not available on this mixer");
        }
        let (resolved, positions) = params::lookup("solo", strip, &live.facts)?;
        let key = StateKey {
            address: resolved.address,
            x: positions[0],
            y: resolved.row.y.first(),
        };
        let state = live.state();
        match params::read_raw(&state, resolved.row, &live.facts, key)? {
            ParamValue::Bool(on) => Ok(on),
            _ => bail!("yamaha: solo is not a switch"),
        }
    }

    pub(crate) fn solo_write(&self, strip: StripId, on: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
        if !supported(&live.facts) {
            bail!("yamaha: solo is not available on this mixer");
        }
        let (resolved, positions) = params::lookup("solo", strip, &live.facts)?;
        params::write_resolved(resolved, &positions, &ParamValue::Bool(on), live)
    }

    /// Every strip whose cue switch the mixer reported.
    pub fn solos(&self) -> Option<HashMap<u16, bool>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let facts = live.facts;
        if !supported(&facts) {
            return None;
        }
        let state = live.state();
        let mut out = HashMap::new();
        for index in 0..strips::strip_count(&facts) {
            let strip = StripId(index as u16);
            let Some((family, family_index)) = strips::resolve(strip, &facts) else {
                continue;
            };
            let Some(resolved) = params::row_for("solo", family, &facts) else {
                continue;
            };
            let Some(x) = strips::first_x(family, family_index, &facts) else {
                continue;
            };
            let key = StateKey {
                address: resolved.address,
                x,
                y: resolved.row.y.first(),
            };
            let Some(raw) = state.values.get(&key) else {
                continue;
            };
            if let Ok(ParamValue::Bool(on)) = resolved.row.codec.decode(raw, &facts) {
                out.insert(strip.0, on);
            }
        }
        Some(out)
    }

    /// Turn off every cue switch that is on in the reported state.
    pub fn clear_solos(&self) -> anyhow::Result<()> {
        if !self.solo_supported() {
            bail!("yamaha: solo is not available on this mixer");
        }
        let solos = self
            .solos()
            .ok_or_else(|| anyhow!("yamaha: not connected"))?;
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
