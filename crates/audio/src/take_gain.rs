//! Non-destructive take playback/export gain. Raw PCM is never rewritten.
use crate::{invalid, TakeManifest};
use std::io;

pub fn validate_db(db: f64) -> io::Result<f64> {
    if !db.is_finite() || !(-24.0..=36.0).contains(&db) {
        return Err(invalid("audio gain must be between -24 and +36 dB"));
    }
    Ok(db)
}
pub fn linear(manifest: &TakeManifest) -> io::Result<f64> {
    let db = match manifest.metadata.get("audio_gain_db") {
        None => 0.0,
        Some(value) => value
            .as_f64()
            .ok_or_else(|| invalid("invalid audio gain"))?,
    };
    Ok(10f64.powf(validate_db(db)? / 20.0))
}
pub fn pcm24(value: i32, gain: f64) -> i32 {
    (f64::from(value) * gain)
        .round()
        .clamp(-8_388_608.0, 8_388_607.0) as i32
}
pub fn block(bytes: &mut [u8], gain: f64) {
    if gain == 1.0 {
        return;
    }
    for b in bytes.as_chunks_mut::<3>().0 {
        let value = i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 == 0 { 0 } else { 255 }]);
        b.copy_from_slice(&pcm24(value, gain).to_le_bytes()[..3]);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gain_preserves_unity_and_saturates_both_polarities() {
        assert_eq!(pcm24(-8_388_608, 1.0), -8_388_608);
        assert_eq!(pcm24(123_456, 2.0), 246_912);
        assert_eq!(pcm24(8_000_000, 2.0), 8_388_607);
        assert_eq!(pcm24(-8_000_000, 2.0), -8_388_608);
        assert!(validate_db(f64::NAN).is_err());
        assert!(validate_db(37.0).is_err());
        let mut b = vec![0, 0, 128, 255, 255, 127];
        let raw = b.clone();
        block(&mut b, 1.0);
        assert_eq!(b, raw);
    }
}
