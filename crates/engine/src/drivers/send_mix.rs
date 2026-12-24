//! Copies between mixes, and pre/post for a whole mix, for providers whose
//! sends are plain settings with a switch of their own. The mix stays open:
//! a send that ends off goes off first, and one that ends on goes on last.
use super::*;
use anyhow::{anyhow, ensure, Result};
use futures::future::try_join_all;
use openfader_core::{
    mix_copy::{
        Capabilities, Check, Contribution, CopyProgress, Endpoint, Plan, Progress, Readback, Row,
        Selection, SendParts,
    },
    send_tap_batch as taps,
};
use std::time::Instant;

mod groups;
mod presets;
mod target;
pub(super) use groups::{group_capabilities, group_capture, group_move};
pub(super) use target::{review_target, target_capabilities, target_grid};

/// Channels that are read at the same time. The session limits how many of
/// their reads are under way, by what the network and the mixer carry.
const AT_ONCE: usize = 16;
/// How often a setting is sent before the mixer counts as not taking it.
const TRIES: usize = 3;

/// What the provider knows about its sends.
pub(super) struct Sends {
    /// For each mix that can take part.
    pub parts: Vec<SendParts>,
    /// In dB. The lowest one is off.
    pub level: [f32; 2],
    /// Every level above off, from the lowest up. Empty where any level goes.
    pub steps: Vec<f32>,
    pub pan: [f32; 2],
    /// A native tap that follows a group instead of the fader.
    pub group_tap: u16,
    /// The channels that can play different sources, by their family.
    pub sourced: &'static [&'static str],
    /// Marks saved mixes of this provider.
    pub layout: &'static str,
}

/// One setting on the way to its new value. Several settings can carry it, on
/// linked inputs and in linked mixes.
struct Step {
    owner: (String, String),
    targets: Vec<(StripId, String, String)>,
    before: ParamValue,
    after: ParamValue,
    /// How it is reported.
    shown: f32,
}

fn strip<D: DynDriver + ?Sized>(drv: &D, key: &str) -> Result<StripId> {
    let index = openfader_core::strip_index_for_key(&drv.topology(), key)
        .ok_or_else(|| anyhow!("Unknown channel {key}"))?;
    Ok(StripId(u16::try_from(index)?))
}

fn keys<D: DynDriver + ?Sized>(drv: &D, strips: &[StripId]) -> Result<Vec<String>> {
    let topology = drv.topology();
    let key = |strip: &StripId| {
        openfader_core::strip_key_for_index(&topology, usize::from(strip.0))
            .ok_or_else(|| anyhow!("Unknown linked channel"))
    };
    strips.iter().map(key).collect()
}

fn agrees<D: DynDriver + ?Sized>(
    drv: &D,
    field: &str,
    read: &ParamValue,
    wanted: &ParamValue,
) -> bool {
    drv.param_readback_equivalent(field, read, wanted)
        .unwrap_or_else(|| match (read, wanted) {
            (ParamValue::Float(a), ParamValue::Float(b)) => (a - b).abs() <= 2e-3,
            _ => read == wanted,
        })
}

fn unread(what: &str, name: &str) -> anyhow::Error {
    anyhow!("Could not read the {what} of {name}. Nothing was changed.")
}

async fn number<D: DynDriver + ?Sized>(
    drv: &D,
    strip: StripId,
    field: &str,
    what: &str,
    name: &str,
) -> Result<f32> {
    match drv.get_param(strip, field).await {
        Ok(ParamValue::Float(value)) if value.is_finite() => Ok(value),
        _ => Err(unread(what, name)),
    }
}

async fn switch<D: DynDriver + ?Sized>(
    drv: &D,
    strip: StripId,
    field: &str,
    what: &str,
    name: &str,
) -> Result<bool> {
    match drv.get_param(strip, field).await {
        Ok(ParamValue::Bool(value)) => Ok(value),
        _ => Err(unread(what, name)),
    }
}

