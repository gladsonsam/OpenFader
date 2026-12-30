//! Where each track stands, and the reverb and delay around it.
use super::{
    db, half, is_vocal, lufs, mean_bands, pairs, power, tenth, tone::CENTRES, Delay, MixPlan,
    Part, Reverb, Role, Studio, TrackMix, Whole,
};
use std::{collections::BTreeMap, f64::consts::PI, io};

/// The reverb below the mix. Louder than any one instrument, it would be what
/// covers the words most.
const REVERB_BELOW: f64 = 10.5;

/// The parts of the sound that are weighed against each other on both sides:
/// body, words and shine.
const SIDES: [(f64, f64); 3] = [(160.0, 800.0), (800.0, 3_200.0), (3_200.0, 13_000.0)];

/// How far out a single track of a kind stands. None for what carries the song
/// and the low end, which is in the middle.
fn out_of(role: Role) -> Option<f64> {
    match role {
        Role::BackingVocal => Some(0.4),
        Role::AcousticGuitar | Role::ElectricGuitar => Some(0.7),
        Role::Keys | Role::Cymbals | Role::Other => Some(0.5),
        _ => None,
    }
}

/// Who stands where: the band is spread, what sounds alike is on different
/// sides, and both sides weigh the same all through the sound.
pub(super) fn place_in_room(tracks: &mut [TrackMix], parts: &[Vec<Part>], names: &[String]) {
    let pairs = pairs(tracks, names);
    for (left, right) in &pairs {
        tracks[*left].pan = -0.8;
        tracks[*right].pan = 0.8;
    }
    let single = |n: usize| !pairs.iter().any(|(a, b)| *a == n || *b == n);
    let mut who: Vec<usize> = Vec::new();
    for track in tracks.iter_mut().filter(|t| single(t.track)) {
        track.pan = 0.0;
        if track.skipped.is_none() && out_of(track.role).is_some() {
            who.push(track.track);
        }
    }
    let heard: Vec<[f64; 3]> = who
        .iter()
        .map(|n| {
            let all = parts[*n].iter().flat_map(|p| &p.moments);
            let own = mean_bands(all, -200.0).map(|v| v * power(tracks[*n].level_db));
            SIDES.map(|(low, high)| {
                let within = CENTRES.iter().zip(own).filter(|(hz, _)| (low..high).contains(*hz));
                within.map(|(_, v)| v).sum()
            })
        })
        .collect();
    let role = |n: usize| tracks[who[n]].role;
    // The loudest of a kind nearest to the middle, the next further out.
    let mut order: Vec<usize> = (0..who.len()).collect();
    let loud = |n: usize| heard[n].iter().sum::<f64>();
    order.sort_by(|a, b| loud(*b).total_cmp(&loud(*a)));
    let mut out = vec![0.0; who.len()];
    let mut same: BTreeMap<u8, usize> = BTreeMap::new();
    for n in &order {
        let count = same.entry(role(*n) as u8).or_default();
        let more = 0.15 * (*count / 2) as f64;
        out[*n] = (out_of(role(*n)).unwrap_or(0.0) + more).min(0.8);
        *count += 1;
    }
    let weights = |pan: &[f64]| -> [[f64; 3]; 2] {
        let mut sides = [[1e-14; 3]; 2];
        for (own, pan) in heard.iter().zip(pan) {
            let turn = (pan + 1.0) * PI / 4.0;
            for (k, v) in own.iter().enumerate() {
                sides[0][k] += v * turn.cos().powi(2);
                sides[1][k] += v * turn.sin().powi(2);
            }
        }
        sides
    };
    let heavier = |pan: &[f64]| -> f64 {
        let [left, right] = weights(pan);
        db(left.iter().sum::<f64>() / right.iter().sum::<f64>())
    };
    let bad = |pan: &[f64]| -> f64 {
        let [left, right] = weights(pan);
        let uneven: f64 = left.iter().zip(right).map(|(l, r)| db(l / r).powi(2)).sum();
        let (mut crowd, mut voices) = (0.0, 0.0);
        for a in 0..who.len() {
            if role(a) == Role::BackingVocal {
                voices += pan[a].signum();
            }
            for b in 0..a {
                if pan[a] * pan[b] > 0.0 {
                    let shared: f64 = heard[a].iter().zip(&heard[b]).map(|(a, b)| a.min(*b)).sum();
                    let least = loud(a).min(loud(b)).max(1e-14);
                    crowd += shared / least + f64::from(u8::from(role(a) == role(b)));
                }
            }
        }
        uneven + heavier(pan).powi(2) + 2.0 * crowd + 2.0 * f64::max(0.0, voices.abs() - 1.0)
    };
    // Sides by turns, then whoever does better on the other one.
    let mut pan: Vec<f64> = vec![0.0; who.len()];
    for (place, n) in order.iter().enumerate() {
        pan[*n] = if place % 2 == 0 { -out[*n] } else { out[*n] };
    }
    if who.len() > 1 {
        loop {
            let before = bad(&pan);
            let mut best = (before - 1e-6, None);
            for a in 0..who.len() {
                for b in 0..=a {
                    let mut other = pan.clone();
                    other[a] = -other[a];
                    if a != b {
                        other[b] = -other[b];
                    }
                    let now = bad(&other);
                    if now < best.0 {
                        best = (now, Some(other));
                    }
                }
            }
            match best.1 {
                Some(other) => pan = other,
                None => break,
            }
        }
        // The rest by moving the heavier side in.
        for _ in 0..30 {
            let more = heavier(&pan);
            if more.abs() < 0.5 {
                break;
            }
            let on = |n: &usize| pan[*n] * more < 0.0 && pan[*n].abs() > 0.25;
            let most = (0..who.len()).filter(on).max_by(|a, b| loud(*a).total_cmp(&loud(*b)));
            let Some(n) = most else { break };
            pan[n] -= 0.05 * pan[n].signum();
        }
    } else if let Some(only) = pan.first_mut() {
        *only = 0.2;
    }
    for (n, pan) in who.iter().zip(pan) {
        tracks[*n].pan = (pan * 20.0).round() / 20.0;
    }
}

