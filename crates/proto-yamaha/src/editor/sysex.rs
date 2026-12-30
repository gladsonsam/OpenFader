//! CL/QL parameter SysEx connection (TCP 50000).

use super::link::{Outbound, Session, supervise};
use crate::models::{self, ModelFacts};
use crate::strips::{self, Family};
use anyhow::{anyhow, bail, ensure};
use openfader_core::{ParamUpdate, ParamValue, StripId};
use openfader_transport::read_only::Traffic;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

pub(crate) const PORT: u16 = 50000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_millis(300);
const STEREO_INPUT_BASE: u16 = 72;
const MAX_CHANNEL: u16 = 127;

const CH: u8 = 1;
const ST: u8 = 2;
const BUS: u8 = 4;
const MTX: u8 = 8;
const MAIN: u8 = 16;
const SUB: u8 = 32;
const INPUT: u8 = CH | ST;

const Q_VALUES: [f32; 41] = [
    10.0, 9.0, 8.0, 7.0, 6.3, 5.6, 5.0, 4.5, 4.0, 3.5, 3.2, 2.8, 2.5, 2.2, 2.0, 1.8, 1.6, 1.4,
    1.2, 1.1, 1.0, 0.90, 0.80, 0.70, 0.63, 0.56, 0.50, 0.45, 0.40, 0.35, 0.32, 0.28, 0.25,
    0.22, 0.20, 0.18, 0.16, 0.14, 0.12, 0.11, 0.10,
];
const RATIO_VALUES: [f32; 16] = [
    1.0, 1.1, 1.3, 1.5, 1.7, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 8.0, 10.0, 20.0, 101.0,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Eq,
    Gate,
    Comp,
}

#[derive(Clone, Copy)]
enum Scale {
    Bool,
    Tenths(i32, i32),
    Whole(i32, i32),
    /// Whole dB downwards, shown as a depth.
    Depth(i32),
    /// Twelve steps in an octave, 4 is 20 Hz. The highest step.
    Freq(i32),
    Table(&'static [f32]),
    Type,
}

struct Row {
    id: &'static str,
    code: u64,
    scale: Scale,
    families: u8,
    section: Section,
}

const fn row(id: &'static str, code: u64, scale: Scale, families: u8, section: Section) -> Row {
    Row {
        id,
        code,
        scale,
        families,
        section,
    }
}

const GAIN: Scale = Scale::Tenths(-180, 180);
const FREQ: Scale = Scale::Freq(124);
const Q: Scale = Scale::Table(&Q_VALUES);

const fn comp_rows(base: u64, to: u8) -> [Row; 7] {
    [
        row("_comp_type", base + 1, Scale::Type, to, Section::Comp),
        row("comp_on", base, Scale::Bool, to, Section::Comp),
        row("comp_thr", base + 0x10, Scale::Tenths(-540, 0), to, Section::Comp),
        row("comp_ratio", base + 0x0d, Scale::Table(&RATIO_VALUES), to, Section::Comp),
        row("comp_att", base + 0x09, Scale::Whole(0, 120), to, Section::Comp),
        row("comp_knee", base + 0x0f, Scale::Whole(0, 5), to, Section::Comp),
        row("comp_makeup", base + 0x0e, Scale::Tenths(0, 180), to, Section::Comp),
    ]
}

const fn eq_rows(base: u64, to: u8) -> [Row; 13] {
    [
        row("eq_on", base + 0x02, Scale::Bool, to, Section::Eq),
        row("eq1_q", base + 0x08, Q, to, Section::Eq),
        row("eq1_freq", base + 0x09, FREQ, to, Section::Eq),
        row("eq1_gain", base + 0x0a, GAIN, to, Section::Eq),
        row("eq2_q", base + 0x0c, Q, to, Section::Eq),
        row("eq2_freq", base + 0x0d, FREQ, to, Section::Eq),
        row("eq2_gain", base + 0x0e, GAIN, to, Section::Eq),
        row("eq3_q", base + 0x10, Q, to, Section::Eq),
        row("eq3_freq", base + 0x11, FREQ, to, Section::Eq),
        row("eq3_gain", base + 0x12, GAIN, to, Section::Eq),
        row("eq4_q", base + 0x14, Q, to, Section::Eq),
        row("eq4_freq", base + 0x15, FREQ, to, Section::Eq),
        row("eq4_gain", base + 0x16, GAIN, to, Section::Eq),
    ]
}

/// The first and last band of an output turn into its filters.
const fn filter_rows(base: u64, to: u8) -> [Row; 4] {
    [
        row("hpf_on", base + 0x05, Scale::Bool, to, Section::Eq),
        row("yamaha:lpf_on", base + 0x06, Scale::Bool, to, Section::Eq),
        row("hpf_freq", base + 0x09, FREQ, to, Section::Eq),
        row("yamaha:lpf_freq", base + 0x15, FREQ, to, Section::Eq),
    ]
}

static BLOCKS: &[&[Row]] = &[
    &[
        row("_gate_type", 0x01_003D_0001, Scale::Type, INPUT, Section::Gate),
        row("gate_on", 0x01_003D_0000, Scale::Bool, INPUT, Section::Gate),
        row("gate_thr", 0x01_003D_0010, Scale::Tenths(-720, 0), INPUT, Section::Gate),
        row("gate_att", 0x01_003D_0009, Scale::Whole(0, 120), INPUT, Section::Gate),
        row("gate_range", 0x01_003D_000A, Scale::Depth(70), INPUT, Section::Gate),
        row("hpf_on", 0x01_0042_0000, Scale::Bool, INPUT, Section::Eq),
        row("hpf_freq", 0x01_0042_0001, Scale::Freq(63), INPUT, Section::Eq),
    ],
    &comp_rows(0x01_0040_0000, INPUT),
    &eq_rows(0x01_0043_0000, INPUT),
    &comp_rows(0x01_0058_0000, BUS),
    &eq_rows(0x01_005A_0000, BUS),
    &filter_rows(0x01_005A_0000, BUS),
    &comp_rows(0x01_0069_0000, MTX),
    &eq_rows(0x01_006B_0000, MTX),
    &filter_rows(0x01_006B_0000, MTX),
    &comp_rows(0x01_0077_0000, MAIN | SUB),
    &eq_rows(0x01_0079_0000, MAIN | SUB),
    &filter_rows(0x01_0079_0000, MAIN | SUB),
];

fn rows() -> impl Iterator<Item = &'static Row> {
    BLOCKS.iter().copied().flatten()
}

