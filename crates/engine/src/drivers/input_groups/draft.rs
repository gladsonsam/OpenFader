//! A mix prepared away from the mixer: levels and mutes of inputs that go to
//! the main mix on their own. An input is read again right before its change,
//! and each change is sent once.
use super::*;
use crate::drivers::PreparedMixDraft;
use openfader_core::{
    layer_action::{Check as StepCheck, Control, DraftInput, Setting},
    ParamUpdate,
};
use std::time::Duration;

const UNAVAILABLE: &str = "Input unavailable";
const CHANGED: &str = "Input changed";
/// How long to wait between reads while the mixer still has the old value.
const WAITS: [u64; 3] = [40, 120, 300];

/// The step of a draft that is nearest to a level.
fn on_step<D: GroupedInputs>(drv: &D, value: f32) -> Result<Number> {
    let steps = f32::from(drv.draft_steps().context("Drafts unavailable")?);
    number(drv, (value * steps).round() / steps)
}

/// The same, only for a level that is on a step.
pub(in crate::drivers) fn step<D: GroupedInputs>(drv: &D, value: f32) -> Option<Number> {
    openfader_core::validate_fader(value).ok()?;
    let at = value * f32::from(drv.draft_steps()?);
    if (at - at.round()).abs() > steps::OFF_STEP {
        return None;
    }
    on_step(drv, value).ok()
}

pub(in crate::drivers) async fn input<D: GroupedInputs>(
    drv: &D,
    strip: StripId,
) -> Result<DraftInput, &'static str> {
    let (alone, main, grouped) = tokio::try_join!(
        alone(drv, strip),
        flag(drv, strip, "lr_assign"),
        drv.grouped(strip),
    )
    .map_err(|_| UNAVAILABLE)?;
    if !alone {
        return Err("Linked input");
    }
    if !main {
        return Err("Off Main");
    }
    if grouped {
        return Err("Mixer group");
    }
    let (name, source, witness, fader, mute) = tokio::try_join!(
        text(drv, strip, "name"),
        source_name(drv, drv.sourced(), strip),
        drv.source_witness(strip),
        level(drv, strip),
        flag(drv, strip, "mute"),
    )
    .map_err(|_| UNAVAILABLE)?;
    Ok(DraftInput {
        name,
        source,
        identity: Value::String(witness.clone()),
        source_witness: Some(witness),
        fader: on_step(drv, fader).map_err(|_| UNAVAILABLE)?,
        mute,
    })
}

/// The inputs of a compared draft, as they have to be until they are changed.
pub(in crate::drivers) struct DraftReview<D> {
    drv: Arc<D>,
    rows: Vec<(StripId, DraftInput)>,
    /// Nothing was sent yet.
    first: bool,
}

pub(in crate::drivers) async fn review<D: GroupedInputs>(
    drv: Arc<D>,
    rows: &[(StripId, DraftInput)],
    check: Check<'_>,
) -> Result<DraftReview<D>> {
    ensure!(!rows.is_empty(), "No draft inputs");
    let review = DraftReview {
        drv,
        rows: rows.to_vec(),
        first: true,
    };
    check()?;
    review.verify().await?;
    check()?;
    Ok(review)
}

impl<D: GroupedInputs> DraftReview<D> {
    async fn verify(&self) -> Result<()> {
        let reads: Vec<_> = self
            .rows
            .iter()
            .map(|(strip, _)| input(&*self.drv, *strip))
            .collect();
        let now: Vec<_> = futures::stream::iter(reads)
            .buffered(AT_ONCE)
            .collect()
            .await;
        for (now, (_, wanted)) in now.into_iter().zip(&self.rows) {
            ensure!(now.as_ref() == Ok(wanted), CHANGED);
        }
        Ok(())
    }

    async fn verify_one(&self, at: usize) -> Result<()> {
        let (strip, wanted) = &self.rows[at];
        let now = input(&*self.drv, *strip).await;
        ensure!(now.as_ref() == Ok(wanted), CHANGED);
        Ok(())
    }

    async fn read(&self, strip: StripId, field: Control) -> Result<Setting> {
        Ok(match field {
            Control::Mute => Setting::Mute(flag(&*self.drv, strip, "mute").await?),
            _ => {
                let now = level(&*self.drv, strip).await?;
                Setting::Fader(on_step(&*self.drv, now)?)
            }
        })
    }
}

#[async_trait::async_trait]
impl<D: GroupedInputs> PreparedMixDraft for DraftReview<D> {
    async fn step(
        &mut self,
        strip: StripId,
        desired: &Setting,
        last: bool,
        check: StepCheck<'_>,
    ) -> Result<ParamUpdate> {
        let at = self
            .rows
            .iter()
            .position(|(row, _)| *row == strip)
            .context("Unknown draft input")?;
        let was = match desired {
            Setting::Mute(_) => Setting::Mute(self.rows[at].1.mute),
            Setting::Fader(to) => {
                let known = step(&*self.drv, to.value);
                ensure!(known.as_ref() == Some(to), "Level unavailable");
                Setting::Fader(self.rows[at].1.fader.clone())
            }
            Setting::Pan(_) => anyhow::bail!("Unsupported draft control"),
        };
        ensure!(was != *desired, "Already set");
        let field = desired.control();
        check(false)?;
        if self.first {
            // Nothing goes out when any input changed since the comparison.
            self.verify().await?;
            self.first = false;
        } else {
            self.verify_one(at).await?;
        }
        check(true)?;
        self.drv
            .set_param(strip, field.field(), desired.parameter())
            .await?;
        let mut waits = WAITS.into_iter();
        let received_at = loop {
            let asked = Instant::now();
            let now = self.read(strip, field).await?;
            if now == *desired {
                break asked;
            }
            ensure!(now == was, CHANGED);
            let wait = waits.next().context("The mixer did not take the change")?;
            tokio::time::sleep(Duration::from_millis(wait)).await;
        };
        let row = &mut self.rows[at].1;
        match desired {
            Setting::Mute(to) => row.mute = *to,
            Setting::Fader(to) => row.fader = to.clone(),
            Setting::Pan(_) => {}
        }
        if last {
            self.verify().await?;
        } else {
            self.verify_one(at).await?;
        }
        check(false)?;
        Ok(ParamUpdate {
            received_at,
            strip,
            param: field.field().into(),
            value: desired.parameter(),
        })
    }
}
