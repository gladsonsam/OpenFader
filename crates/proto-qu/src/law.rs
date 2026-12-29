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
    if db < FADER_POINTS[0].1 {
        return Ok(0.0);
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

/// Value between two known points, `x` and `y` both in rising order.
fn between(points: &[(f32, f32)], x: f32) -> f32 {
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if x <= b.0 {
            return a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
        }
    }
    points.last().map_or(0.0, |point| point.1)
}

/// Value of a raw number on a scale of straight lines between points.
pub fn from_points(points: &[(f32, f32)], raw: u8) -> f32 {
    between(points, f32::from(raw))
}

/// Nearest raw number on a scale of straight lines between rising points.
pub fn to_points(points: &[(f32, f32)], value: f32) -> u8 {
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if value <= b.1 {
            return (a.0 + (b.0 - a.0) * (value - a.1) / (b.1 - a.1)).round() as u8;
        }
    }
    points.last().map_or(0, |point| point.0 as u8)
}

/// Value of a raw number on a scale of equal ratios per step.
pub fn from_log(min: f32, max: f32, raw: u8) -> f32 {
    min * (max / min).powf(f32::from(raw) / 127.0)
}

/// Nearest raw number on a scale of equal ratios per step.
pub fn to_log(min: f32, max: f32, value: f32) -> u8 {
    ((value / min).ln() / (max / min).ln() * 127.0)
        .round()
        .clamp(0.0, 127.0) as u8
}

/// Stands for an infinite ratio, the last step of the compressor.
pub const LIMIT_RATIO: f32 = 101.0;
/// The compressor's seventeen fixed ratio steps.
const COMP_RATIOS: [f32; 17] = [
    1.0,
    1.05,
    1.1,
    1.2,
    1.3,
    1.4,
    1.6,
    1.8,
    2.0,
    2.2,
    2.6,
    3.2,
    4.0,
    5.0,
    6.0,
    10.0,
    LIMIT_RATIO,
];

fn ratio_step(index: usize) -> u8 {
    (index as f32 * 127.0 / 16.0).round() as u8
}

fn nearest_ratio_step(raw: u8) -> usize {
    let mut best = 0;
    let mut best_gap = u8::MAX;
    for (index, _) in COMP_RATIOS.iter().enumerate() {
        let gap = raw.abs_diff(ratio_step(index));
        if gap < best_gap {
            best = index;
            best_gap = gap;
        }
    }
    best
}

/// Compression ratio of a raw number. Values between steps read as the nearest.
pub fn ratio(raw: u8) -> f32 {
    COMP_RATIOS[nearest_ratio_step(raw)]
}

/// Nearest raw number of a compression ratio.
pub fn ratio_raw(ratio: f32) -> u8 {
    let mut best = 0;
    let mut best_gap = f32::INFINITY;
    for (index, step) in COMP_RATIOS.iter().enumerate() {
        let gap = (step - ratio).abs();
        if gap < best_gap {
            best = index;
            best_gap = gap;
        }
    }
    ratio_step(best)
}

/// Uniform one-interval detents between the ratio steps, for the engine.
pub fn ratio_detents() -> Vec<(f32, u16)> {
    COMP_RATIOS.windows(2).map(|pair| (pair[1], 1)).collect()
}

/// The 25 EQ widths in octaves, widest first.
const WIDTH_OCTAVES: [f32; 25] = [
    1.5,
    1.4,
    1.3,
    1.2,
    1.1,
    1.0,
    0.95,
    0.9,
    0.85,
    0.8,
    0.75,
    0.7,
    2.0 / 3.0,
    0.6,
    0.55,
    0.5,
    0.45,
    0.4,
    1.0 / 3.0,
    0.3,
    0.25,
    0.2,
    1.0 / 6.0,
    0.13,
    1.0 / 9.0,
];
/// True Q at the two ends of the width scale.
pub const EQ_Q_MIN: f32 = 0.919_803;
pub const EQ_Q_MAX: f32 = 12.981_047;

fn q_from_octaves(octaves: f32) -> f32 {
    let two = 2.0_f32.powf(octaves);
    two.sqrt() / (two - 1.0)
}

fn width_step(index: usize, edge: bool) -> u8 {
    if edge {
        ((index as f32 + 1.0) * 127.0 / 25.0).round() as u8
    } else {
        (index as f32 * 127.0 / 24.0).round() as u8
    }
}

fn nearest_width_step(raw: u8, edge: bool) -> usize {
    let mut best = 0;
    let mut best_gap = u8::MAX;
    for (index, _) in WIDTH_OCTAVES.iter().enumerate() {
        let gap = raw.abs_diff(width_step(index, edge));
        if gap < best_gap {
            best = index;
            best_gap = gap;
        }
    }
    best
}

/// Q of an EQ width raw value. `edge` is true for bands 1 and 4. Values
/// between steps read as the nearest.
pub fn eq_q(raw: u8, edge: bool) -> f32 {
    q_from_octaves(WIDTH_OCTAVES[nearest_width_step(raw, edge)])
}

/// Nearest raw value for an EQ Q. `edge` is true for bands 1 and 4.
pub fn eq_q_raw(q: f32, edge: bool) -> anyhow::Result<u8> {
    let room = 1e-3 * (EQ_Q_MAX - EQ_Q_MIN).min(1.0);
    anyhow::ensure!(
        q.is_finite() && (EQ_Q_MIN - room..=EQ_Q_MAX + room).contains(&q),
        "qu: Q {q} out of range {EQ_Q_MIN}..{EQ_Q_MAX}"
    );
    let mut best = 0;
    let mut best_gap = f32::INFINITY;
    for (index, octaves) in WIDTH_OCTAVES.iter().enumerate() {
        let gap = (q_from_octaves(*octaves) - q).abs();
        if gap < best_gap {
            best = index;
            best_gap = gap;
        }
    }
    Ok(width_step(best, edge))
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
    Ok(((pan / 100.0 * 37.0 + 37.0).round().clamp(0.0, 74.0)) as u8)
}
