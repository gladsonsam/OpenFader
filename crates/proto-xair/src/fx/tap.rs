//! Tap-tempo targets and conversions.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapSubdiv {
    Quarter,
    Dotted8th,
}

/// Tap-tempo target for an effect-type index: 1-based `par` carrying the
/// delay time, its display range in ms, and whether the effect offers a
/// documented note-division enum (Factor/Pattern) alongside it.
///
/// Seven algorithms register a Time control in whole milliseconds and
/// a Factor or Pattern selector. A pitch shifter's Delay and a reverb's
/// PreDelay are separate controls with no confirmed tap binding.
///
/// ```
/// # use openfader_proto_xair::fx::{fx_tap_target, TapSubdiv, tap_delay_ms};
/// let t = fx_tap_target(10).unwrap();
/// assert_eq!((t.par, t.min_ms, t.max_ms), (2, 1.0, 3000.0));
/// assert!(t.subdiv);
/// assert!(fx_tap_target(0).is_none()); // HALL: reverb, no tap
/// assert!(fx_tap_target(60).is_none()); // PIT has no confirmed tap binding
/// assert!((tap_delay_ms(120.0, TapSubdiv::Quarter) - 500.0).abs() < 1e-9);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxTapTarget {
    pub par: u8,
    pub min_ms: f64,
    pub max_ms: f64,
    pub subdiv: bool,
}

pub fn fx_tap_target(index: u8) -> Option<FxTapTarget> {
    let par = match index {
        10 => 2,
        11 | 12 | 21 | 24 | 25 | 26 => 1,
        _ => return None,
    };
    let time = fx_position_def(index, par)?;
    (time.registered_label == Some("Time")
        && time.unit == Some("ms")
        && !time.logarithmic
        && time.max - time.min == time.steps as f32)
        .then_some(FxTapTarget {
            par,
            min_ms: time.min.into(),
            max_ms: time.max.into(),
            subdiv: true,
        })
}

/// X AIR Edit 1.8.0 (arm64) binds these modulation effects to a rate,
/// not a delay. ChannelEffect's tap table uses the display type order,
/// translated here to OSC type IDs. FILT's table entry points to a
/// percentage parameter, which the editor's tap button cannot drive.
pub fn fx_tap_speed(index: u8) -> Option<u8> {
    let (label, min, max) = match index {
        13..=15 | 19 => ("Speed", 0.05, 5.0),
        18 => ("LoSpeed", 0.1, 4.0),
        22 | 23 => ("Speed", 0.05, 4.0),
        _ => return None,
    };
    let rate = fx_position_def(index, 1)?;
    (rate.registered_label == Some(label)
        && rate.unit == Some("Hz")
        && rate.logarithmic
        && rate.steps == 100
        && rate.min == min
        && rate.max == max)
        .then_some(1)
}

/// BPM from tap intervals: needs 3+ intervals (4+ taps); `None` when too
/// few, non-finite/non-positive, or outside a sane 20..=300 BPM window.
///
/// ```
/// # use openfader_proto_xair::fx::tap_bpm_from_intervals_ms;
/// assert!((tap_bpm_from_intervals_ms(&[500.0, 500.0, 500.0]).unwrap() - 120.0).abs() < 1e-9);
/// assert!(tap_bpm_from_intervals_ms(&[500.0, 500.0]).is_none()); // only 3 taps
/// ```
pub fn tap_bpm_from_intervals_ms(intervals_ms: &[f64]) -> Option<f64> {
    if intervals_ms.len() < 3 {
        return None;
    }
    if intervals_ms.iter().any(|i| !i.is_finite() || *i <= 0.0) {
        return None;
    }
    let mean = intervals_ms.iter().sum::<f64>() / intervals_ms.len() as f64;
    if !mean.is_finite() || mean <= 0.0 {
        return None;
    }
    let bpm = 60_000.0 / mean;
    if !(20.0..=300.0).contains(&bpm) {
        return None;
    }
    Some(bpm)
}

/// Delay time in ms for a BPM: quarter = one beat (`60000/bpm`),
/// dotted-eighth = three-quarters of a beat (`45000/bpm`).
pub fn tap_delay_ms(bpm: f64, subdiv: TapSubdiv) -> f64 {
    match subdiv {
        TapSubdiv::Quarter => 60_000.0 / bpm,
        TapSubdiv::Dotted8th => 45_000.0 / bpm,
    }
}

/// Each registered delay Time position is one millisecond. Normalize
/// the nearest position, including both ends of the display range.
pub fn tap_ms_to_normalized(ms: f64, min_ms: f64, max_ms: f64) -> f32 {
    if !ms.is_finite() || !min_ms.is_finite() || !max_ms.is_finite() || max_ms <= min_ms {
        return 0.0;
    }
    ((ms - min_ms).round() / (max_ms - min_ms)).clamp(0.0, 1.0) as f32
}

/// Assert the module stays in lockstep with the core shape (4 slots × 64).
pub(crate) fn _shape_check() {
    const _: () = assert!(FX_SLOT_MIN == 1 && FX_SLOT_MAX == 4);
    const _: () = assert!(FX_PARAM_COUNT == 64);
}