/// Length of what is listened to for the beat, and of its steps.
const BEAT_SECONDS: f64 = 20.0;
const BEAT_STEP: f64 = 0.01;

/// How long an eighth or a quarter is, whichever lies between 320 and 640 ms,
/// and how clear the beat is. From how much louder it gets at each moment.
/// Being off by a factor of two would change nothing here.
fn beat(rises: &[f64]) -> Option<(f64, f64)> {
    let mean = rises.iter().sum::<f64>() / rises.len().max(1) as f64;
    let rises: Vec<f64> = rises.iter().map(|v| v - mean).collect();
    let with = |lag: usize| -> f64 {
        let pairs = rises.iter().zip(rises.iter().skip(lag));
        pairs.map(|(a, b)| a * b).sum::<f64>() / rises.len().saturating_sub(lag).max(1) as f64
    };
    let own = with(0);
    if own <= 0.0 || rises.len() < 1_000 {
        return None;
    }
    let longest = 512;
    let all: Vec<f64> = (0..longest + 2).map(|lag| with(lag) / own).collect();
    let near = |lag: f64| {
        let at = lag as usize;
        all[at] + (all[at + 1] - all[at]) * lag.fract()
    };
    let mut best = (0.0, 0.0);
    let mut lag = 32.0;
    while lag < 64.0 {
        // A beat comes back after one, two, four and eight of them.
        let score = (near(lag) + near(lag * 2.0) + near(lag * 4.0) + near(lag * 7.9999)) / 4.0;
        if score > best.1 {
            best = (lag, score);
        }
        lag *= 1.002;
    }
    (best.1 > 0.03).then_some((best.0 * BEAT_STEP * 1_000.0, best.1))
}