/// The inputs that move together, the leading one first. Empty for one alone.
async fn linked<D: DynDriver + ?Sized>(
    drv: &D,
    strip: StripId,
    field: &str,
    name: &str,
) -> Result<Vec<String>> {
    let members = drv.control_members(strip, field).await;
    let members = members.map_err(|_| unread("stereo link", name))?;
    if members.len() < 2 {
        return Ok(Vec::new());
    }
    keys(drv, &members)
}

async fn endpoint<D: DynDriver + ?Sized>(drv: &D, sends: &Sends, key: &str) -> Result<Endpoint> {
    let parts = parts(sends, key)?;
    let bus = strip(drv, key)?;
    let members = linked(drv, bus, "fader", key).await?;
    let slot = openfader_core::access::send_field(&parts.level).map(|(_, slot, _)| slot);
    let stereo = slot
        .and_then(|slot| drv.send_destination(slot))
        .is_some_and(|to| to.stereo);
    Ok(Endpoint {
        key: key.into(),
        stereo: stereo || members.len() > 1,
        members: if members.is_empty() {
            vec![key.into()]
        } else {
            members
        },
        muted: None,
        identity: serde_json::Value::Null,
    })
}

fn parts<'a>(sends: &'a Sends, key: &str) -> Result<&'a SendParts> {
    let mut found = sends.parts.iter().filter(|parts| parts.key == key);
    found.next().ok_or_else(|| anyhow!("Unknown mix {key}"))
}

fn tap_label<D: DynDriver + ?Sized>(drv: &D, field: &str, value: f32) -> Option<&'static str> {
    let rows = drv.param_presentations().iter();
    let mut choices = rows
        .filter(|row| row.id == field)
        .flat_map(|row| row.choices);
    choices
        .find(|choice| choice.value == value)
        .map(|choice| choice.label)
}

fn tap_choice<D: DynDriver + ?Sized>(drv: &D, field: &str, label: &str) -> Option<f32> {
    let rows = drv.param_presentations().iter();
    let mut choices = rows
        .filter(|row| row.id == field)
        .flat_map(|row| row.choices);
    choices
        .find(|choice| choice.label == label)
        .map(|choice| choice.value)
}

/// How far a level can be from its step. The mixer tells it with a tiny error.
const ON_STEP: f32 = 0.01;

/// Give a level the exact value of its step, on a mixer that has steps.
fn on_step<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    seen: &mut Contribution,
    name: &str,
) -> Result<()> {
    if let (Some(db), false) = (seen.level_db, sends.steps.is_empty()) {
        let near = sends.steps.iter().find(|at| (*at - db).abs() < ON_STEP);
        let exact = *near.ok_or_else(|| unread("send level", name))?;
        seen.level_db = Some(exact);
        seen.normalized = drv.send_level_position(exact)?;
    }
    Ok(())
}

/// How one channel feeds a mix, and whether both sides of a stereo mix agree.
async fn contribution<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    mix: &Endpoint,
    ch: StripId,
    name: &str,
) -> Result<(Contribution, bool)> {
    let lead = parts(sends, &mix.members[0])?;
    let side = |key: &str| {
        let parts = parts(sends, key);
        async move {
            let parts = parts?;
            let on = async {
                match &parts.on {
                    Some(field) => switch(drv, ch, field, "send switch", name).await.map(Some),
                    None => Ok(None),
                }
            };
            tokio::try_join!(number(drv, ch, &parts.level, "send level", name), on)
        }
    };
    let pan = async {
        match &lead.pan {
            Some(field) if mix.stereo => number(drv, ch, field, "send pan", name).await.map(Some),
            _ => Ok(None),
        }
    };
    let tap = async {
        match &lead.tap {
            Some(field) => number(drv, ch, field, "pre/post setting", name)
                .await
                .map(Some),
            None => Ok(None),
        }
    };
    let mut rest = Vec::new();
    for key in &mix.members[1..] {
        rest.push(side(key));
    }
    let ((level, on), others, pan, tap) =
        tokio::try_join!(side(&mix.members[0]), try_join_all(rest), pan, tap)?;
    let mut same = true;
    for (other, other_on) in others {
        let levels = (ParamValue::Float(other), ParamValue::Float(level));
        same &= other_on == on && agrees(drv, &lead.level, &levels.0, &levels.1);
    }
    let (tap, tap_value) = match (tap, &lead.tap) {
        (Some(value), Some(field)) => {
            let label = tap_label(drv, field, value);
            let label = label.ok_or_else(|| unread("pre/post setting", name))?;
            (Some(label.to_owned()), Some(value as u16))
        }
        _ => (None, None),
    };
    let off = level <= sends.level[0];
    let normalized = if off {
        0.
    } else {
        drv.send_level_position(level)?
    };
    let shown = Contribution {
        level_db: (!off).then_some(level),
        pan,
        tap,
        tap_value,
        on,
        subgroup: None,
        normalized,
    };
    Ok((shown, same))
}

