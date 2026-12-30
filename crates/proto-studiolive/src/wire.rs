//! UCNet frames, message payloads and discovery data. Pure, no sockets.

use anyhow::{anyhow, bail, ensure};
use std::sync::OnceLock;

pub const MAGIC: [u8; 4] = [0x55, 0x43, 0x00, 0x01];
pub const CONTROL_PORT: u16 = 53000;
pub const DISCOVERY_PORT: u16 = 47809;
pub const MAX_FRAME_BYTES: usize = 1 << 20;
pub const MAX_STATE_BYTES: usize = 4 << 20;
pub const MAX_KEY_BYTES: usize = 160;
pub const MAX_TEXT_BYTES: usize = 4096;
pub const OUT_MIDDLE: [u8; 4] = [0x68, 0x00, 0x65, 0x00];
pub const UM_MIDDLE: [u8; 4] = [0x00, 0x00, 0x65, 0x00];
pub const ZB_TAG: [u8; 4] = [0x00, 0x00, 0x5a, 0x42];

pub const PV: [u8; 2] = *b"PV";
pub const PS: [u8; 2] = *b"PS";
pub const PC: [u8; 2] = *b"PC";
pub const ZB: [u8; 2] = *b"ZB";
pub const CK: [u8; 2] = *b"CK";
pub const JM: [u8; 2] = *b"JM";
pub const FR: [u8; 2] = *b"FR";
pub const FD: [u8; 2] = *b"FD";
pub const KA: [u8; 2] = *b"KA";
pub const UM: [u8; 2] = *b"UM";
pub const MS: [u8; 2] = *b"MS";
pub const MB: [u8; 2] = *b"MB";

/// One value of the mixer state store.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
    Color([u8; 4]),
}

impl Value {
    pub fn number(&self) -> anyhow::Result<f64> {
        match self {
            Value::Number(number) if number.is_finite() => Ok(*number),
            Value::Number(_) => bail!("studiolive: value is not finite"),
            _ => bail!("studiolive: expected a number"),
        }
    }

    pub fn text(&self) -> anyhow::Result<&str> {
        match self {
            Value::Text(text) => Ok(text),
            _ => bail!("studiolive: expected text"),
        }
    }

    /// Equality with the tolerance of the mixer's 32-bit numbers.
    pub fn same_as(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => (a - b).abs() <= 1e-4,
            _ => self == other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub code: [u8; 2],
    pub middle: [u8; 4],
    pub payload: Vec<u8>,
}

/// Total size of the frame starting at the front of `buffer`, when known.
pub fn frame_length(buffer: &[u8]) -> anyhow::Result<Option<usize>> {
    if buffer.len() < 4 {
        if !MAGIC.starts_with(buffer) {
            bail!("studiolive: wrong frame magic");
        }
        return Ok(None);
    }
    if !buffer.starts_with(&MAGIC) {
        bail!("studiolive: wrong frame magic");
    }
    if buffer.len() < 6 {
        return Ok(None);
    }
    let length = usize::from(u16::from_le_bytes([buffer[4], buffer[5]]));
    if length < 6 {
        bail!("studiolive: frame length {length} is below the header");
    }
    let total = 6usize
        .checked_add(length)
        .ok_or_else(|| anyhow!("studiolive: frame length overflow"))?;
    if total > MAX_FRAME_BYTES {
        bail!("studiolive: frame of {total} bytes is too large");
    }
    Ok(Some(total))
}

pub fn decode_frame(bytes: &[u8]) -> anyhow::Result<Frame> {
    let total =
        frame_length(bytes)?.ok_or_else(|| anyhow!("studiolive: incomplete frame header"))?;
    ensure!(bytes.len() >= total, "studiolive: incomplete frame body");
    Ok(Frame {
        code: [bytes[6], bytes[7]],
        middle: [bytes[8], bytes[9], bytes[10], bytes[11]],
        payload: bytes[12..total].to_vec(),
    })
}

pub fn encode_frame(code: &str, payload: &[u8]) -> anyhow::Result<Vec<u8>> {
    encode_frame_with_middle(code, payload, OUT_MIDDLE)
}

pub fn encode_frame_with_middle(
    code: &str,
    payload: &[u8],
    middle: [u8; 4],
) -> anyhow::Result<Vec<u8>> {
    ensure!(
        code.len() == 2 && code.is_ascii(),
        "studiolive: message code must be two ASCII characters"
    );
    let length = 6usize
        .checked_add(payload.len())
        .filter(|length| *length <= u16::MAX as usize)
        .ok_or_else(|| anyhow!("studiolive: frame payload is too large"))?;
    let total = 6 + length;
    ensure!(
        total <= MAX_FRAME_BYTES,
        "studiolive: frame of {total} bytes is too large"
    );
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&(length as u16).to_le_bytes());
    out.extend_from_slice(code.as_bytes());
    out.extend_from_slice(&middle);
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn is_secret(path: &str) -> bool {
    path == "permissions/access_code" || path.ends_with("password")
}

fn valid_key(key: &str) -> anyhow::Result<()> {
    ensure!(!key.is_empty(), "studiolive: empty state key");
    ensure!(
        key.len() <= MAX_KEY_BYTES,
        "studiolive: state key is too long"
    );
    Ok(())
}

fn split_key(payload: &[u8], trailing: usize) -> anyhow::Result<(String, usize)> {
    let end = payload
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(|| anyhow!("studiolive: state key is not terminated"))?;
    ensure!(end > 0, "studiolive: empty state key");
    ensure!(
        payload.len() >= end + 3 + trailing,
        "studiolive: state message is too short"
    );
    let key = std::str::from_utf8(&payload[..end])
        .map_err(|_| anyhow!("studiolive: state key is not UTF-8"))?
        .to_string();
    valid_key(&key)?;
    Ok((key, end + 3))
}

pub fn parse_pv(payload: &[u8]) -> anyhow::Result<(String, f32)> {
    let (key, start) = split_key(payload, 4)?;
    let bytes: [u8; 4] = payload[start..start + 4]
        .try_into()
        .map_err(|_| anyhow!("studiolive: malformed PV value"))?;
    let value = f32::from_le_bytes(bytes);
    ensure!(value.is_finite(), "studiolive: PV value is not finite");
    Ok((key, value))
}

pub fn pv_payload(key: &str, value: f32, flags: [u8; 2]) -> anyhow::Result<Vec<u8>> {
    valid_key(key)?;
    ensure!(value.is_finite(), "studiolive: PV value is not finite");
    let mut out = Vec::with_capacity(key.len() + 7);
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&flags);
    out.extend_from_slice(&value.to_le_bytes());
    Ok(out)
}

