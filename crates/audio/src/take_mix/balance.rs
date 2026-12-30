//! How loud each track is in the mix.
use super::{
    habit, half, is_low, is_vocal, loudness,
    role::Role,
    tone::{power, Bands, WHOLE},
    Part, TrackMix, LUFS,
};
use crate::take_check::db;
use std::collections::BTreeMap;

/// The lead against all others together while it sings, in dB. Bass and drums do
/// not count: they cover no words and follow the low end.
const LEAD_OVER_REST: f64 = 3.0;

/// Faders: each track at its usual place under the lead, then the lead over
/// all others together, then the low end as strong as in a finished mix.
pub(super) fn balance(tracks: &mut [TrackMix], parts: &[Vec<Part>]) {
    let used: Vec<usize> = (0..tracks.len())
        .filter(|n| tracks[*n].skipped.is_none())
        .collect();
    let blocks: BTreeMap<usize, Vec<f64>> = used
        .iter()
        .map(|n| {
            let all = parts[*n].iter().flat_map(|p| p.blocks.iter().copied());
            (*n, all.collect())
        })
        .collect();
    let own = |n: usize| db(loudness(&blocks[&n])).max(-90.0);
    let lead = used
        .iter()
        .copied()
        .filter(|n| tracks[*n].role == Role::LeadVocal)
        .max_by(|a, b| own(*a).total_cmp(&own(*b)));
    let backing = used
        .iter()
        .filter(|n| tracks[**n].role == Role::BackingVocal)
        .count();
    let mut gains: BTreeMap<usize, f64> = BTreeMap::new();
    for n in &used {
        let role = tracks[*n].role;
        let same = used.iter().filter(|m| tracks[**m].role == role).count();
        // Two of a kind share the place of one, but not all of it.
        let shared = 6.0 * (same as f64).log10();
        let crowd = if role == Role::BackingVocal && backing < 2 {
            1.0
        } else {
            0.0
        };
        gains.insert(*n, habit(role).level - shared + crowd - own(*n));
    }
    // Something that hardly sounds is not worth all of its noise.
    let anchor = lead.map_or_else(
        || {
            let sum: f64 = gains.values().sum();
            sum / gains.len().max(1) as f64
        },
        |n| gains[&n],
    );
    let made_up = |n: usize| tracks[n].comp.map_or(0.0, |c| c.makeup_db);
    let most = anchor + lead.map_or(3.0, made_up);
    let recorded = |n: usize| own(n) - made_up(n);
    for (n, gain) in &mut gains {
        // A mic that nobody used has only the sound of the others.
        let unused =
            is_vocal(tracks[*n].role) && lead.is_some_and(|l| recorded(*n) < recorded(l) - 15.0);
        let room = match tracks[*n].role {
            _ if unused => -6.0,
            role if is_low(role) => 14.0,
            _ => 6.0,
        };
        *gain = gain.min(most + room - made_up(*n));
    }
    let sum_of = |gains: &BTreeMap<usize, f64>, at: usize, who: &dyn Fn(usize) -> bool| -> f64 {
        used.iter()
            .filter(|n| who(**n))
            .map(|n| blocks[n].get(at).copied().unwrap_or(0.0) * power(gains[n]))
            .sum()
    };
    if let Some(lead) = lead {
        let over = loudness(&blocks[&lead]) * 0.25;
        let sung: Vec<usize> = (0..blocks[&lead].len())
            .filter(|at| blocks[&lead][*at] > over)
            .collect();
        let band = |n: usize| n != lead && !is_low(tracks[n].role);
        for _ in 0..3 {
            let voice: f64 = sung.iter().map(|at| sum_of(&gains, *at, &|n| n == lead)).sum();
            let rest: f64 = sung.iter().map(|at| sum_of(&gains, *at, &band)).sum();
            if rest > 0.0 {
                let more = (db(voice / rest) - LEAD_OVER_REST).clamp(-6.0, 4.0);
                for (n, gain) in &mut gains {
                    if band(*n) {
                        *gain += more;
                    }
                }
            }
            low_end(tracks, parts, &blocks, &mut gains);
        }
    } else {
        low_end(tracks, parts, &blocks, &mut gains);
    }
    // The lead stays about where it is, and no fader leaves its range.
    let top = gains.values().copied().fold(f64::MIN, f64::max);
    let zero = gains.get(&lead.unwrap_or(usize::MAX)).copied();
    let zero = zero.unwrap_or(anchor).max(top - 8.0);
    for (n, gain) in gains {
        tracks[n].level_db = half((gain - zero).max(-60.0));
    }
}

/// Brings bass and drums to the low end of a finished mix.
fn low_end(
    tracks: &[TrackMix],
    parts: &[Vec<Part>],
    blocks: &BTreeMap<usize, Vec<f64>>,
    gains: &mut BTreeMap<usize, f64>,
) {
    let low = |bands: &Bands| -> f64 { bands[1..6].iter().sum() };
    let count = blocks.values().map(Vec::len).max().unwrap_or(0);
    let of = |n: usize| -> f64 {
        let all: Vec<&(f64, Bands)> = parts[n].iter().flat_map(|p| &p.moments).collect();
        all.iter().map(|m| low(&m.1)).sum::<f64>() / all.len().max(1) as f64
    };
    let whole: Vec<f64> = (0..count)
        .map(|at| {
            gains
                .iter()
                .map(|(n, gain)| blocks[n].get(at).copied().unwrap_or(0.0) * power(*gain))
                .sum()
        })
        .collect();
    // Two sides count twice in the loudness of the finished one, and in ours.
    let want = power(db(low(&WHOLE.map(power))) - 1.0 + db(loudness(&whole)) + LUFS);
    let (mut own, mut others) = (0.0, 0.0);
    for (n, gain) in gains.iter() {
        let sum = of(*n) * power(*gain);
        if is_low(tracks[*n].role) {
            own += sum;
        } else {
            others += sum;
        }
    }
    if own > 0.0 {
        let more = db(((want - others) / own).max(0.01)).clamp(-4.0, 4.0);
        for (n, gain) in gains.iter_mut() {
            if is_low(tracks[*n].role) {
                *gain += more;
            }
        }
    }
}