async fn channel_name<D: DynDriver + ?Sized>(drv: &D, ch: StripId, key: &str) -> Result<String> {
    match drv.get_param(ch, "name").await {
        Ok(ParamValue::Text(name)) => Ok(name),
        _ => Err(unread("name", key)),
    }
}

/// A name for a message, also where the channel has none.
fn called<'a>(name: &'a str, key: &'a str) -> &'a str {
    if name.trim().is_empty() {
        key
    } else {
        name
    }
}

/// Take a value over, unless it already is the same step.
fn take<D: DynDriver + ?Sized>(
    drv: &D,
    field: &str,
    from: Option<f32>,
    to: &mut Option<f32>,
) -> bool {
    let same = match (from, *to) {
        (Some(a), Some(b)) => agrees(drv, field, &ParamValue::Float(b), &ParamValue::Float(a)),
        (a, b) => a == b,
    };
    if !same {
        *to = from;
    }
    !same
}

async fn copy_row<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    source: &Endpoint,
    destination: &Endpoint,
    key: &str,
) -> Result<Row> {
    let ch = strip(drv, key)?;
    let lead = parts(sends, &destination.members[0])?;
    let name = channel_name(drv, ch, key).await?;
    let who = called(&name, key);
    let ((from, from_same), (before, before_same), muted, level_members) = tokio::try_join!(
        contribution(drv, sends, source, ch, who),
        contribution(drv, sends, destination, ch, who),
        switch(drv, ch, "mute", "mute", who),
        linked(drv, ch, &lead.level, who),
    )?;
    let mut after = before.clone();
    let mut omissions = Vec::new();
    if !from_same || !before_same {
        omissions.push("The two sides differ");
    } else {
        if take(drv, &lead.level, from.level_db, &mut after.level_db) {
            after.normalized = from.normalized;
        }
        after.on = from.on;
        if from.tap_value != before.tap_value {
            if lead
                .tap_with
                .iter()
                .all(|key| destination.members.contains(key))
            {
                after.tap = from.tap.clone();
                after.tap_value = from.tap_value;
            } else {
                omissions.push("Pre/post is shared with another mix");
            }
        }
        if source.stereo && destination.stereo {
            if let Some(field) = &lead.pan {
                take(drv, field, from.pan, &mut after.pan);
            }
        } else if source.stereo != destination.stereo {
            omissions.push("Pan needs two stereo mixes");
        }
    }
    Ok(Row {
        key: key.into(),
        level_members,
        name,
        muted,
        source: from,
        before,
        after,
        quantized: false,
        omissions,
        route: None,
        identity: serde_json::Value::Null,
    })
}

/// Linked inputs share level, switch and tap, so both change or none does.
fn pair_rows(rows: &mut [Row]) {
    let reason = |row: &Row, rows: &[Row]| -> Option<&'static str> {
        let peers = row.level_members.iter().filter(|key| **key != row.key);
        for key in peers {
            let Some(peer) = rows.iter().find(|peer| peer.key == *key) else {
                return Some("Select both linked inputs");
            };
            let differs = |a: &Contribution, b: &Contribution| {
                a.level_db != b.level_db || a.on != b.on || a.tap_value != b.tap_value
            };
            if peer.level_members != row.level_members {
                return Some("Input links changed");
            }
            if differs(&peer.before, &row.before) || differs(&peer.after, &row.after) {
                return Some("Linked input levels differ");
            }
        }
        None
    };
    let reasons: Vec<_> = rows.iter().map(|row| reason(row, rows)).collect();
    for (row, reason) in rows.iter_mut().zip(reasons) {
        if let Some(reason) = reason {
            row.level_members.clear();
            row.after = row.before.clone();
            row.omissions.insert(0, reason);
        }
    }
}

