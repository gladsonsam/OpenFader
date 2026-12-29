//! Compact read answers built from the host's observed frames.
use super::names::{
    build_destinations, build_strip_infos, fold_text, resolve_strip, strip_is_named,
    DestinationInfo, StripInfo,
};
use super::*;
use openfader_core::FaderLaw;
use std::collections::BTreeMap;

pub(super) fn round_db(value: f32) -> f64 {
    let rounded = (f64::from(value) * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

pub(super) fn round_position(value: f32) -> f64 {
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

pub(super) fn caps_param<'a>(caps: &'a Value, id: &str) -> Option<&'a Value> {
    caps["params"]
        .as_array()?
        .iter()
        .find(|def| def["id"].as_str() == Some(id))
}

pub(super) fn def_applies(def: &Value, strip: &StripInfo) -> bool {
    let mut has_keys = false;
    if let Some(presentations) = def["presentations"].as_array() {
        for presentation in presentations {
            if let Some(keys) = presentation["applicable_strip_keys"].as_array() {
                has_keys = true;
                if keys
                    .iter()
                    .any(|key| key.as_str() == Some(strip.key.as_str()))
                {
                    return true;
                }
            }
        }
    }
    if has_keys {
        return false;
    }
    match def["scopes"].as_array() {
        Some(scopes) => scopes.iter().filter_map(Value::as_str).any(|scope| {
            scope == strip.kind
                || scope.strip_prefix("family:") == Some(strip.family_key.as_str())
                || scope.strip_prefix("strip:") == Some(strip.key.as_str())
        }),
        None => true,
    }
}

fn setting_def<'a>(caps: &'a Value, strip: &StripInfo, id: &str) -> Option<&'a Value> {
    caps_param(caps, id).filter(|def| def_applies(def, strip))
}

pub(super) fn send_capability<'a>(
    caps: &'a Value,
    strip: &StripInfo,
    slot: u16,
    leaf: &str,
) -> Option<&'a Value> {
    let id = format!("send{slot}_{leaf}");
    setting_def(caps, strip, &id)
}

