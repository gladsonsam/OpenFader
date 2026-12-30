//! Thirds of an octave: what a track of each kind sounds like in a finished
//! mix, and the few filters that bring a recorded one there.
use super::{
    db, habit, is_vocal, joined, loud_level, mean_bands, pairs, role::Role, voices::Voices, Levels, Part,
    Studio, TrackMix,
};
use crate::{
    take_check::without_ring,
    take_eq::{Filter, Section},
};
use std::io;

pub(super) const BANDS: usize = 27;
pub(super) type Bands = [f64; BANDS];
pub(super) const CENTRES: Bands = [
    39.4, 49.6, 62.5, 78.7, 99.2, 125.0, 157.5, 198.4, 250.0, 315.0, 396.9, 500.0, 630.0, 793.7,
    1000.0, 1259.9, 1587.4, 2000.0, 2519.8, 3174.8, 4000.0, 5039.7, 6349.6, 8000.0, 10079.4,
    12699.2, 16000.0,
];

/// A big and clear finished mix, against its loudness.
pub(super) const WHOLE: Bands = [
    -25.0, -12.0, -13.0, -13.4, -14.7, -15.3, -14.5, -15.6, -15.7, -16.0, -15.4, -14.6, -12.8,
    -11.0, -11.8, -13.6, -14.8, -17.0, -18.4, -19.8, -20.9, -23.3, -24.4, -25.2, -26.6, -32.1,
    -39.8,
];

pub(super) fn power(db: f64) -> f64 {
    10f64.powf(db / 10.0)
}

/// Power per band from the bins of a transform.
pub(super) fn bands(bins: &[f64], step: f64) -> Bands {
    let edge = 2f64.powf(1.0 / 6.0);
    CENTRES.map(|hz| {
        let from = ((hz / edge / step).ceil() as usize).min(bins.len());
        let to = ((hz * edge / step).ceil() as usize).clamp(from, bins.len());
        bins[from..to].iter().sum::<f64>()
    })
}

/// How a track of this kind lies in a finished mix. Only the shape counts.
pub(super) fn wanted(role: Role) -> Bands {
    let points: &[(f64, f64)] = match role {
        Role::LeadVocal | Role::BackingVocal => &[
            (100.0, -32.0),
            (160.0, -20.0),
            (200.0, -17.0),
            (250.0, -14.0),
            (400.0, -11.0),
            (800.0, -9.0),
            (1_260.0, -11.0),
            (2_000.0, -13.0),
            (3_200.0, -14.0),
            (4_000.0, -15.0),
            (5_000.0, -18.0),
            (8_000.0, -21.0),
            (12_700.0, -29.0),
            (16_000.0, -37.0),
        ],
        Role::Speech => &[
            (80.0, -30.0),
            (125.0, -14.0),
            (250.0, -10.0),
            (630.0, -8.0),
            (1_000.0, -11.0),
            (2_000.0, -14.0),
            (4_000.0, -16.0),
            (8_000.0, -21.0),
            (16_000.0, -36.0),
        ],
        Role::Drums => &[
            (39.0, -15.0),
            (50.0, -8.0),
            (63.0, -6.0),
            (80.0, -7.0),
            (125.0, -12.0),
            (200.0, -15.0),
            (315.0, -20.0),
            (800.0, -21.0),
            (2_000.0, -19.0),
            (3_200.0, -17.0),
            (6_300.0, -17.0),
            (10_000.0, -20.0),
            (16_000.0, -27.0),
        ],
        Role::Kick => &[
            (39.0, -11.0),
            (50.0, -6.0),
            (63.0, -4.0),
            (80.0, -5.0),
            (125.0, -12.0),
            (250.0, -21.0),
            (400.0, -26.0),
            (1_000.0, -25.0),
            (2_500.0, -21.0),
            (4_000.0, -20.0),
            (8_000.0, -28.0),
            (16_000.0, -45.0),
        ],
        Role::Snare => &[
            (100.0, -25.0),
            (200.0, -8.0),
            (250.0, -9.0),
            (500.0, -14.0),
            (1_000.0, -15.0),
            (3_200.0, -13.0),
            (5_000.0, -13.0),
            (8_000.0, -15.0),
            (16_000.0, -24.0),
        ],
        Role::Cymbals => &[
            (250.0, -26.0),
            (500.0, -22.0),
            (1_000.0, -18.0),
            (3_200.0, -13.0),
            (6_300.0, -10.0),
            (10_000.0, -10.0),
            (16_000.0, -16.0),
        ],
        Role::Bass => &[
            (39.0, -14.0),
            (50.0, -9.0),
            (63.0, -7.0),
            (100.0, -8.0),
            (200.0, -10.0),
            (400.0, -15.0),
            (630.0, -17.0),
            (1_000.0, -23.0),
            (2_000.0, -32.0),
            (4_000.0, -42.0),
            (16_000.0, -60.0),
        ],
        Role::AcousticGuitar => &[
            (80.0, -26.0),
            (125.0, -17.0),
            (200.0, -14.0),
            (400.0, -13.5),
            (2_000.0, -14.0),
            (3_200.0, -14.0),
            (5_000.0, -15.0),
            (8_000.0, -17.0),
            (12_700.0, -20.0),
            (16_000.0, -25.0),
        ],
        Role::ElectricGuitar => &[
            (80.0, -28.0),
            (125.0, -18.0),
            (250.0, -13.0),
            (500.0, -12.0),
            (1_000.0, -11.0),
            (2_000.0, -11.0),
            (3_200.0, -12.5),
            (5_000.0, -19.0),
            (8_000.0, -29.0),
            (16_000.0, -45.0),
        ],
        Role::Keys => &[
            (50.0, -21.0),
            (80.0, -17.0),
            (125.0, -14.0),
            (250.0, -12.5),
            (800.0, -12.0),
            (1_600.0, -14.0),
            (3_200.0, -17.0),
            (5_000.0, -20.0),
            (8_000.0, -23.0),
            (16_000.0, -33.0),
        ],
        Role::Other | Role::MainMix => return WHOLE,
    };
    CENTRES.map(|hz| {
        let after = points.partition_point(|p| p.0 < hz);
        match (after.checked_sub(1).map(|n| points[n]), points.get(after)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (hz / a.0).ln() / (b.0 / a.0).ln(),
            // An octave outside loses twelve decibels.
            (None, Some(b)) => b.1 - 12.0 * (b.0 / hz).log2(),
            (Some(a), None) => a.1 - 12.0 * (hz / a.0).log2(),
            (None, None) => 0.0,
        }
    })
}