fn input_keys<D: DynDriver + ?Sized>(drv: &D) -> Vec<String> {
    let topology = drv.topology();
    let inputs = topology
        .iter()
        .filter(|family| matches!(family.kind, StripKind::In | StripKind::Ret));
    inputs
        .flat_map(|family| family.first..family.end())
        .filter_map(|index| openfader_core::strip_key_for_index(&topology, index))
        .collect()
}

pub(super) fn copy_capabilities<D: DynDriver + ?Sized>(drv: &D, sends: Sends) -> Capabilities {
    let mixes: Vec<String> = sends.parts.iter().map(|parts| parts.key.clone()).collect();
    Capabilities {
        sources: mixes.clone(),
        destinations: mixes,
        strips: input_keys(drv),
        min_db: sends.level[0],
        max_db: sends.level[1],
        off_db: sends.level[0],
        destination_mute: false,
        pan_range: Some(sends.pan),
        live: true,
        parts: sends.parts,
        preset_layout: Some(sends.layout),
    }
}

pub(super) async fn copy_preview<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    check: Check<'_>,
) -> Result<Plan> {
    check()?;
    let Some(from) = selection.source.live_key() else {
        return presets::plan(drv, sends, selection, check).await;
    };
    let (source, destination) = tokio::try_join!(
        endpoint(drv, sends, from),
        endpoint(drv, sends, &selection.destination)
    )?;
    ensure!(
        !source
            .members
            .iter()
            .any(|key| destination.members.contains(key)),
        "Choose different mixes"
    );
    let mut rows = Vec::with_capacity(selection.strips.len());
    for some in selection.strips.chunks(AT_ONCE) {
        let reads: Vec<_> = some
            .iter()
            .map(|key| copy_row(drv, sends, &source, &destination, key))
            .collect();
        rows.extend(try_join_all(reads).await?);
        check()?;
    }
    pair_rows(&mut rows);
    Ok(Plan {
        source: Some(source),
        destination,
        rows,
        generation: 0,
    })
}

/// The step that brings one part of a row to its new value.
fn step<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    destination: &Endpoint,
    row: &Row,
    leaf: &str,
) -> Result<Step> {
    let missing = || anyhow!("Missing send {leaf} on {}", row.key);
    let level = |value: &Contribution| ParamValue::Float(value.level_db.unwrap_or(sends.level[0]));
    let float = |value: Option<f32>| value.map(ParamValue::Float).ok_or_else(missing);
    let value = |value: &Contribution| match leaf {
        "level" => Ok(level(value)),
        "on" => value.on.map(ParamValue::Bool).ok_or_else(missing),
        "pan" => float(value.pan),
        _ => float(value.tap_value.map(f32::from)),
    };
    // Both sides of a stereo mix have a level and a switch of their own. The
    // rest belongs to the pair.
    let own = matches!(leaf, "level" | "on");
    let sides = if own {
        &destination.members[..]
    } else {
        &destination.members[..1]
    };
    let alone = std::slice::from_ref(&row.key);
    let inputs = if leaf == "pan" {
        alone
    } else {
        row.level_scope()
    };
    let mut targets = Vec::new();
    for input in inputs {
        for side in sides {
            let field = parts(sends, side)?.field(leaf).ok_or_else(missing)?;
            targets.push((strip(drv, input)?, input.clone(), field.to_owned()));
        }
    }
    let after = value(&row.after)?;
    let shown = match &after {
        ParamValue::Float(value) => *value,
        ParamValue::Bool(on) => f32::from(u8::from(*on)),
        ParamValue::Text(_) => return Err(missing()),
    };
    let (_, key, field) = targets.first().ok_or_else(missing)?;
    Ok(Step {
        owner: (key.clone(), field.clone()),
        before: value(&row.before)?,
        after,
        shown,
        targets,
    })
}