pub fn parse_ps(payload: &[u8]) -> anyhow::Result<(String, String)> {
    let (key, start) = split_key(payload, 1)?;
    ensure!(
        payload.last() == Some(&0),
        "studiolive: PS text is not terminated"
    );
    let text = &payload[start..payload.len() - 1];
    ensure!(
        text.len() <= MAX_TEXT_BYTES,
        "studiolive: PS text is too long"
    );
    ensure!(
        !text.contains(&0),
        "studiolive: PS text contains a terminator"
    );
    let value = std::str::from_utf8(text)
        .map_err(|_| anyhow!("studiolive: PS text is not UTF-8"))?
        .to_string();
    Ok((key, value))
}

pub fn ps_payload(key: &str, value: &str) -> anyhow::Result<Vec<u8>> {
    valid_key(key)?;
    ensure!(
        value.len() <= MAX_TEXT_BYTES,
        "studiolive: PS text is too long"
    );
    ensure!(
        !value.contains('\0'),
        "studiolive: PS text contains a terminator"
    );
    let mut out = Vec::with_capacity(key.len() + value.len() + 5);
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(value.as_bytes());
    out.push(0);
    Ok(out)
}

pub fn parse_pc(payload: &[u8]) -> anyhow::Result<(String, [u8; 4])> {
    let (key, start) = split_key(payload, 4)?;
    ensure!(
        payload.len() == start + 4,
        "studiolive: PC colour must have four bytes"
    );
    let color: [u8; 4] = payload[start..start + 4]
        .try_into()
        .map_err(|_| anyhow!("studiolive: malformed PC colour"))?;
    Ok((key, color))
}

pub fn pc_payload(key: &str, color: [u8; 4], flags: [u8; 2]) -> anyhow::Result<Vec<u8>> {
    valid_key(key)?;
    let mut out = Vec::with_capacity(key.len() + 7);
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&flags);
    out.extend_from_slice(&color);
    Ok(out)
}

pub fn parse_jm(payload: &[u8]) -> anyhow::Result<serde_json::Value> {
    ensure!(payload.len() >= 4, "studiolive: JM payload is too short");
    let length = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    ensure!(
        length <= MAX_FRAME_BYTES && length <= payload.len() - 4,
        "studiolive: JM length is out of range"
    );
    let text = std::str::from_utf8(&payload[4..4 + length])
        .map_err(|_| anyhow!("studiolive: JM text is not UTF-8"))?;
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| anyhow!("studiolive: JM is not JSON"))?;
    ensure!(value.is_object(), "studiolive: JM is not an object");
    Ok(value)
}

