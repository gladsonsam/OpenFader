//! Fader and send writes with before/after readback and history entries.
use super::history::History;
use super::names::{fold_text, resolve_destination, resolve_strip, StripInfo};
use super::read::{
    level_db, param_choices, param_from_frames, params_for_strip, round_position, send_capability,
    send_state, strip_position,
};
use super::*;
use openfader_core::FaderLaw;

#[allow(clippy::too_many_arguments)]
pub(super) async fn apply_fader(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    law: Option<FaderLaw>,
    history: &History,
    (driver, epoch): (&str, u64),
    id: &str,
    request: &Value,
    made_at: Instant,
    turn: &Turn,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
    let fade_ms = fade_ms(args)?;
    let strip = resolve_strip(initial, text(args, "target")?)?;
    let forms = ["value", "db", "change_db"]
        .into_iter()
        .filter(|key| args.get(*key).is_some())
        .count();
    anyhow::ensure!(forms == 1, "Supply exactly one of value, db or change_db.");
    let values = params_for_strip(initial, &strip);
    let before_position = strip_position(initial, &strip, Some(&values))
        .ok_or_else(|| anyhow::anyhow!("Current fader position is unknown"))?;
    let before_db = level_db(law, Some(before_position));
    let requested_position = if let Some(value) = args["value"].as_f64() {
        anyhow::ensure!(value.is_finite(), "value must be finite");
        value as f32
    } else if let Some(db) = args["db"].as_f64() {
        anyhow::ensure!(db.is_finite(), "db must be finite");
        let law = law
            .ok_or_else(|| anyhow::anyhow!("This provider has no fader law; use value 0..1."))?;
        law.db_to_position(db as f32)?
    } else {
        let delta = args["change_db"]
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("change_db must be a number"))? as f32;
        anyhow::ensure!(delta.is_finite(), "change_db must be finite");
        let law = law
            .ok_or_else(|| anyhow::anyhow!("This provider has no fader law; use value 0..1."))?;
        let before = before_db.ok_or_else(|| {
            anyhow::anyhow!("The fader is off; set db or value instead of change_db.")
        })?;
        law.db_to_position(before as f32 + delta)?
    };
    anyhow::ensure!(
        requested_position.is_finite() && (0.0..=1.0).contains(&requested_position),
        "fader position out of range 0..1"
    );
    let command = if fade_ms > 0 {
        json!({"cmd":"level_fade","request_id":id,"driver":driver,"epoch":epoch,
            "key":strip.key,"level":requested_position,"fade_ms":fade_ms})
    } else if strip.key == "main" {
        json!({"cmd":"main_fader","value":requested_position})
    } else {
        let mut command =
            json!({"cmd":"fader","ch":strip.ch,"key":strip.key,"value":requested_position});
        if let Some(relationship) = engine.output_relationship(&strip.key) {
            command["output_relationship"] = json!(relationship);
        }
        command
    };
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    *dispatched = true;
    let mut frames = send(engine, client, command, epoch, made_at).await?;
    if let Some(answer) = not_sent(id, &frames) {
        return Ok(answer);
    }
    if fade_ms > 0 {
        turn.given();
        let end = arrival(client, &mut frames, "level_fade_result", request, id)
            .await
            .ok_or_else(|| anyhow::anyhow!("Fade result missing; inspect state"))?;
        let error = match end["status"].as_str() {
            Some("arrived") => None,
            Some("taken") => Some("Somebody moved the fader or ended the fade"),
            _ => Some(end["message"].as_str().unwrap_or("The fade ended early")),
        };
        if let Some(error) = error {
            let refused = end["status"] == "refused";
            let status = if refused { "rejected" } else { "uncertain" };
            return Ok(receipt(id, status, end.clone(), Some(error.into())));
        }
    }
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed during operation; inspect state"
    );
    let after_position = strip_position(&frames, &strip, None);
    let after_db = level_db(law, after_position);
    let authority = param_from_frames(&frames, &strip, "fader")
        .and_then(|(_, authority)| authority);
    let mut before = serde_json::Map::new();
    if let Some(db) = before_db {
        before.insert("db".into(), json!(db));
    }
    before.insert(
        "position".into(),
        json!(round_position(before_position)),
    );
    let after = match after_position {
        Some(position) => {
            let mut row = serde_json::Map::new();
            if let Some(db) = after_db {
                row.insert("db".into(), json!(db));
            }
            row.insert("position".into(), json!(round_position(position)));
            Value::Object(row)
        }
        None => Value::Null,
    };
    history::record(
        history,
        id,
        "fader",
        &strip.key,
        "fader",
        Some(json!(before_position)),
        after_position.map(|position| json!(position)),
        epoch,
    );
    let mut result = serde_json::Map::new();
    result.insert("target".into(), json!(strip.key));
    result.insert("before".into(), Value::Object(before));
    result.insert("after".into(), after);
    if let Some(authority) = authority {
        result.insert("authority".into(), json!(authority));
    }
    result.insert("hardware_verified".into(), json!(false));
    Ok(receipt(id, "completed", Value::Object(result), None))
}

