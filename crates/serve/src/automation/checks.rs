//! Read-only sound diagnosis and mix checks from observed frames and samples.
use super::names::{build_strip_infos, resolve_destination, resolve_strip, StripInfo};
use super::read::{
    caps_param, def_applies, level_db, params_for_strip, send_capability, send_state, strip_muted,
    strip_position,
};
use super::sample::{strip_metered, strip_series, Sample, FLOOR_DB, STALE_MS};
use super::*;
use openfader_core::FaderLaw;

fn round1(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn db_text(value: f64) -> String {
    format!("{:.1} dB", round1(value))
}

fn check(name: &str, result: &str, detail: impl Into<String>, key: Option<&str>) -> Value {
    let detail: String = detail.into();
    let mut row = serde_json::Map::new();
    row.insert("check".into(), json!(name));
    row.insert("result".into(), json!(result));
    row.insert("detail".into(), json!(detail));
    if let Some(key) = key {
        row.insert("key".into(), json!(key));
    }
    Value::Object(row)
}

fn push_not_checked(list: &mut Vec<Value>, check_name: &str, reason: &str) {
    if !list.iter().any(|row| row["check"] == check_name) {
        list.push(json!({"check": check_name, "reason": reason}));
    }
}

fn main_strip(infos: &[StripInfo]) -> Option<StripInfo> {
    infos
        .iter()
        .find(|strip| strip.key == "main" || strip.kind == "main")
        .cloned()
}

fn strip_values(frames: &[Value], strip: &StripInfo) -> std::collections::BTreeMap<String, Value> {
    params_for_strip(frames, strip)
}

fn fader_status(
    frames: &[Value],
    strip: &StripInfo,
    values: &std::collections::BTreeMap<String, Value>,
    law: Option<FaderLaw>,
) -> (bool, bool, String) {
    let Some(position) = strip_position(frames, strip, Some(values)) else {
        return (false, true, "fader position is unknown".into());
    };
    if position <= 0.0001 {
        return (true, false, "fader is off".into());
    }
    match level_db(law, Some(position)) {
        Some(db) if db <= -40.0 => (
            true,
            false,
            format!("fader is at {} (below -40 dB)", db_text(db)),
        ),
        Some(db) => (false, false, format!("fader is at {}", db_text(db))),
        None => (
            false,
            true,
            format!(
                "fader position is {}; provider has no fader law for the -40 dB check",
                round1(f64::from(position))
            ),
        ),
    }
}

fn main_state(
    frames: &[Value],
    infos: &[StripInfo],
    law: Option<FaderLaw>,
) -> (Option<bool>, Option<f32>, bool) {
    let strip = main_strip(infos);
    let values = strip
        .as_ref()
        .map(|strip| strip_values(frames, strip))
        .unwrap_or_default();
    let muted = strip
        .as_ref()
        .and_then(|strip| strip_muted(frames, strip, &values))
        .or_else(|| frame(frames, "main").and_then(|main| main["muted"].as_bool()));
    let position = strip
        .as_ref()
        .and_then(|strip| strip_position(frames, strip, Some(&values)))
        .or_else(|| {
            frame(frames, "state")
                .and_then(|state| state["main_fader"].as_f64())
                .map(|value| value as f32)
        })
        .or_else(|| {
            frame(frames, "main")
                .and_then(|main| main["fader"].as_f64())
                .map(|value| value as f32)
        });
    let _ = law;
    (muted, position, strip.is_some())
}

fn group_mutes_row(frames: &[Value], strip: &StripInfo) -> Option<&Value> {
    frame(frames, "group_mutes")
        .and_then(|row| row["rows"].as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["ch"].as_u64() == Some(u64::from(strip.ch)))
        })
}

fn mute_group_info(frames: &[Value], group: u8) -> (Option<bool>, Option<String>) {
    let muted = frames.iter().rev().find_map(|frame| {
        (frame["type"] == "mute_group"
            && frame["group"].as_u64() == Some(u64::from(group)))
        .then(|| frame["muted"].as_bool())
        .flatten()
    });
    let name = frames.iter().rev().find_map(|frame| {
        (frame["type"] == "mute_group_name"
            && frame["group"].as_u64() == Some(u64::from(group)))
        .then(|| frame["name"].as_str().map(str::to_owned))
        .flatten()
    });
    (muted, name)
}

