//! Levels and gain reduction. The mixer sends one SysEx packet with all
//! meters. The last packet is kept and read when somebody asks.
use crate::midi;
use crate::models::ModelFacts;
use crate::strips::{self, Family};
use crate::QuDriver;
use openfader_core::output_meters::OutputCompressorGr;
use openfader_core::{
    strip_key, DynamicsMeterFrame, MeterFrame, OutputMeterFrame, OutputMeterSnapshot, StripFamily,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const STALE: Duration = Duration::from_secs(1);
const SIDE_WORDS: usize = 10;
const MONO_INPUT_WORDS: usize = 10;
const STEREO_INPUT_WORDS: usize = 20;
const MONO_MIX_WORDS: usize = 10;
const STEREO_MIX_WORDS: usize = 20;
const MONITOR_WORDS: usize = 78;
const FX_WORDS: usize = 18;
/// The mixer counts from its working level. It clips this far above it.
const FULL_SCALE_DB: f32 = 18.0;

/// Field positions inside one block side, as listed by the protocol.
mod field {
    pub const INPUT_POST_PREAMP: usize = 0;
    pub const INPUT_POST_COMPRESSOR: usize = 2;
    pub const INPUT_GATE_KEY: usize = 4;
    pub const INPUT_COMP_KEY: usize = 5;
    pub const INPUT_GATE_GR: usize = 7;
    pub const INPUT_COMP_GR: usize = 8;

    pub const MIX_POST_COMPRESSOR: usize = 4;
    pub const MIX_POST_FADER: usize = 5;
    pub const MIX_COMP_KEY: usize = 7;
    pub const MIX_COMP_GR: usize = 8;

    pub const FX_POST_PEQ_L: usize = 7;
    pub const FX_POST_PEQ_R: usize = 8;
}

/// One group of blocks in the order the mixer sends them.
#[derive(Clone, Copy, Debug)]
enum Block {
    MonoInputs { first: usize, count: usize },
    StereoInputs { first: usize, count: usize },
    MonoMixes { first: usize, count: usize },
    StereoMixes { first: usize, count: usize },
    MainMix,
    Groups { first: usize, count: usize },
    Matrices { first: usize, count: usize },
    Monitor,
    FxReturns { first: usize, count: usize },
    Unused(usize),
}

impl Block {
    const fn words(self) -> usize {
        match self {
            Block::MonoInputs { count, .. } => count * MONO_INPUT_WORDS,
            Block::StereoInputs { count, .. } => count * STEREO_INPUT_WORDS,
            Block::MonoMixes { count, .. } => count * MONO_MIX_WORDS,
            Block::StereoMixes { count, .. } => count * STEREO_MIX_WORDS,
            Block::MainMix => STEREO_MIX_WORDS,
            Block::Groups { count, .. } => count * STEREO_MIX_WORDS,
            Block::Matrices { count, .. } => count * STEREO_MIX_WORDS,
            Block::Monitor => MONITOR_WORDS,
            Block::FxReturns { count, .. } => count * FX_WORDS,
            Block::Unused(words) => words,
        }
    }
}

const QU16_LAYOUT: &[Block] = &[
    Block::MonoInputs {
        first: 0,
        count: 16,
    },
    Block::Unused(80),
    Block::StereoInputs { first: 0, count: 3 },
    Block::Unused(20),
    Block::MonoMixes { first: 0, count: 4 },
    Block::StereoMixes { first: 4, count: 3 },
    Block::MainMix,
    Block::Monitor,
    Block::FxReturns { first: 0, count: 4 },
];

const QU24_LAYOUT: &[Block] = &[
    Block::MonoInputs {
        first: 0,
        count: 24,
    },
    Block::StereoInputs { first: 0, count: 3 },
    Block::Unused(180),
    Block::MonoMixes { first: 0, count: 4 },
    Block::StereoMixes { first: 4, count: 3 },
    Block::MainMix,
    Block::Groups { first: 0, count: 2 },
    Block::Matrices { first: 0, count: 2 },
    Block::Monitor,
    Block::FxReturns { first: 0, count: 4 },
];

const QU32_LAYOUT: &[Block] = &[
    Block::MonoInputs {
        first: 0,
        count: 24,
    },
    Block::StereoInputs { first: 0, count: 3 },
    Block::Unused(20),
    Block::MonoInputs {
        first: 24,
        count: 8,
    },
    Block::MonoMixes { first: 0, count: 4 },
    Block::StereoMixes { first: 4, count: 3 },
    Block::MainMix,
    Block::Groups { first: 0, count: 4 },
    Block::Matrices { first: 0, count: 2 },
    Block::Monitor,
    Block::FxReturns { first: 0, count: 4 },
];

fn layout(facts: &ModelFacts) -> &'static [Block] {
    match (facts.inputs, facts.groups, facts.matrices) {
        (16, 0, 0) => QU16_LAYOUT,
        (24, 2, 2) => QU24_LAYOUT,
        (32, 4, 2) => QU32_LAYOUT,
        _ => &[],
    }
}