fn public_row(param: &str, families: u8) -> Option<&'static Row> {
    rows().find(|row| is_public(row) && row.id == param && row.families & families != 0)
}

pub(crate) const RANGES: &[(&str, f32, f32)] = &[
    ("eq1_freq", 20.0, 20480.0),
    ("eq2_freq", 20.0, 20480.0),
    ("eq3_freq", 20.0, 20480.0),
    ("eq4_freq", 20.0, 20480.0),
    ("eq1_gain", -18.0, 18.0),
    ("eq2_gain", -18.0, 18.0),
    ("eq3_gain", -18.0, 18.0),
    ("eq4_gain", -18.0, 18.0),
    ("eq1_q", 0.1, 10.0),
    ("eq2_q", 0.1, 10.0),
    ("eq3_q", 0.1, 10.0),
    ("eq4_q", 0.1, 10.0),
    ("hpf_freq", 20.0, 20480.0),
    ("yamaha:lpf_freq", 20.0, 20480.0),
    ("gate_thr", -72.0, 0.0),
    ("gate_range", 0.0, 70.0),
    ("gate_att", 0.0, 120.0),
    ("comp_thr", -54.0, 0.0),
    ("comp_ratio", 1.0, 101.0),
    ("comp_att", 0.0, 120.0),
    ("comp_knee", 0.0, 5.0),
    ("comp_makeup", 0.0, 18.0),
];

const INPUT_KEYS: &[&str] = &["ch", "st"];
const OUTPUT_KEYS: &[&str] = &["bus", "mtx", "main", "sub"];
const ALL_KEYS: &[&str] = &["ch", "st", "bus", "mtx", "main", "sub"];

pub(crate) fn is_param(param: &str) -> bool {
    public_row(param, u8::MAX).is_some()
}

pub(crate) fn families_for(param: &str) -> Option<&'static [&'static str]> {
    if !is_param(param) {
        return None;
    }
    if param.starts_with("gate_") {
        Some(INPUT_KEYS)
    } else if param.starts_with("yamaha:lpf_") {
        Some(OUTPUT_KEYS)
    } else {
        Some(ALL_KEYS)
    }
}

