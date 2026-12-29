//! NRPN numbers of the SQ and Qu-5/6/7 MIDI protocols, from their base tables. Pure.

use crate::models::ModelFamily;

use Field::{Assign, Level, Pan};
use SinkKind::{FxSend as SKFxSend, Group as SKGroup, Main as SKMain, Matrix as SKMatrix, Mix as SKMix};
use SourceKind::{Bus as SBus, Input as SInput, FxReturn as SFxReturn, Group as SGroup, Main as SMain};

/// A two-byte NRPN number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Number {
    pub msb: u8,
    pub lsb: u8,
}

impl Number {
    pub const fn new(msb: u8, lsb: u8) -> Self {
        Self {
            msb: msb & 0x7F,
            lsb: lsb & 0x7F,
        }
    }

    pub const fn from_u16(value: u16) -> Self {
        Self {
            msb: ((value >> 7) & 0x7F) as u8,
            lsb: (value & 0x7F) as u8,
        }
    }

    pub const fn to_u16(self) -> u16 {
        (self.msb as u16) << 7 | self.lsb as u16
    }
}

/// The mixer places two families in one NRPN table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Input(usize),
    FxReturn(usize),
    Group(usize),
    Bus(usize),
    Main,
}

/// The sink of a source-to-sink parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sink {
    Main,
    Mix(usize),
    Group(usize),
    FxSend(usize),
    Matrix(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Level,
    Pan,
    Assign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Output {
    Main,
    Mix(usize),
    FxSend(usize),
    Matrix(usize),
    Dca(usize),
}

/// The thing one NRPN number addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Mute(Mute),
    Relation {
        source: Source,
        sink: Sink,
        field: Field,
    },
    OutputLevel(Output),
    OutputBalance(Output),
}

/// One channel or group whose mute has its own number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mute {
    Input(usize),
    FxReturn(usize),
    Group(usize),
    Mix(usize),
    Main,
    Matrix(usize),
    FxSend(usize),
    Dca(usize),
    MuteGroup(usize),
}

const INPUTS: usize = 48;
const FX_RETURNS: usize = 8;
const GROUPS: usize = 12;
const MIXES: usize = 12;
const FX_SENDS: usize = 4;
const MATRICES: usize = 3;
const DCAS: usize = 8;
const MUTE_GROUPS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Input,
    FxReturn,
    Group,
    Bus,
    Main,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SinkKind {
    Main,
    Mix,
    Group,
    FxSend,
    Matrix,
}

struct Relation {
    source: SourceKind,
    sink: SinkKind,
    field: Field,
    base: u16,
}

const fn rel(source: SourceKind, sink: SinkKind, field: Field, msb: u8, lsb: u8) -> Relation {
    Relation {
        source,
        sink,
        field,
        base: (msb as u16) << 7 | lsb as u16,
    }
}


const RELATIONS: &[Relation] = &[
    rel(SInput, SKMain, Level, 0x40, 0x00),
    rel(SInput, SKMain, Pan, 0x50, 0x00),
    rel(SInput, SKMain, Assign, 0x60, 0x00),
    rel(SInput, SKMix, Level, 0x40, 0x44),
    rel(SInput, SKMix, Pan, 0x50, 0x44),
    rel(SInput, SKMix, Assign, 0x60, 0x44),
    rel(SInput, SKGroup, Assign, 0x66, 0x74),
    rel(SInput, SKFxSend, Level, 0x4C, 0x14),
    rel(SInput, SKFxSend, Assign, 0x6C, 0x14),
    rel(SFxReturn, SKMain, Level, 0x40, 0x3C),
    rel(SFxReturn, SKMain, Pan, 0x50, 0x3C),
    rel(SFxReturn, SKMain, Assign, 0x60, 0x3C),
    rel(SFxReturn, SKMix, Level, 0x46, 0x14),
    rel(SFxReturn, SKMix, Pan, 0x56, 0x14),
    rel(SFxReturn, SKMix, Assign, 0x66, 0x14),
    rel(SFxReturn, SKGroup, Assign, 0x6B, 0x34),
    rel(SFxReturn, SKFxSend, Level, 0x4E, 0x04),
    rel(SFxReturn, SKFxSend, Assign, 0x6E, 0x04),
    rel(SGroup, SKMain, Level, 0x40, 0x30),
    rel(SGroup, SKMain, Pan, 0x50, 0x30),
    rel(SGroup, SKMain, Assign, 0x60, 0x30),
    rel(SGroup, SKMix, Level, 0x45, 0x04),
    rel(SGroup, SKMix, Pan, 0x55, 0x04),
    rel(SGroup, SKMix, Assign, 0x65, 0x04),
    rel(SGroup, SKMatrix, Level, 0x4E, 0x4B),
    rel(SGroup, SKMatrix, Pan, 0x5E, 0x4B),
    rel(SGroup, SKMatrix, Assign, 0x6E, 0x4B),
    rel(SGroup, SKFxSend, Level, 0x4D, 0x54),
    rel(SGroup, SKFxSend, Assign, 0x6D, 0x54),
    rel(SBus, SKMatrix, Level, 0x4E, 0x27),
    rel(SBus, SKMatrix, Pan, 0x5E, 0x27),
    rel(SBus, SKMatrix, Assign, 0x6E, 0x27),
    rel(SMain, SKMatrix, Level, 0x4E, 0x24),
    rel(SMain, SKMatrix, Pan, 0x5E, 0x24),
    rel(SMain, SKMatrix, Assign, 0x6E, 0x24),
];