impl Studio<'_> {
    /// The [`beat`] of the songs. None where they differ or it is not clear.
    fn beat(&self, tracks: &[TrackMix]) -> io::Result<Option<f64>> {
        let playing: Vec<(usize, f64)> = tracks
            .iter()
            .filter(|t| t.skipped.is_none() && !is_vocal(t.role) && t.role != Role::Speech)
            .map(|t| {
                let strokes = matches!(t.role, Role::Drums | Role::Kick | Role::Snare);
                (t.track, if strokes { 3.0 } else { 1.0 })
            })
            .collect();
        let (rate, frames) = (f64::from(self.rate()), self.take.manifest.frames);
        let long = ((BEAT_SECONDS * rate) as u64).min(frames);
        let step = (BEAT_STEP * rate) as usize;
        let every = self.places.len().div_ceil(8).max(1);
        let some = Studio {
            take: self.take,
            places: self.places.iter().copied().step_by(every).collect(),
            keep_on: self.keep_on,
        };
        let found = some.each(|place| {
            place.at = place.at.min(frames - long);
            place.left = long as usize / self.take.fft.size;
            let mut levels: Vec<Vec<f64>> = vec![Vec::new(); playing.len()];
            let mut from = 0;
            while let Some(audio) = place.next()? {
                for ((track, _), levels) in playing.iter().zip(&mut levels) {
                    for (n, sample) in audio[*track].iter().enumerate() {
                        if (from + n) % step == 0 {
                            levels.push(0.0);
                        }
                        if let Some(sum) = levels.last_mut() {
                            *sum += f64::from(*sample).powi(2);
                        }
                    }
                }
                from += self.take.fft.size;
            }
            let count = levels.iter().map(Vec::len).max().unwrap_or(0);
            let mut rises = vec![0.0; count.saturating_sub(2)];
            for ((_, weight), levels) in playing.iter().zip(&levels) {
                let most = levels.iter().copied().fold(1e-12, f64::max);
                for (rise, v) in rises.iter_mut().zip(levels.windows(3)) {
                    let level = |v: f64| db(v / most).max(-45.0);
                    *rise += weight * (level(v[2]) - level(v[0])).max(0.0);
                }
            }
            Ok(beat(&rises))
        })?;
        let found: Vec<(f64, f64)> = found.into_iter().flatten().collect();
        let near = |a: f64, b: f64| {
            let off = (a / b).log2();
            (off - off.round()).abs() < 0.04
        };
        let backed = |ms: f64| -> f64 {
            let same = found.iter().filter(|(other, _)| near(ms, *other));
            same.map(|(_, clear)| clear).sum()
        };
        let all: f64 = found.iter().map(|(_, clear)| clear).sum();
        let best = found.iter().max_by(|a, b| backed(a.0).total_cmp(&backed(b.0)));
        Ok(best
            .filter(|(ms, _)| found.len() > 1 && backed(*ms) > all * 0.5)
            .map(|(ms, _)| *ms))
    }
    /// The reverb and the delay, in time with the songs: the tail is about a
    /// bar long and the delay an eighth or a quarter.
    pub(super) fn effects(&self, tracks: &[TrackMix]) -> io::Result<(Reverb, Delay)> {
        let drums = tracks.iter().any(|t| {
            t.skipped.is_none() && matches!(t.role, Role::Drums | Role::Kick | Role::Snare)
        });
        let beat = self.beat(tracks)?;
        // A bar of four, for a beat between 60 and 120 in a minute.
        let bar = beat.map(|ms| 4.0 * if ms < 500.0 { ms * 2.0 } else { ms } / 1_000.0);
        // Less of it where drums keep the time.
        let (usual, most) = if drums { (2.8, 3.0) } else { (3.4, 3.6) };
        Ok((
            Reverb {
                seconds: tenth(bar.unwrap_or(usual).clamp(2.2, most)),
                predelay_ms: beat.map_or(40.0, |ms| (ms / 10.0).clamp(30.0, 55.0).round()),
                // Its low half is only mud.
                low_cut_hz: 400.0,
                high_cut_hz: 7_000.0,
            },
            Delay {
                ms: beat.unwrap_or(420.0).round(),
                // One that is not in time says less.
                feedback_db: if beat.is_some() { -11.0 } else { -16.0 },
                low_cut_hz: 300.0,
                high_cut_hz: 4_000.0,
            },
        ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beat_is_found_under_other_strokes() {
        let mut state = 9u32;
        for bpm in [64.0, 72.5, 96.0, 128.0] {
            let length = 60.0 / bpm / BEAT_STEP;
            let mut rises = vec![0.0; 2_000];
            for v in &mut rises {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *v = f64::from(state >> 24) / 256.0 * 4.0;
            }
            for n in 0..(2_000.0 / length) as usize {
                rises[(n as f64 * length) as usize] += 10.0;
                rises[((n as f64 + 0.5) * length) as usize % 2_000] += 4.0;
            }
            let (ms, clear) = beat(&rises).unwrap();
            let off = (ms * bpm / 60_000.0).log2();
            assert!((off - off.round()).abs() < 0.015, "{bpm}: {ms} {clear}");
        }
    }
}
