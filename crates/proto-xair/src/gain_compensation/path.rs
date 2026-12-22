//! Verify the entire path that the input level can change. A pre-fader
//! monitor is not evidence that the same input is absent from other mixes.
use super::*;
use anyhow::bail;
use openfader_core::{strip_index_for_key, strip_key};
use std::time::Duration;

const PRE_FADER: i32 = 3;

pub(super) struct Path {
    pub(super) strip: StripId,
    pub(super) level: String,
    pub(super) sends: Vec<Send>,
    pub(super) preview: Preview,
}

pub(super) struct Send {
    pub(super) slot: u8,
    pub(super) buses: Vec<StripId>,
    pub(super) levels: Vec<String>,
}

fn wire(sample: &Sample, path: &str) -> Result<f32> {
    match sample.values.get(path) {
        Some(OscType::Float(value)) => Ok(*value),
        _ => bail!("Missing level {path}"),
    }
}

// Use native codes in both directions. Do not interpolate the piecewise
// scale, round a boundary or turn a silent member on.
fn send_db(send: f32) -> Result<f32> {
    let steps = mix_copy::SEND_INTERVALS;
    let index = (send * steps).round();
    ensure!(
        index > 0.0 && index / steps == send,
        "Unknown monitor level"
    );
    let value = mix::wire_to_send_db(send)?;
    let exact = (value * 4.0).round() / 4.0;
    ensure!((value - exact).abs() < 0.0001, "Unknown monitor detent");
    Ok(exact)
}

pub(super) fn send_wire(db: f32) -> Result<f32> {
    let wire = mix::send_db_to_wire(db)?;
    ensure!(send_db(wire)? == db, "Monitor step unavailable");
    Ok(wire)
}

pub(super) fn input_wire(db: f32, physical: bool) -> Result<f32> {
    if !physical {
        return input::return_trim_to_wire(db);
    }
    let wire = headamp::db_to_wire(db)?;
    ensure!(preamp::mic_gain_db(wire)? == db, "Gain step unavailable");
    Ok(wire)
}

// Offer only the smallest common reversible movement in each direction.
// A coarse low-level send may require two or four fine detents on another.
// Keep both the initial and final input at or below unity and the dip ≤ 1 dB.
fn choices(trim: f32, monitors: &[Monitor], physical: bool) -> Result<Vec<f32>> {
    let control = if physical { "Gain" } else { "Trim" };
    ensure!(trim <= 0.0, "{control} above unity");
    let mut steps = Vec::new();
    for direction in [-1.0, 1.0] {
        if let Some(delta) = [0.25, 0.5, 1.0]
            .into_iter()
            .map(|step| direction * step)
            .find(|&delta| {
                trim + delta <= 0.0
                    && input_wire(trim + delta, physical).is_ok()
                    && monitors
                        .iter()
                        .all(|m| send_wire(m.send_db - delta).is_ok())
            })
        {
            steps.push(delta);
        }
    }
    let field = if physical { "gain" } else { "trim" };
    ensure!(!steps.is_empty(), "No common {field} and monitor step");
    Ok(steps)
}