pub fn jm_payload(value: &serde_json::Value) -> anyhow::Result<Vec<u8>> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| anyhow!("studiolive: JM cannot be encoded"))?;
    ensure!(
        bytes.len() <= MAX_FRAME_BYTES,
        "studiolive: JM text is too long"
    );
    let mut out = Vec::with_capacity(bytes.len() + 4);
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    Ok(out)
}

fn client_identifier() -> &'static str {
    static IDENTIFIER: OnceLock<String> = OnceLock::new();
    IDENTIFIER.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let pid = u128::from(std::process::id());
        let seed = (nanos as u64) ^ ((pid as u64) << 32) ^ 0x9e37_79b9_7f4a_7c15;
        format!("{seed:016x}")
    })
}

pub fn jm_subscribe() -> anyhow::Result<Vec<u8>> {
    let text = serde_json::json!({
        "id": "Subscribe",
        "clientName": "OpenFader",
        "clientInternalName": "ucremoteapp",
        "clientType": "StudioLive API",
        "clientDescription": "User",
        "clientIdentifier": client_identifier(),
        "clientOptions": "perm users levl redu rtan",
        "clientEncoding": 23106,
    });
    jm_payload(&text)
}

pub fn jm_unsubscribe() -> anyhow::Result<Vec<u8>> {
    jm_payload(&serde_json::json!({ "id": "Unsubscribe" }))
}

/// Harmless file question that a living mixer answers.
pub fn fr_alive(id: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(b"Ftbr\0\0");
    out
}

/// What a read-only session lets out.
pub fn read_only_allowed(code: &[u8; 2], payload: &[u8]) -> bool {
    if code == &KA || code == &UM {
        return true;
    }
    if code == &JM {
        return parse_jm(payload)
            .ok()
            .and_then(|value| {
                value
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(|id| matches!(id, "Subscribe" | "Unsubscribe"))
            })
            .unwrap_or(false);
    }
    if code == &FR {
        if payload.len() < 6 {
            return false;
        }
        let verb = &payload[2..6];
        return verb == b"List".as_slice() || verb == b"Ftbr".as_slice();
    }
    false
}

/// Zlib stream of a standalone `ZB` payload.
pub fn zb_blob(payload: &[u8]) -> anyhow::Result<&[u8]> {
    ensure!(
        payload.len() > 4 && payload.starts_with(&ZB_TAG),
        "studiolive: ZB payload has no state tag"
    );
    Ok(&payload[4..])
}

#[derive(Clone, Debug)]
pub struct Chunk {
    pub offset: usize,
    pub total: usize,
    pub data: Vec<u8>,
}

pub fn parse_ck(payload: &[u8]) -> anyhow::Result<Chunk> {
    ensure!(payload.len() >= 16, "studiolive: CK payload is too short");
    ensure!(
        payload.starts_with(&ZB_TAG),
        "studiolive: CK payload has no state tag"
    );
    let offset = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
    let total = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
    let size = u32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]) as usize;
    ensure!(
        total > 0 && total <= MAX_STATE_BYTES,
        "studiolive: CK total {total} is out of range"
    );
    ensure!(
        size > 0 && size == payload.len() - 16,
        "studiolive: CK size does not match its data"
    );
    let end = offset
        .checked_add(size)
        .ok_or_else(|| anyhow!("studiolive: CK offset overflow"))?;
    ensure!(end <= total, "studiolive: CK chunk lies beyond the state");
    Ok(Chunk {
        offset,
        total,
        data: payload[16..].to_vec(),
    })
}

/// Reassembles a state that arrives in `CK` parts.
#[derive(Default)]
pub struct Chunks {
    total: Option<usize>,
    data: Vec<u8>,
}

impl Chunks {
    pub fn clear(&mut self) {
        self.total = None;
        self.data.clear();
    }

    pub fn push(&mut self, chunk: Chunk) -> anyhow::Result<Option<Vec<u8>>> {
        if chunk.offset == 0 {
            self.total = Some(chunk.total);
            self.data.clear();
        } else {
            ensure!(
                self.total == Some(chunk.total),
                "studiolive: state chunk does not match the state"
            );
        }
        ensure!(
            self.data.len() == chunk.offset,
            "studiolive: state chunk has a hole or overlap"
        );
        ensure!(
            self.data.len() + chunk.data.len() <= chunk.total,
            "studiolive: state chunk lies beyond the state"
        );
        self.data.extend_from_slice(&chunk.data);
        if self.data.len() == chunk.total {
            self.total = None;
            Ok(Some(std::mem::take(&mut self.data)))
        } else {
            Ok(None)
        }
    }
}