fn resolve_tap(def: &Value, tap: &Value) -> anyhow::Result<Value> {
    let choices = param_choices(def);
    if let Some(number) = tap.as_f64() {
        anyhow::ensure!(number.is_finite(), "tap must be finite");
        if !choices.is_empty() {
            if let Some((value, _)) = choices
                .iter()
                .find(|(value, _)| (*value - number).abs() < 1e-4)
            {
                return Ok(json!(value));
            }
            let listed: Vec<String> = choices
                .iter()
                .map(|(value, label)| format!("{label} ({value})"))
                .collect();
            anyhow::bail!(
                "Tap {number} is not a choice; use one of: {}",
                listed.join(", ")
            );
        }
        let min = def["min"].as_f64();
        let max = def["max"].as_f64();
        if min.is_some_and(|min| number < min) || max.is_some_and(|max| number > max) {
            anyhow::bail!("Tap {number} is outside the advertised range.");
        }
        return Ok(json!(number));
    }
    let Some(label) = tap.as_str() else {
        anyhow::bail!("tap must be a choice number or label");
    };
    anyhow::ensure!(!choices.is_empty(), "This provider offers no tap choices.");
    let folded = fold_text(label);
    let exact: Vec<&(f64, String)> = choices
        .iter()
        .filter(|(_, name)| fold_text(name) == folded)
        .collect();
    if exact.len() == 1 {
        return Ok(json!(exact[0].0));
    }
    if exact.is_empty() {
        let partial: Vec<&(f64, String)> = choices
            .iter()
            .filter(|(_, name)| fold_text(name).contains(folded.as_str()))
            .collect();
        if partial.len() == 1 {
            return Ok(json!(partial[0].0));
        }
        if partial.len() > 1 {
            let listed: Vec<String> = partial
                .iter()
                .map(|(value, name)| format!("{name} ({value})"))
                .collect();
            anyhow::bail!("Tap {label:?} matches several choices: {}", listed.join(", "));
        }
    }
    let listed: Vec<String> = choices
        .iter()
        .map(|(value, name)| format!("{name} ({value})"))
        .collect();
    anyhow::bail!(
        "Tap {label:?} is not a choice; use one of: {}",
        listed.join(", ")
    );
}

