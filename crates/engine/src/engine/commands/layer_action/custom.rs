//! An arranger shortcut can select only a current provider preset or a
//! definite mute state. No arbitrary position, relative command or toggle.
use super::*;
use crate::protocol::LayerStep;
use openfader_core::layer_action::Number;

impl Engine {
    pub(super) fn layer_levels(
        &self,
        driver: &str,
        strip: StripId,
        policy: &Policy,
    ) -> Vec<Number> {
        self.drv(driver)
            .layer_level_presets(strip)
            .into_iter()
            .filter(|p| {
                openfader_core::validate_fader(p.value).is_ok()
                    && policy.allow_fader(strip, p.value).is_ok()
                    && !p.label.trim().is_empty()
                    && p.label.len() <= 40
                    && !p.label.chars().any(char::is_control)
            })
            .collect()
    }

    pub(super) fn layer_plan(
        &self,
        req: &Request,
        inputs: &BTreeMap<String, StripId>,
        policy: &Policy,
    ) -> Result<Vec<Action>> {
        let steps = req
            .actions
            .as_ref()
            .filter(|steps| (1..=MAX_STEPS).contains(&steps.len()))
            .ok_or_else(|| anyhow!("Choose one or more actions"))?;
        ensure!(
            req.strips.is_none() && req.field.is_none() && req.scene.is_none(),
            "Choose one action source"
        );
        let mut actions = Vec::with_capacity(steps.len());
        let mut seen = HashSet::new();
        for step in steps {
            let key = match step {
                LayerStep::Mute { strip, .. } | LayerStep::Level { strip, .. } => strip,
            };
            let strip = *inputs
                .get(key)
                .ok_or_else(|| anyhow!("Strip unavailable or locked"))?;
            ensure!(seen.insert(strip), "Choose distinct strips");
            let desired = match step {
                LayerStep::Mute { muted, .. } => Setting::Mute(*muted),
                LayerStep::Level { fader, .. } => {
                    let level = self
                        .layer_levels(&req.driver, strip, policy)
                        .into_iter()
                        .find(|level| level == fader)
                        .ok_or_else(|| anyhow!("Level preset unavailable"))?;
                    Setting::Fader(level)
                }
            };
            actions.push(Action {
                strip: key.clone(),
                desired,
            });
        }
        // A user's order is stable within each phase. Never expose an
        // unmuted source while an earlier mute or level remains unverified.
        actions.sort_by_key(|action| match action.desired {
            Setting::Mute(true) => 0,
            Setting::Mute(false) => 2,
            _ => 1,
        });
        Ok(actions)
    }
}