/// One meter reply, unpacked into 16 bit words and checked against the
/// model's layout.
#[derive(Debug)]
pub(crate) struct Packet {
    words: Vec<u16>,
}

impl Packet {
    fn parse(message: &[u8], facts: &ModelFacts) -> Option<Self> {
        let (_channel, body) = midi::sysex_parts(message)?;
        if body.first() != Some(&0x13) {
            return None;
        }
        let bytes = midi::unpack_7bit(&body[1..]);
        let layout = layout(facts);
        let expected: usize = layout.iter().map(|block| block.words()).sum();
        if expected == 0 || bytes.len() != expected * 2 {
            return None;
        }
        let words = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        Some(Self { words })
    }
}

fn pick(slice: &[u16], first: usize, count: usize, index: usize, stride: usize) -> Option<&[u16]> {
    if index < first || index >= first + count {
        return None;
    }
    let start = (index - first) * stride;
    slice.get(start..start + stride)
}

type Located<'a> = (&'a [u16], Block);

fn locate<'a>(
    packet: &'a Packet,
    facts: &ModelFacts,
    family: Family,
    index: usize,
) -> Option<Located<'a>> {
    let mut at = 0_usize;
    for &block in layout(facts) {
        let words = block.words();
        let end = at.checked_add(words)?;
        let slice = packet.words.get(at..end)?;
        at = end;
        let found = match block {
            Block::MonoInputs { first, count } if family == Family::Ch => {
                pick(slice, first, count, index, MONO_INPUT_WORDS)
            }
            Block::StereoInputs { first, count } if family == Family::St => {
                pick(slice, first, count, index, STEREO_INPUT_WORDS)
            }
            Block::MonoMixes { first, count } if family == Family::Bus => {
                pick(slice, first, count, index, MONO_MIX_WORDS)
            }
            Block::StereoMixes { first, count } if family == Family::Bus => {
                pick(slice, first, count, index, STEREO_MIX_WORDS)
            }
            Block::MainMix if family == Family::Main && index == 0 => Some(slice),
            Block::Groups { first, count } if family == Family::Grp => {
                pick(slice, first, count, index, STEREO_MIX_WORDS)
            }
            Block::Matrices { first, count } if family == Family::Mtx => {
                pick(slice, first, count, index, STEREO_MIX_WORDS)
            }
            Block::FxReturns { first, count } if family == Family::FxRet => {
                pick(slice, first, count, index, FX_WORDS)
            }
            _ => None,
        };
        if let Some(words) = found {
            return Some((words, block));
        }
    }
    None
}

fn main_slice<'a>(packet: &'a Packet, facts: &ModelFacts) -> Option<&'a [u16]> {
    let mut at = 0_usize;
    for &block in layout(facts) {
        let words = block.words();
        let end = at.checked_add(words)?;
        let slice = packet.words.get(at..end)?;
        at = end;
        if matches!(block, Block::MainMix) {
            return Some(slice);
        }
    }
    None
}

fn at(slice: &[u16], index: usize) -> u16 {
    slice.get(index).copied().unwrap_or(0)
}

fn word_db(word: u16) -> f32 {
    (i32::from(word) - 0x8000) as f32 / 256.0
}

fn amplitude(word: u16) -> f32 {
    10.0_f32.powf((word_db(word) - FULL_SCALE_DB).min(0.0) / 20.0)
}

fn louder(left: &[u16], right: &[u16], index: usize) -> f32 {
    word_db(at(left, index).max(at(right, index)))
}

fn reduction(word: u16) -> f32 {
    (-word_db(word)).max(0.0)
}

#[derive(Clone, Copy)]
struct Reading {
    before: f32,
    /// Levels at the processors in the same dB as their thresholds.
    gate_in: Option<f32>,
    comp_in: Option<f32>,
    comp_out: Option<f32>,
    after: Option<[f32; 2]>,
    sides: usize,
    gate_reduction: Option<f32>,
    comp_reduction: Option<f32>,
    comp_reduction_lr: Option<[f32; 2]>,
}

impl Reading {
    fn after_max(&self) -> f32 {
        self.after.map_or(0.0, |levels| {
            levels[..self.sides].iter().copied().fold(0.0, f32::max)
        })
    }

