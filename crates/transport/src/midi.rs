//! MIDI byte stream parsing. Pure, no sockets.

/// Largest System Exclusive message payload kept.
pub const MAX_SYSEX: usize = 1024;

/// One channel message or System Exclusive payload (without `F0` and `F7`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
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
    PitchBend {
        channel: u8,
        low: u8,
        high: u8,
    },
    SysEx(Vec<u8>),
}

/// Incremental parser for a stream that may split or join messages.
/// Handles running status, real-time bytes inside a message and bounded SysEx.
#[derive(Default)]
pub struct Parser {
    status: u8,
    data: [u8; 2],
    len: u8,
    in_sysex: bool,
    overflow: bool,
    sysex: Vec<u8>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Message> {
        let mut out = Vec::new();
        for &byte in bytes {
            if byte >= 0xF8 {
                continue;
            }
            if byte == 0xF0 {
                self.in_sysex = true;
                self.overflow = false;
                self.sysex.clear();
                self.status = 0;
                self.len = 0;
                continue;
            }
            if byte == 0xF7 {
                if self.in_sysex && !self.overflow {
                    out.push(Message::SysEx(std::mem::take(&mut self.sysex)));
                }
                self.in_sysex = false;
                self.overflow = false;
                self.sysex.clear();
                self.status = 0;
                self.len = 0;
                continue;
            }
            if byte >= 0x80 {
                if self.in_sysex {
                    self.in_sysex = false;
                    self.overflow = false;
                    self.sysex.clear();
                }
                self.status = if byte < 0xF0 { byte } else { 0 };
                self.len = 0;
                continue;
            }
            if self.in_sysex {
                if !self.overflow {
                    if self.sysex.len() < MAX_SYSEX {
                        self.sysex.push(byte);
                    } else {
                        self.overflow = true;
                        self.sysex.clear();
                    }
                }
                continue;
            }
            if self.status == 0 {
                continue;
            }
            self.data[usize::from(self.len)] = byte;
            self.len += 1;
            let needed = match self.status & 0xF0 {
                0xC0 | 0xD0 => 1,
                _ => 2,
            };
            if self.len != needed {
                continue;
            }
            let channel = self.status & 0x0F;
            match self.status & 0xF0 {
                0x80 => out.push(Message::NoteOff {
                    channel,
                    note: self.data[0],
                    velocity: self.data[1],
                }),
                0x90 => out.push(Message::NoteOn {
                    channel,
                    note: self.data[0],
                    velocity: self.data[1],
                }),
                0xB0 => out.push(Message::ControlChange {
                    channel,
                    controller: self.data[0],
                    value: self.data[1],
                }),
                0xC0 => out.push(Message::ProgramChange {
                    channel,
                    program: self.data[0],
                }),
                0xE0 => out.push(Message::PitchBend {
                    channel,
                    low: self.data[0],
                    high: self.data[1],
                }),
                _ => {}
            }
            self.len = 0;
        }
        out
    }
}
