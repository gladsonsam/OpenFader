//! Offline, lossless X32/M32 scene documents.
//!
//! A scene is a `#4.0#` header line followed by one `/path values` node line
//! per parameter group. Offsets point into the original UTF-8 so unknown
//! nodes, unknown columns, spacing, comments and line endings stay byte for
//! byte. No file path, mixer write or session handle enters this module.
use crate::addrs;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

pub const MAX_FILE_BYTES: usize = 1 << 20;
pub const FORMAT: &str = "x32-scn";
pub const LABEL: &str = "X32 scene";
pub const EXTENSIONS: &[&str] = &["scn"];
const MAX_LINES: usize = 4096;
const MAX_LINE_BYTES: usize = 8192;
const MAX_TOKEN_BYTES: usize = 512;
const MAX_FIELDS: usize = 8192;
const MAX_PATH_BYTES: usize = 128;
const MAX_ARGUMENTS: usize = 256;
const NAME_BYTES: usize = 12;
const SILENCE_DB: f64 = -90.;

/// Inspect fields in file units. Fader, level, trim and gain values are dB.
pub fn inspect(bytes: &[u8]) -> Result<Value> {
    SceneFile::parse(bytes)?.report(&Value::Array(Vec::new()))
}

/// Preview a batch of edits to represented fields. Each edit is
/// `{"key":"ch/01","id":"name","value":"Kick"}` with optional `from` guard.
pub fn preview(bytes: &[u8], edits: &Value) -> Result<Value> {
    SceneFile::parse(bytes)?.report(edits)
}

struct Field<'a> {
    line: usize,
    path: &'a str,
    range: Range<usize>,
    key: String,
    id: String,
    label: String,
    codec: Codec,
    value: Value,
}

struct SceneFile<'a> {
    text: &'a str,
    line_count: usize,
    fields: Vec<Field<'a>>,
    omissions: Vec<Value>,
}

#[derive(Clone, Copy, Debug)]
enum Codec {
    Name,
    Icon,
    Color,
    OnOff,
    Mute,
    Level,
    Pan,
    Trim,
    Gain,
    Hz400,
    DelayMs,
    EqType4,
    EqType6,
    Tap { matrix: bool },
    HpfSlope,
    EqFreq,
    EqGain,
    EqQ,
}