    fn after_levels(&self) -> Vec<f32> {
        self.after
            .map_or_else(Vec::new, |levels| levels[..self.sides].to_vec())
    }

    fn compressor_gr(&self) -> Option<OutputCompressorGr> {
        self.comp_reduction_lr.map(|levels| OutputCompressorGr {
            reduction_db: Some(levels[..self.sides].to_vec()),
            inferred: true,
        })
    }
}

fn mono_input_reading(slice: &[u16]) -> Reading {
    let gate = reduction(at(slice, field::INPUT_GATE_GR));
    let comp = reduction(at(slice, field::INPUT_COMP_GR));
    Reading {
        before: amplitude(at(slice, field::INPUT_POST_PREAMP)),
        gate_in: Some(word_db(at(slice, field::INPUT_GATE_KEY))),
        comp_in: Some(word_db(at(slice, field::INPUT_COMP_KEY))),
        comp_out: Some(word_db(at(slice, field::INPUT_POST_COMPRESSOR))),
        after: None,
        sides: 1,
        gate_reduction: Some(gate),
        comp_reduction: Some(comp),
        comp_reduction_lr: Some([comp, comp]),
    }
}

fn stereo_input_reading(slice: &[u16]) -> Reading {
    let left = slice.get(..SIDE_WORDS).unwrap_or(&[]);
    let right = slice.get(SIDE_WORDS..).unwrap_or(&[]);
    let gate_l = reduction(at(left, field::INPUT_GATE_GR));
    let gate_r = reduction(at(right, field::INPUT_GATE_GR));
    let comp_l = reduction(at(left, field::INPUT_COMP_GR));
    let comp_r = reduction(at(right, field::INPUT_COMP_GR));
    Reading {
        before: amplitude(at(left, field::INPUT_POST_PREAMP))
            .max(amplitude(at(right, field::INPUT_POST_PREAMP))),
        gate_in: Some(louder(left, right, field::INPUT_GATE_KEY)),
        comp_in: Some(louder(left, right, field::INPUT_COMP_KEY)),
        comp_out: Some(louder(left, right, field::INPUT_POST_COMPRESSOR)),
        after: None,
        sides: 2,
        gate_reduction: Some(gate_l.max(gate_r)),
        comp_reduction: Some(comp_l.max(comp_r)),
        comp_reduction_lr: Some([comp_l, comp_r]),
    }
}

fn mono_mix_reading(slice: &[u16]) -> Reading {
    let after = amplitude(at(slice, field::MIX_POST_FADER));
    let comp = reduction(at(slice, field::MIX_COMP_GR));
    Reading {
        before: amplitude(at(slice, field::MIX_POST_COMPRESSOR)),
        gate_in: None,
        comp_in: Some(word_db(at(slice, field::MIX_COMP_KEY))),
        comp_out: Some(word_db(at(slice, field::MIX_POST_COMPRESSOR))),
        after: Some([after, after]),
        sides: 1,
        gate_reduction: None,
        comp_reduction: Some(comp),
        comp_reduction_lr: Some([comp, comp]),
    }
}

fn stereo_mix_reading(slice: &[u16]) -> Reading {
    let left = slice.get(..SIDE_WORDS).unwrap_or(&[]);
    let right = slice.get(SIDE_WORDS..).unwrap_or(&[]);
    let comp_l = reduction(at(left, field::MIX_COMP_GR));
    let comp_r = reduction(at(right, field::MIX_COMP_GR));
    Reading {
        before: amplitude(at(left, field::MIX_POST_COMPRESSOR))
            .max(amplitude(at(right, field::MIX_POST_COMPRESSOR))),
        gate_in: None,
        comp_in: Some(louder(left, right, field::MIX_COMP_KEY)),
        comp_out: Some(louder(left, right, field::MIX_POST_COMPRESSOR)),
        after: Some([
            amplitude(at(left, field::MIX_POST_FADER)),
            amplitude(at(right, field::MIX_POST_FADER)),
        ]),
        sides: 2,
        gate_reduction: None,
        comp_reduction: Some(comp_l.max(comp_r)),
        comp_reduction_lr: Some([comp_l, comp_r]),
    }
}

fn fx_reading(slice: &[u16]) -> Reading {
    let left = amplitude(at(slice, field::FX_POST_PEQ_L));
    let right = amplitude(at(slice, field::FX_POST_PEQ_R));
    Reading {
        before: left.max(right),
        gate_in: None,
        comp_in: None,
        comp_out: None,
        after: None,
        sides: 2,
        gate_reduction: None,
        comp_reduction: None,
        comp_reduction_lr: None,
    }
}

