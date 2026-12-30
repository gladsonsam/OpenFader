//! Where each track stands, and the reverb and delay around it.
use super::{db, half, lufs, pairs, power, MixPlan, Role, Studio, TrackMix, Whole};
use std::{collections::BTreeMap, io};

/// The reverb below the mix.
const REVERB_BELOW: f64 = 9.0;

/// Who stands where. What carries the song and the low end is in the middle.
pub(super) fn place_in_room(tracks: &mut [TrackMix], names: &[String]) {
    let pairs = pairs(tracks, names);
    for (left, right) in &pairs {
        tracks[*left].pan = -0.8;
        tracks[*right].pan = 0.8;
    }
    let single = |n: usize| !pairs.iter().any(|(a, b)| *a == n || *b == n);
    let count = |role: Role| {
        let same = |t: &&TrackMix| t.role == role && t.skipped.is_none() && single(t.track);
        tracks.iter().filter(same).count()
    };
    let has_guitars = count(Role::AcousticGuitar) + count(Role::ElectricGuitar) > 0;
    let numbers: BTreeMap<usize, usize> = [
        Role::BackingVocal,
        Role::AcousticGuitar,
        Role::ElectricGuitar,
        Role::Keys,
        Role::Other,
        Role::Cymbals,
        Role::Drums,
    ]
    .into_iter()
    .flat_map(|role| {
        let same = tracks
            .iter()
            .filter(move |t| t.role == role && t.skipped.is_none());
        let same: Vec<usize> = same.map(|t| t.track).filter(|t| single(*t)).collect();
        same.into_iter().enumerate().map(|(n, t)| (t, n))
    })
    .collect();
    let of = count(Role::BackingVocal);
    let (keys, drums) = (count(Role::Keys), count(Role::Drums));
    for track in tracks.iter_mut() {
        let Some(n) = numbers.get(&track.track) else {
            continue;
        };
        let side = if n % 2 == 0 { -1.0 } else { 1.0 };
        let out = (n / 2) as f64;
        track.pan = match track.role {
            Role::BackingVocal if of == 1 => 0.2,
            Role::BackingVocal => side * (0.3 + 0.15 * out).min(0.6),
            Role::AcousticGuitar => side * (0.45 + 0.2 * out).min(0.8),
            Role::ElectricGuitar => -side * (0.5 + 0.2 * out).min(0.8),
            // One keyboard gives the guitars the sides and stays near the middle.
            Role::Keys if keys == 1 => {
                if has_guitars {
                    -0.15
                } else {
                    0.0
                }
            }
            Role::Keys => side * 0.45,
            Role::Drums if drums > 1 => side * (0.2 + 0.15 * out).min(0.5),
            Role::Cymbals => side * 0.5,
            Role::Other => side * 0.35,
            _ => 0.0,
        };
    }
}

/// Reverb and delay as loud as they should be, whatever is sent there.
pub(super) fn settle_sends(plan: &mut MixPlan, studio: &Studio, whole: &Whole) -> io::Result<()> {
    let full = lufs(&whole.mix);
    let mut dry = plan.clone();
    for track in &mut dry.tracks {
        track.reverb_db = None;
    }
    let dry = lufs(&studio.whole(&dry)?.mix);
    let wet = db((power(full) - power(dry)).max(power(full) * 1e-3));
    let more = half((full - REVERB_BELOW - wet).clamp(-6.0, 6.0));
    for track in &mut plan.tracks {
        if let Some(send) = &mut track.reverb_db {
            *send = (*send + more).clamp(-40.0, 0.0);
        }
    }
    Ok(())
}