/// How much `filters` change each band, in dB.
pub(super) fn change(filters: &[Filter], rate: u32) -> Bands {
    let mut out = [0.0; BANDS];
    for section in filters.iter().filter_map(|f| Section::new(*f, rate).ok()) {
        for (out, hz) in out.iter_mut().zip(CENTRES) {
            if hz < f64::from(rate) * 0.45 {
                *out += 10.0 * section.power(hz, rate).max(1e-12).log10();
            }
        }
    }
    out
}

pub(super) fn smooth(values: &Bands) -> Bands {
    let at = |n: usize| values[n.min(BANDS - 1)];
    std::array::from_fn(|n| at(n) * 0.5 + (at(n.saturating_sub(1)) + at(n + 1)) * 0.25)
}

fn hz_of(filter: &Filter) -> f64 {
    match filter {
        Filter::Bell { hz, .. }
        | Filter::LowCut { hz }
        | Filter::LowShelf { hz, .. }
        | Filter::HighShelf { hz, .. } => *hz,
    }
}

/// What a filter may do at most.
pub(super) struct Limits {
    pub(super) cut: f64,
    pub(super) boost: f64,
    /// Of a high shelf and of a low shelf.
    pub(super) shelf: f64,
    pub(super) low: f64,
}

/// Where a voice hisses, 5 to 10 kHz, and where its words are.
const HIGHS: std::ops::Range<usize> = 21..25;
const MIDDLE: std::ops::Range<usize> = 9..19;

const OFFER: f64 = 6.0;
const QS: [f64; 6] = [0.7, 1.0, 1.4, 2.0, 2.8, 4.0];

fn with(filter: Filter, hz: f64, db: f64) -> Filter {
    match filter {
        Filter::Bell { q, .. } => Filter::Bell { hz, db, q },
        Filter::LowShelf { .. } => Filter::LowShelf { hz, db },
        Filter::HighShelf { .. } => Filter::HighShelf { hz, db },
        Filter::LowCut { .. } => Filter::LowCut { hz },
    }
}
fn db_of(filter: &Filter) -> f64 {
    match filter {
        Filter::Bell { db, .. } | Filter::LowShelf { db, .. } | Filter::HighShelf { db, .. } => *db,
        Filter::LowCut { .. } => 0.0,
    }
}

