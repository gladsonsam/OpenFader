//! Direct link behavior measured on XR18 firmware 1.20. The desk owns this
//! transaction. We never replay the individual changes or write phantom.
use super::*;
use crate::models::ModelFacts;
use sample::{head, root, Sample};

fn copy_on_link(suffix: &str, [preamp, eq, dyn_, fader]: [bool; 4]) -> Result<bool> {
    Ok(match suffix {
        "config/name" | "config/insrc" | "config/rtnsrc" | "gate/keysrc" | "dyn/keysrc"
        | "insert/sel" => false,
        "config/color" | "automix/group" | "automix/weight" => true,
        "mix/on" | "mix/fader" | "mix/lr" | "grp/dca" | "grp/mute" => fader,
        "insert/on" => dyn_,
        _ if suffix.starts_with("gate/filter/") || suffix.starts_with("dyn/filter/") => true,
        _ if suffix.starts_with("gate/") || suffix.starts_with("dyn/") => dyn_,
        _ if suffix.starts_with("preamp/") => preamp,
        _ if suffix.starts_with("eq/") => eq,
        _ if suffix.starts_with("mix/") => true,
        _ => bail!("Unknown stereo pair setting {suffix}"),
    })
}

pub(super) fn predict(
    driver: &XAirDriver,
    members: [StripId; 2],
    address: &str,
    linked: bool,
    before: &Sample,
    model: &ModelFacts,
) -> Result<(Sample, Vec<Change>)> {
    ensure!(
        before.int(address)? != i32::from(linked),
        "Pair already changed"
    );
    let mut after = before.clone();
    let mut changes = Vec::new();
    after
        .values
        .insert(address.into(), OscType::Int(i32::from(linked)));
    if !linked {
        return Ok((after, changes));
    }
    let [left, right] = members.map(root);
    let sources = [
        before.int(&format!("{left}/config/insrc"))?,
        before.int(&format!("{right}/config/insrc"))?,
    ];
    let [a, b] = sources.map(head);
    let [left_mic, right_mic] = sources.map(|source| model.has_mic_preamp(source));
    if left_mic && right_mic {
        ensure!(
            before.int(&format!("{a}/phantom"))? == before.int(&format!("{b}/phantom"))?,
            "48 V differs. Check both preamps."
        );
    }
    let mut policy = [false; 4];
    for (i, id) in link_policy::IDS.iter().enumerate() {
        policy[i] = before.int(&format!("/config/linkcfg/{id}"))? == 1;
    }
    // The mixer copies the first input's stored gain to the second. A line input
    // stores one that nobody set, and it must not reach a mic.
    ensure!(
        left_mic || !right_mic || !policy[0],
        "Mic gain could change. Turn off Preamp linking."
    );
    let copies_gain = policy[0] && left_mic && right_mic;
    if copies_gain && sources[0] != sources[1] {
        for ch in 0..addrs::INPUT_CHANNELS {
            if members.contains(&StripId(ch)) {
                continue;
            }
            let source = before.int(&format!("{}/config/insrc", root(StripId(ch))))?;
            ensure!((0..=18).contains(&source), "Check mic routing");
            ensure!(
                !sources.contains(&source),
                "Mic {} also feeds channel {}",
                source + 1,
                ch + 1
            );
        }
    }
    let mut change = |strip: StripId, path: &str, next: OscType| -> Result<()> {
        let old = before.values.get(path).context("Missing stereo setting")?;
        if old == &next {
            return Ok(());
        }
        let (field, label, from) = describe(driver, before, path, old)?;
        let (_, _, to) = describe(driver, before, path, &next)?;
        ensure!(from != to, "Cannot display change to {label}");
        // The stored USB trim also copies, but does nothing without USB audio.
        if field == "trim" && !driver.usb_audio() {
            after.values.insert(path.to_owned(), next);
            return Ok(());
        }
        changes.push(Change {
            key: openfader_core::strip_key("ch", strip.0 + 1),
            field,
            label,
            before: from,
            after: to,
        });
        after.values.insert(path.to_owned(), next);
        Ok(())
    };
    if copies_gain {
        change(
            members[1],
            &format!("{b}/gain"),
            before.values[&format!("{a}/gain")].clone(),
        )?;
    }
    let prefix = format!("{left}/");
    for (path, value) in &before.values {
        let Some(suffix) = path.strip_prefix(&prefix) else {
            continue;
        };
        let dst = format!("{right}/{suffix}");
        if suffix.ends_with("/pan") {
            // Includes dormant send pans for unlinked bus pairs.
            change(members[0], path, OscType::Float(0.0))?;
            change(members[1], &dst, OscType::Float(1.0))?;
        } else if copy_on_link(suffix, policy)? {
            if suffix == "insert/on" && value == &OscType::Int(1) && before.int(&dst)? == 0 {
                ensure!(
                    before.int(&format!("{right}/insert/sel"))? == 0,
                    "Check the second input's insert before linking"
                );
            }
            change(members[1], &dst, value.clone())?;
        }
    }
    Ok((after, changes))
}