fn reading(packet: &Packet, facts: &ModelFacts, family: Family, index: usize) -> Option<Reading> {
    let (slice, block) = locate(packet, facts, family, index)?;
    Some(match block {
        Block::MonoInputs { .. } => mono_input_reading(slice),
        Block::StereoInputs { .. } => stereo_input_reading(slice),
        Block::MonoMixes { .. } => mono_mix_reading(slice),
        Block::StereoMixes { .. }
        | Block::MainMix
        | Block::Groups { .. }
        | Block::Matrices { .. } => stereo_mix_reading(slice),
        Block::FxReturns { .. } => fx_reading(slice),
        _ => return None,
    })
}

fn main_reading(packet: &Packet, facts: &ModelFacts) -> Option<Reading> {
    main_slice(packet, facts).map(stereo_mix_reading)
}

fn fx_post_levels(packet: &Packet, facts: &ModelFacts, index: usize) -> Option<[f32; 2]> {
    let (slice, _) = locate(packet, facts, Family::FxRet, index)?;
    Some([
        amplitude(at(slice, field::FX_POST_PEQ_L)),
        amplitude(at(slice, field::FX_POST_PEQ_R)),
    ])
}

fn has_reduction(family: Family) -> bool {
    matches!(
        family,
        Family::Ch | Family::St | Family::Bus | Family::Grp | Family::Mtx | Family::Main
    )
}

fn metered(facts: &ModelFacts) -> impl Iterator<Item = (Family, usize)> + '_ {
    strips::ALL_FAMILIES
        .into_iter()
        .flat_map(move |family| (0..family.count(facts)).map(move |index| (family, index)))
}

fn strip_level(packet: &Packet, facts: &ModelFacts, family: Family, index: usize) -> f32 {
    reading(packet, facts, family, index).map_or(0.0, |reading| reading.before)
}

fn strip_levels(packet: &Packet, facts: &ModelFacts) -> MeterFrame {
    MeterFrame {
        levels: metered(facts)
            .map(|(family, index)| strip_level(packet, facts, family, index))
            .collect(),
    }
}

/// The levels of one connection.
pub(crate) struct Meters {
    last: Mutex<Option<(Instant, Arc<Packet>)>>,
    listeners: tokio::sync::broadcast::Sender<MeterFrame>,
    /// Counts the connections.
    pub(crate) generation: u64,
}

impl Meters {
    pub(crate) fn new() -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self {
            last: Mutex::new(None),
            listeners: tokio::sync::broadcast::channel(32).0,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn receive(&self, message: &[u8], facts: &ModelFacts) {
        let Some(packet) = Packet::parse(message, facts) else {
            return;
        };
        let packet = Arc::new(packet);
        if self.listeners.receiver_count() > 0 {
            let _ = self.listeners.send(strip_levels(&packet, facts));
        }
        *self.last.lock().unwrap() = Some((Instant::now(), packet));
    }

    fn fresh(&self) -> Option<(Instant, Arc<Packet>)> {
        let last = self.last.lock().unwrap();
        last.clone().filter(|(at, _)| at.elapsed() <= STALE)
    }
}

pub struct Tap {
    pub before: f32,
    pub after: f32,
    pub gate_reduction_db: Option<f32>,
    pub comp_reduction_db: Option<f32>,
}

pub(crate) const TAPS: &[&str] = &["in", "gr_gate", "gr_comp"];

pub(crate) fn metered_strips(family: &StripFamily) -> usize {
    match family.key {
        key if key == Family::FxSnd.key() || key == Family::Dca.key() => 0,
        _ => family.count,
    }
}

pub(crate) fn input_level(family: &StripFamily) -> bool {
    [Family::Ch.key(), Family::St.key()].contains(&family.key)
}

impl QuDriver {
    fn levels(&self) -> Option<(u64, Instant, Arc<Packet>, &'static ModelFacts)> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        let (at, packet) = live.meters.fresh()?;
        Some((live.meters.generation, at, packet, live.facts))
    }

    pub(crate) fn meter_frame(&self) -> MeterFrame {
        self.levels().map_or(
            MeterFrame { levels: Vec::new() },
            |(_, _, packet, facts)| strip_levels(&packet, facts),
        )
    }

    pub(crate) fn listen_to_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref();
        let live = live.ok_or_else(|| anyhow::anyhow!("qu: not connected"))?;
        Ok(live.meters.listeners.subscribe())
    }

    pub(crate) fn metered_at(&self) -> Option<Instant> {
        self.levels().map(|(_, at, ..)| at)
    }

