//! Scales of straight lines between measured points, both sides rising.

/// The value at `x`, held at both ends.
pub fn value_at<X: Copy + Into<f32>>(points: &[(X, f32)], x: f32) -> f32 {
    follow(points.iter().map(|&(x, y)| (x.into(), y)), x)
}

/// The place where the scale has this value, held at both ends.
pub fn place_of<X: Copy + Into<f32>>(points: &[(X, f32)], value: f32) -> f32 {
    follow(points.iter().map(|&(x, y)| (y, x.into())), value)
}

fn follow(points: impl Iterator<Item = (f32, f32)>, x: f32) -> f32 {
    let mut before: Option<(f32, f32)> = None;
    for (to, y) in points {
        if x <= to {
            return before.map_or(y, |(from, start)| start + (y - start) * (x - from) / (to - from));
        }
        before = Some((to, y));
    }
    before.map_or(0.0, |(_, y)| y)
}

/// Fader position in 0..1 to dB on a scale of positions and dB. Position 0 is off.
pub fn fader_db(points: &[(f32, f32)], position: f32) -> f32 {
    if position > 0.0 {
        value_at(points, position)
    } else {
        f32::NEG_INFINITY
    }
}

/// dB to fader position in 0..1. Below the scale the fader is off.
pub fn fader_position(points: &[(f32, f32)], db: f32) -> anyhow::Result<f32> {
    anyhow::ensure!(!db.is_nan(), "fader dB is not a number");
    let off = points.first().is_none_or(|lowest| db < lowest.1);
    Ok(if off { 0.0 } else { place_of(points, db) })
}
