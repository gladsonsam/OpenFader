//! Solo switches of all strips.
use crate::params::Codec;
use crate::strips;
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::anyhow;
use openfader_core::{ParamValue, StripId};
use std::collections::HashMap;

const KEY: &str = "solo";

/// The strip and state that a changed key stands for.
pub(crate) fn update_for_key(
    key: &str,
    value: &Value,
    facts: &crate::models::ModelFacts,
) -> Option<(StripId, ParamValue)> {
    match strips::parse(key, facts)? {
        (strips::Root::Strip { strip, .. }, KEY) => {
            Some((strip, Codec::Switch.decode(value).ok()?))
        }
        _ => None,
    }
}

impl SoundcraftUiDriver {
    /// Every strip whose solo the mixer reported.
    pub fn solos(&self) -> Option<HashMap<u16, bool>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let state = live.state();
        let strips = 0..strips::strip_count(live.facts) as u16;
        let solo = |strip: u16| {
            let value = state.get(&strips::key(StripId(strip), KEY, live.facts)?)?;
            match Codec::Switch.decode(value).ok()? {
                ParamValue::Bool(on) => Some((strip, on)),
                _ => None,
            }
        };
        Some(strips.filter_map(solo).collect())
    }

    pub(crate) fn solo(&self, strip: StripId) -> anyhow::Result<bool> {
        let solos = self.solos();
        let solos = solos.ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let solo = solos.get(&strip.0).copied();
        solo.ok_or_else(|| anyhow!("soundcraft-ui: solo of strip {} not reported", strip.0))
    }

    pub(crate) fn write_solo(&self, strip: StripId, on: bool) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let key = strips::key(strip, KEY, live.facts)
            .ok_or_else(|| anyhow!("soundcraft-ui: strip {} does not exist", strip.0))?;
        live.write_value(&key, &Codec::Switch.encode(&ParamValue::Bool(on))?)?;
        self.announce(live, &key, None);
        Ok(())
    }

    /// Only strips that are on get a message.
    pub fn clear_solos(&self) -> anyhow::Result<()> {
        let solos = self.solos();
        let solos = solos.ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        for strip in solos.into_iter().filter(|(_, on)| *on).map(|(s, _)| s) {
            self.write_solo(StripId(strip), false)?;
        }
        Ok(())
    }
}