pub(super) fn param_choices(def: &Value) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    if let Some(presentations) = def["presentations"].as_array() {
        for presentation in presentations {
            for key in ["choices", "value_labels"] {
                if let Some(rows) = presentation[key].as_array() {
                    for row in rows {
                        if let (Some(value), Some(label)) =
                            (row["value"].as_f64(), row["label"].as_str())
                        {
                            if !out.iter().any(|(seen, seen_label)| {
                                (*seen - value).abs() < 1e-4 && seen_label.as_str() == label
                            }) {
                                out.push((value, label.to_owned()));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn choice_label(choices: &[(f64, String)], value: f64) -> Option<String> {
    choices
        .iter()
        .find(|(choice, _)| (*choice - value).abs() < 1e-4)
        .map(|(_, label)| label.clone())
}

fn choices_json(choices: &[(f64, String)]) -> Vec<Value> {
    choices
        .iter()
        .map(|(value, label)| json!({"value": value, "label": label}))
        .collect()
}

fn param_value_entry(def: &Value, value: Option<&Value>) -> Option<Value> {
    let raw = value?;
    if raw.is_null() {
        return None;
    }
    let kind = def["kind"].as_str().unwrap_or("");
    if kind == "bool" || kind == "text" {
        return Some(raw.clone());
    }
    if kind == "enum" {
        if let Some(number) = raw.as_f64() {
            if let Some(label) = choice_label(&param_choices(def), number) {
                return Some(json!({"value": raw, "label": label}));
            }
        }
        return Some(raw.clone());
    }
    let unit = def["unit"].as_str();
    let value_json = if unit == Some("dB") {
        raw.as_f64()
            .map(|number| json!(round_db(number as f32)))
            .unwrap_or_else(|| raw.clone())
    } else {
        raw.clone()
    };
    let mut out = serde_json::Map::new();
    out.insert("value".into(), value_json);
    if let Some(unit) = unit {
        out.insert("unit".into(), json!(unit));
    }
    Some(Value::Object(out))
}

pub(super) fn params_for_strip(frames: &[Value], strip: &StripInfo) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for item in frames {
        let matches = item["ch"].as_u64() == Some(u64::from(strip.ch))
            || item["key"].as_str() == Some(strip.key.as_str());
        if !matches {
            continue;
        }
        match item["type"].as_str() {
            Some("params") => {
                if let Some(values) = item["values"].as_object() {
                    for (key, value) in values {
                        out.insert(key.clone(), value.clone());
                    }
                }
            }
            Some("param") => {
                if let (Some(field), Some(value)) = (item["field"].as_str(), item.get("value")) {
                    out.insert(field.to_owned(), value.clone());
                }
            }
            Some("param_invalidated") => {
                if let Some(fields) = item["fields"].as_array() {
                    for field in fields.iter().filter_map(Value::as_str) {
                        out.remove(field);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn state_strip<'a>(frames: &'a [Value], strip: &StripInfo) -> Option<&'a Value> {
    frame(frames, "state")
        .and_then(|state| state["strips"].as_array())
        .and_then(|strips| {
            strips.iter().find(|row| {
                row["key"].as_str() == Some(strip.key.as_str())
                    || row["ch"].as_u64() == Some(u64::from(strip.ch))
            })
        })
}

/// Latest fader position in frames, from readback parameters or state.
pub(super) fn strip_position(
    frames: &[Value],
    strip: &StripInfo,
    values: Option<&BTreeMap<String, Value>>,
) -> Option<f32> {
    if let Some(value) = param_from_frames(frames, strip, "fader")
        .and_then(|(value, _)| value.as_f64())
    {
        return Some(value as f32);
    }
    if strip.key == "main" {
        if let Some(value) = frame(frames, "state").and_then(|state| state["main_fader"].as_f64()) {
            return Some(value as f32);
        }
    }
    if let Some(value) = state_strip(frames, strip).and_then(|row| row["fader"].as_f64()) {
        return Some(value as f32);
    }
    if strip.key == "main" {
        if let Some(value) = frame(frames, "main").and_then(|main| main["fader"].as_f64()) {
            return Some(value as f32);
        }
    }
    values
        .and_then(|values| values.get("fader"))
        .and_then(Value::as_f64)
        .map(|value| value as f32)
}

pub(super) fn strip_muted(
    frames: &[Value],
    strip: &StripInfo,
    values: &BTreeMap<String, Value>,
) -> Option<bool> {
    if let Some(value) = state_strip(frames, strip).and_then(|row| row["muted"].as_bool()) {
        return Some(value);
    }
    if strip.key == "main" {
        if let Some(value) = frame(frames, "main").and_then(|main| main["muted"].as_bool()) {
            return Some(value);
        }
    }
    values.get("mute").and_then(Value::as_bool)
}

pub(super) fn level_db(law: Option<FaderLaw>, position: Option<f32>) -> Option<f64> {
    law.zip(position)
        .and_then(|(law, position)| law.position_to_db(position).ok().flatten())
        .map(round_db)
}

pub(super) fn in_mute_group(frames: &[Value], strip: &StripInfo, group: u8) -> Option<bool> {
    frames.iter().rev().find_map(|item| {
        (item["type"] == "mute_group_assign"
            && item["ch"].as_u64() == Some(u64::from(strip.ch))
            && item["group"].as_u64() == Some(u64::from(group)))
        .then(|| item["member"].as_bool())
        .flatten()
    })
}

/// Mute groups and DCAs that mute a strip now. Providers that do not report
/// them leave the assignments and the master switches to compare.
pub(super) fn mute_holders(
    frames: &[Value],
    infos: &[StripInfo],
    strip: &StripInfo,
    values: &BTreeMap<String, Value>,
) -> (Vec<u8>, Vec<u16>) {
    if let Some(rows) = frame(frames, "group_mutes").and_then(|row| row["rows"].as_array()) {
        let row = rows
            .iter()
            .find(|row| row["ch"].as_u64() == Some(u64::from(strip.ch)));
        let list = |field: &str| {
            row.and_then(|row| row[field].as_array())
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect::<Vec<_>>()
        };
        return (
            list("groups").into_iter().filter_map(|id| u8::try_from(id).ok()).collect(),
            list("dcas").into_iter().filter_map(|id| u16::try_from(id).ok()).collect(),
        );
    }
    let mut active = BTreeMap::new();
    for item in frames.iter().filter(|item| item["type"] == "mute_group") {
        if let (Some(group), Some(muted)) = (
            item["group"].as_u64().and_then(|group| u8::try_from(group).ok()),
            item["muted"].as_bool(),
        ) {
            active.insert(group, muted);
        }
    }
    let groups = active
        .into_iter()
        .filter(|(group, muted)| *muted && in_mute_group(frames, strip, *group) == Some(true))
        .map(|(group, _)| group)
        .collect();
    let dcas = infos
        .iter()
        .filter(|row| row.kind == "dca")
        .enumerate()
        .filter(|(index, dca)| {
            values.get(&format!("dca{}_assign", index + 1)).and_then(Value::as_bool) == Some(true)
                && strip_muted(frames, dca, &params_for_strip(frames, dca)) == Some(true)
        })
        .map(|(_, dca)| dca.ch)
        .collect();
    (groups, dcas)
}

fn muted_by(
    frames: &[Value],
    infos: &[StripInfo],
    strip: &StripInfo,
    values: &BTreeMap<String, Value>,
) -> Value {
    let (groups, dcas) = mute_holders(frames, infos, strip, values);
    let groups: Vec<Value> = groups
        .into_iter()
        .map(|group| {
            let number = u16::from(group) + 1;
            let mut entry = json!({"group": number, "key": format!("mgroup/{number:02}")});
            let name = frames.iter().rev().find(|item| {
                item["type"] == "mute_group_name"
                    && item["group"].as_u64() == Some(u64::from(group))
            });
            if let Some(name) = name.and_then(|item| item["name"].as_str()) {
                entry["name"] = json!(name);
            }
            entry
        })
        .collect();
    let dcas: Vec<Value> = dcas
        .into_iter()
        .map(|ch| match infos.iter().find(|row| row.ch == ch) {
            Some(dca) => json!({"key": dca.key, "name": dca.name}),
            None => json!({"key": format!("dca/{ch:02}")}),
        })
        .collect();
    json!({"mute_groups": groups, "dcas": dcas})
}

pub(super) fn send_state(
    caps: &Value,
    strip: &StripInfo,
    slot: u16,
    values: &BTreeMap<String, Value>,
) -> Value {
    let mut out = serde_json::Map::new();
    if send_capability(caps, strip, slot, "level").is_some() {
        if let Some(value) = values
            .get(&format!("send{slot}_level"))
            .and_then(Value::as_f64)
        {
            out.insert("level_db".into(), json!(round_db(value as f32)));
        }
    }
    if send_capability(caps, strip, slot, "on").is_some() {
        if let Some(value) = values
            .get(&format!("send{slot}_on"))
            .and_then(Value::as_bool)
        {
            out.insert("on".into(), json!(value));
        }
    }
    if let Some(def) = send_capability(caps, strip, slot, "tap") {
        if let Some(raw) = values.get(&format!("send{slot}_tap")) {
            let tap = raw
                .as_f64()
                .and_then(|number| choice_label(&param_choices(def), number))
                .map(Value::String)
                .unwrap_or_else(|| raw.clone());
            out.insert("tap".into(), tap);
        }
    }
    Value::Object(out)
}

fn send_row(
    caps: &Value,
    strip: &StripInfo,
    dest: &DestinationInfo,
    values: &BTreeMap<String, Value>,
) -> Value {
    let mut row = serde_json::Map::new();
    row.insert("slot".into(), json!(dest.slot));
    row.insert("destination".into(), json!(dest.key));
    row.insert("destination_name".into(), json!(dest.name));
    row.insert("label".into(), json!(dest.label));
    let state = send_state(caps, strip, dest.slot, values);
    if let Some(state) = state.as_object() {
        for (key, value) in state {
            row.insert(key.clone(), value.clone());
        }
    }
    Value::Object(row)
}

fn read_overview(args: &Value, frames: &[Value], law: Option<FaderLaw>) -> anyhow::Result<Value> {
    let infos = build_strip_infos(frames);
    let caps = frame(frames, "caps");
    let info = frame(frames, "info");
    let link = frame(frames, "link");
    let model = info
        .and_then(|info| {
            info["model_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| info["model"].as_str())
        })
        .or_else(|| caps.and_then(|caps| caps["driver"].as_str()))
        .unwrap_or("unknown")
        .to_owned();
    let empty = BTreeMap::new();
    let main = infos.iter().find(|strip| strip.key == "main");
    let main_position = main
        .and_then(|strip| strip_position(frames, strip, Some(&empty)))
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
    let main_muted = main
        .and_then(|strip| strip_muted(frames, strip, &empty))
        .or_else(|| frame(frames, "main").and_then(|main| main["muted"].as_bool()));
    let filters: Vec<String> = args["kinds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(fold_text)
        .collect();
    let named_only = args["named_only"].as_bool().unwrap_or(false);
    let matches_kind = |strip: &StripInfo| -> bool {
        filters.is_empty()
            || filters.iter().any(|kind| {
                kind == &fold_text(&strip.kind)
                    || kind == &fold_text(&strip.family_key)
                    || strip.aliases.contains(kind)
            })
    };
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut strips = Vec::new();
    for strip in &infos {
        if !matches_kind(strip) {
            continue;
        }
        if named_only && !strip_is_named(strip) {
            continue;
        }
        *counts.entry(strip.kind.clone()).or_default() += 1;
        let values = params_for_strip(frames, strip);
        let mut row = serde_json::Map::new();
        row.insert("key".into(), json!(strip.key));
        row.insert("name".into(), json!(strip.name));
        row.insert(
            "muted".into(),
            json!(strip_muted(frames, strip, &values)),
        );
        if let Some(db) = level_db(law, strip_position(frames, strip, Some(&values))) {
            row.insert("level_db".into(), json!(db));
        }
        strips.push(Value::Object(row));
    }
    let mut main_obj = serde_json::Map::new();
    if let Some(db) = level_db(law, main_position) {
        main_obj.insert("db".into(), json!(db));
    }
    if let Some(position) = main_position {
        main_obj.insert("position".into(), json!(round_position(position)));
    }
    main_obj.insert("muted".into(), json!(main_muted));
    let mut out = serde_json::Map::new();
    if let Some(link) = link.and_then(|link| link["state"].as_str()) {
        out.insert("link".into(), json!(link));
    }
    if let Some(driver) = caps.and_then(|caps| caps["driver"].as_str()) {
        out.insert("driver".into(), json!(driver));
    }
    out.insert("model".into(), json!(model));
    if let Some(epoch) = frame(frames, "sync_epoch").and_then(|frame| frame.get("epoch")) {
        out.insert("epoch".into(), epoch.clone());
    }
    out.insert("main".into(), Value::Object(main_obj));
    out.insert("counts".into(), json!(counts));
    out.insert("strips".into(), json!(strips));
    Ok(Value::Object(out))
}

fn read_strip(args: &Value, frames: &[Value], law: Option<FaderLaw>) -> anyhow::Result<Value> {
    let strip = resolve_strip(frames, text(args, "target")?)?;
    let infos = build_strip_infos(frames);
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let values = params_for_strip(frames, &strip);
    let destinations = build_destinations(frames, &infos);
    let mut out = serde_json::Map::new();
    out.insert("key".into(), json!(strip.key));
    out.insert("name".into(), json!(strip.name));
    out.insert(
        "muted".into(),
        json!(strip_muted(frames, &strip, &values)),
    );
    out.insert("muted_by".into(), muted_by(frames, &infos, &strip, &values));
    let position = strip_position(frames, &strip, Some(&values));
    if let Some(position) = position {
        out.insert("position".into(), json!(round_position(position)));
    }
    if let Some(db) = level_db(law, position) {
        out.insert("level_db".into(), json!(db));
    }
    let mut sends = Vec::new();
    for dest in &destinations {
        if !dest.allow_self
            && (dest.key == strip.key || dest.master_key.as_deref() == Some(strip.key.as_str()))
        {
            continue;
        }
        if send_capability(caps, &strip, dest.slot, "level").is_none() {
            continue;
        }
        sends.push(send_row(caps, &strip, dest, &values));
    }
    if !sends.is_empty() {
        out.insert("sends".into(), json!(sends));
    }
    if let Some(def) = setting_def(caps, &strip, "gain") {
        if let Some(entry) = param_value_entry(def, values.get("gain")) {
            out.insert("gain".into(), entry);
        }
    }
    if let Some(def) = setting_def(caps, &strip, "phantom") {
        if let Some(entry) = param_value_entry(def, values.get("phantom")) {
            out.insert("phantom".into(), entry);
        }
    }
    let mut high_pass = serde_json::Map::new();
    if let Some(def) = setting_def(caps, &strip, "hpf_on") {
        if let Some(entry) = param_value_entry(def, values.get("hpf_on")) {
            high_pass.insert("on".into(), entry);
        }
    }
    if let Some(def) = setting_def(caps, &strip, "hpf_freq") {
        if let Some(entry) = param_value_entry(def, values.get("hpf_freq")) {
            high_pass.insert("frequency".into(), entry);
        }
    }
    if let Some(def) = setting_def(caps, &strip, "hpf_slope") {
        if let Some(entry) = param_value_entry(def, values.get("hpf_slope")) {
            high_pass.insert("slope".into(), entry);
        }
    }
    if !high_pass.is_empty() {
        out.insert("high_pass".into(), Value::Object(high_pass));
    }
    let mut eq = serde_json::Map::new();
    if let Some(def) = setting_def(caps, &strip, "eq_on") {
        if let Some(entry) = param_value_entry(def, values.get("eq_on")) {
            eq.insert("on".into(), entry);
        }
    }
    let mut bands = Vec::new();
    for band in 1..=6u16 {
        let prefix = format!("eq{band}_");
        let mut row = serde_json::Map::new();
        for (suffix, name) in [
            ("type", "type"),
            ("freq", "frequency"),
            ("gain", "gain"),
            ("q", "q"),
        ] {
            let id = format!("{prefix}{suffix}");
            if let Some(def) = setting_def(caps, &strip, &id) {
                if let Some(entry) = param_value_entry(def, values.get(&id)) {
                    row.insert(name.into(), entry);
                }
            }
        }
        if !row.is_empty() {
            row.insert("band".into(), json!(band));
            bands.push(Value::Object(row));
        }
    }
    if !bands.is_empty() {
        eq.insert("bands".into(), json!(bands));
    }
    if !eq.is_empty() {
        out.insert("eq".into(), Value::Object(eq));
    }
    for (section, prefix) in [("gate", "gate_"), ("compressor", "comp_")] {
        let mut body = serde_json::Map::new();
        if let Some(defs) = caps["params"].as_array() {
            for def in defs {
                let Some(id) = def["id"].as_str() else {
                    continue;
                };
                if !id.starts_with(prefix) || !def_applies(def, &strip) {
                    continue;
                }
                if let Some(entry) = param_value_entry(def, values.get(id)) {
                    body.insert(id.to_owned(), entry);
                }
            }
        }
        if !body.is_empty() {
            out.insert(section.into(), Value::Object(body));
        }
    }
    Ok(Value::Object(out))
}

fn describe_matches(def: &Value, choices: &[(f64, String)], word: &str) -> bool {
    let id = fold_text(def["id"].as_str().unwrap_or(""));
    let expanded = id
        .replace("thr", "threshold")
        .replace("att", "attack")
        .replace("rel", "release")
        .replace("freq", "frequency");
    let label = fold_text(def["label"].as_str().unwrap_or(""));
    let mut haystack = format!("{id} {expanded} {label}");
    for (_, label) in choices {
        haystack.push(' ');
        haystack.push_str(&fold_text(label));
    }
    if haystack.contains(word) {
        return true;
    }
    let synonyms: &[&str] = match word {
        "high pass" | "highpass" | "hpf" | "low cut" => &["hpf_"],
        "compressor" | "comp" | "dynamics" => &["comp_"],
        "gate" | "expander" => &["gate_"],
        "equalizer" | "equalisers" | "equaliser" | "eq" => &["eq_"],
        "send" | "sends" | "aux" | "auxiliary" => &["send", "aux", "fx"],
        "phantom" | "48v" => &["phantom"],
        "preamp" | "gain" => &["gain"],
        _ => &[],
    };
    synonyms.iter().any(|synonym| id.contains(synonym))
}

fn read_describe(args: &Value, frames: &[Value]) -> anyhow::Result<Value> {
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let query = args.get("query").and_then(Value::as_str);
    let word = query
        .map(|query| {
            fold_text(query)
                .replace(['-', '_'], " ")
                .trim()
                .to_owned()
        })
        .filter(|word| !word.is_empty());
    let strip = match args.get("target").and_then(Value::as_str) {
        Some(target) => Some(resolve_strip(frames, target)?),
        None => None,
    };
    let brief = word.is_none() && strip.is_none();
    let mut settings = Vec::new();
    for def in caps["params"].as_array().into_iter().flatten() {
        if let Some(strip) = &strip {
            if !def_applies(def, strip) {
                continue;
            }
        }
        let choices = param_choices(def);
        if let Some(word) = &word {
            if !describe_matches(def, &choices, word) {
                continue;
            }
        }
        let mut row = serde_json::Map::new();
        row.insert("id".into(), def["id"].clone());
        if !def["label"].is_null() {
            row.insert("label".into(), def["label"].clone());
        }
        if !brief {
            if !def["kind"].is_null() {
                row.insert("kind".into(), def["kind"].clone());
            }
            if !def["unit"].is_null() {
                row.insert("unit".into(), def["unit"].clone());
            }
            if !def["min"].is_null() {
                row.insert("min".into(), def["min"].clone());
            }
            if !def["max"].is_null() {
                row.insert("max".into(), def["max"].clone());
            }
            if !def["default"].is_null() {
                row.insert("default".into(), def["default"].clone());
            }
            row.insert("choices".into(), json!(choices_json(&choices)));
            if let Some(scopes) = def["scopes"].as_array() {
                row.insert("kinds".into(), json!(scopes));
            }
            if let Some(destination) =
                def["presentations"].as_array().and_then(|presentations| {
                    presentations
                        .iter()
                        .find_map(|presentation| presentation.get("destination"))
                })
            {
                row.insert("destination".into(), destination.clone());
            }
        }
        settings.push(Value::Object(row));
    }
    let mut out = serde_json::Map::new();
    if let Some(strip) = strip {
        out.insert("target".into(), json!(strip.key));
    }
    if let Some(query) = query {
        out.insert("query".into(), json!(query));
    }
    out.insert("settings".into(), json!(settings));
    Ok(Value::Object(out))
}

fn read_sends(args: &Value, frames: &[Value]) -> anyhow::Result<Value> {
    let caps = frame(frames, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let infos = build_strip_infos(frames);
    let destinations = build_destinations(frames, &infos);
    let target = args.get("target").and_then(Value::as_str);
    let destination = args.get("destination").and_then(Value::as_str);
    anyhow::ensure!(
        target.is_some() != destination.is_some(),
        "Supply exactly one of destination or target."
    );
    if let Some(target) = target {
        let strip = resolve_strip(frames, target)?;
        let values = params_for_strip(frames, &strip);
        let mut rows = Vec::new();
        for dest in &destinations {
            if !dest.allow_self
                && (dest.key == strip.key
                    || dest.master_key.as_deref() == Some(strip.key.as_str()))
            {
                continue;
            }
            if send_capability(caps, &strip, dest.slot, "level").is_none() {
                continue;
            }
            rows.push(send_row(caps, &strip, dest, &values));
        }
        return Ok(json!({"target": strip.key, "name": strip.name, "sends": rows}));
    }
    let query = destination.ok_or_else(|| anyhow::anyhow!("destination is required"))?;
    let dest = super::names::resolve_destination(frames, query)?;
    let mut rows = Vec::new();
    for strip in &infos {
        if !dest.allow_self
            && (dest.key == strip.key
                || dest.master_key.as_deref() == Some(strip.key.as_str()))
        {
            continue;
        }
        if send_capability(caps, strip, dest.slot, "level").is_none() {
            continue;
        }
        let values = params_for_strip(frames, strip);
        let value = send_row(caps, strip, &dest, &values);
        let mut row = value.as_object().cloned().unwrap_or_default();
        row.remove("destination");
        row.remove("destination_name");
        row.remove("label");
        row.insert("target".into(), json!(strip.key));
        row.insert("name".into(), json!(strip.name));
        rows.push(Value::Object(row));
    }
    Ok(json!({
        "destination": dest.key,
        "destination_name": dest.name,
        "label": dest.label,
        "sends": rows,
    }))
}

pub(super) fn read_tool(
    action: &str,
    args: &Value,
    frames: &[Value],
    law: Option<FaderLaw>,
) -> anyhow::Result<Value> {
    match action {
        "overview" => read_overview(args, frames, law),
        "strip" => read_strip(args, frames, law),
        "describe" => read_describe(args, frames),
        "sends" => read_sends(args, frames),
        _ => anyhow::bail!("Unknown read action"),
    }
}

pub(super) fn param_from_frames(
    frames: &[Value],
    strip: &StripInfo,
    field: &str,
) -> Option<(Value, Option<String>)> {
    for item in frames.iter().rev() {
        if item["type"] != "param" {
            continue;
        }
        let matches_strip = item["key"].as_str() == Some(strip.key.as_str())
            || item["ch"].as_u64() == Some(u64::from(strip.ch));
        if !matches_strip || item["field"].as_str() != Some(field) {
            continue;
        }
        let Some(value) = item.get("value") else {
            continue;
        };
        return Some((value.clone(), item["authority"].as_str().map(str::to_owned)));
    }
    None
}
