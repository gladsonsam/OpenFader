//! Positional config records. Solo puts dimatt before
//! the four switches. The live driver's polling order differs from the file.
use super::{
    processing::{Choice, Control, Format},
    Codec, Layout,
};
use std::sync::LazyLock;

fn options(pairs: &[(&str, &str)]) -> Vec<Choice> {
    pairs
        .iter()
        .enumerate()
        .map(|(i, &(token, label))| Choice {
            value: i as f64,
            token: token.into(),
            label: label.into(),
        })
        .collect()
}

static MODES: LazyLock<Vec<Choice>> =
    LazyLock::new(|| options(&[("PFL", "Pre fader"), ("AFL", "Post fader")]));
static SOURCES: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    options(&[
        ("OFF", "Off"),
        ("LR", "LR"),
        ("LRPFL", "LR pre fader"),
        ("LRAFL", "LR post fader"),
        ("AUX", "Aux"),
        ("U1718", "USB 17/18"),
        ("Bus1", "Bus 1"),
        ("Bus2", "Bus 2"),
        ("Bus3", "Bus 3"),
        ("Bus4", "Bus 4"),
        ("Bus5", "Bus 5"),
        ("Bus6", "Bus 6"),
        ("Bus12", "Bus 1/2"),
        ("Bus34", "Bus 3/4"),
        ("Bus56", "Bus 5/6"),
    ])
});

pub(super) fn layout(path: &str, count: usize) -> Option<Layout> {
    use Format::{Choice, Level, Number, Toggle};
    let key = match (path, count) {
        ("chlink", 8) | ("buslink", 3) | ("linkcfg", 4) => "links",
        ("mute", 4) => "mutes",
        ("solo", 10) => "monitor",
        _ => return None,
    };
    let mut row = Layout {
        key: key.into(),
        columns: Vec::with_capacity(count),
        reason: "Unrecognized configuration field preserved",
    };
    let mut add = |id: &str, label, format| {
        row.columns.push((
            row.columns.len(),
            id.into(),
            Codec::Processing(Control { label, format }),
        ));
    };
    match path {
        "chlink" => {
            for (i, label) in [
                "Channels 1–2",
                "Channels 3–4",
                "Channels 5–6",
                "Channels 7–8",
                "Channels 9–10",
                "Channels 11–12",
                "Channels 13–14",
                "Channels 15–16",
            ]
            .into_iter()
            .enumerate()
            {
                add(&format!("chlink_{}", 2 * i + 1), label, Toggle);
            }
        }
        "buslink" => {
            for (i, label) in ["Buses 1–2", "Buses 3–4", "Buses 5–6"]
                .into_iter()
                .enumerate()
            {
                add(&format!("buslink_{}", 2 * i + 1), label, Toggle);
            }
        }
        "linkcfg" => {
            add("preamp", "Link preamp", Toggle);
            add("eq", "Link EQ", Toggle);
            add("dyn", "Link dynamics", Toggle);
            add("fdrmute", "Link fader and mute", Toggle);
        }
        "mute" => {
            for (i, label) in [
                "Mute group 1",
                "Mute group 2",
                "Mute group 3",
                "Mute group 4",
            ]
            .into_iter()
            .enumerate()
            {
                add(&format!("mute_{}", i + 1), label, Toggle);
            }
        }
        "solo" => {
            add("level", "Monitor level", Level);
            add("source", "Monitor source", Choice(&SOURCES));
            add(
                "trim",
                "Source trim",
                Number {
                    min: -18.,
                    max: 18.,
                    step: 0.5,
                    unit: "dB",
                    digits: 1,
                    signed: false,
                },
            );
            add("channel_mode", "Channel solo", Choice(&MODES));
            add("bus_mode", "Bus solo", Choice(&MODES));
            add(
                "dim_gain",
                "Dim gain",
                Number {
                    min: -40.,
                    max: 0.,
                    step: 1.,
                    unit: "dB",
                    digits: 0,
                    signed: false,
                },
            );
            add("dim", "Dim", Toggle);
            add("mono", "Mono", Toggle);
            add("mute", "Mute", Toggle);
            add("dim_pfl", "Dim on PFL", Toggle);
        }
        _ => return None,
    }
    Some(row)
}