/// What the filters of one track are for: to change the sound by `error` dB
/// where `weight` says that it matters. The level is left to the fader.
pub(super) struct Wish<'a> {
    pub(super) error: Bands,
    pub(super) weight: Bands,
    pub(super) limits: &'a Limits,
    /// How far the highs may come up against the middle, whichever filters do
    /// it: a cut everywhere else is a boost as well.
    pub(super) highs: f64,
    /// The most that is taken from 2 to 4 kHz, where the words are.
    pub(super) words: f64,
    pub(super) rate: u32,
}
impl Wish<'_> {
    fn total(&self) -> f64 {
        self.weight.iter().sum()
    }
    fn centred(&self, values: &Bands) -> Bands {
        let sum: f64 = values.iter().zip(&self.weight).map(|(v, w)| v * w).sum();
        let middle = sum / self.total();
        values.map(|v| v - middle)
    }
    /// The least and the most dB of a filter.
    fn range(&self, filter: &Filter) -> (f64, f64) {
        let limits = self.limits;
        match filter {
            Filter::Bell { hz, q, .. } => {
                let near = CENTRES.iter().position(|c| *c >= hz * 0.95);
                let there = near.is_some_and(|n| self.weight[n] > 0.25);
                // Nor does one add mud where a track is not at home.
                let mud = limits.low == 0.0 && *hz < 350.0;
                // Narrow filters take away, and wide ones leave no hole.
                let cut = limits.cut * if *q < 1.2 { 0.7 } else { 1.0 };
                let words = (1_900.0..4_500.0).contains(hz);
                (
                    -if words { cut.min(self.words * if *q < 2.0 { 1.0 } else { 1.6 }) } else { cut },
                    if *q > 1.2 || mud || !there { 0.0 } else { limits.boost },
                )
            }
            Filter::LowShelf { .. } => (-limits.cut, limits.low),
            // The air of a voice begins over its words.
            Filter::HighShelf { hz, .. } if self.words.is_finite() && *hz < 5_000.0 => {
                (-limits.cut, 0.0)
            }
            _ => (-limits.cut, limits.shelf),
        }
    }
    /// How far away the sound still is, and how much was done to it. None for
    /// filters that nobody would set.
    fn cost(&self, filters: &[Filter]) -> Option<f64> {
        for (n, filter) in filters.iter().enumerate() {
            let (least, most) = self.range(filter);
            let db = db_of(filter);
            if !(least..=most).contains(&db) || !filters[..n].iter().all(|f| apart(f, filter)) {
                return None;
            }
        }
        let done = change(filters, self.rate);
        let most = self.limits.shelf.max(self.limits.boost) + 1.5;
        let least = -self.limits.cut - 2.0;
        // The low cut is not part of this.
        if done.iter().zip(CENTRES).any(|(v, hz)| *v > most || *v < least && hz > 60.0) {
            return None;
        }
        let mean = |bands: std::ops::Range<usize>| {
            let count = bands.len() as f64;
            done[bands].iter().sum::<f64>() / count
        };
        if mean(HIGHS) - mean(MIDDLE) > self.highs.max(0.0) + 0.25 {
            return None;
        }
        let left: Bands = std::array::from_fn(|n| self.error[n] - done[n]);
        let left = self.centred(&left);
        let away: f64 = left.iter().zip(&self.weight).map(|(e, w)| e * e * w).sum();
        // A small move that does nearly as much is better, and a cut is
        // better than a boost.
        let moves = filters.iter().map(|f| {
            let db = db_of(f);
            (db / OFFER).powi(2) * if db > 0.0 { 0.8 } else { 0.6 }
        });
        Some(away + self.total() * moves.sum::<f64>())
    }
    /// The filter that helps most next to `others`.
    fn next(&self, others: &[Filter]) -> Option<Filter> {
        let done = change(others, self.rate);
        let left = self.centred(&std::array::from_fn(|n| self.error[n] - done[n]));
        let mut offers: Vec<Filter> = Vec::new();
        for hz in [80.0, 120.0, 180.0, 260.0] {
            offers.push(Filter::LowShelf { hz, db: OFFER });
        }
        for hz in [2_500.0, 3_500.0, 5_000.0, 7_000.0] {
            offers.push(Filter::HighShelf { hz, db: OFFER });
        }
        for hz in &CENTRES[1..23] {
            offers.extend(QS.map(|q| Filter::Bell {
                hz: *hz,
                db: OFFER,
                q,
            }));
        }
        // Each further band has to be worth its place.
        let mut least = self.cost(others)? - self.total() * 0.12;
        let mut best = None;
        for offer in offers {
            let shape = self.centred(&change(&[offer], self.rate));
            let (mut up, mut down) = (0.0, 0.0);
            for ((e, h), w) in left.iter().zip(&shape).zip(&self.weight) {
                up += e * h * w;
                down += h * h * w;
            }
            let (low, high) = self.range(&offer);
            let gain = (OFFER * up / (down + self.total() * 0.6)).clamp(low, high);
            let gain = (gain * 2.0).round() / 2.0;
            if gain.abs() < 1.0 {
                continue;
            }
            let mut all = others.to_vec();
            all.push(with(offer, hz_of(&offer), gain));
            if let Some(cost) = self.cost(&all).filter(|cost| *cost < least) {
                least = cost;
                best = all.pop();
            }
        }
        best
    }
    /// Moves all filters together, a small step at a time, as long as it helps.
    fn settle(&self, filters: &mut [Filter]) {
        let Some(mut least) = self.cost(filters) else {
            return;
        };
        let step = 2f64.powf(1.0 / 6.0);
        for _ in 0..40 {
            let mut better = false;
            for n in 0..filters.len() {
                let old = filters[n];
                let (hz, db) = (hz_of(&old), db_of(&old));
                let mut tries = vec![
                    with(old, hz, db + 0.5),
                    with(old, hz, db - 0.5),
                    with(old, hz * step, db),
                    with(old, hz / step, db),
                ];
                if let Filter::Bell { q, .. } = old {
                    let at = QS.iter().position(|v| *v >= q).unwrap_or(0);
                    for q in [QS.get(at + 1), QS.get(at.wrapping_sub(1))] {
                        tries.extend(q.map(|q| Filter::Bell { hz, db, q: *q }));
                    }
                }
                for one in tries {
                    let range = match one {
                        Filter::LowShelf { .. } => 60.0..400.0,
                        Filter::HighShelf { .. } => 1_800.0..9_000.0,
                        _ => 45.0..9_000.0,
                    };
                    if !range.contains(&hz_of(&one)) {
                        continue;
                    }
                    let kept = std::mem::replace(&mut filters[n], one);
                    match self.cost(filters) {
                        Some(cost) if cost < least - 1e-9 => {
                            least = cost;
                            better = true;
                        }
                        _ => filters[n] = kept,
                    }
                }
            }
            if !better {
                break;
            }
        }
    }
}
/// Two at the same place would only fight or add up.
fn apart(a: &Filter, b: &Filter) -> bool {
    match (a, b) {
        (Filter::LowShelf { .. }, Filter::LowShelf { .. })
        | (Filter::HighShelf { .. }, Filter::HighShelf { .. }) => false,
        // Next to the edge of a shelf there is room for a narrow one.
        (Filter::Bell { q, .. }, Filter::HighShelf { .. })
        | (Filter::HighShelf { .. }, Filter::Bell { q, .. })
            if *q >= 2.0 =>
        {
            (hz_of(a) / hz_of(b)).log2().abs() > 0.4
        }
        _ => (hz_of(a) / hz_of(b)).log2().abs() > 0.8,
    }
}

