//! Offline, lossless XR18 X AIR Edit scene documents.
//!
//! A scene is a sequence of positional text records, not OSC arguments.
//! Offsets point into the original UTF-8 so even partially understood rows
//! retain their exact spacing, unknown fields and line endings. No session,
//! disk access, live parameter writes, or defaults for absent values here.
use crate::{eq, groups, input, look, mapping, metadata, mix, sync_decode, XAIR_TOPOLOGY};
use anyhow::{anyhow, bail, ensure, Context, Result};
use openfader_core::{strip_key_for_index, StripKind};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

pub mod channel;
mod config;
mod fx;
mod fx_links;
pub(super) mod manifest;
mod processing;
mod routing;
pub mod transfer;

// Parser resource limits, independent of mixer naming or storage limits.
pub const MAX_FILE_BYTES: usize = 1 << 20;
pub const FORMAT: &str = "xr18-scn";
pub const LABEL: &str = "XR18 X AIR Edit scene";
pub const EXTENSIONS: &[&str] = &["scn"];
const MAX_LINES: usize = 4096;
const MAX_LINE_BYTES: usize = 8192;
const MAX_TOKEN_BYTES: usize = 512;
const MAX_FIELDS: usize = 4096;
const MAX_PATH_BYTES: usize = 128;
const MAX_ARGUMENTS: usize = 256;

/// Inspect fields in file units. In particular, faders and send levels are
/// dB, with the driver's silence floor for -oo. Mute is true when mix is OFF.
pub fn inspect(bytes: &[u8]) -> Result<Value> {
    SceneFile::parse(bytes)?.report(&Value::Array(Vec::new()))
}

/// Preview a complete batch of edits to existing fields. Each edit is
/// {"key":"ch/01","id":"mute","value":true} with optional "from" guard.
/// On success, text is the proposed document and fields describe that text.
/// A malformed, duplicate, stale or unrepresented edit rejects the batch.
pub fn preview(bytes: &[u8], edits: &Value) -> Result<Value> {
    SceneFile::parse(bytes)?.report(edits)
}

/// Original text and the editable subset. Only the explicit report includes
/// the source document. Parse errors never include source values or names.
pub struct SceneFile<'a> {
    format: &'static str,
    text: &'a str,
    line_count: usize,
    fields: Vec<Field<'a>>,
    // Comparison-only descriptors never enter the editable token index.
    comparison_fields: Vec<Value>,
    omissions: Vec<Value>,
    reference: manifest::Comparison,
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

#[derive(Clone, Copy)]
enum Codec {
    Name,
    Color,
    Toggle,
    Mute,
    Level,
    Pan,
    Trim,
    ReturnTrim,
    HighPass,
    EqFrequency,
    EqGain,
    EqQ,
    EqType,
    Tap { bus: bool },
    Mask,
    Processing(processing::Control),
}

// Firmware order in eq.rs and mix.rs. Values are native enum indices.
const EQ_TYPES: &[(&str, &str)] = &[
    ("LCut", "Low cut"),
    ("LShv", "Low shelf"),
    ("PEQ", "PEQ"),
    ("VEQ", "VEQ"),
    ("HShv", "High shelf"),
    ("HCut", "High cut"),
];
const TAPS: &[(&str, &str)] = &[
    ("IN", "Input"),
    ("PREEQ", "Pre EQ"),
    ("POSTEQ", "Post EQ"),
    ("PRE", "Pre fader"),
    ("POST", "Post fader"),
    ("GRP", "Subgroup"),
];

const EQ_GAIN_STEP_DB: f64 = 0.25;

fn pan_step() -> f64 {
    f64::from(mix::PAN_MAX - mix::PAN_MIN) / f64::from(mix::PAN_INTERVALS)
}