impl Codec {
    fn options(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Color => Some(addrs::COLORS),
            Self::EqType4 => Some(addrs::EQ_TYPES_4BAND),
            Self::EqType6 => Some(addrs::EQ_TYPES_6BAND),
            Self::Tap { matrix: true } => Some(addrs::MATRIX_SEND_TYPES),
            Self::Tap { matrix: false } => Some(addrs::SEND_TYPES),
            Self::HpfSlope => Some(addrs::HPF_SLOPES),
            _ => None,
        }
    }

    fn bounds(self) -> Option<(f64, f64, f64, &'static str)> {
        Some(match self {
            Self::Icon => (1., 74., 1., ""),
            Self::Level => (SILENCE_DB, 10., 0.1, "dB"),
            Self::Pan => (-100., 100., 1., "%"),
            Self::Trim => (-18., 18., 0.1, "dB"),
            Self::Gain => (-12., 60., 0.5, "dB"),
            Self::Hz400 => (20., 400., 1., "Hz"),
            Self::DelayMs => (0.3, 500., 0.1, "ms"),
            Self::EqFreq => (20., 20000., 0.1, "Hz"),
            Self::EqGain => (-15., 15., 0.25, "dB"),
            Self::EqQ => (0.3, 10., 0.1, ""),
            _ => return None,
        })
    }

    fn describe(self, field: &mut Value) {
        field["unit"] = json!("");
        if let Some((min, max, step, unit)) = self.bounds() {
            field["kind"] = json!("number");
            field["min"] = json!(min);
            field["max"] = json!(max);
            field["step"] = json!(step);
            field["unit"] = json!(unit);
            if matches!(self, Self::Level) {
                field["silence"] = json!(SILENCE_DB);
            }
            if matches!(self, Self::EqFreq) {
                field["step_above"] = json!({"at": 1000, "step": 10});
            }
        } else if matches!(self, Self::Name) {
            field["kind"] = json!("text");
            field["max_bytes"] = json!(NAME_BYTES);
        } else if matches!(self, Self::OnOff | Self::Mute) {
            field["kind"] = json!("bool");
        } else {
            let Some(options) = self.options() else {
                return;
            };
            field["kind"] = json!("choice");
            field["choices"] = Value::Array(
                options
                    .iter()
                    .enumerate()
                    .map(|(index, token)| {
                        json!({
                            "value": index as i64,
                            "label": choice_label(self, token),
                        })
                    })
                    .collect(),
            );
        }
    }

    fn decode(self, token: &str) -> Result<Value> {
        match self {
            Self::Name => {
                let name = token
                    .strip_prefix('"')
                    .and_then(|text| text.strip_suffix('"'))
                    .context("expected a quoted name")?;
                ensure!(!name.contains('"'), "unsupported quoted name");
                return Ok(json!(name));
            }
            Self::OnOff => {
                return match token {
                    "ON" => Ok(json!(true)),
                    "OFF" => Ok(json!(false)),
                    _ => bail!("expected ON or OFF"),
                }
            }
            Self::Mute => {
                return match token {
                    "ON" => Ok(json!(false)),
                    "OFF" => Ok(json!(true)),
                    _ => bail!("expected ON or OFF"),
                }
            }
            Self::Color
            | Self::EqType4
            | Self::EqType6
            | Self::Tap { .. }
            | Self::HpfSlope => {
                let options = self.options().context("missing choices")?;
                let index = options
                    .iter()
                    .position(|option| *option == token)
                    .context("unsupported choice")?;
                return Ok(json!(index as i64));
            }
            _ => {}
        }
        let number = match self {
            Self::Level if token == "-oo" => SILENCE_DB,
            Self::EqFreq => decode_eq_freq(token)?,
            Self::EqGain => decode_eq_gain(token)?,
            _ => decimal(token)?,
        };
        if let Some((min, max, _, _)) = self.bounds() {
            ensure!(
                number.is_finite() && number >= min - 1e-9 && number <= max + 1e-9,
                "value outside provider range"
            );
        }
        Ok(json!(number))
    }

    fn encode(self, value: &Value) -> Result<String> {
        let token = match self {
            Self::Name => {
                let name = value.as_str().context("expected text")?;
                ensure!(
                    name.len() <= NAME_BYTES
                        && !name.contains(['"', '\r', '\n', '\0'])
                        && !name.chars().any(char::is_control),
                    "name is too long or has unsupported characters"
                );
                format!("\"{name}\"")
            }
            Self::OnOff | Self::Mute => {
                let on = value.as_bool().context("expected a boolean")?;
                let token_on = match self {
                    Self::Mute => !on,
                    _ => on,
                };
                if token_on { "ON" } else { "OFF" }.into()
            }
            Self::Color
            | Self::EqType4
            | Self::EqType6
            | Self::Tap { .. }
            | Self::HpfSlope => {
                let index = value.as_f64().context("expected a choice index")?;
                ensure!(
                    index.is_finite() && index.fract() == 0. && index >= 0.,
                    "invalid choice index"
                );
                let options = self.options().context("missing choices")?;
                options
                    .get(index as usize)
                    .context("invalid choice index")?
                    .to_string()
            }
            _ => {
                let number = value.as_f64().context("expected a number")?;
                let (min, max, step, _) = self.bounds().context("missing bounds")?;
                let step = if matches!(self, Self::EqFreq) && number >= 1000. {
                    10.
                } else {
                    step
                };
                ensure!(
                    number.is_finite()
                        && number >= min - 1e-9
                        && number <= max + 1e-9,
                    "value outside provider range"
                );
                let steps = (number - min) / step;
                ensure!(
                    (steps - steps.round()).abs() < 1e-4,
                    "value must use steps of {step}"
                );
                let number = if number == 0. { 0. } else { number };
                match self {
                    Self::Level if number <= SILENCE_DB + 1e-9 => "-oo".into(),
                    Self::Level | Self::DelayMs => format!("{number:.1}"),
                    Self::Pan => format!("{number:+.0}"),
                    Self::Trim | Self::Gain => format!("{number:+.1}"),
                    Self::Icon | Self::Hz400 => format!("{number:.0}"),
                    Self::EqFreq if number >= 1000. => {
                        let whole = (number / 1000.).floor() as i64;
                        let fraction =
                            ((number - whole as f64 * 1000.) / 10.).round() as i64;
                        ensure!((0..=99).contains(&fraction), "frequency is off step");
                        format!("{whole}k{fraction:02}")
                    }
                    Self::EqFreq => format!("{number:.1}"),
                    Self::EqGain if number.abs() >= 10. => {
                        format!("{:+.1}", (number * 10.).trunc() / 10.)
                    }
                    Self::EqGain => format!("{number:+.2}"),
                    Self::EqQ => format!("{number:.1}"),
                    _ => bail!("unsupported numeric field"),
                }
            }
        };
        ensure!(
            self.decode(&token)
                .is_ok_and(|read| equivalent(&read, value)),
            "value cannot be represented exactly"
        );
        Ok(token)
    }
}

