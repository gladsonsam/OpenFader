//! Levels and thresholds of several inputs together, for providers whose
//! channels are plain settings. Everything is read again right before it is
//! written, and what somebody changes on the mixer meanwhile ends the change.
use super::*;
use anyhow::{ensure, Context, Result};
use futures::stream::{StreamExt, TryStreamExt};
use openfader_core::{
    input_processors::RecallCheck,
    layer_action::Number,
    local_group::{Action, Capture, Member, Move, Profile, Progress},
    mix_copy::Check,
    strip_key_for_index,
};
use serde_json::Value;
use std::{collections::BTreeSet, time::Instant};

pub(super) mod draft;
pub(super) mod steps;

/// Inputs that are read at the same time. The session limits how many of their
/// reads are under way, by what the network and the mixer carry.
const AT_ONCE: usize = 16;
/// How often a setting is sent before the mixer counts as not taking it.
const TRIES: usize = 3;
/// No group goes lower than this, so that no input falls silent on the way.
const LOWEST_DB: f32 = -90.;
/// The largest changes that are offered, in tenths of a dB.
const CHANGES: [i32; 4] = [5, 10, 30, 60];
/// In dB. Nearer levels count as the same where the steps are not known.
const SAME_DB: f32 = 0.05;

/// What a provider adds to its plain settings.
#[async_trait::async_trait]
pub(super) trait GroupedInputs: DynDriver {
    /// The channels that can play different sources, by their family.
    fn sourced(&self) -> &'static [&'static str];
    /// The equal steps of the whole fader travel, where they are known.
    fn level_steps(&self) -> Option<u16>;
    /// The steps of a mix draft, where the fader itself has none.
    fn draft_steps(&self) -> Option<u16> {
        self.level_steps()
    }
    /// The level at a position above the lowest one.
    fn level_db(&self, position: f32) -> Result<f32>;
    fn level_position(&self, db: f32) -> Result<f32>;
    /// Whether a DCA or mute group also acts on this input.
    async fn grouped(&self, strip: StripId) -> Result<bool>;
    /// What decides how loud the source of an input is, in a few characters
    /// that are the same on every connection.
    async fn source_witness(&self, _strip: StripId) -> Result<String> {
        anyhow::bail!("Could not read a source")
    }
    /// Whether nothing told of a change in a block since it was read.
    fn block_unchanged(&self, reviewed: &Value) -> Result<()>;
    /// Write one setting of a reviewed block and read all of it back. `admit`
    /// is asked right before the write leaves.
    async fn change_block(
        &self,
        strip: StripId,
        write: (&str, ParamValue),
        reviewed: &Value,
        check: RecallCheck<'_>,
        admit: RecallCheck<'_>,
    ) -> Result<Value>;
}

/// One input as the mixer has it.
#[derive(Clone)]
struct Seen {
    name: String,
    source: String,
    fader: f32,
    muted: bool,
    main: bool,
    grouped: bool,
}

async fn text<D: GroupedInputs>(drv: &D, strip: StripId, field: &str) -> Result<String> {
    match drv.get_param(strip, field).await? {
        ParamValue::Text(value) => Ok(value),
        _ => anyhow::bail!("Could not read an input"),
    }
}

/// What a channel plays, or that it is a return with a fixed source.
pub(super) async fn source_name<D: DynDriver + ?Sized>(
    drv: &D,
    sourced: &[&str],
    strip: StripId,
) -> Result<String> {
    let topology = drv.topology();
    let family = topology
        .iter()
        .find(|family| family.contains(usize::from(strip.0)));
    if !family.is_some_and(|family| sourced.contains(&family.key)) {
        return Ok("Return".into());
    }
    match drv.get_param(strip, "source").await? {
        ParamValue::Text(source) if !source.trim().is_empty() => Ok(source),
        _ => anyhow::bail!("Could not read a source"),
    }
}