/// The filters, `count` at most, that come nearest to the wish together.
pub(super) fn fit(wish: &Wish, count: usize) -> Vec<Filter> {
    if wish.total() <= 0.0 {
        return Vec::new();
    }
    let mut filters: Vec<Filter> = Vec::new();
    while filters.len() < count {
        let Some(filter) = wish.next(&filters) else {
            break;
        };
        filters.push(filter);
        wish.settle(&mut filters);
    }
    // Each one again, now that the others are there.
    for n in 0..filters.len() {
        let before = wish.cost(&filters);
        let mut others = filters.clone();
        others.remove(n);
        if let Some(filter) = wish.next(&others) {
            others.push(filter);
            wish.settle(&mut others);
            if wish.cost(&others).zip(before).is_some_and(|(new, old)| new < old) {
                filters = others;
            }
        }
    }
    filters.retain(|f| db_of(f).abs() >= 1.0);
    filters.sort_by(|a, b| hz_of(a).total_cmp(&hz_of(b)));
    for filter in &mut filters {
        let hz = hz_of(filter);
        let digit = if hz < 1_000.0 { 10.0 } else { 100.0 };
        *filter = with(*filter, (hz / digit).round() * digit, db_of(filter));
    }
    filters
}

/// What is wrong with a sound of this kind: only what lies more than `spare`
/// dB beside the usual, so that every voice keeps its own colour.
fn repair(has: &Bands, goal: &Bands, weight: &Bands, spare: f64) -> Bands {
    let total: f64 = weight.iter().sum::<f64>().max(1e-9);
    let mut off: Bands = std::array::from_fn(|n| goal[n] - has[n]);
    // The middle that most of the sound agrees on, whatever sticks out.
    for _ in 0..4 {
        let (mut sum, mut count) = (0.0, 0.0);
        for (v, w) in off.iter().zip(weight) {
            let w = w / (1.0 + (v / 4.0).powi(2));
            sum += v * w;
            count += w;
        }
        let middle = sum / f64::max(count, total * 1e-3);
        off = off.map(|v| v - middle);
    }
    off.map(|v| v.signum() * (v.abs() - spare).max(0.0))
}

