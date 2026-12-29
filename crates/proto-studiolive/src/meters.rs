//! UDP level and gain-reduction meters.
use crate::models::Facts;
use crate::strips::{self, Family};
use crate::wire;
use crate::StudioLiveDriver;
use openfader_core::{
    strip_key, DynamicsMeterFrame, MeterFrame, OutputMeterFrame, OutputMeterSnapshot,
    StripFamily,
};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const STALE: Duration = Duration::from_secs(2);
const MAX_VALUES: usize = 4096;
const FULL_SCALE: f64 = 65535.0;

pub(crate) const TAPS: &[&str] = &["in", "post", "gr_gate", "gr_comp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    Level,
    Reduction,
}

#[derive(Clone, Copy, Debug)]
struct Section {
    group: u8,
    tap: u8,
    offset: usize,
    count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Packet {
    stream: Stream,
    values: Vec<u16>,
    sections: Vec<Section>,
}

impl Packet {
    fn section(&self, group: u8, tap: u8) -> Option<&[u16]> {
        let section = self
            .sections
            .iter()
            .find(|section| section.group == group && section.tap == tap)?;
        self.values
            .get(section.offset..section.offset.checked_add(section.count)?)
    }
}

/// Parse one `MS` UDP datagram from the mixer.
pub(crate) fn parse_datagram(data: &[u8]) -> Option<Packet> {
    if data.len() < 12
        || !data.starts_with(&wire::MAGIC)
        || data[6] != b'M'
        || data[7] != b'S'
    {
        return None;
    }
    let payload = &data[12..];
    if payload.len() < 8 {
        return None;
    }
    let stream = if payload.starts_with(b"levl") {
        Stream::Level
    } else if payload.starts_with(b"redu") {
        Stream::Reduction
    } else {
        return None;
    };
    if payload[4] != 0 || payload[5] != 0 {
        return None;
    }
    let count = usize::from(u16::from_le_bytes([payload[6], payload[7]]));
    if count > MAX_VALUES {
        return None;
    }
    let values_end = 8usize.checked_add(count.checked_mul(2)?)?;
    if payload.len() < values_end.checked_add(1)? {
        return None;
    }
    let values = payload[8..values_end]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    let section_count = usize::from(payload[values_end]);
    let sections_end = values_end
        .checked_add(1)?
        .checked_add(section_count.checked_mul(6)?)?;
    if payload.len() != sections_end {
        return None;
    }
    let mut sections = Vec::with_capacity(section_count);
    let mut at = values_end + 1;
    for _ in 0..section_count {
        let group = payload[at];
        let tap = payload[at + 1];
        let offset = usize::from(u16::from_le_bytes([payload[at + 2], payload[at + 3]]));
        let count = usize::from(u16::from_le_bytes([payload[at + 4], payload[at + 5]]));
        at += 6;
        if offset.checked_add(count)? > values.len() {
            return None;
        }
        sections.push(Section {
            group,
            tap,
            offset,
            count,
        });
    }
    Some(Packet {
        stream,
        values,
        sections,
    })
}

fn amplitude(raw: u16) -> f32 {
    raw as f32 / FULL_SCALE as f32
}

fn level_db(raw: u16) -> f32 {
    if raw == 0 {
        -120.0
    } else {
        (20.0 * (f64::from(raw) / FULL_SCALE).log10()) as f32
    }
}

fn reduction_db(raw: u16) -> f32 {
    if raw == u16::MAX {
        0.0
    } else if raw == 0 {
        120.0
    } else {
        (-20.0 * (f64::from(raw) / FULL_SCALE).log10()).clamp(0.0, 120.0) as f32
    }
}

pub(crate) struct Meters {
    last: Mutex<Last>,
    listeners: tokio::sync::broadcast::Sender<MeterFrame>,
    pub(crate) generation: u64,
}

#[derive(Default)]
struct Last {
    levels: Option<(Instant, Arc<Packet>)>,
    reduction: Option<(Instant, Arc<Packet>)>,
}

impl Meters {
    pub(crate) fn new() -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        Self {
            last: Mutex::new(Last::default()),
            listeners: tokio::sync::broadcast::channel(32).0,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn receive(&self, packet: Packet, facts: &Facts) {
        let packet = Arc::new(packet);
        match packet.stream {
            Stream::Level => {
                if self.listeners.receiver_count() > 0 {
                    let _ = self.listeners.send(strip_levels(&packet, facts));
                }
                if let Ok(mut last) = self.last.lock() {
                    last.levels = Some((Instant::now(), packet));
                }
            }
            Stream::Reduction => {
                if let Ok(mut last) = self.last.lock() {
                    last.reduction = Some((Instant::now(), packet));
                }
            }
        }
    }

    fn fresh_levels(&self) -> Option<(Instant, Arc<Packet>)> {
        let last = self.last.lock().ok()?;
        last.levels
            .clone()
            .filter(|(at, _)| at.elapsed() <= STALE)
    }

    fn fresh_reduction(&self) -> Option<(Instant, Arc<Packet>)> {
        let last = self.last.lock().ok()?;
        last.reduction
            .clone()
            .filter(|(at, _)| at.elapsed() <= STALE)
    }

    fn timestamps(&self) -> Option<(Option<Instant>, Option<Instant>)> {
        let last = self.last.lock().ok()?;
        let level = last
            .levels
            .as_ref()
            .filter(|(at, _)| at.elapsed() <= STALE)
            .map(|(at, _)| *at);
        let reduction = last
            .reduction
            .as_ref()
            .filter(|(at, _)| at.elapsed() <= STALE)
            .map(|(at, _)| *at);
        if level.is_none() && reduction.is_none() {
            None
        } else {
            Some((level, reduction))
        }
    }
}

fn metered_families() -> [Family; 3] {
    [Family::Ch, Family::Bus, Family::Main]
}

fn fill_levels(levels: &mut [f32], facts: &Facts, packet: &Packet) {
    for family in metered_families() {
        let count = family.count(facts);
        let first = family.first(facts);
        let section = match family {
            Family::Ch => packet.section(0, 0),
            Family::Bus => packet.section(4, 0),
            Family::Main => packet.section(7, 0),
            _ => None,
        };
        let Some(values) = section else {
            continue;
        };
        if family == Family::Main {
            if let Some(slot) = levels.get_mut(first) {
                *slot = values
                    .iter()
                    .take(2)
                    .copied()
                    .max()
                    .map_or(0.0, amplitude);
            }
            continue;
        }
        for index in 0..count {
            let Some(slot) = levels.get_mut(first + index) else {
                break;
            };
            *slot = values.get(index).copied().map_or(0.0, amplitude);
        }
    }
}

fn strip_levels(packet: &Packet, facts: &Facts) -> MeterFrame {
    let mut levels = vec![0.0; strips::strip_count(facts)];
    fill_levels(&mut levels, facts, packet);
    MeterFrame { levels }
}

fn reduction_for(packet: &Packet, family: Family, block: u8, index: usize) -> Option<f32> {
    let group = match family {
        Family::Ch => 0,
        Family::Bus => 4,
        Family::Main => 7,
        _ => return None,
    };
    let values = packet.section(group, block)?;
    if family == Family::Main {
        let raw = values
            .iter()
            .take(2)
            .copied()
            .filter(|raw| *raw != u16::MAX)
            .max()?;
        return Some(reduction_db(raw));
    }
    values.get(index).map(|raw| reduction_db(*raw))
}

pub(crate) fn metered_strips(family: &StripFamily) -> usize {
    if metered_families()
        .iter()
        .any(|known| known.key() == family.key)
    {
        family.count
    } else {
        0
    }
}

pub(crate) fn input_level(family: &StripFamily) -> bool {
    family.key == Family::Ch.key()
}

pub(crate) struct Tap {
    pub before: f32,
    pub after: f32,
    pub gate_reduction_db: Option<f32>,
    pub comp_reduction_db: Option<f32>,
}

impl StudioLiveDriver {
    fn levels(&self) -> Option<(u64, Instant, Arc<Packet>, Facts)> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        let (at, packet) = live.meters.fresh_levels()?;
        Some((live.meters.generation, at, packet, live.facts()))
    }