/// Nothing gets louder on the way than it is before or after.
fn copy_steps<D: DynDriver + ?Sized>(drv: &D, sends: &Sends, plan: &Plan) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    let to = &plan.destination;
    let leads = || {
        plan.rows
            .iter()
            .filter(|row| row.level_scope()[0] == row.key)
    };
    let switched = |on: bool| leads().filter(move |r| r.changed("on") && r.after.on == Some(on));
    for row in switched(false) {
        steps.push(step(drv, sends, to, row, "on")?);
    }
    for row in leads() {
        let louder = row.after.normalized > row.before.normalized;
        if row.changed("level") && !louder {
            steps.push(step(drv, sends, to, row, "level")?);
        }
        if row.changed("tap") {
            steps.push(step(drv, sends, to, row, "tap")?);
        }
        for input in plan
            .rows
            .iter()
            .filter(|r| row.level_scope().contains(&r.key))
        {
            if input.changed("pan") {
                steps.push(step(drv, sends, to, input, "pan")?);
            }
        }
        if row.changed("level") && louder {
            steps.push(step(drv, sends, to, row, "level")?);
        }
    }
    for row in switched(true) {
        steps.push(step(drv, sends, to, row, "on")?);
    }
    Ok(steps)
}

/// Bring every setting of a step to its value. What somebody changes on the
/// mixer meanwhile is left alone and ends the operation.
async fn run<D: DynDriver + ?Sized>(
    drv: &D,
    step: Step,
    check: Check<'_>,
    progress: &mut Progress,
) -> Result<()> {
    let mut readbacks = Vec::with_capacity(step.targets.len());
    check()?;
    progress.attempted += 1;
    progress.pending = Some(step.owner);
    for (ch, key, field) in step.targets {
        let mut tries = 0;
        loop {
            let started = Instant::now();
            let read = drv.get_param(ch, &field).await?;
            if agrees(drv, &field, &read, &step.after) {
                readbacks.push(Readback {
                    key,
                    field,
                    value: step.shown,
                    started,
                });
                break;
            }
            ensure!(
                agrees(drv, &field, &read, &step.before),
                "{key} was changed on the mixer meanwhile. Check the mix."
            );
            ensure!(
                tries < TRIES,
                "The mixer did not take a send of {key}. Check the mix."
            );
            tries += 1;
            check()?;
            drv.set_param(ch, &field, step.after.clone()).await?;
        }
    }
    progress.readbacks.extend(readbacks);
    progress.confirmed += 1;
    progress.pending = None;
    Ok(())
}

pub(super) async fn copy_apply<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    plan: &Plan,
    check: Check<'_>,
    progress: &mut CopyProgress,
) -> Result<()> {
    ensure!(
        copy_preview(drv, sends, selection, check).await? == *plan,
        "The mix changed since the preview. Nothing was changed."
    );
    for step in copy_steps(drv, sends, plan)? {
        run(drv, step, check, &mut progress.sends).await?;
    }
    let now = copy_preview(drv, sends, selection, check).await;
    let done = now.is_ok_and(|now| {
        now.source == plan.source
            && now.destination == plan.destination
            && now.rows.iter().all(|row| row.changes() == 0)
    });
    ensure!(done, "The mix changed during the copy. Check the mix.");
    Ok(())
}

pub(super) fn tap_capabilities<D: DynDriver + ?Sized>(
    drv: &D,
    sends: Sends,
) -> Option<taps::Capabilities> {
    let destinations = sends.parts.into_iter().filter_map(|parts| {
        let field = parts.tap?;
        let rows = drv
            .param_presentations()
            .iter()
            .filter(|row| row.id == field);
        let choices = rows
            .flat_map(|row| row.choices)
            .map(|choice| taps::Choice {
                value: choice.value as u16,
                label: choice.label.into(),
            })
            .filter(|choice| choice.value != sends.group_tap)
            .collect();
        Some(taps::Destination {
            key: parts.key,
            field,
            choices,
            also: parts.tap_with,
        })
    });
    let destinations: Vec<_> = destinations.collect();
    (!destinations.is_empty()).then(|| taps::Capabilities {
        destinations,
        strips: input_keys(drv),
        destination_mute: false,
        live: true,
    })
}