/// [`wanted`] for a voice that sings from `lowest` up: the body of the sound
/// is where its notes are.
fn wanted_from(role: Role, lowest: Option<f64>) -> Bands {
    let goal = wanted(role);
    let (true, Some(lowest)) = (is_vocal(role), lowest) else {
        return goal;
    };
    let shift = (lowest / 200.0).log2().clamp(-0.6, 0.6) * 3.0;
    std::array::from_fn(|n| {
        // Up to about 500 Hz. The mouth is the same size for all.
        let part = ((CENTRES[n] / 250.0).log2()).clamp(0.0, 1.0);
        let from = (n as f64 - shift * (1.0 - part)).clamp(0.0, (BANDS - 1) as f64);
        let (at, rest) = (from as usize, from.fract());
        goal[at] + (goal[(at + 1).min(BANDS - 1)] - goal[at]) * rest
    })
}

/// How far a singer stands over all others in each band where it is needed to
/// be understood, in dB.
fn over_the_band(hz: f64) -> Option<f64> {
    match hz {
        hz if hz < 300.0 => None,
        hz if hz < 900.0 => Some(0.0),
        hz if hz < 1_500.0 => Some(2.0),
        hz if hz < 5_500.0 => Some(5.0),
        _ => None,
    }
}
/// How far bass and drums stand over the rest in the low end.
const LOW_OVER_REST: f64 = 9.0;

/// How ready a track is to make room for the lead.
fn gives_way(role: Role) -> f64 {
    match role {
        Role::LeadVocal | Role::Speech => 0.0,
        Role::Bass | Role::Kick => 0.3,
        Role::Drums | Role::Snare | Role::Cymbals => 0.5,
        _ => 1.0,
    }
}

/// Who sings in each moment that was measured.
pub(super) struct Songs {
    /// Whether the own voice of a mic is heard, where that is known.
    pub(super) sung: Vec<Option<Vec<bool>>>,
    pub(super) leads: Vec<Option<usize>>,
}
impl Songs {
    pub(super) fn new(
        tracks: &[TrackMix],
        raw: &[Vec<Part>],
        voices: &Voices,
        (places, seconds): (&[usize], f64),
    ) -> Self {
        let count = raw.iter().filter_map(|p| p.first()).map(|p| p.moments.len()).max();
        let count = count.unwrap_or(0);
        let sung = tracks.iter().map(|t| {
            let sung = voices.sung(t.track, places, (count, seconds));
            // Too little says nothing.
            sung.filter(|s| t.skipped.is_none() && s.iter().filter(|s| **s).count() >= 8)
        });
        let leads = places.iter().flat_map(|place| {
            let lead = voices.leads.get(*place).copied().flatten();
            let lead = lead.filter(|n| tracks[*n].role == Role::LeadVocal);
            std::iter::repeat_n(lead, count)
        });
        Self {
            sung: sung.collect(),
            leads: leads.collect(),
        }
    }
    pub(super) fn sings(&self, track: usize, moment: usize) -> bool {
        let sung = self.sung.get(track).and_then(Option::as_ref);
        sung.is_none_or(|s| s.get(moment).copied().unwrap_or(false))
    }
}