async fn flag<D: GroupedInputs>(drv: &D, strip: StripId, field: &str) -> Result<bool> {
    match drv.get_param(strip, field).await? {
        ParamValue::Bool(value) => Ok(value),
        _ => anyhow::bail!("Could not read an input"),
    }
}

async fn level<D: GroupedInputs>(drv: &D, strip: StripId) -> Result<f32> {
    match drv.get_param(strip, "fader").await? {
        ParamValue::Float(value) => {
            openfader_core::validate_fader(value)?;
            Ok(value)
        }
        _ => anyhow::bail!("Could not read an input"),
    }
}

async fn alone<D: GroupedInputs>(drv: &D, strip: StripId) -> Result<bool> {
    Ok(drv.control_members(strip, "fader").await? == [strip])
}

async fn look<D: GroupedInputs>(drv: &D, strip: StripId) -> Result<Seen> {
    let (alone, name, source, fader, muted, main, grouped) = tokio::try_join!(
        alone(drv, strip),
        text(drv, strip, "name"),
        text(drv, strip, "source"),
        level(drv, strip),
        flag(drv, strip, "mute"),
        flag(drv, strip, "lr_assign"),
        drv.grouped(strip),
    )?;
    ensure!(alone, "Select unlinked inputs");
    ensure!(main, "Input not assigned to main");
    Ok(Seen {
        name,
        source,
        fader,
        muted,
        main,
        grouped,
    })
}

async fn look_all<D: GroupedInputs>(drv: &D, strips: &[StripId]) -> Result<Vec<Seen>> {
    // Built first: a closure inside the stream breaks Send inference.
    let reads: Vec<_> = strips.iter().map(|&strip| look(drv, strip)).collect();
    futures::stream::iter(reads)
        .buffered(AT_ONCE)
        .try_collect()
        .await
}

/// Whether two positions are the same level on this mixer.
fn same_level<D: GroupedInputs>(drv: &D, a: f32, b: f32) -> bool {
    if a == b {
        return true;
    }
    match drv.level_steps() {
        Some(steps) => {
            let steps = f32::from(steps);
            (a * steps).round() == (b * steps).round()
        }
        None => match (drv.level_db(a), drv.level_db(b)) {
            (Ok(a), Ok(b)) => (a - b).abs() <= SAME_DB,
            _ => false,
        },
    }
}

fn same<D: GroupedInputs>(drv: &D, a: &Seen, b: &Seen) -> bool {
    a.name == b.name
        && a.source == b.source
        && a.muted == b.muted
        && a.main == b.main
        && a.grouped == b.grouped
        && same_level(drv, a.fader, b.fader)
}

fn all_same<D: GroupedInputs>(drv: &D, a: &[Seen], b: &[Seen]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(drv, a, b))
}

fn number<D: GroupedInputs>(drv: &D, value: f32) -> Result<Number> {
    let label = if value == 0. {
        "−∞ dB".to_owned()
    } else {
        // Adding zero takes the sign from a rounded -0.
        let db = (drv.level_db(value)? * 100.).round() / 100. + 0.;
        format!("{db:+.2} dB")
    };
    Ok(Number { value, label })
}

fn moved<D: GroupedInputs>(
    drv: &D,
    members: &[Member],
    offset_db: f64,
    to: impl Fn(f32) -> Result<f32>,
) -> Result<Move> {
    let level = |member: &Member| {
        if member.silent {
            Ok(member.fader.clone())
        } else {
            number(drv, to(member.fader.value)?)
        }
    };
    Ok(Move {
        offset_db,
        levels: members.iter().map(level).collect::<Result<_>>()?,
    })
}

