//! Channel names over SysEx.

use crate::link::{Live, WriteKey};
use crate::models::ModelFacts;
use crate::params::Update;
use crate::strips;
use anyhow::{bail, ensure};
use openfader_core::{ParamValue, StripId};

const MAX_NAME_CHARS: usize = 6;

/// Printable ASCII, at most six characters.
pub fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_CHARS && name.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

/// Channels whose names this model has.
pub fn channels(facts: &ModelFacts) -> Vec<u8> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<u8>, base: u8, count: u16| {
        let count = u8::try_from(count).unwrap_or(0);
        for offset in 0..count {
            out.push(base + offset);
        }
    };
    push(&mut out, 0x00, facts.fx_sends);
    push(&mut out, 0x08, facts.fx_returns);
    push(&mut out, 0x10, facts.dcas);
    push(&mut out, 0x20, facts.inputs);
    push(&mut out, 0x40, facts.stereo);
    push(&mut out, strips::MUTE_GROUP_CH, facts.mute_groups);
    push(
        &mut out,
        0x60,
        facts.mono_mixes + facts.stereo_mixes,
    );
    push(&mut out, strips::MAIN_CH, 1);
    push(&mut out, 0x68, facts.groups);
    push(&mut out, 0x6C, facts.matrices);
    out
}

/// Request the name of one channel.
pub fn request(midi_channel: u8, ch: u8) -> Vec<u8> {
    crate::midi::sysex(midi_channel, &[0x01, ch])
}

/// Set the name of one channel.
pub fn set_request(midi_channel: u8, ch: u8, name: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(3 + name.len());
    body.push(0x03);
    body.push(ch);
    body.extend_from_slice(name.as_bytes());
    crate::midi::sysex(midi_channel, &body)
}

/// Channel and text of a name reply.
pub fn reply(message: &[u8]) -> Option<(u8, String)> {
    let (_channel, body) = crate::midi::sysex_parts(message)?;
    if body.len() < 2 || body[0] != 0x02 {
        return None;
    }
    let ch = body[1];
    let text = &body[2..];
    let end = text.iter().position(|byte| *byte == 0).unwrap_or(text.len());
    let name = std::str::from_utf8(&text[..end]).ok()?.to_string();
    Some((ch, name))
}

pub(crate) fn write_name(live: &Live, ch: u8, name: &str) -> anyhow::Result<()> {
    ensure!(
        valid_name(name),
        "qu: name may have at most 6 printable ASCII characters"
    );
    live.admit_write()?;
    let bytes = set_request(live.channel(), ch, name);
    live.queue_write(WriteKey::Name(ch), bytes)?;
    let mut state = live.state();
    state.names.insert(ch, name.to_string());
    Ok(())
}

pub(crate) fn updates_for_name(facts: &ModelFacts, ch: u8, name: &str) -> Vec<Update> {
    let value = ParamValue::Text(name.to_string());
    if let Some(strip) = strips::strip_of_ch(ch, facts) {
        vec![(strip, "name", value)]
    } else if (strips::MUTE_GROUP_CH..=strips::MUTE_GROUP_CH + 3).contains(&ch) {
        vec![(
            StripId(u16::from(ch - strips::MUTE_GROUP_CH)),
            "_mute_group_name",
            value,
        )]
    } else {
        Vec::new()
    }
}

/// Validate a name and reject it with a plain message.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    if !valid_name(name) {
        bail!("qu: name may have at most 6 printable ASCII characters");
    }
    Ok(())
}