fn choice_label(codec: Codec, token: &str) -> String {
    if matches!(codec, Codec::HpfSlope) {
        return format!("{token} dB/oct");
    }
    (match token {
        "OFF" => "Off",
        "RD" => "Red",
        "GN" => "Green",
        "YE" => "Yellow",
        "BL" => "Blue",
        "MG" => "Magenta",
        "CY" => "Cyan",
        "WH" => "White",
        "OFFi" => "Off (inverted)",
        "RDi" => "Red (inverted)",
        "GNi" => "Green (inverted)",
        "YEi" => "Yellow (inverted)",
        "BLi" => "Blue (inverted)",
        "MGi" => "Magenta (inverted)",
        "CYi" => "Cyan (inverted)",
        "WHi" => "White (inverted)",
        "LCut" => "Low cut",
        "LShv" => "Low shelf",
        "HShv" => "High shelf",
        "HCut" => "High cut",
        _ => token,
    })
    .to_owned()
}

fn decimal(token: &str) -> Result<f64> {
    let body = token.strip_prefix(['+', '-']).unwrap_or(token);
    ensure!(
        token.len() <= 24
            && !body.is_empty()
            && body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && body.bytes().filter(|b| *b == b'.').count() <= 1
            && body.bytes().any(|b| b.is_ascii_digit()),
        "expected a decimal value"
    );
    let number = token.parse::<f64>().context("invalid decimal value")?;
    ensure!(number.is_finite(), "non-finite value");
    Ok(number)
}

fn decode_eq_freq(token: &str) -> Result<f64> {
    if let Some((whole, fraction)) = token.split_once('k') {
        ensure!(
            (1..=2).contains(&whole.len())
                && whole.bytes().all(|b| b.is_ascii_digit())
                && fraction.len() == 2
                && fraction.bytes().all(|b| b.is_ascii_digit()),
            "expected kHz with two decimal digits"
        );
        let whole = whole.parse::<f64>()?;
        let fraction = fraction.parse::<f64>()?;
        Ok(whole * 1000. + fraction * 10.)
    } else {
        decimal(token)
    }
}

fn decode_eq_gain(token: &str) -> Result<f64> {
    let number = decimal(token)?;
    let decimals = token
        .split_once('.')
        .map(|(_, fraction)| fraction.len())
        .unwrap_or(0);
    if number.abs() >= 10. && decimals == 1 {
        Ok((number / 0.25).round() * 0.25)
    } else {
        Ok(number)
    }
}

fn equivalent(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-7,
        _ => false,
    }
}

struct Layout {
    key: String,
    columns: Vec<Column>,
    reason: &'static str,
}

struct Column {
    index: usize,
    id: String,
    label: &'static str,
    codec: Codec,
}

fn column(index: usize, id: &str, label: &'static str, codec: Codec) -> Column {
    Column {
        index,
        id: id.into(),
        label,
        codec,
    }
}

