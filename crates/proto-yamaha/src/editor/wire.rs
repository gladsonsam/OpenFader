//! Frames, values and the packed parameter tree of the editor connection.

/// TCP port of the binary editor connection.
pub(crate) const PORT: u16 = 50368;

const RAW_WRAPPER: u8 = 0x11;
const FLAG_HELLO: u16 = 257;
const FLAG_SUBSCRIBE: u16 = 272;
pub(crate) const FLAG_BULK: u16 = 260;
pub(crate) const FLAG_SET: u16 = 273;
pub(crate) const FLAG_BLOCK: u16 = 276;
pub(crate) const FLAG_RANGE: u16 = 279;
pub(crate) const FLAG_EVENT: u16 = 769;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_NODES: usize = 200_000;
const MAX_COUNT: usize = 8192;
const MAX_DEPTH: usize = 24;

/// One complete frame from the mixer.
#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub topic: String,
    pub body: Vec<u8>,
}

/// Accumulates bytes and yields complete frames within the length limit.
#[derive(Default)]
pub(crate) struct FrameStream {
    pending: Vec<u8>,
}

impl FrameStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ()> {
        if self.pending.len() + bytes.len() > MAX_FRAME_BYTES + 8 {
            return Err(());
        }
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            if self.pending.len() < 8 {
                break;
            }
            let topic_bytes = &self.pending[0..4];
            if !topic_bytes
                .iter()
                .all(|b| *b == 0 || (0x20..0x7f).contains(b))
            {
                return Err(());
            }
            let length = u32::from_be_bytes([
                self.pending[4],
                self.pending[5],
                self.pending[6],
                self.pending[7],
            ]) as usize;
            if !(9..=MAX_FRAME_BYTES).contains(&length) {
                return Err(());
            }
            if self.pending.len() < 8 + length {
                break;
            }
            let topic = String::from_utf8_lossy(topic_bytes)
                .trim_end_matches(['\0', ' '])
                .to_string();
            let body = self.pending[8..8 + length].to_vec();
            self.pending.drain(..8 + length);
            out.push(Frame { topic, body });
        }
        Ok(out)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Prop {
    Text(String),
    Bytes(Vec<u8>),
    Numbers { width: u8, values: Vec<i64> },
}

