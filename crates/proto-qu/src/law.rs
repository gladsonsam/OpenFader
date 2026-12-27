//! Conversion scales of the Qu. Pure functions.

/// Fader position that is exactly 0 dB.
pub const ZERO_DB_POSITION: f32 = 98.0 / 127.0;

/// Fader and send level points in raw value and dB. Raw 0 is off.
const FADER_POINTS: [(f32, f32); 13] = [
    (1.0, -60.0),
    (12.0, -45.0),
    (16.0, -40.0),
    (23.0, -35.0),
    (31.0, -30.0),
    (39.0, -25.0),
    (47.0, -20.0),
    (54.0, -15.0),
    (63.0, -10.0),
    (79.0, -5.0),
    (98.0, 0.0),
    (114.0, 5.0),
    (127.0, 10.0),
];

/// Fader or send position in 0..1 to dB. Position 0 is silent (`-inf`).
pub fn fader_db(position: f32) -> f32 {
    if !position.is_finite() || position <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let va = position.clamp(0.0, 1.0) * 127.0;
    if va <= 1.0 {
        return -60.0;
    }
    for pair in FADER_POINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if va <= b.0 {
            return a.1 + (b.1 - a.1) * (va - a.0) / (b.0 - a.0);
        }
    }
    10.0
}

/// dB to fader or send position in 0..1. `-inf` is 0, `>= 10 dB` is 1.
pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    if db.is_nan() {
        anyhow::bail!("qu: fader dB is not a number");
    }
    if !db.is_finite() {
        return Ok(if db.is_sign_negative() { 0.0 } else { 1.0 });
    }
    if db <= -60.0 {
        return Ok(1.0 / 127.0);
    }
    if db >= 10.0 {
        return Ok(1.0);
    }
    for pair in FADER_POINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if db <= b.1 {
            let va = a.0 + (b.0 - a.0) * (db - a.1) / (b.1 - a.1);
            return Ok((va / 127.0).clamp(0.0, 1.0));
        }
    }
    Ok(1.0)
}

/// Pan percent -100..100 for a wire value 00..4A.
pub fn pan_from_va(va: u8) -> f32 {
    (f32::from(va) - 37.0) * 100.0 / 37.0
}

/// Wire value 00..4A for a pan percent -100..100.
pub fn pan_to_va(pan: f32) -> anyhow::Result<u8> {
    anyhow::ensure!(
        pan.is_finite() && (-100.0..=100.0).contains(&pan),
        "qu: pan {pan} out of range -100..100"
    );
    Ok(((pan / 100.0 * 37.0 + 37.0)
        .round()
        .clamp(0.0, 74.0)) as u8)
}
