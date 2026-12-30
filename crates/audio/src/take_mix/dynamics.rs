//! Gates and compressors, from how the level of each track moves. Both are
//! tried on the recorded levels before they are chosen.
use super::{
    db, half, is_vocal, joined, pairs, power, Comp, Gate, Levels, Part, Role, Songs, Studio,
    TrackMix,
};
use crate::mix_player::COMP_MS;
use std::io;

/// Steps of [`Part::trace`] in a second.
pub(super) const STEPS: f64 = 1_000.0;
/// Quieter than this under the loudest moments counts as a pause.
const ACTIVE: f64 = 24.0;
/// How far apart sound and pauses are at least where a gate surely helps.
const APART: f64 = 14.0;
/// The part of the time that a gate may be closed while there is still sound.
const HARM: f64 = 0.01;

/// What a compressor is for on a track of a kind.
pub(super) struct Press {
    /// What it takes from the loudest moments of a track that moves as much as
    /// such tracks usually do. Engineers aim at 3 to 6 dB for a voice.
    pub(super) loudest: f64,
    pub(super) ratio: (f64, f64),
    pub(super) attack_ms: (f64, f64),
    pub(super) release_ms: (f64, f64),
}
pub(super) fn press_of(role: Role) -> Option<Press> {
    let press = |loudest, ratio, attack_ms, release_ms| {
        Some(Press {
            loudest,
            ratio,
            attack_ms,
            release_ms,
        })
    };
    match role {
        Role::LeadVocal => press(5.5, (2.5, 4.0), (6.0, 20.0), (90.0, 200.0)),
        Role::BackingVocal => press(5.5, (2.5, 4.0), (6.0, 20.0), (90.0, 200.0)),
        Role::Speech => press(5.0, (2.0, 3.0), (6.0, 20.0), (90.0, 250.0)),
        // Slow enough to leave the strokes their beginning.
        Role::Drums => press(3.0, (2.0, 3.0), (20.0, 40.0), (100.0, 200.0)),
        Role::Kick => press(4.0, (2.5, 4.0), (15.0, 30.0), (80.0, 150.0)),
        Role::Snare => press(4.0, (2.5, 4.0), (10.0, 20.0), (80.0, 150.0)),
        // Slower than its own waves, which would bend them.
        Role::Bass => press(6.0, (3.0, 4.0), (20.0, 40.0), (120.0, 250.0)),
        Role::AcousticGuitar => press(4.0, (2.0, 3.0), (12.0, 30.0), (120.0, 250.0)),
        Role::ElectricGuitar => press(3.0, (1.5, 2.5), (15.0, 35.0), (150.0, 300.0)),
        Role::Keys => press(2.5, (1.5, 2.0), (15.0, 35.0), (150.0, 350.0)),
        Role::Other | Role::MainMix => press(2.0, (1.5, 2.0), (15.0, 35.0), (150.0, 350.0)),
        Role::Cymbals => None,
    }
}
/// How far a gate closes at most, its attack, hold and release.
fn gate_of(role: Role) -> Option<(f64, f64, f64, f64)> {
    match role {
        Role::LeadVocal | Role::BackingVocal | Role::Speech => Some((10.0, 3.0, 300.0, 350.0)),
        Role::Kick => Some((18.0, 1.0, 100.0, 150.0)),
        Role::Snare => Some((12.0, 1.0, 120.0, 180.0)),
        _ => None,
    }
}

fn keeps(ms: f64) -> f64 {
    (-1_000.0 / (STEPS * ms.max(0.05))).exp()
}

/// What `comp` takes away at each step, in dB, as [`MixPlayer`] does it.
///
/// [`MixPlayer`]: crate::mix_player::MixPlayer
fn taken<'a>(trace: &'a [f32], comp: &Comp) -> impl Iterator<Item = (f64, f64)> + use<'a> {
    let (down, up) = (keeps(comp.attack_ms), keeps(comp.release_ms));
    let (threshold, slope) = (comp.threshold_db, 1.0 - 1.0 / comp.ratio);
    let mut now = 0.0;
    trace.iter().map(move |level| {
        let level = f64::from(*level);
        let want = (level - threshold).max(0.0) * slope;
        now = want + (now - want) * if want > now { down } else { up };
        (level, now)
    })
}

