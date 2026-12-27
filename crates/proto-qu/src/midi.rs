//! MIDI byte stream parsing and message building. Pure, no sockets.

/// Upper bound on one SysEx message, including its start and end bytes.
pub const MAX_SYSEX_BYTES: usize = 4096;

/// Active sensing byte, sent as a keep-alive.
pub const ACTIVE_SENSE: u8 = 0xFE;

/// Common SysEx header without the MIDI channel byte.
pub const HEADER: [u8; 8] = [0xF0, 0x00, 0x00, 0x1A, 0x50, 0x11, 0x01, 0x00];

/// One complete message from the byte stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    SysEx(Vec<u8>),
    NoteOff {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    Other {
        status: u8,
        data1: u8,
        data2: u8,
    },
}

/// Incremental parser for a stream that may split or join messages.
/// Handles running status and real-time bytes inside a message.
#[derive(Default)]
pub struct Parser {
    status: u8,
    data: [u8; 2],
    len: u8,
    sysex: Option<Vec<u8>>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.status = 0;
        self.data = [0; 2];
        self.len = 0;
        self.sysex = None;
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Message> {
        let mut out = Vec::new();
        for &byte in bytes {
            if byte >= 0xF8 {
                continue;
            }
            if byte == 0xF0 {
                self.sysex = Some(vec![0xF0]);
                self.status = 0;
                self.len = 0;
                continue;
            }
            if byte == 0xF7 {
                if let Some(mut sysex) = self.sysex.take() {
                    if sysex.len() < MAX_SYSEX_BYTES {
                        sysex.push(0xF7);
                        out.push(Message::SysEx(sysex));
                    }
                }
                continue;
            }
            if byte >= 0x80 {
                self.sysex = None;
                self.len = 0;
                if byte >= 0xF1 {
                    self.status = 0;
                } else {
                    self.status = byte;
                }
                continue;
            }
            if let Some(sysex) = self.sysex.as_mut() {
                if sysex.len() < MAX_SYSEX_BYTES {
                    sysex.push(byte);
                } else {
                    self.sysex = None;
                    self.status = 0;
                }
                continue;
            }
            if self.status == 0 {
                continue;
            }
            if usize::from(self.len) >= self.data.len() {
                self.len = 0;
                continue;
            }
            self.data[usize::from(self.len)] = byte;
            self.len += 1;
            let needed = match self.status & 0xF0 {
                0xC0 | 0xD0 => 1,
                _ => 2,
            };
            if self.len == needed {
                out.push(self.complete());
                self.len = 0;
            }
        }
        out
    }

    fn complete(&self) -> Message {
        let channel = self.status & 0x0F;
        let first = self.data[0];
        let second = if self.len > 1 { self.data[1] } else { 0 };
        match self.status & 0xF0 {
            0x80 => Message::NoteOff {
                channel,
                note: first,
                velocity: second,
            },
            0x90 => Message::NoteOn {
                channel,
                note: first,
                velocity: second,
            },
            0xB0 => Message::ControlChange {
                channel,
                controller: first,
                value: second,
            },
            0xC0 => Message::ProgramChange {
                channel,
                program: first,
            },
            _ => Message::Other {
                status: self.status,
                data1: first,
                data2: second,
            },
        }
    }
}

/// Identity reply from the mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdentityReply {
    pub channel: u8,
    pub box_id: u8,
    pub major: u8,
    pub minor: u8,
}

/// Request the system state with the All Call header and flag 1.
pub fn get_system_state() -> Vec<u8> {
    sysex(0x7F, &[0x10, 0x01])
}

/// Request the system state on the channel of an open session.
pub fn get_system_state_for(midi_channel: u8) -> Vec<u8> {
    sysex(midi_channel & 0x0F, &[0x10, 0x01])
}

