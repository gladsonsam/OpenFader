//! Conversion formulas of the StudioLive Series III. Pure functions.

pub const FLOOR_DB: f32 = -84.0;
pub const TOP_DB: f32 = 10.0;
pub const SEND_FLOOR_DB: f32 = -90.0;
pub const UNITY_POSITION: f32 = 0.733_590_8;

/// Fader position in 0..1 to dB. Position 0 is off.
pub fn fader_db(position: f32) -> f32 {
    if !position.is_finite() || position <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let p = f64::from(position.min(1.0));
    let unity = f64::from(UNITY_POSITION);
    if p < unity {
        let db = 57.98 * (p / unity).log10();
        db.max(f64::from(FLOOR_DB)) as f32
    } else {
        (f64::from(TOP_DB) * (p - unity) / (1.0 - unity)) as f32
    }
}

/// dB to fader position in 0..1. At or below the floor the fader is off.
pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(db.is_finite(), "studiolive: fader dB is not a number");
    if db <= FLOOR_DB {
        return Ok(0.0);
    }
    if db >= TOP_DB {
        return Ok(1.0);
    }
    let unity = f64::from(UNITY_POSITION);
    if db < 0.0 {
        let position = unity * 10_f64.powf(f64::from(db) / 57.98);
        Ok(position as f32)
    } else {
        Ok((unity + f64::from(db) / f64::from(TOP_DB) * (1.0 - unity)) as f32)
    }
}

/// Send level position 0..1 to dB. Top is +10 dB, silence is -90 dB.
pub fn send_db(position: f32) -> f32 {
    let db = fader_db(position);
    if db.is_finite() {
        db.max(SEND_FLOOR_DB)
    } else {
        SEND_FLOOR_DB
    }
}

/// Send level dB to position 0..1. The bottom is off.
pub fn send_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (SEND_FLOOR_DB..=TOP_DB).contains(&db),
        "studiolive: send level {db} dB out of range {SEND_FLOOR_DB}..{TOP_DB}"
    );
    if db <= FLOOR_DB {
        return Ok(0.0);
    }
    db_to_position(db)
}

/// Pan position 0..1 to -100..100.
pub fn pan_from_position(position: f32) -> f32 {
    let pan = 200.0 * f64::from(position.clamp(0.0, 1.0)) - 100.0;
    ((pan * 100.0).round() / 100.0) as f32
}

/// Pan -100..100 to position 0..1.
pub fn pan_to_position(pan: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        pan.is_finite() && (-100.0..=100.0).contains(&pan),
        "studiolive: pan {pan} out of range -100..100"
    );
    Ok((f64::from(pan) + 100.0) as f32 / 200.0)
}

pub const GAIN_MAX_DB: f32 = 60.0;

/// Preamp gain position 0..1 to dB.
pub fn gain_db(position: f32) -> f32 {
    GAIN_MAX_DB * position.clamp(0.0, 1.0)
}

/// Preamp gain dB to position 0..1.
pub fn gain_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (0.0..=GAIN_MAX_DB).contains(&db),
        "studiolive: gain {db} out of range 0..{GAIN_MAX_DB} dB"
    );
    Ok(db / GAIN_MAX_DB)
}

pub const HPF_MIN_HZ: f32 = 24.0;
pub const HPF_MAX_HZ: f32 = 1008.0;

/// High-pass position 0..1 to Hz. Position 0 is off, shown at the lowest end.
pub fn hpf_hz(position: f32) -> f32 {
    if !position.is_finite() || position <= 0.0 {
        return HPF_MIN_HZ;
    }
    let p = f64::from(position.min(1.0));
    (f64::from(HPF_MIN_HZ) * 42.0_f64.powf(p)) as f32
}

/// High-pass Hz to position 0..1.
pub fn hpf_position(hz: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        hz.is_finite(),
        "studiolive: high-pass frequency is not a number"
    );
    anyhow::ensure!(
        (HPF_MIN_HZ..=HPF_MAX_HZ).contains(&hz),
        "studiolive: high-pass {hz} Hz out of range {HPF_MIN_HZ}..{HPF_MAX_HZ}"
    );
    if hz <= HPF_MIN_HZ {
        return Ok(0.0);
    }
    let position = (f64::from(hz) / f64::from(HPF_MIN_HZ)).ln() / 42.0_f64.ln();
    Ok(position as f32)
}

pub const DELAY_MAX_MS: f32 = 85.0;