impl Codec {
    fn options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::EqType => EQ_TYPES,
            Self::Tap { bus: true } => TAPS,
            Self::Tap { bus: false } => &TAPS[..mix::TAP_MAX as usize],
            _ => &[],
        }
    }

    // Scene precision is distinct from quantization on a connected mixer.
    fn bounds(self) -> Option<(f64, f64, f64, &'static str)> {
        let (min, max, step, unit) = match self {
            Self::Level => (mix::SEND_MIN_DB, mix::SEND_MAX_DB, 0.1, "dB"),
            Self::Pan => (mix::PAN_MIN, mix::PAN_MAX, pan_step(), "%"),
            Self::Trim => (input::RTNTRIM_MIN_DB, input::RTNTRIM_MAX_DB, 0.1, "dB"),
            Self::ReturnTrim => (
                input::RTNTRIM_MIN_DB,
                input::RTNTRIM_MAX_DB,
                f64::from(input::RETURN_TRIM_STEP_DB),
                "dB",
            ),
            Self::HighPass => (input::HPF_MIN_HZ, input::HPF_MAX_HZ, 1., "Hz"),
            Self::EqFrequency => (eq::EQ_FREQ_MIN_HZ, eq::EQ_FREQ_MAX_HZ, 0.1, "Hz"),
            Self::EqGain => (
                eq::EQ_GAIN_MIN_DB,
                eq::EQ_GAIN_MAX_DB,
                EQ_GAIN_STEP_DB,
                "dB",
            ),
            Self::EqQ => (eq::EQ_Q_MIN, eq::EQ_Q_MAX, 0.1, ""),
            Self::Mask => (0., groups::GROUP_MASK as f32, 1., "mask"),
            _ => return None,
        };
        // Every supported bound fits two decimal places. Widening the
        // driver's f32 directly would advertise Q 0.3000000119 instead of
        // its representable minimum of 0.3 and reject editing to that limit.
        let decimal = |v: f32| (f64::from(v) * 100.).round() / 100.;
        Some((decimal(min), decimal(max), step, unit))
    }

    fn describe(self, field: &mut Value) {
        if let Self::Processing(control) = self {
            return control.describe(field);
        }
        field["unit"] = json!("");
        if let Some((min, max, step, unit)) = self.bounds() {
            field["kind"] = json!("number");
            field["min"] = json!(min);
            field["max"] = json!(max);
            field["step"] = json!(step);
            field["unit"] = json!(unit);
            if matches!(self, Self::EqFrequency) {
                field["step_above"] = json!({"at": 1000, "step": 10});
            }
            if matches!(self, Self::Level) {
                field["silence"] = json!(mix::SEND_MIN_DB);
            }
        } else if matches!(self, Self::Name) {
            field["kind"] = json!("text");
            field["max_bytes"] = json!(look::NAME_BYTES);
        } else if matches!(self, Self::Toggle | Self::Mute) {
            field["kind"] = json!("bool");
        } else {
            field["kind"] = json!("choice");
            let choices: Vec<_> = if matches!(self, Self::Color) {
                metadata::XAIR_COLOR_SWATCHES
                    .iter()
                    .map(|swatch| json!({"value":swatch.value as i32, "label":swatch.label}))
                    .collect()
            } else {
                self.options()
                    .iter()
                    .enumerate()
                    .map(|(i, (_, label))| json!({"value":i, "label":label}))
                    .collect()
            };
            field["choices"] = Value::Array(choices);
        }
    }

    fn decode(self, token: &str) -> Result<Value> {
        let number = match self {
            Self::Processing(control) => return control.decode(token),
            Self::Name => {
                let text = token
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .context("expected a quoted name")?;
                ensure!(!text.contains('"'), "unsupported quoted name");
                return Ok(json!(text));
            }
            Self::Toggle | Self::Mute => {
                ensure!(matches!(token, "ON" | "OFF"), "expected ON or OFF");
                return Ok(json!((token == "ON") != matches!(self, Self::Mute)));
            }
            Self::Color => {
                let color = token.parse::<u8>().context("invalid color")?;
                ensure!(
                    metadata::XAIR_COLOR_SWATCHES
                        .iter()
                        .any(|s| s.value == f32::from(color)),
                    "unknown color"
                );
                return Ok(json!(color));
            }
            Self::EqType | Self::Tap { .. } => {
                let index = self
                    .options()
                    .iter()
                    .position(|(id, _)| *id == token)
                    .context("unsupported choice")?;
                return Ok(json!(index));
            }
            Self::Mask => {
                let bits = token.strip_prefix('%').context("invalid group mask")?;
                ensure!(
                    bits.len() == groups::DCA_GROUPS as usize
                        && bits.bytes().all(|b| matches!(b, b'0' | b'1')),
                    "invalid group mask"
                );
                return Ok(json!(u8::from_str_radix(bits, 2)?));
            }
            Self::Level if token == "-oo" => f64::from(mix::SEND_MIN_DB),
            // XR18 1.20 drops the hundredths digit from EQ gains at
            // |gain| >= 10 dB. Only recover a quarter step from the exact
            // signed one-decimal spelling measured against the gain leaf.
            Self::EqGain
                if matches!(
                    token.as_bytes(),
                    [b'+' | b'-', b'1', b'0'..=b'4', b'.', b'2' | b'7']
                ) =>
            {
                (decimal(token)? / EQ_GAIN_STEP_DB).round() * EQ_GAIN_STEP_DB
            }
            Self::EqFrequency if token.contains('k') => {
                let (khz, fraction) = token.split_once('k').context("expected kHz")?;
                ensure!(
                    (1..=2).contains(&khz.len())
                        && fraction.len() == 2
                        && khz
                            .bytes()
                            .chain(fraction.bytes())
                            .all(|b| b.is_ascii_digit()),
                    "expected kHz with two decimal digits"
                );
                f64::from(khz.parse::<u16>()?) * 1000. + f64::from(fraction.parse::<u16>()?) * 10.
            }
            _ => decimal(token)?,
        };
        let (min, max, _, _) = self.bounds().context("missing numeric bounds")?;
        ensure!(
            (min..=max).contains(&number),
            "value outside provider range"
        );
        Ok(json!(number))
    }

    fn encode(self, value: &Value) -> Result<String> {
        let token = match self {
            Self::Processing(control) => control.encode(value)?,
            Self::Name => {
                let name = value.as_str().context("expected text")?;
                look::validate_name(name)?;
                ensure!(
                    !name.contains(['"', '\\']),
                    "name contains a quote or backslash"
                );
                format!("\"{name}\"")
            }
            Self::Mute | Self::Toggle => {
                let on =
                    value.as_bool().context("expected a boolean")? != matches!(self, Self::Mute);
                if on {
                    "ON".into()
                } else {
                    "OFF".into()
                }
            }
            Self::Color | Self::EqType | Self::Tap { .. } => {
                let n = value.as_f64().context("expected a choice index")?;
                ensure!(
                    n.fract() == 0. && (0.0..=255.).contains(&n),
                    "invalid choice index"
                );
                if matches!(self, Self::Color) {
                    (n as u8).to_string()
                } else {
                    self.options()
                        .get(n as usize)
                        .context("invalid choice index")?
                        .0
                        .to_owned()
                }
            }
            _ => {
                let n = value.as_f64().context("expected a number")?;
                let (min, max, step, _) = self.bounds().context("missing numeric bounds")?;
                ensure!((min..=max).contains(&n), "value outside provider range");
                let step = if matches!(self, Self::EqFrequency) && n >= 1000. {
                    10.
                } else {
                    step
                };
                ensure!(
                    (n / step - (n / step).round()).abs() < 1e-7,
                    "value must use steps of {step}"
                );
                match self {
                    Self::Level if n == f64::from(mix::SEND_MIN_DB) => "-oo".into(),
                    Self::Level if n <= 0. => format!("{n:.1}"),
                    Self::ReturnTrim if (n * 10.).fract() != 0. => format!("{n:+.2}"),
                    Self::Trim | Self::ReturnTrim | Self::Level => format!("{n:+.1}"),
                    Self::Pan => format!("{n:+.0}"),
                    Self::HighPass => format!("{n:.0}"),
                    Self::Mask => format!("%{:04b}", n as u8),
                    Self::EqFrequency if n >= 1000. => {
                        format!("{}k{:02}", n as u32 / 1000, n as u32 % 1000 / 10)
                    }
                    Self::EqFrequency | Self::EqQ => format!("{n:.1}"),
                    Self::EqGain if n.abs() >= 10. => {
                        format!("{:+.1}", (n * 10.).trunc() / 10.)
                    }
                    Self::EqGain => format!("{n:+.2}"),
                    _ => bail!("unsupported numeric field"),
                }
            }
        };
        ensure!(
            equivalent(&self.decode(&token)?, value),
            "value cannot be represented exactly"
        );
        Ok(token)
    }
}

