//! Passive indication of an isolated, sustained tone. A musical note can
//! produce the same spectrum. Return a band in this measurement, never a
//! diagnosis, an interpolated frequency or an instruction to change EQ.

use openfader_core::{AudioSpectrum, StripId};
use std::time::{Duration, Instant};

const MIN_DURATION: Duration = Duration::from_millis(350);
const MAX_GAP: Duration = Duration::from_millis(200);
const MIN_SAMPLES: u8 = 5;

#[derive(Default)]
pub(super) struct Tracker(Option<Run>);

// One active analyzer. Keep a single set of band edges and no audio samples.
struct Run {
    strip: StripId,
    source: String,
    position: String,
    epoch: u64,
    edges: Vec<f32>,
    first: Instant,
    last: Instant,
    samples: u8,
    peak: Candidate,
}

/// Retain the measured trend with a reviewable band so the final guard can
/// evaluate a newer provider frame using exactly the same release rules.
#[derive(Clone, Copy)]
pub(in crate::engine) struct Candidate {
    pub(in crate::engine) bin: u16,
    high_db: f32,
    last_db: f32,
    low_db: f32,
    falling: u8,
    steps: u8,
}

impl Candidate {
    fn advance(mut self, db: f32) -> Option<Self> {
        const JITTER_DB: f32 = 0.02;
        self.falling = if self.last_db - db >= JITTER_DB {
            self.falling + 1
        } else {
            0
        };
        // A stepped release can repeat each level or ripple between steps.
        // Count new lows until recovery. Repeated values and small jitter
        // around one low are not additional steps.
        if self.high_db - db < JITTER_DB {
            self.low_db = db;
            self.steps = 0;
        } else if self.low_db - db >= JITTER_DB {
            self.low_db = db;
            self.steps += 1;
        }
        if self.falling >= 3 || self.steps >= 3 || self.high_db - db > 2.0 {
            return None;
        }
        self.high_db = self.high_db.max(db);
        self.last_db = db;
        Some(self)
    }
}

impl Tracker {
    pub(super) fn reset(&mut self) {
        self.0 = None;
    }

    /// Called after spectrum validation and receipt deduplication. Count
    /// measurements on the provider's clock, independently of client rate.
    pub(super) fn observe(&mut self, frame: &AudioSpectrum, now: Instant) -> Option<Candidate> {
        let previous = self.0.take();
        let strip = frame.strip?;
        let at = frame.received_at;
        if now.checked_duration_since(at)? > MAX_GAP
            || frame.source.trim().is_empty()
            || frame.source == "unavailable"
            || frame.position.trim().is_empty()
            || frame.position == "shared"
            || frame.source.len() > 128
            || frame.position.len() > 128
        {
            return None;
        }
        let (bin, db) = isolated_band(frame)?;
        if let Some(mut run) = previous.filter(|run| {
            run.strip == strip
                && run.epoch == frame.epoch
                && run.source == frame.source
                && run.position == frame.position
                && run.edges == frame.band_edges_hz
                && run.peak.bin == bin
                && at > run.last
                && at.duration_since(run.last) <= MAX_GAP
        }) {
            if let Some(peak) = run.peak.advance(db) {
                run.samples = run.samples.saturating_add(1);
                run.peak = peak;
                run.last = at;
                let stable =
                    run.samples >= MIN_SAMPLES && at.duration_since(run.first) >= MIN_DURATION;
                self.0 = Some(run);
                return stable.then_some(peak);
            }
        }
        self.0 = Some(Run {
            strip,
            source: frame.source.clone(),
            position: frame.position.clone(),
            epoch: frame.epoch,
            edges: frame.band_edges_hz.clone(),
            first: at,
            last: at,
            samples: 1,
            peak: Candidate {
                bin,
                high_db: db,
                last_db: db,
                low_db: db,
                falling: 0,
                steps: 0,
            },
        });
        None
    }
}

/// A cached suggestion alone cannot authorize a write. Check the provider's
/// latest measurement as well, even between spectrum publication ticks.
pub(in crate::engine) fn still_present(
    frame: &AudioSpectrum,
    tracked: Instant,
    expected: Candidate,
) -> bool {
    let now = Instant::now();
    frame.received_at >= tracked
        && frame.received_at <= now
        && now.saturating_duration_since(tracked) <= MAX_GAP
        && frame.bins_db.len() + 1 == frame.band_edges_hz.len()
        && frame.bins_db.iter().all(|v| v.is_finite())
        && isolated_band(frame).is_some_and(|(bin, db)| {
            bin == expected.bin
                && if frame.received_at == tracked {
                    db == expected.last_db
                } else {
                    expected.advance(db).is_some()
                }
        })
}

fn isolated_band(frame: &AudioSpectrum) -> Option<(u16, f32)> {
    let bins = &frame.bins_db;
    let (i, &peak) = bins.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    // Require two observed flanks on both sides and resolution finer than
    // half an octave. Absolute dB references vary between analyzer providers.
    if i < 2
        || i + 2 >= bins.len()
        || frame.band_edges_hz[i + 1] / frame.band_edges_hz[i] >= std::f32::consts::SQRT_2
        || peak - bins[i - 1].max(bins[i + 1]) < 4.0
        || peak - bins[i - 2].max(bins[i + 2]) < 12.0
        || bins
            .iter()
            .enumerate()
            .any(|(j, &db)| i.abs_diff(j) > 1 && peak - db < 9.0)
    {
        return None;
    }
    Some((u16::try_from(i).ok()?, peak))
}