pub(super) async fn capture(
    model: Option<&'static models::ModelFacts>,
    session: &Arc<OscSession>,
    strip: StripId,
    physical: bool,
) -> Result<Sample> {
    let root = strip_root(strip.0)?.1;
    let mut sample = Sample::default();
    // Keep the mode in the ordered observer as well as each fresh capture.
    // A model without a USB interface has no mode to keep.
    if model.is_some_and(|m| m.usb_audio()) {
        sample.row(prefs::require_full_usb(session).await?, "b")?;
    }
    let bank = session
        .query_timeout(addrs::SOLO_SW, Duration::from_millis(350))
        .await?;
    ensure!(
        exclusive_solo::decode_bank(&bank) == Some(0),
        "Solo active or unavailable"
    );
    sample.row(bank, &"b".repeat(target_solo::SIZE))?;
    let mut rows = vec![
        (assignments::channel_link_address(strip)?.1, "b"),
        ("/config/chlink".into(), "bbbbbbbb"),
        ("/config/buslink".into(), "bbb"),
        (key_listen::ADDRESS.into(), "i"),
    ];
    for n in (1..=mix::AUX_SENDS).step_by(2) {
        rows.push((format!("/config/buslink/{n}-{}", n + 1), "b"));
    }
    for (suffix, shape) in [
        ("config", "siii"),
        ("config/insrc", "i"),
        ("config/rtnsrc", "i"),
        ("preamp", "fbbbf"),
        ("preamp/rtnsw", "b"),
        ("preamp/rtntrim", "f"),
        ("gate", "bifffffi"),
        ("dyn", "biiififfffffib"),
        ("insert", "bi"),
        ("automix", "if"),
        ("eq", "b"),
        ("mix", "bfbf"),
        ("mix/lr", "b"),
    ] {
        rows.push((format!("{root}/{suffix}"), shape));
    }
    for slot in 1..=mix::AUX_SENDS + mix::FX_SENDS {
        let path = format!("{root}/mix/{slot:02}");
        let stereo = slot <= mix::AUX_SENDS && slot % 2 == 1;
        rows.push((path.clone(), if stereo { "fbif" } else { "fbi" }));
        rows.push((format!("{path}/level"), "f"));
        rows.push((format!("{path}/tap"), "i"));
        rows.push((format!("{path}/grpon"), "b"));
    }
    // Another input or bus can use this signal as an external detector.
    for ch in 1..=addrs::INPUT_CHANNELS {
        if ch != strip.0 + 1 {
            rows.push((format!("/ch/{ch:02}/gate/keysrc"), "i"));
            rows.push((format!("/ch/{ch:02}/dyn/keysrc"), "i"));
        }
    }
    for n in 1..=mix::AUX_SENDS {
        rows.push((format!("/bus/{n}/dyn/keysrc"), "i"));
    }
    for port in output_routing::direct_paths(model) {
        rows.push((port.into(), "ii"));
    }
    if physical {
        analog::rows(model, strip, &mut rows)?;
    }
    sample
        .query(session, rows)
        .await
        .context("Incomplete signal path")?;
    if physical {
        analog::pin(model, session, &mut sample, strip).await?;
    }
    Ok(sample)
}