fn source_parts(source: Source) -> (SourceKind, usize) {
    match source {
        Source::Input(index) => (SInput, index),
        Source::FxReturn(index) => (SFxReturn, index),
        Source::Group(index) => (SGroup, index),
        Source::Bus(index) => (SBus, index),
        Source::Main => (SMain, 0),
    }
}

fn source_from(kind: SourceKind, index: usize) -> Source {
    match kind {
        SInput => Source::Input(index),
        SFxReturn => Source::FxReturn(index),
        SGroup => Source::Group(index),
        SBus => Source::Bus(index),
        SMain => Source::Main,
    }
}

fn sink_parts(sink: Sink) -> (SinkKind, usize) {
    match sink {
        Sink::Main => (SKMain, 0),
        Sink::Mix(index) => (SKMix, index),
        Sink::Group(index) => (SKGroup, index),
        Sink::FxSend(index) => (SKFxSend, index),
        Sink::Matrix(index) => (SKMatrix, index),
    }
}

fn sink_from(kind: SinkKind, index: usize) -> Sink {
    match kind {
        SKMain => Sink::Main,
        SKMix => Sink::Mix(index),
        SKGroup => Sink::Group(index),
        SKFxSend => Sink::FxSend(index),
        SKMatrix => Sink::Matrix(index),
    }
}

fn source_count(kind: SourceKind) -> usize {
    match kind {
        SInput => INPUTS,
        SFxReturn => FX_RETURNS,
        SGroup => GROUPS,
        SBus => MIXES,
        SMain => 1,
    }
}

fn sink_count(kind: SinkKind) -> usize {
    match kind {
        SKMain => 1,
        SKMix => MIXES,
        SKGroup => GROUPS,
        SKFxSend => FX_SENDS,
        SKMatrix => MATRICES,
    }
}

/// Number of a source-to-sink field, if the base table holds it.
pub fn relation(source: Source, sink: Sink, field: Field) -> Option<Number> {
    let (source_kind, source_index) = source_parts(source);
    let (sink_kind, sink_index) = sink_parts(sink);
    if source_index >= source_count(source_kind) || sink_index >= sink_count(sink_kind) {
        return None;
    }
    let entry = RELATIONS.iter().find(|entry| {
        entry.source == source_kind && entry.sink == sink_kind && entry.field == field
    })?;
    let offset = sink_count(sink_kind) * source_index + sink_index;
    let value = u32::from(entry.base) + offset as u32;
    (value <= 0x3FFF).then(|| Number::from_u16(value as u16))
}

/// Number of one mute.
pub fn mute(which: Mute) -> Option<Number> {
    let (msb, lsb) = match which {
        Mute::Input(index) if index < INPUTS => (0x00, index as u8),
        Mute::Group(index) if index < GROUPS => (0x00, 0x30 + index as u8),
        Mute::FxReturn(index) if index < FX_RETURNS => (0x00, 0x3C + index as u8),
        Mute::Main => (0x00, 0x44),
        Mute::Mix(index) if index < MIXES => (0x00, 0x45 + index as u8),
        Mute::FxSend(index) if index < FX_SENDS => (0x00, 0x51 + index as u8),
        Mute::Matrix(index) if index < MATRICES => (0x00, 0x55 + index as u8),
        Mute::Dca(index) if index < DCAS => (0x02, index as u8),
        Mute::MuteGroup(index) if index < MUTE_GROUPS => (0x04, index as u8),
        _ => return None,
    };
    Some(Number::new(msb, lsb))
}

/// Number of an output level.
pub fn output_level(output: Output) -> Option<Number> {
    let (msb, lsb) = match output {
        Output::Main => (0x4F, 0x00),
        Output::Mix(index) if index < MIXES => (0x4F, 0x01 + index as u8),
        Output::FxSend(index) if index < FX_SENDS => (0x4F, 0x0D + index as u8),
        Output::Matrix(index) if index < MATRICES => (0x4F, 0x11 + index as u8),
        Output::Dca(index) if index < DCAS => (0x4F, 0x20 + index as u8),
        _ => return None,
    };
    Some(Number::new(msb, lsb))
}

