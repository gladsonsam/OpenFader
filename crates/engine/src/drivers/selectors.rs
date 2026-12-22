//! Input selector state shared by the drivers with analog, USB and bank picks.

pub(super) fn soundcheck_key(key: &str, count: u16) -> anyhow::Result<(u16, usize)> {
    let parts: Vec<_> = key.split('/').collect();
    anyhow::ensure!(
        parts.len() == 3 && parts[0] == "input",
        "invalid routing key"
    );
    let channel: u16 = parts[1].parse()?;
    anyhow::ensure!(channel < count, "invalid input channel");
    let index = match parts[2] {
        "analog" => 0,
        "usb" => 1,
        "bank" => 2,
        _ => anyhow::bail!("invalid selector"),
    };
    Ok((channel, index))
}

pub(super) fn soundcheck_guard(
    state: &serde_json::Value,
    channel: u16,
    route: [i32; 3],
) -> anyhow::Result<()> {
    if !state.is_null() {
        let expected = &state["expected"][channel.to_string()];
        anyhow::ensure!(
            *expected == route_json(route),
            "routing conflict: input/{channel}"
        );
    }
    Ok(())
}

pub(super) fn soundcheck_update(
    state: &serde_json::Value,
    channel: u16,
    route: [i32; 3],
) -> serde_json::Value {
    let mut updated = state.clone();
    if !updated.is_null() {
        updated["expected"][channel.to_string()] = route_json(route);
    }
    updated
}

/// Captured guard and soundcheck expectation for one input selector triple.
pub(super) fn route_json([analog, usb, bank]: [i32; 3]) -> serde_json::Value {
    serde_json::json!({"analog": analog, "usb": usb, "bank": bank})
}
