//! Input stereo links over the extra connection (the MIDI protocol has none).

use crate::strips::{self, Family};
use crate::QuDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::{ParamValue, StripId};
use std::sync::Arc;

fn input_index(driver: &QuDriver, strip: StripId) -> anyhow::Result<usize> {
    let facts = driver.model_facts();
    let (family, index) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("qu: strip {} does not exist on this model", strip.0))?;
    ensure!(family == Family::Ch, "qu: only inputs have a stereo link");
    ensure!(index < usize::from(facts.inputs), "qu: input {index} out of range");
    Ok(index)
}

fn input_pair(index: usize, facts: &crate::models::ModelFacts) -> anyhow::Result<(usize, StripId, StripId)> {
    let left = index & !1;
    ensure!(left + 1 < usize::from(facts.inputs), "qu: input {index} has no partner");
    let first = strips::strip_of(Family::Ch, left, facts)
        .ok_or_else(|| anyhow!("qu: input {} not found", left + 1))?;
    let second = strips::strip_of(Family::Ch, left + 1, facts)
        .ok_or_else(|| anyhow!("qu: input {} not found", left + 2))?;
    Ok((left, first, second))
}

fn ready_pad(driver: &QuDriver) -> anyhow::Result<Arc<crate::pad::Pad>> {
    let pad = driver
        .pad()
        .ok_or_else(|| anyhow!("qu: not connected"))?;
    ensure!(pad.ready(), "qu: {}", pad.reason().unwrap_or("The extra connection is not ready."));
    Ok(pad)
}

pub(crate) fn pairs(driver: &QuDriver) -> Vec<[u16; 2]> {
    if !driver.pad().is_some_and(|pad| pad.ready()) {
        return Vec::new();
    }
    let facts = driver.model_facts();
    (0..facts.inputs)
        .step_by(2)
        .filter(|left| *left + 1 < facts.inputs)
        .map(|left| [left, left + 1])
        .collect()
}

pub(crate) fn read(driver: &QuDriver, strip: StripId) -> anyhow::Result<ParamValue> {
    let pad = ready_pad(driver)?;
    let index = input_index(driver, strip)?;
    let linked = pad
        .pair_linked(index)
        .ok_or_else(|| anyhow!("qu: link state of input {} is not reported", index + 1))?;
    Ok(ParamValue::Bool(linked))
}

pub(crate) fn write(driver: &QuDriver, strip: StripId, value: &ParamValue) -> anyhow::Result<()> {
    let ParamValue::Bool(linked) = value else {
        bail!("qu: link requires a boolean");
    };
    let facts = driver.model_facts();
    let index = input_index(driver, strip)?;
    let (left, ..) = input_pair(index, facts)?;
    let pad = ready_pad(driver)?;
    {
        let guard = driver.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        live.admit_write()?;
    }
    let current = pad.pair_linked(index);
    if current != Some(*linked) {
        pad.send_link(left, *linked)?;
        pad.request_state()?;
    }
    Ok(())
}

pub(crate) fn control_members(
    driver: &QuDriver,
    strip: StripId,
    param: &str,
) -> anyhow::Result<Vec<StripId>> {
    let facts = driver.model_facts();
    let (family, index) = match strips::resolve(strip, facts) {
        Some(resolved) => resolved,
        None => return Ok(vec![strip]),
    };
    if family != Family::Ch || index >= usize::from(facts.inputs) {
        return Ok(vec![strip]);
    }
    let pad = match driver.pad() {
        Some(pad) if pad.ready() => pad,
        Some(pad) if param == "link" => bail!(
            "qu: {}",
            pad.reason().unwrap_or("The extra connection is not ready.")
        ),
        _ if param == "link" => bail!("qu: link state is not available"),
        _ => return Ok(vec![strip]),
    };
    let (_, first, second) = input_pair(index, facts)?;
    if param == "link" {
        return Ok(vec![first, second]);
    }
    if matches!(param, "name" | "source") || param.starts_with("dca") || param.starts_with("_mg") {
        return Ok(vec![strip]);
    }
    let linked = pad
        .pair_linked(index)
        .ok_or_else(|| anyhow!("qu: link state of input {} is not reported", index + 1))?;
    Ok(if linked { vec![first, second] } else { vec![strip] })
}

pub(crate) async fn set_stereo_link(
    driver: &QuDriver,
    source: StripId,
    linked: bool,
) -> anyhow::Result<Vec<(StripId, String, ParamValue)>> {
    let facts = driver.model_facts();
    let index = input_index(driver, source)?;
    let (left, first, second) = input_pair(index, facts)?;
    let pad = ready_pad(driver)?;
    {
        let guard = driver.link.read().unwrap();
        let live = guard.as_ref().ok_or_else(|| anyhow!("qu: not connected"))?;
        live.admit_write()?;
    }
    if pad.pair_linked(index) != Some(linked) {
        pad.send_link(left, linked)?;
        pad.request_state()?;
    }
    Ok(vec![
        (first, "link".to_string(), ParamValue::Bool(linked)),
        (second, "link".to_string(), ParamValue::Bool(linked)),
    ])
}
