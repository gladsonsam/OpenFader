//! Where a send goes. Sends 1 to 16 of an input are the buses. Sends 17 to 22 of
//! a bus or a main mix are matrices 1 to 6, so that one number always means the
//! same destination.

/// Send slot → `(key, label)`. Slots 1..=16 address bus 1..16, slots
/// 17..=22 address matrix 1..6; anything else is `None`.
pub fn send_destination(slot: u16) -> Option<(String, String)> {
    if (1..=16).contains(&slot) {
        return Some((format!("bus/{slot:02}"), format!("Bus {slot}")));
    }
    if (17..=22).contains(&slot) {
        let mtx = slot - 16;
        return Some((format!("mtx/{mtx:02}"), format!("Matrix {mtx}")));
    }
    None
}

/// Send level of an input in dB. The lowest one is off.
pub const LEVEL_DB: [f32; 2] = [-90., 10.];
pub const PAN: [f32; 2] = [-100., 100.];

/// Every send level above off, from the lowest up. The steps are whole
/// quarters of a dB.
pub fn level_steps() -> Vec<f32> {
    let last = crate::codec::LEVEL_WIRE_STEPS - 1;
    let level = |step: u32| crate::codec::fader_db(step as f32 / last as f32).ok();
    (1..=last)
        .filter_map(level)
        .map(|db| (db * 4.).round() / 4.)
        .collect()
}

/// The same steps as runs of equal ones, from off up: the level where a run
/// ends and how many steps it has. Empty for anything but a send level.
pub fn level_detents(param: &str) -> Vec<(f32, u16)> {
    match openfader_core::access::send_field(param) {
        Some(("send", _, "level")) => {
            vec![(-60., 10), (-30., 30), (-10., 40), (LEVEL_DB[1], 80)]
        }
        _ => Vec::new(),
    }
}

/// The tap that takes the signal from a group, see [`crate::addrs::SEND_TYPES`].
pub const GROUP_TAP: u16 = 5;

/// How an input feeds each bus. Pan and tap belong to a pair of buses, and are
/// kept with its first one.
pub fn mix_parts() -> Vec<openfader_core::mix_copy::SendParts> {
    let mix = |n: u16| {
        let first = (n - 1) / 2 * 2 + 1;
        let other = if n == first { n + 1 } else { first };
        openfader_core::mix_copy::SendParts {
            key: format!("bus/{n:02}"),
            level: format!("send{n}_level"),
            on: Some(format!("send{n}_on")),
            pan: (n == first).then(|| format!("send{n}_pan")),
            tap: Some(format!("send{first}_tap")),
            tap_with: vec![format!("bus/{other:02}")],
        }
    };
    (1..=16).map(mix).collect()
}
