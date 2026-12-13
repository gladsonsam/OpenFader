//! XR18 bus/main insert selection and main stereo balance.
use super::cell_blocks::{choices, BlockSpec, Row};
use super::*;
use openfader_core::destinations::DestinationRange;

pub(super) static SPEC: BlockSpec = BlockSpec {
    cells: 3,
    targets,
    fields,
    address,
    field_id,
    decode,
    encode,
    row,
    noun: "Output control",
    unknown: "output control",
    output: true,
};

fn fields(root: &str) -> usize {
    if root == "/lr" {
        3
    } else {
        2
    }
}
fn targets() -> Vec<(String, String, String)> {
    let mut rows = (1..=6)
        .map(|n| {
            (
                format!("bus/{n:02}"),
                format!("Bus {n}"),
                format!("/bus/{n}"),
            )
        })
        .collect::<Vec<_>>();
    rows.push(("main".into(), "Main LR".into(), "/lr".into()));
    rows.extend((1..=16).map(|n| {
        (
            format!("ch/{n:02}"),
            format!("Channel {n}"),
            format!("/ch/{n:02}"),
        )
    }));
    rows
}
fn address(root: &str, index: usize) -> String {
    match index {
        0 => format!("{root}/insert/on"),
        1 => format!("{root}/insert/sel"),
        _ => format!("{root}/mix/pan"),
    }
}
fn field_id(index: usize) -> String {
    ["insert_on", "insert_sel", "balance"][index].into()
}
fn decode(root: &str, index: usize, msg: &OscMessage) -> Option<f32> {
    match (index, msg.args.as_slice()) {
        (0, [OscType::Int(i @ 0..=1)]) => Some(*i as f32),
        (1, [OscType::Int(i)]) if *i >= 0 && *i <= if root == "/lr" { 4 } else { 8 } => {
            Some(*i as f32)
        }
        (2, [OscType::Float(v)]) if v.is_finite() && (0.0..=1.0).contains(v) => {
            Some((v * 100.0).round() * 2.0 - 100.0)
        }
        _ => None,
    }
}
fn encode(root: &str, index: usize, value: f32) -> anyhow::Result<OscType> {
    Ok(match index {
        0 => {
            anyhow::ensure!(
                value.is_finite() && value.fract() == 0.0 && (0.0..=1.0).contains(&value),
                "Invalid insert state"
            );
            OscType::Int(value as i32)
        }
        1 => {
            let max = if root == "/lr" { 4.0 } else { 8.0 };
            anyhow::ensure!(
                value.is_finite() && value.fract() == 0.0 && (0.0..=max).contains(&value),
                "Invalid insert source"
            );
            OscType::Int(value as i32)
        }
        _ => {
            anyhow::ensure!(
                value.is_finite()
                    && (-100.0..=100.0).contains(&value)
                    && (value / 2.0 - (value / 2.0).round()).abs() < 1e-4,
                "Balance must use 2-unit steps"
            );
            OscType::Float((value + 100.0) / 200.0)
        }
    })
}
fn row(target: &str, root: &str, index: usize) -> Row {
    let channel = root.starts_with("/ch/");
    Row {
        preset: false,
        members: if channel {
            let n: u8 = target[3..].parse().unwrap();
            let first = if n.is_multiple_of(2) { n - 1 } else { n };
            vec![format!("ch/{first:02}"), format!("ch/{:02}", first + 1)]
        } else {
            vec![target.to_string()]
        },
        surface: if channel {
            "input_insert"
        } else {
            "output_controls"
        },
        description: if channel {
            "Changes this channel's insert."
        } else {
            "Changes processing for this mixer output."
        },
        label: ["Insert", "Insert source", "Stereo balance"][index].into(),
        choices: match index {
            0 => choices(&["Off", "On"]),
            1 if root == "/lr" => choices(&["Off", "FX 1", "FX 2", "FX 3", "FX 4"]),
            1 => choices(&[
                "Off", "FX 1 A", "FX 1 B", "FX 2 A", "FX 2 B", "FX 3 A", "FX 3 B", "FX 4 A",
                "FX 4 B",
            ]),
            _ => Vec::new(),
        },
        range: (index == 2).then(|| DestinationRange {
            min: -100.0,
            max: 100.0,
            unit: "".into(),
            decimals: 0,
            step: Some(2.0),
        }),
    }
}
