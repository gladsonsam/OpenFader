//! XR18 1.20 Csolo. Keep normalized scene and OSC values stable. Each
//! physical detent carries its display label, including the nonlinear level.
use super::*;
use std::sync::LazyLock;

pub(super) const ADDRS: [&str; 10] = [
    "/config/solo/level",
    "/config/solo/source",
    "/config/solo/sourcetrim",
    "/config/solo/chmode",
    "/config/solo/busmode",
    "/config/solo/dim",
    "/config/solo/mono",
    "/config/solo/mute",
    "/config/solo/dimpfl",
    "/config/solo/dimatt",
];
pub(super) const IDS: [&str; 10] = [
    "level",
    "source",
    "trim",
    "channel_mode",
    "bus_mode",
    "dim",
    "mono",
    "mute",
    "dim_pfl",
    "dim_gain",
];
pub const SOURCE: &str = IDS[SOURCE_INDEX];
pub(super) const SOURCE_INDEX: usize = 1;
pub(super) const AUX: f32 = 4.;
pub(super) const USB: f32 = 5.;
pub(super) const LABELS: [&str; 10] = [
    "Monitor level",
    "Monitor source",
    "Source trim",
    "Channel solo",
    "Bus solo",
    "Dim",
    "Mono",
    "Mute",
    "Dim on PFL",
    "Dim gain",
];
fn intervals(i: usize) -> Option<usize> {
    match i {
        0 => Some(mix_copy::SEND_INTERVALS as usize),
        2 => Some(72),
        9 => Some(40),
        _ => None,
    }
}

fn names(i: usize) -> &'static [&'static str] {
    match i {
        1 => &[
            "Off",
            "LR",
            "LR pre fader",
            "LR post fader",
            "Aux",
            "USB 17/18",
            "Bus 1",
            "Bus 2",
            "Bus 3",
            "Bus 4",
            "Bus 5",
            "Bus 6",
            "Bus 1/2",
            "Bus 3/4",
            "Bus 5/6",
        ],
        3 | 4 => &["Pre fader", "Post fader"],
        5..=8 => &["Off", "On"],
        _ => &[],
    }
}

pub(super) fn range(i: usize) -> Option<DestinationRange> {
    Some(DestinationRange {
        min: 0.,
        max: 1.,
        unit: "normalized".into(),
        decimals: 5,
        step: Some(1. / intervals(i)? as f32),
    })
}

fn label(i: usize, position: usize, wire: f32) -> String {
    let db = match i {
        0 if position == 0 => return "−∞ dB".into(),
        0 => mix::wire_to_send_db(wire).expect("normalized Csolo level"),
        2 => position as f32 * 0.5 - 18.,
        9 => position as f32 - 40.,
        _ => unreachable!(),
    };
    // /node presents a quarter-dB level as one decimal, rounded away
    // from zero (for example 119/160 reads -0.3). Keep its exact OSC code.
    let rounded = (db * 10.).round() / 10.;
    if i == 9 {
        format!("{rounded:.0} dB")
    } else if rounded > 0. {
        format!("+{rounded:.1} dB")
    } else {
        format!("{rounded:.1} dB")
    }
}

pub(super) static CHOICES: LazyLock<[Vec<DestinationChoice>; 10]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        if let Some(n) = intervals(i) {
            return (0..=n)
                .map(|position| {
                    let value = position as f32 / n as f32;
                    DestinationChoice {
                        value,
                        label: label(i, position, value),
                    }
                })
                .collect();
        }
        names(i)
            .iter()
            .enumerate()
            .map(|(v, label)| DestinationChoice {
                value: v as f32,
                label: (*label).into(),
            })
            .collect()
    })
});

fn detent(index: usize, value: f32) -> Option<f32> {
    let n = intervals(index)? as f32;
    let position = value * n;
    ((0.0..=1.0).contains(&value) && (position - position.round()).abs() < 0.0001)
        .then(|| position.round() / n)
}

fn decode(index: usize, arg: &OscType) -> Option<f32> {
    match arg {
        OscType::Int(i) if *i >= 0 && (*i as usize) < names(index).len() => Some(*i as f32),
        OscType::Float(value) => detent(index, *value),
        _ => None,
    }
}

pub(super) fn encode(index: usize, value: f32) -> Option<OscType> {
    if intervals(index).is_some() {
        return detent(index, value)
            .filter(|v| *v == value)
            .map(OscType::Float);
    }
    (value >= 0.0 && value.fract() == 0.0 && (value as usize) < names(index).len())
        .then_some(OscType::Int(value as i32))
}

pub(super) fn leaf(i: usize, msg: &OscMessage) -> Option<f32> {
    let [arg] = msg.args.as_slice() else {
        return None;
    };
    if msg.addr != ADDRS[i] {
        return None;
    }
    decode(i, arg)
}

pub(super) fn bank(msg: &OscMessage) -> Option<[f32; 10]> {
    if msg.addr != PARENT || msg.args.len() != IDS.len() {
        return None;
    }
    let mut values = [0.; 10];
    // Csolo places dimatt before its four booleans. The established
    // snapshot and control order keeps dim_gain last.
    for (arg, i) in msg.args.iter().zip([0, 1, 2, 3, 4, 9, 5, 6, 7, 8]) {
        values[i] = decode(i, arg)?;
    }
    Some(values)
}
