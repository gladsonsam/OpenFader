//! Stored selectors are independent of the active bank. Physical headamps
//! have their own keys even when several input strips share one preamp.
//! File spellings follow the X AIR Edit 1.8 Cchconfig and Coutputs tables.
use super::{
    processing::{Choice, Control, Format},
    Codec, Layout,
};
use crate::{headamp, input, output_routing, return_routing};
use anyhow::{ensure, Context, Result};
use openfader_core::{routing::OutputPlane, StripKind};
use std::sync::LazyLock;

fn choices(pairs: impl IntoIterator<Item = (String, String)>) -> Vec<Choice> {
    pairs
        .into_iter()
        .enumerate()
        .map(|(index, (token, label))| Choice {
            value: index as f64,
            token,
            label,
        })
        .collect()
}

fn usb_pair(pair: usize) -> (String, String) {
    let right = pair * 2;
    let left = right - 1;
    (
        format!("U{left:02}{right:02}"),
        format!("USB {left}/{right}"),
    )
}

static ANALOG: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    choices((0..=18).map(|index| {
        let token = match index {
            16 => "L".into(),
            17 => "R".into(),
            18 => "OFF".into(),
            _ => format!("In{:02}", index + 1),
        };
        (
            token,
            input::source_label(Some(crate::models::offline()), 0, index),
        )
    }))
});

static USB: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    choices((input::RTNSRC_MIN..=input::RTNSRC_MAX).map(|index| {
        (
            format!("U{:02}", index + 1),
            input::source_label(Some(crate::models::offline()), 1, index),
        )
    }))
});

static PAIRS: LazyLock<Vec<Choice>> =
    LazyLock::new(|| choices((1..=usize::from(return_routing::USB_PAIR_COUNT)).map(usb_pair)));

fn bank(local: &str) -> Vec<Choice> {
    choices([("OFF".into(), local.into()), ("ON".into(), "USB".into())])
}

static INPUT_BANK: LazyLock<Vec<Choice>> = LazyLock::new(|| bank("Analog"));
static AUX_BANK: LazyLock<Vec<Choice>> = LazyLock::new(|| bank("Aux 17/18"));
static FX_BANK: LazyLock<Vec<Choice>> = LazyLock::new(|| bank("FX return"));

fn field(row: &mut Layout, index: usize, id: &str, label: &'static str, format: Format) {
    row.columns.push((
        index,
        id.into(),
        Codec::Processing(Control { label, format }),
    ));
}

/// The X AIR Edit 1.8 routing presets use single-value USB selectors
/// and bank switches on inputs and Aux. Reuse the corresponding column
/// of the full scene record, with exactly its choice labels and bounds.
pub(super) fn projection(path: &str) -> Option<(&str, usize, &'static str)> {
    let (parent, leaf) = path.rsplit_once('/')?;
    let (root, block) = parent.rsplit_once('/')?;
    let id = match (root, block, leaf) {
        ("/rtn/aux", "config", "rtnsrc") => "return_usb",
        ("/rtn/aux", "preamp", "rtnsw") => "return_bank",
        (input, "config", "rtnsrc") if input.starts_with("/ch/") => "usb",
        (input, "preamp", "rtnsw") if input.starts_with("/ch/") => "bank",
        _ => return None,
    };
    // Only canonical full records in the fixed XR18 manifest qualify.
    Some((parent, super::manifest::width(parent)?, id))
}

pub(super) fn strip(row: &mut Layout, kind: StripKind, suffix: &str, count: usize) {
    use Format::Choice;
    use StripKind::{In, Ret};
    match (kind, suffix, count) {
        (In, "config", 4) => {
            field(row, 2, "analog", "Analog input", Choice(&ANALOG));
            field(row, 3, "usb", "USB return", Choice(&USB));
        }
        (Ret, "config", 3) => {
            field(row, 2, "return_usb", "USB return pair", Choice(&PAIRS));
        }
        (In, "preamp", 5) => {
            field(row, 1, "bank", "Input bank", Choice(&INPUT_BANK));
            // The renderer consumes byte ranges in document order. This
            // selector is between the existing trim and polarity fields.
            row.columns.sort_unstable_by_key(|(column, ..)| *column);
        }
        (Ret, "preamp", 2) => {
            let bank = if row.key == "aux" {
                &AUX_BANK
            } else if row.key.starts_with("fxret/") {
                &FX_BANK
            } else {
                return;
            };
            field(row, 1, "return_bank", "Return bank", Choice(bank));
        }
        _ => {}
    }
}

