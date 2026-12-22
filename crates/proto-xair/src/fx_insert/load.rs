//! Load a stored preset or the default values into a numbered slot. Live
//! controls such as power, audition and links keep their present position.
use super::*;
use anyhow::{ensure, Context, Result};
use openfader_core::fx::{edit::Slot, FxPresetValues};

/// Zero-based parameters with their default values, or None when one of
/// them has no known default.
fn defaults(effect: u8) -> Option<Vec<(u8, f32)>> {
    parameters::stored(effect)
        .map(|par| Some((par - 1, fx::fx_default_value(effect, par)?)))
        .collect()
}

fn preset(values: &FxPresetValues) -> Result<(u8, Vec<(u8, f32)>)> {
    let effect = u8::try_from(values.algorithm)
        .ok()
        .filter(|effect| fx::fx_effect_name(*effect).is_some())
        .context("This mixer does not have the stored effect")?;
    let wanted: Vec<_> = parameters::stored(effect).collect();
    ensure!(
        !wanted.is_empty() && values.parameters.len() == wanted.len(),
        "Preset does not match this effect"
    );
    let params = wanted
        .into_iter()
        .map(|par| {
            let value = *values
                .parameters
                .get(&format!("par{par:02}"))
                .context("Preset does not match this effect")?;
            parameters::check_position(effect, par, value)?;
            Ok((par - 1, value))
        })
        .collect::<Result<_>>()?;
    Ok((effect, params))
}

impl XAirDriver {
    /// `seen` is the complete slot the user was looking at. None loads the
    /// defaults of its present effect.
    pub async fn load_fx_slot(
        &self,
        seen: &Slot,
        values: Option<&FxPresetValues>,
        check: &(dyn Fn() -> Result<()> + Send + Sync),
    ) -> Result<()> {
        let (effect, params) = match values {
            Some(values) => preset(values)?,
            None => {
                let effect = replacement::effect(&seen.algorithm)?;
                let params = defaults(effect).filter(|params| !params.is_empty());
                (effect, params.context("This effect has no known defaults")?)
            }
        };
        let target = self
            .fx_slot_target(seen.slot)
            .context("FX slot unavailable")?;
        let row = self
            .fx_insert_controls()
            .into_iter()
            .find(|row| row.target == target && row.id == "insert_mode")
            .context("FX slot unavailable")?;
        let view = self
            .fx_parameter_view(seen.slot, seen.guard.epoch)
            .context("FX slot unavailable")?;
        ensure!(
            view.algorithm == seen.algorithm
                && view.guard == seen.guard
                && view.params == seen.expected
                && row.generation == Some(seen.guard.generation),
            "FX slot changed. Reopen presets."
        );
        self.apply_scene_fx(seen.slot, effect, &params, None, &row, check)
            .await
    }
}
