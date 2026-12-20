//! The XR18 channel fader and pan do not use the aux-send grid. A scene
//! value must already describe a physical detent. No nearest-value recall.
use super::*;
use openfader_core::layer_action::Number;

// XR18 1.20: channel mix/fader truncates between detents; mix/pan rounds.
const LEVEL_INTERVALS: f32 = mix::FADER_INTERVALS as f32;
const PAN_INTERVALS: f32 = 100.0;

fn detent(wire: f32, intervals: f32) -> anyhow::Result<f32> {
    openfader_core::validate_fader(wire)?;
    let exact = (wire * intervals).round() / intervals;
    // A single float rounding difference is possible when the mixer uses
    // multiplication by a reciprocal instead of division.
    anyhow::ensure!(
        wire == exact || (exact > 0.0 && wire.to_bits().abs_diff(exact.to_bits()) == 1),
        "Input value is between mixer positions"
    );
    Ok(exact)
}

fn number(field: Control, wire: f32) -> anyhow::Result<Number> {
    match field {
        Control::Fader => {
            let value = detent(wire, LEVEL_INTERVALS)?;
            let db = mix::wire_to_send_db(value)?;
            let label = if value == 0.0 {
                "−∞ dB".to_owned()
            } else {
                format!("{db:+.2} dB")
            };
            Ok(Number { value, label })
        }
        Control::Pan => {
            let value = mix::wire_to_pan(detent(wire, PAN_INTERVALS)?)?;
            let label = if value < 0.0 {
                format!("L {:.0}", -value)
            } else if value > 0.0 {
                format!("R {value:.0}")
            } else {
                "C".to_owned()
            };
            Ok(Number { value, label })
        }
        Control::Mute => anyhow::bail!("Mute requires an explicit state"),
    }
}

impl XAirDriver {
    /// Fixed absolute shortcuts use only measured fader positions. Round
    /// down to avoid exceeding the requested gain. Labels describe the
    /// actual detent, including the nearest position below nominal unity.
    pub fn layer_level_presets(&self, strip: StripId) -> Vec<Number> {
        if !self.layer_action_target(strip) {
            return Vec::new();
        }
        [
            mix::SEND_MIN_DB,
            -60.0,
            -40.0,
            -30.0,
            -20.0,
            -15.0,
            -12.0,
            -10.0,
            -6.0,
            -3.0,
            0.0,
        ]
        .into_iter()
        .filter_map(|db| {
            let wire = mix::send_db_to_wire(db).ok()?;
            let exact = (wire * LEVEL_INTERVALS).floor() / LEVEL_INTERVALS;
            number(Control::Fader, exact).ok()
        })
        .collect()
    }

    pub fn layer_scene_number(&self, field: Control, value: f32) -> Option<Number> {
        if !self.layer_actions_available() {
            return None;
        }
        let wire = match field {
            Control::Fader => value,
            Control::Pan => mix::pan_to_wire(value).ok()?,
            Control::Mute => return None,
        };
        number(field, wire).ok()
    }
}

pub(super) fn decode(field: Control, args: &[OscType]) -> anyhow::Result<Setting> {
    match (field, args) {
        (Control::Mute, [OscType::Int(on @ 0..=1)]) => Ok(Setting::Mute(*on == 0)),
        (Control::Fader, [OscType::Float(v)]) => Ok(Setting::Fader(number(field, *v)?)),
        (Control::Pan, [OscType::Float(v)]) => Ok(Setting::Pan(number(field, *v)?)),
        _ => anyhow::bail!("Invalid input control reply"),
    }
}

pub(super) fn encode(setting: &Setting) -> anyhow::Result<OscType> {
    let arg = match setting {
        Setting::Mute(muted) => osc::on_arg(*muted),
        Setting::Fader(level) => osc::fader_arg(openfader_core::validate_fader(level.value)?),
        Setting::Pan(pan) => OscType::Float(mix::pan_to_wire(pan.value)?),
    };
    anyhow::ensure!(
        decode(setting.control(), std::slice::from_ref(&arg))? == *setting,
        "Input position changed"
    );
    Ok(arg)
}
