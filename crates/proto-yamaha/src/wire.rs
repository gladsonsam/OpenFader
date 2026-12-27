//! Text lines of the Yamaha protocol. Pure parsing and formatting.

/// Greatest line kept from the mixer, without the line break.
pub const MAX_LINE_BYTES: usize = 4096;
/// Longest name that may be written to the mixer.
pub const MAX_NAME_CHARS: usize = 8;

/// One value on the wire. Numbers stay whole; text is unquoted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireValue {
    Number(i64),
    Text(String),
}

/// One parsed line received from the mixer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    Answer {
        modified: bool,
        action: String,
        fields: Vec<String>,
    },
    Error {
        command: String,
        code: String,
    },
    Notify {
        action: String,
        fields: Vec<String>,
    },
}

/// Accumulates bytes and yields complete lines, dropping overlong ones.
#[derive(Default)]
pub struct Lines {
    pending: Vec<u8>,
    dropping: bool,
}

impl Lines {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_pending(pending: Vec<u8>) -> Self {
        Self {
            pending,
            dropping: false,
        }
    }

    /// Leftover bytes that have not formed a complete line yet.
    pub fn into_pending(self) -> Vec<u8> {
        self.pending
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if self.dropping {
            if let Some(pos) = bytes.iter().position(|b| *b == b'\n') {
                self.dropping = false;
                self.push(&bytes[pos + 1..]);
            }
            return;
        }
        self.pending.extend_from_slice(bytes);
        if !self.pending.contains(&b'\n') && self.pending.len() > MAX_LINE_BYTES {
            self.pending.clear();
            self.dropping = true;
        }
    }

    /// Next complete line within the length limit.
    pub fn next_line(&mut self) -> Option<String> {
        loop {
            let pos = self.pending.iter().position(|b| *b == b'\n')?;
            let drained: Vec<u8> = self.pending.drain(..=pos).collect();
            let mut line = &drained[..drained.len().saturating_sub(1)];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len().saturating_sub(1)];
            }
            if line.len() > MAX_LINE_BYTES {
                continue;
            }
            return Some(String::from_utf8_lossy(line).into_owned());
        }
    }
}

/// Split a line into tokens. Double-quoted strings are unquoted and unescaped.
pub fn tokens(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            chars.next();
        }
        let Some(&first) = chars.peek() else {
            break;
        };
        if first == '"' {
            chars.next();
            let mut token = String::new();
            loop {
                let next = chars.next()?;
                match next {
                    '"' => break,
                    '\\' => token.push(chars.next()?),
                    other => token.push(other),
                }
            }
            out.push(token);
        } else {
            let mut token = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_whitespace() {
                    break;
                }
                chars.next();
                token.push(next);
            }
            out.push(token);
        }
    }
    Some(out)
}

/// Parse one line from the mixer.
pub fn parse(line: &str) -> Option<Incoming> {
    let tokens = tokens(line)?;
    if tokens.len() < 2 {
        return None;
    }
    let head = tokens[0].to_ascii_lowercase();
    match head.as_str() {
        "ok" | "okm" => Some(Incoming::Answer {
            modified: head == "okm",
            action: tokens[1].clone(),
            fields: tokens[2..].to_vec(),
        }),
        "notify" => Some(Incoming::Notify {
            action: tokens[1].clone(),
            fields: tokens[2..].to_vec(),
        }),
        "error" => Some(Incoming::Error {
            command: tokens.get(1).cloned().unwrap_or_default(),
            code: tokens.get(2).cloned().unwrap_or_default(),
        }),
        _ => None,
    }
}

/// Quote a text value with backslash and quote escaped.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Printable ASCII, at most eight characters.
pub fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_CHARS && name.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

pub fn get(address: &str, x: u16, y: u16) -> String {
    format!("get {address} {x} {y}\n")
}

pub fn set_value(address: &str, x: u16, y: u16, value: &WireValue) -> String {
    match value {
        WireValue::Number(number) => format!("set {address} {x} {y} {number}\n"),
        WireValue::Text(text) => format!("set {address} {x} {y} {}\n", quote(text)),
    }
}

pub fn devinfo(name: &str) -> String {
    format!("devinfo {name}\n")
}

pub fn devstatus_runmode() -> &'static str {
    "devstatus runmode\n"
}

/// Commands a read-only session may send.
pub fn read_only_allowed(command: &str) -> bool {
    let text = command.trim();
    if text.is_empty() {
        return true;
    }
    let head = text.split_whitespace().next().unwrap_or("");
    matches!(
        head,
        "get" | "devinfo" | "devstatus" | "sscurrent_ex" | "ssinfo_ex" | "mtrstart"
    )
}
