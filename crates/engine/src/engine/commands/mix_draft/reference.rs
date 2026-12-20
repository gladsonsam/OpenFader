//! A saved edit is only a proposal. Compare whole input pairs against one
//! fresh hardware pull. A conflict prevents the return of any capture ID.
use super::*;
use crate::protocol::{MixDraftOrigin, MixDraftReference};

pub(super) const VERSION: u8 = 1;

fn text(value: &str) -> bool {
    value.len() <= 128 && !value.chars().any(char::is_control)
}

pub(super) fn validate(
    previous: &MixDraftReference,
    profile: &Profile,
    driver: &dyn DynDriver,
) -> Result<(), &'static str> {
    if !driver.is_hardware()
        || previous.version != VERSION
        || previous.driver != profile.driver
        || previous.fader_intervals != profile.intervals
        || previous.truncate_scale_bits != profile.scale_bits
        || previous
            .targets
            .iter()
            .ne(profile.targets.iter().map(|(key, _)| key))
        || previous.rows.is_empty()
        || previous.rows.len() > profile.targets.len()
    {
        return Err("Draft profile changed");
    }
    let mut targets = previous.targets.iter();
    for row in &previous.rows {
        // A strict subsequence also excludes duplicate or reordered rows.
        if !targets.any(|key| *key == row.key)
            || !text(&row.name)
            || !text(&row.source)
            || row.source.trim().is_empty()
            || row.source_witness.as_ref().is_some_and(|w| !text(w))
            || row.original_tick == row.tick && row.original_mute == row.mute
        {
            return Err(INVALID);
        }
        for tick in [row.original_tick, row.tick] {
            let value = f32::from(tick) / f32::from(profile.intervals);
            if tick > profile.intervals
                || !driver
                    .layer_scene_number(Control::Fader, value)
                    .is_some_and(|n| n.value == value)
            {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

fn difference(old: &MixDraftOrigin, live: &Row, intervals: u16) -> Value {
    let blocked = |reason: &str| json!({"key":old.key,"status":"blocked","reason":reason});
    let input = match live {
        Ok(input) => input,
        Err(reason) => return blocked(reason),
    };
    let Some(witness) = old.source_witness.as_ref().filter(|s| !s.trim().is_empty()) else {
        return blocked("Source proof missing");
    };
    if input.source_witness.as_ref() != Some(witness)
        || old.source != input.source
        || old.name != input.name
    {
        return blocked(CHANGED);
    }
    let pair = (input.fader.value, input.mute);
    let position = |tick| f32::from(tick) / f32::from(intervals);
    let status = if pair == (position(old.original_tick), old.original_mute) {
        "proposed"
    } else if pair == (position(old.tick), old.mute) {
        "matched"
    } else {
        // An identical fader alone must not bless a changed mute, or vice versa.
        "conflict"
    };
    json!({"key":old.key,"status":status,"live":{"fader":input.fader.value,"mute":input.mute}})
}

pub(super) fn compare(
    previous: &MixDraftReference,
    profile: &Profile,
    rows: &HashMap<StripId, Row>,
) -> Result<Vec<Value>, Value> {
    let mut differences = Vec::with_capacity(previous.rows.len());
    for old in &previous.rows {
        let Some(row) = profile
            .targets
            .iter()
            .find(|(key, _)| *key == old.key)
            .and_then(|(_, strip)| rows.get(strip))
        else {
            return Err(denied("rejected", INVALID));
        };
        differences.push(difference(old, row, profile.intervals));
    }
    if differences
        .iter()
        .all(|row| matches!(row["status"].as_str(), Some("proposed" | "matched")))
    {
        Ok(differences)
    } else {
        Err(json!({"status":"conflicts","rebase":differences}))
    }
}