// Derive the wire index from the driver's ordered source groups. For example,
// a USB output has no USB return choices, even when the same tap is available.
fn sources(groups: &[(&str, &str, usize)]) -> Vec<Choice> {
    let mut pairs = Vec::new();
    for &(group, _, size) in groups {
        for n in 1..=size {
            let side = if n % 2 == 1 { 'L' } else { 'R' };
            pairs.push(match (group, size) {
                ("Ch", 16) => (format!("Ch{n:02}"), format!("Channel {n}")),
                ("Aux", 2) => (format!("Aux{side}"), format!("Aux {side}")),
                ("FxReturn", 8) => {
                    let fx = n.div_ceil(2);
                    (format!("Fx{fx}{side}"), format!("FX {fx} {side}"))
                }
                ("Bus", 6) => (format!("Bus{n}"), format!("Bus {n}")),
                ("FxSend", 4) => (format!("Send{n}"), format!("FX send {n}")),
                ("Main", 2) => (side.to_string(), format!("Main {side}")),
                ("USB", 18) => (format!("U{n:02}"), format!("USB {n}")),
                ("Main", 1) => ("LR".into(), "Main L/R".into()),
                ("Monitor", 1) => ("MON".into(), "Monitor L/R".into()),
                ("USBPair", 9) => usb_pair(n),
                _ => return Vec::new(),
            });
        }
    }
    choices(pairs)
}

static PLANES: LazyLock<Vec<(OutputPlane, Vec<Choice>)>> = LazyLock::new(|| {
    output_routing::family_planes()
        .into_iter()
        .map(|plane| {
            let options = sources(&plane.sources);
            (plane, options)
        })
        .collect()
});
static STEREO: LazyLock<Vec<Choice>> = LazyLock::new(|| sources(&output_routing::family_stereo_sources()));
static TAPS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    let tokens = [
        "AIN", "AIN+M", "IN", "IN+M", "PREEQ", "PREEQ+M", "POSTEQ", "POSTEQ+M", "PRE", "PRE+M",
        "POST",
    ];
    choices(
        tokens
            .into_iter()
            .zip(output_routing::TAP_LABELS)
            .map(|(token, label)| (token.into(), label.into())),
    )
});

fn slot(text: &str, last: u16) -> Result<u16> {
    let n = text.parse::<u16>().context("invalid slot identifier")?;
    ensure!(
        (1..=last).contains(&n) && text == format!("{n:02}"),
        "invalid slot identifier"
    );
    Ok(n)
}

pub(super) fn layout(family: &str, rest: &str, count: usize) -> Result<Layout> {
    let mut row = Layout {
        key: String::new(),
        columns: Vec::new(),
        reason: "Unrecognized output routing layout preserved",
    };
    if family == "headamp" {
        row.reason = "Unrecognized headamp layout preserved";
        // Cheadamp serializes 24 records with 144 or 64 half-dB intervals.
        // Only 01–18 have a physical input mapping on the XR18.
        let (id, leaf) = rest.split_once('/').unwrap_or((rest, ""));
        let n = slot(id, 24)?;
        let mic = n <= 16;
        if !leaf.is_empty() || count != 1 + usize::from(mic) {
            return Ok(row);
        }
        row.key = format!("headamp/{id}");
        let label = match n {
            1..=16 => "Mic gain",
            // Headamp 17 sets both aux sides. The mixer stores 18 as well,
            // but it has no function.
            17 => "Aux gain",
            18 => "Unused gain",
            _ => "File-only gain",
        };
        field(
            &mut row,
            0,
            "gain",
            label,
            Format::Number {
                min: headamp::GAIN_MIN_DB,
                max: if mic { headamp::GAIN_MAX_DB } else { 20. },
                step: 0.5,
                unit: "dB",
                digits: 1,
                signed: true,
            },
        );
        if mic {
            field(
                &mut row,
                1,
                "phantom",
                "Phantom power (+48 V)",
                Format::Toggle,
            );
        }
        return Ok(row);
    }

    let Some((family, slot_path)) = rest.split_once('/') else {
        return Ok(row);
    };
    let (id, leaf) = slot_path.split_once('/').unwrap_or((slot_path, ""));
    if family == "main" {
        let n = slot(id, 2)?;
        if leaf.is_empty() && count == 1 {
            row.key = if n == 1 {
                "physical/main"
            } else {
                "physical/phones"
            }
            .into();
            field(
                &mut row,
                0,
                "source",
                "Output source",
                Format::Choice(&STEREO),
            );
        }
    } else if let Some((plane, options)) = PLANES
        .iter()
        .find(|(plane, _)| plane.key.strip_prefix("physical/") == Some(family))
    {
        slot(id, plane.count)?;
        if leaf.is_empty() && count == 2 {
            row.key = format!("{}/{id}", plane.key);
            field(
                &mut row,
                0,
                "source",
                "Output source",
                Format::Choice(options),
            );
            field(&mut row, 1, "tap", "Tap position", Format::Choice(&TAPS));
        }
    }
    Ok(row)
}
