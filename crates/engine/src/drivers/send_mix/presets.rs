//! Whole mixes that are saved and brought back later. A saved mix belongs to
//! the sources and stereo links it was made with. Where those differ, nothing
//! is changed.
use super::*;
use openfader_core::mix_copy::{preset::Send, Preset, Source};

/// What a channel plays, or that it is a return with a fixed source.
async fn route<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    ch: StripId,
    name: &str,
) -> Result<String> {
    let index = usize::from(ch.0);
    let topology = drv.topology();
    let family = topology.iter().find(|family| family.contains(index));
    if !family.is_some_and(|family| sends.sourced.contains(&family.key)) {
        return Ok("Return".into());
    }
    match drv.get_param(ch, "source").await {
        Ok(ParamValue::Text(source)) if !source.trim().is_empty() => Ok(source),
        _ => Err(unread("source", name)),
    }
}

fn same<D: DynDriver + ?Sized>(drv: &D, field: &str, a: Option<f32>, b: Option<f32>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => agrees(drv, field, &ParamValue::Float(a), &ParamValue::Float(b)),
        (a, b) => a == b,
    }
}

/// The settings of a send as they were saved.
fn restored<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    destination: &Endpoint,
    before: &mut Contribution,
    saved: &Send,
    who: &str,
) -> Result<Contribution> {
    let lead = parts(sends, &destination.members[0])?;
    ensure!(
        saved.on.is_some() == before.on.is_some()
            && saved.pan.is_some() == before.pan.is_some()
            && saved.tap.is_some() == before.tap.is_some()
            && saved.subgroup == before.subgroup,
        "The preset does not fit {who}"
    );
    let mut after = before.clone();
    after.on = saved.on;
    after.pan = saved.pan;
    after.level_db = saved.level_db;
    after.normalized = match saved.level_db {
        Some(db) => {
            ensure!(
                sends.steps.is_empty() || sends.steps.contains(&db),
                "The mixer does not have the saved level of {who}"
            );
            drv.send_level_position(db)?
        }
        None => 0.,
    };
    if saved.tap != before.tap {
        ensure!(
            lead.tap_with
                .iter()
                .all(|key| destination.members.contains(key)),
            "Pre/post of {who} differs from the preset, and another mix shares it"
        );
        let field = lead.tap.as_deref();
        let value = field
            .zip(saved.tap.as_deref())
            .and_then(|(field, label)| tap_choice(drv, field, label));
        after.tap_value =
            Some(value.ok_or_else(|| anyhow!("The preset does not fit {who}"))? as u16);
        after.tap.clone_from(&saved.tap);
    }
    // The same setting can come back from the mixer with a tiny error.
    if same(drv, &lead.level, before.level_db, after.level_db) {
        before.level_db = after.level_db;
        before.normalized = after.normalized;
    }
    if let Some(field) = &lead.pan {
        if same(drv, field, before.pan, after.pan) {
            before.pan = after.pan;
        }
    }
    Ok(after)
}

async fn row<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    preset: Option<&Preset>,
    destination: &Endpoint,
    key: &str,
) -> Result<Row> {
    let ch = strip(drv, key)?;
    let name = channel_name(drv, ch, key).await?;
    let who = called(&name, key);
    let lead = parts(sends, &destination.members[0])?;
    let ((mut before, agree), muted, level_members, route) = tokio::try_join!(
        contribution(drv, sends, destination, ch, who),
        switch(drv, ch, "mute", "mute", who),
        linked(drv, ch, &lead.level, who),
        route(drv, sends, ch, who),
    )?;
    ensure!(agree, "The two sides of {who} differ in this mix");
    on_step(drv, sends, &mut before, who)?;
    let after = match preset {
        None => before.clone(),
        Some(preset) => {
            let saved = preset.rows.iter().find(|saved| saved.key == key);
            let saved = saved.ok_or_else(|| anyhow!("The preset has no {who}"))?;
            ensure!(
                saved.route == route,
                "The source of {who} was {} in the preset and is {route} now",
                saved.route
            );
            let linked = saved.level_members.len() > 1;
            ensure!(
                linked != level_members.is_empty()
                    && (!linked || saved.level_members == level_members),
                "The stereo link of {who} differs from the preset"
            );
            restored(drv, sends, destination, &mut before, saved, who)?
        }
    };
    Ok(Row {
        key: key.into(),
        level_members,
        name,
        muted,
        source: after.clone(),
        before,
        after,
        quantized: false,
        omissions: Vec::new(),
        route: Some(route),
        identity: serde_json::Value::Null,
    })
}

pub(super) async fn plan<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    check: Check<'_>,
) -> Result<Plan> {
    let preset = match &selection.source {
        Source::Capture => None,
        Source::Saved(preset) => Some(preset),
        Source::Live(_) => anyhow::bail!("Choose a saved mix"),
    };
    let destination = endpoint(drv, sends, &selection.destination).await?;
    if let Some(preset) = preset {
        ensure!(
            preset.stereo == destination.stereo && preset.width == destination.members.len(),
            "The mix is no longer mono or stereo as in the preset"
        );
    }
    let mut rows: Vec<Row> = Vec::with_capacity(selection.strips.len());
    for some in selection.strips.chunks(AT_ONCE) {
        let reads: Vec<_> = some
            .iter()
            .map(|key| row(drv, sends, preset, &destination, key))
            .collect();
        rows.extend(try_join_all(reads).await?);
        check()?;
    }
    for row in &rows {
        for key in &row.level_members {
            let peer = rows.iter().find(|peer| peer.key == *key);
            let shares = |a: &Contribution, b: &Contribution| {
                a.level_db == b.level_db && a.on == b.on && a.tap_value == b.tap_value
            };
            ensure!(
                peer.is_some_and(|peer| peer.level_members == row.level_members
                    && shares(&peer.before, &row.before)
                    && shares(&peer.after, &row.after)),
                "Linked input levels differ"
            );
        }
    }
    Ok(Plan {
        source: None,
        destination,
        rows,
        generation: 0,
    })
}
