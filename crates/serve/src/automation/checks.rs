//! Read-only sound diagnosis and mix checks from observed frames and samples.
use super::names::{
    build_strip_infos, fold_text, resolve_destination, resolve_strip, StripInfo,
};
use super::read::{
    caps_param, def_applies, level_db, params_for_strip, send_capability, send_state, strip_muted,
    strip_position,
};
use super::sample::{strip_metered, strip_series, Sample, FLOOR_DB, STALE_MS};
use super::*;
use openfader_core::FaderLaw;
use std::collections::HashMap;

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

fn finding(
    severity: &str,
    code: &str,
    key: &str,
    name: &str,
    message: impl Into<String>,
) -> Value {
    let message: String = message.into();
    json!({
        "severity": severity,
        "code": code,
        "key": key,
        "name": name,
        "message": message,
    })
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
    _law: Option<FaderLaw>,
) -> (Option<bool>, Option<f32>) {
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
    (muted, position)
}

fn group_mutes_row<'a>(frames: &'a [Value], strip: &StripInfo) -> Option<&'a Value> {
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

fn group_label(group: u8) -> String {
    format!("Mute group {}", u16::from(group) + 1)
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

    // The rows name only groups and DCAs that are muting a strip now.
    if let Some(row) = group_mutes_row(initial, &strip) {
        let groups = row["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter_map(|group| u8::try_from(group).ok())
            .map(|group| mute_group_info(initial, group).1.unwrap_or_else(|| group_label(group)));
        let dcas = row["dcas"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter_map(|ch| infos.iter().find(|row| u64::from(row.ch) == ch))
            .map(|dca| dca.name.clone());
        let names: Vec<String> = groups.chain(dcas).collect();
        checks.push(check(
            "mute_groups",
            "problem",
            format!("muted by {}", names.join(", ")),
            Some(&strip.key),
        ));
    } else {
        let count = caps["groups"]["mute_groups"].as_u64().unwrap_or(0);
        let states: Vec<Option<bool>> = (0..count)
            .filter_map(|group| u8::try_from(group).ok())
            .map(|group| mute_group_info(initial, group).0)
            .collect();
        // Not every mixer reports which strips an active group holds.
        if states.iter().all(|state| *state == Some(false)) {
            checks.push(check(
                "mute_groups",
                "ok",
                "no mute group is active",
                Some(&strip.key),
            ));
        } else if states.contains(&None) {
            checks.push(check(
                "mute_groups",
                "unknown",
                "some mute-group states are unknown",
                Some(&strip.key),
            ));
        } else if frame(initial, "group_mutes").is_some() {
            checks.push(check(
                "mute_groups",
                "ok",
                "no active mute group holds this strip",
                Some(&strip.key),
            ));
        } else {
            checks.push(check(
                "mute_groups",
                "unknown",
                "a mute group is active, its strips were not reported",
                Some(&strip.key),
            ));
        }
    }

    let dcas: Vec<&StripInfo> = infos.iter().filter(|row| row.kind == "dca").collect();
    let assigned = |index: usize| {
        let field = format!("dca{}_assign", index + 1);
        caps_param(caps, &field)
            .filter(|def| def_applies(def, &strip))
            .map(|_| values.get(&field).and_then(Value::as_bool))
    };
    let assigned_dcas: Vec<u16> = dcas
        .iter()
        .enumerate()
        .filter(|(index, _)| assigned(*index) == Some(Some(true)))
        .map(|(_, dca)| dca.ch)
        .collect();
    let dca_unknown = (0..dcas.len()).any(|index| assigned(index) == Some(None));
    if assigned_dcas.is_empty() && dca_unknown {
        checks.push(check(
            "dca_fader",
            "unknown",
            "DCA assignment of this strip is unknown",
            Some(&strip.key),
        ));
    } else if assigned_dcas.is_empty() {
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
            let has_on = send_capability(caps, &strip, dest.slot, "on").is_some();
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
            match (has_on, on) {
                (true, Some(on)) => detail.push_str(&format!(", on {on}")),
                (true, None) => detail.push_str(", on unknown"),
                (false, _) => {}
            }
            if let Some(tap) = tap {
                detail.push_str(&format!(", tap {tap}"));
            }
            let problem =
                (has_on && on == Some(false)) || level.is_some_and(|level| level <= -80.0);
            let unknown = level.is_none() || (has_on && on.is_none());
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
    } else if caps_param(caps, "lr_assign").is_some_and(|def| def_applies(def, &strip)) {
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
        let (muted, position) = main_state(initial, &infos, law);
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

    let mut signal_high = false;
    let mut signal_unknown = false;
    match strip_series(sample, caps, strip.ch) {
        Some((stats, tap)) => {
            let peak = stats.peak_db().unwrap_or(FLOOR_DB);
            let age = stats.age_ms(now);
            let source = tap.map(|tap| format!(" on {tap} tap")).unwrap_or_default();
            if age.is_some_and(|age| age > STALE_MS) {
                signal_unknown = true;
                checks.push(check(
                    "input_signal",
                    "unknown",
                    format!(
                        "last meter reading{source} is {} ms old (peak {} over {} s)",
                        age.unwrap_or(0),
                        db_text(peak),
                        sample.seconds
                    ),
                    Some(&strip.key),
                ));
            } else if peak < FLOOR_DB {
                if tap == Some("post") && muted == Some(true) {
                    signal_unknown = true;
                    checks.push(check(
                        "input_signal",
                        "unknown",
                        "post-fader meter is silent on a muted strip; input signal is unknown"
                            .to_owned(),
                        Some(&strip.key),
                    ));
                } else {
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
                }
            } else {
                signal_high = true;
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
            signal_unknown = true;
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
                        Some(db) if db > 1.0 => {
                            let age_note = age
                                .map(|age| format!(", reading age {age} ms"))
                                .unwrap_or_default();
                            if signal_high {
                                checks.push(check(
                                    "gate",
                                    "problem",
                                    format!(
                                        "gate is closed (reduction {}{age_note})",
                                        db_text(db)
                                    ),
                                    Some(&strip.key),
                                ));
                            } else if signal_unknown {
                                checks.push(check(
                                    "gate",
                                    "unknown",
                                    format!("gate is closed; input signal is unknown{age_note}"),
                                    Some(&strip.key),
                                ));
                            } else {
                                checks.push(check(
                                    "gate",
                                    "ok",
                                    "gate is closed, no input signal",
                                    Some(&strip.key),
                                ));
                            }
                        }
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

/// List mix findings supported by observed provider data.
pub(super) fn check_mix(
    initial: &[Value],
    sample: &Sample,
    law: Option<FaderLaw>,
) -> anyhow::Result<Value> {
    let caps = frame(initial, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let infos = build_strip_infos(initial);
    let now = Instant::now();
    let mut findings = Vec::new();
    let mut not_checked = Vec::new();
    let values_by_key: HashMap<String, std::collections::BTreeMap<String, Value>> = infos
        .iter()
        .map(|strip| (strip.key.clone(), strip_values(initial, strip)))
        .collect();
    let strip_for_ch = |ch: u16| infos.iter().find(|strip| strip.ch == ch).cloned();

    let dynamics_ok = caps["dynamics_meters"] == true;
    for strip in &infos {
        let values = values_by_key.get(&strip.key).cloned().unwrap_or_default();
        let series = strip_series(sample, caps, strip.ch);
        let muted = strip_muted(initial, strip, &values);
        if let Some((stats, _)) = series {
            let peak = stats.peak_db().unwrap_or(FLOOR_DB);
            let age = stats.age_ms(now).filter(|age| *age > STALE_MS);
            let age_note = age
                .map(|age| format!(" (reading age {age} ms)"))
                .unwrap_or_default();
            if muted == Some(true) && peak >= FLOOR_DB {
                findings.push(finding(
                    "warn",
                    "signal_on_muted",
                    &strip.key,
                    &strip.name,
                    format!(
                        "signal at {} on a muted strip{age_note}",
                        db_text(peak)
                    ),
                ));
            }
            if peak >= 0.0 {
                findings.push(finding(
                    "critical",
                    "peak_at_0db",
                    &strip.key,
                    &strip.name,
                    format!("peak at {} (0 dB or above){age_note}", db_text(peak)),
                ));
            } else if peak > -3.0 {
                findings.push(finding(
                    "warn",
                    "peak_above_minus_3db",
                    &strip.key,
                    &strip.name,
                    format!("peak at {} (above -3 dB){age_note}", db_text(peak)),
                ));
            }
        }
        let phantom_advertised =
            caps_param(caps, "phantom").is_some_and(|def| def_applies(def, strip));
        if phantom_advertised && values.get("phantom").and_then(Value::as_bool) == Some(true) {
            match series {
                Some((stats, _)) => {
                    let peak = stats.peak_db().unwrap_or(FLOOR_DB);
                    if peak < FLOOR_DB {
                        let age = stats.age_ms(now).filter(|age| *age > STALE_MS);
                        findings.push(finding(
                            "warn",
                            "phantom_no_signal",
                            &strip.key,
                            &strip.name,
                            format!(
                                "phantom power is on without input signal{}",
                                age.map(|age| format!(" (reading age {age} ms)"))
                                    .unwrap_or_default()
                            ),
                        ));
                    }
                }
                None => push_not_checked(
                    &mut not_checked,
                    "phantom_no_signal",
                    "provider has no meter for a strip with phantom power on",
                ),
            }
        } else if !phantom_advertised {
            push_not_checked(
                &mut not_checked,
                "phantom_no_signal",
                "provider does not advertise phantom power on all strips",
            );
        }
    }

    let output_targets: Vec<String> = if !sample.output_targets.is_empty() {
        sample.output_targets.clone()
    } else {
        frame(initial, "state")
            .and_then(|state| state["output_meter_targets"].as_array())
            .map(|targets| {
                targets
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    for target in output_targets {
        if let Some(stats) = sample.outputs.get(&target) {
            let peak = stats.peak_db().unwrap_or(FLOOR_DB);
            let age_note = stats
                .fresh_age(now)
                .map(|age| format!(" (reading age {age} ms)"))
                .unwrap_or_default();
            if peak >= 0.0 {
                findings.push(finding(
                    "critical",
                    "peak_at_0db",
                    &target,
                    &target,
                    format!("output peak at {} (0 dB or above){age_note}", db_text(peak)),
                ));
            } else if peak > -3.0 {
                findings.push(finding(
                    "warn",
                    "peak_above_minus_3db",
                    &target,
                    &target,
                    format!("output peak at {} (above -3 dB){age_note}", db_text(peak)),
                ));
            }
        }
    }

    let (main_muted, _) = main_state(initial, &infos, law);
    match main_muted {
        Some(true) => findings.push(finding(
            "warn",
            "main_muted",
            "main",
            "Main",
            "main output is muted",
        )),
        Some(false) => {}
        None => push_not_checked(
            &mut not_checked,
            "main_muted",
            "main mute state was not observed",
        ),
    }

    let mut names: HashMap<String, Vec<&StripInfo>> = HashMap::new();
    for strip in &infos {
        let folded = fold_text(&strip.name);
        if folded.is_empty() {
            continue;
        }
        names.entry(folded).or_default().push(strip);
    }
    for group in names.values().filter(|group| group.len() > 1) {
        let first = group[0];
        for strip in group.iter().skip(1) {
            findings.push(finding(
                "warn",
                "duplicate_name",
                &strip.key,
                &strip.name,
                format!(
                    "same name as {} ({})",
                    first.name, first.key
                ),
            ));
        }
    }

    let mut solos: HashMap<u16, bool> = HashMap::new();
    for strip in &infos {
        if let Some(solo) = values_by_key
            .get(&strip.key)
            .and_then(|values| values.get("solo"))
            .and_then(Value::as_bool)
        {
            solos.insert(strip.ch, solo);
        }
    }
    for item in initial {
        if item["type"] == "solo" {
            if let (Some(ch), Some(soloed)) = (
                item["ch"].as_u64().and_then(|ch| u16::try_from(ch).ok()),
                item["soloed"].as_bool(),
            ) {
                solos.insert(ch, soloed);
            }
        }
    }
    if solos.is_empty() {
        let reason = if caps["groups"]["clear_solo_scope"].is_null() {
            "provider does not advertise solo state"
        } else {
            "no per-strip solo state was observed"
        };
        push_not_checked(&mut not_checked, "solo", reason);
    } else {
        for (ch, soloed) in solos {
            if !soloed {
                continue;
            }
            if let Some(strip) = strip_for_ch(ch) {
                findings.push(finding(
                    "warn",
                    "solo_on",
                    &strip.key,
                    &strip.name,
                    "solo is still on",
                ));
            }
        }
    }

    let advertised_groups = caps["groups"]["mute_groups"].as_u64().unwrap_or(0);
    if advertised_groups == 0 {
        push_not_checked(
            &mut not_checked,
            "mute_groups",
            "provider does not advertise mute groups",
        );
    } else {
        let mut groups: HashMap<u8, bool> = HashMap::new();
        for item in initial {
            if item["type"] == "mute_group" {
                if let (Some(group), Some(muted)) = (
                    item["group"].as_u64().and_then(|value| u8::try_from(value).ok()),
                    item["muted"].as_bool(),
                ) {
                    groups.insert(group, muted);
                }
            }
        }
        if groups.is_empty() {
            push_not_checked(
                &mut not_checked,
                "mute_groups",
                "no mute-group state was observed",
            );
        }
        for (group, muted) in groups {
            if !muted {
                continue;
            }
            let (_, name) = mute_group_info(initial, group);
            let name = name.unwrap_or_else(|| group_label(group));
            findings.push(finding(
                "warn",
                "mute_group_active",
                &format!("mgroup/{:02}", group + 1),
                &name,
                "mute group is active",
            ));
        }
    }

    if !dynamics_ok {
        push_not_checked(
            &mut not_checked,
            "compressor_reduction",
            "provider does not advertise dynamics meters",
        );
    } else {
        let mut any = false;
        for (ch, stats) in &sample.comp {
            let Some(average) = stats.average() else {
                continue;
            };
            any = true;
            if average > 12.0 {
                let (key, name) = match strip_for_ch(*ch) {
                    Some(strip) => (strip.key, strip.name),
                    None => (format!("ch/{:02}", *ch + 1), format!("Channel {}", *ch + 1)),
                };
                findings.push(finding(
                    "warn",
                    "comp_reduction_high",
                    &key,
                    &name,
                    format!(
                        "average compressor reduction {} is above 12 dB",
                        db_text(average)
                    ),
                ));
            }
        }
        if !any {
            push_not_checked(
                &mut not_checked,
                "compressor_reduction",
                "no compressor reduction meter arrived",
            );
        }
    }
    if !infos
        .iter()
        .any(|strip| strip_series(sample, caps, strip.ch).is_some())
    {
        push_not_checked(&mut not_checked, "meters", "provider sent no strip meter frames");
    }
    push_not_checked(
        &mut not_checked,
        "tone_balance",
        "no tonal or balance judgement is made",
    );
    let mut out = serde_json::Map::new();
    out.insert("findings".into(), json!(findings));
    out.insert("not_checked".into(), json!(not_checked));
    Ok(Value::Object(out))
}
