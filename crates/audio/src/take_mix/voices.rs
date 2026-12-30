//! Who sings when. A mic hears its singer and, fainter, everybody else. What it
//! hears of the others follows them in level, and what is left is its own.
use super::{
    is_vocal,
    role::{explained, Role},
    tone::power,
    Led, Low, Skipped, Studio, TrackMix, SETTLE,
};
use crate::take_check::{db, Bins, Fft};
use std::{
    collections::BTreeMap,
    io,
};

/// Ranges in which tracks are compared.
pub(super) const RANGES: [(f64, f64); 5] = [
    (80.0, 200.0),
    (200.0, 500.0),
    (500.0, 1_200.0),
    (1_200.0, 3_000.0),
    (3_000.0, 8_000.0),
];
/// Those where a voice is strongest.
pub(super) const VOICE: std::ops::Range<usize> = 1..3;
/// The first range that is no rumble.
const FROM: usize = 1;
/// Spectra in a block. A block is about a sixth of a second: longer than what a
/// mixer and a room delay, shorter than a breath.
const SPECTRA: usize = 4;
/// Blocks in each spectrum of the first listening.
const BLOCKS: usize = 2;

/// Power per track, range and block. Unlike the waves themselves it can be
/// compared after a mixer has delayed and turned them.
pub(super) struct Powers {
    pub(super) tracks: Vec<usize>,
    pub(super) of: Vec<Vec<Vec<f64>>>,
    /// Blocks in a place, and how long each is.
    pub(super) blocks: usize,
    pub(super) seconds: f64,
}
impl Powers {
    pub(super) fn at(&self, track: usize) -> Option<usize> {
        self.tracks.iter().position(|t| *t == track)
    }
    /// One range of a track in some places only.
    pub(super) fn cut(&self, track: usize, range: usize, places: &[usize]) -> Vec<f64> {
        let row = &self.of[track][range];
        let of = |place: &usize| &row[place * self.blocks..(place + 1) * self.blocks];
        places.iter().flat_map(of).copied().collect()
    }
}

impl Studio<'_> {
    /// Measures `live` in all places that were listened to.
    pub(super) fn powers(&self, live: &[usize]) -> io::Result<Powers> {
        let all = Studio {
            take: self.take,
            places: (0..self.take.starts.len()).collect(),
            keep_on: self.keep_on,
        };
        let fft = Fft::new(self.take.fft.size / (SPECTRA * BLOCKS));
        let step = f64::from(self.rate()) / fft.size as f64;
        let bins = Bins {
            step,
            count: fft.size / 2,
            rate: self.rate(),
        };
        let found = all.each(|place| {
            let mut out = vec![vec![Vec::new(); RANGES.len()]; live.len()];
            let mut work = Vec::new();
            while let Some(audio) = place.next()? {
                for (track, ranges) in live.iter().zip(&mut out) {
                    for block in audio[*track].chunks_exact(fft.size * SPECTRA) {
                        let mut sums = [0.0; RANGES.len()];
                        for samples in block.chunks_exact(fft.size) {
                            let power = fft.power(samples, &mut work);
                            for (sum, (from, to)) in sums.iter_mut().zip(RANGES) {
                                *sum += bins.sum(&power, from, to);
                            }
                        }
                        for (range, sum) in ranges.iter_mut().zip(sums) {
                            range.push(sum / SPECTRA as f64);
                        }
                    }
                }
            }
            Ok(out)
        })?;
        let mut of = vec![vec![Vec::new(); RANGES.len()]; live.len()];
        for place in found {
            for (all, ranges) in of.iter_mut().zip(place) {
                for (all, powers) in all.iter_mut().zip(ranges) {
                    all.extend(powers);
                }
            }
        }
        Ok(Powers {
            tracks: live.to_vec(),
            blocks: self.take.length as usize / self.take.fft.size * BLOCKS,
            seconds: self.take.fft.size as f64 / BLOCKS as f64 / f64::from(self.rate()),
            of,
        })
    }
}

fn part(values: &[f64], part: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = (sorted.len() as f64 * part) as usize;
    let last = sorted.len().saturating_sub(1);
    sorted.get(at.min(last)).copied().unwrap_or(0.0)
}

