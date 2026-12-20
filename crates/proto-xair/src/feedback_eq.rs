//! A reversible, gain-only operation on an already tuned XR18 PEQ.
//! All band choices and exact dB steps come from this provider.

use super::*;
use openfader_core::{
    input_processors::{FeedbackGain, RecallCheck},
    AudioSpectrum,
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::atomic::Ordering};

fn gain_step(id: &str, db: f32) -> anyhow::Result<f32> {
    let grid = processor_steps::scale(id)
        .filter(|g| !g.log && g.intervals > 0)
        .ok_or_else(|| anyhow::anyhow!("EQ gain grid unavailable"))?;
    let raw = grid
        .exact_wire(id, db)
        .ok_or_else(|| anyhow::anyhow!("EQ gain is between native steps"))?;
    let count = f32::from(grid.intervals);
    let index = (raw * count).round();
    let steps = (count / (eq::EQ_GAIN_MAX_DB - eq::EQ_GAIN_MIN_DB)).floor();
    let desired = eq::wire_to_gain_db((index - steps).max(0.) / count)?;
    anyhow::ensure!(
        desired < db && db - desired <= 1.00001 && grid.exact_wire(id, desired).is_some(),
        "No lower EQ gain step within 1 dB"
    );
    Ok(desired)
}

impl XAirDriver {
    pub fn feedback_measurement(&self, writer: &str) -> Option<AudioSpectrum> {
        if !self.input_processor_guard() {
            return None;
        }
        self.rta.lock().unwrap().as_ref()?.owned_measurement(writer)
    }

    pub fn feedback_gain(
        &self,
        strip: StripId,
        bounds: [f32; 2],
        capture: &Value,
    ) -> anyhow::Result<FeedbackGain> {
        let [low, high] = bounds;
        anyhow::ensure!(
            self.input_processor_guard()
                && capture["provider"] == self.name()
                && capture["generation"] == self.connection_generation.load(Ordering::Acquire)
                && capture["processor"] == "eq"
                && capture["ch"] == strip.0
                && low > 0.
                && low < high
                && high.is_finite(),
            "EQ capture or analyzer changed"
        );
        let rows = capture["rows"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("Missing EQ block"))?;
        let mut values = BTreeMap::new();
        for row in rows {
            let id = row["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("Missing EQ field"))?;
            anyhow::ensure!(
                row["revision"].is_u64() && values.insert(id, &row["value"]).is_none(),
                "Invalid EQ observation"
            );
        }
        anyhow::ensure!(
            values.get("eq_on").and_then(|v| v.as_bool()) == Some(true),
            "EQ is bypassed. No gain change available."
        );
        let number = |id: &str| {
            values
                .get(id)
                .and_then(|v| v.as_f64())
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
                .ok_or_else(|| anyhow::anyhow!("Missing EQ value for {id}"))
        };
        let mut single = None;
        for field in values.keys().copied() {
            let Ok((band, "gain")) = eq_leaf(field) else {
                continue;
            };
            // PEQ is native shape 2. The XR18 has no per-band enable switch.
            if number(&format!("eq{band}_type"))? != 2. {
                continue;
            }
            let frequency = format!("eq{band}_freq");
            let frequency_hz = number(&frequency)?;
            if !(low..high).contains(&frequency_hz) {
                continue;
            }
            anyhow::ensure!(
                single.is_none(),
                "Multiple bells cover this peak. Review EQ manually."
            );
            anyhow::ensure!(
                processor_steps::scale(&frequency)
                    .and_then(|grid| grid.exact_wire(&frequency, frequency_hz))
                    .is_some(),
                "Bell frequency is between native steps"
            );
            let before_db = number(field)?;
            single = Some(FeedbackGain {
                field: field.into(),
                band,
                frequency_hz,
                before_db,
                after_db: gain_step(field, before_db)?,
            });
        }
        single.ok_or_else(|| anyhow::anyhow!("No active bell in this measured band"))
    }

    pub async fn feedback_gain_checked(
        &self,
        strip: StripId,
        gain: &FeedbackGain,
        restore: bool,
        expected: &Value,
        check: RecallCheck<'_>,
        dispatch: RecallCheck<'_>,
    ) -> anyhow::Result<Value> {
        anyhow::ensure!(
            eq_leaf(&gain.field)? == (gain.band, "gain")
                && gain_step(&gain.field, gain.before_db)? == gain.after_db,
            "Invalid feedback gain change"
        );
        let db = if restore {
            gain.before_db
        } else {
            gain.after_db
        };
        // The analyzer actor can lag the socket. Re-read the exact
        // selector and retain a receive cursor through the last write
        // check. Undo only restores an already verified EQ observation.
        let source = if restore {
            None
        } else {
            Some(self.feedback_selector(strip).await?)
        };
        let admit = || {
            if let Some(source) = &source {
                source.check()?;
            }
            dispatch()
        };
        self.guarded_processor(
            strip,
            "eq",
            Some((&gain.field, ParamValue::Float(db))),
            Some(expected),
            check,
            Some(&admit),
        )
        .await
        .map(|(snapshot, _)| snapshot)
    }
}
