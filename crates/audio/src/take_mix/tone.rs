//! Thirds of an octave: what a track of each kind sounds like in a finished
//! mix, and the few filters that bring a recorded one there.
use super::role::Role;
use crate::take_eq::{Filter, Section};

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
