//! Meter levels of the Yamaha mixers. The mixer sends one line per pickoff
//! and channel group; the last line of each path is kept and read when asked.
use crate::models::{self, MeterScale, ModelFacts};
use crate::strips::{self, Family};
use crate::YamahaDriver;
use openfader_core::{strip_key, MeterFrame, OutputMeterFrame, OutputMeterSnapshot, StripFamily};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const STALE: Duration = Duration::from_secs(1);
/// Minimum interval asked of the mixer for every meter path, in milliseconds.
pub(crate) const SAMPLE_INTERVAL_MS: u16 = 100;

pub(crate) const TAPS: &[&str] = &["in", "post"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    InCh,
    StInCh,
    FxRtnCh,
    Mix,
    Mtrx,
    St,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pickoff {
    Input,
    PreFader,
    PostOn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MeterPath {
    part: Part,
    pickoff: Pickoff,
    address: &'static str,
}

fn shares_st(facts: &ModelFacts) -> bool {
    facts.mono_path == "St" && facts.mono > 0
}

impl Part {
    fn count(self, facts: &ModelFacts) -> usize {
        usize::from(match self {
            Part::InCh => facts.inputs,
            Part::StInCh => facts.stereo_positions,
            Part::FxRtnCh => facts.fx_returns,
            Part::Mix => facts.mono_mixes + 2 * facts.stereo_mixes,
            Part::Mtrx => facts.matrices,
            Part::St if shares_st(facts) => {
                facts.main_positions + facts.mono_positions
            }
            Part::St => facts.main_positions,
            Part::Mono if shares_st(facts) => 0,
            Part::Mono => facts.mono,
        })
    }

    fn from_family(family: Family, facts: &ModelFacts) -> Option<Self> {
        match family {
            Family::Ch => Some(Part::InCh),
            Family::St => Some(Part::StInCh),
            Family::FxRet => Some(Part::FxRtnCh),
            Family::Bus => Some(Part::Mix),
            Family::Mtx => Some(Part::Mtrx),
            Family::Sub if shares_st(facts) => Some(Part::St),
            Family::Sub => Some(Part::Mono),
            Family::Main => Some(Part::St),
            Family::FxSnd | Family::Dca => None,
        }
    }
}
const PARTS: [Part; 7] = [
    Part::InCh,
    Part::StInCh,
    Part::FxRtnCh,
    Part::Mix,
    Part::Mtrx,
    Part::St,
    Part::Mono,
];

const PICKOFFS: [Pickoff; 3] = [Pickoff::Input, Pickoff::PreFader, Pickoff::PostOn];

fn post_only(facts: &ModelFacts) -> bool {
    facts.model.bit() & models::CLQL_MODELS != 0
}

fn available(part: Part, pickoff: Pickoff, facts: &ModelFacts) -> bool {
    if part.count(facts) == 0 {
        return false;
    }
    if post_only(facts) {
        return matches!(part, Part::Mix | Part::Mtrx) && pickoff == Pickoff::PostOn;
    }
    !(part == Part::FxRtnCh && pickoff == Pickoff::Input)
}

fn mono_root(facts: &ModelFacts) -> &'static str {
    if facts.mono_path == "St" {
        "MIXER:Current/St"
    } else {
        "MIXER:Current/Mono"
    }
}

fn address_for(part: Part, pickoff: Pickoff, facts: &ModelFacts) -> &'static str {
    match (part, pickoff) {
        (Part::InCh, Pickoff::Input) => "MIXER:Current/InCh/PreHPF",
        (Part::InCh, Pickoff::PreFader) => "MIXER:Current/InCh/PreFader",
        (Part::InCh, Pickoff::PostOn) => "MIXER:Current/InCh/PostOn",
        (Part::StInCh, Pickoff::Input) => "MIXER:Current/StInCh/PreEQ",
        (Part::StInCh, Pickoff::PreFader) => "MIXER:Current/StInCh/PreFader",
        (Part::StInCh, Pickoff::PostOn) => "MIXER:Current/StInCh/PostOn",
        (Part::FxRtnCh, Pickoff::Input) => "MIXER:Current/FxRtnCh/PreEQ",
        (Part::FxRtnCh, Pickoff::PreFader) => "MIXER:Current/FxRtnCh/PreFader",
        (Part::FxRtnCh, Pickoff::PostOn) => "MIXER:Current/FxRtnCh/PostOn",
        (Part::Mix, Pickoff::Input) => "MIXER:Current/Mix/PreEQ",
        (Part::Mix, Pickoff::PreFader) => "MIXER:Current/Mix/PreFader",
        (Part::Mix, Pickoff::PostOn) => "MIXER:Current/Mix/PostOn",
        (Part::Mtrx, Pickoff::Input) => "MIXER:Current/Mtrx/PreEQ",
        (Part::Mtrx, Pickoff::PreFader) => "MIXER:Current/Mtrx/PreFader",
        (Part::Mtrx, Pickoff::PostOn) => "MIXER:Current/Mtrx/PostOn",
        (Part::St, Pickoff::Input) => "MIXER:Current/St/PreEQ",
        (Part::St, Pickoff::PreFader) => "MIXER:Current/St/PreFader",
        (Part::St, Pickoff::PostOn) => "MIXER:Current/St/PostOn",
        (Part::Mono, Pickoff::Input) => match mono_root(facts) {
            "MIXER:Current/St" => "MIXER:Current/St/PreEQ",
            _ => "MIXER:Current/Mono/PreEQ",
        },
        (Part::Mono, Pickoff::PreFader) => match mono_root(facts) {
            "MIXER:Current/St" => "MIXER:Current/St/PreFader",
            _ => "MIXER:Current/Mono/PreFader",
        },
        (Part::Mono, Pickoff::PostOn) => match mono_root(facts) {
            "MIXER:Current/St" => "MIXER:Current/St/PostOn",
            _ => "MIXER:Current/Mono/PostOn",
        },
    }
}