/// How loud a mic is at least while `others` play: their level in it when its
/// own singer takes a breath.
fn floor(mic: &[f64], others: &[&[f64]]) -> Vec<f64> {
    /// The part of the time that is quieter than the floor.
    const QUIET: f64 = 0.2;
    let least = part(mic, 0.02).max(1e-14);
    let noise = vec![least; mic.len()];
    let mut parts = others.to_vec();
    parts.push(&noise);
    let mut weight = vec![1.0; mic.len()];
    let mut found = Vec::new();
    for _ in 0..12 {
        let (gains, _) = explained(mic, &parts, Some(&weight));
        let sum = |at: usize| parts.iter().zip(&gains).map(|(p, g)| p[at] * g).sum::<f64>();
        found = (0..mic.len()).map(|at| sum(at).max(least)).collect();
        for ((weight, own), found) in weight.iter_mut().zip(mic).zip(&found) {
            *weight = if own > found { QUIET } else { 1.0 - QUIET };
        }
    }
    found
}

/// The power of the own voice of each of `mics` in each block, 0 where it is
/// silent. Both are power per range and block.
fn own_voices(mics: &[&[Vec<f64>]], others: &[&[Vec<f64>]]) -> Vec<Vec<f64>> {
    /// A singer is at least this much fainter in the mic of another.
    const APART: f64 = 0.25;
    let count = mics.first().map_or(0, |m| m[0].len());
    let ranges = FROM..RANGES.len();
    let mut votes = vec![vec![0usize; count]; mics.len()];
    let mut own = vec![vec![0.0; count]; mics.len()];
    for range in ranges.clone() {
        let others: Vec<&[f64]> = others.iter().map(|o| &o[range][..]).collect();
        let floors: Vec<Vec<f64>> = mics.iter().map(|m| floor(&m[range], &others)).collect();
        // In times of the floor, so that the gain of the mics does not count.
        let over: Vec<Vec<f64>> = mics
            .iter()
            .zip(&floors)
            .map(|(m, f)| m[range].iter().zip(f).map(|(m, f)| m / f).collect())
            .collect();
        let loudest: Vec<f64> = (0..count)
            .map(|at| over.iter().map(|o| o[at]).fold(0.0, f64::max))
            .collect();
        let reach = |from: &[f64], to: &[f64]| -> f64 {
            let least = part(from, 0.8).max(4.0);
            let led = (0..count).filter(|at| from[*at] > least && from[*at] > 0.5 * loudest[*at]);
            let ratios: Vec<f64> = led.map(|at| to[at] / from[at]).collect();
            if ratios.len() < 12 {
                return 0.1;
            }
            part(&ratios, 0.1).min(APART)
        };
        let reaches: Vec<Vec<f64>> = over
            .iter()
            .map(|to| over.iter().map(|from| reach(from, to)).collect())
            .collect();
        for at in 0..count {
            let heard: Vec<f64> = over.iter().map(|o| (o[at] - 1.0).max(0.0)).collect();
            let mut sung = heard.clone();
            for _ in 0..12 {
                let from_others = |n: usize| -> f64 {
                    let all = sung.iter().enumerate().filter(|(m, _)| *m != n);
                    all.map(|(m, v)| v * reaches[n][m]).sum()
                };
                sung = (0..mics.len())
                    .map(|n| (heard[n] - from_others(n)).max(0.0))
                    .collect();
            }
            for (n, sung) in sung.iter().enumerate() {
                if *sung > f64::max(1.0, over[n][at] - sung) {
                    votes[n][at] += 1;
                }
                own[n][at] += sung * floors[n][at];
            }
        }
    }
    for (own, votes) in own.iter_mut().zip(&votes) {
        // Far under the usual level it is breath or somebody next to it.
        let usual = part(own, 0.95) * power(-25.0);
        for (own, votes) in own.iter_mut().zip(votes) {
            if votes * 2 < ranges.len() || *own < usual {
                *own = 0.0;
            }
        }
    }
    own
}

