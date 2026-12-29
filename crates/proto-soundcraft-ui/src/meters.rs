//! Levels. The mixer sends one `VU2` message with all of them many times a
//! second. The last one is kept as it came and read when somebody asks.
use crate::models::ModelFacts;
use crate::strips::{self, Family};
use crate::SoundcraftUiDriver;
use base64::Engine as _;
use openfader_core::output_meters::OutputCompressorGr;
use openfader_core::{
    strip_key, DynamicsMeterFrame, MeterFrame, OutputMeterFrame, OutputMeterSnapshot, StripFamily,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One step of a level byte, on a scale where 0 is -80 dB and 1 is 0 dB.
/// Byte 240 is 0 dB and 255 is about +5 dB.
/// Measured step of the analyzer. Its lowest value is set to that of the
/// level meters, which read the same signal within 2 dB.
const RTA_STEP_DB: f32 = 0.375;
const STEP: f64 = 0.004_167_508_166_392_142;
const RANGE_DB: f64 = 80.0;
/// Less gain reduction than this is none.
const LEAST_REDUCTION_DB: f64 = 0.32;
const STALE: Duration = Duration::from_secs(1);
const HEADER: usize = 8;

/// The parts of a message in order: which strips, and bytes for each.
const PARTS: [(Option<Family>, usize); 7] = [
    (Some(Family::Ch), 6),
    (Some(Family::Player), 6),
    (Some(Family::Sub), 7),
    (Some(Family::FxRet), 7),
    (Some(Family::Bus), 5),
    (None, 5),
    (Some(Family::Line), 6),
];

/// One message, with counts that are known to match its length.
#[derive(Debug, Clone)]
pub struct Levels(Vec<u8>);

impl Levels {
    pub fn parse(payload: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .ok()?;
        let counts = bytes.get(..HEADER)?.iter().zip(PARTS);
        let size: usize = counts.map(|(n, (_, size))| usize::from(*n) * size).sum();
        (bytes.len() == HEADER + size).then_some(Self(bytes))
    }

    /// Bytes of one strip, or of one side of main.
    fn block(&self, part: Option<Family>, index: usize) -> Option<&[u8]> {
        let mut at = HEADER;
        for ((family, size), count) in PARTS.into_iter().zip(&self.0) {
            let count = usize::from(*count);
            if family == part {
                at += index * size;
                return (index < count).then(|| &self.0[at..at + size]);
            }
            at += count * size;
        }
        None
    }

    fn reading(&self, part: Option<Family>, index: usize) -> Option<Reading> {
        let reading = match *self.block(part, index)? {
            [input, _, after, dyn_in, dyn_out, flag] => Reading {
                level: input,
                after: [after; 2],
                dynamics: (dyn_in, dyn_out),
                flag,
            },
            [left, right, after_left, after_right, dyn_in, dyn_out, flag] => Reading {
                level: left.max(right),
                after: [after_left, after_right],
                dynamics: (dyn_in, dyn_out),
                flag,
            },
            [level, after, dyn_in, dyn_out, flag] => Reading {
                level,
                after: [after; 2],
                dynamics: (dyn_in, dyn_out),
                flag,
            },
            _ => return None,
        };
        Some(reading)
    }
}

struct Reading {
    /// Before the fader. Of an input: before its processing as well.
    level: u8,
    /// After the fader, left and right.
    after: [u8; 2],
    dynamics: (u8, u8),
    /// Gain reduction, and in the top bit whether the gate is open.
    flag: u8,
}

impl Reading {
    fn reduction_db(&self) -> f32 {
        // Seven bits are left of this level. Its highest one is its lowest too.
        let level = (self.flag << 1) | ((self.flag >> 6) & 1);
        let level = f64::from(level) * STEP;
        let reduction = RANGE_DB * (1.0 - level);
        if reduction < LEAST_REDUCTION_DB {
            0.0
        } else {
            reduction as f32
        }
    }
}

/// Level byte to dB. Above 0 dB this is positive.
fn level_db(byte: u8) -> f32 {
    (RANGE_DB * (f64::from(byte) * STEP - 1.0)) as f32
}

/// Linear amplitude; above full scale this is above 1.0.
fn amplitude(byte: u8) -> f32 {
    match byte {
        0 => 0.0,
        _ => 10.0_f32.powf(level_db(byte) / 20.0),
    }
}

fn metered(facts: &ModelFacts) -> impl Iterator<Item = (Family, usize)> + '_ {
    strips::ALL_FAMILIES
        .into_iter()
        .flat_map(move |family| (0..family.count(facts)).map(move |index| (family, index)))
}

