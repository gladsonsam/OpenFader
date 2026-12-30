//! The few filters a suggestion is made of, to hear one before it is set.
use crate::invalid;
use serde::{Deserialize, Serialize};
use std::{f64::consts::TAU, io};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Filter {
    Bell { hz: f64, db: f64, q: f64 },
    LowCut { hz: f64 },
}

/// One track with filters, and what makes it as loud as without them.
#[derive(Clone, Debug, Deserialize)]
pub struct TrackEq {
    pub track: usize,
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub gain_db: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Section {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}
impl Section {
    pub(crate) fn new(filter: Filter, rate: u32) -> io::Result<Self> {
        let rate = f64::from(rate);
        let (hz, db, q) = match filter {
            Filter::Bell { hz, db, q } => (hz, db, q),
            Filter::LowCut { hz } => (hz, 0.0, std::f64::consts::FRAC_1_SQRT_2),
        };
        if !(10.0..rate * 0.45).contains(&hz)
            || !(-24.0..=24.0).contains(&db)
            || !(0.1..=40.0).contains(&q)
        {
            return Err(invalid("invalid filter"));
        }
        let w = TAU * hz / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b, a) = match filter {
            Filter::Bell { .. } => {
                let gain = 10f64.powf(db / 40.0);
                (
                    [1.0 + alpha * gain, -2.0 * cos, 1.0 - alpha * gain],
                    [1.0 + alpha / gain, -2.0 * cos, 1.0 - alpha / gain],
                )
            }
            Filter::LowCut { .. } => (
                [(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
        };
        Ok(Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [0.0; 2],
        })
    }
    fn next(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
    /// How much of the power at `hz` is left.
    pub(crate) fn power(&self, hz: f64, rate: u32) -> f64 {
        let w = TAU * hz / f64::from(rate);
        let square = |c0: f64, c1: f64, c2: f64| {
            let re = c0 + c1 * w.cos() + c2 * (2.0 * w).cos();
            let im = c1 * w.sin() + c2 * (2.0 * w).sin();
            re * re + im * im
        };
        square(self.b[0], self.b[1], self.b[2]) / square(1.0, self.a[0], self.a[1])
    }
}

/// [`TrackEq`] while it plays. Runs in the audio callback, so it allocates and
/// waits for nothing.
pub(crate) struct Player {
    pub(crate) track: usize,
    sections: Vec<Section>,
    gain: f64,
    /// How much of the filtered sound is heard, 0 to 1.
    wet: f64,
}
impl Player {
    pub(crate) fn new(eq: &TrackEq, rate: u32) -> io::Result<Self> {
        if eq.filters.len() > 8 || !(-24.0..=24.0).contains(&eq.gain_db) {
            return Err(invalid("invalid filters"));
        }
        Ok(Self {
            track: eq.track,
            sections: eq
                .filters
                .iter()
                .map(|filter| Section::new(*filter, rate))
                .collect::<io::Result<_>>()?,
            gain: 10f64.powf(eq.gain_db / 20.0),
            wet: 0.0,
        })
    }
    /// For another place in the take.
    pub(crate) fn reset(&mut self) {
        for section in &mut self.sections {
            section.z = [0.0; 2];
        }
    }
    /// The filters always run, so that switching does not click.
    pub(crate) fn next(&mut self, sample: f32, on: bool) -> f32 {
        let dry = f64::from(sample);
        let mut wet = dry;
        for section in &mut self.sections {
            wet = section.next(wet);
        }
        let step = if on { 1.0 / 1024.0 } else { -1.0 / 1024.0 };
        self.wet = (self.wet + step).clamp(0.0, 1.0);
        (dry + (wet * self.gain - dry) * self.wet) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(player: &mut Player, hz: f64, on: bool) -> f64 {
        let mut sum = 0.0;
        for n in 0..48_000 {
            let x = (TAU * hz * f64::from(n) / 48_000.0).sin() as f32;
            let y = f64::from(player.next(x, on));
            if n >= 24_000 {
                sum += y * y;
            }
        }
        10.0 * (sum / 12_000.0).log10()
    }

    #[test]
    fn filters_change_what_they_name_and_can_be_switched_off() {
        let eq = TrackEq {
            track: 0,
            filters: vec![
                Filter::Bell {
                    hz: 3350.0,
                    db: -7.0,
                    q: 3.0,
                },
                Filter::LowCut { hz: 100.0 },
            ],
            gain_db: 0.0,
        };
        let mut player = Player::new(&eq, 48_000).unwrap();
        assert!((level(&mut player, 3350.0, true) + 7.0).abs() < 0.1);
        assert!((level(&mut player, 100.0, true) + 3.0).abs() < 0.1);
        assert!(level(&mut player, 800.0, true).abs() < 0.2);
        assert!(level(&mut player, 3350.0, false).abs() < 0.01);
        assert!(Section::new(Filter::LowCut { hz: 0.0 }, 48_000).is_err());
    }
}