impl MeterPath {
    fn new(part: Part, pickoff: Pickoff, facts: &ModelFacts) -> Self {
        Self {
            part,
            pickoff,
            address: address_for(part, pickoff, facts),
        }
    }

    pub(crate) fn address(self) -> &'static str {
        self.address
    }

    fn from_address(address: &str, facts: &ModelFacts) -> Option<Self> {
        for part in PARTS {
            for pickoff in PICKOFFS {
                let candidate = Self::new(part, pickoff, facts);
                if candidate.address == address {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn exists(self, facts: &ModelFacts) -> bool {
        available(self.part, self.pickoff, facts)
    }

    fn channels(self, facts: &ModelFacts) -> usize {
        self.part.count(facts)
    }

    pub(crate) fn start_command(self) -> String {
        format!("mtrstart {} {SAMPLE_INTERVAL_MS}\n", self.address)
    }
}

/// Meter paths a model has, for the pickoffs in the protocol tables.
pub(crate) fn paths(facts: &ModelFacts) -> Vec<MeterPath> {
    let mut out = Vec::new();
    for part in PARTS {
        for pickoff in PICKOFFS {
            if available(part, pickoff, facts) {
                out.push(MeterPath::new(part, pickoff, facts));
            }
        }
    }
    out
}

fn token(mut rest: &[u8]) -> Option<(&[u8], &[u8])> {
    while rest.first().is_some_and(u8::is_ascii_whitespace) {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        return None;
    }
    let end = rest
        .iter()
        .position(|byte| byte.is_ascii_whitespace())
        .unwrap_or(rest.len());
    Some((&rest[..end], &rest[end..]))
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(token: &[u8]) -> Option<u8> {
    if token.len() != 2 {
        return None;
    }
    Some((hex_nibble(token[0])? << 4) | hex_nibble(token[1])?)
}

struct Reading {
    at: Instant,
    values: Vec<u8>,
}

#[derive(Default)]
struct Inner {
    readings: HashMap<MeterPath, Reading>,
    refused: HashSet<MeterPath>,
    latest: Option<Instant>,
}

/// The levels of one connection.
pub(crate) struct Meters {
    inner: Mutex<Inner>,
    pub(crate) generation: u64,
}

impl Meters {
    pub(crate) fn new() -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self {
            inner: Mutex::new(Inner::default()),
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn refuse(&self, path: MeterPath) {
        self.inner.lock().unwrap().refused.insert(path);
    }

    pub(crate) fn refused(&self, path: MeterPath) -> bool {
        self.inner.lock().unwrap().refused.contains(&path)
    }

    /// Reads one notification. Returns whether the line was a meter line.
    pub(crate) fn accept_line(&self, line: &str, facts: Option<&ModelFacts>) -> bool {
        let bytes = line.as_bytes();
        let Some((head, rest)) = token(bytes) else {
            return false;
        };
        if !head.eq_ignore_ascii_case(b"NOTIFY") {
            return false;
        }
        let Some((action, rest)) = token(rest) else {
            return false;
        };
        if !action.eq_ignore_ascii_case(b"mtr") {
            return false;
        }
        let Some(facts) = facts else {
            return true;
        };
        let Some((address, rest)) = token(rest) else {
            return true;
        };
        let Ok(address) = std::str::from_utf8(address) else {
            return true;
        };
        let Some(path) = MeterPath::from_address(address, facts) else {
            return true;
        };
        if !path.exists(facts) {
            return true;
        }
        let Some((name, mut rest)) = token(rest) else {
            return true;
        };
        if !name.eq_ignore_ascii_case(b"level") {
            return true;
        }
        let expected = path.channels(facts);
        let mut values = Vec::with_capacity(expected);
        while let Some((value, tail)) = token(rest) {
            let Some(byte) = hex_byte(value) else {
                return true;
            };
            if !accepts(facts.meter_scale, byte) {
                return true;
            }
            values.push(byte);
            rest = tail;
        }
        if values.len() != expected {
            return true;
        }
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap();
        inner.latest = Some(now);
        inner.readings.insert(path, Reading { at: now, values });
        true
    }

    pub(crate) fn fresh_instant(&self) -> Option<Instant> {
        let inner = self.inner.lock().unwrap();
        inner
            .latest
            .filter(|at| at.elapsed() <= STALE)
    }

    pub(crate) fn frame(&self, facts: &ModelFacts) -> MeterFrame {
        let inner = self.inner.lock().unwrap();
        if inner.latest.is_none_or(|at| at.elapsed() > STALE) {
            return MeterFrame {
                levels: Vec::new(),
            };
        }
        let mut levels = Vec::with_capacity(strips::strip_count(facts));
        for family in strips::ALL_FAMILIES {
            let part = Part::from_family(family, facts);
            let pickoff = part.and_then(|part| {
                if available(part, Pickoff::PreFader, facts) {
                    Some(Pickoff::PreFader)
                } else if available(part, Pickoff::PostOn, facts) {
                    Some(Pickoff::PostOn)
                } else {
                    None
                }
            });
            for index in 0..family.count(facts) {
                let raw = pickoff.and_then(|pickoff| {
                    strip_raw(&inner, facts, family, index, pickoff)
                });
                levels.push(raw.map_or(0.0, |byte| amplitude(byte, facts.meter_scale)));
            }
        }
        MeterFrame { levels }
    }

    pub(crate) fn taps(&self, facts: &ModelFacts) -> Option<Vec<Tap>> {
        let inner = self.inner.lock().unwrap();
        inner.latest.filter(|at| at.elapsed() <= STALE)?;
        let mut out = Vec::with_capacity(strips::strip_count(facts));
        for family in strips::ALL_FAMILIES {
            let part = Part::from_family(family, facts);
            let before_pickoff = match part {
                Some(Part::FxRtnCh) | None => Pickoff::PreFader,
                Some(_) => Pickoff::Input,
            };
            let before_ok = part.is_some_and(|part| available(part, before_pickoff, facts));
            let after_ok = part.is_some_and(|part| available(part, Pickoff::PostOn, facts));
            for index in 0..family.count(facts) {
                let before = if before_ok {
                    strip_raw(&inner, facts, family, index, before_pickoff)
                } else {
                    None
                };
                let after = if after_ok {
                    strip_raw(&inner, facts, family, index, Pickoff::PostOn)
                } else {
                    None
                };
                out.push(Tap {
                    before: before
                        .map_or(0.0, |byte| amplitude(byte, facts.meter_scale)),
                    after: after
                        .map_or(0.0, |byte| amplitude(byte, facts.meter_scale)),
                });
            }
        }
        Some(out)
    }

    pub(crate) fn output_snapshot(&self, facts: &ModelFacts) -> OutputMeterSnapshot {
        let inner = self.inner.lock().unwrap();
        let Some(at) = inner.latest.filter(|at| at.elapsed() <= STALE) else {
            return OutputMeterSnapshot {
                generation: self.generation,
                age_ms: 0,
                frames: Vec::new(),
            };
        };
        let mut frames = Vec::new();
        if let Some(levels) = part_levels(
            &inner,
            facts,
            Part::St,
            Pickoff::PostOn,
            0..usize::from(facts.main_positions),
        ) {
            frames.push(frame("main".to_string(), levels));
        }
        for family in [Family::Bus, Family::Sub, Family::FxRet, Family::Mtx] {
            for index in 0..family.count(facts) {
                let Some(part) = Part::from_family(family, facts) else {
                    continue;
                };
                let Some(positions) = strips::positions_of(family, index, facts) else {
                    continue;
                };
                let positions = positions.into_iter().map(usize::from);
                let Some(levels) =
                    part_levels(&inner, facts, part, Pickoff::PostOn, positions)
                else {
                    continue;
                };
                frames.push(frame(
                    strip_key(family.key(), index as u16 + 1),
                    levels,
                ));
            }
        }
        OutputMeterSnapshot {
            generation: self.generation,
            age_ms: at.elapsed().as_millis() as u64,
            frames,
        }
    }

    pub(crate) fn fx_levels(&self, facts: &ModelFacts) -> Vec<(u8, Option<f32>)> {
        let inner = self.inner.lock().unwrap();
        let count = Family::FxRet.count(facts);
        (0..count)
            .map(|index| {
                let level = strip_raw(&inner, facts, Family::FxRet, index, Pickoff::PostOn)
                    .map(|byte| amplitude(byte, facts.meter_scale));
                (index as u8 + 1, level)
            })
            .collect()
    }
}

fn fresh(inner: &Inner, path: MeterPath) -> Option<&Reading> {
    let reading = inner.readings.get(&path)?;
    (reading.at.elapsed() <= STALE).then_some(reading)
}

fn accepts(scale: MeterScale, byte: u8) -> bool {
    match scale {
        MeterScale::Standard => byte <= 127,
        MeterScale::Wide => true,
    }
}

const WIDE_POINTS: [(u8, f32); 13] = [
    (0, -190.0),
    (4, -130.0),
    (5, -120.0),
    (7, -100.0),
    (8, -95.0),
    (11, -80.0),
    (21, -60.0),
    (36, -45.0),
    (66, -30.0),
    (231, 3.0),
    (237, 6.0),
    (243, 12.0),
    (254, 34.0),
];

fn meter_db(byte: u8, scale: MeterScale) -> f32 {
    match scale {
        MeterScale::Standard => {
            if byte >= 127 {
                0.0
            } else {
                f32::from(byte) - 126.0
            }
        }
        MeterScale::Wide => {
            if byte == 255 {
                return 34.0;
            }
            if byte <= WIDE_POINTS[0].0 {
                return WIDE_POINTS[0].1;
            }
            for pair in WIDE_POINTS.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if byte <= b.0 {
                    let span = f32::from(b.0 - a.0);
                    return a.1 + (b.1 - a.1) * f32::from(byte - a.0) / span;
                }
            }
            WIDE_POINTS[WIDE_POINTS.len() - 1].1
        }
    }
}

fn amplitude(byte: u8, scale: MeterScale) -> f32 {
    let db = meter_db(byte, scale);
    10.0_f32.powf(db.min(0.0) / 20.0)
}

fn strip_raw(
    inner: &Inner,
    facts: &ModelFacts,
    family: Family,
    index: usize,
    pickoff: Pickoff,
) -> Option<u8> {
    let part = Part::from_family(family, facts)?;
    let reading = fresh(inner, MeterPath::new(part, pickoff, facts))?;
    let positions = strips::positions_of(family, index, facts)?;
    positions
        .into_iter()
        .filter_map(|x| reading.values.get(usize::from(x)).copied())
        .max()
}

fn part_levels(
    inner: &Inner,
    facts: &ModelFacts,
    part: Part,
    pickoff: Pickoff,
    positions: impl Iterator<Item = usize>,
) -> Option<Vec<f32>> {
    let reading = fresh(inner, MeterPath::new(part, pickoff, facts))?;
    let scale = facts.meter_scale;
    positions
        .map(|x| reading.values.get(x).copied().map(|byte| amplitude(byte, scale)))
        .collect()
}

fn frame(target: String, levels: Vec<f32>) -> OutputMeterFrame {
    OutputMeterFrame {
        target,
        levels,
        inferred: true,
        compressor_gr: None,
    }
}

pub struct Tap {
    pub before: f32,
    pub after: f32,
}

pub(crate) fn metered_strips(family: &StripFamily, facts: &ModelFacts) -> usize {
    if family.key == Family::Dca.key() || family.key == Family::FxSnd.key() {
        return 0;
    }
    let part = strips::ALL_FAMILIES
        .into_iter()
        .find(|known| known.key() == family.key)
        .and_then(|family| Part::from_family(family, facts));
    let metered = part.is_some_and(|part| {
        PICKOFFS
            .iter()
            .any(|pickoff| available(part, *pickoff, facts))
    });
    if metered {
        family.count
    } else {
        0
    }
}

pub(crate) fn input_level(family: &StripFamily, facts: &ModelFacts) -> bool {
    if family.key == Family::Ch.key() {
        available(Part::InCh, Pickoff::Input, facts)
    } else if family.key == Family::St.key() {
        available(Part::StInCh, Pickoff::Input, facts)
    } else {
        false
    }
}

fn output_targets(facts: &ModelFacts) -> Vec<String> {
    let mut out = Vec::new();
    if available(Part::St, Pickoff::PostOn, facts) {
        out.push("main".to_string());
    }
    for family in [Family::Bus, Family::Sub, Family::FxRet, Family::Mtx] {
        let Some(part) = Part::from_family(family, facts) else {
            continue;
        };
        if !available(part, Pickoff::PostOn, facts) {
            continue;
        }
        for index in 0..family.count(facts) {
            out.push(strip_key(family.key(), index as u16 + 1));
        }
    }
    out
}

impl YamahaDriver {
    pub(crate) fn meter_frame(&self) -> MeterFrame {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return MeterFrame {
                levels: Vec::new(),
            };
        };
        live.meters.frame(&live.facts)
    }

    pub fn meter_taps(&self) -> Option<Vec<Tap>> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        live.meters.taps(&live.facts)
    }

    pub(crate) fn metered_at(&self) -> Option<Instant> {
        let guard = self.link.read().unwrap();
        let live = guard.as_ref()?;
        live.meters.fresh_instant()
    }

    pub fn effect_levels(&self) -> Vec<(u8, Option<f32>)> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            let facts = *self.planned;
            return (1..=Family::FxRet.count(&facts) as u8)
                .map(|slot| (slot, None))
                .collect();
        };
        live.meters.fx_levels(&live.facts)
    }

    pub(crate) fn output_targets(&self) -> Vec<String> {
        output_targets(&self.model_facts())
    }

    pub(crate) fn output_levels(&self) -> OutputMeterSnapshot {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return OutputMeterSnapshot {
                generation: 0,
                age_ms: 0,
                frames: Vec::new(),
            };
        };
        live.meters.output_snapshot(&live.facts)
    }
}