    pub fn meter_taps(&self) -> Option<Vec<Tap>> {
        let (_, _, packet, facts) = self.levels()?;
        Some(
            metered(facts)
                .map(
                    |(family, index)| match reading(&packet, facts, family, index) {
                        Some(reading) => Tap {
                            before: reading.before,
                            after: reading.after_max(),
                            gate_reduction_db: reading.gate_reduction,
                            comp_reduction_db: reading.comp_reduction,
                        },
                        None => Tap {
                            before: 0.0,
                            after: 0.0,
                            gate_reduction_db: None,
                            comp_reduction_db: None,
                        },
                    },
                )
                .collect(),
        )
    }

    pub(crate) fn output_targets(&self) -> Vec<String> {
        let facts = self.model_facts();
        let mut targets = vec!["main".to_string()];
        for (family, count) in [
            (Family::Bus, Family::Bus.count(facts)),
            (Family::Grp, Family::Grp.count(facts)),
            (Family::FxRet, Family::FxRet.count(facts)),
            (Family::Mtx, Family::Mtx.count(facts)),
        ] {
            for index in 0..count {
                targets.push(strip_key(family.key(), index as u16 + 1));
            }
        }
        targets
    }

    pub(crate) fn output_levels(&self) -> OutputMeterSnapshot {
        let Some((generation, at, packet, facts)) = self.levels() else {
            let guard = self.link.read().unwrap();
            return OutputMeterSnapshot {
                generation: guard.as_ref().map_or(0, |live| live.meters.generation),
                age_ms: 0,
                frames: Vec::new(),
            };
        };
        let frame =
            |target: String, levels: Vec<f32>, compressor_gr: Option<OutputCompressorGr>| {
                OutputMeterFrame {
                    target,
                    levels,
                    inferred: true,
                    compressor_gr,
                }
            };
        let mut frames = Vec::new();
        if let Some(main) = main_reading(&packet, facts) {
            frames.push(frame(
                "main".to_string(),
                main.after_levels(),
                main.compressor_gr(),
            ));
        }
        for index in 0..Family::Bus.count(facts) {
            let Some(reading) = reading(&packet, facts, Family::Bus, index) else {
                continue;
            };
            frames.push(frame(
                strip_key(Family::Bus.key(), index as u16 + 1),
                reading.after_levels(),
                reading.compressor_gr(),
            ));
        }
        for (family, count) in [
            (Family::Grp, Family::Grp.count(facts)),
            (Family::Mtx, Family::Mtx.count(facts)),
        ] {
            for index in 0..count {
                let Some(reading) = reading(&packet, facts, family, index) else {
                    continue;
                };
                frames.push(frame(
                    strip_key(family.key(), index as u16 + 1),
                    reading.after_levels(),
                    reading.compressor_gr(),
                ));
            }
        }
        for index in 0..Family::FxRet.count(facts) {
            let Some([left, right]) = fx_post_levels(&packet, facts, index) else {
                continue;
            };
            frames.push(frame(
                strip_key(Family::FxRet.key(), index as u16 + 1),
                vec![left, right],
                None,
            ));
        }
        OutputMeterSnapshot {
            generation,
            age_ms: at.elapsed().as_millis() as u64,
            frames,
        }
    }

    pub(crate) fn compressor_channels(&self) -> Vec<u16> {
        let facts = self.model_facts();
        metered(facts)
            .enumerate()
            .filter(|(_, (family, _))| has_reduction(*family))
            .map(|(strip, _)| strip as u16)
            .collect()
    }

    pub(crate) fn compressor_levels(&self) -> Vec<DynamicsMeterFrame> {
        let Some((_, _, packet, facts)) = self.levels() else {
            return Vec::new();
        };
        metered(facts)
            .enumerate()
            .filter_map(|(strip, (family, index))| {
                if !has_reduction(family) {
                    return None;
                }
                let reading = reading(&packet, facts, family, index)?;
                Some(DynamicsMeterFrame {
                    ch: strip as u16,
                    gate_in: reading.gate_in,
                    gate_reduction: reading.gate_reduction,
                    gate_out: None,
                    comp_in: reading.comp_in,
                    comp_reduction: reading.comp_reduction,
                    comp_out: reading.comp_out,
                })
            })
            .collect()
    }

    /// Level of each effect return, from slot 1.
    pub fn effect_levels(&self) -> Vec<(u8, Option<f32>)> {
        let levels = self.levels();
        let level = |index: usize| {
            let (_, _, packet, facts) = levels.as_ref()?;
            let [left, right] = fx_post_levels(packet, facts, index)?;
            Some(left.max(right))
        };
        (0..Family::FxRet.count(self.model_facts()))
            .map(|index| (index as u8 + 1, level(index)))
            .collect()
    }
}