fn decimal(token: &str) -> Result<f64> {
    let body = token.strip_prefix(['+', '-']).unwrap_or(token);
    ensure!(
        token.len() <= 24
            && !body.is_empty()
            && body.bytes().all(|b| b.is_ascii_digit() || b == b'.'),
        "expected a decimal value"
    );
    let n = token.parse::<f64>().context("invalid decimal value")?;
    ensure!(n.is_finite(), "non-finite value");
    Ok(n)
}

fn equivalent(a: &Value, b: &Value) -> bool {
    a == b || (a.is_number() && b.is_number() && a.as_f64() == b.as_f64())
}

fn label(id: &str) -> Result<String> {
    if id.starts_with("send") {
        let (slot, leaf) = mapping::generic_send(id)?;
        let destination = if slot <= mix::AUX_SENDS {
            format!("Bus {slot}")
        } else {
            format!("FX {}", slot - mix::AUX_SENDS)
        };
        let field = if leaf == "grpon" {
            "subgroup membership"
        } else {
            leaf
        };
        return Ok(format!("{destination} send {field}"));
    }
    if id.starts_with("eq") && id != "eq_on" {
        let (band, leaf) = mapping::eq_leaf(id)?;
        let field = match leaf {
            "freq" => "frequency",
            "q" => "Q",
            _ => leaf,
        };
        return Ok(format!("EQ {band} {field}"));
    }
    Ok(match id {
        "name" => "Name",
        "color" => "Color",
        "mute" => "Mute",
        "fader" => "Fader",
        "pan" => "Pan",
        "lr_assign" => "Assign to Main LR",
        "eq_on" => "EQ enabled",
        "trim" | input::RETURN_TRIM_ID => "USB return trim",
        "hpf_on" => "High-pass filter enabled",
        "hpf_freq" => "High-pass frequency",
        "polarity" => "Invert polarity",
        "dca_mask" => "DCA group mask",
        "mute_group_mask" => "Mute group mask",
        _ => bail!("missing scene field label"),
    }
    .to_owned())
}