impl Path {
    pub(super) fn from_sample(
        model: Option<&models::ModelFacts>,
        strip: StripId,
        sample: &Sample,
        all_monitors: bool,
        head: Option<u16>,
    ) -> Result<Self> {
        let root = strip_root(strip.0)?.1;
        let integer = |leaf: &str| sample.int(&format!("{root}/{leaf}"));
        if head.is_none() {
            ensure!(integer("preamp/rtnsw")? == 1, "Active USB input required");
        }
        let usb = integer("config/rtnsrc")?;
        ensure!(
            (input::RTNSRC_MIN..=input::RTNSRC_MAX).contains(&usb)
                && (0..=18).contains(&integer("config/insrc")?),
            "Unknown input route"
        );
        ensure!(
            sample.int(&assignments::channel_link_address(strip)?.1)? == 0,
            "Linked input"
        );
        ensure!(sample.int(key_listen::ADDRESS)? == 0, "Key listen active");
        ensure!(integer("mix/lr")? == 0, "Also feeds main");
        for field in [
            "gate/on",
            "dyn/on",
            "insert/on",
            "automix/group",
            "eq/on",
            "preamp/hpon",
        ] {
            ensure!(integer(field)? == 0, "Input processing active");
        }
        for path in sample
            .values
            .keys()
            .filter(|path| path.ends_with("/keysrc"))
        {
            let key = sample.int(path)?;
            ensure!(
                (0..=gate::GATE_KEY_SRC_MAX).contains(&key),
                "Unknown key source"
            );
            ensure!(key != i32::from(strip.0 + 1), "Input feeds a sidechain");
        }
        for port in output_routing::direct_paths(model) {
            let source = sample.int(&format!("{port}/src"))?;
            let tap = sample.int(&format!("{port}/pos"))?;
            ensure!((0..=10).contains(&tap), "Unknown output tap");
            output_routing::require_no_direct_input(port, source, strip)?;
            if let Some(head) = head {
                // Raw input taps can follow the physical socket when repatched.
                output_routing::require_no_direct_input(port, source, StripId(head - 1))?;
            }
        }
        let (level, trim_db, source, field) = if let Some(head) = head {
            let level = headamp::headamp_gain(head);
            let db = preamp::mic_gain_db(wire(sample, &level)?)?;
            (
                level,
                db,
                input::source_label(model, 0, i32::from(head - 1)),
                "gain",
            )
        } else {
            let level = format!("{root}/preamp/rtntrim");
            let db = input::return_trim_db(wire(sample, &level)?)?;
            (level, db, input::source_label(model, 1, usb), "trim")
        };
        let mut monitors = Vec::new();
        let mut sends = Vec::new();
        let read = |n: u8| -> Result<_> {
            let tap = integer(&format!("mix/{n:02}/tap"))?;
            ensure!((0..mix::TAP_MAX).contains(&tap), "Subgroup or unknown tap");
            let group = integer(&format!("mix/{n:02}/grpon"))?;
            let value = wire(sample, &format!("{root}/mix/{n:02}/level"))?;
            Ok((value, tap, group))
        };
        for slot in mix::AUX_SENDS + 1..=mix::AUX_SENDS + mix::FX_SENDS {
            let (level, _, group) = read(slot)?;
            ensure!(group == 0, "Unexpected FX subgroup assignment");
            ensure!(level == 0.0, "Also feeds FX");
        }
        let mut slot = 1;
        while slot <= mix::AUX_SENDS {
            let first = (slot - 1) / 2 * 2 + 1;
            let second = first + 1;
            let paired = sample.int(&format!("/config/buslink/{first}-{second}"))? == 1;
            let last = if paired { second } else { slot };
            let (value, tap, group) = read(slot)?;
            if value > 0.0 {
                ensure!(tap == PRE_FADER, "Pre-fader monitor required");
            }
            if paired {
                let other = read(second)?;
                ensure!(other.2 == group, "Linked send assignments differ");
                ensure!(
                    other.0 == value && other.1 == tap,
                    "Linked monitor sends differ"
                );
            }
            if value > 0.0 {
                ensure!(
                    all_monitors || monitors.is_empty(),
                    "Select one consistent monitor mix"
                );
                let mut members = Vec::new();
                let mut buses = Vec::new();
                let mut send_fields = Vec::new();
                let mut levels = Vec::new();
                for n in slot..=last {
                    let key = strip_key("bus", n.into());
                    let index =
                        strip_index_for_key(&XAIR_TOPOLOGY, &key).context("Missing monitor")?;
                    members.push(key);
                    buses.push(StripId(u16::try_from(index)?));
                    send_fields.push(format!("send{n}_level"));
                    levels.push(format!("{root}/mix/{n:02}/level"));
                }
                sends.push(Send {
                    slot,
                    buses,
                    levels,
                });
                monitors.push(Monitor {
                    destination: members[0].clone(),
                    members,
                    send_fields,
                    tap: mix_copy::TAP_LABELS[PRE_FADER as usize].into(),
                    send_db: send_db(value)?,
                });
            }
            slot = last + 1;
        }
        ensure!(!monitors.is_empty(), "All monitor sends are off");
        let deltas_db = choices(trim_db, &monitors, head.is_some())?;
        Ok(Self {
            strip,
            sends,
            level,
            preview: Preview {
                source,
                field: field.into(),
                primary: monitors.remove(0),
                additional_monitors: monitors,
                trim_db,
                deltas_db,
            },
        })
    }
}
