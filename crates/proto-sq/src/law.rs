//! Conversion scales of the SQ. Pure functions.

/// Quietest non-off level the mixer reports, in dB.
pub const FLOOR_DB: f32 = -89.0;
/// Loudest level the mixer takes, in dB.
pub const TOP_DB: f32 = 10.0;
/// Position and dB points of the app fader law.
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
const ROOM: f32 = 1e-3;

/// Fader position in 0..1 to dB. Position 0 is silent.
pub fn fader_db(position: f32) -> f32 {
    if !position.is_finite() || position <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let position = position.clamp(0.0, 1.0);
    if position < FADER_POINTS[0].0 {
        return FADER_POINTS[0].1;
    }
    for pair in FADER_POINTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if position <= b.0 {
            return a.1 + (b.1 - a.1) * (position - a.0) / (b.0 - a.0);
        }
    }
    TOP_DB
}

/// Fader position in 0..1 to dB. Position 0 is off.
pub fn position_to_db(position: f32) -> anyhow::Result<f32> {
    if !position.is_finite() {
        anyhow::bail!("sq: fader position is not a number");
    }
    if !((-ROOM)..=(1.0 + ROOM)).contains(&position) {
        anyhow::bail!("sq: fader position {position} out of range 0..1");
    }
    let position = position.clamp(0.0, 1.0);
    if position <= 0.0 {
        return Ok(f32::NEG_INFINITY);
    }
    Ok(fader_db(position))
}

/// dB to fader position in 0..1. A level below the quietest point is off.
pub fn db_to_position(db: f32) -> anyhow::Result<f32> {
    if db.is_nan() {
        anyhow::bail!("sq: fader dB is not a number");
    }
    if !db.is_finite() {
        return Ok(if db.is_sign_negative() { 0.0 } else { 1.0 });
    }
    if db < FADER_POINTS[0].1 {
        return Ok(0.0);
    }
    if db >= TOP_DB {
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

/// Which of the two desk level tables the mixer uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireLaw {
    Audio,
    Linear,
}

/// What the incoming levels have proved about the desk table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LawProof {
    #[default]
    Unknown,
    Audio,
    Linear,
}

impl LawProof {
    /// The table to decode and encode with until something else is proved.
    pub fn current(self) -> WireLaw {
        match self {
            LawProof::Linear => WireLaw::Linear,
            LawProof::Unknown | LawProof::Audio => WireLaw::Audio,
        }
    }

    /// Note one 14-bit level value. Returns a proof when this value settles it.
    pub fn observe(self, vc: u8, vf: u8) -> Option<LawProof> {
        if self == LawProof::Linear {
            return None;
        }
        if (vc == 0 && vf == 0) || (vc == 0x7F && vf == 0x7F) {
            return None;
        }
        if vf != 0 && vf != 0x40 {
            return Some(LawProof::Linear);
        }
        (self == LawProof::Unknown).then_some(LawProof::Audio)
    }
}

const LINEAR_POINTS: &[(u16, f32)] = &[
    (0x1216, -89.0),
    (0x13F1, -85.0),
    (0x1642, -80.0),
    (0x1894, -75.0),
    (0x1AE5, -70.0),
    (0x1D37, -65.0),
    (0x1F89, -60.0),
    (0x21DA, -55.0),
    (0x242C, -50.0),
    (0x267D, -45.0),
    (0x28CF, -40.0),
    (0x29BC, -38.0),
    (0x2AAA, -36.0),
    (0x2B21, -35.0),
    (0x2B97, -34.0),
    (0x2C0E, -33.0),
    (0x2C85, -32.0),
    (0x2CFC, -31.0),
    (0x2D72, -30.0),
    (0x2DE9, -29.0),
    (0x2E60, -28.0),
    (0x2ED6, -27.0),
    (0x2F4D, -26.0),
    (0x2FC4, -25.0),
    (0x303B, -24.0),
    (0x30B1, -23.0),
    (0x3128, -22.0),
    (0x319F, -21.0),
    (0x3216, -20.0),
    (0x328C, -19.0),
    (0x3303, -18.0),
    (0x337A, -17.0),
    (0x33F0, -16.0),
    (0x3467, -15.0),
    (0x34DE, -14.0),
    (0x3555, -13.0),
    (0x35CB, -12.0),
    (0x3642, -11.0),
    (0x36B9, -10.0),
    (0x372F, -9.0),
    (0x37A6, -8.0),
    (0x381D, -7.0),
    (0x3894, -6.0),
    (0x390A, -5.0),
    (0x3981, -4.0),
    (0x39F8, -3.0),
    (0x3A6F, -2.0),
    (0x3AE5, -1.0),
    (0x3B5C, 0.0),
    (0x3BD3, 1.0),
    (0x3C49, 2.0),
    (0x3CC0, 3.0),
    (0x3D37, 4.0),
    (0x3DAE, 5.0),
    (0x3E24, 6.0),
    (0x3E9B, 7.0),
    (0x3F12, 8.0),
    (0x3F88, 9.0),
    (0x3FFF, 10.0),
];