/// Delay position 0..1 to milliseconds.
pub fn delay_ms(position: f32) -> f32 {
    DELAY_MAX_MS * position.clamp(0.0, 1.0)
}

/// Delay milliseconds to position 0..1.
pub fn delay_position(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (0.0..=DELAY_MAX_MS).contains(&ms),
        "studiolive: delay {ms} ms out of range 0..{DELAY_MAX_MS}"
    );
    Ok(ms / DELAY_MAX_MS)
}

pub const EQ_GAIN_MAX_DB: f32 = 15.0;
pub const EQ_FREQ_MIN_HZ: f32 = 36.0;
pub const EQ_FREQ_MAX_HZ: f32 = 18_000.0;
pub const EQ_Q_MIN: f32 = 0.10;
pub const EQ_Q_MAX: f32 = 10.0;

/// EQ gain position 0..1 to -15..+15 dB.
pub fn eq_gain_db(position: f32) -> f32 {
    (position.clamp(0.0, 1.0) - 0.5) * 30.0
}

/// EQ gain dB to position 0..1.
pub fn eq_gain_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (-EQ_GAIN_MAX_DB..=EQ_GAIN_MAX_DB).contains(&db),
        "studiolive: EQ gain {db} dB out of range -15..15"
    );
    Ok(db / 30.0 + 0.5)
}

/// EQ frequency position 0..1 to 36 Hz..18 kHz.
pub fn eq_freq_hz(position: f32) -> f32 {
    let p = f64::from(position.clamp(0.0, 1.0));
    (f64::from(EQ_FREQ_MIN_HZ) * 500_f64.powf(p)) as f32
}

/// EQ frequency Hz to position 0..1.
pub fn eq_freq_position(hz: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        hz.is_finite() && (EQ_FREQ_MIN_HZ..=EQ_FREQ_MAX_HZ).contains(&hz),
        "studiolive: EQ frequency {hz} Hz out of range 36..18000"
    );
    let position = (f64::from(hz) / f64::from(EQ_FREQ_MIN_HZ)).ln() / 500_f64.ln();
    Ok(position as f32)
}

/// EQ Q position 0..1 to 0.10..10, clamped at the ends.
pub fn eq_q(position: f32) -> f32 {
    let p = f64::from(position.clamp(0.0, 1.0));
    let q = 0.0272 * 522_f64.powf(p);
    q.clamp(f64::from(EQ_Q_MIN), f64::from(EQ_Q_MAX)) as f32
}

/// EQ Q to position 0..1.
pub fn eq_q_position(q: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        q.is_finite() && (EQ_Q_MIN..=EQ_Q_MAX).contains(&q),
        "studiolive: EQ Q {q} out of range 0.10..10"
    );
    let position = (f64::from(q) / 0.0272).ln() / 522_f64.ln();
    Ok(position.clamp(0.0, 1.0) as f32)
}

/// EQ filter shape of the standard model. 1 is low shelf, 2 bell, 4 high shelf.
pub fn eq_type_from_position(position: f32) -> anyhow::Result<f32> {
    let p = position.clamp(0.0, 1.0);
    let raw = f64::from(p) * 3.0;
    let index = raw.round();
    anyhow::ensure!(
        (raw - index).abs() <= 0.15,
        "studiolive: EQ filter type {p} is not a supported setting"
    );
    match index as i32 {
        1 => Ok(1.0),
        2 => Ok(4.0),
        3 => Ok(2.0),
        _ => anyhow::bail!("studiolive: low-pass EQ filter type is not supported"),
    }
}

/// Position of an EQ filter shape in the standard model.
pub fn eq_type_position(shape: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        shape.is_finite(),
        "studiolive: EQ filter type is not a number"
    );
    let index = if (shape - 1.0).abs() < 0.01 {
        1.0
    } else if (shape - 4.0).abs() < 0.01 {
        2.0
    } else if (shape - 2.0).abs() < 0.01 {
        3.0
    } else {
        anyhow::bail!("studiolive: EQ filter type {shape} is not supported");
    };
    Ok(index / 3.0)
}

pub const LIMIT_RATIO: f32 = 101.0;

const GATE_RANGE_ANCHORS: [(f32, f32); 16] = [
    (0.0, -84.0),
    (0.1, -67.29),
    (0.25, -46.5),
    (0.5, -21.0),
    (0.55, -17.43),
    (0.6, -14.29),
    (0.625, -14.0),
    (0.65, -11.57),
    (0.7, -9.43),
    (0.75, -6.6),
    (0.8, -5.38),
    (0.85, -4.62),
    (0.875, -4.23),
    (0.9, -3.5),
    (0.95, -1.43),
    (1.0, 0.0),
];

