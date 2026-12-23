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
