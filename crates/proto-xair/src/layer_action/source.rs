//! Pin the actual source while a shortcut is under review. Returns have
//! stereo selectors and USB trims. FX returns also depend on their slot.
use super::*;
use anyhow::{ensure, Context, Result};
use openfader_core::StripKind;
use return_routing::ReturnReview;
use serde_json::{json, Value};

pub(super) enum Source {
    Input(input_routing::InputRoute, u64),
    Return(ReturnReview, Option<Slot>),
}

pub(super) struct Slot {
    number: u8,
    revision: u64,
    name: String,
}

impl Source {
    pub(super) fn label(&self, model: Option<&models::ModelFacts>) -> String {
        match self {
            Self::Input(route, _) => route.active_label(model),
            Self::Return(state, slot) => {
                if state.route.bank == 1 {
                    let first = 2 * state.route.usb_pair + 1;
                    format!("USB {first}–{}", first + 1)
                } else if let Some(slot) = slot {
                    format!("FX {} · {}", slot.number, slot.name)
                } else {
                    let player = model.is_some_and(|m| !m.aux_input());
                    if player { "USB L/R" } else { "Aux L/R" }.to_owned()
                }
            }
        }
    }

    pub(super) fn identity(&self) -> Value {
        match self {
            Self::Input(route, revision) => json!([route.analog, route.usb, route.bank, revision]),
            Self::Return(state, fx) => json!([
                state.route.usb_pair,
                state.route.bank,
                state.trim_db,
                state.revision,
                fx.as_ref().map(|s| (s.number, s.revision, &s.name)),
            ]),
        }
    }

    pub(super) fn current(&self, driver: &XAirDriver, strip: StripId) -> Result<()> {
        match self {
            Self::Input(_, revision) => ensure!(
                driver.preamp_scope.routes[usize::from(strip.0)].load(Ordering::Acquire)
                    == *revision,
                "Input source changed"
            ),
            Self::Return(review, slot) => {
                driver.require_return_review(strip, *review)?;
                if let Some(slot) = slot {
                    ensure!(
                        driver.fx_send_revision(slot.number)? == slot.revision,
                        "FX return changed"
                    );
                }
            }
        }
        Ok(())
    }
}

impl XAirDriver {
    pub fn layer_action_target(&self, strip: StripId) -> bool {
        self.layer_actions_available()
            && strip_root(strip.0).is_ok_and(|(kind, _)| match kind {
                StripKind::In => self.check_channel(strip.0).is_ok(),
                StripKind::Ret => {
                    self.supports_return_routing()
                        && fx_return_slot(strip.0)
                            .is_none_or(|slot| self.fx_send_revision(slot).is_ok())
                }
                _ => false,
            })
    }

    pub(super) async fn layer_source(
        &self,
        session: &OscSession,
        strip: StripId,
        scene: Option<&SceneInput>,
    ) -> Result<Source> {
        if self.check_channel(strip.0).is_ok() {
            let revision = self.preamp_scope.routes[usize::from(strip.0)].load(Ordering::Acquire);
            let route = self.input_route(strip).await?;
            if let Some(row) = scene {
                pairs::check_source(row, &route)?;
            }
            return Ok(Source::Input(route, revision));
        }
        ensure!(
            scene.is_none() && self.layer_action_target(strip),
            "Return unavailable"
        );
        let review = self.return_review(strip).await?;
        let slot = if let Some(number) = fx_return_slot(strip.0) {
            let revision = self.fx_send_revision(number)?;
            let target = self
                .fx_slot_target(number)
                .context("FX return unavailable")?;
            let row = self
                .fx_insert_controls()
                .into_iter()
                .find(|v| v.target == target && v.revision == Some(revision))
                .context("FX slot changed")?;
            self.confirm_fx_slot(session, number, &row, false).await?;
            let name = row.target_name.context("FX algorithm unavailable")?;
            Some(Slot {
                number,
                revision,
                name,
            })
        } else {
            None
        };
        Ok(Source::Return(review, slot))
    }
}
