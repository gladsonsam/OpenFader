//! Conversions of the dLive MIDI protocol, from the documented formulas
//! and tables.

/// Send level that stands for off.
pub const SILENT_DB: f32 = -90.0;
pub const LOUDEST_DB: f32 = 10.0;
/// The bottom of the fader scale of 127 steps of half a dB, where it is off.
pub const LOWEST_DB: f32 = -53.5;
const RANGE_DB: f32 = LOUDEST_DB - LOWEST_DB;
pub const HPF_TOP: f32 = 41314.0;
pub const EQ_TOP: f32 = 45922.0;

/// Fader position 0..1 to dB. Position 0 is off.
pub fn fader_db(position: f32) -> f32 {
    if position <= 0.0 {
        f32::NEG_INFINITY
    } else {
        position.min(1.0) * RANGE_DB + LOWEST_DB
    }
}

pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(!db.is_nan(), "dlive: fader dB is not a number");
    Ok(((db - LOWEST_DB) / RANGE_DB).clamp(0.0, 1.0))
}

pub fn raw_to_level(raw: u8) -> f32 {
    if raw == 0 {
        SILENT_DB
    } else {
        fader_db(f32::from(raw) / 127.0)
    }
}

pub fn level_to_raw(db: f32) -> u8 {
    ((db - LOWEST_DB) / RANGE_DB * 127.0).round() as u8
}

/// `top` is [`EQ_TOP`] or [`HPF_TOP`]. A step stands for the frequencies up to
/// the next one, so it is shown by its middle.
pub fn raw_to_freq(raw: u8, top: f32) -> f32 {
    let step = match raw {
        0 | 127 => f32::from(raw),
        _ => f32::from(raw) + 0.5,
    };
    4.0 * ((step * top / 127.0 + 10699.0) / 4608.0).exp2()
}

pub fn freq_to_raw(hz: f32, top: f32) -> u8 {
    let step = 127.0 * (4608.0 * (hz / 4.0).log2() - 10699.0) / top;
    (step + 0.01) as u8
}

pub fn raw_to_eq_gain(raw: u8) -> f32 {
    f32::from(raw) * 30.0 / 126.0 - 15.0
}

pub fn eq_gain_to_raw(db: f32) -> u8 {
    ((db + 15.0) * 126.0 / 30.0).round() as u8
}

/// The EQ widths in octaves, in the order of the protocol.
const WIDTHS: [f32; 25] = [
    1.5, 1.4, 1.3, 1.2, 1.1, 1.0, 0.95, 0.9, 0.85, 0.8, 0.75, 0.7, 2.0 / 3.0, 0.6, 0.55, 0.5, 0.45,
    0.4, 1.0 / 3.0, 0.3, 0.25, 0.2, 1.0 / 6.0, 0.13, 1.0 / 9.0,
];
pub const Q_MIN: f32 = 0.92;
pub const Q_MAX: f32 = 13.0;

pub fn raw_to_q(raw: u8) -> Option<f32> {
    let ratio = WIDTHS.get(usize::from(raw))?.exp2();
    Some(ratio.sqrt() / (ratio - 1.0))
}

pub fn q_to_raw(q: f32) -> u8 {
    let gap = |raw: &u8| raw_to_q(*raw).map_or(f32::MAX, |step| (step / q).ln().abs());
    (0..WIDTHS.len() as u8).min_by(|a, b| gap(a).total_cmp(&gap(b))).unwrap_or(0)
}
