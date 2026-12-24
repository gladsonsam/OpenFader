//! Finds feedback in one live return.
use openfader_plugins::fallback::CEILING;

/// Windows per second the level is looked at in.
const PER_SECOND: usize = 20;
const HISTORY: usize = PER_SECOND + 1;
/// At the ceiling for this many windows in a row, 500 ms.
const STUCK: u32 = 10;
/// A window counts as "at the ceiling" when one sample in this many is.
const SHARE: usize = 10;
/// A rise is looked at over this many windows at least.
const SHORTEST: usize = 8;
const RISE_DB: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alarm {
    /// The level climbed evenly up to the ceiling. Feedback always gets there;
    /// a swell in the music that ends below it is left alone.
    Rising,
    /// It stays at the ceiling.
    Stuck,
}

/// Allocation-free, for the audio thread.
pub(crate) struct Guard {
    window: usize,
    seen: usize,
    square: f32,
    top: f32,
    out: usize,
    input: usize,
    stuck: u32,
    /// Levels of the last windows in dB, the newest last.
    levels: [f32; HISTORY],
    filled: usize,
}

impl Guard {
    pub(crate) fn new(sample_rate: usize) -> Self {
        Self {
            window: (sample_rate / PER_SECOND).max(1),
            seen: 0,
            square: 0.0,
            top: 0.0,
            out: 0,
            input: 0,
            stuck: 0,
            levels: [0.0; HISTORY],
            filled: 0,
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self {
            window: self.window,
            ..Self::new(1)
        };
    }

    /// `input` as it came in, `signal` before the level of the return,
    /// `levelled` after it, and `out` with the fade but before the ceiling.
    pub(crate) fn sample(
        &mut self,
        input: f32,
        signal: f32,
        levelled: f32,
        out: f32,
    ) -> Option<Alarm> {
        self.square += signal * signal;
        self.top = self.top.max(levelled.abs());
        self.out += usize::from(out.abs() >= CEILING);
        self.input += usize::from(input.abs() >= CEILING);
        self.seen += 1;
        if self.seen < self.window {
            return None;
        }
        let level = 10.0 * (self.square / self.window as f32 + 1e-9).log10();
        self.levels.rotate_left(1);
        self.levels[HISTORY - 1] = level;
        self.filled = (self.filled + 1).min(HISTORY);
        let many = self.out.max(self.input) * SHARE >= self.window;
        self.stuck = if many { self.stuck + 1 } else { 0 };
        let full = self.top >= CEILING;
        (self.seen, self.square, self.top) = (0, 0.0, 0.0);
        (self.out, self.input) = (0, 0);
        if self.stuck >= STUCK {
            Some(Alarm::Stuck)
        } else if full && self.rises() {
            Some(Alarm::Rising)
        } else {
            None
        }
    }

    /// Up by the same amount from window to window, for 0.4 to 1 s.
    fn rises(&self) -> bool {
        (SHORTEST..self.filled).any(|steps| {
            let levels = &self.levels[HISTORY - 1 - steps..];
            let rise = levels[steps] - levels[0];
            let mean = rise / steps as f32;
            let half = steps / 2;
            let first = (levels[half] - levels[0]) / rise;
            rise >= RISE_DB
                && (first - half as f32 / steps as f32).abs() <= 0.12
                && levels
                    .windows(2)
                    .all(|pair| (mean * 0.25..=mean * 3.0).contains(&(pair[1] - pair[0])))
        })
    }
}
