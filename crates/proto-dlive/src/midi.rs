//! Messages of the dLive MIDI over TCP protocol.

use crate::strips::Addr;
use openfader_transport::midi::Message;

/// One setting of the mixer, by its address on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Mute(Addr),
    Name(Addr),
    Colour(Addr),
    /// A setting with a parameter number.
    Nrpn(Addr, u8),
    /// Send level from a channel to another.
    Send(Addr, Addr),
    /// Whether a channel goes to a group or an aux.
    Assign(Addr, Addr),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Raw {
    Byte(u8),
    Text(String),
}

pub(crate) const FADER: u8 = 0x17;
pub(crate) const TO_MAIN: u8 = 0x18;
pub(crate) const EQ: u8 = 0x1A;
pub(crate) const HPF_FREQ: u8 = 0x30;
pub(crate) const HPF_ON: u8 = 0x31;
const MAKER: [u8; 5] = [0x00, 0x00, 0x1A, 0x50, 0x10];

fn sysex(channel: u8, body: &[u8]) -> Vec<u8> {
    [&[0xF0], &MAKER[..], &[0x01, 0x00, channel], body, &[0xF7]].concat()
}

/// Ask for a value.
pub(crate) fn ask(base: u8, key: Key) -> Vec<u8> {
    match key {
        Key::Mute(at) => sysex(base + at.offset, &[0x05, 0x09, at.note]),
        Key::Name(at) => sysex(base + at.offset, &[0x01, at.note]),
        Key::Colour(at) => sysex(base + at.offset, &[0x04, at.note]),
        Key::Nrpn(at, id) => sysex(base + at.offset, &[0x05, 0x0B, id, at.note]),
        Key::Send(at, to) => sysex(base + at.offset, &[0x05, 0x0F, 0x0D, at.note, base + to.offset, to.note]),
        Key::Assign(at, to) => sysex(base + at.offset, &[0x05, 0x0F, 0x0E, at.note, base + to.offset, to.note]),
    }
}

/// Ask for a preamp gain, which the mixer answers on its base channel only.
pub(crate) fn ask_gain(channel: u8) -> Vec<u8> {
    sysex(channel, &[0x05, 0x0B, 0x19, 0x00])
}

/// Set a value.
pub(crate) fn tell(base: u8, key: Key, value: &Raw) -> Vec<u8> {
    let raw = match value {
        Raw::Byte(raw) => *raw,
        Raw::Text(_) => 0,
    };
    match key {
        Key::Mute(at) => {
            let on = if raw >= 0x40 { 0x7F } else { 0x3F };
            let status = 0x90 | (base + at.offset);
            vec![status, at.note, on, status, at.note, 0x00]
        }
        Key::Name(at) => {
            let text = if let Raw::Text(text) = value { text.as_bytes() } else { &[] };
            sysex(base + at.offset, &[&[0x03, at.note], text].concat())
        }
        Key::Colour(at) => sysex(base + at.offset, &[0x06, at.note, raw]),
        Key::Nrpn(at, id) => {
            let status = 0xB0 | (base + at.offset);
            vec![status, 0x63, at.note, status, 0x62, id, status, 0x06, raw]
        }
        Key::Send(at, to) => sysex(base + at.offset, &[0x0D, at.note, base + to.offset, to.note, raw]),
        Key::Assign(at, to) => sysex(base + at.offset, &[0x0E, at.note, base + to.offset, to.note, raw]),
    }
}

pub(crate) fn recall(base: u8, scene: u16) -> Vec<u8> {
    let place = scene - 1;
    vec![0xB0 | base, 0x00, (place >> 7) as u8, 0xC0 | base, (place & 0x7F) as u8]
}

pub(crate) enum Heard {
    Value(Key, Raw),
    Scene(u16),
}

/// Turns the messages of the mixer into settings.
pub(crate) struct Ear {
    pub base: u8,
    /// Channel and parameter that the next value belongs to.
    chosen: [(u8, u8); 16],
    bank: u8,
}

impl Ear {
    pub fn new(base: u8) -> Self {
        Self { base, chosen: [(0, 0); 16], bank: 0 }
    }

    fn addr(&self, channel: u8, note: u8) -> Option<Addr> {
        let offset = channel.checked_sub(self.base).filter(|offset| *offset <= 4)?;
        Some(Addr { offset, note })
    }

    pub fn hear(&mut self, message: Message) -> Option<Heard> {
        let (key, raw) = match message {
            // Every mute is followed by the same note with nothing.
            Message::NoteOn { channel, note, velocity } if velocity > 0 => {
                (Key::Mute(self.addr(channel, note)?), velocity)
            }
            Message::ControlChange { channel, controller, value } => {
                let chosen = &mut self.chosen[usize::from(channel)];
                match controller {
                    0x00 if channel == self.base => self.bank = value,
                    0x63 => chosen.0 = value,
                    0x62 => chosen.1 = value,
                    0x06 => {
                        let (note, id) = *chosen;
                        return Some(Heard::Value(Key::Nrpn(self.addr(channel, note)?, id), Raw::Byte(value)));
                    }
                    _ => {}
                }
                return None;
            }
            Message::ProgramChange { channel, program } if channel == self.base => {
                return Some(Heard::Scene((u16::from(self.bank) << 7) + u16::from(program) + 1));
            }
            Message::SysEx(body) => return self.sysex(body.strip_prefix(&MAKER)?.get(2..)?),
            _ => return None,
        };
        Some(Heard::Value(key, Raw::Byte(raw)))
    }

    fn sysex(&self, body: &[u8]) -> Option<Heard> {
        let (&[channel, kind, note], rest) = body.split_first_chunk::<3>()?;
        let at = self.addr(channel, note)?;
        let (key, raw) = match (kind, rest) {
            (0x02 | 0x03, name) => {
                let name = String::from_utf8_lossy(name).trim_end_matches(['\0', ' ']).to_string();
                return Some(Heard::Value(Key::Name(at), Raw::Text(name)));
            }
            (0x05 | 0x06, [colour]) => (Key::Colour(at), *colour),
            (0x0D, [channel, note, level]) => (Key::Send(at, self.addr(*channel, *note)?), *level),
            (0x0E, [channel, note, on]) => (Key::Assign(at, self.addr(*channel, *note)?), *on),
            _ => return None,
        };
        Some(Heard::Value(key, Raw::Byte(raw)))
    }
}
