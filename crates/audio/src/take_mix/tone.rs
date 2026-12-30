//! Thirds of an octave: what a track of each kind sounds like in a finished
//! mix, and the few filters that bring a recorded one there.
use super::{
    db, habit, is_vocal, loud_level, mean_bands, pairs, role::Role, Part, Studio, TrackMix,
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
    -25.0, -14.0, -13.0, -13.4, -14.7, -15.3, -14.5, -15.6, -15.7, -16.0, -15.4, -14.6, -12.8,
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

const OFFER: f64 = 6.0;

/// The filters, `count` at most, that change the sound by about `error` dB
/// where `weight` says that it matters. The level is left to the fader.
pub(super) fn fit(
    error: &Bands,
    weight: &Bands,
    count: usize,
    limits: &Limits,
    rate: u32,
) -> Vec<Filter> {
    let total: f64 = weight.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let centred = |values: &Bands| -> Bands {
        let middle = values.iter().zip(weight).map(|(v, w)| v * w).sum::<f64>() / total;
        values.map(|v| v - middle)
    };
    let mut offers: Vec<Filter> = Vec::new();
    for hz in [80.0, 120.0, 180.0, 260.0] {
        offers.push(Filter::LowShelf { hz, db: OFFER });
    }
    for hz in [2_500.0, 3_500.0, 5_000.0, 7_000.0] {
        offers.push(Filter::HighShelf { hz, db: OFFER });
    }
    for hz in &CENTRES[1..23] {
        for q in [0.7, 1.0, 1.5, 2.5] {
            offers.push(Filter::Bell {
                hz: *hz,
                db: OFFER,
                q,
            });
        }
    }
    // Whether there is anything to make louder.
    let matters: Vec<bool> = offers
        .iter()
        .map(|f| {
            let near = CENTRES.iter().position(|hz| *hz >= hz_of(f) * 0.95);
            near.is_some_and(|n| weight[n] > 0.25)
        })
        .collect();
    let shapes: Vec<Bands> = offers
        .iter()
        .map(|f| centred(&change(&[*f], rate)))
        .collect();
    let with = |filter: Filter, gain: f64| match filter {
        Filter::Bell { hz, q, .. } => Filter::Bell { hz, db: gain, q },
        Filter::LowShelf { hz, .. } => Filter::LowShelf { hz, db: gain },
        Filter::HighShelf { hz, .. } => Filter::HighShelf { hz, db: gain },
        Filter::LowCut { hz } => Filter::LowCut { hz },
    };
    let cost = |left: &Bands| -> f64 { left.iter().zip(weight).map(|(e, w)| e * e * w).sum() };
    // Two at the same place would only fight or add up.
    let apart = |a: &Filter, b: &Filter| match (a, b) {
        (Filter::LowShelf { .. }, Filter::LowShelf { .. })
        | (Filter::HighShelf { .. }, Filter::HighShelf { .. }) => false,
        _ => (hz_of(a) / hz_of(b)).log2().abs() > 0.8,
    };
    let best = |left: &Bands, others: &[Filter]| -> Option<(Filter, f64)> {
        let mut best = None;
        let mut least = cost(left) - total * 0.12;
        let there = change(others, rate);
        for ((offer, shape), matters) in offers.iter().zip(&shapes).zip(&matters) {
            if !others.iter().all(|other| apart(offer, other)) {
                continue;
            }
            let (mut up, mut down) = (0.0, 0.0);
            for ((e, h), w) in left.iter().zip(shape).zip(weight) {
                up += e * h * w;
                down += h * h * w;
            }
            // Small moves are preferred to large ones that hardly help more.
            let gain = OFFER * up / (down + total * 0.6);
            let gain = match offer {
                Filter::Bell { hz, q, .. } => {
                    // Narrow filters take away. They do not add. Nor does one
                    // add mud where a track is not at home.
                    let mud = limits.low == 0.0 && *hz < 350.0;
                    let most = if *q > 1.2 || mud || !matters {
                        0.0
                    } else {
                        limits.boost
                    };
                    // And a wide one leaves no hole.
                    let least = if *q < 1.2 { limits.cut * 0.7 } else { limits.cut };
                    gain.clamp(-least, most)
                }
                Filter::LowShelf { .. } => gain.clamp(-limits.cut, limits.low),
                _ => gain.clamp(-limits.cut, limits.shelf),
            };
            let gain = (gain * 2.0).round() / 2.0;
            if gain.abs() < 1.0 {
                continue;
            }
            let filter = with(*offer, gain);
            let done = change(&[filter], rate);
            let most = limits.shelf.max(limits.boost) + 1.5;
            let sums = there.iter().zip(&done).map(|(a, b)| a + b);
            if sums.clone().any(|v| v > most) || sums.zip(CENTRES).any(|(v, hz)| {
                // The low cut is not part of this.
                v < -limits.cut - 2.0 && hz > 60.0
            }) {
                continue;
            }
            let done = centred(&done);
            let rest = cost(&std::array::from_fn(|n| left[n] - done[n]));
            if rest < least {
                least = rest;
                best = Some((filter, rest));
            }
        }
        best
    };
    let left = |filters: &[Filter]| -> Bands {
        let done = centred(&change(filters, rate));
        let error = centred(error);
        std::array::from_fn(|n| error[n] - done[n])
    };
    let mut filters: Vec<Filter> = Vec::new();
    while filters.len() < count {
        match best(&left(&filters), &filters) {
            Some((filter, _)) => filters.push(filter),
            None => break,
        }
    }
    // Each one again, now that the others are there.
    for _ in 0..2 {
        for n in 0..filters.len() {
            let old = filters[n];
            let before = cost(&left(&filters));
            filters.remove(n);
            match best(&left(&filters), &filters) {
                Some((new, rest)) if rest < before => filters.insert(n, new),
                _ => filters.insert(n, old),
            }
        }
    }
    filters.sort_by(|a, b| hz_of(a).total_cmp(&hz_of(b)));
    for filter in &mut filters {
        if let Filter::Bell { hz, .. } = filter {
            let digit = if *hz < 1_000.0 { 10.0 } else { 100.0 };
            *hz = (*hz / digit).round() * digit;
        }
    }
    filters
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
                Some(hz) if to > 65.0 => (hz * 0.75).clamp(from, to),
                _ => (from + to) / 2.0,
            };
            track.filters = vec![Filter::LowCut {
                hz: (hz / 5.0).round() * 5.0,
            }];
        }
        self.parts(tracks, 5.0)
    }

    /// Four bands at most, from what is missing or too much.
    pub(super) fn equalise(&self, tracks: &mut [TrackMix], raw: &[Vec<Part>], bias: &[Bands]) {
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let role = track.role;
            let moments: Vec<(f64, Bands)> = raw[track.track]
                .iter()
                .flat_map(|p| p.moments.iter().copied())
                .collect();
            let loud = loud_level(&moments, 0.9);
            let has = mean_bands(moments.iter(), loud - 12.0).map(db);
            let quiet = loud_level(&moments, 0.1);
            let floor = moments.iter().filter(|m| m.0 <= quiet);
            let floor = mean_bands(floor, -200.0).map(db);
            let has = smooth(&has);
            let goal = wanted(role);
            let most = has.iter().copied().fold(-200.0, f64::max);
            let top = goal.iter().copied().fold(-200.0, f64::max);
            let mut weight: Bands = std::array::from_fn(|n| {
                // What matters is what the ear gets of it, and nothing can be
                // made louder that is not there.
                let wanted = ((goal[n] - top + 30.0) / 30.0).clamp(0.0, 1.0);
                let there = ((has[n] - most + 50.0) / 12.0).clamp(0.0, 1.0);
                let clear = if track.gate.is_some() && goal[n] > has[n] {
                    ((has[n] - floor[n]) / 10.0).clamp(0.2, 1.0)
                } else {
                    1.0
                };
                wanted * there * clear
            });
            if let Some(Filter::LowCut { hz }) = track.filters.first() {
                for (weight, centre) in weight.iter_mut().zip(CENTRES) {
                    if centre < hz * 1.2 {
                        *weight = 0.0;
                    }
                }
            }
            let error: Bands =
                std::array::from_fn(|n| 0.8 * (goal[n] - has[n]) + bias[track.track][n]);
            track.filters.truncate(1);
            let ring = without_ring(&self.take.heard[track.track]);
            let count = 4 - usize::from(ring.is_some());
            track.filters.extend(ring);
            let limits = habit(role).limits;
            track
                .filters
                .extend(fit(&error, &weight, count, &limits, self.rate()));
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].filters = tracks[one].filters.clone();
        }
    }
}

/// Where the mix is still away from a finished one, the tracks that make this
/// part of the sound go there. What covers the words of the lead makes room.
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
    let lead: Bands = std::array::from_fn(|n| {
        let leads = tracks.iter().zip(&own);
        let leads = leads.filter(|(t, _)| t.role == Role::LeadVocal);
        leads.map(|(_, b)| b[n]).sum()
    });
    for (track, bands) in tracks.iter().zip(&own) {
        if track.skipped.is_some() {
            continue;
        }
        for n in 0..BANDS {
            let all: f64 = own.iter().map(|b| b[n]).sum();
            let share = (bands[n] / all.max(1e-30)).sqrt();
            let part = if track.role == Role::LeadVocal { 0.5 } else { 0.8 };
            let mut more = part * share * missing[n].clamp(-8.0, 8.0);
            let covers = !is_vocal(track.role) && !matches!(track.role, Role::Speech | Role::Bass);
            if covers && (1_600.0..3_600.0).contains(&CENTRES[n]) && lead[n] > 0.0 {
                more -= (db(bands[n] / lead[n]) + 7.0).clamp(0.0, 5.0) * 0.7;
            }
            let value = &mut bias[track.track][n];
            *value = (*value + more).clamp(-7.0, 7.0);
        }
    }
}
