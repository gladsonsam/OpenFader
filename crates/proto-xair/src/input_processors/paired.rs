//! Opt-in paired single-block recall. The selected side is the only wire
//! destination, even for shared fields. Observe the companion independently.
mod observe;
mod snapshot;
use super::*;
use anyhow::{ensure, Context, Result};
pub(super) use observe::{leaves, valid_group};
use observe::{Scope, Witnesses};
use openfader_core::ParamUpdate;

const WAIT: Duration = Duration::from_millis(350);

pub(super) fn validate_position(field: &str, value: &ParamValue) -> Result<()> {
    if let ParamValue::Float(v) = value {
        ensure!(v.is_finite(), "Invalid input value.");
        if let Some(grid) = processor_steps::scale(field) {
            ensure!(
                grid.exact_wire(field, *v).is_some(),
                "Preset value is between mixer steps."
            );
        } else if field == "comp_ratio" {
            comp::ratio_to_index(*v)?;
        } else if field == "comp_knee" {
            comp::knee_to_wire(*v)?;
        } else {
            ensure!(v.fract() == 0., "Invalid selector position.");
        }
    }
    Ok(())
}

fn matches_request(
    driver: &XAirDriver,
    id: &str,
    read: &ParamValue,
    requested: &ParamValue,
) -> bool {
    match (read, requested) {
        (ParamValue::Float(a), ParamValue::Float(b)) => {
            driver.processor_matches(id, *a, *b).unwrap_or(a == b)
        }
        _ => read == requested,
    }
}

impl XAirDriver {
    pub fn paired_preset_field(&self, id: &str) -> bool {
        self.known_model() && member("channel_processing", id) && self.linked_control(id).is_some()
    }

    pub async fn paired_input_processor(
        &self,
        members: [StripId; 2],
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: RecallCheck<'_>,
    ) -> Result<(Value, Vec<ParamUpdate>)> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let connected = || {
            ensure!(
                self.input_processor_guard()
                    && self.known_model()
                    && generation == self.connection_generation.load(Ordering::Acquire),
                "Input processor connection changed."
            );
            check()
        };
        connected()?;
        let scope = Scope::new(self, members, processor)?;
        let _bus = self.bus_dispatch.read().await;
        let _processor = self.processor_lane.write().await;
        let _link = self.preamp_write.lock().await;
        connected()?;
        let session = self
            .session()
            .await?
            .as_ref()
            .context("Disconnected")?
            .clone();
        scope.register(self, &session, generation)?;
        let before = scope.capture(self, &session, generation).await?;
        let snapshot = scope.snapshot(&before)?;
        connected()?;
        ensure!(
            expected.is_none_or(|v| openfader_core::input_processors::same_capture(v, &snapshot)),
            "Processor or input pair changed. Review again."
        );
        let Some((field, requested)) = write else {
            return Ok((snapshot, vec![]));
        };
        let index = scope.layouts[0]
            .fields
            .iter()
            .position(|(id, _)| *id == field)
            .context("Setting is outside this processor.")?;
        ensure!(
            expected.is_some() && writable(processor, field),
            "Processor setting cannot be recalled."
        );
        let mut registry = openfader_core::params::ParamRegistry::canonical();
        registry.register(self.param_defs());
        registry.validate(field, &requested)?;
        validate_position(field, &requested)?;
        let admit = |physical: &[StripId]| {
            connected()?;
            ensure!(
                physical == [members[0]],
                "Unexpected processor destination."
            );
            scope.recheck(self, generation, &before)
        };
        let changing = !matches_request(self, field, &before.sides[0].values[index], &requested);
        if changing {
            self.dispatch_param(members[0], field, requested.clone(), Some(&admit), None)
                .await?;
        } else {
            admit(&[members[0]])?;
        }
        let verify = async {
            let mut confirmed = &before;
            let mut latest;
            if changing {
                tokio::time::sleep(Duration::from_millis(20)).await;
                latest = scope.capture(self, &session, generation).await?;
                if !scope.settled(self, &before, &latest, index, &requested)? {
                    tokio::time::sleep(Duration::from_millis(35)).await;
                    latest = scope.capture(self, &session, generation).await?;
                    ensure!(
                        scope.settled(self, &before, &latest, index, &requested)?,
                        "Pair did not settle."
                    );
                }
                latest = scope.capture(self, &session, generation).await?;
                ensure!(
                    scope.settled(self, &before, &latest, index, &requested)?,
                    "Unconfirmed input pair."
                );
                confirmed = &latest;
            }
            let reads = scope.receipts(&session, index).await?;
            connected()?;
            scope.recheck(self, generation, confirmed)?;
            ensure!(
                reads
                    .iter()
                    .zip(&confirmed.sides)
                    .all(|(r, s)| r.value == s.values[index]),
                "Processor leaf differs from block."
            );
            Ok::<_, anyhow::Error>((scope.snapshot(confirmed)?, reads))
        }
        .await;
        if changing
            && verify.is_err()
            && generation == self.connection_generation.load(Ordering::Acquire)
        {
            // The single write may have reached the desk. Recover display
            // values from two actual leaves, never resend or revert.
            if let Ok(reads) = scope.receipts(&session, index).await {
                if generation == self.connection_generation.load(Ordering::Acquire) {
                    for read in reads {
                        let _ = self.update_tx.send(read);
                    }
                }
            }
        }
        verify.map_err(|e| {
            if changing && processor == "channel_processing" {
                unconfirmed(field, e)
            } else {
                anyhow::anyhow!("Check both inputs. {e}")
            }
        })
    }
}