/// Who covers whom, from all moments together. What covers the lead gives way
/// where the lead needs it, and what is not low leaves the low end to bass and
/// drums, which share it: each has the part where it is stronger.
pub(super) fn make_room(
    tracks: &[TrackMix],
    parts: &[Vec<Part>],
    songs: &Songs,
    room: &mut [Bands],
) {
    let used: Vec<usize> = (0..tracks.len())
        .filter(|n| tracks[*n].skipped.is_none())
        .collect();
    let moments: Vec<Vec<&(f64, Bands)>> = parts
        .iter()
        .map(|p| p.iter().flat_map(|p| &p.moments).collect())
        .collect();
    let gain: Vec<f64> = tracks.iter().map(|t| power(t.level_db)).collect();
    let at = |track: usize, moment: usize, band: usize| -> f64 {
        moments[track].get(moment).map_or(0.0, |m| m.1[band] * gain[track])
    };
    let count = used.iter().map(|n| moments[*n].len()).max().unwrap_or(0);
    // The asked distance less the measured one, and who is in the way.
    let mut give = |over: &[usize], under: &[usize], when: &[usize], band: usize, want: f64| {
        let (mut far, mut others) = (0.0, vec![0.0; under.len()]);
        for moment in when {
            let near = |track: usize| {
                // Low sound covers what is over it, and a little below.
                at(track, *moment, band)
                    + band.checked_sub(1).map_or(0.0, |b| at(track, *moment, b) * 0.15)
            };
            let own: f64 = over.iter().map(|n| at(*n, *moment, band)).sum();
            let each: Vec<f64> = under.iter().map(|n| near(*n)).collect();
            let all: f64 = each.iter().sum();
            far += db(own / all.max(1e-14)).clamp(-20.0, 20.0);
            for (sum, v) in others.iter_mut().zip(each) {
                *sum += v / all.max(1e-14);
            }
        }
        let need = (want - far / when.len().max(1) as f64).clamp(0.0, 8.0);
        for (track, share) in under.iter().zip(others) {
            let share = (share / when.len().max(1) as f64).sqrt();
            let value = &mut room[*track][band];
            *value = (*value - need * share * 0.6).max(-6.0);
        }
    };
    let who = |is: &dyn Fn(Role) -> bool| -> Vec<usize> {
        used.iter().copied().filter(|n| is(tracks[*n].role)).collect()
    };
    let others = who(&|r| gives_way(r) == 1.0);
    let leads = who(&|r| r == Role::LeadVocal);
    for lead in &leads {
        let level = |moment: usize| -> f64 { (0..BANDS).map(|b| at(*lead, moment, b)).sum() };
        // With one lead, all of the take is about it.
        let led = |m: usize| match songs.leads.get(m).copied().flatten() {
            Some(who) => who == *lead,
            None => leads.len() == 1,
        };
        let mut when: Vec<usize> =
            (0..count).filter(|m| led(*m) && songs.sings(*lead, *m)).collect();
        let mut levels: Vec<f64> = when.iter().map(|m| level(*m)).collect();
        levels.sort_by(f64::total_cmp);
        let sung = levels.get(levels.len() * 9 / 10).copied().unwrap_or(0.0) * power(-12.0);
        when.retain(|m| level(*m) > sung.max(1e-13));
        for (band, hz) in CENTRES.into_iter().enumerate() {
            if let Some(want) = over_the_band(hz).filter(|_| !when.is_empty()) {
                give(&[*lead], &others, &when, band, want);
            }
        }
    }
    let low = who(&|r| matches!(r, Role::Bass | Role::Kick | Role::Drums));
    let high = who(&|r| !matches!(r, Role::Bass | Role::Kick | Role::Drums));
    let all: Vec<usize> = (0..count).collect();
    if !low.is_empty() {
        for band in 0..6 {
            give(&low, &high, &all, band, LOW_OVER_REST);
        }
    }
    let mean = |who: &[usize]| -> Bands {
        std::array::from_fn(|b| {
            let sum = all.iter().map(|m| who.iter().map(|n| at(*n, *m, b)).sum::<f64>());
            db(sum.sum::<f64>().max(1e-14))
        })
    };
    // What has the most of its sound in a band keeps it, and the others leave
    // it a little.
    let mut at_home = |who: &[usize], bands: std::ops::Range<usize>, much: f64, most: f64| {
        let own: Vec<Bands> = who
            .iter()
            .map(|n| {
                let own = mean(&[*n]);
                let middle = own[bands.clone()].iter().sum::<f64>() / bands.len() as f64;
                own.map(|v| v - middle)
            })
            .collect();
        for band in bands.clone() {
            let best = own.iter().map(|o| o[band]).fold(-200.0, f64::max);
            for (track, own) in who.iter().zip(&own) {
                let less = ((best - own[band]) * much).min(most);
                room[*track][band] = room[*track][band].min(-less);
            }
        }
    };
    if !who(&|r| r == Role::Bass).is_empty() {
        at_home(&low, 1..7, 0.4, 2.5);
    }
    at_home(&who(&|r| gives_way(r) == 1.0), 7..24, 0.25, 3.0);
}

/// How much each band of each track counts in the whole mix, 0 to 1. A band of
/// the equaliser is wasted where nobody could hear it.
pub(super) fn audible(tracks: &[TrackMix], parts: &[Vec<Part>], heard: &mut [Bands]) {
    let used: Vec<&TrackMix> = tracks.iter().filter(|t| t.skipped.is_none()).collect();
    let mut sums = vec![([0.0; BANDS], 0.0); used.len()];
    let places = used.iter().map(|t| parts[t.track].len()).max().unwrap_or(0);
    for place in 0..places {
        let of = |t: &TrackMix| parts[t.track].get(place).map_or(&[][..], |p| &p.moments);
        let count = used.iter().map(|t| of(t).len()).max().unwrap_or(0);
        for moment in 0..count {
            let own = used.iter().map(|t| {
                let gain = power(t.level_db);
                of(t).get(moment).map_or([0.0; BANDS], |m| m.1.map(|v| v * gain))
            });
            let own: Vec<Bands> = own.collect();
            let all: Bands = std::array::from_fn(|b| own.iter().map(|o| o[b]).sum());
            for ((sum, count), own) in sums.iter_mut().zip(&own) {
                *count += 1.0;
                for b in 0..BANDS {
                    sum[b] += own[b] / all[b].max(1e-14);
                }
            }
        }
    }
    for (track, (sum, count)) in used.iter().zip(sums) {
        // All of it from one part in ten, nothing under one in a hundred.
        heard[track.track] =
            sum.map(|v| ((db(v / f64::max(count, 1.0)) + 20.0) / 10.0).clamp(0.0, 1.0));
    }
}

