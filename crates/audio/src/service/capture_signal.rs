//! Passive capture diagnostics. A quiet take is still a valid recording.
use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicU64, AtomicU8, Ordering},
    time::Instant,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureWarning {
    NoFrames,
    DigitalZero,
    LowLevel { below_dbfs: i8 },
}

const ZERO: u8 = 1;
const QUIET: u8 = 2;
const STALL_MS: u64 = 3_000;

pub(super) struct InputSignal {
    origin: Instant,
    last_input_ms: AtomicU64,
    level: AtomicU8,
}

impl InputSignal {
    pub(super) fn new() -> Self {
        Self {
            origin: Instant::now(),
            last_input_ms: AtomicU64::new(0),
            level: AtomicU8::new(0),
        }
    }

    // Once per non-empty callback. No locks, allocation or sample scanning.
    pub(super) fn note_input(&self) {
        self.last_input_ms
            .store(self.origin.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub(super) fn warning(&self) -> Option<CaptureWarning> {
        let last = self.last_input_ms.load(Ordering::Relaxed);
        if (self.origin.elapsed().as_millis() as u64).saturating_sub(last) >= STALL_MS {
            return Some(CaptureWarning::NoFrames);
        }
        match self.level.load(Ordering::Relaxed) {
            ZERO => Some(CaptureWarning::DigitalZero),
            QUIET => Some(CaptureWarning::LowLevel { below_dbfs: -80 }),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct LevelHistory {
    zero: u64,
    quiet: u64,
}

impl LevelHistory {
    // The writer already computes absolute 24-bit peaks. Count consecutive
    // frames across all channels, independent of polling or callback size.
    pub(super) fn publish(&mut self, signal: &InputSignal, peak: u32, frames: u64, rate: u32) {
        let window = u64::from(rate) * 5;
        self.zero = if peak == 0 {
            self.zero.saturating_add(frames)
        } else {
            0
        };
        // -80 dBFS is 1/10,000 of full-scale amplitude.
        self.quiet = if u64::from(peak) * 10_000 < 8_388_608 {
            self.quiet.saturating_add(frames)
        } else {
            0
        };
        let level = if self.zero >= window {
            ZERO
        } else if self.quiet >= window {
            QUIET
        } else {
            0
        };
        signal.level.store(level, Ordering::Relaxed);
    }
}
