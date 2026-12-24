//! Moves of several sends of one mix by the same number of dB. Only levels
//! are written. Silent sends stay silent, and nothing falls silent on the way.
use super::*;
use openfader_core::monitor_group::{
    Capabilities, Capture, Member, Selection, Step as Move, Target,
};

/// No group goes lower than this where the mixer takes any level.
const LOWEST_DB: f32 = -90.;
/// Changes of a mixer that takes any level, in halves of a dB.
const HALVES: f32 = 2.;

/// Finds the changes that are offered for the sends that were read.
pub(super) type Moves<D: ?Sized> = fn(&D, &Sends, &[Member]) -> Result<Vec<Move>>;

/// What a change was chosen from.
pub(super) struct Reviewed<'a, D: ?Sized> {
    pub selection: &'a Selection,
    pub capture: &'a Capture,
    pub moves: Moves<D>,
}

pub(in crate::drivers) fn group_capabilities<D: DynDriver + ?Sized>(
    drv: &D,
    sends: Sends,
) -> Capabilities {
    Capabilities {
        destinations: sends.parts.into_iter().map(|parts| parts.key).collect(),
        strips: input_keys(drv),
        min_db: sends.level[0],
        max_db: sends.level[1],
        shared_levels: true,
    }
}

async fn member<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    destination: &Endpoint,
    key: &str,
) -> Result<Member> {
    let ch = strip(drv, key)?;
    let name = channel_name(drv, ch, key).await?;
    let who = called(&name, key);
    let lead = parts(sends, &destination.members[0])?;
    let ((mut before, same), muted, level_members) = tokio::try_join!(
        contribution(drv, sends, destination, ch, who),
        switch(drv, ch, "mute", "mute", who),
        linked(drv, ch, &lead.level, who),
    )?;
    ensure!(same, "The two sides of {who} differ in this mix");
    ensure!(
        before.tap_value != Some(sends.group_tap),
        "{who} feeds this mix through a subgroup"
    );
    on_step(drv, sends, &mut before, who)?;
    Ok(Member {
        level_members,
        key: key.into(),
        name,
        muted,
        before,
        identity: serde_json::Value::Null,
    })
}

/// Linked inputs share one level, so both are in the group or none is.
fn check_links(members: &[Member]) -> Result<()> {
    for member in members {
        for key in &member.level_members {
            let peer = members.iter().find(|peer| peer.key == *key);
            let peer = peer.ok_or_else(|| anyhow!("Select both linked inputs"))?;
            ensure!(
                peer.level_members == member.level_members
                    && peer.before.level_db == member.before.level_db,
                "Linked input levels differ"
            );
        }
    }
    Ok(())
}

/// The changes to try, in dB, from the lowest to the highest.
fn offsets(sends: &Sends, levels: &[f32]) -> Vec<f32> {
    let Some(first) = levels.first() else {
        return Vec::new();
    };
    if !sends.steps.is_empty() {
        return sends.steps.iter().map(|at| at - first).collect();
    }
    let lowest = levels.iter().copied().fold(f32::INFINITY, f32::min);
    let highest = levels.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let down = ((lowest - LOWEST_DB).max(0.) * HALVES).floor() as i32;
    let up = ((sends.level[1] - highest).max(0.) * HALVES).floor() as i32;
    (-down..=up).map(|half| half as f32 / HALVES).collect()
}

/// Every change that all audible sends can make exactly.
fn moves<D: DynDriver + ?Sized>(drv: &D, sends: &Sends, members: &[Member]) -> Result<Vec<Move>> {
    let levels: Vec<f32> = members.iter().filter_map(|m| m.before.level_db).collect();
    let mut found = Vec::new();
    for offset_db in offsets(sends, &levels) {
        if offset_db == 0. {
            continue;
        }
        let mut targets = Vec::with_capacity(members.len());
        let mut fits = true;
        for member in members {
            let Some(before) = member.before.level_db else {
                targets.push(None);
                continue;
            };
            let db = before + offset_db;
            let known = sends.steps.is_empty() || sends.steps.contains(&db);
            if !known || db <= sends.level[0] || db > sends.level[1] {
                fits = false;
                break;
            }
            let normalized = drv.send_level_position(db)?;
            let was = member.before.normalized;
            fits = normalized != was && (normalized > was) == (offset_db > 0.);
            if !fits {
                break;
            }
            targets.push(Some(Target { db, normalized }));
        }
        if fits {
            found.push(Move { offset_db, targets });
        }
    }
    Ok(found)
}

