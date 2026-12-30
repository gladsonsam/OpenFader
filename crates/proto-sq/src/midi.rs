//! MIDI byte stream parsing and message building. Pure, no sockets.

pub use openfader_transport::midi::{Message, Parser};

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
