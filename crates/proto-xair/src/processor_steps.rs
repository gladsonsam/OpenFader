//! Normalized DSP controls with discrete positions on the XR18.
//! Values sent by a control surface need to land on a native position.
//! An approximate logarithmic display label can fall on a different step.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Scale {
    pub intervals: u16,
    pub log: bool,
    reversed: bool,
}

pub(super) fn scale(id: &str) -> Option<Scale> {
    let (intervals, log) = match id {
        "gate_thr" => (160, false),
        "gate_range" => (57, false),
        "comp_thr" | "gate_att" | "comp_att" => (120, false),
        "comp_makeup" => (48, false),
        "comp_mix" => (50, false),
        "gate_hold" | "gate_rel" | "comp_hold" | "comp_rel" | "hpf_freq" => (100, true),
        "gate_filter_freq" | "comp_filter_freq" => (200, true),
        id if id.starts_with("eq") && id != "eq_on" => match eq_leaf(id).ok()?.1 {
            "freq" => (200, true),
            "gain" => (120, false),
            "q" => (71, true),
            _ => return None,
        },
        _ => return None,
    };
    Some(Scale {
        intervals,
        log,
        reversed: id.ends_with("_q"),
    })
}

impl Scale {
    fn native(self, id: &str, value: f32) -> Option<f32> {
        let def = openfader_core::params::find(id)?;
        if !value.is_finite() || !(def.min..=def.max).contains(&value) {
            return None;
        }
        let t = if self.log {
            (value / def.min).ln() / (def.max / def.min).ln()
        } else {
            (value - def.min) / (def.max - def.min)
        };
        let n = f32::from(self.intervals);
        let index = (t * n).round().clamp(0., n);
        Some((if self.reversed { n - index } else { index }) / n)
    }

    pub(super) fn decode(self, id: &str, raw: f32) -> Option<f32> {
        if id == "hpf_freq" {
            return input::hpf_wire_to_hz(raw).ok();
        }
        if id.starts_with("eq") {
            return match eq_leaf(id).ok()?.1 {
                "freq" => eq::wire_to_freq_hz(raw).ok(),
                "gain" => eq::wire_to_gain_db(raw).ok(),
                "q" => eq::wire_to_q(raw).ok(),
                _ => None,
            };
        }
        let def = openfader_core::params::find(id)?;
        if self.log {
            codec::wire_to_log(raw, def.min, def.max, "processor", id).ok()
        } else {
            codec::wire_to_lin(raw, def.min, def.max, "processor", id).ok()
        }
    }

    /// Accept the f32 round trip, never a neighboring step. Match the
    /// controller's f64 tolerance. Hold spans five decades and rounding
    /// its logarithm at position 84/100 alone can cost over eight epsilons.
    pub(super) fn exact_wire(self, id: &str, value: f32) -> Option<f32> {
        let raw = self.native(id, value)?;
        let actual = self.decode(id, raw)?;
        ((value - actual).abs() <= 2e-6 * actual.abs().max(1.)).then_some(raw)
    }
}

impl XAirDriver {
    /// X AIR Edit 1.8.0 initial gate and compressor records. Their nominal
    /// times and frequencies resolve to native positions before a reset.
    pub fn dynamics_default(&self, id: &str) -> Option<f32> {
        if !self.has_xr18_profile() {
            return None;
        }
        let value = match id {
            "gate_mode" => gate::MODES.iter().position(|mode| mode.0 == "GATE")? as f32,
            "gate_thr" => -80.,
            "gate_range" => 60.,
            "gate_att" | "comp_env" | "comp_knee" => 1.,
            "gate_hold" => 500.,
            "gate_rel" | "gate_filter_freq" | "comp_filter_freq" => 1000.,
            "gate_filter_type" | "comp_filter_type" => 6.,
            "gate_key_src" | "comp_key_src" | "comp_mode" | "comp_det" | "comp_thr"
            | "comp_makeup" => 0.,
            "comp_ratio" => 3.,
            "comp_att" | "comp_hold" => 10.,
            "comp_rel" => 150.,
            "comp_mix" => 100.,
            _ => return None,
        };
        match scale(id) {
            Some(grid) => grid.decode(id, grid.native(id, value)?),
            None => Some(value),
        }
    }

    pub fn processor_grid(&self, id: &str) -> Option<(u16, bool)> {
        if !self.has_xr18_profile() {
            return None;
        }
        let grid = scale(id)?;
        Some((grid.intervals, grid.log))
    }

    pub fn processor_matches(&self, id: &str, read: f32, requested: f32) -> Option<bool> {
        if !self.has_xr18_profile() {
            return None;
        }
        let grid = scale(id)?;
        let encoded = grid.exact_wire(id, requested)?;
        Some(grid.exact_wire(id, read) == Some(encoded))
    }
}
