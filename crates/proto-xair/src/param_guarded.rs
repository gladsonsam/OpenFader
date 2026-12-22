//! Route a reviewed parameter edit to the write that can guard it.
use super::*;
use std::collections::BTreeMap;

impl XAirDriver {
    pub async fn write_param_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            param != "link",
            "Review the stereo pair before changing its link"
        );
        if matches!(param, "gain" | "phantom") {
            return self
                .write_active_preamp_guarded(strip, param, value, expected)
                .await;
        }
        self.expect_params(strip, expected, "Input source changed; reopen the control.")
            .await?;
        MixerDriver::set_param(self, strip, param, value).await
    }

    pub async fn write_param_guarded_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            param != "link",
            "Review the stereo pair before changing its link"
        );
        if matches!(param, "gain" | "phantom") {
            return self
                .write_active_preamp_guarded_checked(strip, param, value, expected, check)
                .await;
        }
        if self.input_stage_guard(param).is_some() {
            return self
                .write_input_stage_checked(strip, param, value, expected, check)
                .await;
        }
        // A scene has no reviewed view of a bus pair. Its write below still
        // checks every member.
        let recalled = expected.is_empty() && self.current_bus_control_members(strip)?.is_some();
        if !recalled && !self.linked_edit_fields(param).is_empty() {
            return self
                .write_linked_edit_checked(strip, param, value, expected, check)
                .await;
        }
        if matches!(param, "fader" | "mute")
            && (self.current_bus_control_members(strip)?.is_some()
                || self.fx_master_slot(strip).is_some()
                || (self.known_model() && strip.0 < addrs::INPUT_CHANNELS))
        {
            for (id, wanted) in expected {
                anyhow::ensure!(
                    MixerDriver::get_param(self, strip, id).await? == *wanted,
                    "Control changed; reopen the control."
                );
            }
            return self.set_surface_checked(strip, param, value, check).await;
        }
        if self.current_bus_control_members(strip)?.is_some() {
            self.expect_params(strip, expected, "Control changed; reopen the control.")
                .await?;
            return self.set_bus_param_checked(strip, param, value, check).await;
        }
        if param.starts_with("send") {
            let explicit = self.extra_param_strips(param).contains(&strip);
            if self.known_model() && !explicit {
                let fields = self.send_edit_fields(param);
                anyhow::ensure!(
                    fields.is_some() || !param.ends_with("_grpon"),
                    "No subgroup on this send"
                );
                if fields.is_some_and(|f| {
                    !f.is_empty() || expected.contains_key("epoch") || param.ends_with("_pan")
                }) {
                    return self
                        .write_send_edit_checked(strip, param, value, expected, check)
                        .await;
                }
            }
            let mut prior = None;
            for (id, wanted) in expected {
                if id == param && explicit {
                    let ParamValue::Float(value) = wanted else {
                        anyhow::bail!("Expected a numeric send value");
                    };
                    prior = Some(*value);
                    continue;
                }
                anyhow::ensure!(
                    MixerDriver::get_param(self, strip, id).await? == *wanted,
                    "Input source changed; reopen the control."
                );
            }
            return self
                .set_send_checked_at(strip, param, value, prior, check)
                .await;
        }
        check(&[strip])?;
        self.write_param_guarded(strip, param, value, expected)
            .await
    }

    /// Reject a write when any stored companion field no longer matches the desk.
    async fn expect_params(
        &self,
        strip: StripId,
        expected: &BTreeMap<String, ParamValue>,
        message: &str,
    ) -> anyhow::Result<()> {
        for (id, wanted) in expected {
            anyhow::ensure!(
                MixerDriver::get_param(self, strip, id).await? == *wanted,
                "{message}"
            );
        }
        Ok(())
    }
}
