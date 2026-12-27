//! Text messages of the Soundcraft Ui protocol. Pure parsing and formatting.
//!
//! Sources: `PROTOCOL-core.md` section 2; `library/mixer-connection.ts:161-177`;
//! `library/state/mixer-store.ts:15-36`.

/// Upper bound on one WebSocket text message and on one state key.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
/// Upper bound on the number of keys kept in the state store.
pub const MAX_STORE_KEYS: usize = 32_768;
/// Longest key that is kept from the mixer.
pub const MAX_KEY_BYTES: usize = 256;

/// Keep-alive sent once a second.
pub const ALIVE: &str = "ALIVE";

/// One value of the mixer state store.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

/// One parsed inbound line.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    State { key: String, value: Value },
    Other,
    Invalid,
}

/// Remove a Socket.IO message prefix when present.
pub fn strip_prefix(text: &str) -> &str {
    text.strip_prefix("3:::").unwrap_or(text)
}

/// Parse one command line. The value of `SETS` may contain `^` and may be empty.
pub fn parse_line(line: &str) -> Line {
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.is_empty() {
        return Line::Other;
    }
    let Some((command, rest)) = line.split_once('^') else {
        return if valid_command(line) {
            Line::Other
        } else {
            Line::Invalid
        };
    };
    if command == "SETD" || command == "SETS" {
        let Some((key, raw)) = rest.split_once('^') else {
            return Line::Invalid;
        };
        if key.is_empty() || key.len() > MAX_KEY_BYTES || key.chars().any(char::is_control) {
            return Line::Invalid;
        }
        if command == "SETD" {
            let Ok(number) = raw.trim().parse::<f64>() else {
                return Line::Invalid;
            };
            if !number.is_finite() {
                return Line::Invalid;
            }
            Line::State {
                key: key.to_string(),
                value: Value::Number(number),
            }
        } else {
            Line::State {
                key: key.to_string(),
                value: Value::Text(raw.to_string()),
            }
        }
    } else if valid_command(command) {
        Line::Other
    } else {
        Line::Invalid
    }
}

fn valid_command(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 64
        && command
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '@'))
}

/// Build `SETD^key^value` for a number.
pub fn setd(key: &str, value: f64) -> String {
    format!("SETD^{key}^{}", format_number(value))
}

/// Build `SETS^key^value` for text.
pub fn sets(key: &str, value: &str) -> String {
    format!("SETS^{key}^{value}")
}

/// Build the state write for `key`.
pub fn set_command(key: &str, value: &Value) -> String {
    match value {
        Value::Number(number) => setd(key, *number),
        Value::Text(text) => sets(key, text),
    }
}

/// Format a numeric state value without an exponent when it is a whole number.
pub fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    value.to_string()
}

/// Prefix an application command for a Socket.IO text message.
pub fn app_message(command: &str) -> String {
    format!("3:::{command}")
}

/// Commands that only keep the link alive or ask for a list of names.
///
/// The read-only session lets nothing else leave. Source:
/// `PROTOCOL-core.md` sections 1 and 2.
pub fn read_only_allowed(command: &str) -> bool {
    let head = command.split('^').next().unwrap_or("");
    matches!(
        head,
        "ALIVE"
            | "MEDIA_GET_PLISTS"
            | "MEDIA_GET_PLIST_TRACKS"
            | "SHOWLIST"
            | "SNAPSHOTLIST"
            | "CUELIST"
            | "PRESETLIST"
            | "USBMOUNTS"
            | "MTK_GET_SESSIONS"
            | "MTK_GET_FILES"
    )
}

/// Rules for a name written to the mixer: no separator, no control character,
/// at most 20 characters, case unchanged. Source: `PROTOCOL-core.md` sections
/// 4 and 10.
pub fn valid_name(name: &str) -> bool {
    name.chars().count() <= 20 && !name.contains('^') && !name.chars().any(char::is_control)
}