/// How much of the time `gate` is closed while something still sounds.
fn harm(parts: &[Part], gate: &Gate, quiet: f64) -> f64 {
    let hold = gate.hold_ms * STEPS / 1_000.0;
    let (up, down) = (keeps(gate.attack_ms), keeps(gate.release_ms));
    let (mut lost, mut sounds) = (0.0, 0.0);
    for part in parts {
        let (mut left, mut now) = (hold, 0.0);
        for level in &part.trace {
            let level = f64::from(*level);
            left = if level > gate.threshold_db { hold } else { left - 1.0 };
            now = if left > 0.0 {
                now * up
            } else {
                gate.range_db + (now - gate.range_db) * down
            };
            if level > quiet + 8.0 {
                sounds += 1.0;
                lost += f64::from(u8::from(now > 3.0));
            }
        }
    }
    lost / f64::max(sounds, 1.0)
}

/// Where sound and pauses are clearly two things, a gate that leaves the ends
/// of words and notes alone. Else none.
fn gate_for(role: Role, sure: bool, parts: &[Part]) -> Option<Gate> {
    let (most, attack_ms, hold_ms, release_ms) = gate_of(role)?;
    let levels = joined(parts);
    let loud = levels.part(0.95, levels.part(0.5, -100.0));
    let (valley, apart) = levels.split(-100.0)?;
    let under: f64 = levels.steps().filter(|s| s.0 < valley).map(|s| s.1).sum();
    let all: f64 = levels.steps().map(|s| s.1).sum();
    if apart < APART || under < all * 0.08 {
        return None;
    }
    // The middle of what is under the valley.
    let quiet = levels.part(under / all * 0.5, -200.0);
    let most = if sure { most } else { most.min(6.0) };
    let mut gate = Gate {
        threshold_db: half(valley.min(loud - if is_vocal(role) { 18.0 } else { 12.0 })),
        range_db: (apart * 0.5).clamp(6.0, most).round(),
        attack_ms,
        hold_ms,
        release_ms,
    };
    while harm(parts, &gate, quiet) > HARM {
        gate.threshold_db -= 1.0;
        // It would open for the pauses themselves.
        if gate.threshold_db < quiet + 4.0 {
            return None;
        }
    }
    Some(gate)
}

/// A compressor that evens out what this track does. `crest` is how far its
/// peaks stand over its level.
fn comp_for(
    role: Role,
    crest: f64,
    parts: &[Part],
    counts: &dyn Fn(usize, usize) -> bool,
) -> Option<Comp> {
    let press = press_of(role)?;
    let mut levels = Levels::new();
    for (place, part) in parts.iter().enumerate() {
        for (at, level) in part.trace.iter().enumerate() {
            if counts(place, at) {
                levels.add(f64::from(*level));
            }
        }
    }
    let from = levels.part(0.99, -100.0) - ACTIVE;
    let spread = levels.part(0.95, from) - levels.part(0.25, from);
    // A steady track needs less.
    let mut loudest = press.loudest * (spread / 11.0).clamp(0.4, 1.15);
    if is_vocal(role) {
        // What evens out a voice also lifts what else its microphone hears.
        let over = levels.part(0.95, from) - joined(parts).part(0.15, -200.0);
        loudest *= (over / 22.0).clamp(0.3, 1.0);
    }
    // Quick where the sound is made of strokes, slow where it is held: Ma et
    // al., Intelligent Multitrack Dynamic Range Compression, JAES 2015.
    let strokes = power(crest);
    let mut comp = Comp {
        threshold_db: 0.0,
        ratio: half((1.5 + spread / 5.0).clamp(press.ratio.0, press.ratio.1)),
        attack_ms: (160.0 / strokes).clamp(press.attack_ms.0, press.attack_ms.1).round(),
        release_ms: (2_000.0 / strokes)
            .clamp(press.release_ms.0, press.release_ms.1)
            .round(),
        makeup_db: 0.0,
    };
    let loudest_of = |comp: &Comp| {
        let mut cuts = Levels::new();
        for (place, part) in parts.iter().enumerate() {
            for (at, (level, cut)) in taken(&part.trace, comp).enumerate() {
                if level > from && counts(place, at) {
                    cuts.add(cut);
                }
            }
        }
        cuts.part(0.98, -1.0)
    };
    let (mut low, mut high) = (-80.0, -3.0);
    for _ in 0..8 {
        comp.threshold_db = (low + high) / 2.0;
        if loudest_of(&comp) > loudest {
            low = comp.threshold_db;
        } else {
            high = comp.threshold_db;
        }
    }
    comp.threshold_db = half(comp.threshold_db);
    let (mut before, mut after) = (0.0, 0.0);
    for (place, part) in parts.iter().enumerate() {
        for (at, (level, cut)) in taken(&part.trace, &comp).enumerate() {
            if level <= from || !counts(place, at) {
                continue;
            }
            before += power(level);
            after += power(level - cut);
        }
    }
    comp.makeup_db = half(db(before / f64::max(after, 1e-20))).max(0.0);
    Some(comp)
}