/// On a fader with steps, only changes that every input can make exactly. The
/// law of these faders gives each step a whole number of dB / steps.
fn stepped_moves<D: GroupedInputs>(drv: &D, members: &[Member], steps: u16) -> Result<Vec<Move>> {
    let count = i32::from(steps);
    let scale = f32::from(steps);
    let units = |value: f32| -> Result<i32> { Ok((drv.level_db(value)? * scale).round() as i32) };
    let mut grid = BTreeMap::new();
    for index in 1..=steps {
        let value = f32::from(index) / scale;
        grid.insert(units(value)?, value);
    }
    let active = members.iter().filter(|member| !member.silent);
    let from: Vec<i32> = active
        .map(|member| units(member.fader.value))
        .collect::<Result<_>>()?;
    let Some(first) = from.first() else {
        return Ok(Vec::new());
    };
    let fits = |offset: &i32| from.iter().all(|at| grid.contains_key(&(at + offset)));
    let offsets: Vec<i32> = grid
        .keys()
        .map(|at| at - first)
        .filter(|offset| *offset != 0)
        .filter(fits)
        .collect();
    let mut choices = BTreeSet::new();
    for sign in [-1, 1] {
        for limit in CHANGES {
            let within = offsets
                .iter()
                .filter(|offset| offset.signum() == sign && offset.abs() * 10 <= limit * count);
            choices.extend(within.max_by_key(|offset| offset.abs()));
        }
    }
    let row = |offset: i32| {
        moved(
            drv,
            members,
            f64::from(offset) / f64::from(steps),
            |value| {
                let at = units(value)? + offset;
                grid.get(&at).copied().context("Level unavailable")
            },
        )
    };
    choices.into_iter().map(row).collect()
}

/// On a fader that takes any level, as far as every input has room.
fn free_moves<D: GroupedInputs>(drv: &D, members: &[Member]) -> Result<Vec<Move>> {
    let top = drv.level_db(1.)?;
    let active = members.iter().filter(|member| !member.silent);
    let from: Vec<f32> = active
        .map(|member| drv.level_db(member.fader.value))
        .collect::<Result<_>>()?;
    if from.is_empty() {
        return Ok(Vec::new());
    }
    // In tenths of a dB. A level comes back from the mixer with a tiny error.
    let tenths = |db: f32| (db * 10. + 0.01).floor() as i32;
    let room = |tenths: Option<i32>| tenths.unwrap_or(0).max(0);
    let up = room(from.iter().map(|db| tenths(top - db)).min());
    let down = room(from.iter().map(|db| tenths(db - LOWEST_DB)).min());
    let mut choices = BTreeSet::new();
    for limit in CHANGES {
        choices.extend([-limit.min(down), limit.min(up)]);
    }
    let up_or_down = |offset: &i32| (1..=up).contains(offset) || (1..=down).contains(&-offset);
    let row = |offset: i32| {
        moved(drv, members, f64::from(offset) / 10., |value| {
            let db = drv.level_db(value)? + offset as f32 / 10.;
            drv.level_position(db.min(top))
        })
    };
    choices.into_iter().filter(up_or_down).map(row).collect()
}

fn main_key<D: DynDriver + ?Sized>(drv: &D) -> Option<String> {
    let topology = drv.topology();
    let main = topology
        .iter()
        .find(|family| family.kind == StripKind::Main)?;
    strip_key_for_index(&topology, main.first)
}

pub(super) fn profile<D: DynDriver + ?Sized>(drv: &D) -> Option<Profile> {
    Some(Profile {
        destination: main_key(drv)?,
        max_members: 8,
    })
}

/// These inputs without the linked ones.
pub(super) async fn unlinked<D: GroupedInputs>(
    drv: &D,
    strips: &[StripId],
) -> Result<Vec<StripId>> {
    let reads: Vec<_> = strips.iter().map(|&strip| alone(drv, strip)).collect();
    let alone: Vec<bool> = futures::stream::iter(reads)
        .buffered(AT_ONCE)
        .try_collect()
        .await?;
    let rows = strips.iter().copied().zip(alone);
    Ok(rows.filter(|row| row.1).map(|row| row.0).collect())
}