// Positional order follows sync_decode::expand and X AIR Edit XR18 scenes.
// Only the fields named here are available for offline editing.
struct Layout {
    key: String,
    columns: Vec<(usize, String, Codec)>,
    reason: &'static str,
}

fn layout(path: &str, count: usize) -> Result<Layout> {
    use Codec::*;
    use StripKind::{Bus, Dca, FxSnd, In, Ret};

    let mut row = Layout {
        key: String::new(),
        columns: Vec::new(),
        reason: "Unmapped record preserved verbatim",
    };
    let (family, rest) = path[1..].split_once('/').unwrap_or((&path[1..], ""));
    if family == "config" {
        if let Some(layout) =
            config::layout(rest, count).or_else(|| processing::layout("automix", None, rest, count))
        {
            return Ok(layout);
        }
    }
    let (index, suffix) = match family {
        "headamp" | "routing" => return routing::layout(family, rest, count),
        "lr" => (
            openfader_core::strip_index_for_key(&XAIR_TOPOLOGY, "main")
                .context("missing main strip")? as u16,
            rest,
        ),
        "ch" | "bus" | "rtn" | "fxsend" | "dca" => {
            let (n, leaf) = rest.split_once('/').unwrap_or((rest, ""));
            let root = format!("/{family}/{n}");
            let index = mapping::strip_of_root(&root).context("invalid XR18 strip identifier")?;
            ensure!(
                mapping::strip_root(index)?.1 == root,
                "non-canonical XR18 strip identifier"
            );
            (index, leaf)
        }
        _ => {
            row.reason = match family {
                "fx" => "FX algorithms and parameters preserved without conversion",
                "config" => "Mixer configuration preserved without conversion",
                _ => row.reason,
            };
            return Ok(row);
        }
    };
    let kind = mapping::strip_root(index)?.0;
    row.key = strip_key_for_index(&XAIR_TOPOLOGY, index as usize).context("unknown strip")?;
    if let Some(layout) = processing::layout(&row.key, Some(kind), suffix, count) {
        return Ok(layout);
    }
    let mut add = |column, id: &str, codec| -> Result<()> {
        ensure!(column < count, "missing field {id}");
        if matches!(codec, ReturnTrim) {
            ensure!(
                sync_decode::address(index, id).is_some(),
                "invalid return trim target"
            );
        } else if !matches!(codec, Mask) {
            mapping::check_scope(id, kind, index, true)?;
        }
        row.columns.push((column, id.to_owned(), codec));
        Ok(())
    };
    match suffix {
        "config" => {
            add(0, "name", Name)?;
            add(1, "color", Color)?;
            row.reason = "Source selectors preserved without changing routing";
        }
        "preamp" if kind == In => {
            add(0, "trim", Trim)?;
            add(2, "polarity", Toggle)?;
            add(3, "hpf_on", Toggle)?;
            add(4, "hpf_freq", HighPass)?;
            row.reason = "Input bank selector preserved without changing routing";
        }
        "preamp" if kind == Ret => {
            add(0, input::RETURN_TRIM_ID, ReturnTrim)?;
            row.reason = "Return source configuration preserved without conversion";
        }
        "mix" if kind != Dca => {
            add(0, "mute", Mute)?;
            add(1, "fader", Level)?;
            if matches!(kind, In | Ret | Bus) {
                add(2, "lr_assign", Toggle)?;
                add(3, "pan", Pan)?;
            } else if kind == StripKind::Main && count == 3 {
                // Main has a stereo balance instead of the LR assignment.
                row.columns.push((
                    2,
                    "balance".into(),
                    Processing(processing::Control {
                        label: "Stereo balance",
                        format: processing::Format::Number {
                            min: mix::PAN_MIN,
                            max: mix::PAN_MAX,
                            step: pan_step(),
                            unit: "%",
                            digits: 0,
                            signed: true,
                        },
                    }),
                ));
            }
            row.reason = "Additional mix fields outside the driver control set";
        }
        "" if kind == Dca => {
            add(0, "mute", Mute)?;
            add(1, "fader", Level)?;
        }
        "grp" if matches!(kind, In | Ret | Bus | FxSnd) => {
            // The file carries two complete bitmasks, not individual writes.
            add(0, "dca_mask", Mask)?;
            add(1, "mute_group_mask", Mask)?;
        }
        "eq" => {
            add(0, "eq_on", Toggle)?;
            row.reason = "Output EQ mode preserved without conversion";
        }
        s if s.starts_with("eq/") => {
            let band = s[3..].parse::<u8>().context("invalid EQ band")?;
            mapping::check_eq_band(kind, band)?;
            ensure!(s == format!("eq/{band}"), "non-canonical EQ band");
            for (i, (leaf, codec)) in [
                ("type", EqType),
                ("freq", EqFrequency),
                ("gain", EqGain),
                ("q", EqQ),
            ]
            .into_iter()
            .enumerate()
            {
                add(i, &format!("eq{band}_{leaf}"), codec)?;
            }
        }
        s if s.starts_with("mix/") => {
            let slot =
                mix::generic_send_slot(s[4..].parse::<u8>().context("invalid send identifier")?)?;
            ensure!(
                s == format!("mix/{slot:02}") && matches!(kind, In | Ret),
                "invalid XR18 send identifier"
            );
            let bus = slot <= mix::AUX_SENDS;
            row.reason = "Send fields outside the supported destination set";
            if !bus {
                row.reason = "FX sends do not support subgroup mode";
                if let Some(source) = mapping::fx_return_slot(index) {
                    if source == slot - mix::AUX_SENDS {
                        row.reason = "Self-return send preserved to prevent feedback";
                        return Ok(row);
                    }
                    if count != 3 {
                        row.reason = "Unrecognized FX return send layout preserved";
                        return Ok(row);
                    }
                }
            }
            for (i, (leaf, codec)) in [
                ("level", Level),
                ("grpon", Toggle),
                ("tap", Tap { bus }),
                ("pan", Pan),
            ]
            .into_iter()
            .enumerate()
            {
                let id = format!("send{slot}_{leaf}");
                if (bus || leaf != "grpon") && sync_decode::address(index, &id).is_some() {
                    add(i, &id, codec)?;
                }
            }
        }
        "" | "mix" | "grp" => bail!("invalid record for this strip family"),
        "geq" => row.reason = "Graphic EQ preserved without conversion",
        _ => {}
    }
    routing::strip(&mut row, kind, suffix, count);
    Ok(row)
}