/// Whether a track is a mic with hardly more than the sound of the others.
pub(super) fn only_bleed(powers: &Powers, track: usize) -> bool {
    let Some(at) = powers.at(track) else {
        return false;
    };
    let others = powers.of.iter().enumerate().filter(|(n, _)| *n != at);
    let others: Vec<&[Vec<f64>]> = others.map(|(_, o)| &o[..]).collect();
    let row = &powers.of[at];
    let own = &own_voices(&[&row[..]], &others)[0];
    let heard = own.iter().filter(|v| **v > 0.0).count();
    let all: f64 = row[FROM..].iter().flatten().sum();
    let sum: f64 = own.iter().sum();
    let (time, power) = (heard as f64 / own.len().max(1) as f64, sum / all.max(1e-20));
    time * power < 0.42
}

/// The row of singers with the most of `scores`, one for each place. It
/// changes only for a good reason. Places with no score belong to nobody.
fn follow(scores: &[Vec<f64>]) -> Vec<Option<usize>> {
    const CHANGE: f64 = 0.6;
    let count = scores.first().map_or(0, Vec::len);
    if count == 0 {
        return vec![None; scores.len()];
    }
    let best = |sums: &[f64]| (0..count).max_by(|a, b| sums[*a].total_cmp(&sums[*b])).unwrap_or(0);
    let mut sums = vec![0.0; count];
    let mut from: Vec<Vec<usize>> = Vec::new();
    for score in scores {
        let top = best(&sums);
        let steps = (0..count).map(|n| if sums[top] - CHANGE > sums[n] { top } else { n });
        let steps: Vec<usize> = steps.collect();
        let next = |n: usize| {
            let cost = if steps[n] == n { 0.0 } else { CHANGE };
            sums[steps[n]] - cost + score[n]
        };
        sums = (0..count).map(next).collect();
        from.push(steps);
    }
    let mut at = best(&sums);
    let mut out = vec![None; scores.len()];
    for place in (0..scores.len()).rev() {
        if scores[place].iter().any(|s| *s > 0.0) {
            out[place] = Some(at);
        }
        at = from[place][at];
    }
    out
}