impl Prop {
    pub fn text(&self) -> Option<&str> {
        match self {
            Prop::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Prop::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn numbers(&self) -> Option<&[i64]> {
        match self {
            Prop::Numbers { values, .. } => Some(values),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Message {
    pub flags: u16,
    pub dir: u8,
    pub props: Vec<Prop>,
}

/// `values` are packed, `width` bytes each. The frame carries their number.
fn prop(category: u8, width: u8, values: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + values.len());
    let count = values.len() / usize::from(width);
    out.push((category << 4) | width);
    out.extend_from_slice(&(count as u32).to_be_bytes());
    out.extend_from_slice(values);
    out
}

fn prop_u16(value: u16) -> Vec<u8> {
    prop(1, 2, &value.to_be_bytes())
}

fn prop_u32(value: u32) -> Vec<u8> {
    prop(1, 4, &value.to_be_bytes())
}

fn prop_u32s(values: &[u32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(values.len() * 4);
    for value in values {
        body.extend_from_slice(&value.to_be_bytes());
    }
    prop(1, 4, &body)
}

fn prop_bytes(bytes: &[u8]) -> Vec<u8> {
    prop(1, 1, bytes)
}

fn prop_str(text: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(text.len() + 1);
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    prop(3, 1, &body)
}

pub(crate) fn prop_i32(value: i32) -> Vec<u8> {
    prop(2, 4, &value.to_be_bytes())
}

pub(crate) fn prop_switch(value: bool) -> Vec<u8> {
    prop_u32(u32::from(value))
}

fn frame(topic: &str, flags: u16, dir: u8, props: &[Vec<u8>]) -> Vec<u8> {
    let mut env = Vec::new();
    env.extend_from_slice(&flags.to_be_bytes());
    env.push(dir);
    env.push(props.len() as u8);
    for part in props {
        env.extend_from_slice(part);
    }
    let mut wrapper = Vec::with_capacity(5 + env.len());
    wrapper.push(RAW_WRAPPER);
    wrapper.extend_from_slice(&(env.len() as u32).to_be_bytes());
    wrapper.extend_from_slice(&env);
    let mut out = Vec::with_capacity(8 + wrapper.len());
    let tag = topic.as_bytes();
    for index in 0..4 {
        out.push(tag.get(index).copied().unwrap_or(0));
    }
    out.extend_from_slice(&(wrapper.len() as u32).to_be_bytes());
    out.extend_from_slice(&wrapper);
    out
}

fn token(name: &str) -> [u8; 16] {
    // MD5 of the two domain names the editor sends.
    match name {
        "Property" => [
            0x5a, 0xd2, 0x34, 0xcb, 0x2c, 0xde, 0x42, 0x66, 0x19, 0x52, 0x52, 0xa2, 0x3c, 0xa7,
            0xd8, 0x4e,
        ],
        _ => [
            0x68, 0xe1, 0x0e, 0x8e, 0x4f, 0x00, 0x23, 0x0d, 0x56, 0x2d, 0x38, 0x6f, 0xe2, 0x75,
            0xbc, 0x2d,
        ],
    }
}

fn hello(name: &str, topic: &str) -> Vec<u8> {
    frame(
        topic,
        FLAG_HELLO,
        1,
        &[
            prop_str(name),
            prop_bytes(&[0x80]),
            prop_u16(0),
            prop_str(name),
        ],
    )
}

fn subscribe(name: &str, topic: &str) -> Vec<u8> {
    let tok = token(name);
    frame(
        topic,
        FLAG_SUBSCRIBE,
        1,
        &[
            prop_bytes(&[0]),
            prop_str(name),
            prop_bytes(&tok),
            prop_bytes(&tok),
        ],
    )
}

fn bulk_request(name: &str, topic: &str) -> Vec<u8> {
    frame(topic, FLAG_BULK, 1, &[prop_u16(0), prop_str(name)])
}

fn event(name: &str, arg: &str) -> Vec<u8> {
    frame(
        "EEVT",
        FLAG_EVENT,
        1,
        &[prop_u32(0), prop_u32(0), prop_str(name), prop_str(arg)],
    )
}

pub(crate) fn keepalive() -> Vec<u8> {
    event("KeepAlive", "")
}

/// The subscription burst for identity and mixing.
pub(crate) fn subscription_frames() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for (topic, name) in [("MPRO", "Property"), ("MMIX", "Mixing")] {
        out.push(hello(name, topic));
        out.push(subscribe(name, topic));
        out.push(bulk_request(name, topic));
        if name == "Property" {
            out.push(event("SetClientType", "TYPE:Editor SYNCDIR:2"));
        }
    }
    out
}

/// The one-parameter write frame.
pub(crate) fn value_set(
    root: &str,
    index_path: &[u32],
    subscripts: &[u32],
    value: Vec<u8>,
) -> Vec<u8> {
    frame(
        "MMIX",
        FLAG_SET,
        1,
        &[
            prop_u16(0),
            prop_str(root),
            prop_str(root),
            prop_u16(index_path.len() as u16),
            prop_u32s(index_path),
            prop_u32s(subscripts),
            prop_u32(161),
            value,
        ],
    )
}

pub(crate) fn ack(frame: &Frame) -> Option<Vec<u8>> {
    let message = decode(&frame.body)?;
    if message.flags != FLAG_BULK || message.dir != 1 {
        return None;
    }
    let mut body = frame.body.clone();
    body[7] = 16;
    let mut out = Vec::with_capacity(8 + body.len());
    let tag = frame.topic.as_bytes();
    for index in 0..4 {
        out.push(tag.get(index).copied().unwrap_or(0));
    }
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Some(out)
}

pub(crate) fn decode(body: &[u8]) -> Option<Message> {
    if body.len() < 9 || body[0] != RAW_WRAPPER {
        return None;
    }
    let flags = u16::from_be_bytes([body[5], body[6]]);
    let dir = body[7];
    let count = body[8] as usize;
    let mut offset = 9;
    let mut props = Vec::with_capacity(count);
    for _ in 0..count {
        if offset + 5 > body.len() {
            return None;
        }
        let kind = body[offset];
        let category = kind >> 4;
        let width = kind & 0x0f;
        offset += 1;
        let count = u32::from_be_bytes([
            body[offset],
            body[offset + 1],
            body[offset + 2],
            body[offset + 3],
        ]) as usize;
        offset += 4;
        if category == 3 {
            if count > body.len().saturating_sub(offset) {
                return None;
            }
            let raw = &body[offset..offset + count];
            offset += count;
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            props.push(Prop::Text(
                String::from_utf8_lossy(&raw[..end]).into_owned(),
            ));
        } else if width == 0 {
            props.push(Prop::Numbers {
                width: 0,
                values: Vec::new(),
            });
        } else if category == 1 && width == 1 {
            if count > body.len().saturating_sub(offset) {
                return None;
            }
            props.push(Prop::Bytes(body[offset..offset + count].to_vec()));
            offset += count;
        } else {
            let w = width as usize;
            if !matches!(w, 1 | 2 | 4) || count > body.len().saturating_sub(offset) / w {
                return None;
            }
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                let slice = &body[offset..offset + w];
                offset += w;
                let value = match (category, w) {
                    (1, 1) => i64::from(slice[0]),
                    (1, 2) => i64::from(u16::from_be_bytes([slice[0], slice[1]])),
                    (1, 4) => {
                        i64::from(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
                    }
                    (2, 1) => i64::from(slice[0] as i8),
                    (2, 2) => i64::from(i16::from_be_bytes([slice[0], slice[1]])),
                    _ => i64::from(i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])),
                };
                values.push(value);
            }
            props.push(Prop::Numbers { width, values });
        }
    }
    Some(Message { flags, dir, props })
}

/// A branch or leaf of the mixer's parameter tree.
#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub name: String,
    pub leaf: bool,
    pub count: usize,
    pub category: u8,
    pub width: usize,
    pub index: usize,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }
}

