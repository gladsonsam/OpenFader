//! MIDI byte stream parsing and message building. Pure, no sockets.

/// One channel message from the byte stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
}

/// Incremental parser for a stream that may split or join messages.
/// Handles running status and real-time bytes inside a message.
#[derive(Default)]
pub struct Parser {
    status: u8,
    data: [u8; 2],
    len: u8,
    sysex: bool,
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
                self.sysex = true;
                self.status = 0;
                self.len = 0;
                continue;
            }
            if byte == 0xF7 {
                self.sysex = false;
                self.status = 0;
                self.len = 0;
                continue;
            }
            if byte >= 0x80 {
                self.sysex = false;
                self.len = 0;
                self.status = if byte < 0xF0 { byte } else { 0 };
                continue;
            }
            if self.sysex || self.status == 0 {
                continue;
            }
            self.data[usize::from(self.len)] = byte;
            self.len += 1;
            let needed = match self.status & 0xF0 {
                0xC0 | 0xD0 => 1,
                _ => 2,
            };
            if self.len == needed {
                let channel = self.status & 0x0F;
                match self.status & 0xF0 {
                    0xB0 => out.push(Message::ControlChange {
                        channel,
                        controller: self.data[0],
                        value: self.data[1],
                    }),
                    0xC0 => out.push(Message::ProgramChange {
                        channel,
                        program: self.data[0],
                    }),
                    _ => {}
                }
                self.len = 0;
            }
        }
        out
    }
}

fn status(kind: u8, midi_channel: u8) -> u8 {
    kind | (midi_channel & 0x0F)
}

/// The four control changes for one NRPN value.
pub fn nrpn_set(midi_channel: u8, msb: u8, lsb: u8, vc: u8, vf: u8) -> Vec<u8> {
    let st = status(0xB0, midi_channel);
    vec![
        st,
        0x63,
        msb & 0x7F,
        st,
        0x62,
        lsb & 0x7F,
        st,
        0x06,
        vc & 0x7F,
        st,
        0x26,
        vf & 0x7F,
    ]
}

/// The three control changes that ask for one NRPN value.
pub fn nrpn_get(midi_channel: u8, msb: u8, lsb: u8) -> Vec<u8> {
    let st = status(0xB0, midi_channel);
    vec![st, 0x63, msb & 0x7F, st, 0x62, lsb & 0x7F, st, 0x60, 0x7F]
}

/// Bank select and program change that ask for a scene, counted from 1.
pub fn scene_recall(midi_channel: u8, scene: u16) -> Vec<u8> {
    let index = scene.saturating_sub(1);
    let bank = ((index >> 7) & 0x03) as u8;
    let program = (index & 0x7F) as u8;
    vec![
        status(0xB0, midi_channel),
        0x00,
        bank,
        status(0xC0, midi_channel),
        program,
    ]
}