fn within_bounds(def: &Value, value: f64, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(value.is_finite(), "{what} must be finite");
    let unit = def["unit"].as_str().unwrap_or("");
    if let Some(min) = def["min"].as_f64() {
        anyhow::ensure!(value >= min, "{what} {value} is below {min} {unit}");
    }
    if let Some(max) = def["max"].as_f64() {
        anyhow::ensure!(value <= max, "{what} {value} is above {max} {unit}");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn apply_send(
    engine: &Engine,
    client: &mut ClientHandle,
    initial: &[Value],
    caps: &Value,
    history: &History,
    epoch: u64,
    id: &str,
    request: &Value,
    made_at: Instant,
    dispatched: &mut bool,
) -> anyhow::Result<Value> {
    let args = &request["args"];
    let strip: StripInfo = resolve_strip(initial, text(args, "target")?)?;
    let dest = resolve_destination(initial, text(args, "destination")?)?;
    anyhow::ensure!(
        !(args.get("db").is_some() && args.get("change_db").is_some()),
        "Supply db or change_db, not both."
    );
    let has_level = args.get("db").is_some() || args.get("change_db").is_some();
    let has_on = args.get("on").is_some();
    let has_tap = args.get("tap").is_some();
    anyhow::ensure!(
        has_level || has_on || has_tap,
        "Supply at least one of db, change_db, on or tap."
    );
    let values = params_for_strip(initial, &strip);
    let before = send_state(caps, &strip, dest.slot, &values);
    let mut edits: Vec<(String, Value)> = Vec::new();
    if has_level {
        let def = send_capability(caps, &strip, dest.slot, "level").ok_or_else(|| {
            anyhow::anyhow!(
                "Strip {} has no send to {} ({}).",
                strip.key,
                dest.name,
                dest.key
            )
        })?;
        let level = if let Some(db) = args["db"].as_f64() {
            db
        } else {
            let delta = args["change_db"]
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("change_db must be a number"))?;
            let field = format!("send{}_level", dest.slot);
            let current = values
                .get(&field)
                .and_then(Value::as_f64)
                .ok_or_else(|| {
                    anyhow::anyhow!("Current send level is unknown; set db instead of change_db.")
                })?;
            current + delta
        };
        within_bounds(def, level, "Send level")?;
        edits.push((format!("send{}_level", dest.slot), json!(level)));
    }
    if has_on {
        send_capability(caps, &strip, dest.slot, "on").ok_or_else(|| {
            anyhow::anyhow!("This mixer does not let this send be switched on or off.")
        })?;
        let on = args["on"]
            .as_bool()
            .ok_or_else(|| anyhow::anyhow!("on must be a boolean"))?;
        edits.push((format!("send{}_on", dest.slot), json!(on)));
    }
    if has_tap {
        let def = send_capability(caps, &strip, dest.slot, "tap").ok_or_else(|| {
            anyhow::anyhow!("This mixer does not offer a tap choice for this send.")
        })?;
        let tap = resolve_tap(def, &args["tap"])?;
        edits.push((format!("send{}_tap", dest.slot), tap));
    }
    anyhow::ensure!(
        engine.connection_generation() == epoch,
        "Mixer session changed before dispatch"
    );
    anyhow::ensure!(!late(request), LATE);
    let mut after_values = values.clone();
    for (field, _) in &edits {
        after_values.remove(field);
    }
    let mut any_verified = false;
    let mut any_accepted = false;
    let mut applied = false;
    for (field, value) in &edits {
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed before dispatch"
        );
        let mut command =
            json!({"cmd":"param","ch":strip.ch,"key":strip.key,"field":field,"value":value});
        if let Some(relationship) = engine.output_relationship(&strip.key) {
            command["output_relationship"] = json!(relationship);
        }
        *dispatched = true;
        let frames = send(engine, client, command, epoch, made_at).await?;
        if let Some(answer) = not_sent(id, &frames) {
            if !applied {
                return Ok(answer);
            }
            let after = send_state(caps, &strip, dest.slot, &after_values);
            return Ok(receipt(
                id,
                "uncertain",
                json!({
                    "target": strip.key,
                    "destination": dest.key,
                    "destination_name": dest.name,
                    "before": before,
                    "after": after,
                    "hardware_verified": false,
                }),
                Some("A later send change was not sent; inspect state.".into()),
            ));
        }
        anyhow::ensure!(
            engine.connection_generation() == epoch,
            "Mixer session changed during operation; inspect state"
        );
        let readback = param_from_frames(&frames, &strip, field);
        let authority = readback.as_ref().and_then(|(_, authority)| authority.clone());
        if let Some((actual, _)) = &readback {
            after_values.insert(field.clone(), actual.clone());
        }
        history::record(
            history,
            id,
            "send",
            &strip.key,
            field,
            values.get(field).cloned(),
            readback.map(|(value, _)| value),
            epoch,
        );
        match authority.as_deref() {
            Some("verified") => any_verified = true,
            Some("accepted") => any_accepted = true,
            _ => {}
        }
        applied = true;
    }
    let after = send_state(caps, &strip, dest.slot, &after_values);
    let authority = if any_accepted {
        Some("accepted")
    } else if any_verified {
        Some("verified")
    } else {
        None
    };
    let mut result = serde_json::Map::new();
    result.insert("target".into(), json!(strip.key));
    result.insert("destination".into(), json!(dest.key));
    result.insert("destination_name".into(), json!(dest.name));
    result.insert("label".into(), json!(dest.label));
    result.insert("before".into(), before);
    result.insert("after".into(), after);
    if let Some(authority) = authority {
        result.insert("authority".into(), json!(authority));
    }
    result.insert("hardware_verified".into(), json!(false));
    Ok(receipt(id, "completed", Value::Object(result), None))
}