impl Studio<'_> {
    /// Low cuts, from the recorded sound. Returns that sound behind them.
    pub(super) fn clean(&self, tracks: &mut [TrackMix]) -> io::Result<Vec<Vec<Part>>> {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let (from, to) = habit(track.role).low_cut;
            let heard = &self.take.heard[track.track];
            let top = heard.moments.iter().map(|m| m.level).fold(-120.0, f64::max);
            let mut low: Vec<f64> = heard
                .moments
                .iter()
                .filter(|m| m.level > top - 20.0)
                .filter_map(|m| m.lowest)
                .collect();
            low.sort_by(f64::total_cmp);
            // Under the lowest notes. Without a tone, in the middle.
            let hz = match low.get(low.len() / 10) {
                Some(hz) if is_vocal(track.role) => (hz * 0.85).clamp(from, to),
                Some(hz) if to > 65.0 => (hz * 0.75).clamp(from, to),
                _ => (from + to) / 2.0,
            };
            track.filters = vec![Filter::LowCut {
                hz: (hz / 5.0).round() * 5.0,
            }];
        }
        self.parts(tracks, 5.0)
    }

    /// Four bands at most: first what is wrong with the sound itself, then room
    /// for the others and what the whole mix needs, all in one curve.
    pub(super) fn equalise(
        &self,
        tracks: &mut [TrackMix],
        raw: &[Vec<Part>],
        room: &[Bands],
        bias: &[Bands],
        heard: &[Bands],
        songs: &Songs,
    ) {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let role = track.role;
            // Only while somebody sings into it: all mics hear the same band.
            let all = raw[track.track].iter().flat_map(|p| p.moments.iter().copied());
            let (moments, rest): (Vec<_>, Vec<_>) =
                all.enumerate().partition(|(n, _)| songs.sings(track.track, *n));
            let own = |all: Vec<(usize, (f64, Bands))>| -> Vec<(f64, Bands)> {
                all.into_iter().map(|m| m.1).collect()
            };
            let (moments, rest) = (own(moments), own(rest));
            let loud = loud_level(&moments, 0.9);
            let has = smooth(&mean_bands(moments.iter(), loud - 12.0).map(db));
            let floor = if rest.len() < 8 {
                let quiet = loud_level(&moments, 0.1);
                mean_bands(moments.iter().filter(|m| m.0 <= quiet), -200.0)
            } else {
                let usual = loud_level(&rest, 0.5);
                mean_bands(rest.iter().filter(|m| m.0 <= usual), -200.0)
            };
            let floor = floor.map(db);
            let goal = wanted_from(role, self.lowest(track.track));
            let most = has.iter().copied().fold(-200.0, f64::max);
            let top = goal.iter().copied().fold(-200.0, f64::max);
            let mut weight: Bands = std::array::from_fn(|n| {
                // What matters is what the ear gets of it, and nothing can be
                // made louder that is not there.
                let wanted = ((goal[n] - top + 30.0) / 30.0).clamp(0.0, 1.0);
                let there = ((has[n] - most + 40.0) / 12.0).clamp(0.0, 1.0);
                // The bottom of the mix hangs on these alone.
                let bottom = matches!(role, Role::Bass | Role::Kick) && CENTRES[n] < 130.0;
                wanted * there * heard[track.track][n] * if bottom { 2.0 } else { 1.0 }
            });
            if let Some(Filter::LowCut { hz }) = track.filters.first() {
                for (weight, centre) in weight.iter_mut().zip(CENTRES) {
                    if centre < hz * 1.2 {
                        *weight = 0.0;
                    }
                }
            }
            let own = repair(&has, &goal, &weight, 1.5);
            let n = track.track;
            let error: Bands =
                std::array::from_fn(|b| 0.85 * own[b] + room[n][b] + bias[n][b]);
            let mut limits = habit(role).limits;
            let mut highs = f64::INFINITY;
            let words = if is_vocal(role) { 2.5 } else { f64::INFINITY };
            if is_vocal(role) || role == Role::Speech {
                // Highs that are hardly over the sound of the others would
                // only bring those, and sharp ones stay sharp.
                let clear = HIGHS.map(|b| has[b] - floor[b]).sum::<f64>();
                let clear = (clear / HIGHS.len() as f64 * 0.6).max(3.0);
                highs = hiss(&raw[n]).map_or(clear, |v| clear.min(HISS - v));
                limits.boost = limits.boost.min(clear);
            }
            if !track.sure {
                limits.boost *= 0.8;
            }
            if track.low.is_some() {
                (limits.boost, limits.shelf, highs) = (0.0, 0.0, 0.0);
            }
            track.filters.truncate(1);
            let ring = without_ring(&self.take.heard[n]);
            let count = 4 - usize::from(ring.is_some());
            track.filters.extend(ring);
            let wish = Wish {
                error,
                weight,
                limits: &limits,
                highs,
                words,
                rate: self.rate(),
            };
            track.filters.extend(fit(&wish, count));
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].filters = tracks[one].filters.clone();
        }
    }
    /// The lowest tone in the middle of all moments.
    fn lowest(&self, track: usize) -> Option<f64> {
        let moments = &self.take.heard[track].moments;
        let top = moments.iter().map(|m| m.level).fold(-120.0, f64::max);
        let loud = moments.iter().filter(|m| m.level > top - 20.0);
        let mut low: Vec<f64> = loud.filter_map(|m| m.lowest).collect();
        low.sort_by(f64::total_cmp);
        low.get(low.len() / 2).copied()
    }
}