/// Number of an output balance.
pub fn output_balance(output: Output) -> Option<Number> {
    let (msb, lsb) = match output {
        Output::Main => (0x5F, 0x00),
        Output::Mix(index) if index < MIXES => (0x5F, 0x01 + index as u8),
        Output::Matrix(index) if index < MATRICES => (0x5F, 0x11 + index as u8),
        _ => return None,
    };
    Some(Number::new(msb, lsb))
}

/// The number of one target.
pub fn target_number(target: Target) -> Option<Number> {
    match target {
        Target::Mute(which) => mute(which),
        Target::Relation {
            source,
            sink,
            field,
        } => relation(source, sink, field),
        Target::OutputLevel(output) => output_level(output),
        Target::OutputBalance(output) => output_balance(output),
    }
}

/// Number of a source-to-sink field on this family's base table.
pub fn relation_for(family: ModelFamily, source: Source, sink: Sink, field: Field) -> Option<Number> {
    if family == ModelFamily::Qu {
        if let (Source::Input(_), Sink::Group(group), Field::Assign) = (source, sink, field) {
            return relation(source, Sink::Mix(group), Field::Assign);
        }
    }
    relation(source, sink, field)
}

/// Number of one mute on this family's base table.
pub fn mute_for(family: ModelFamily, which: Mute) -> Option<Number> {
    if family == ModelFamily::Qu {
        if let Mute::Group(group) = which {
            return mute(Mute::Mix(group));
        }
    }
    mute(which)
}

/// The number of one target on this family's base table.
pub fn target_number_for(family: ModelFamily, target: Target) -> Option<Number> {
    match target {
        Target::Mute(which) => mute_for(family, which),
        Target::Relation {
            source,
            sink,
            field,
        } => relation_for(family, source, sink, field),
        Target::OutputLevel(output) => output_level(output),
        Target::OutputBalance(output) => output_balance(output),
    }
}

/// What a number addresses, or nothing when the table has no entry.
pub fn decode(number: Number) -> Option<Target> {
    if number.msb == 0x00 {
        let lsb = number.lsb;
        let which = match lsb {
            0x00..=0x2F => Some(Mute::Input(usize::from(lsb))),
            0x30..=0x3B => Some(Mute::Group(usize::from(lsb - 0x30))),
            0x3C..=0x43 => Some(Mute::FxReturn(usize::from(lsb - 0x3C))),
            0x44 => Some(Mute::Main),
            0x45..=0x50 => Some(Mute::Mix(usize::from(lsb - 0x45))),
            0x51..=0x54 => Some(Mute::FxSend(usize::from(lsb - 0x51))),
            0x55..=0x57 => Some(Mute::Matrix(usize::from(lsb - 0x55))),
            _ => None,
        };
        if let Some(which) = which {
            return Some(Target::Mute(which));
        }
    }
    if number.msb == 0x02 && usize::from(number.lsb) < DCAS {
        return Some(Target::Mute(Mute::Dca(usize::from(number.lsb))));
    }
    if number.msb == 0x04 && usize::from(number.lsb) < MUTE_GROUPS {
        return Some(Target::Mute(Mute::MuteGroup(usize::from(number.lsb))));
    }
    if number.msb == 0x4F {
        let output = match number.lsb {
            0x00 => Some(Output::Main),
            0x01..=0x0C => Some(Output::Mix(usize::from(number.lsb - 0x01))),
            0x0D..=0x10 => Some(Output::FxSend(usize::from(number.lsb - 0x0D))),
            0x11..=0x13 => Some(Output::Matrix(usize::from(number.lsb - 0x11))),
            0x20..=0x27 => Some(Output::Dca(usize::from(number.lsb - 0x20))),
            _ => None,
        };
        if let Some(output) = output {
            return Some(Target::OutputLevel(output));
        }
    }
    if number.msb == 0x5F {
        let output = match number.lsb {
            0x00 => Some(Output::Main),
            0x01..=0x0C => Some(Output::Mix(usize::from(number.lsb - 0x01))),
            0x11..=0x13 => Some(Output::Matrix(usize::from(number.lsb - 0x11))),
            _ => None,
        };
        if let Some(output) = output {
            return Some(Target::OutputBalance(output));
        }
    }
    let value = number.to_u16();
    for relation in RELATIONS {
        let span = source_count(relation.source) * sink_count(relation.sink);
        let end = relation.base.saturating_add(span as u16);
        if (relation.base..end).contains(&value) {
            let offset = usize::from(value - relation.base);
            let source_index = offset / sink_count(relation.sink);
            let sink_index = offset % sink_count(relation.sink);
            return Some(Target::Relation {
                source: source_from(relation.source, source_index),
                sink: sink_from(relation.sink, sink_index),
                field: relation.field,
            });
        }
    }
    None
}