pub(crate) fn addr(text_addr: &str) -> Option<String> {
    super::link::port_addr(text_addr, PORT)
}

fn is_public(row: &Row) -> bool {
    !row.id.starts_with('_')
}

fn family_bit(family: Family) -> Option<u8> {
    match family {
        Family::Ch => Some(CH),
        Family::St => Some(ST),
        Family::Bus => Some(BUS),
        Family::Mtx => Some(MTX),
        Family::Main => Some(MAIN),
        Family::Sub => Some(SUB),
        _ => None,
    }
}

fn strip_channel(facts: &ModelFacts, family: Family, index: usize) -> Option<u16> {
    let channel = match family {
        Family::Ch => u16::try_from(index).ok()?,
        Family::St => STEREO_INPUT_BASE.checked_add(u16::try_from(index).ok()?.checked_mul(2)?)?,
        Family::Bus | Family::Mtx => u16::try_from(index).ok()?,
        Family::Main => 0,
        Family::Sub => facts.mono_x,
        _ => return None,
    };
    (channel < MAX_CHANNEL).then_some(channel)
}

fn strip_for_channel(
    facts: &ModelFacts,
    row: &'static Row,
    channel: u16,
) -> Option<(Family, usize)> {
    if row.families & BUS != 0 && channel < facts.mono_mixes {
        return Some((Family::Bus, usize::from(channel)));
    }
    if row.families & MTX != 0 && channel < facts.matrices {
        return Some((Family::Mtx, usize::from(channel)));
    }
    if row.families & MAIN != 0 && channel == 0 {
        return Some((Family::Main, 0));
    }
    if row.families & SUB != 0 && channel == facts.mono_x {
        return Some((Family::Sub, 0));
    }
    if row.families & CH != 0 && channel < facts.inputs {
        return Some((Family::Ch, usize::from(channel)));
    }
    if row.families & ST != 0 && channel >= STEREO_INPUT_BASE {
        let offset = channel - STEREO_INPUT_BASE;
        if offset.is_multiple_of(2) {
            let index = usize::from(offset / 2);
            if index < Family::St.count(facts) {
                return Some((Family::St, index));
            }
        }
    }
    None
}

impl Scale {
    fn limits(self) -> (i32, i32) {
        match self {
            Scale::Bool => (0, 1),
            Scale::Tenths(min, max) | Scale::Whole(min, max) => (min, max),
            Scale::Depth(depth) => (-depth, 0),
            Scale::Freq(max) => (4, max),
            Scale::Table(values) => (0, values.len() as i32 - 1),
            Scale::Type => (0, i32::MAX),
        }
    }

    fn check(self, raw: i32) -> anyhow::Result<i32> {
        let (min, max) = self.limits();
        ensure!((min..=max).contains(&raw), "{raw} is out of range {min}..{max}");
        Ok(raw)
    }

    fn decode(self, raw: i32) -> anyhow::Result<ParamValue> {
        let raw = self.check(raw)?;
        Ok(ParamValue::Float(match self {
            Scale::Bool => return Ok(ParamValue::Bool(raw == 1)),
            Scale::Tenths(..) => raw as f32 / 10.0,
            Scale::Whole(..) | Scale::Type => raw as f32,
            Scale::Depth(_) => -raw as f32,
            Scale::Freq(_) => 20.0 * 2.0_f32.powf((raw - 4) as f32 / 12.0),
            Scale::Table(values) => values[raw as usize],
        }))
    }

    fn encode(self, value: &ParamValue) -> anyhow::Result<i32> {
        let number = match (self, value) {
            (Scale::Bool, ParamValue::Bool(on)) => return Ok(i32::from(*on)),
            (Scale::Bool | Scale::Type, _) => bail!("expected a switch"),
            (_, ParamValue::Float(number)) if number.is_finite() => f64::from(*number),
            _ => bail!("expected a number"),
        };
        self.check(match self {
            Scale::Tenths(..) => (number * 10.0).round() as i32,
            Scale::Depth(_) => -number.round() as i32,
            Scale::Freq(_) => (4.0 + 12.0 * (number / 20.0).log2()).round() as i32,
            Scale::Table(values) => {
                let away = |value: &f32| (f64::from(*value) - number).abs();
                let nearest = values.iter().enumerate().min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)));
                nearest.map_or(0, |(index, _)| index as i32)
            }
            _ => number.round() as i32,
        })
    }
}