impl Studio<'_> {
    /// Gates, from the recorded sound after the low cut.
    pub(super) fn close(&self, tracks: &mut [TrackMix], raw: &[Vec<Part>]) {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            track.gate = gate_for(track.role, track.sure, &raw[track.track]);
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].gate = tracks[one].gate;
        }
    }

    /// Compressors, from the sound after low cut, gate and equaliser.
    pub(super) fn press(&self, tracks: &mut [TrackMix], songs: &Songs) -> io::Result<()> {
        for track in tracks.iter_mut() {
            track.comp = None;
        }
        let parts = self.parts(tracks, COMP_MS)?;
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let heard = &self.take.heard[track.track];
            let top = heard.moments.iter().map(|m| m.level).fold(-120.0, f64::max);
            // Nothing brings up a mic that nobody sings into.
            if track.low.is_some() {
                continue;
            }
            let parts = &parts[track.track];
            let counts = |place: usize, at: usize| {
                let of = &parts[place];
                let moments = of.moments.len();
                songs.sings(track.track, place * moments + at * moments / of.trace.len().max(1))
            };
            track.comp = comp_for(track.role, heard.crest(top - 20.0), parts, &counts);
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].comp = tracks[one].comp;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phrases of two seconds that fade out, and pauses with something faint.
    fn phrases(loud: f64, soft: f64, pause: f64) -> Vec<Part> {
        let trace: Vec<f32> = (0..60_000)
            .map(|n| {
                let at = n % 4_000;
                let top = if n / 4_000 % 2 == 0 { loud } else { soft };
                let ripple = 3.0 * (f64::from(n) / 90.0).sin();
                let level = match at {
                    0..=1_999 => top + ripple,
                    // The end of a word, which has to be heard.
                    2_000..=2_499 => top - f64::from(at - 2_000) * 0.04,
                    _ => pause + ripple,
                };
                level.max(pause) as f32
            })
            .collect();
        let mut levels = Levels::new();
        trace.iter().for_each(|v| levels.add(f64::from(*v)));
        vec![Part {
            levels,
            moments: Vec::new(),
            trace,
            hiss: None,
        }]
    }

    #[test]
    fn a_compressor_takes_what_it_should_and_brings_phrases_together() {
        for (loud, soft) in [(-20.0, -32.0), (-50.0, -58.0)] {
            let parts = phrases(loud, soft, -90.0);
            let comp = comp_for(Role::LeadVocal, 11.0, &parts, &|_, _| true).unwrap();
            let cuts: Vec<(f64, f64)> = taken(&parts[0].trace, &comp).collect();
            let of = |from: f64| {
                let near = cuts.iter().filter(|(level, _)| (level - from).abs() < 1.0);
                let (sum, count) = near.fold((0.0, 0.0), |a, v| (a.0 + v.1, a.1 + 1.0));
                sum / f64::max(count, 1.0)
            };
            let most = cuts.iter().map(|v| v.1).fold(0.0, f64::max);
            assert!((3.0..7.5).contains(&most), "{comp:?} {most}");
            assert!(of(loud) - of(soft) > 2.0, "{comp:?}");
            assert!((0.5..6.0).contains(&comp.makeup_db));
        }
    }

    #[test]
    fn a_gate_is_there_for_real_pauses_and_spares_the_ends() {
        let parts = phrases(-20.0, -28.0, -62.0);
        let gate = gate_for(Role::LeadVocal, true, &parts).unwrap();
        assert!((-58.0..-38.0).contains(&gate.threshold_db), "{gate:?}");
        assert!(harm(&parts, &gate, -62.0) <= HARM);
        // Pauses full of the band next to it.
        assert!(gate_for(Role::LeadVocal, true, &phrases(-20.0, -28.0, -36.0)).is_none());
        assert!(gate_for(Role::Keys, true, &parts).is_none());
    }
}
