//! Conversion formulas of the Soundcraft Ui. Pure functions.
//!
//! Sources: `PROTOCOL-core.md` sections 5 and 6;
//! `library/utils/value-converters/value-converters.ts:20-97`;
//! `maker-client.js:22373-22471`.

/// Fader position that is exactly 0 dB (`value-converters.ts:66-68`).
pub const ZERO_DB_POSITION: f32 = 0.764_705_9;

/// Linear amplitude for a fader position in 0..1
/// (`value-converters.ts:25-35`; `maker-client.js:22379-22388`).
pub fn fader_linear(position: f32) -> f32 {
    let v = f64::from(position);
    let p = v
        * (23.90844819639692
            + v * (-26.23877598214595 + (12.195249692570245 - 0.4878099877028098 * v) * v));
    let shape = if v < 0.055 {
        (28.559933214452666 * v).sin()
    } else {
        1.0
    };
    (2.676529517952372e-4 * p.exp() * shape) as f32
}

/// Fader position in 0..1 to dB. Position 0 is silent (`-inf`).
/// Source: `value-converters.ts:84-97`.
pub fn fader_db(position: f32) -> f32 {
    let linear = f64::from(fader_linear(position));
    if linear < 1e-10 {
        f32::NEG_INFINITY
    } else {
        (20.0 * linear.log10()) as f32
    }
}

/// dB to fader position in 0..1. `<= -200 dB` is 0 and `>= 10 dB` is 1.
/// Source: `value-converters.ts:42-85`.
pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    if db.is_nan() {
        anyhow::bail!("soundcraft-ui: fader dB is not a number");
    }
    if db <= -200.0 {
        return Ok(0.0);
    }
    if db >= 10.0 {
        return Ok(1.0);
    }
    let target = 10.0_f64.powf(f64::from(db) / 20.0);
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    for _ in 0..128 {
        let mid = 0.5 * (low + high);
        if f64::from(fader_linear(mid as f32)) > target {
            high = mid;
        } else {
            low = mid;
        }
    }
    Ok((0.5 * (low + high)) as f32)
}

/// Pan position 0..1 to -100..100, truncated toward zero
/// (`maker-client.js:22373-22378`).
pub fn pan_from_position(position: f32) -> f32 {
    let v = f64::from(position.clamp(0.0, 1.0));
    (200.0 * v - 100.0).trunc() as f32
}

/// Pan -100..100 to position 0..1 (`maker-client.js:22376-22378`).
pub fn pan_to_position(pan: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        pan.is_finite() && (-100.0..=100.0).contains(&pan),
        "soundcraft-ui: pan {pan} out of range -100..100"
    );
    Ok(((pan + 100.0) / 200.0).clamp(0.0, 1.0))
}

/// Gain position 0..1 to dB with the model's dB bounds
/// (`PROTOCOL-core.md` sections 6 and 10).
pub fn gain_db(position: f32, min_db: f32, max_db: f32) -> f32 {
    min_db + (max_db - min_db) * position.clamp(0.0, 1.0)
}

/// Gain dB to position 0..1 with the model's dB bounds.
pub fn gain_position(db: f32, min_db: f32, max_db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && db >= min_db && db <= max_db,
        "soundcraft-ui: gain {db} out of range {min_db}..{max_db} dB"
    );
    Ok((db - min_db) / (max_db - min_db))
}

/// Delay stored seconds to milliseconds (`value-converters.ts:14-20`).
pub fn delay_ms(seconds: f32) -> f32 {
    seconds * 1000.0
}

/// Delay milliseconds to stored seconds. The caller checks the strip maximum.
pub fn delay_seconds(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (0.0..=500.0).contains(&ms),
        "soundcraft-ui: delay {ms} ms out of range"
    );
    Ok(ms / 1000.0)
}