/// The inputs whose levels can move together.
pub(super) async fn targets<D: GroupedInputs>(drv: &D, strips: &[StripId]) -> Result<Vec<StripId>> {
    let strips = unlinked(drv, strips).await?;
    let reads: Vec<_> = strips
        .iter()
        .map(|&strip| flag(drv, strip, "lr_assign"))
        .collect();
    let main: Vec<bool> = futures::stream::iter(reads)
        .buffered(AT_ONCE)
        .try_collect()
        .await?;
    let rows = strips.into_iter().zip(main);
    Ok(rows.filter(|row| row.1).map(|row| row.0).collect())
}

/// The levels and mutes of a group as they were shown.
pub(super) struct LevelReview<D> {
    drv: Arc<D>,
    strips: Vec<StripId>,
    now: Vec<Seen>,
    capture: Capture,
    /// The setting that was changed, for the way back.
    applied: Option<&'static str>,
}

pub(super) async fn review_levels<D: GroupedInputs>(
    drv: Arc<D>,
    strips: &[StripId],
    check: Check<'_>,
) -> Result<LevelReview<D>> {
    let limit = profile(&*drv).context("Input groups unavailable")?;
    ensure!(
        (2..=limit.max_members).contains(&strips.len()),
        "Invalid group size"
    );
    check()?;
    let now = look_all(&*drv, strips).await?;
    check()?;
    let topology = drv.topology();
    let mut members = Vec::with_capacity(strips.len());
    for (seen, strip) in now.iter().zip(strips) {
        members.push(Member {
            key: strip_key_for_index(&topology, usize::from(strip.0)).context("Unknown input")?,
            name: seen.name.clone(),
            source: seen.source.clone(),
            fader: number(&*drv, seen.fader)?,
            muted: seen.muted,
            silent: seen.fader == 0.,
        });
    }
    let moves = match drv.level_steps() {
        Some(steps) => stepped_moves(&*drv, &members, steps)?,
        None => free_moves(&*drv, &members)?,
    };
    // A group on the mixer can hold an input muted. Opening it again would
    // work against that group.
    let can_mute = now.iter().any(|seen| !seen.muted) && !now.iter().any(|seen| seen.grouped);
    Ok(LevelReview {
        drv,
        strips: strips.to_vec(),
        now,
        capture: Capture {
            members,
            moves,
            can_mute,
        },
        applied: None,
    })
}

/// Send one setting until the mixer shows it.
async fn put<D: GroupedInputs>(
    drv: &D,
    strip: StripId,
    field: &str,
    before: &Seen,
    after: &Seen,
    check: Check<'_>,
) -> Result<()> {
    for _ in 0..TRIES {
        check()?;
        let (arrived, waiting) = if field == "mute" {
            drv.set_param(strip, field, ParamValue::Bool(after.muted))
                .await?;
            let read = flag(drv, strip, field).await?;
            (read == after.muted, read == before.muted)
        } else {
            drv.set_param(strip, field, ParamValue::Float(after.fader))
                .await?;
            let read = level(drv, strip).await?;
            (
                same_level(drv, read, after.fader),
                same_level(drv, read, before.fader),
            )
        };
        if arrived {
            return Ok(());
        }
        ensure!(waiting, "An input was changed on the mixer meanwhile");
    }
    anyhow::bail!("The mixer did not take the change")
}

impl<D: GroupedInputs> LevelReview<D> {
    /// The changed setting, and every input as it is afterwards.
    fn plan(&self, action: Action<'_>) -> Result<(&'static str, Vec<Member>)> {
        let mut members = self.capture.members.clone();
        let field = match (self.applied, action) {
            (None, Action::Move(chosen)) if self.capture.moves.contains(chosen) => {
                for (member, level) in members.iter_mut().zip(&chosen.levels) {
                    member.fader = level.clone();
                }
                "fader"
            }
            (None, Action::Mute) if self.capture.can_mute => {
                for member in &mut members {
                    member.muted = true;
                }
                "mute"
            }
            (Some(field), Action::Restore) => field,
            _ => anyhow::bail!("Group choice unavailable"),
        };
        Ok((field, members))
    }
}