async fn tap_row<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    destination: &Endpoint,
    key: &str,
) -> Result<taps::Row> {
    let ch = strip(drv, key)?;
    let name = channel_name(drv, ch, key).await?;
    let who = called(&name, key);
    let lead = parts(sends, &destination.members[0])?;
    let ((before, _), muted, members) = tokio::try_join!(
        contribution(drv, sends, destination, ch, who),
        switch(drv, ch, "mute", "mute", who),
        linked(drv, ch, &lead.level, who),
    )?;
    let tap = before.tap_value;
    let tap = tap.ok_or_else(|| unread("pre/post setting", who))?;
    Ok(taps::Row {
        key: key.into(),
        members: if members.is_empty() {
            vec![key.into()]
        } else {
            members
        },
        name,
        muted,
        before,
        tap,
        blocked: (tap == sends.group_tap).then_some("Subgroup"),
        identity: serde_json::Value::Null,
    })
}

async fn tap_plan<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &taps::Selection,
    check: Check<'_>,
) -> Result<taps::Plan> {
    check()?;
    let destination = endpoint(drv, sends, &selection.destination).await?;
    let mut rows: Vec<taps::Row> = Vec::with_capacity(selection.strips.len());
    for some in selection.strips.chunks(AT_ONCE) {
        let reads: Vec<_> = some
            .iter()
            .map(|key| tap_row(drv, sends, &destination, key))
            .collect();
        rows.extend(try_join_all(reads).await?);
        check()?;
    }
    for row in &rows {
        for key in &row.members {
            let peer = rows.iter().find(|peer| peer.key == *key);
            let peer = peer.ok_or_else(|| anyhow!("Select both linked inputs"))?;
            ensure!(
                peer.tap == row.tap && peer.members == row.members,
                "Linked send settings differ"
            );
        }
    }
    Ok(taps::Plan {
        destination,
        tap: selection.tap,
        rows,
        generation: 0,
    })
}

pub(super) async fn tap_preview<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &taps::Selection,
    check: Check<'_>,
) -> Result<taps::Review> {
    Ok(taps::Review {
        plan: tap_plan(drv, sends, selection, check).await?,
        // Everything is read again before the first change.
        unchanged: Box::new(|| Ok(())),
    })
}

pub(super) async fn tap_apply<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &taps::Selection,
    plan: &taps::Plan,
    check: Check<'_>,
    progress: &mut CopyProgress,
) -> Result<()> {
    ensure!(
        tap_plan(drv, sends, selection, check).await? == *plan,
        "The mix changed since the review. Nothing was changed."
    );
    let lead = parts(sends, &plan.destination.members[0])?;
    let field = lead.tap.as_ref();
    let field = field.ok_or_else(|| anyhow!("Pre/post is not available here"))?;
    let after = f32::from(plan.tap);
    for row in plan.writes() {
        let mut targets = Vec::with_capacity(row.members.len());
        for key in &row.members {
            targets.push((strip(drv, key)?, key.clone(), field.clone()));
        }
        let step = Step {
            owner: (row.key.clone(), field.clone()),
            targets,
            before: ParamValue::Float(f32::from(row.tap)),
            after: ParamValue::Float(after),
            shown: after,
        };
        run(drv, step, check, &mut progress.sends).await?;
    }
    let now = tap_plan(drv, sends, selection, check).await;
    let done = now.is_ok_and(|now| {
        now.destination == plan.destination && now.rows.iter().all(|row| !row.changes(plan.tap))
    });
    ensure!(done, "The mix changed meanwhile. Check the mix.");
    Ok(())
}
