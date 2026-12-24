//! The level of one send in a mix that does not have to be open. Any level the
//! provider has can be chosen, also off. Everything is read again right before
//! the change.
use super::groups::{self, Reviewed};
use super::*;
use crate::drivers::input_groups::source_name;
use openfader_core::monitor_group::{
    Capabilities, Capture, Member, Selection, Step as Move, Target, TargetIdentity, TargetInput,
    TargetOutput, TargetParam,
};
use std::collections::BTreeMap;

/// The lowest level above off, where the mixer takes any level.
const LOWEST_DB: f32 = -90.;
/// Levels that are offered there, in quarters of a dB.
const QUARTERS: f32 = 4.;

/// One send as it was read, with what its channel plays and where it goes.
pub(in crate::drivers) struct SendReview<D> {
    drv: Arc<D>,
    sends: Sends,
    selection: Selection,
    capture: Capture,
    /// One for each member of the capture.
    sources: Vec<String>,
    outputs: Vec<Output>,
}

struct Output {
    name: String,
    muted: bool,
    fader: f32,
}

/// The second one is the level that is off.
pub(in crate::drivers) fn target_capabilities<D: DynDriver + ?Sized>(
    drv: &D,
    sends: Sends,
) -> (Capabilities, f32) {
    let off = sends.level[0];
    (groups::group_capabilities(drv, sends), off)
}

/// The levels to choose from, off first.
pub(in crate::drivers) fn target_grid<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
) -> Result<Vec<Target>> {
    let mut levels = vec![sends.level[0]];
    if sends.steps.is_empty() {
        let first = (LOWEST_DB * QUARTERS) as i32;
        let last = (sends.level[1] * QUARTERS) as i32;
        levels.extend((first..=last).map(|quarter| quarter as f32 / QUARTERS));
    } else {
        levels.extend_from_slice(&sends.steps);
    }
    let target = |db: f32| {
        let normalized = drv.send_level_position(db)?;
        Ok(Target { db, normalized })
    };
    levels.into_iter().map(target).collect()
}

/// The change that leads to a level, and the level it gives exactly. None
/// where the send is there already.
fn change(before: f32, wanted: f32, top: f32) -> Option<(f32, f32)> {
    let mut offset = wanted - before;
    if before + offset > top {
        offset = f32::from_bits(offset.to_bits() - 1);
    }
    (offset.abs() >= ON_STEP).then_some((offset, before + offset))
}

fn choices<D: DynDriver + ?Sized>(drv: &D, sends: &Sends, members: &[Member]) -> Result<Vec<Move>> {
    let first = members.first().ok_or_else(|| anyhow!("Select a send"))?;
    ensure!(
        first
            .level_scope()
            .iter()
            .eq(members.iter().map(|member| &member.key)),
        "Select both linked inputs"
    );
    let before = first.before.level_db.unwrap_or(sends.level[0]);
    let mut found = Vec::new();
    for at in target_grid(drv, sends)? {
        let Some((offset_db, db)) = change(before, at.db, sends.level[1]) else {
            continue;
        };
        let normalized = drv.send_level_position(db)?;
        found.push(Move {
            offset_db,
            targets: vec![Some(Target { db, normalized }); members.len()],
        });
    }
    Ok(found)
}

async fn sources<D: DynDriver + ?Sized>(
    drv: &D,
    sends: &Sends,
    members: &[Member],
) -> Result<Vec<String>> {
    let read = |member: &Member| {
        let ch = strip(drv, &member.key);
        async move { source_name(drv, sends.sourced, ch?).await }
    };
    try_join_all(members.iter().map(read).collect::<Vec<_>>()).await
}

async fn output<D: DynDriver + ?Sized>(drv: &D, key: &str) -> Result<Output> {
    let bus = strip(drv, key)?;
    let name = channel_name(drv, bus, key).await?;
    let (muted, fader) = tokio::try_join!(
        switch(drv, bus, "mute", "mute", key),
        number(drv, bus, "fader", "level", key),
    )?;
    Ok(Output { name, muted, fader })
}

pub(in crate::drivers) async fn review_target<D: DynDriver>(
    drv: Arc<D>,
    sends: Sends,
    selection: &Selection,
    check: Check<'_>,
) -> Result<SendReview<D>> {
    let capture = groups::read(&*drv, &sends, selection, choices::<D>, check).await?;
    let sources = sources(&*drv, &sends, &capture.members).await?;
    let mut outputs = Vec::with_capacity(capture.destination.members.len());
    for key in &capture.destination.members {
        outputs.push(output(&*drv, key).await?);
    }
    check()?;
    Ok(SendReview {
        drv,
        sends,
        selection: selection.clone(),
        capture,
        sources,
        outputs,
    })
}

#[async_trait::async_trait]
impl<D: DynDriver + 'static> PreparedTargetMix for SendReview<D> {
    fn capture(&self) -> &Capture {
        &self.capture
    }

    fn identity(&self) -> Result<TargetIdentity> {
        let destination = &self.capture.destination.members;
        let mut inputs = Vec::with_capacity(self.sources.len());
        for (member, source) in self.capture.members.iter().zip(&self.sources) {
            let mut params = BTreeMap::new();
            for key in destination {
                let parts = parts(&self.sends, key)?;
                if let (Some(field), Some(on)) = (&parts.on, member.before.on) {
                    params.insert(field.clone(), TargetParam::Switch(on));
                }
                if let (Some(field), Some(tap)) = (&parts.tap, member.before.tap_value) {
                    params.insert(field.clone(), TargetParam::Number(f32::from(tap)));
                }
            }
            inputs.push(TargetInput {
                key: member.key.clone(),
                source: source.clone(),
                route: None,
                processor: None,
                params,
            });
        }
        let outputs = destination.iter().zip(&self.outputs);
        let outputs = outputs.map(|(key, output)| TargetOutput {
            key: key.clone(),
            name: output.name.clone(),
            muted: output.muted,
            position: output.fader,
        });
        Ok(TargetIdentity {
            inputs,
            outputs: outputs.collect(),
        })
    }

    async fn apply(
        self: Box<Self>,
        step: &Move,
        check: Check<'_>,
        progress: &mut Progress,
    ) -> Result<()> {
        let now = sources(&*self.drv, &self.sends, &self.capture.members).await?;
        ensure!(
            now == self.sources,
            "The source changed since the review. Nothing was changed."
        );
        let reviewed = Reviewed {
            selection: &self.selection,
            capture: &self.capture,
            moves: choices::<D>,
        };
        groups::apply(&*self.drv, &self.sends, reviewed, step, check, progress).await
    }
}