/// Faders and sends are silent at the bottom of their travel.
fn level(db: f32) -> String {
    if db <= -90. {
        "−∞ dB".into()
    } else {
        number(db, "dB")
    }
}

pub(crate) fn number(value: f32, unit: &str) -> String {
    let digits = format!("{value:.3}");
    format!(
        "{} {unit}",
        digits.trim_end_matches('0').trim_end_matches('.')
    )
    .trim_end()
    .to_owned()
}

pub(crate) fn describe(
    driver: &XAirDriver,
    sample: &Sample,
    path: &str,
    value: &OscType,
) -> Result<(String, String, String)> {
    let msg = OscMessage {
        addr: path.to_owned(),
        args: vec![value.clone()],
    };
    if path.starts_with("/headamp/") {
        let source = path
            .split('/')
            .nth(2)
            .context("Unknown mic")?
            .parse::<u16>()?;
        let db = preamp::mic_gain_db(osc::fader_value(&msg)?)?;
        return Ok((
            "gain".into(),
            format!("Mic {source} gain"),
            number(db, "dB"),
        ));
    }
    if path.ends_with("/preamp/rtntrim") {
        return Ok((
            "trim".into(),
            "USB trim".into(),
            number(input::return_trim_from_msg(&msg)?, "dB"),
        ));
    }
    if let Some(channel) = path.strip_suffix("/preamp/rtnsw") {
        let mode = input::source_selector(&msg, 1)?;
        let leaf = if mode == 1 { "rtnsrc" } else { "insrc" };
        let source = sample.int(&format!("{channel}/config/{leaf}"))?;
        return Ok((
            "bank".into(),
            "Input".into(),
            input::source_label(driver.model_facts(), mode, source),
        ));
    }
    if path.ends_with("/grp/dca") || path.ends_with("/grp/mute") {
        let mask = groups::mask_from_msg(&msg)?;
        let labels = (0..4)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| (i + 1).to_string())
            .collect::<Vec<_>>();
        let (field, label) = if path.ends_with("/dca") {
            ("grp/dca", "DCAs")
        } else {
            ("grp/mute", "Mute groups")
        };
        return Ok((
            field.into(),
            label.into(),
            if labels.is_empty() {
                "None".into()
            } else {
                labels.join(", ")
            },
        ));
    }
    if path.ends_with("/insert/on") {
        return Ok((
            "insert_on".into(),
            "Insert".into(),
            if osc::is_on(&msg)? { "On" } else { "Off" }.into(),
        ));
    }
    let (_, id, pv) = parse_inbound(&msg)
        .into_iter()
        .rev()
        .find(|(_, id, _)| *id != "automix_on")
        .with_context(|| format!("Cannot review {path}"))?;
    let def = driver
        .param_defs()
        .iter()
        .find(|p| p.id == id)
        .or_else(|| openfader_core::params::find(id));
    let label = match id {
        "pan" => "LR pan".into(),
        "fader" => "Fader".into(),
        "mute" => "Mute".into(),
        "lr_assign" => "LR assign".into(),
        "automix_weight" => "Automix weight".into(),
        "color" => "Color".into(),
        "polarity" => "Polarity".into(),
        "hpf_on" => "Low cut".into(),
        "hpf_freq" => "Low cut frequency".into(),
        _ if id.starts_with("send") => {
            let (slot, leaf) = generic_send(id)?;
            let send = if slot <= mix::AUX_SENDS {
                format!("Bus {slot}")
            } else {
                format!("FX {}", slot - mix::AUX_SENDS)
            };
            format!("{send} {}", if leaf == "grpon" { "group" } else { leaf })
        }
        _ => {
            let mut label = def.map(|p| p.label).unwrap_or(id).to_owned();
            if let Some(first) = label.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            label
        }
    };
    let text = match pv {
        ParamValue::Bool(on) => if on { "On" } else { "Off" }.into(),
        ParamValue::Float(v) if id == "fader" => level(mix::wire_to_send_db(v)?),
        ParamValue::Float(v) if id.starts_with("send") && id.ends_with("_level") => level(v),
        ParamValue::Float(v) if id == "automix_weight" => number(24. * v - 12., "dB"),
        ParamValue::Float(v) if id == "pan" || id.ends_with("_pan") => {
            if v == 0. {
                "C".into()
            } else {
                format!("{}{}", if v < 0. { "L" } else { "R" }, number(v.abs(), ""))
            }
        }
        ParamValue::Float(v) => {
            let choice = driver
                .param_presentations()
                .iter()
                .filter(|p| p.id == id)
                .flat_map(|p| p.choices.iter().chain(p.value_labels))
                .find(|c| c.value == v)
                .map(|c| c.label)
                .or_else(|| {
                    driver
                        .param_swatches(id)
                        .iter()
                        .find(|s| s.value == v)
                        .map(|s| s.label)
                });
            choice
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| number(v, def.map_or("", |p| p.unit)))
        }
        _ => bail!("Unrecognized pair setting {path}"),
    };
    Ok((id.into(), label, text))
}