/// How loud the sharpest sounds of a voice may be against its loud moments,
/// in dB.
const HISS: f64 = -9.0;
/// How loud they are.
fn hiss(parts: &[Part]) -> Option<f64> {
    let mut sharp = Levels::new();
    for part in parts {
        sharp.join(part.hiss.as_ref()?);
    }
    let levels = joined(parts);
    let loud = levels.part(0.95, levels.part(0.5, -100.0));
    Some(sharp.part(0.99, -109.0) - loud)
}

/// Where the mix is still away from a finished one, the tracks that make this
/// part of the sound go there.
pub(super) fn lean(tracks: &[TrackMix], parts: &[Vec<Part>], tone: &Bands, bias: &mut [Bands]) {
    let total: f64 = tone.iter().sum();
    let goal = WHOLE.map(power);
    let goal_sum: f64 = goal.iter().sum();
    let missing = smooth(&std::array::from_fn(|n| {
        db(goal[n] / goal_sum) - db(tone[n] / total)
    }));
    let own: Vec<Bands> = tracks
        .iter()
        .map(|t| {
            let all = parts[t.track].iter().flat_map(|p| &p.moments);
            mean_bands(all, -200.0).map(|v| v * power(t.level_db))
        })
        .collect();
    for (track, bands) in tracks.iter().zip(&own) {
        if track.skipped.is_some() {
            continue;
        }
        for n in 0..BANDS {
            let all: f64 = own.iter().map(|b| b[n]).sum();
            let share = (bands[n] / all.max(1e-30)).sqrt();
            // The lead fills its own range, not what lies next to it, and what
            // is too much there goes from the others first.
            let words = over_the_band(CENTRES[n]);
            let covers = gives_way(track.role) == 1.0 && words.is_some();
            let leads = gives_way(track.role) == 0.0 && words.is_some_and(|w| w > 0.0);
            let part = match missing[n] > 0.0 {
                true if covers => 0.4,
                false if leads => 0.5,
                _ => 0.8,
            };
            let more = part * share * missing[n].clamp(-8.0, 8.0);
            let value = &mut bias[track.track][n];
            *value = (*value + more).clamp(-7.0, 7.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RATE: u32 = 48_000;

    fn left(wish: &Wish, filters: &[Filter]) -> f64 {
        let done = change(filters, RATE);
        let left = wish.centred(&std::array::from_fn(|n| wish.error[n] - done[n]));
        let sum: f64 = left.iter().zip(&wish.weight).map(|(e, w)| e * e * w).sum();
        (sum / wish.total()).sqrt()
    }

    #[test]
    fn a_few_filters_undo_a_known_fault_within_their_limits() {
        // Boomy, honky and dull, as a close microphone in a bad room.
        let bell = |hz, db, q| Filter::Bell { hz, db, q };
        let fault = [bell(250.0, 6.0, 1.0), bell(1_600.0, 5.0, 1.4)];
        let dull = Filter::HighShelf { hz: 5_000.0, db: -4.0 };
        let done = change(&[&fault[..], &[dull]].concat(), RATE);
        let limits = Limits { cut: 8.0, boost: 4.0, shelf: 6.0, low: 0.0 };
        let mut wish = Wish {
            error: done.map(|v| -v),
            weight: [1.0; BANDS],
            limits: &limits,
            highs: f64::INFINITY,
            words: f64::INFINITY,
            rate: RATE,
        };
        let filters = fit(&wish, 4);
        assert!(filters.len() <= 4);
        assert!(left(&wish, &filters) < 0.45 * left(&wish, &[]), "{filters:?}");
        // A mic whose highs must stay down gets them by no other way either.
        wish.highs = 1.0;
        let done = change(&fit(&wish, 4), RATE);
        let mean = |b: std::ops::Range<usize>| {
            let count = b.len() as f64;
            done[b].iter().sum::<f64>() / count
        };
        assert!(mean(HIGHS) - mean(MIDDLE) < 1.6);
        // Nobody touches a sound that is right.
        wish.error = [0.8; BANDS];
        assert!(fit(&wish, 4).is_empty());
    }
}