fn layout(path: &str, count: usize) -> Layout {
    let mut row = Layout {
        key: String::new(),
        columns: Vec::new(),
        reason: "Unknown node kept without conversion",
    };
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let (head, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
    let (family, suffix): (&str, &str) = match head {
        "ch" | "auxin" | "fxrtn" | "bus" | "mtx" => {
            let (index, suffix) = rest.split_once('/').unwrap_or((rest, ""));
            let max = match head {
                "ch" => 32,
                "auxin" | "fxrtn" => 8,
                "bus" => 16,
                _ => 6,
            };
            if index.len() != 2
                || !index.bytes().all(|b| b.is_ascii_digit())
                || !index
                    .parse::<u32>()
                    .is_ok_and(|n| (1..=max).contains(&n))
            {
                return row;
            }
            row.key = format!("{head}/{index}");
            (head, suffix)
        }
        "main" => {
            let (index, suffix) = rest.split_once('/').unwrap_or((rest, ""));
            let family = match index {
                "st" => "main_st",
                "m" => "main_m",
                _ => return row,
            };
            row.key = format!("main/{index}");
            (family, suffix)
        }
        "dca" => {
            let (index, suffix) = rest.split_once('/').unwrap_or((rest, ""));
            if index.len() != 1
                || !index
                    .parse::<u32>()
                    .is_ok_and(|n| (1..=8).contains(&n))
            {
                return row;
            }
            row.key = format!("dca/{index}");
            ("dca", suffix)
        }
        "headamp" => {
            let (index, suffix) = rest.split_once('/').unwrap_or((rest, ""));
            if index.len() != 3
                || !index.bytes().all(|b| b.is_ascii_digit())
                || !index
                    .parse::<u32>()
                    .is_ok_and(|n| n <= 127)
            {
                return row;
            }
            row.key = format!("headamp/{index}");
            ("headamp", suffix)
        }
        "fx" => {
            row.reason = "FX algorithms and parameters preserved without conversion";
            return row;
        }
        "config" => {
            row.reason = "Mixer configuration preserved without conversion";
            return row;
        }
        "outputs" => {
            row.reason = "Output routing preserved without conversion";
            return row;
        }
        _ => return row,
    };

    if suffix == "config" {
        match (family, count) {
            ("ch" | "auxin", 4) => {
                row.columns = vec![
                    column(0, "name", "Name", Codec::Name),
                    column(1, "icon", "Icon", Codec::Icon),
                    column(2, "color", "Color", Codec::Color),
                ];
                row.reason = "Input source selector preserved without conversion";
            }
            ("fxrtn" | "bus" | "mtx" | "main_st" | "main_m" | "dca", 3) => {
                row.columns = vec![
                    column(0, "name", "Name", Codec::Name),
                    column(1, "icon", "Icon", Codec::Icon),
                    column(2, "color", "Color", Codec::Color),
                ];
                row.reason = "";
            }
            _ => {}
        }
    } else if family == "headamp" && suffix.is_empty() && count == 2 {
        row.columns = vec![
            column(0, "gain", "Input gain", Codec::Gain),
            column(1, "phantom", "Phantom power (+48 V)", Codec::OnOff),
        ];
        row.reason = "";
    } else if family == "dca" && suffix.is_empty() && count == 2 {
        row.columns = vec![
            column(0, "mute", "Mute", Codec::Mute),
            column(1, "fader", "Fader", Codec::Level),
        ];
        row.reason = "";
    } else if suffix == "preamp" && family == "ch" && count == 5 {
        row.columns = vec![
            column(0, "trim", "Trim", Codec::Trim),
            column(1, "polarity", "Invert polarity", Codec::OnOff),
            column(2, "hpf_on", "High-pass filter", Codec::OnOff),
            column(3, "hpf_slope", "High-pass slope", Codec::HpfSlope),
            column(4, "hpf_freq", "High-pass frequency", Codec::Hz400),
        ];
        row.reason = "";
    } else if suffix == "preamp" && family == "auxin" && count == 2 {
        row.columns = vec![
            column(0, "trim", "Trim", Codec::Trim),
            column(1, "polarity", "Invert polarity", Codec::OnOff),
        ];
        row.reason = "";
    } else if suffix == "delay" && family == "ch" && count == 2 {
        row.columns = vec![
            column(0, "delay_on", "Delay", Codec::OnOff),
            column(1, "delay_time", "Delay time", Codec::DelayMs),
        ];
        row.reason = "";
    } else if suffix == "mix" {
        match (family, count) {
            ("ch" | "auxin" | "fxrtn" | "bus", 6) => {
                row.columns = vec![
                    column(0, "mute", "Mute", Codec::Mute),
                    column(1, "fader", "Fader", Codec::Level),
                    column(2, "lr_assign", "Assign to Main LR", Codec::OnOff),
                    column(3, "pan", "Pan", Codec::Pan),
                    column(4, "mono_assign", "Assign to Mono", Codec::OnOff),
                    column(5, "mono_level", "Mono level", Codec::Level),
                ];
                row.reason = "";
            }
            ("mtx", 2) => {
                row.columns = vec![
                    column(0, "mute", "Mute", Codec::Mute),
                    column(1, "fader", "Fader", Codec::Level),
                ];
                row.reason = "";
            }
            ("main_st", 3) => {
                row.columns = vec![
                    column(0, "mute", "Mute", Codec::Mute),
                    column(1, "fader", "Fader", Codec::Level),
                    column(2, "balance", "Stereo balance", Codec::Pan),
                ];
                row.reason = "";
            }
            ("main_m", 2) => {
                row.columns = vec![
                    column(0, "mute", "Mute", Codec::Mute),
                    column(1, "fader", "Fader", Codec::Level),
                ];
                row.reason = "";
            }
            _ => {}
        }
    } else if let Some(send) = suffix.strip_prefix("mix/") {
        let matrix = matches!(family, "bus" | "mtx" | "main_st" | "main_m");
        if send.len() == 2
            && send.bytes().all(|b| b.is_ascii_digit())
            && send
                .parse::<u32>()
                .is_ok_and(|n| (1..=16).contains(&n))
            && matches!(count, 2 | 5)
        {
            row.columns = vec![
                column(0, &format!("send{send}_on"), "Send enabled", Codec::OnOff),
                column(1, &format!("send{send}_level"), "Send level", Codec::Level),
            ];
            if count == 5 {
                row.columns.push(column(
                    2,
                    &format!("send{send}_pan"),
                    "Send pan",
                    Codec::Pan,
                ));
                row.columns.push(column(
                    3,
                    &format!("send{send}_tap"),
                    "Send tap",
                    Codec::Tap { matrix },
                ));
                row.reason = "Send subgroup assignment preserved without conversion";
            } else {
                row.reason = "";
            }
        }
    } else if suffix == "eq" && count == 1 && family != "dca" {
        row.columns = vec![column(0, "eq_on", "EQ enabled", Codec::OnOff)];
        row.reason = "";
    } else if let Some(band) = suffix.strip_prefix("eq/") {
        let max_band = if matches!(family, "ch" | "auxin" | "fxrtn") {
            4
        } else {
            6
        };
        if band.len() == 1
            && band
                .parse::<u32>()
                .is_ok_and(|n| (1..=max_band).contains(&n))
            && count == 4
            && family != "dca"
        {
            let eq_type = if matches!(family, "mtx" | "main_st" | "main_m") {
                Codec::EqType6
            } else {
                Codec::EqType4
            };
            row.columns = vec![
                column(0, &format!("eq{band}_type"), "EQ type", eq_type),
                column(1, &format!("eq{band}_freq"), "EQ frequency", Codec::EqFreq),
                column(2, &format!("eq{band}_gain"), "EQ gain", Codec::EqGain),
                column(3, &format!("eq{band}_q"), "EQ Q", Codec::EqQ),
            ];
            row.reason = "";
        }
    }
    if row.columns.is_empty() {
        row.reason = match suffix.split('/').next().unwrap_or("") {
            "gate" => "Gate preserved without conversion",
            "dyn" => "Dynamics preserved without conversion",
            "insert" => "Insert preserved without conversion",
            "grp" => "Group assignments preserved without conversion",
            "automix" => "Automix preserved without conversion",
            "preamp" => "Preamplifier fields preserved without conversion",
            "delay" => "Delay fields preserved without conversion",
            "mix" => "Mix fields preserved without conversion",
            "eq" => "EQ fields preserved without conversion",
            "config" => "Mixer configuration preserved without conversion",
            _ => "Node fields preserved without conversion",
        };
    }
    row
}

fn tokens(row: &str) -> Result<Vec<Range<usize>>> {
    let bytes = row.as_bytes();
    let mut i = 0;
    let mut ranges = Vec::new();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            ensure!(i < bytes.len(), "unterminated quoted field");
            i += 1;
            ensure!(
                i == bytes.len() || bytes[i].is_ascii_whitespace(),
                "invalid text following quoted field"
            );
        } else {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                ensure!(bytes[i] != b'"', "unexpected quote");
                i += 1;
            }
        }
        ensure!(
            i - start <= MAX_TOKEN_BYTES && ranges.len() <= MAX_ARGUMENTS,
            "record exceeds parser limits"
        );
        ranges.push(start..i);
    }
    Ok(ranges)
}