// Return byte ranges rather than rebuilding or normalizing the document.
// Whitespace inside quoted names is data. No shell-style escaping is applied.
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

/// Live captures have a fixed manifest. Files supplied by the user may
/// contain additional rows and are still preserved by the offline parser.
pub(super) fn validate_record(row: &str, path: &str, fields: usize) -> Result<()> {
    ensure!(
        row.len() < MAX_LINE_BYTES && !row.contains(['\n', '\r', '\0']),
        "Invalid scene record"
    );
    let columns = tokens(row)?;
    ensure!(
        columns.len() == fields + 1
            && columns[0].start == 0
            && &row[columns[0].clone()] == path,
        "Scene path or field count changed"
    );
    Ok(())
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
        Self::parse_format(bytes, FORMAT)
    }

    fn parse_format(bytes: &'a [u8], format: &'static str) -> Result<Self> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_FILE_BYTES,
            "scene must be 1 byte to 1 MiB"
        );
        let text = std::str::from_utf8(bytes).context("Unsupported scene encoding. Use UTF-8.")?;
        let mut document = Self {
            format,
            text,
            line_count: 0,
            fields: Vec::new(),
            comparison_fields: Vec::new(),
            omissions: Vec::new(),
            reference: manifest::Comparison::default(),
        };
        let mut records = HashSet::new();
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut fx_layouts = if format == FORMAT {
            fx::layouts(body)
        } else {
            HashMap::new()
        };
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
            if !content.is_empty() && !content.starts_with('#') && !content.starts_with("//") {
                document
                    .parse_row(row, offset, &mut records, &mut fx_layouts)
                    .map_err(|e| anyhow!("line {}: {e}", i + 1))?;
            }
            offset += line.len();
        }
        if format == channel::FORMAT {
            ensure!(
                records.len() == 2 && !document.fields.is_empty(),
                channel::UNSUPPORTED
            );
            return Ok(document);
        }
        ensure!(
            !document.fields.is_empty(),
            "no supported XR18 scene fields"
        );
        // Even an opaque token in either spelling makes the target
        // ambiguous. Reject both orders before offering any edits.
        ensure!(
            records
                .iter()
                .filter_map(|path| routing::projection(path))
                .all(|(parent, _, _)| !records.contains(parent)),
            "duplicate routing selector in partial and full records"
        );
        document.reference.finish(&records);
        Ok(document)
    }

    fn parse_row(
        &mut self,
        row: &'a str,
        offset: usize,
        records: &mut HashSet<&'a str>,
        fx_layouts: &mut HashMap<(&'a str, usize), Layout>,
    ) -> Result<()> {
        let columns = tokens(row)?;
        ensure!(
            columns.len() >= 2,
            "expected an address and at least one value"
        );
        let path = &row[columns[0].clone()];
        ensure!(valid_path(path), "invalid record address");
        ensure!(records.insert(path), "duplicate record address");
        let arguments = &columns[1..];
        let extra = (self.format == FORMAT)
            .then(|| self.reference.compare(path, arguments.len()))
            .flatten();
        let mut identity = None;
        let layout = if self.format == channel::FORMAT {
            channel::layout(
                path,
                arguments.len(),
                &row[arguments.last().context(channel::UNSUPPORTED)?.clone()],
                records,
            )?
        } else if let Some((parent, width, id)) =
            routing::projection(path).filter(|_| arguments.len() == 1)
        {
            let mut row = layout(parent, width)?;
            row.columns.retain(|(_, key, _)| key == id);
            ensure!(row.columns.len() == 1, "unknown routing selector");
            row.columns[0].0 = 0;
            row
        } else if let Some(reason) = extra {
            // Keep validating canonical XR18 strip and parameter identifiers
            // on additional paths. Never apply a known positional prefix to
            // a reordered, shorter or longer record.
            if manifest::width(path).is_none() {
                layout(path, arguments.len())?;
            }
            self.omissions.push(json!({
                "line": self.line_count, "path": path, "reason": reason, "count": arguments.len()
            }));
            return Ok(());
        } else if let Some(registered) = fx_layouts.remove(&(path, arguments.len())) {
            identity = fx::identity(
                &registered.key,
                path,
                self.line_count,
                &row[arguments[0].clone()],
            );
            registered
        } else {
            layout(path, arguments.len())?
        };
        ensure!(
            self.fields.len() + layout.columns.len() <= MAX_FIELDS,
            "too many editable fields"
        );
        let omitted = arguments.len() - layout.columns.len() - usize::from(identity.is_some());
        self.comparison_fields.extend(identity);
        if omitted > 0 {
            self.omissions.push(
                json!({"line":self.line_count,"path":path,"reason":layout.reason,"count":omitted}),
            );
        }
        for (index, id, codec) in layout.columns {
            let range = &arguments[index];
            let decoded = codec.decode(&row[range.clone()]);
            if decoded.is_err() && fx_links::cross(&layout.key, &id).is_some() {
                self.omissions
                    .push(json!({"line":self.line_count,"path":path,
                    "reason":"Unrecognized FX return send value preserved","count":1}));
                continue;
            }
            let label = if let Codec::Processing(control) = codec {
                if decoded.is_err() {
                    // A newer application may introduce a token or step we
                    // cannot emit. Do not normalize it or hide its neighbors.
                    self.omissions
                        .push(json!({"line":self.line_count,"path":path,
                        "reason":format!("{} has an unsupported value or step", control.label),
                        "count":1}));
                    continue;
                }
                control.label.to_owned()
            } else {
                label(&id)?
            };
            let value = decoded.with_context(|| format!("invalid {id}"))?;
            // A readable literal is not necessarily an editable value. Some
            // exports use finer precision than this file codec supports, or
            // round a quarter-dB return trim between physical steps. Preserve
            // those bytes without offering a setting we cannot restore.
            let invalid_trim =
                matches!(codec, Codec::ReturnTrim)
                    && input::return_trim_to_wire(
                        value.as_f64().context("invalid return trim")? as f32
                    )
                    .is_err();
            if invalid_trim || codec.encode(&value).is_err() {
                let reason = match codec {
                    Codec::Name => {
                        "Name exceeds the mixer limit or uses unsupported characters".to_owned()
                    }
                    Codec::Pan => "Pan is between native steps".to_owned(),
                    Codec::ReturnTrim => "Return trim is between native steps".to_owned(),
                    _ => format!("{label} has an unsupported value or step"),
                };
                self.omissions.push(json!({
                    "line":self.line_count, "path":path, "reason":reason, "count":1
                }));
                continue;
            }
            self.fields.push(Field {
                line: self.line_count,
                path,
                range: offset + range.start..offset + range.end,
                key: layout.key.clone(),
                label,
                id,
                codec,
                value,
            });
        }
        Ok(())
    }

    pub fn original_text(&self) -> &str {
        self.text
    }

    fn replacements(&self, edits: &Value) -> Result<BTreeMap<usize, String>> {
        let edits = edits.as_array().context("scene edits must be a list")?;
        ensure!(
            edits.len() <= self.fields.len(),
            "too many edits for this scene"
        );
        let index: HashMap<_, _> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| ((f.key.as_str(), f.id.as_str()), i))
            .collect();
        ensure!(
            index.len() == self.fields.len(),
            "ambiguous field identifiers"
        );
        let mut seen = HashSet::new();
        let mut replacements = BTreeMap::new();
        for (i, edit) in edits.iter().enumerate() {
            let edit = edit
                .as_object()
                .context("each scene edit must be an object")?;
            ensure!(
                edit.keys()
                    .all(|k| matches!(k.as_str(), "key" | "id" | "from" | "value")),
                "unknown edit attribute"
            );
            let key = edit
                .get("key")
                .and_then(Value::as_str)
                .context("missing strip key")?;
            let id = edit
                .get("id")
                .and_then(Value::as_str)
                .context("missing field id")?;
            ensure!(
                key.len() <= MAX_PATH_BYTES && id.len() <= MAX_PATH_BYTES,
                "oversized field identifier"
            );
            let pos = *index.get(&(key, id)).with_context(|| {
                format!("edit {} targets an unknown or unrepresented field", i + 1)
            })?;
            ensure!(seen.insert(pos), "duplicate edit to {key} {id}");
            let field = &self.fields[pos];
            if let Some(from) = edit.get("from") {
                ensure!(equivalent(from, &field.value), "stale value for {key} {id}");
            }
            let value = edit.get("value").context("missing edit value")?;
            if !equivalent(value, &field.value) {
                let token = field
                    .codec
                    .encode(value)
                    .map_err(|e| anyhow!("{key} {id}: {e}"))?;
                replacements.insert(pos, token);
            }
        }
        Ok(replacements)
    }

    /// Render only edited tokens. All other bytes remain the caller's source.
    pub fn render(&self, edits: &Value) -> Result<String> {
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
        output.push_str(&self.text[cursor..]);
        ensure!(
            output.len() <= MAX_FILE_BYTES
                && output
                    .split_inclusive('\n')
                    .all(|line| line.len() <= MAX_LINE_BYTES),
            "edited document exceeds scene limits"
        );
        if self.format == FORMAT {
            fx_links::validate(self, &replacements, &output)?;
        }
        Ok(output)
    }

    pub fn report(&self, edits: &Value) -> Result<Value> {
        let text = self.render(edits)?;
        // Decode the result, so the proposed values are exactly what the next
        // open of this document will see. An empty patch keeps the original.
        let edited;
        let selected = if text == self.text {
            self
        } else {
            edited = SceneFile::parse_format(text.as_bytes(), self.format)?;
            ensure!(
                edited.fields.len() == self.fields.len()
                    && edited.comparison_fields == self.comparison_fields
                    && edited.reference == self.reference,
                "edit changed the scene structure"
            );
            &edited
        };
        let mut changes = Vec::new();
        let mut fields = Vec::with_capacity(self.fields.len());
        let processor = if self.format == channel::FORMAT {
            self.fields.first().and_then(|row| channel::processor(row.path))
        } else {
            None
        };
        for (field, original) in selected.fields.iter().zip(&self.fields) {
            ensure!(
                field.key == original.key && field.id == original.id,
                "edit changed the target field"
            );
            if !equivalent(&field.value, &original.value) {
                changes.push(
                    json!({"key":field.key,"id":field.id,"line":field.line,"path":field.path,
                    "from":original.value,"to":field.value}),
                );
            }
            let mut descriptor = json!({"key":field.key,"id":field.id,"value":field.value,
                "label":field.label,"line":field.line,"path":field.path});
            if let Some((parent, _, _)) = routing::projection(field.path) {
                descriptor["comparison_path"] = json!(parent);
            }
            field.codec.describe(&mut descriptor);
            if let Some(name) = processor {
                descriptor["label"] = json!(channel::local_label(&field.label, name));
            }
            fields.push(descriptor);
        }
        let mut report = json!({"provider":"xair","format":self.format,"model":"XR18",
            "line_count":self.line_count,"field_count":fields.len(),"change_count":changes.len(),
            "omissions":self.omissions});
        if let Some(name) = processor {
            report["processor_label"] = json!(name);
        }
        if let Some(layout) = self.reference.report() {
            report["reference_layout"] = layout;
        }
        if !self.comparison_fields.is_empty() {
            report["comparison_fields"] = json!(self.comparison_fields);
        }
        report["transfer_slots"] = Value::Array(transfer::slots(selected));
        report["fields"] = Value::Array(fields);
        report["changes"] = Value::Array(changes);
        report["text"] = Value::String(text);
        Ok(report)
    }
}