/// Ask for the meter stream to start or stop.
pub fn meter_request(midi_channel: u8, on: bool) -> Vec<u8> {
    sysex(midi_channel & 0x0F, &[0x12, u8::from(on)])
}

/// Whether a SysEx message carries the levels of the meters.
pub fn is_meters(message: &[u8]) -> bool {
    sysex_parts(message).is_some_and(|(_, body)| body.first() == Some(&0x13))
}

/// Recall one scene, `scene` being the zero-based program number.
pub fn scene_recall(midi_channel: u8, scene: u8) -> Vec<u8> {
    let bank = 0xB0 | (midi_channel & 0x0F);
    let program = 0xC0 | (midi_channel & 0x0F);
    vec![bank, 0x00, 0x00, bank, 0x20, 0x00, program, scene & 0x7F]
}

/// Build a SysEx message with the Qu header and a channel byte.
pub fn sysex(channel_byte: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER.len() + body.len() + 2);
    out.extend_from_slice(&HEADER);
    out.push(channel_byte & 0x7F);
    out.extend_from_slice(body);
    out.push(0xF7);
    out
}

/// Channel byte and command body of a Qu SysEx message.
pub fn sysex_parts(message: &[u8]) -> Option<(u8, &[u8])> {
    if message.len() < 11 || !message.starts_with(&HEADER) || *message.last()? != 0xF7 {
        return None;
    }
    let channel = *message.get(8)?;
    if channel > 0x0F {
        return None;
    }
    Some((channel, &message[9..message.len() - 1]))
}

/// Parse an identity reply.
pub fn parse_identity(message: &[u8]) -> Option<IdentityReply> {
    let (channel, body) = sysex_parts(message)?;
    if body.len() != 4 || body[0] != 0x11 {
        return None;
    }
    Some(IdentityReply {
        channel,
        box_id: body[1],
        major: body[2],
        minor: body[3],
    })
}

/// Channel byte of an End Sync message.
pub fn parse_end_sync(message: &[u8]) -> Option<u8> {
    let (channel, body) = sysex_parts(message)?;
    (body.len() == 1 && body[0] == 0x14).then_some(channel)
}

/// The four NRPN control changes for one parameter.
pub fn nrpn(midi_channel: u8, ch: u8, id: u8, va: u8, vx: u8) -> Vec<u8> {
    let status = 0xB0 | (midi_channel & 0x0F);
    vec![
        status,
        0x63,
        ch & 0x7F,
        status,
        0x62,
        id & 0x7F,
        status,
        0x06,
        va & 0x7F,
        status,
        0x26,
        vx & 0x7F,
    ]
}

/// Mute on or off for one mixer channel.
pub fn mute_note(midi_channel: u8, ch: u8, on: bool) -> Vec<u8> {
    let status = 0x90 | (midi_channel & 0x0F);
    let velocity = if on { 0x7F } else { 0x3F };
    vec![
        status,
        ch & 0x7F,
        velocity,
        status,
        ch & 0x7F,
        0x00,
    ]
}

/// Pack 8-bit bytes into 7-bit MIDI bytes, seven at a time.
pub fn pack_7bit(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().div_ceil(7) * 8);
    for chunk in data.chunks(7) {
        let mut high = 0_u8;
        for (index, &byte) in chunk.iter().enumerate() {
            if byte & 0x80 != 0 {
                high |= 1 << (6 - index);
            }
        }
        out.push(high);
        out.extend(chunk.iter().map(|byte| *byte & 0x7F));
    }
    out
}

/// Unpack 7-bit MIDI bytes back to 8-bit bytes.
pub fn unpack_7bit(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(packed.len());
    for chunk in packed.chunks(8) {
        let high = chunk[0];
        let count = (chunk.len() - 1).min(7);
        for (index, &byte) in chunk.iter().skip(1).take(count).enumerate() {
            let bit = ((high >> (6 - index)) & 1) << 7;
            out.push((byte & 0x7F) | bit);
        }
    }
    out
}
