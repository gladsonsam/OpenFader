//! Explicit mappings for providers that implement the canonical aux/FX sends.
//! Consumers use destination identity rather than guessing from driver names.
use super::SendDestination;

pub(super) fn legacy_send_destination(
    slot: u16,
    auxes: u16,
    effects: u16,
) -> Option<SendDestination> {
    let (family, label, index) = match slot {
        0 => return None,
        n if n <= auxes => ("bus", "Aux", n),
        n if n <= auxes + effects => ("fx", "FX", n - auxes),
        _ => return None,
    };
    Some(SendDestination {
        master_key: None,
        key: format!("{family}/{index:02}"),
        label: format!("{label} {index}"),
        stereo: false,
        allow_self: true,
    })
}

/// Recall group of an `auxN_*`, `fxN_*` or `sendN_*` id on these providers.
pub(super) fn legacy_recall_group(param: &str, auxes: u16, effects: u16) -> Option<&'static str> {
    let (head, _) = param.split_once('_')?;
    let split = head.find(|c: char| c.is_ascii_digit())?;
    let number: u16 = head[split..].parse().ok()?;
    match &head[..split] {
        "aux" if (1..=auxes).contains(&number) => Some("sends_bus"),
        "fx" if (1..=effects).contains(&number) => Some("sends_fx"),
        "send" if (1..=auxes).contains(&number) => Some("sends_bus"),
        "send" if (auxes + 1..=auxes + effects).contains(&number) => Some("sends_fx"),
        _ => None,
    }
}