const AUDIO_POINTS: &[(u16, f32)] = &[
    (0x00C0, -89.0),
    (0x0100, -85.0),
    (0x0140, -80.0),
    (0x01C0, -75.0),
    (0x0200, -70.0),
    (0x0280, -65.0),
    (0x0300, -60.0),
    (0x0380, -55.0),
    (0x0400, -50.0),
    (0x0600, -45.0),
    (0x07C0, -40.0),
    (0x0940, -38.0),
    (0x0AC0, -36.0),
    (0x0B80, -35.0),
    (0x0C80, -34.0),
    (0x0D40, -33.0),
    (0x0E00, -32.0),
    (0x0EC0, -31.0),
    (0x0F80, -30.0),
    (0x1040, -29.0),
    (0x1100, -28.0),
    (0x11C0, -27.0),
    (0x1280, -26.0),
    (0x1340, -25.0),
    (0x1440, -24.0),
    (0x1500, -23.0),
    (0x15C0, -22.0),
    (0x1680, -21.0),
    (0x1740, -20.0),
    (0x1800, -19.0),
    (0x18C0, -18.0),
    (0x1980, -17.0),
    (0x1A40, -16.0),
    (0x1B00, -15.0),
    (0x1C00, -14.0),
    (0x1CC0, -13.0),
    (0x1D80, -12.0),
    (0x1E40, -11.0),
    (0x1F00, -10.0),
    (0x20C0, -9.0),
    (0x2240, -8.0),
    (0x2400, -7.0),
    (0x2580, -6.0),
    (0x2740, -5.0),
    (0x2940, -4.0),
    (0x2B40, -3.0),
    (0x2D00, -2.0),
    (0x2F00, -1.0),
    (0x3100, 0.0),
    (0x32C0, 1.0),
    (0x3480, 2.0),
    (0x3640, 3.0),
    (0x3800, 4.0),
    (0x39C0, 5.0),
    (0x3AC0, 6.0),
    (0x3C00, 7.0),
    (0x3D40, 8.0),
    (0x3E80, 9.0),
    (0x3FC0, 10.0),
];

const PAN_POINTS: &[(u16, f32)] = &[
    (0x0000, -100.0),
    (0x0333, -90.0),
    (0x0666, -80.0),
    (0x0999, -70.0),
    (0x0CCC, -60.0),
    (0x0FFF, -50.0),
    (0x1332, -40.0),
    (0x1665, -30.0),
    (0x1998, -20.0),
    (0x1B32, -15.0),
    (0x1CCB, -10.0),
    (0x1E65, -5.0),
    (0x1FFF, 0.0),
    (0x2198, 5.0),
    (0x2332, 10.0),
    (0x24CB, 15.0),
    (0x2665, 20.0),
    (0x2998, 30.0),
    (0x2CCB, 40.0),
    (0x2FFF, 50.0),
    (0x3332, 60.0),
    (0x3665, 70.0),
    (0x3998, 80.0),
    (0x3CCB, 90.0),
    (0x3FFF, 100.0),
];

fn level_points(law: WireLaw) -> &'static [(u16, f32)] {
    match law {
        WireLaw::Audio => AUDIO_POINTS,
        WireLaw::Linear => LINEAR_POINTS,
    }
}

/// Level in dB for a 14-bit wire value. `None` is off.
pub fn level_db(law: WireLaw, raw: u16) -> Option<f32> {
    let points = level_points(law);
    let first = points.first()?;
    if raw < first.0 {
        return None;
    }
    let mut previous = *first;
    for &point in points.iter().skip(1) {
        if raw <= point.0 {
            return Some(
                previous.1
                    + (point.1 - previous.1) * (raw - previous.0) as f32
                        / (point.0 - previous.0) as f32,
            );
        }
        previous = point;
    }
    Some(TOP_DB)
}

/// 14-bit wire value for a level in dB. Off is zero.
pub fn level_wire(law: WireLaw, db: f32) -> u16 {
    let points = level_points(law);
    let Some(first) = points.first().copied() else {
        return 0;
    };
    let last = points.last().copied().unwrap_or(first);
    if !db.is_finite() || db < first.1 {
        return 0;
    }
    if db >= last.1 {
        return last.0;
    }
    let mut previous = first;
    for &point in points.iter().skip(1) {
        if db <= point.1 {
            let value = f64::from(previous.0)
                + f64::from(point.0 - previous.0) * f64::from(db - previous.1)
                    / f64::from(point.1 - previous.1);
            return (value.round() as i64).clamp(0, 0x3FFF) as u16;
        }
        previous = point;
    }
    last.0
}

/// Pan in -1..1 for a 14-bit wire value.
pub fn pan_from_wire(raw: u16) -> f32 {
    let raw = raw.min(0x3FFF);
    let mut previous = PAN_POINTS[0];
    for &point in PAN_POINTS.iter().skip(1) {
        if raw <= point.0 {
            let percent = previous.1
                + (point.1 - previous.1) * (raw - previous.0) as f32
                    / (point.0 - previous.0) as f32;
            return (percent / 100.0).clamp(-1.0, 1.0);
        }
        previous = point;
    }
    1.0
}

/// 14-bit wire value for pan in -1..1.
pub fn pan_to_wire(pan: f32) -> u16 {
    let percent = pan.clamp(-1.0, 1.0) * 100.0;
    let mut previous = PAN_POINTS[0];
    for &point in PAN_POINTS.iter().skip(1) {
        if percent <= point.1 {
            let value = f64::from(previous.0)
                + f64::from(point.0 - previous.0) * f64::from(percent - previous.1)
                    / f64::from(point.1 - previous.1);
            return (value.round() as i64).clamp(0, 0x3FFF) as u16;
        }
        previous = point;
    }
    0x3FFF
}
