//! What is heard when a chain stops answering.
//!
//! The unprocessed signal can be far louder than the processed one, for
//! example without a limiter or a gain that turns down. So the signal without
//! plugins continues at the level the chain last had, never louder than it
//! came in and never above the ceiling.

/// Highest sample value of a replaced signal, -1 dBFS.
pub const CEILING: f32 = 0.891_250_9;
/// Below this mean square a block says nothing about the level of the chain.
const SILENCE: f32 = 1e-8;
/// A chain that let nothing through, such as a closed gate, must not leave the
/// channel silent for good. The signal comes up to this gain then.
const LOWEST: f32 = 0.25;

/// How much louder or quieter plugins make a signal.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    dry: f32,
    wet: f32,
    window: f32,
}

impl Level {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            dry: 0.0,
            wet: 0.0,
            // The level is that of about the last 400 ms.
            window: sample_rate.max(1.0) * 0.4,
        }
    }

    /// Learn from the same samples before and after the plugins.
    pub fn follow(&mut self, dry: &[f32], wet: &[f32]) {
        let n = dry.len().min(wet.len());
        let square = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / n.max(1) as f32;
        let (d, w) = (square(&dry[..n]), square(&wet[..n]));
        if d > SILENCE && d.is_finite() && w.is_finite() {
            let k = (n as f32 / self.window).min(1.0);
            self.dry += (d - self.dry) * k;
            self.wet += (w - self.wet) * k;
        }
    }

    /// While the signal is replaced for `n` more samples.
    pub fn recover(&mut self, n: usize) {
        let least = self.dry * LOWEST * LOWEST;
        if self.wet < least {
            self.wet += (least - self.wet) * (n as f32 / self.window).min(1.0);
        }
    }

    /// Gain for the signal without plugins.
    pub fn gain(&self) -> f32 {
        if self.dry <= 0.0 {
            // Nothing was learnt; come in low, not at full level.
            return LOWEST;
        }
        (self.wet / self.dry).sqrt().min(1.0)
    }
}

/// Follows one channel of one chain. Allocation-free, for the audio thread.
#[derive(Clone, Debug)]
pub struct Fallback {
    level: Level,
    /// Mix towards the replaced signal, 0 to 1.
    mix: f32,
    /// The chain stopped. A fade that has begun ends before it comes back.
    leaving: bool,
    /// Last processed sample; fades out instead of jumping to zero.
    held: f32,
    /// Gain of the replaced signal at the end of the last block.
    gain: f32,
    step: f32,
}

impl Fallback {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        Self {
            level: Level::new(rate),
            mix: 0.0,
            leaving: false,
            held: 0.0,
            gain: LOWEST,
            // 10 ms from one signal to the other.
            step: 1.0 / (rate * 0.01),
        }
    }

    pub fn replacing(&self) -> bool {
        self.mix > 0.0
    }

    /// `dry` is the input, already delayed like the chain delays it. `wet` is
    /// the chain's block, or `None` when there is none. The result is in `out`.
    pub fn block(&mut self, dry: &[f32], wet: Option<&[f32]>, out: &mut [f32]) {
        let n = out.len().min(dry.len());
        match wet {
            Some(wet) if self.mix == 0.0 => self.level.follow(&dry[..n], &wet[..n]),
            None if self.mix == 1.0 => self.level.recover(n),
            _ => {}
        }
        self.leaving |= wet.is_none();
        let (from, to) = (self.gain, self.level.gain());
        for i in 0..n {
            if self.leaving && self.mix == 1.0 && wet.is_some() {
                self.leaving = false;
            }
            let step = if self.leaving { self.step } else { -self.step };
            self.mix = (self.mix + step).clamp(0.0, 1.0);
            if let (Some(wet), false) = (wet, self.leaving) {
                self.held = wet[i];
            }
            let gain = from + (to - from) * (i + 1) as f32 / n as f32;
            let safe = (dry[i] * gain).clamp(-CEILING, CEILING);
            out[i] = self.held * (1.0 - self.mix) + safe * self.mix;
        }
        self.gain = to;
        out[n..].fill(0.0);
    }
}