/// What is known of the voices of a take.
#[derive(Default)]
pub(super) struct Voices {
    /// The power of the own voice of a track in each block of all places.
    own: BTreeMap<usize, Vec<f64>>,
    blocks: usize,
    seconds: f64,
    /// Who leads in each place, where somebody sings with music.
    pub(super) leads: Vec<Option<usize>>,
    /// Whether somebody is far more often alone than all others.
    pub(super) told: bool,
    /// Mics that whoever mixed kept down although somebody was heard in them,
    /// and how sure that is.
    kept_down: BTreeMap<usize, f64>,
    /// The part of the time with music that a voice is there.
    pub(super) sings: BTreeMap<usize, f64>,
    /// The same without music.
    pub(super) speaks: BTreeMap<usize, f64>,
    /// How much of what is heard then is the voice itself.
    clear: BTreeMap<usize, f64>,
}
impl Voices {
    /// `music` is how much of it there is in each place, `main` a track with the
    /// recorded mix.
    pub(super) fn hear(
        powers: &Powers,
        tracks: &[TrackMix],
        singers: &[usize],
        music: &[f64],
        main: Option<usize>,
    ) -> Self {
        let is_mix = |t: usize| tracks[t].skipped == Some(Skipped::MainMix);
        let voice = |t: usize| {
            singers.contains(&t) || is_vocal(tracks[t].role) || tracks[t].role == Role::Speech
        };
        let live = || powers.tracks.iter().copied().filter(|t| !is_mix(*t));
        let of = |t: usize| &powers.of[powers.at(t).expect("it is live")][..];
        let mics: Vec<usize> = live().filter(|t| voice(*t)).collect();
        let others: Vec<&[Vec<f64>]> = live().filter(|t| !voice(*t)).map(of).collect();
        let rows: Vec<&[Vec<f64>]> = mics.iter().map(|t| of(*t)).collect();
        let own = own_voices(&rows, &others);
        let mut out = Self {
            own: mics.iter().copied().zip(own).collect(),
            blocks: powers.blocks,
            seconds: powers.seconds,
            leads: vec![None; music.len()],
            ..Self::default()
        };
        if mics.is_empty() {
            return out;
        }
        let most = music.iter().copied().fold(0.0, f64::max);
        let (loud, still): (Vec<usize>, Vec<usize>) =
            (0..music.len()).partition(|p| music[*p] >= most * 0.4);
        for mic in &mics {
            out.sings.insert(*mic, out.share(*mic, &loud));
            out.speaks.insert(*mic, out.share(*mic, &still));
            let (mut sung, mut all) = (0.0, 0.0);
            for (at, own) in out.own[mic].iter().enumerate().filter(|(_, own)| **own > 0.0) {
                sung += own;
                all += of(*mic)[FROM..].iter().map(|r| r[at]).sum::<f64>();
            }
            out.clear.insert(*mic, sung / f64::max(all, 1e-20));
        }
        let singers: Vec<usize> = mics
            .iter()
            .copied()
            .filter(|t| singers.contains(t) && tracks[*t].skipped.is_none())
            .collect();
        if let Some(main) = main {
            out.ask_mix(powers, main, &singers, &loud);
        }
        let scores = out.alone(&singers, &loud);
        for (lead, found) in out.leads.iter_mut().zip(follow(&scores)) {
            *lead = found.map(|n| singers[n]);
        }
        out
    }
    fn blocks(&self, track: usize, place: usize) -> &[f64] {
        let own = self.own.get(&track).map_or(&[][..], |o| &o[..]);
        own.get(place * self.blocks..(place + 1) * self.blocks)
            .unwrap_or_default()
    }
    fn share(&self, track: usize, places: &[usize]) -> f64 {
        let all = || places.iter().flat_map(|p| self.blocks(track, *p));
        all().filter(|v| **v > 0.0).count() as f64 / all().count().max(1) as f64
    }
    /// Finds the mics that the recorded mix left out. It does not tell who
    /// leads: a loud singer is not always the leader.
    fn ask_mix(&mut self, powers: &Powers, main: usize, singers: &[usize], loud: &[usize]) {
        let main = powers.at(main).expect("it is live");
        let everywhere: Vec<usize> = (0..self.leads.len()).collect();
        // The other side of the same mix explains nothing.
        let others: Vec<usize> = (0..powers.tracks.len())
            .filter(|m| *m != main && !powers.same(*m, main, &everywhere))
            .collect();
        let mut fits = Vec::new();
        let mut faders = vec![Vec::new(); singers.len()];
        let mut brings = vec![0.0; singers.len()];
        for (n, place) in loud.iter().enumerate() {
            // Faders move, so only what is near counts.
            let near = &loud[n.saturating_sub(2)..(n + 3).min(loud.len())];
            for range in VOICE {
                let sum = powers.cut(main, range, near);
                let parts: Vec<Vec<f64>> =
                    others.iter().map(|m| powers.cut(*m, range, near)).collect();
                let parts: Vec<&[f64]> = parts.iter().map(|p| &p[..]).collect();
                let (gains, fit) = explained(&sum, &parts, None);
                fits.push(fit);
                for ((singer, brings), faders) in singers.iter().zip(&mut brings).zip(&mut faders) {
                    let at = others.iter().position(|m| powers.tracks[*m] == *singer);
                    let gain = at.map_or(0.0, |at| gains[at]);
                    let own = self.blocks(*singer, *place);
                    if own.iter().any(|v| *v > 0.0) {
                        faders.push(gain);
                    }
                    *brings += gain * own.iter().sum::<f64>();
                }
            }
        }
        // Something else was mixed.
        if part(&fits, 0.5) < 0.6 {
            return;
        }
        let usual: Vec<f64> = faders.iter().map(|f| part(f, 0.5)).collect();
        let most = usual.iter().copied().fold(0.0, f64::max);
        let all: f64 = brings.iter().sum();
        for (n, singer) in singers.iter().enumerate() {
            let sings = self.share(*singer, loud);
            let down = ((-10.0 - db(usual[n] / most.max(1e-20))) / 6.0).clamp(0.0, 1.0);
            if sings > 0.2 && down > 0.0 && brings[n] < all * 0.1 {
                self.kept_down.insert(*singer, down);
            }
        }
    }
    /// How much each singer leads in each place. Whoever leads is the one heard
    /// alone: who starts a line, fills its end and talks between the songs.
    /// Backing singers hardly ever are, however loud they sing.
    fn alone(&mut self, singers: &[usize], loud: &[usize]) -> Vec<Vec<f64>> {
        let count = self.leads.len();
        let mut alone = vec![vec![0.0; singers.len()]; count];
        for (place, alone) in alone.iter_mut().enumerate() {
            for at in place * self.blocks..(place + 1) * self.blocks {
                let sings = |t: &usize| self.own[t][at] > 0.0;
                if self.own.values().filter(|own| own[at] > 0.0).count() == 1 {
                    if let Some(n) = singers.iter().position(sings) {
                        alone[n] += 1.0 / self.blocks as f64;
                    }
                }
            }
        }
        let times: Vec<f64> = singers.iter().map(|t| self.sings[t]).collect();
        let often = times.iter().copied().fold(1e-3, f64::max);
        let trust: Vec<f64> = (0..singers.len())
            .map(|n| {
                let sum: f64 = alone.iter().map(|a| a[n]).sum();
                // What is half bleed can be anybody.
                let clear = (self.clear[&singers[n]] / 0.85).min(1.0).powi(2);
                (sum / count as f64 + 0.01) * (times[n] / often) * clear
            })
            .collect();
        let mut order = trust.clone();
        order.sort_by(|a, b| b.total_cmp(a));
        self.told = order.get(1).is_none_or(|next| order[0] > next * 1.6);
        let mut scores = vec![vec![0.0; singers.len()]; count];
        for place in loud {
            for (n, track) in singers.iter().enumerate() {
                let sings = self.share(*track, &[*place]);
                let usual = 0.4 * trust[n] / order[0];
                let clear = (self.clear[track] / 0.85).min(1.0).powi(2);
                scores[*place][n] = sings * usual + alone[*place][n] * clear;
            }
        }
        scores
    }
    /// In which blocks of loudness, `seconds` long, the own voice of a track is
    /// heard in `places`. None for a track without a voice.
    pub(super) fn sung(
        &self,
        track: usize,
        places: &[usize],
        (count, seconds): (usize, f64),
    ) -> Option<Vec<bool>> {
        self.own.get(&track)?;
        // Loudness is measured when filters and effects have settled.
        let settled = SETTLE.min(self.blocks / BLOCKS / 3) * BLOCKS;
        let of = |place: &usize| {
            let own = self.blocks(track, *place);
            let at = |time: f64| ((time / self.seconds) as usize + settled).min(own.len());
            let sung = (0..count).map(|n| {
                let part = &own[at(n as f64 * seconds)..at((n + 1) as f64 * seconds)];
                part.iter().filter(|v| **v > 0.0).count() * 2 > part.len()
            });
            sung.collect::<Vec<bool>>()
        };
        Some(places.iter().flat_map(of).collect())
    }
    /// The leads one after the other. Each reaches half way to the next.
    pub(super) fn led(&self, starts: &[u64], frames: u64) -> Vec<Led> {
        let mut out: Vec<Led> = Vec::new();
        for (place, lead) in self.leads.iter().enumerate() {
            let Some(track) = *lead else { continue };
            let half = |other: Option<&u64>, end: u64| other.map_or(end, |o| (o + starts[place]) / 2);
            let start_frame = half(place.checked_sub(1).map(|p| &starts[p]), 0);
            let end_frame = half(starts.get(place + 1), frames);
            match out.last_mut() {
                Some(last) if last.track == track && last.end_frame == start_frame => {
                    last.end_frame = end_frame;
                }
                _ => out.push(Led {
                    track,
                    start_frame,
                    end_frame,
                }),
            }
        }
        out
    }
    fn of(all: &BTreeMap<usize, f64>, track: usize) -> f64 {
        all.get(&track).copied().unwrap_or(1.0)
    }
    /// The part of the time that a voice is heard for itself in a mic.
    fn used(&self, track: usize) -> f64 {
        let heard = Self::of(&self.sings, track).max(Self::of(&self.speaks, track));
        let clear = Self::of(&self.clear, track);
        if clear < 0.8 || heard < 0.03 {
            heard * clear
        } else {
            1.0
        }
    }
    /// Why a mic should not be brought up, if so.
    pub(super) fn low(&self, track: usize) -> Option<Low> {
        if self.kept_down.get(&track).is_some_and(|down| *down > 0.5) {
            Some(Low::LeftOut)
        } else if self.used(track) < 0.25 {
            Some(Low::HardlyUsed)
        } else {
            None
        }
    }
    /// How far over the lead a mic may be brought up, in dB. It gets less bit by
    /// bit, so that a doubt never turns a mic from loud to silent.
    pub(super) fn room(&self, track: usize) -> f64 {
        let down = self.kept_down.get(&track).copied().unwrap_or(0.0);
        let unused = ((0.35 - self.used(track)) / 0.2).clamp(0.0, 1.0);
        (6.0 - 18.0 * unused).min(6.0 - 44.0 * down)
    }
    /// How much a track sings in a place.
    pub(super) fn sings_in(&self, track: usize, place: usize) -> f64 {
        self.share(track, &[place])
    }
}
impl Powers {
    /// Two sides of one stereo sound.
    pub(super) fn same(&self, one: usize, other: usize, places: &[usize]) -> bool {
        let alike = |range: usize| {
            super::role::alike(&self.cut(one, range, places), &self.cut(other, range, places))
        };
        (0..RANGES.len()).map(alike).sum::<f64>() > 0.985 * RANGES.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two singers and a keyboard. Each mic hears all three, with other gains.
    #[test]
    fn bleed_is_not_taken_for_a_singer() {
        let mut state = 7u32;
        let mut chance = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state) / f64::from(u32::MAX)
        };
        let count = 900;
        let sings = |who: usize, at: usize| match who {
            0 => at < 600 && at % 12 < 9,
            _ => at >= 300 && at % 10 < 8,
        };
        let mut of = || -> Vec<f64> { (0..count).map(|_| power(8.0 * chance() - 4.0)).collect() };
        let sources = [of(), of(), of()];
        let voice = |who: usize, at: usize| if sings(who, at) { sources[who][at] } else { 0.0 };
        let mic = |gains: [f64; 3], gain: f64| -> Vec<Vec<f64>> {
            let row: Vec<f64> = (0..count)
                .map(|at| {
                    let sum = gains[0] * voice(0, at) + gains[1] * voice(1, at);
                    gain * (sum + gains[2] * sources[2][at] + 1e-5)
                })
                .collect();
            vec![row; RANGES.len()]
        };
        let one = mic([1.0, 0.03, 0.02], 1.0);
        let two = mic([0.05, 1.0, 0.03], 0.02);
        // Louder than the second one, but nobody stands there.
        let spare = mic([0.05, 0.04, 0.02], 4.0);
        let keys = vec![sources[2].clone(); RANGES.len()];
        let own = own_voices(&[&one, &two, &spare], &[&keys]);
        for (who, own) in own.iter().enumerate().take(2) {
            let right = (0..count).filter(|at| (own[*at] > 0.0) == sings(who, *at));
            assert!(right.count() > count * 95 / 100, "{who}");
        }
        let wrong = own[2].iter().filter(|v| **v > 0.0).count();
        assert!(wrong < count / 10, "{wrong}");
    }

    #[test]
    fn the_lead_changes_only_for_a_reason() {
        let a = vec![0.7, 0.3];
        let b = vec![0.2, 0.8];
        let nobody = vec![0.0, 0.0];
        let once = [a.clone(), a.clone(), vec![0.4, 0.6], a.clone(), nobody.clone()];
        let zero = Some(0);
        assert_eq!(follow(&once), [zero, zero, zero, zero, None]);
        let song = [a.clone(), a, nobody, b.clone(), b.clone(), b];
        let one = Some(1);
        assert_eq!(follow(&song), [zero, zero, None, one, one, one]);
    }
}