/// Finds the tree in a packed area blob, preferring the usual header offset.
pub(crate) fn parse_blob(blob: &[u8]) -> Option<(Node, usize)> {
    let start = if blob.len() > 91 && &blob[88..91] == b"COL" {
        88
    } else {
        blob.windows(4)
            .position(|window| window == &b"COL\x30"[..])?
    };
    let mut budget = MAX_NODES;
    let (root, end) = parse_branch(blob, start, 0, &mut budget, 0)?;
    Some((root, end))
}

fn parse_name(buf: &[u8], offset: usize) -> String {
    let raw = &buf[offset..offset + 24];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

fn parse_branch(
    buf: &[u8],
    offset: usize,
    index: usize,
    budget: &mut usize,
    depth: usize,
) -> Option<(Node, usize)> {
    if depth > MAX_DEPTH || offset + 48 > buf.len() || &buf[offset..offset + 3] != b"COL" {
        return None;
    }
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let name = parse_name(buf, offset + 4);
    let leaf_bytes = i32::from_le_bytes(buf[offset + 28..offset + 32].try_into().ok()?);
    let branch_bytes = i32::from_le_bytes(buf[offset + 32..offset + 36].try_into().ok()?);
    let count = i32::from_le_bytes(buf[offset + 44..offset + 48].try_into().ok()?);
    if leaf_bytes < 0 || branch_bytes < 0 || !(1..=MAX_COUNT as i32).contains(&count) {
        return None;
    }
    let end = offset
        .checked_add(48)?
        .checked_add(leaf_bytes as usize)?
        .checked_add(branch_bytes as usize)?;
    if end > buf.len() {
        return None;
    }
    let mut children = Vec::new();
    let mut cursor = offset + 48;
    let mut child_index = 0;
    while cursor < end {
        if cursor + 3 > buf.len() {
            return None;
        }
        match &buf[cursor..cursor + 3] {
            b"COL" => {
                let (child, next) = parse_branch(buf, cursor, child_index, budget, depth + 1)?;
                children.push(child);
                cursor = next;
            }
            b"PR " => {
                let child = parse_leaf(buf, cursor, child_index)?;
                children.push(child);
                cursor += 32;
            }
            _ => return None,
        }
        child_index += 1;
        if cursor > end {
            return None;
        }
    }
    if cursor != end {
        return None;
    }
    Some((
        Node {
            name,
            leaf: false,
            count: count as usize,
            category: 0,
            width: 0,
            index,
            children,
        },
        end,
    ))
}

fn parse_leaf(buf: &[u8], offset: usize, index: usize) -> Option<Node> {
    if offset + 32 > buf.len() || &buf[offset..offset + 3] != b"PR " {
        return None;
    }
    let category = buf[offset + 3];
    let width = i16::from_le_bytes(buf[offset + 4..offset + 6].try_into().ok()?);
    let count = i16::from_le_bytes(buf[offset + 6..offset + 8].try_into().ok()?);
    if !(0..=4096).contains(&width) || !(1..=MAX_COUNT as i16).contains(&count) {
        return None;
    }
    Some(Node {
        name: parse_name(buf, offset + 8),
        leaf: true,
        count: count as usize,
        category,
        width: width as usize,
        index,
        children: Vec::new(),
    })
}

/// One decoded leaf value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Raw {
    Int(i64),
    Text(String),
}

