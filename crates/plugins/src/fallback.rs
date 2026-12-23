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

/// Follows one channel of one chain. Allocation-free, for the audio thread.
#[derive(Clone, Debug)]
pub struct Fallback {
    dry: f32,
    wet: f32,
    /// Mix towards the replaced signal, 0 to 1.
    mix: f32,
    /// Last processed sample; fades out instead of jumping to zero.
    held: f32,
    step: f32,
    window: f32,
}

impl Fallback {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        Self {
            dry: 0.0,
            wet: 0.0,
            mix: 0.0,
            held: 0.0,
            // 10 ms from one signal to the other.
            step: 1.0 / (rate * 0.01),
            // The level is that of about the last 400 ms.
            window: rate * 0.4,
        }
    }

    /// Gain for the signal without plugins.
    pub fn gain(&self) -> f32 {
        if self.dry <= SILENCE {
            // Nothing was learnt; come in low, not at full level.
            return 0.25;
        }
        (self.wet / self.dry).sqrt().min(1.0)
    }

    pub fn replacing(&self) -> bool {
        self.mix > 0.0
    }

    /// `dry` is the input, already delayed like the chain delays it. `wet` is
    /// the chain's block, or `None` when there is none. The result is in `out`.
    pub fn block(&mut self, dry: &[f32], wet: Option<&[f32]>, out: &mut [f32]) {
        let n = out.len().min(dry.len());
        if let (Some(wet), true) = (wet, self.mix == 0.0) {
            let square = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32;
            let (d, w) = (square(&dry[..n]), square(&wet[..n]));
            if d > SILENCE && d.is_finite() && w.is_finite() {
                let k = (n as f32 / self.window).min(1.0);
                self.dry += (d - self.dry) * k;
                self.wet += (w - self.wet) * k;
            }
        }
        let gain = self.gain();
        for i in 0..n {
            let target = if wet.is_some() { -self.step } else { self.step };
            self.mix = (self.mix + target).clamp(0.0, 1.0);
            let safe = (dry[i] * gain).clamp(-CEILING, CEILING);
            if let Some(wet) = wet {
                self.held = wet[i];
            }
            out[i] = self.held * (1.0 - self.mix) + safe * self.mix;
        }
        out[n..].fill(0.0);
    }
}