const GATE_ATTACK_ANCHORS: [(f32, f32); 7] = [
    (0.0, 0.02),
    (0.01, 0.02),
    (0.1, 0.10),
    (0.25, 0.47),
    (0.5, 5.0),
    (0.75, 50.1),
    (1.0, 500.0),
];

fn anchor_value(anchors: &[(f32, f32)], position: f32) -> f32 {
    let p = position.clamp(0.0, 1.0);
    if p <= anchors[0].0 {
        return anchors[0].1;
    }
    let last = anchors[anchors.len() - 1];
    if p >= last.0 {
        return last.1;
    }
    for pair in anchors.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        if p <= right.0 {
            let span = right.0 - left.0;
            let t = if span <= 0.0 {
                0.0
            } else {
                (p - left.0) / span
            };
            return left.1 + t * (right.1 - left.1);
        }
    }
    last.1
}

fn anchor_position(anchors: &[(f32, f32)], value: f32) -> f32 {
    let first = anchors[0];
    if value <= first.1.min(anchors[anchors.len() - 1].1) {
        return first.0;
    }
    let last = anchors[anchors.len() - 1];
    if value >= last.1.max(first.1) {
        return last.0;
    }
    for pair in anchors.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        let (low, high) = if left.1 <= right.1 {
            (left, right)
        } else {
            (right, left)
        };
        if value >= low.1 && value <= high.1 {
            let span = high.1 - low.1;
            let t = if span <= 0.0 {
                0.0
            } else {
                (value - low.1) / span
            };
            return low.0 + t * (high.0 - low.0);
        }
    }
    last.0
}

/// Gate threshold wire 0..1 to -84..0 dB.
pub fn gate_threshold_db(position: f32) -> f32 {
    (position.clamp(0.0, 1.0) - 1.0) * 84.0
}

/// Gate threshold dB to wire 0..1.
pub fn gate_threshold_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (-84.0..=0.0).contains(&db),
        "studiolive: gate threshold {db} dB out of range -84..0"
    );
    Ok(db / 84.0 + 1.0)
}

/// Gate range wire 0..1 to the measured reduction, 84..0 dB.
pub fn gate_range_db(position: f32) -> f32 {
    0.0 - anchor_value(&GATE_RANGE_ANCHORS, position)
}

/// Gate range reduction to wire 0..1.
pub fn gate_range_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (0.0..=84.0).contains(&db),
        "studiolive: gate range {db} dB out of range 0..84"
    );
    Ok(anchor_position(&GATE_RANGE_ANCHORS, -db))
}

/// Gate attack wire 0..1 to the measured time table.
pub fn gate_attack_ms(position: f32) -> f32 {
    anchor_value(&GATE_ATTACK_ANCHORS, position)
}

/// Gate attack time to wire 0..1.
pub fn gate_attack_position(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (0.02..=500.0).contains(&ms),
        "studiolive: gate attack {ms} ms out of range 0.02..500"
    );
    Ok(anchor_position(&GATE_ATTACK_ANCHORS, ms))
}

/// Gate release wire 0..1 to 50..2000 ms.
pub fn gate_release_ms(position: f32) -> f32 {
    let p = f64::from(position.clamp(0.0, 1.0));
    (50.0 + 1950.0 * p.powf(1.583)) as f32
}

/// Gate release time to wire 0..1.
pub fn gate_release_position(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (50.0..=2000.0).contains(&ms),
        "studiolive: gate release {ms} ms out of range 50..2000"
    );
    let p = ((f64::from(ms) - 50.0) / 1950.0).powf(1.0 / 1.583);
    Ok(p as f32)
}

/// Compressor threshold wire 0..1 to -56..0 dB.
pub fn comp_threshold_db(position: f32) -> f32 {
    (position.clamp(0.0, 1.0) - 1.0) * 56.0
}

/// Compressor threshold dB to wire 0..1.
pub fn comp_threshold_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (-56.0..=0.0).contains(&db),
        "studiolive: compressor threshold {db} dB out of range -56..0"
    );
    Ok(db / 56.0 + 1.0)
}

/// Compressor makeup wire 0..1 to 0..28 dB.
pub fn comp_makeup_db(position: f32) -> f32 {
    position.clamp(0.0, 1.0) * 28.0
}

