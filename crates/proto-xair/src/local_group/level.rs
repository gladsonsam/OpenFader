//! A single channel fader or a verified fader/mute pair. Reuse the group
//! observer but expose neither a mute, an offset nor a restore operation.
use super::*;
use openfader_core::{
    layer_action::{Check as StepCheck, Number},
    local_group::MainLevelProfile,
    mix_copy::Readback,
};

pub struct MainLevel(Review);

impl XAirDriver {
    pub fn main_level_profile(&self) -> Option<MainLevelProfile> {
        let destination = self.local_group_profile()?.destination;
        let (intervals, _) = self.fader_quantization()?;
        let strips = XAIR_TOPOLOGY
            .iter()
            .filter(|f| f.kind == StripKind::In)
            .flat_map(|f| f.first..f.first + f.count)
            .map(|index| strip_key_for_index(&XAIR_TOPOLOGY, index))
            .collect::<Option<Vec<_>>>()?;
        Some(MainLevelProfile {
            destination,
            strips,
            intervals,
            shared_levels: true,
        })
    }

    pub async fn review_main_level(
        self: Arc<Self>,
        strips: &[StripId],
        check: Check<'_>,
    ) -> Result<MainLevel> {
        self.main_level_profile()
            .context("Main level unavailable")?;
        let pair = match strips {
            [_] => None,
            [left, right] => Some([*left, *right]),
            _ => anyhow::bail!("Choose one input or linked pair"),
        };
        // A single must be genuinely independent. For a pair, group_inputs
        // requires the live bidirectional link and shared fader/mute policy.
        self.review_inputs(strips, pair.as_slice(), check, true)
            .await
            .map(MainLevel)
    }
}

impl MainLevel {
    pub fn members(&self) -> &[Member] {
        &self.0.capture.members
    }

    pub async fn set(mut self, level: &Number, check: StepCheck<'_>) -> Result<Vec<Readback>> {
        ensure!(
            self.0
                .driver
                .layer_scene_number(Control::Fader, level.value)
                .as_ref()
                == Some(level)
                && self.members().iter().all(|m| m.fader != *level),
            "Choose a different Main position"
        );
        let mut receipts = Vec::new();
        let targets = vec![Setting::Fader(level.clone()); self.members().len()];
        self.0
            .apply_targets(
                Control::Fader,
                targets,
                check,
                &mut Progress::default(),
                Some(&mut receipts),
            )
            .await?;
        Ok(receipts)
    }
}