#[async_trait::async_trait]
impl<D: GroupedInputs + 'static> PreparedLocalGroup for LevelReview<D> {
    fn capture(&self) -> &Capture {
        &self.capture
    }

    async fn apply(
        &mut self,
        action: Action<'_>,
        check: Check<'_>,
        progress: &mut Progress,
    ) -> Result<Vec<Member>> {
        let (field, members) = self.plan(action)?;
        let drv = self.drv.clone();
        let drv = &*drv;
        check()?;
        ensure!(
            all_same(drv, &look_all(drv, &self.strips).await?, &self.now),
            "Inputs changed. Review again."
        );
        for (index, member) in members.iter().enumerate() {
            let strip = self.strips[index];
            let before = self.now[index].clone();
            let mut after = before.clone();
            after.fader = member.fader.value;
            after.muted = member.muted;
            if same(drv, &before, &after) {
                continue;
            }
            check()?;
            ensure!(
                same(drv, &look(drv, strip).await?, &before),
                "An input was changed on the mixer meanwhile"
            );
            check()?;
            progress.attempted.push(member.key.clone());
            progress.pending = Some(member.key.clone());
            put(drv, strip, field, &before, &after, check).await?;
            self.now[index] = after;
            progress.confirmed.push(member.key.clone());
            progress.pending = None;
        }
        ensure!(!progress.confirmed.is_empty(), "Nothing to change");
        ensure!(
            all_same(drv, &look_all(drv, &self.strips).await?, &self.now),
            "Inputs changed meanwhile. Check the group."
        );
        check()?;
        self.applied = Some(field);
        Ok(members)
    }
}

/// The block that a threshold belongs to.
pub(super) fn threshold_block(field: &str) -> Result<&'static str> {
    match field {
        "gate_thr" => Ok("gate"),
        "comp_thr" => Ok("compressor"),
        _ => anyhow::bail!("Unsupported input setting"),
    }
}

/// One threshold with its whole block, as it was shown.
pub(super) struct ThresholdReview<D> {
    drv: Arc<D>,
    strip: StripId,
    field: String,
    block: Value,
}

pub(super) async fn review_threshold<D: GroupedInputs>(
    drv: Arc<D>,
    strip: StripId,
    field: &str,
    check: RecallCheck<'_>,
) -> Result<ThresholdReview<D>> {
    let processor = threshold_block(field)?;
    let block = drv
        .input_processor(strip, processor, None, None, check)
        .await?;
    Ok(ThresholdReview {
        drv,
        strip,
        field: field.to_owned(),
        block,
    })
}

#[async_trait::async_trait]
impl<D: GroupedInputs + 'static> PreparedProcessorInput for ThresholdReview<D> {
    fn current(&self) -> Result<f32> {
        self.drv.block_unchanged(&self.block)?;
        let rows = self.block["rows"].as_array().context("Missing threshold")?;
        let row = rows.iter().find(|row| row["id"] == self.field.as_str());
        let value = row.and_then(|row| row["value"].as_f64());
        Ok(value.context("Missing threshold")? as f32)
    }

    async fn recheck(&self, check: RecallCheck<'_>) -> Result<()> {
        self.current()?;
        let processor = threshold_block(&self.field)?;
        self.drv
            .input_processor(self.strip, processor, None, Some(&self.block), check)
            .await?;
        self.current().map(drop)
    }

    async fn move_to(
        &mut self,
        db: f32,
        check: RecallCheck<'_>,
        before_dispatch: RecallCheck<'_>,
    ) -> Result<Instant> {
        self.current()?;
        let write = (self.field.as_str(), ParamValue::Float(db));
        let block = self
            .drv
            .change_block(self.strip, write, &self.block, check, before_dispatch)
            .await?;
        self.block = block;
        // A change that arrives after this moment is newer than the reading.
        let read = Instant::now();
        self.current()?;
        Ok(read)
    }
}