/// Compressor makeup dB to wire 0..1.
pub fn comp_makeup_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (0.0..=28.0).contains(&db),
        "studiolive: compressor makeup {db} dB out of range 0..28"
    );
    Ok(db / 28.0)
}

fn comp_ratio_at(position: f64) -> f64 {
    if position <= 0.0 {
        return 1.0;
    }
    if position >= 1.0 {
        return f64::from(LIMIT_RATIO);
    }
    let x = (position / (1.0 - position)).ln();
    let ratio = 1.0 + (-0.0647 + 0.9332 * x - 0.0481 * x * x).exp();
    ratio.clamp(1.0, f64::from(LIMIT_RATIO))
}

/// Compressor ratio wire 0..1 to the calibrated ratio curve.
pub fn comp_ratio(position: f32) -> f32 {
    comp_ratio_at(f64::from(position.clamp(0.0, 1.0))) as f32
}

/// Compressor ratio to wire 0..1.
pub fn comp_ratio_position(ratio: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ratio.is_finite() && (1.0..=LIMIT_RATIO).contains(&ratio),
        "studiolive: compressor ratio {ratio} out of range 1..{LIMIT_RATIO}"
    );
    if ratio <= 1.0 {
        return Ok(0.0);
    }
    if ratio >= LIMIT_RATIO {
        return Ok(1.0);
    }
    let target = f64::from(ratio);
    let hi = 0.99_f64;
    let max_finite = comp_ratio_at(hi);
    if target >= max_finite {
        return Ok(1.0);
    }
    let (mut low, mut high) = (0.0_f64, hi);
    for _ in 0..48 {
        let mid = (low + high) / 2.0;
        if comp_ratio_at(mid) < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(((low + high) / 2.0) as f32)
}

/// Compressor attack wire 0..1 to 0.2..150 ms.
pub fn comp_attack_ms(position: f32) -> f32 {
    let p = f64::from(position.clamp(0.0, 1.0));
    (0.2 + 149.8 * p.powf(2.922)) as f32
}

/// Compressor attack time to wire 0..1.
pub fn comp_attack_position(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (0.2..=150.0).contains(&ms),
        "studiolive: compressor attack {ms} ms out of range 0.2..150"
    );
    let p = ((f64::from(ms) - 0.2) / 149.8).powf(1.0 / 2.922);
    Ok(p as f32)
}

/// Compressor release wire 0..1 to 2.5..900 ms.
pub fn comp_release_ms(position: f32) -> f32 {
    let p = f64::from(position.clamp(0.0, 1.0));
    (2.5 + 897.5 * p.powf(2.605)) as f32
}

/// Compressor release time to wire 0..1.
pub fn comp_release_position(ms: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        ms.is_finite() && (2.5..=900.0).contains(&ms),
        "studiolive: compressor release {ms} ms out of range 2.5..900"
    );
    let p = ((f64::from(ms) - 2.5) / 897.5).powf(1.0 / 2.605);
    Ok(p as f32)
}

/// Limiter threshold wire 0..1 to -28..0 dB.
pub fn limiter_threshold_db(position: f32) -> f32 {
    (position.clamp(0.0, 1.0) - 1.0) * 28.0
}

/// Limiter threshold dB to wire 0..1.
pub fn limiter_threshold_position(db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        db.is_finite() && (-28.0..=0.0).contains(&db),
        "studiolive: limiter threshold {db} dB out of range -28..0"
    );
    Ok(db / 28.0 + 1.0)
}

/// Key filter wire 0..1 to Hz, with zero off.
pub fn keyfilter_hz(position: f32) -> f32 {
    let p = position.clamp(0.0, 1.0);
    if p <= 0.0 {
        return 0.0;
    }
    let hz = 40.0 * 400_f64.powf(f64::from(p));
    hz.min(16_000.0) as f32
}

/// Key filter Hz to wire 0..1, with zero off.
pub fn keyfilter_position(hz: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(
        hz.is_finite() && (0.0..=16_000.0).contains(&hz) && (hz == 0.0 || hz >= 40.0),
        "studiolive: key filter {hz} Hz out of range 0 or 40..16000"
    );
    if hz == 0.0 {
        return Ok(0.0);
    }
    let position = (f64::from(hz) / 40.0).ln() / 400_f64.ln();
    Ok(position.clamp(0.0, 1.0) as f32)
}