struct Cursor<'a> {
    buf: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(count)?;
        let slice = self.buf.get(self.offset..end)?;
        self.offset = end;
        Some(slice)
    }

    fn chunk(&mut self, count: usize) -> Option<&'a [u8]> {
        self.take(count)
    }
}

/// Path, element numbers and leaf of a value.
type Keep<'a> = dyn FnMut(&[usize], &[usize], &Node) -> bool + 'a;
type Out<'a> = dyn FnMut(&[usize], &[usize], Raw) + 'a;

/// Walks every leaf of a value block, reading only the leaves `keep` selects.
pub(crate) fn walk_values(
    buf: &[u8],
    start: usize,
    root: &Node,
    keep: &mut Keep<'_>,
    out: &mut Out<'_>,
) -> Result<(), ()> {
    let mut cursor = Cursor {
        buf: buf.get(start..).ok_or(())?,
        offset: 0,
    };
    let mut path = Vec::new();
    let mut subs = Vec::new();
    decode_branch(&mut cursor, root, &mut path, &mut subs, keep, out)
}

fn decode_branch(
    cursor: &mut Cursor<'_>,
    node: &Node,
    path: &mut Vec<usize>,
    subs: &mut Vec<usize>,
    keep: &mut Keep<'_>,
    out: &mut Out<'_>,
) -> Result<(), ()> {
    let mut in_run = false;
    let mut chunk: &[u8] = &[];
    let mut bit_pos = 0usize;
    for leaf in node.children.iter().filter(|child| child.leaf) {
        path.push(leaf.index);
        let is_bool = leaf.category == 2 && leaf.width == 0;
        if is_bool {
            if !in_run {
                let bytes = leaf.count.div_ceil(8);
                chunk = cursor.chunk(bytes).ok_or(())?;
                bit_pos = 0;
                in_run = true;
            }
            for j in 0..leaf.count {
                if bit_pos / 8 >= chunk.len() {
                    let bytes = leaf.count.div_ceil(8);
                    chunk = cursor.chunk(bytes).ok_or(())?;
                    bit_pos = 0;
                }
                let bit = (chunk[bit_pos / 8] >> (bit_pos % 8)) & 1;
                bit_pos += 1;
                subs.push(j);
                if keep(&path[..], &subs[..], leaf) {
                    out(&path[..], &subs[..], Raw::Int(i64::from(bit)));
                }
                subs.pop();
            }
        } else {
            in_run = false;
            for j in 0..leaf.count {
                subs.push(j);
                read_leaf(cursor, leaf, &path[..], &subs[..], keep, out)?;
                subs.pop();
            }
        }
        path.pop();
    }
    for branch in node.children.iter().filter(|child| !child.leaf) {
        path.push(branch.index);
        for k in 0..branch.count {
            subs.push(k);
            decode_branch(cursor, branch, path, subs, keep, out)?;
            subs.pop();
        }
        path.pop();
    }
    Ok(())
}

fn read_leaf(
    cursor: &mut Cursor<'_>,
    leaf: &Node,
    path: &[usize],
    subs: &[usize],
    keep: &mut Keep<'_>,
    out: &mut Out<'_>,
) -> Result<(), ()> {
    let wanted = keep(path, subs, leaf);
    if leaf.category == 0 {
        let raw = cursor.take(leaf.width).ok_or(())?;
        if wanted {
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            out(
                path,
                subs,
                Raw::Text(String::from_utf8_lossy(&raw[..end]).into_owned()),
            );
        }
        return Ok(());
    }
    let width = leaf.width;
    if width == 0 {
        if wanted {
            out(path, subs, Raw::Int(0));
        }
        return Ok(());
    }
    if !matches!(width, 1 | 2 | 4) {
        return Err(());
    }
    let raw = cursor.take(width).ok_or(())?;
    if wanted {
        let signed = !(leaf.category == 1 && width == 1);
        let value = match (width, signed) {
            (1, false) => i64::from(raw[0]),
            (1, true) => i64::from(raw[0] as i8),
            (2, true) => i64::from(i16::from_le_bytes([raw[0], raw[1]])),
            (2, false) => i64::from(u16::from_le_bytes([raw[0], raw[1]])),
            (_, true) => i64::from(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
            _ => i64::from(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
        };
        out(path, subs, Raw::Int(value));
    }
    Ok(())
}