pub(in crate::drivers) async fn group_capture<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    check: Check<'_>,
) -> Result<Capture> {
    read(drv, sends, selection, moves::<D>, check).await
}

pub(super) async fn read<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    moves: Moves<D>,
    check: Check<'_>,
) -> Result<Capture> {
    check()?;
    let destination = endpoint(drv, sends, &selection.destination).await?;
    let mut members: Vec<Member> = Vec::with_capacity(selection.strips.len());
    for some in selection.strips.chunks(AT_ONCE) {
        let reads: Vec<_> = some
            .iter()
            .map(|key| member(drv, sends, &destination, key))
            .collect();
        members.extend(try_join_all(reads).await?);
        check()?;
    }
    check_links(&members)?;
    Ok(Capture {
        destination,
        steps: moves(drv, sends, &members)?,
        members,
        generation: 0,
    })
}

pub(in crate::drivers) async fn group_move<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    selection: &Selection,
    capture: &Capture,
    chosen: &Move,
    check: Check<'_>,
    progress: &mut Progress,
) -> Result<()> {
    let reviewed = Reviewed {
        selection,
        capture,
        moves: moves::<D>,
    };
    apply(drv, sends, reviewed, chosen, check, progress).await
}

pub(super) async fn apply<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    reviewed: Reviewed<'_, D>,
    chosen: &Move,
    check: Check<'_>,
    progress: &mut Progress,
) -> Result<()> {
    let Reviewed {
        selection,
        capture,
        moves,
    } = reviewed;
    ensure!(
        capture.steps.contains(chosen)
            && read(drv, sends, selection, moves, check).await? == *capture,
        "The mix changed since the review. Nothing was changed."
    );
    let outputs = &capture.destination.members;
    let lead = parts(sends, &outputs[0])?;
    let mut expected = capture.members.clone();
    for (member, target) in expected.iter_mut().zip(&chosen.targets) {
        if let Some(target) = target {
            member.before.level_db = Some(target.db);
            member.before.normalized = target.normalized;
        }
    }
    for (member, target) in capture.members.iter().zip(&chosen.targets) {
        let Some(target) = target else {
            continue;
        };
        if !member.controls_level() {
            continue;
        }
        let mut targets = Vec::new();
        for input in member.level_scope() {
            for output in outputs {
                let field = parts(sends, output)?.level.clone();
                targets.push((strip(drv, input)?, input.clone(), field));
            }
        }
        let step = Step {
            owner: (member.key.clone(), lead.level.clone()),
            targets,
            before: ParamValue::Float(member.before.level_db.unwrap_or(sends.level[0])),
            after: ParamValue::Float(target.db),
            shown: target.db,
        };
        run(drv, step, check, progress).await?;
    }
    let now = read(drv, sends, selection, moves, check).await;
    let done = now.is_ok_and(|now| {
        now.destination == capture.destination
            && now.members.len() == expected.len()
            && now.members.iter().zip(&expected).all(|(now, wanted)| {
                let level =
                    |m: &Member| ParamValue::Float(m.before.level_db.unwrap_or(sends.level[0]));
                now.key == wanted.key
                    && now.level_members == wanted.level_members
                    && now.before.on == wanted.before.on
                    && agrees(drv, &lead.level, &level(now), &level(wanted))
            })
    });
    ensure!(done, "The mix changed meanwhile. Check the mix.");
    Ok(())
}