fn strip_levels(levels: &Levels, facts: &ModelFacts) -> MeterFrame {
    let level = |(family, index)| {
        let reading = levels.reading(Some(family), index);
        reading.map_or(0.0, |reading| amplitude(reading.level))
    };
    MeterFrame {
        levels: metered(facts).map(level).collect(),
    }
}

/// The levels of one connection.
pub(crate) struct Meters {
    last: Mutex<Option<(Instant, Arc<Levels>)>>,
    vua: Mutex<Option<Arc<Vec<f32>>>>,
    rta: Mutex<Option<(Instant, Arc<Vec<f32>>)>>,
    rta_epoch: AtomicU64,
    listeners: tokio::sync::broadcast::Sender<MeterFrame>,
    /// Counts the connections.
    pub(crate) generation: u64,
}

impl Meters {
    pub(crate) fn new() -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self {
            last: Mutex::new(None),
            vua: Mutex::new(None),
            rta: Mutex::new(None),
            rta_epoch: AtomicU64::new(1),
            listeners: tokio::sync::broadcast::channel(32).0,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn receive(&self, levels: Levels, facts: Option<&ModelFacts>) {
        if let Some(facts) = facts.filter(|_| self.listeners.receiver_count() > 0) {
            let _ = self.listeners.send(strip_levels(&levels, facts));
        }
        *self.last.lock().unwrap() = Some((Instant::now(), Arc::new(levels)));
    }

    pub(crate) fn receive_vua(&self, payload: &str) -> bool {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(payload) else {
            return false;
        };
        let Some(&count) = bytes.first() else {
            return false;
        };
        let count = usize::from(count);
        if count > 64 || bytes.len() < 4 + count {
            return false;
        }
        let values = bytes[4..4 + count]
            .iter()
            .map(|byte| {
                (1.0 - f64::from(*byte) * STEP).clamp(0.0, 1.0) as f32
            })
            .collect();
        *self.vua.lock().unwrap() = Some(Arc::new(values));
        true
    }

    pub(crate) fn automix_gain(&self, index: usize) -> Option<f32> {
        let values = self.vua.lock().unwrap().clone()?;
        values.get(index).copied()
    }

    pub(crate) fn receive_rta(&self, payload: &str) -> bool {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(payload) else {
            return false;
        };
        if bytes.len() != 122 {
            return false;
        }
        let bins = bytes
            .iter()
            .map(|byte| f32::from(*byte) * RTA_STEP_DB - RANGE_DB as f32)
            .collect();
        *self.rta.lock().unwrap() = Some((Instant::now(), Arc::new(bins)));
        true
    }

    pub(crate) fn clear_rta(&self) {
        *self.rta.lock().unwrap() = None;
        self.rta_epoch.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn rta(&self) -> Option<(Instant, Arc<Vec<f32>>, u64)> {
        let last = self.rta.lock().unwrap();
        let (at, bins) = last.clone()?;
        (at.elapsed() <= STALE).then(|| {
            (
                at,
                bins,
                self.rta_epoch.load(Ordering::Relaxed),
            )
        })
    }

    fn fresh(&self) -> Option<(Instant, Arc<Levels>)> {
        let last = self.last.lock().unwrap();
        last.clone().filter(|(at, _)| at.elapsed() <= STALE)
    }
}

pub struct Tap {
    pub before: f32,
    pub after: f32,
    pub reduction_db: Option<f32>,
}

pub(crate) const TAPS: &[&str] = &["in", "post", "gr_comp"];

pub(crate) fn metered_strips(family: &StripFamily) -> usize {
    match family.key {
        key if key == Family::Dca.key() => 0,
        _ => family.count,
    }
}

pub(crate) fn input_level(family: &StripFamily) -> bool {
    [Family::Ch.key(), Family::Line.key()].contains(&family.key)
}

impl SoundcraftUiDriver {
    fn levels(&self) -> Option<(u64, Instant, Arc<Levels>, &'static ModelFacts)> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let (at, levels) = live.meters.fresh()?;
        Some((live.meters.generation, at, levels, live.facts))
    }

    pub(crate) fn meter_frame(&self) -> MeterFrame {
        self.levels().map_or(
            MeterFrame { levels: Vec::new() },
            |(_, _, levels, facts)| strip_levels(&levels, facts),
        )
    }

    pub(crate) fn listen_to_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref();
        let live = live.ok_or_else(|| anyhow::anyhow!("soundcraft-ui: not connected"))?;
        Ok(live.meters.listeners.subscribe())
    }

    pub(crate) fn metered_at(&self) -> Option<Instant> {
        self.levels().map(|(_, at, ..)| at)
    }

    pub fn meter_taps(&self) -> Option<Vec<Tap>> {
        let (_, _, levels, facts) = self.levels()?;
        let tap = |(family, index)| match levels.reading(Some(family), index) {
            Some(reading) => Tap {
                before: amplitude(reading.level),
                after: amplitude(reading.after[0].max(reading.after[1])),
                reduction_db: Some(reading.reduction_db()),
            },
            None => Tap {
                before: 0.0,
                after: 0.0,
                reduction_db: None,
            },
        };
        Some(metered(facts).map(tap).collect())
    }

    pub(crate) fn output_targets(&self) -> Vec<String> {
        let facts = self.model_facts();
        let masters = [Family::Bus, Family::Sub, Family::FxRet];
        let keys = masters
            .into_iter()
            .flat_map(|f| (0..f.count(facts)).map(move |n| strip_key(f.key(), n as u16 + 1)));
        std::iter::once("main".to_string()).chain(keys).collect()
    }

    pub(crate) fn output_levels(&self) -> OutputMeterSnapshot {
        let Some((generation, at, levels, facts)) = self.levels() else {
            let guard = self.link.read().unwrap();
            return OutputMeterSnapshot {
                generation: guard.as_ref().map_or(0, |live| live.meters.generation),
                age_ms: 0,
                frames: Vec::new(),
            };
        };
        let frame = |target, levels, reduction| OutputMeterFrame {
            target,
            levels,
            inferred: true,
            compressor_gr: Some(OutputCompressorGr {
                reduction_db: Some(reduction),
                inferred: true,
            }),
        };
        let mut frames = Vec::new();
        if let (Some(left), Some(right)) = (levels.reading(None, 0), levels.reading(None, 1)) {
            frames.push(frame(
                "main".to_string(),
                vec![amplitude(left.after[0]), amplitude(right.after[0])],
                vec![left.reduction_db(), right.reduction_db()],
            ));
        }
        for family in [Family::Bus, Family::Sub, Family::FxRet] {
            for index in 0..family.count(facts) {
                let Some(reading) = levels.reading(Some(family), index) else {
                    continue;
                };
                let after = reading.after.map(amplitude);
                let sides = if family == Family::Bus { 1 } else { 2 };
                frames.push(frame(
                    strip_key(family.key(), index as u16 + 1),
                    after[..sides].to_vec(),
                    vec![reading.reduction_db(); sides],
                ));
            }
        }
        OutputMeterSnapshot {
            generation,
            age_ms: at.elapsed().as_millis() as u64,
            frames,
        }
    }

    pub(crate) fn compressor_channels(&self) -> Vec<u16> {
        let facts = self.model_facts();
        let strips = metered(facts).enumerate();
        let processed = strips.filter(|(_, (family, _))| *family != Family::Dca);
        processed.map(|(strip, _)| strip as u16).collect()
    }

    pub(crate) fn compressor_levels(&self) -> Vec<DynamicsMeterFrame> {
        let Some((_, _, levels, facts)) = self.levels() else {
            return Vec::new();
        };
        let strips = metered(facts).enumerate();
        strips
            .filter_map(|(strip, (family, index))| {
                let reading = levels.reading(Some(family), index)?;
                Some(DynamicsMeterFrame {
                    ch: strip as u16,
                    // Only open or closed is reported for the gate.
                    gate_in: None,
                    gate_reduction: None,
                    gate_out: None,
                    comp_in: Some(level_db(reading.dynamics.0)),
                    comp_reduction: Some(reading.reduction_db()),
                    comp_out: Some(level_db(reading.dynamics.1)),
                })
            })
            .collect()
    }

    /// Level after the fader of each effect return, from slot 1.
    pub fn effect_levels(&self) -> Vec<(u8, Option<f32>)> {
        let levels = self.levels();
        let level = |index: usize| {
            let (_, _, levels, _) = levels.as_ref()?;
            let reading = levels.reading(Some(Family::FxRet), index)?;
            Some(amplitude(reading.after[0].max(reading.after[1])))
        };
        (0..Family::FxRet.count(self.model_facts()))
            .map(|index| (index as u8 + 1, level(index)))
            .collect()
    }
}