fn is_xair_path(path: &str) -> bool {
    path.starts_with("/rtn/")
        || path.starts_with("/fxsend/")
        || path.starts_with("/routing/")
        || path == "/lr"
        || path.starts_with("/lr/")
        || (path.starts_with("/headamp/")
            && path
                .strip_prefix("/headamp/")
                .is_some_and(|id| id.len() == 2 && id.bytes().all(|b| b.is_ascii_digit())))
}

fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES
        && path.starts_with('/')
        && path[1..].split('/').all(|part| {
            !part.is_empty()
                && part.as_bytes()[0].is_ascii_alphanumeric()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

impl<'a> SceneFile<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_FILE_BYTES,
            "scene must be 1 byte to 1 MiB"
        );
        let text = std::str::from_utf8(bytes).context("Unsupported scene encoding. Use UTF-8.")?;
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut document = Self {
            text,
            line_count: 0,
            fields: Vec::new(),
            omissions: Vec::new(),
        };
        let mut records = HashSet::new();
        let mut header = false;
        let mut offset = text.len() - body.len();
        for (i, line) in body.split_inclusive('\n').enumerate() {
            ensure!(
                i < MAX_LINES && line.len() <= MAX_LINE_BYTES,
                "scene exceeds line limits"
            );
            document.line_count += 1;
            let row = line
                .strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line);
            ensure!(
                !row.chars().any(|c| c.is_control() && c != '\t'),
                "invalid control character on line {}",
                i + 1
            );
            let content = row.trim_start();
            if !header {
                ensure!(
                    !content.is_empty(),
                    "scene needs a #4.0# header on line 1"
                );
                let columns = tokens(row)?;
                ensure!(
                    columns.len() >= 5
                        && &row[columns[0].clone()] == "#4.0#"
                        && row[columns[3].clone()].starts_with('%')
                        && &row[columns[4].clone()] == "1",
                    "Only X32 scene files (#4.0# \"name\" \"note\" %safes 1) are supported"
                );
                header = true;
            } else if !content.is_empty() && !content.starts_with('#') && !content.starts_with("//") {
                let columns = tokens(row)?;
                if !columns.is_empty() {
                    let path = &row[columns[0].clone()];
                    ensure!(
                        !is_xair_path(path),
                        "This is an X AIR scene file, not an X32 scene file"
                    );
                }
                document.parse_row(row, offset, &mut records)?;
            }
            offset += line.len();
        }
        ensure!(header, "scene needs a #4.0# header on line 1");
        ensure!(
            !document.fields.is_empty() || !document.omissions.is_empty(),
            "no scene records"
        );
        Ok(document)
    }

    fn parse_row(
        &mut self,
        row: &'a str,
        offset: usize,
        records: &mut HashSet<&'a str>,
    ) -> Result<()> {
        let columns = tokens(row)?;
        ensure!(columns.len() >= 2, "expected an address and at least one value");
        let path = &row[columns[0].clone()];
        ensure!(valid_path(path), "invalid record address");
        ensure!(records.insert(path), "duplicate record address");
        let arguments = &columns[1..];
        let Layout {
            key,
            columns: field_layouts,
            reason,
        } = layout(path, arguments.len());
        let line = self.line_count;
        let mut used = vec![false; arguments.len()];
        for column in field_layouts {
            let token = &row[arguments[column.index].clone()];
            used[column.index] = true;
            let value = column
                .codec
                .decode(token)
                .and_then(|value| {
                    let check = column.codec.encode(&value)?;
                    let again = column.codec.decode(&check)?;
                    ensure!(equivalent(&value, &again), "value cannot be represented exactly");
                    Ok(value)
                });
            match value {
                Ok(value) => {
                    ensure!(
                        self.fields.len() < MAX_FIELDS,
                        "too many editable fields"
                    );
                    self.fields.push(Field {
                        line,
                        path,
                        range: (offset + arguments[column.index].start)
                            ..(offset + arguments[column.index].end),
                        key: key.clone(),
                        id: column.id,
                        label: column.label.into(),
                        codec: column.codec,
                        value,
                    });
                }
                Err(error) => self.omissions.push(json!({
                    "line": line,
                    "path": path,
                    "reason": format!("{} preserved without conversion ({error:#})", column.label),
                    "count": 1,
                })),
            }
        }
        let omitted = used.iter().filter(|used| !**used).count();
        if omitted > 0 {
            self.omissions.push(json!({
                "line": line,
                "path": path,
                "reason": reason,
                "count": omitted,
            }));
        }
        Ok(())
    }

    fn replacements(&self, edits: &Value) -> Result<BTreeMap<usize, String>> {
        let edits = edits.as_array().context("scene edits must be a list")?;
        ensure!(edits.len() <= self.fields.len(), "too many edits for this scene");
        let index: HashMap<_, _> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, field)| ((field.key.as_str(), field.id.as_str()), i))
            .collect();
        ensure!(index.len() == self.fields.len(), "ambiguous field identifiers");
        let mut seen = HashSet::new();
        let mut replacements = BTreeMap::new();
        for (i, edit) in edits.iter().enumerate() {
            let edit = edit.as_object().context("each scene edit must be an object")?;
            ensure!(
                edit.keys()
                    .all(|key| matches!(key.as_str(), "key" | "id" | "from" | "value")),
                "unknown edit attribute"
            );
            let key = edit.get("key").and_then(Value::as_str).context("missing strip key")?;
            let id = edit.get("id").and_then(Value::as_str).context("missing field id")?;
            let position = *index.get(&(key, id)).with_context(|| {
                format!("edit {} targets an unknown or unrepresented field", i + 1)
            })?;
            ensure!(seen.insert(position), "duplicate edit to {key} {id}");
            let field = &self.fields[position];
            if let Some(from) = edit.get("from") {
                ensure!(equivalent(from, &field.value), "stale value for {key} {id}");
            }
            let value = edit.get("value").context("missing edit value")?;
            if !equivalent(value, &field.value) {
                let token = field
                    .codec
                    .encode(value)
                    .map_err(|error| anyhow::anyhow!("{key} {id}: {error}"))?;
                ensure!(token.len() <= MAX_TOKEN_BYTES, "edited token exceeds parser limits");
                replacements.insert(position, token);
            }
        }
        Ok(replacements)
    }

    fn render(&self, edits: &Value) -> Result<String> {
        let replacements = self.replacements(edits)?;
        let mut output = String::with_capacity(self.text.len());
        let mut cursor = 0;
        for (&index, token) in &replacements {
            let range = &self.fields[index].range;
            output.push_str(
                self.text
                    .get(cursor..range.start)
                    .context("overlapping or unordered scene fields")?,
            );
            output.push_str(token);
            cursor = range.end;
        }
        output.push_str(self.text.get(cursor..).context("invalid scene field range")?);
        ensure!(
            output.len() <= MAX_FILE_BYTES
                && output.split_inclusive('\n').all(|line| line.len() <= MAX_LINE_BYTES),
            "edited document exceeds scene limits"
        );
        Ok(output)
    }

    fn report(&self, edits: &Value) -> Result<Value> {
        let text = self.render(edits)?;
        let edited;
        let selected = if text == self.text {
            self
        } else {
            edited = SceneFile::parse(text.as_bytes())?;
            ensure!(
                edited.fields.len() == self.fields.len(),
                "edit changed the scene structure"
            );
            &edited
        };
        let mut changes = Vec::new();
        let mut fields = Vec::with_capacity(selected.fields.len());
        for (field, original) in selected.fields.iter().zip(&self.fields) {
            ensure!(
                field.key == original.key && field.id == original.id,
                "edit changed the target field"
            );
            if !equivalent(&field.value, &original.value) {
                changes.push(json!({
                    "key": field.key,
                    "id": field.id,
                    "line": field.line,
                    "path": field.path,
                    "from": original.value,
                    "to": field.value,
                }));
            }
            let mut descriptor = json!({
                "key": field.key,
                "id": field.id,
                "value": field.value,
                "label": field.label,
                "line": field.line,
                "path": field.path,
            });
            field.codec.describe(&mut descriptor);
            fields.push(descriptor);
        }
        Ok(json!({
            "provider": "x32",
            "format": FORMAT,
            "line_count": selected.line_count,
            "field_count": fields.len(),
            "change_count": changes.len(),
            "omissions": selected.omissions,
            "fields": fields,
            "changes": changes,
            "text": text,
        }))
    }
}

impl crate::X32Driver {
    /// Current-mix text capture needs a live session; the scene document
    /// codec itself stays offline and pure.
    pub fn can_capture_scene_file(&self) -> bool {
        self.session().is_ok()
    }
}
