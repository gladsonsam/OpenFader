//! Saved monitor mixes share the protected copy executor. Only this adapter
//! knows how to prove an engineering value is an exact native send detent.
use super::*;
use openfader_core::mix_copy::{preset::Send, Preset};

pub(super) const LAYOUT: &str = "xair-monitor-1";

#[derive(Clone, Copy)]
pub(super) enum Origin<'a> {
    Live(&'a Endpoint),
    Capture,
    Saved(&'a Preset),
}

impl<'a> Origin<'a> {
    pub(super) fn new(source: &'a MixSource, live: Option<&'a Endpoint>) -> anyhow::Result<Self> {
        match (source, live) {
            (MixSource::Live(key), Some(mix)) if key == &mix.key => Ok(Self::Live(mix)),
            (MixSource::Capture, None) => Ok(Self::Capture),
            (MixSource::Saved(preset), None) => Ok(Self::Saved(preset)),
            _ => anyhow::bail!("Monitor source changed"),
        }
    }
}

fn level_wire(level: Option<f32>) -> anyhow::Result<f32> {
    let Some(value) = level else { return Ok(0.0) };
    let wire = (mix::send_db_to_wire(value)? * SEND_INTERVALS).round() / SEND_INTERVALS;
    anyhow::ensure!(db(wire)? == level, "Unsupported monitor level");
    Ok(wire)
}

pub(super) fn pan_wire(value: f32) -> anyhow::Result<f32> {
    let wire = mix::pan_to_wire(mix::nearest_pan(value)?)?;
    anyhow::ensure!(mix::wire_to_pan(wire)? == value, "Unsupported monitor pan");
    Ok(wire)
}

fn preset_row(member: Member, route: String, saved: Option<&Send>) -> anyhow::Result<Row> {
    let before = &member.before;
    anyhow::ensure!(
        before.tap.as_deref() != Some(TAP_LABELS[mix::TAP_MAX as usize])
            && before.tap.is_some()
            && before.subgroup.is_some()
            && level_wire(before.level_db)? == before.normalized,
        "Unsupported monitor path on {}",
        member.key
    );
    before.pan.map(pan_wire).transpose()?;
    let mut after = before.clone();
    if let Some(send) = saved {
        anyhow::ensure!(
            send.key == member.key
                && send.route == route
                && send.level_members == member.level_scope()
                && send.tap == before.tap
                && send.subgroup == before.subgroup
                && send.pan.is_some() == before.pan.is_some(),
            "Routing, tap or link changed on {}",
            member.key
        );
        after.normalized = level_wire(send.level_db)?;
        after.level_db = send.level_db;
        send.pan.map(pan_wire).transpose()?;
        after.pan = send.pan;
    }
    Ok(Row {
        key: member.key,
        level_members: member.level_members,
        name: member.name,
        muted: member.muted,
        source: after.clone(),
        before: member.before,
        after,
        quantized: false,
        omissions: vec![],
        route: Some(route),
        identity: member.identity,
    })
}

impl XAirDriver {
    pub(super) async fn preset_rows(
        &self,
        session: &OscSession,
        saved: Option<&Preset>,
        destination: &Endpoint,
        keys: &[String],
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Vec<Row>> {
        if let Some(preset) = saved {
            anyhow::ensure!(
                preset.stereo == destination.stereo && preset.width == destination.members.len(),
                "Monitor layout changed"
            );
        }
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            self.copy_ready(generation, check)?;
            let send = saved
                .map(|p| {
                    p.rows
                        .iter()
                        .find(|s| &s.key == key)
                        .ok_or_else(|| anyhow::anyhow!("Missing preset channel {key}"))
                })
                .transpose()?;
            let (member, _, route) = self.monitor_sample(session, destination, key).await?;
            rows.push(preset_row(member, route, send)?);
        }
        // A missing or contradictory link is a blocker, never an omitted
        // channel. During dispatch keys contain the complete current pair.
        for row in &rows {
            for key in &row.level_members {
                anyhow::ensure!(
                    rows.iter().any(|peer| &peer.key == key
                        && peer.level_members == row.level_members
                        && peer.before.normalized == row.before.normalized
                        && peer.after.normalized == row.after.normalized),
                    "Linked preset contributions disagree"
                );
            }
        }
        self.copy_ready(generation, check)?;
        Ok(rows)
    }
}