struct Store {
    facts: ModelFacts,
    live: bool,
    values: HashMap<(u64, u16), i32>,
    announced: HashMap<(u16, &'static str), ParamValue>,
    revision: u64,
    /// When the new values since the last revision were last told.
    grown: Option<Instant>,
    updates: broadcast::Sender<ParamUpdate>,
}

impl Store {
    fn new(facts: ModelFacts, updates: broadcast::Sender<ParamUpdate>) -> Self {
        Self {
            facts,
            live: false,
            values: HashMap::new(),
            announced: HashMap::new(),
            revision: 0,
            grown: None,
            updates,
        }
    }

    /// Tells about new values once a second, and when all have arrived.
    fn tell_growth(&mut self, all: bool) {
        let due = |since: Instant| all || since.elapsed() >= Duration::from_secs(1);
        if self.grown.is_some_and(due) {
            self.grown = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn set_live(&mut self) {
        if !self.live {
            self.live = true;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn reset(&mut self) {
        let changed = self.live || !self.values.is_empty() || !self.announced.is_empty();
        self.live = false;
        self.values.clear();
        self.announced.clear();
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn capabilities(&self) -> &'static [&'static str] {
        if !self.live {
            return crate::params::capabilities(&self.facts);
        }
        static LISTS: [OnceLock<Vec<&'static str>>; models::COUNT] =
            [const { OnceLock::new() }; models::COUNT];
        LISTS[self.facts.model.index()]
            .get_or_init(|| {
                let mut list = crate::params::capabilities(&self.facts).to_vec();
                for row in rows().filter(|row| is_public(row)) {
                    if !list.contains(&row.id) {
                        list.push(row.id);
                    }
                }
                list
            })
            .as_slice()
    }

    fn applicable(&self, param: &str) -> Vec<u16> {
        if !self.live {
            return Vec::new();
        }
        let mut out = Vec::new();
        for index in 0..strips::strip_count(&self.facts) as u16 {
            let strip = StripId(index);
            let Some((family, family_index)) = strips::resolve(strip, &self.facts) else {
                continue;
            };
            let Some(bit) = family_bit(family) else {
                continue;
            };
            let Some(row) = public_row(param, bit) else {
                continue;
            };
            if self.view(row, family, family_index).is_ok() {
                out.push(index);
            }
        }
        out
    }

    fn read_value(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let (family, family_index) = strips::resolve(strip, &self.facts)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let bit = family_bit(family)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let row = public_row(param, bit)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        self.view(row, family, family_index)
            .map_err(|reason| anyhow!("yamaha: {reason}"))
    }

    fn view(
        &self,
        row: &'static Row,
        family: Family,
        family_index: usize,
    ) -> Result<ParamValue, String> {
        if !self.live {
            return Err("editor connection is not ready".into());
        }
        let bit = family_bit(family).ok_or_else(|| "not available here".to_string())?;
        if row.families & bit == 0 {
            return Err(format!("{} is not available here", row.id));
        }
        let channel = strip_channel(&self.facts, family, family_index)
            .ok_or_else(|| "channel is not available".to_string())?;
        if matches!(row.section, Section::Gate | Section::Comp) {
            let kind = rows()
                .find(|other| {
                    matches!(other.scale, Scale::Type)
                        && other.section == row.section
                        && other.families & bit != 0
                })
                .ok_or_else(|| "dynamics type is not reported".to_string())?;
            let raw = self
                .values
                .get(&(kind.code, channel))
                .copied()
                .ok_or_else(|| "dynamics type is not reported".to_string())?;
            let expected = if row.section == Section::Gate { 0 } else { 2 };
            if raw != expected {
                let name = if row.section == Section::Gate {
                    "gate"
                } else {
                    "compressor"
                };
                return Err(format!("dynamics type {raw} has no {name} scale"));
            }
        }
        let raw = self
            .values
            .get(&(row.code, channel))
            .copied()
            .ok_or_else(|| format!("{} is not reported", row.id))?;
        row.scale
            .decode(raw)
            .map_err(|error| format!("{}: {error}", row.id))
    }

    fn write_values(
        &self,
        strip: StripId,
        param: &str,
        value: &ParamValue,
    ) -> anyhow::Result<Vec<(u64, u16, i32)>> {
        let (family, family_index) = strips::resolve(strip, &self.facts)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let bit = family_bit(family)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let row = public_row(param, bit)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        self.view(row, family, family_index)
            .map_err(|reason| anyhow!("yamaha: {reason}"))?;
        let raw = row
            .scale
            .encode(value)
            .map_err(|error| anyhow!("yamaha: {param} {error}"))?;
        let first = strip_channel(&self.facts, family, family_index)
            .ok_or_else(|| anyhow!("yamaha: {param} is not available on this strip"))?;
        let second = match family {
            Family::St => Some(first + 1),
            Family::Main if self.facts.main_positions > 1 => Some(1),
            _ => None,
        };
        let channels = std::iter::once(first).chain(second);
        Ok(channels.map(|channel| (row.code, channel, raw)).collect())
    }

    fn apply_frame(&mut self, code: u64, channel: u16, raw: i32) {
        if channel >= MAX_CHANNEL {
            return;
        }
        let rows: Vec<&'static Row> = rows().filter(|row| row.code == code).collect();
        if !rows
            .iter()
            .any(|row| strip_for_channel(&self.facts, row, channel).is_some())
        {
            return;
        }
        let key = (code, channel);
        let old = self.values.get(&key).copied();
        if old == Some(raw) {
            return;
        }
        let is_type = rows.iter().any(|row| matches!(row.scale, Scale::Type));
        self.values.insert(key, raw);
        if old.is_none() {
            self.grown.get_or_insert_with(Instant::now);
        } else if is_type {
            self.revision = self.revision.wrapping_add(1);
        }
        for row in rows {
            let Some((family, family_index)) =
                strip_for_channel(&self.facts, row, channel)
            else {
                continue;
            };
            let Some(strip) = strips::strip_of(family, family_index, &self.facts) else {
                continue;
            };
            if is_public(row) {
                self.publish_row(strip, family, family_index, row);
            } else if is_type {
                self.publish_section(strip, family, family_index, row.section);
            }
        }
    }

    fn publish_row(
        &mut self,
        strip: StripId,
        family: Family,
        family_index: usize,
        row: &'static Row,
    ) {
        let key = (strip.0, row.id);
        match self.view(row, family, family_index) {
            Ok(value) => {
                if self.announced.get(&key) != Some(&value) {
                    self.announced.insert(key, value.clone());
                    let _ = self.updates.send(ParamUpdate {
                        received_at: Instant::now(),
                        strip,
                        param: row.id.to_string(),
                        value,
                    });
                }
            }
            Err(_) => {
                self.announced.remove(&key);
            }
        }
    }

    fn publish_section(
        &mut self,
        strip: StripId,
        family: Family,
        family_index: usize,
        section: Section,
    ) {
        let Some(bit) = family_bit(family) else {
            return;
        };
        let of_section = |row: &&Row| row.section == section && row.families & bit != 0;
        for row in rows().filter(|row| is_public(row)).filter(of_section) {
            self.publish_row(strip, family, family_index, row);
        }
    }
}

fn request_list(facts: &ModelFacts) -> Vec<(u64, u16)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (family, bit) in [
        (Family::Ch, CH),
        (Family::St, ST),
        (Family::Bus, BUS),
        (Family::Mtx, MTX),
        (Family::Main, MAIN),
        (Family::Sub, SUB),
    ] {
        for index in 0..family.count(facts) {
            let Some(channel) = strip_channel(facts, family, index) else {
                continue;
            };
            for row in rows().filter(|row| row.families & bit != 0) {
                if seen.insert((row.code, channel)) {
                    out.push((row.code, channel));
                }
            }
        }
    }
    out
}

fn code_bytes(code: u64) -> [u8; 5] {
    [
        ((code >> 32) & 0x7f) as u8,
        ((code >> 24) & 0x7f) as u8,
        ((code >> 16) & 0x7f) as u8,
        ((code >> 8) & 0x7f) as u8,
        (code & 0x7f) as u8,
    ]
}

fn frame(kind: u8, code: u64, channel: u16) -> Vec<u8> {
    let mut frame = vec![0xf0, 0x43, kind, 0x3e, 0x19];
    frame.extend_from_slice(&code_bytes(code));
    frame.extend_from_slice(&[(channel >> 7) as u8 & 0x7f, channel as u8 & 0x7f]);
    frame
}

fn request_frame(code: u64, channel: u16) -> Vec<u8> {
    let mut frame = frame(0x30, code, channel);
    frame.push(0xf7);
    frame
}

fn write_frame(code: u64, channel: u16, raw: i32) -> Vec<u8> {
    let mut frame = frame(0x10, code, channel);
    let value = raw as u32;
    frame.extend((0..5).rev().map(|place| (value >> (7 * place)) as u8 & 0x7f));
    frame.push(0xf7);
    frame
}

fn decode_frames(buffer: &mut Vec<u8>) -> Vec<(u64, u16, i32)> {
    let mut out = Vec::new();
    loop {
        let Some(start) = buffer.iter().position(|byte| *byte == 0xf0) else {
            buffer.clear();
            break;
        };
        if start > 0 {
            buffer.drain(..start);
        }
        let Some(end) = buffer.iter().skip(1).position(|byte| *byte == 0xf7) else {
            if buffer.len() > 64 {
                buffer.clear();
            }
            break;
        };
        let frame: Vec<u8> = buffer.drain(..=end + 1).collect();
        if frame.len() != 18
            || frame[1..5] != [0x43, 0x10, 0x3e, 0x19]
            || frame[5..17].iter().any(|byte| *byte > 0x7f)
        {
            continue;
        }
        let code = (u64::from(frame[5]) << 32)
            | (u64::from(frame[6]) << 24)
            | (u64::from(frame[7]) << 16)
            | (u64::from(frame[8]) << 8)
            | u64::from(frame[9]);
        let channel = (u16::from(frame[10]) << 7) | u16::from(frame[11]);
        let mut value = 0u64;
        for byte in &frame[12..17] {
            value = (value << 7) | u64::from(*byte);
        }
        let raw = (value as u32) as i32;
        out.push((code, channel, raw));
    }
    out
}

struct Shared {
    store: Mutex<Store>,
    out: Mutex<Option<Arc<Outbound>>>,
    refresh: Arc<Notify>,
    ready: Arc<Notify>,
    traffic: Arc<Traffic>,
}

pub(crate) struct SysexEditor {
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for SysexEditor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SysexEditor {
    pub fn spawn(
        addr: String,
        facts: ModelFacts,
        updates: broadcast::Sender<ParamUpdate>,
        traffic: Arc<Traffic>,
        stop: watch::Receiver<bool>,
        refresh: Arc<Notify>,
    ) -> Self {
        let shared = Arc::new(Shared {
            store: Mutex::new(Store::new(facts, updates)),
            out: Mutex::new(None),
            refresh,
            ready: Arc::new(Notify::new()),
            traffic,
        });
        let task_shared = shared.clone();
        let task = tokio::spawn(async move {
            let connect_shared = task_shared.clone();
            let ready_shared = task_shared.clone();
            let clear_shared = task_shared.clone();
            let wake = task_shared.ready.clone();
            supervise(
                stop,
                move |session_stop| {
                    let addr = addr.clone();
                    let shared = connect_shared.clone();
                    async move { connect_session(&addr, &shared, session_stop).await }
                },
                move || ready_shared.store.lock().unwrap().live,
                wake,
                move || clear_session(&clear_shared),
            )
            .await;
        });
        Self { shared, task }
    }

    pub fn revision(&self) -> u64 {
        self.shared.store.lock().unwrap().revision()
    }

    pub fn capabilities(&self) -> &'static [&'static str] {
        self.shared.store.lock().unwrap().capabilities()
    }

    pub fn applicable(&self, param: &str) -> Vec<u16> {
        self.shared.store.lock().unwrap().applicable(param)
    }

    pub fn read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.shared.store.lock().unwrap().read_value(strip, param)
    }

    pub fn write(&self, strip: StripId, param: &str, value: &ParamValue) -> anyhow::Result<()> {
        let mut store = self.shared.store.lock().unwrap();
        let values = store.write_values(strip, param, value)?;
        let outbound = self
            .shared
            .out
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("yamaha: editor connection is not ready"))?;
        for (code, channel, raw) in values {
            let key = (code as u32) << 8 | u32::from(channel);
            if !outbound.queue(Some(key), write_frame(code, channel, raw)) {
                bail!("yamaha: editor write queue is full");
            }
            store.apply_frame(code, channel, raw);
        }
        Ok(())
    }
}

fn clear_session(shared: &Shared) {
    if let Some(out) = shared.out.lock().unwrap().take() {
        out.clear();
    }
    shared.store.lock().unwrap().reset();
}

async fn connect_session(
    addr: &str,
    shared: &Arc<Shared>,
    stop: watch::Receiver<bool>,
) -> Result<Session, ()> {
    let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
        Ok(Ok(stream)) => stream,
        _ => return Err(()),
    };
    let _ = stream.set_nodelay(true);
    let (read_half, write_half) = stream.into_split();
    let outbound = Arc::new(Outbound::new());
    {
        let mut store = shared.store.lock().unwrap();
        store.reset();
        store.set_live();
    }
    shared.out.lock().unwrap().replace(outbound.clone());
    let (cancel, cancel_rx) = watch::channel(false);
    let lost = Arc::new(Notify::new());
    let task = tokio::spawn(connection_task(
        read_half,
        write_half,
        shared.clone(),
        outbound,
        stop,
        cancel_rx,
        lost.clone(),
    ));
    shared.ready.notify_one();
    Ok(Session::new(vec![task], cancel, lost))
}

struct Open {
    code: u64,
    channel: u16,
    sent: Instant,
    repeated: bool,
}

async fn send_frame(write: &mut OwnedWriteHalf, bytes: &[u8], traffic: &Traffic) -> bool {
    match tokio::time::timeout(SEND_LIMIT, write.write_all(bytes)).await {
        Ok(Ok(())) => {
            traffic.count_sent();
            true
        }
        _ => false,
    }
}

async fn connection_task(
    mut read: OwnedReadHalf,
    mut write: OwnedWriteHalf,
    shared: Arc<Shared>,
    outbound: Arc<Outbound>,
    mut stop: watch::Receiver<bool>,
    mut cancel: watch::Receiver<bool>,
    lost: Arc<Notify>,
) {
    let facts = shared.store.lock().unwrap().facts;
    let mut queue: VecDeque<(u64, u16)> = request_list(&facts).into();
    let mut open: Option<Open> = None;
    let mut wire = Vec::new();
    let mut buffer = [0u8; 4096];
    'task: loop {
        while let Some(frame) = outbound.take() {
            if !send_frame(&mut write, &frame, &shared.traffic).await {
                break 'task;
            }
        }
        if open.is_none() {
            shared.store.lock().unwrap().tell_growth(queue.is_empty());
            if let Some((code, channel)) = queue.pop_front() {
                let frame = request_frame(code, channel);
                if !send_frame(&mut write, &frame, &shared.traffic).await {
                    break;
                }
                open = Some(Open {
                    code,
                    channel,
                    sent: Instant::now(),
                    repeated: false,
                });
            }
        }
        let deadline = open
            .as_ref()
            .map(|open| tokio::time::Instant::from_std(open.sent + REQUEST_TIMEOUT));
        tokio::select! {
            _ = super::link::wait_stop(&mut stop, &mut cancel) => break,
            read = read.read(&mut buffer) => match read {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    wire.extend_from_slice(&buffer[..count]);
                    for (code, channel, raw) in decode_frames(&mut wire) {
                        let matches = open
                            .as_ref()
                            .is_some_and(|open| open.code == code && open.channel == channel);
                        shared.store.lock().unwrap().apply_frame(code, channel, raw);
                        if matches {
                            open = None;
                        }
                    }
                }
            },
            _ = outbound.wake.notified() => {}
            _ = shared.refresh.notified() => {
                queue = request_list(&facts).into();
            }
            _ = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                if let Some(current) = open.as_mut() {
                    if !current.repeated {
                        current.repeated = true;
                        current.sent = Instant::now();
                        let frame = request_frame(current.code, current.channel);
                        if !send_frame(&mut write, &frame, &shared.traffic).await {
                            break;
                        }
                    } else {
                        open = None;
                    }
                }
            }
        }
    }
    lost.notify_one();
}
