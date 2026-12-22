//! Which parameters step, read only, or have no effect on this family.
use super::*;

impl XAirDriver {
    /// Uniform step of a numeric control in engineering units.
    pub fn param_step(&self, param: &str) -> Option<f32> {
        use input::{RETURN_TRIM_ID, RETURN_TRIM_STEP_DB};
        if !self.known_model() {
            return None;
        }
        match param {
            RETURN_TRIM_ID | "trim" => Some(RETURN_TRIM_STEP_DB),
            "gain" => Some(headamp::GAIN_STEP_DB),
            "automix_weight" => Some(automix::AUTOMIX_WEIGHT_STEP),
            _ => None,
        }
    }

    /// Values that can be read but must not become a write.
    pub fn param_read_only(&self, param: &str) -> bool {
        // The bool loses the distinction between groups X and Y; snapshots
        // capture and restore the group enum instead. The source label is
        // derived from multiple desk fields and is not a routing write.
        // Older scenes hold USB trims for mixers without USB audio.
        if self.known_model()
            && !self.usb_audio()
            && matches!(param, "trim" | input::RETURN_TRIM_ID)
        {
            return true;
        }
        // FX sends have no subgroup. The desk answers, but there is nothing to restore.
        if self.known_model()
            && matches!(
                param,
                "send7_grpon" | "send8_grpon" | "send9_grpon" | "send10_grpon"
            )
        {
            return true;
        }
        matches!(
            param,
            "automix_on"
                | "source"
                | "xair:automix_gain"
                | "xair:preamp_state"
                | "xair:input_stage"
                | "usbreturn"
        )
    }

    /// `tap` reads the send tap saved beside this parameter.
    pub fn saved_param_inert(&self, param: &str, tap: impl Fn(&str) -> Option<f64>) -> bool {
        if self.send_pan_inert(param) {
            return true;
        }
        // The subgroup switch works only while the send tap is Sub Group.
        param
            .strip_suffix("_grpon")
            .is_some_and(|send| tap(&format!("{send}_tap")) != Some(f64::from(mix::TAP_MAX)))
    }

    /// Compare a readback with the written value on the mixer's own grid.
    pub fn readback_equivalent(
        &self,
        id: &str,
        read: &ParamValue,
        written: &ParamValue,
    ) -> Option<bool> {
        match (read, written) {
            (ParamValue::Float(a), ParamValue::Float(b)) => self
                .strip_fader_matches(id, *a, *b)
                .or_else(|| self.strip_pan_matches(id, *a, *b))
                .or_else(|| self.send_level_matches(id, *a, *b))
                .or_else(|| self.processor_matches(id, *a, *b)),
            _ => None,
        }
    }
}