/// Values of many strips in one message: `MS fdrs` holds fader positions as
/// 16 bits, `MB mt64` mutes as bytes. A table after the values says which
/// family of strips (a number) has which part of them. In `mt64` the first
/// part of a family holds the mutes, and later ones something else.
pub fn parse_bulk(payload: &[u8], tag: &[u8; 4], width: usize) -> anyhow::Result<Vec<(u8, Vec<u16>)>> {
    let word = |at: usize| Some(usize::from(u16::from_le_bytes([*payload.get(at)?, *payload.get(at + 1)?])));
    let parse = || {
        let rest = payload.strip_prefix(tag)?;
        let values = rest.get(4..4 + word(6)? * width)?;
        let table = 8 + values.len();
        let mut parts: Vec<(u8, Vec<u16>)> = Vec::new();
        for at in (0..usize::from(*payload.get(table)?)).map(|row| table + 1 + row * 6) {
            let family = *payload.get(at)?;
            let (first, count) = (word(at + 2)? * width, word(at + 4)? * width);
            let own = values.get(first..first + count)?.chunks_exact(width);
            if !parts.iter().any(|(known, _)| *known == family) {
                let number = |bytes: &[u8]| bytes.iter().rev().fold(0, |sum, byte| sum << 8 | u16::from(*byte));
                parts.push((family, own.map(number).collect()));
            }
        }
        Some(parts)
    };
    parse().ok_or_else(|| anyhow!("studiolive: malformed bulk message"))
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 32 && !name.chars().any(char::is_control)
}

/// Maximum reassembled FD body kept in memory.
pub const MAX_FD_BYTES: usize = 4 << 20;

pub struct FdChunk {
    pub id: u16,
    pub offset: usize,
    pub total: usize,
    pub data: Vec<u8>,
}

/// Parse one FD reply frame.
pub fn parse_fd(payload: &[u8]) -> anyhow::Result<FdChunk> {
    ensure!(payload.len() >= 14, "studiolive: FD header is too short");
    let id = u16::from_le_bytes([payload[0], payload[1]]);
    let offset = u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]) as usize;
    let total = u32::from_le_bytes([payload[6], payload[7], payload[8], payload[9]]) as usize;
    let size = usize::from(u16::from_le_bytes([payload[12], payload[13]]));
    ensure!(total <= MAX_FD_BYTES, "studiolive: FD body is too large");
    ensure!(
        size == payload.len() - 14,
        "studiolive: FD size does not match its data"
    );
    if total == 0 {
        ensure!(
            offset == 0 && size == 0,
            "studiolive: empty FD receipt carries data"
        );
    } else {
        ensure!(
            offset.checked_add(size).is_some_and(|end| end <= total),
            "studiolive: FD chunk lies beyond the body"
        );
    }
    Ok(FdChunk {
        id,
        offset,
        total,
        data: payload[14..].to_vec(),
    })
}

/// File request with a resource and optional argument.
pub fn fr_request(id: u16, resource: &str, arg: &str) -> anyhow::Result<Vec<u8>> {
    ensure!(
        !resource.is_empty() && resource.len() <= MAX_KEY_BYTES,
        "studiolive: FR resource is out of range"
    );
    ensure!(
        arg.len() <= MAX_TEXT_BYTES,
        "studiolive: FR argument is too long"
    );
    ensure!(
        !resource.contains('\0') && !arg.contains('\0'),
        "studiolive: FR text contains a terminator"
    );
    let mut payload = Vec::with_capacity(2 + resource.len() + arg.len() + 2);
    payload.extend_from_slice(&id.to_le_bytes());
    payload.extend_from_slice(resource.as_bytes());
    payload.push(0);
    payload.extend_from_slice(arg.as_bytes());
    payload.push(0);
    ensure!(
        payload.len() + 12 <= MAX_FRAME_BYTES,
        "studiolive: FR frame is too large"
    );
    Ok(payload)
}

/// Store the current state to a preset path.
pub fn jm_store_preset(preset_file: &str) -> anyhow::Result<Vec<u8>> {
    jm_payload(&serde_json::json!({
        "id": "StorePreset",
        "url": "presets",
        "presetTarget": "",
        "presetFile": preset_file,
    }))
}

/// Recall a preset path.
pub fn jm_restore_preset(preset_file: &str) -> anyhow::Result<Vec<u8>> {
    jm_payload(&serde_json::json!({
        "id": "RestorePreset",
        "url": "presets",
        "presetTarget": "",
        "presetTargetSlave": 0,
        "presetFile": preset_file,
    }))
}