fn routing_patch(frames: &[Value], strip: &StripInfo) -> Option<Option<String>> {
    let routing = frame(frames, "routing")?;
    let rows = routing["destinations"]
        .as_array()
        .filter(|rows| !rows.is_empty())
        .or_else(|| routing["patches"].as_array())?;
    let matching: Vec<&Value> = rows
        .iter()
        .filter(|row| {
            row["strip"].as_u64() == Some(u64::from(strip.ch))
                || row["key"].as_str() == Some(strip.key.as_str())
        })
        .collect();
    if matching.is_empty() {
        return None;
    }
    let patched = matching.iter().find_map(|row| {
        let group = row["group"].as_str().unwrap_or("");
        let index = row["index"].as_u64().unwrap_or(0);
        if idx_changed(group, index) {
            let label = row["label"]
                .as_str()
                .filter(|label| !label.is_empty() && *label != "-")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{group} {index}"));
            Some(label)
        } else {
            None
        }
    });
    Some(patched)
}

fn idx_changed(group: &str, index: u64) -> bool {
    !group.is_empty() || index != 0
}

/// Explain why a strip may not reach main or the requested destination.
pub(super) fn diagnose(
    args: &Value,
    initial: &[Value],
    sample: &Sample,
    law: Option<FaderLaw>,
) -> anyhow::Result<Value> {
    let caps = frame(initial, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let infos = build_strip_infos(initial);
    let target = args["target"]
        .as_str()
        .filter(|target| !target.is_empty())
        .ok_or_else(|| anyhow::anyhow!("target is required"))?;
    let strip = resolve_strip(initial, target)?;
    let destination = match args.get("destination").and_then(Value::as_str) {
        Some(query) if !query.is_empty() => Some(resolve_destination(initial, query)?),
        _ => None,
    };
    let values = strip_values(initial, &strip);
    let now = Instant::now();
    let mut checks = Vec::new();
    let mut not_checked = Vec::new();
    let link = frame(initial, "link");
    match link.and_then(|link| link["state"].as_str()) {
        Some("connected")
            if link.is_some_and(|link| link["offline"] != true && link["silent"] != true) =>
        {
            checks.push(check("link", "ok", "mixer link is connected", None));
        }
        Some(state) => checks.push(check(
            "link",
            "problem",
            format!("mixer link state is {state}"),
            None,
        )),
        None => checks.push(check("link", "unknown", "link state was not observed", None)),
    }

    let muted = strip_muted(initial, &strip, &values);
    match muted {
        Some(true) => checks.push(check(
            "strip_mute",
            "problem",
            "strip is muted",
            Some(&strip.key),
        )),
        Some(false) => checks.push(check(
            "strip_mute",
            "ok",
            "strip is not muted",
            Some(&strip.key),
        )),
        None => checks.push(check(
            "strip_mute",
            "unknown",
            "strip mute state is unknown",
            Some(&strip.key),
        )),
    }

    match group_mutes_row(initial, &strip) {
        Some(row) => {
            let mut names = Vec::new();
            let mut unknown = false;
            for group in row["groups"].as_array().into_iter().flatten() {
                let Some(group) = group.as_u64().and_then(|value| u8::try_from(value).ok()) else {
                    continue;
                };
                let (muted, name) = mute_group_info(initial, group);
                let name = name.unwrap_or_else(|| format!("Mute group {}", group + 1));
                match muted {
                    Some(true) => names.push(name),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            for dca in row["dcas"].as_array().into_iter().flatten() {
                let Some(index) = dca.as_u64().and_then(|value| u16::try_from(value).ok()) else {
                    continue;
                };
                let Some(dca_strip) = infos.iter().find(|row| row.ch == index) else {
                    unknown = true;
                    continue;
                };
                let dca_values = strip_values(initial, dca_strip);
                match strip_muted(initial, dca_strip, &dca_values) {
                    Some(true) => names.push(dca_strip.name.clone()),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            if !names.is_empty() {
                checks.push(check(
                    "mute_groups",
                    "problem",
                    format!("muted by {}", names.join(", ")),
                    Some(&strip.key),
                ));
            } else if unknown {
                checks.push(check(
                    "mute_groups",
                    "unknown",
                    "some mute-group or DCA mute states are unknown",
                    Some(&strip.key),
                ));
            } else {
                checks.push(check(
                    "mute_groups",
                    "ok",
                    "no assigned mute group or DCA is muting this strip",
                    Some(&strip.key),
                ));
            }
        }
        None => {
            push_not_checked(
                &mut not_checked,
                "mute_groups",
                "provider did not report mute-group or DCA membership",
            );
            checks.push(check(
                "mute_groups",
                "unknown",
                "mute-group and DCA membership was not reported",
                Some(&strip.key),
            ));
        }
    }

    let assigned_dcas: Vec<u16> = group_mutes_row(initial, &strip)
        .and_then(|row| row["dcas"].as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_u64)
                .filter_map(|value| u16::try_from(value).ok())
                .collect()
        })
        .unwrap_or_default();
    if assigned_dcas.is_empty() {
        checks.push(check(
            "dca_fader",
            "ok",
            "no DCA fader controls this strip",
            Some(&strip.key),
        ));
    } else {
        let mut down = Vec::new();
        let mut unknown = false;
        let mut ok = Vec::new();
        for index in assigned_dcas {
            let Some(dca) = infos.iter().find(|row| row.ch == index) else {
                unknown = true;
                continue;
            };
            let dca_values = strip_values(initial, dca);
            let (low, unknown_fader, detail) = fader_status(initial, dca, &dca_values, law);
            if low {
                down.push(format!("{} ({detail})", dca.name));
            } else if unknown_fader {
                unknown = true;
            } else {
                ok.push(format!("{} ({detail})", dca.name));
            }
        }
        if !down.is_empty() {
            checks.push(check(
                "dca_fader",
                "problem",
                format!("DCA fader is down: {}", down.join(", ")),
                Some(&strip.key),
            ));
        } else if unknown {
            checks.push(check(
                "dca_fader",
                "unknown",
                "a DCA fader state is unknown",
                Some(&strip.key),
            ));
        } else {
            checks.push(check(
                "dca_fader",
                "ok",
                format!("DCA faders are up: {}", ok.join(", ")),
                Some(&strip.key),
            ));
        }
    }

    let (fader_low, fader_unknown, fader_detail) =
        fader_status(initial, &strip, &values, law);
    if fader_low {
        checks.push(check(
            "fader",
            "problem",
            fader_detail,
            Some(&strip.key),
        ));
    } else if fader_unknown {
        if law.is_none() {
            push_not_checked(
                &mut not_checked,
                "fader_db",
                "provider does not advertise a fader law for the -40 dB threshold",
            );
        }
        checks.push(check("fader", "unknown", fader_detail, Some(&strip.key)));
    } else {
        checks.push(check("fader", "ok", fader_detail, Some(&strip.key)));
    }

    if let Some(dest) = &destination {
        let has_send = send_capability(caps, &strip, dest.slot, "level").is_some();
        if !has_send {
            checks.push(check(
                "assignment",
                "problem",
                format!(
                    "strip has no send to {} ({})",
                    dest.name, dest.key
                ),
                Some(&strip.key),
            ));
        } else {
            let state = send_state(caps, &strip, dest.slot, &values);
            let level = state.get("level_db").and_then(Value::as_f64);
            let on = state.get("on").and_then(Value::as_bool);
            let tap = state
                .get("tap")
                .map(|tap| tap.as_str().map(str::to_owned).unwrap_or_else(|| tap.to_string()));
            let mut detail = format!("send to {} ({})", dest.name, dest.key);
            if let Some(level) = level {
                detail.push_str(&format!(", level {}", db_text(level)));
            } else {
                detail.push_str(", level unknown");
            }
            if let Some(on) = on {
                detail.push_str(&format!(", on {on}"));
            } else {
                detail.push_str(", on unknown");
            }
            if let Some(tap) = tap {
                detail.push_str(&format!(", tap {tap}"));
            }
            let problem = on == Some(false) || level.is_some_and(|level| level <= -80.0);
            let unknown = level.is_none() || on.is_none();
            let result = if problem {
                "problem"
            } else if unknown {
                "unknown"
            } else {
                "ok"
            };
            checks.push(check("assignment", result, detail, Some(&strip.key)));
        }
    } else if strip.key == "main" {
        checks.push(check(
            "assignment",
            "ok",
            "target is the main output",
            Some(&strip.key),
        ));
    } else if let Some(def) = caps_param(caps, "lr_assign").filter(|def| def_applies(def, &strip))
    {
        match values.get("lr_assign").and_then(Value::as_bool) {
            Some(true) => checks.push(check(
                "assignment",
                "ok",
                "strip is assigned to main",
                Some(&strip.key),
            )),
            Some(false) => checks.push(check(
                "assignment",
                "problem",
                "strip is not assigned to main",
                Some(&strip.key),
            )),
            None => checks.push(check(
                "assignment",
                "unknown",
                "main assignment value is unknown",
                Some(&strip.key),
            )),
        }
    } else {
        push_not_checked(
            &mut not_checked,
            "main_assignment",
            "provider does not advertise a main assignment setting for this strip",
        );
        checks.push(check(
            "assignment",
            "unknown",
            "provider does not advertise main assignment for this strip",
            Some(&strip.key),
        ));
    }

    if let Some(dest) = &destination {
        let live = infos.iter().find(|row| {
            row.key == dest.key || dest.master_key.as_deref() == Some(row.key.as_str())
        });
        if let Some(live) = live {
            let live_values = strip_values(initial, live);
            let muted = strip_muted(initial, live, &live_values);
            let (low, unknown_fader, fader_detail) =
                fader_status(initial, live, &live_values, law);
            let mut problems = Vec::new();
            let mut unknown_detail = Vec::new();
            match muted {
                Some(true) => problems.push("it is muted".to_owned()),
                Some(false) => {}
                None => unknown_detail.push("mute state unknown".to_owned()),
            }
            if low {
                problems.push(fader_detail.clone());
            } else if unknown_fader {
                unknown_detail.push(fader_detail.clone());
            }
            let detail = if !problems.is_empty() {
                format!("destination {} ({})", dest.name, problems.join(", "))
            } else if !unknown_detail.is_empty() {
                format!(
                    "destination {} ({})",
                    dest.name,
                    unknown_detail.join(", ")
                )
            } else {
                format!("destination {} is unmuted and {}", dest.name, fader_detail)
            };
            let result = if !problems.is_empty() {
                "problem"
            } else if !unknown_detail.is_empty() {
                "unknown"
            } else {
                "ok"
            };
            checks.push(check("destination", result, detail, Some(&live.key)));
        } else {
            checks.push(check(
                "destination",
                "unknown",
                format!("no live strip state for destination {} ({})", dest.name, dest.key),
                Some(&strip.key),
            ));
        }
    } else {
        let (muted, position, _) = main_state(initial, &infos, law);
        let mut problems = Vec::new();
        let mut unknown = Vec::new();
        match muted {
            Some(true) => problems.push("main is muted".to_owned()),
            Some(false) => {}
            None => unknown.push("main mute state unknown".to_owned()),
        }
        match position {
            Some(position) if position <= 0.0001 => problems.push("main fader is off".to_owned()),
            Some(position) => match level_db(law, Some(position)) {
                Some(db) if db <= -40.0 => problems.push(format!(
                    "main fader is at {} (below -40 dB)",
                    db_text(db)
                )),
                Some(_) => {}
                None => unknown.push(
                    "provider has no fader law for the main -40 dB check".to_owned(),
                ),
            },
            None => unknown.push("main fader position unknown".to_owned()),
        }
        let detail = if !problems.is_empty() {
            problems.join("; ")
        } else if !unknown.is_empty() {
            unknown.join("; ")
        } else {
            "main output is unmuted and its fader is up".to_owned()
        };
        let result = if !problems.is_empty() {
            "problem"
        } else if !unknown.is_empty() {
            if law.is_none() && unknown.iter().any(|item| item.contains("fader law")) {
                push_not_checked(
                    &mut not_checked,
                    "fader_db",
                    "provider does not advertise a fader law for the -40 dB threshold",
                );
            }
            "unknown"
        } else {
            "ok"
        };
        checks.push(check("destination", result, detail, Some("main")));
    }

    let gate_advertised = caps_param(caps, "gate_on").is_some_and(|def| def_applies(def, &strip));
    if !gate_advertised {
        push_not_checked(
            &mut not_checked,
            "gate",
            "provider does not advertise a gate for this strip",
        );
        checks.push(check(
            "gate",
            "unknown",
            "provider does not advertise a gate for this strip",
            Some(&strip.key),
        ));
    } else {
        match values.get("gate_on").and_then(Value::as_bool) {
            Some(false) => checks.push(check("gate", "ok", "gate is off", Some(&strip.key))),
            None => checks.push(check(
                "gate",
                "unknown",
                "gate on/off state is unknown",
                Some(&strip.key),
            )),
            Some(true) => {
                if caps["dynamics_meters"] != true {
                    push_not_checked(
                        &mut not_checked,
                        "gate_meter",
                        "provider does not advertise dynamics meters",
                    );
                    checks.push(check(
                        "gate",
                        "unknown",
                        "gate is on; provider has no dynamics meter",
                        Some(&strip.key),
                    ));
                } else if let Some(stats) = sample.gate.get(&strip.ch) {
                    let reduction = stats.latest().or_else(|| stats.average());
                    let age = stats.age_ms(now).filter(|age| *age > STALE_MS);
                    match reduction {
                        Some(db) if db > 1.0 => checks.push(check(
                            "gate",
                            "problem",
                            format!(
                                "gate is closed (reduction {}{})",
                                db_text(db),
                                age.map(|age| format!(", reading age {age} ms"))
                                    .unwrap_or_default()
                            ),
                            Some(&strip.key),
                        )),
                        Some(db) => checks.push(check(
                            "gate",
                            "ok",
                            format!("gate is on and open (reduction {})", db_text(db)),
                            Some(&strip.key),
                        )),
                        None => checks.push(check(
                            "gate",
                            "unknown",
                            "gate is on; no dynamics reduction reading arrived",
                            Some(&strip.key),
                        )),
                    }
                } else {
                    checks.push(check(
                        "gate",
                        "unknown",
                        "gate is on; no dynamics reading arrived",
                        Some(&strip.key),
                    ));
                }
            }
        }
    }

    match strip_series(sample, caps, strip.ch) {
        Some((stats, tap)) => {
            let peak = stats.peak_db().unwrap_or(FLOOR_DB);
            let age = stats.age_ms(now);
            let source = tap.map(|tap| format!(" on {tap} tap")).unwrap_or_default();
            if age.is_some_and(|age| age > STALE_MS) {
                checks.push(check(
                    "input_signal",
                    "unknown",
                    format!(
                        "last meter reading{source} is {} old (peak {} over {} s)",
                        age.unwrap_or(0),
                        db_text(peak),
                        sample.seconds
                    ),
                    Some(&strip.key),
                ));
            } else if peak < FLOOR_DB {
                checks.push(check(
                    "input_signal",
                    "problem",
                    format!(
                        "no input signal above {} over {} s{source}",
                        db_text(FLOOR_DB),
                        sample.seconds
                    ),
                    Some(&strip.key),
                ));
            } else {
                checks.push(check(
                    "input_signal",
                    "ok",
                    format!(
                        "input signal peak {} over {} s{source}",
                        db_text(peak),
                        sample.seconds
                    ),
                    Some(&strip.key),
                ));
            }
        }
        None => {
            let metered = strip_metered(caps, strip.ch);
            let detail = if metered {
                format!("no meter reading arrived during {} s", sample.seconds)
            } else {
                "provider has no meter for this strip".to_owned()
            };
            push_not_checked(&mut not_checked, "input_signal", &detail);
            checks.push(check(
                "input_signal",
                "unknown",
                detail,
                Some(&strip.key),
            ));
        }
    }

    let routing_supported = caps["routing"]["supported"] == true;
    if !routing_supported {
        push_not_checked(
            &mut not_checked,
            "source_patch",
            "provider does not advertise input source patching",
        );
        checks.push(check(
            "source_patch",
            "unknown",
            "provider does not advertise input source patching",
            Some(&strip.key),
        ));
    } else {
        match routing_patch(initial, &strip) {
            Some(Some(label)) => checks.push(check(
                "source_patch",
                "ok",
                format!("input is patched to {label}"),
                Some(&strip.key),
            )),
            Some(None) => checks.push(check(
                "source_patch",
                "problem",
                "input is not patched to a source",
                Some(&strip.key),
            )),
            None => {
                push_not_checked(
                    &mut not_checked,
                    "source_patch",
                    "no routing row was observed for this strip",
                );
                checks.push(check(
                    "source_patch",
                    "unknown",
                    "no routing row was observed for this strip",
                    Some(&strip.key),
                ));
            }
        }
    }

    push_not_checked(
        &mut not_checked,
        "cable",
        "cables and physical connections are not observable from mixer frames",
    );
    push_not_checked(
        &mut not_checked,
        "amplifier",
        "amplifier state is not observable from mixer frames",
    );
    push_not_checked(
        &mut not_checked,
        "speaker",
        "speaker state is not observable from mixer frames",
    );
    let likely_cause = checks
        .iter()
        .find(|row| row["result"] == "problem")
        .cloned()
        .unwrap_or(Value::Null);
    let mut out = serde_json::Map::new();
    out.insert("target".into(), json!(strip.key));
    out.insert("name".into(), json!(strip.name));
    if let Some(destination) = &destination {
        out.insert("destination".into(), json!(destination.key));
        out.insert("destination_name".into(), json!(destination.name));
    }
    out.insert("checks".into(), json!(checks));
    out.insert("likely_cause".into(), likely_cause);
    out.insert("not_checked".into(), json!(not_checked));
    Ok(Value::Object(out))
}