    fn reductions(&self) -> Option<Arc<Packet>> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        live.meters.fresh_reduction().map(|(_, packet)| packet)
    }

    pub(crate) fn meter_frame(&self) -> MeterFrame {
        self.levels().map_or(
            MeterFrame { levels: Vec::new() },
            |(_, _, packet, facts)| strip_levels(&packet, &facts),
        )
    }

    pub(crate) fn listen_to_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("studiolive: not connected"))?;
        Ok(live.meters.listeners.subscribe())
    }

    pub(crate) fn meter_timestamps(&self) -> Option<(Option<Instant>, Option<Instant>)> {
        let guard = self.link.read().ok()?;
        let live = guard.as_ref()?;
        live.meters.timestamps()
    }

    pub fn meter_readings(&self) -> Option<Vec<Tap>> {
        let (_, _, packet, facts) = self.levels()?;
        let reduction = self.reductions();
        let mut out = vec![
            Tap {
                before: 0.0,
                after: 0.0,
                gate_reduction_db: None,
                comp_reduction_db: None,
            };
            strips::strip_count(&facts)
        ];
        for family in metered_families() {
            let first = family.first(&facts);
            let count = family.count(&facts);
            for index in 0..count {
                let Some(slot) = out.get_mut(first + index) else {
                    break;
                };
                let (before, after) = match family {
                    Family::Ch => {
                        let pre = packet.section(0, 0).and_then(|v| v.get(index));
                        let post = packet.section(0, 6).and_then(|v| v.get(index));
                        let before = pre.copied().map_or(0.0, amplitude);
                        let after = post.or(pre).copied().map_or(0.0, amplitude);
                        (before, after)
                    }
                    Family::Bus => {
                        let level = packet
                            .section(4, 0)
                            .and_then(|v| v.get(index))
                            .copied()
                            .map_or(0.0, amplitude);
                        (level, level)
                    }
                    Family::Main => {
                        let level = packet
                            .section(7, 0)
                            .map(|v| {
                                v.iter().take(2).copied().max().map_or(0.0, amplitude)
                            })
                            .unwrap_or(0.0);
                        (level, level)
                    }
                    _ => (0.0, 0.0),
                };
                slot.before = before;
                slot.after = after;
                if let Some(reduction) = &reduction {
                    slot.gate_reduction_db = if family == Family::Ch {
                        reduction_for(reduction, family, 1, index)
                    } else {
                        None
                    };
                    slot.comp_reduction_db = reduction_for(reduction, family, 2, index);
                }
            }
        }
        Some(out)
    }

    pub(crate) fn output_targets(&self) -> Vec<String> {
        let facts = self.model_facts();
        let mut targets = vec!["main".to_string()];
        for index in 0..Family::Bus.count(&facts) {
            targets.push(strip_key(Family::Bus.key(), index as u16 + 1));
        }
        targets
    }

    pub(crate) fn output_levels(&self) -> OutputMeterSnapshot {
        let Some((generation, at, packet, facts)) = self.levels() else {
            let generation = {
                let guard = self.link.read().ok();
                guard
                    .and_then(|guard| guard.as_ref().map(|live| live.meters.generation))
                    .unwrap_or(0)
            };
            return OutputMeterSnapshot {
                generation,
                age_ms: 0,
                frames: Vec::new(),
            };
        };
        let mut frames = Vec::new();
        if let Some(values) = packet.section(7, 0) {
            if let Some(first) = values.first().copied() {
                let right = values.get(1).copied().unwrap_or(first);
                frames.push(OutputMeterFrame {
                    target: "main".to_string(),
                    levels: vec![amplitude(first), amplitude(right)],
                    inferred: true,
                    compressor_gr: None,
                });
            }
        }
        if let Some(values) = packet.section(4, 0) {
            for index in 0..Family::Bus.count(&facts) {
                let Some(raw) = values.get(index) else {
                    break;
                };
                frames.push(OutputMeterFrame {
                    target: strip_key(Family::Bus.key(), index as u16 + 1),
                    levels: vec![amplitude(*raw)],
                    inferred: true,
                    compressor_gr: None,
                });
            }
        }
        OutputMeterSnapshot {
            generation,
            age_ms: at.elapsed().as_millis() as u64,
            frames,
        }
    }

    pub(crate) fn dynamics_channels(&self) -> Vec<u16> {
        let facts = self.model_facts();
        let mut out = Vec::new();
        for family in metered_families() {
            let first = family.first(&facts);
            let count = family.count(&facts);
            for index in 0..count {
                out.push((first + index) as u16);
            }
        }
        out
    }

    pub(crate) fn dynamics_levels(&self) -> Vec<DynamicsMeterFrame> {
        let Some(reduction) = self.reductions() else {
            return Vec::new();
        };
        let facts = self.model_facts();
        let mut out = Vec::new();
        for family in metered_families() {
            let first = family.first(&facts);
            let count = family.count(&facts);
            for index in 0..count {
                let gate = if family == Family::Ch {
                    reduction_for(&reduction, family, 1, index)
                } else {
                    None
                };
                let comp = reduction_for(&reduction, family, 2, index);
                if gate.is_none() && comp.is_none() {
                    continue;
                }
                out.push(DynamicsMeterFrame {
                    ch: (first + index) as u16,
                    gate_in: None,
                    gate_reduction: gate,
                    gate_out: None,
                    comp_in: None,
                    comp_reduction: comp,
                    comp_out: None,
                });
            }
        }
        out
    }

    /// Raw level in dBFS, for diagnostics and tests.
    pub fn meter_db(raw: u16) -> f32 {
        level_db(raw)
    }

    /// Whether a datagram came from the mixer IP this session dialled.
    pub(crate) fn accepted_source(source: IpAddr, mixer: IpAddr) -> bool {
        source == mixer
    }
}
