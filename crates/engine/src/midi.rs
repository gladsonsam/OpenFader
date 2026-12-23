//! The ports of a local MIDI control surface. Nothing here is registered as a
//! network command, and nothing here knows a mixer.
//!
//! A port callback only queues what was moved or pressed. The app takes it from
//! there, looks up what it stands for and uses the same guarded controls as a
//! touch. Dropping a [`Connection`] closes its ports.

use serde::{Deserialize, Serialize};

mod native;
pub use native::{ports, Connection};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Port {
    Existing { id: String, name: String },
    Virtual,
}

#[derive(Debug, Serialize)]
pub struct Ports {
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub virtual_ports: bool,
}

/// One complete MIDI 1.0 message of three bytes.
pub type Message = [u8; 3];

/// Keys, knobs and faders send notes, control changes and pitch bend. Channel
/// mode messages (control 120 through 127) can have global effects, so they are
/// neither read nor sent. Everything else is left out too.
pub fn message(bytes: &[u8]) -> Option<Message> {
    let &[status, first, second] = bytes else {
        return None;
    };
    let known = match status {
        0x80..=0x9f | 0xe0..=0xef => first < 128,
        0xb0..=0xbf => first < 120,
        _ => false,
    };
    (known && second < 128).then_some([status, first, second])
}
