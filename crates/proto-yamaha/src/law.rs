//! Conversion scales of the Yamaha text protocol. Pure functions.

/// Wire level that stands for off (minus infinity).
pub const SILENT_RAW: i64 = -32768;
/// Quietest level the mixer reports, in dB.
pub const MIN_LEVEL_DB: f32 = -138.0;
/// Loudest level the mixer takes, in dB.
pub const MAX_LEVEL_DB: f32 = 10.0;
const ROOM: f32 = 1e-3;

/// Fader position and dB. Position 0 is off.
const FADER_POINTS: [(f32, f32); 12] = [
    (0.01, -138.0),
    (0.05, -80.0),
    (0.10, -60.0),
    (0.20, -40.0),
    (0.30, -30.0),
    (0.42, -20.0),
    (0.50, -15.0),
    (0.60, -10.0),
    (0.70, -5.0),
    (0.80, 0.0),
    (0.90, 5.0),
    (1.0, 10.0),
];

/// Fader position in 0..1 to dB. Position 0 is silent.
pub fn fader_db(position: f32) -> f32 {
    if !position.is_finite() || position <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let position = position.clamp(0.0, 1.0);
    if position < FADER_POINTS[0].0 {
        return MIN_LEVEL_DB;
    }
    for pair in FADER_POINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if position <= b.0 {
            return a.1 + (b.1 - a.1) * (position - a.0) / (b.0 - a.0);
        }
    }
    MAX_LEVEL_DB
}

/// dB to fader position in 0..1. A level below the quietest point is off.
pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    if db.is_nan() {
        anyhow::bail!("yamaha: fader dB is not a number");
    }
    if !db.is_finite() {
        return Ok(if db.is_sign_negative() { 0.0 } else { 1.0 });
    }
    if db < MIN_LEVEL_DB {
        return Ok(0.0);
    }
    if db >= MAX_LEVEL_DB {
        return Ok(1.0);
    }
    for pair in FADER_POINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if db <= b.1 {
            let position = a.0 + (b.0 - a.0) * (db - a.1) / (b.1 - a.1);
            return Ok(position.clamp(0.0, 1.0));
        }
    }
    Ok(1.0)
}

/// Fader position to the mixer's whole number in dB times 100.
pub fn position_to_raw(position: f32) -> anyhow::Result<i64> {
    if !position.is_finite() {
        anyhow::bail!("yamaha: fader position is not a number");
    }
    if !((-ROOM)..=(1.0 + ROOM)).contains(&position) {
        anyhow::bail!("yamaha: fader position {position} out of range 0..1");
    }
    let position = position.clamp(0.0, 1.0);
    if position <= 0.0 {
        return Ok(SILENT_RAW);
    }
    let db = fader_db(position);
    if !db.is_finite() {
        return Ok(SILENT_RAW);
    }
    let raw = (db * 100.0).round() as i64;
    Ok(raw.clamp(-13800, 1000))
}

/// The mixer's whole number in dB times 100 to a fader position.
pub fn raw_to_position(raw: i64) -> anyhow::Result<f32> {
    if raw == SILENT_RAW {
        return Ok(0.0);
    }
    if !(-13800..=1000).contains(&raw) {
        anyhow::bail!("yamaha: level {raw} out of range -13800..1000");
    }
    db_to_position(raw as f32 / 100.0)
}

/// Wire pan -63..63 to percent -100..100.
pub fn pan_from_raw(raw: i64) -> anyhow::Result<f32> {
    if !(-63..=63).contains(&raw) {
        anyhow::bail!("yamaha: pan value {raw} out of range -63..63");
    }
    Ok(100.0 * raw as f32 / 63.0)
}

/// Pan percent -100..100 to wire -63..63.
pub fn pan_to_raw(pan: f32) -> anyhow::Result<i64> {
    if !pan.is_finite()
        || !((-100.0 - ROOM * 100.0)..=(100.0 + ROOM * 100.0)).contains(&pan)
    {
        anyhow::bail!("yamaha: pan {pan} out of range -100..100");
    }
    Ok((pan.clamp(-100.0, 100.0) * 63.0 / 100.0).round() as i64)
}

/// DM3 head amp gain raw 0..64 dB.
pub fn gain_from_raw(raw: i64) -> anyhow::Result<f32> {
    if !(0..=64).contains(&raw) {
        anyhow::bail!("yamaha: gain {raw} out of range 0..64");
    }
    Ok(raw as f32)
}

/// Head amp gain in dB to raw 0..64.
pub fn gain_to_raw(db: f32) -> anyhow::Result<i64> {
    if !db.is_finite() || !((-ROOM)..=(64.0 + ROOM)).contains(&db) {
        anyhow::bail!("yamaha: gain {db} out of range 0..64");
    }
    Ok(db.clamp(0.0, 64.0).round() as i64)
}
