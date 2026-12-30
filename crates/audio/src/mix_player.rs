//! Plays a [`MixPlan`] while a take is listened to. Everything runs in the
//! audio callback: all memory is there from the start and nothing waits.
use crate::{
    invalid,
    take_eq::{Filter, Section},
    take_mix::{Comp, Delay, Gate, MixPlan, Reverb, Skipped},
};
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::{PI, TAU},
    io,
    sync::atomic::{AtomicU64, Ordering},
    sync::Arc,
};

/// Frames between two decisions of gates and compressors.
const STEP: usize = 16;
const GATE_MS: f64 = 5.0;
pub(crate) const COMP_MS: f64 = 15.0;
/// The mix never goes over this.
const CEILING: f32 = 0.891;
/// Frames that the limiter looks ahead.
const AHEAD: usize = 96;
const LINES: usize = 16;

fn gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}
/// What is left of a value after `frames` when it falls with `ms`.
fn falls(ms: f64, frames: f64, rate: f64) -> f64 {
    (-frames * 1000.0 / (ms.max(0.05) * rate)).exp()
}

/// The mean power of the last moments.
#[derive(Clone, Copy)]
pub(crate) struct Meter {
    keep: f64,
    power: f64,
}
impl Meter {
    pub(crate) fn new(ms: f64, rate: f64) -> Self {
        Self {
            keep: falls(ms, 1.0, rate),
            power: 0.0,
        }
    }
    #[inline]
    pub(crate) fn hear(&mut self, sample: f64) {
        let power = sample * sample;
        self.power = power + (self.power - power) * self.keep;
    }
    pub(crate) fn db(&self) -> f64 {
        10.0 * (self.power + 1e-14).log10()
    }
}

/// A gain that moves in straight lines between two decisions.
struct Ride {
    meter: Meter,
    db: f64,
    now: f64,
    move_by: f64,
}
impl Ride {
    fn new(ms: f64, rate: f64) -> Self {
        Self {
            meter: Meter::new(ms, rate),
            db: 0.0,
            now: 1.0,
            move_by: 0.0,
        }
    }
    fn follow(&mut self, want: f64, keep: f64) {
        self.db = want + (self.db - want) * keep;
        self.move_by = (gain(self.db) - self.now) / STEP as f64;
    }
    fn reset(&mut self) {
        self.meter.power = 0.0;
        self.db = 0.0;
        self.now = 1.0;
        self.move_by = 0.0;
    }
}
struct Gating {
    set: Gate,
    ride: Ride,
    hold: u32,
    left: u32,
    up: f64,
    down: f64,
}
struct Pressing {
    set: Comp,
    ride: Ride,
    down: f64,
    up: f64,
    makeup: f64,
}

/// One track: low cut, gate, equaliser and compressor, in this order.
pub(crate) struct Strip {
    cuts: Vec<Section>,
    gate: Option<Gating>,
    eq: Vec<Section>,
    comp: Option<Pressing>,
    at: usize,
}
impl Strip {
    pub(crate) fn new(
        filters: &[Filter],
        gate: Option<Gate>,
        comp: Option<Comp>,
        rate: u32,
    ) -> io::Result<Self> {
        let within = |v: f64, from: f64, to: f64| (from..=to).contains(&v);
        if filters.len() > 8
            || gate.is_some_and(|g| {
                !within(g.threshold_db, -120.0, 0.0)
                    || !within(g.range_db, 0.0, 100.0)
                    || !within(g.attack_ms, 0.0, 1_000.0)
                    || !within(g.hold_ms, 0.0, 5_000.0)
                    || !within(g.release_ms, 1.0, 5_000.0)
            })
            || comp.is_some_and(|c| {
                !within(c.threshold_db, -120.0, 0.0)
                    || !within(c.ratio, 1.0, 100.0)
                    || !within(c.attack_ms, 0.0, 1_000.0)
                    || !within(c.release_ms, 1.0, 5_000.0)
                    || !within(c.makeup_db, -24.0, 40.0)
            })
        {
            return Err(invalid("invalid mix"));
        }
        let hz = f64::from(rate);
        let step = STEP as f64;
        let sections = |cuts: bool| -> io::Result<Vec<Section>> {
            filters
                .iter()
                .filter(|f| matches!(f, Filter::LowCut { .. }) == cuts)
                .map(|f| Section::new(*f, rate))
                .collect()
        };
        Ok(Self {
            cuts: sections(true)?,
            gate: gate.map(|set| Gating {
                set,
                ride: Ride::new(GATE_MS, hz),
                hold: (set.hold_ms * hz / 1000.0 / step) as u32,
                left: 0,
                up: falls(set.attack_ms, step, hz),
                down: falls(set.release_ms, step, hz),
            }),
            eq: sections(false)?,
            comp: comp.map(|set| Pressing {
                set,
                ride: Ride::new(COMP_MS, hz),
                down: falls(set.attack_ms, step, hz),
                up: falls(set.release_ms, step, hz),
                makeup: gain(set.makeup_db),
            }),
            at: 0,
        })
    }
    pub(crate) fn reset(&mut self) {
        for section in self.cuts.iter_mut().chain(&mut self.eq) {
            section.reset();
        }
        if let Some(gate) = &mut self.gate {
            gate.ride.reset();
            gate.left = gate.hold;
        }
        if let Some(comp) = &mut self.comp {
            comp.ride.reset();
        }
        self.at = 0;
    }
    #[inline]
    pub(crate) fn next(&mut self, sample: f64) -> f64 {
        let decide = self.at == 0;
        self.at = (self.at + 1) % STEP;
        let mut y = sample;
        for section in &mut self.cuts {
            y = section.next(y);
        }
        if let Some(gate) = &mut self.gate {
            gate.ride.meter.hear(y);
            if decide {
                if gate.ride.meter.db() > gate.set.threshold_db {
                    gate.left = gate.hold;
                    gate.ride.follow(0.0, gate.up);
                } else if gate.left > 0 {
                    gate.left -= 1;
                    gate.ride.follow(0.0, gate.up);
                } else {
                    gate.ride.follow(-gate.set.range_db, gate.down);
                }
            }
            gate.ride.now += gate.ride.move_by;
            y *= gate.ride.now;
        }
        for section in &mut self.eq {
            y = section.next(y);
        }
        if let Some(comp) = &mut self.comp {
            comp.ride.meter.hear(y);
            if decide {
                let over = (comp.ride.meter.db() - comp.set.threshold_db).max(0.0);
                let want = -over * (1.0 - 1.0 / comp.set.ratio);
                let keep = if want < comp.ride.db { comp.down } else { comp.up };
                comp.ride.follow(want, keep);
            }
            comp.ride.now += comp.ride.move_by;
            y *= comp.ride.now * comp.makeup;
        }
        y
    }
}

/// Low and high cut of an effect.
struct Band([Section; 2]);
impl Band {
    fn new(low: f64, high: f64, rate: u32) -> io::Result<Self> {
        Ok(Self([
            Section::new(Filter::LowCut { hz: low }, rate)?,
            Section::high_cut(high, rate)?,
        ]))
    }
    #[inline]
    fn next(&mut self, x: f64) -> f64 {
        let y = self.0[0].next(x);
        self.0[1].next(y)
    }
    fn reset(&mut self) {
        self.0.iter_mut().for_each(Section::reset);
    }
}

struct Ring {
    samples: Vec<f32>,
    at: usize,
}
impl Ring {
    fn new(frames: usize) -> Self {
        Self {
            samples: vec![0.0; frames.max(1)],
            at: 0,
        }
    }
    /// The oldest sample. `push` then takes its place.
    #[inline]
    fn oldest(&self) -> f32 {
        self.samples[self.at]
    }
    #[inline]
    fn push(&mut self, sample: f32) {
        self.samples[self.at] = sample;
        self.at += 1;
        if self.at == self.samples.len() {
            self.at = 0;
        }
    }
    #[inline]
    fn swap(&mut self, sample: f32) -> f32 {
        let out = self.oldest();
        self.push(sample);
        out
    }
    fn reset(&mut self) {
        self.samples.fill(0.0);
    }
}

/// A hall: sixteen delays that feed each other, with highs that die first.
struct Hall {
    band: Band,
    before: Ring,
    spread: [Ring; 4],
    lines: Vec<Ring>,
    keep: [f32; LINES],
    damp: f32,
    dull: [f32; LINES],
    /// A slow drift of the tap of each line, which takes the metal out.
    turn: [(f32, f32); LINES],
    spin: (f32, f32),
    tick: usize,
    level: f32,
}
impl Hall {
    fn new(set: &Reverb, rate: u32) -> io::Result<Self> {
        if !(0.1..=20.0).contains(&set.seconds) || !(0.0..=500.0).contains(&set.predelay_ms) {
            return Err(invalid("invalid reverb"));
        }
        let hz = f64::from(rate);
        let scale = hz / 48_000.0;
        const LENGTHS: [usize; LINES] = [
            1433, 1601, 1867, 2053, 2251, 2399, 2617, 2797, 2999, 3203, 3407, 3607, 3823, 4021,
            4229, 4447,
        ];
        let long = |frames: usize| (frames as f64 * scale) as usize;
        let slow = TAU * 0.7 * STEP as f64 / hz;
        let mut hall = Self {
            band: Band::new(set.low_cut_hz, set.high_cut_hz, rate)?,
            before: Ring::new((set.predelay_ms * hz / 1000.0) as usize),
            spread: [142, 379, 107, 277].map(|n| Ring::new(long(n))),
            keep: LENGTHS.map(|n| 10f64.powf(-3.0 * n as f64 / 48_000.0 / set.seconds) as f32),
            lines: LENGTHS.iter().map(|n| Ring::new(long(*n))).collect(),
            damp: falls(1000.0 / (TAU * 5_500.0), 1.0, hz) as f32 * 0.45,
            dull: [0.0; LINES],
            turn: std::array::from_fn(|n| {
                let at = TAU * n as f64 / LINES as f64;
                (at.cos() as f32, at.sin() as f32)
            }),
            spin: (slow.cos() as f32, slow.sin() as f32),
            tick: 0,
            level: 1.0,
        };
        // As loud as what is sent to it, whatever its length.
        let (mut wet, mut dry) = (0.0, 0.0);
        let mut band = Band::new(set.low_cut_hz, set.high_cut_hz, rate)?;
        for n in 0..(hz * (set.seconds * 0.7 + 0.2)) as usize {
            let click = if n == 0 { 1.0 } else { 0.0 };
            dry += band.next(click).powi(2);
            let [l, r] = hall.next(click);
            wet += (f64::from(l).powi(2) + f64::from(r).powi(2)) / 2.0;
        }
        hall.level = (dry / wet.max(1e-12)).sqrt() as f32;
        hall.reset();
        Ok(hall)
    }
    fn reset(&mut self) {
        self.band.reset();
        self.before.reset();
        self.spread.iter_mut().for_each(Ring::reset);
        self.lines.iter_mut().for_each(Ring::reset);
        self.dull = [0.0; LINES];
    }
    #[inline]
    fn next(&mut self, x: f64) -> [f32; 2] {
        // The offset keeps the tail out of numbers too small to be fast.
        let mut x = self.before.swap(self.band.next(x) as f32) + 1e-18;
        for ring in &mut self.spread {
            let old = ring.oldest();
            let new = x - 0.62 * old;
            ring.push(new);
            x = old + 0.62 * new;
        }
        if self.tick == 0 {
            for turn in &mut self.turn {
                let (c, s) = *turn;
                *turn = (
                    c * self.spin.0 - s * self.spin.1,
                    s * self.spin.0 + c * self.spin.1,
                );
                // Stays on the circle.
                let fix = 1.5 - 0.5 * (turn.0 * turn.0 + turn.1 * turn.1);
                turn.0 *= fix;
                turn.1 *= fix;
            }
        }
        self.tick = (self.tick + 1) % STEP;
        let mut v = [0f32; LINES];
        for (n, ring) in self.lines.iter().enumerate() {
            let size = ring.samples.len();
            let back = 6.0 + 5.0 * self.turn[n].0;
            let whole = back as usize;
            let part = back - whole as f32;
            let tap = |ahead: usize| {
                let at = ring.at + ahead;
                ring.samples[if at >= size { at - size } else { at }]
            };
            let tone = tap(whole) * (1.0 - part) + tap(whole + 1) * part;
            self.dull[n] = tone + (self.dull[n] - tone) * self.damp;
            v[n] = self.dull[n] * self.keep[n];
        }
        let mut out = [0f32; 2];
        for (n, v) in v.iter().enumerate() {
            out[n % 2] += if n % 4 < 2 { *v } else { -*v };
        }
        let mut half = 1;
        while half < LINES {
            for start in (0..LINES).step_by(2 * half) {
                for k in start..start + half {
                    (v[k], v[k + half]) = (v[k] + v[k + half], v[k] - v[k + half]);
                }
            }
            half *= 2;
        }
        for (n, ring) in self.lines.iter_mut().enumerate() {
            let feed = if n % 3 == 1 { -x } else { x };
            ring.push(feed + v[n] * 0.25);
        }
        out.map(|v| v * self.level)
    }
}

struct Echo {
    band: Band,
    ring: Ring,
    back: f32,
}
impl Echo {
    fn new(set: &Delay, rate: u32) -> io::Result<Self> {
        if !(1.0..=3_000.0).contains(&set.ms) || !(-100.0..=-1.0).contains(&set.feedback_db) {
            return Err(invalid("invalid delay"));
        }
        Ok(Self {
            band: Band::new(set.low_cut_hz, set.high_cut_hz, rate)?,
            ring: Ring::new((set.ms * f64::from(rate) / 1000.0) as usize),
            back: gain(set.feedback_db) as f32,
        })
    }
    #[inline]
    fn next(&mut self, x: f64) -> f64 {
        let old = f64::from(self.ring.oldest());
        let new = self.band.next(x + old * f64::from(self.back) + 1e-18);
        self.ring.push(new as f32);
        old
    }
    fn reset(&mut self) {
        self.band.reset();
        self.ring.reset();
    }
}

/// Holds the mix under [`CEILING`]. It looks ahead, so nothing is cut off.
struct Limiter {
    wait: [[f32; 2]; AHEAD],
    /// The lowest gain that is needed, as a queue of falling candidates.
    needs: [(u64, f32); AHEAD + 1],
    first: usize,
    count: usize,
    frame: u64,
    held: f32,
    last: [f32; AHEAD],
    sum: f64,
    back: f32,
}
impl Limiter {
    fn new(rate: f64) -> Self {
        Self {
            wait: [[0.0; 2]; AHEAD],
            needs: [(0, 1.0); AHEAD + 1],
            first: 0,
            count: 0,
            frame: 0,
            held: 1.0,
            last: [1.0; AHEAD],
            sum: AHEAD as f64,
            back: 1.0 - falls(120.0, 1.0, rate) as f32,
        }
    }
    fn reset(&mut self) {
        self.wait = [[0.0; 2]; AHEAD];
        self.count = 0;
        self.held = 1.0;
        self.last = [1.0; AHEAD];
        self.sum = AHEAD as f64;
    }
    /// The frame of [`AHEAD`] frames ago, and what was taken from it.
    #[inline]
    fn next(&mut self, frame: [f32; 2]) -> ([f32; 2], f32) {
        let size = AHEAD + 1;
        let peak = frame[0].abs().max(frame[1].abs());
        let need = if peak > CEILING { CEILING / peak } else { 1.0 };
        while self.count > 0 && self.needs[(self.first + self.count - 1) % size].1 >= need {
            self.count -= 1;
        }
        self.needs[(self.first + self.count) % size] = (self.frame, need);
        self.count += 1;
        if self.needs[self.first].0 + (AHEAD as u64) < self.frame {
            self.first = (self.first + 1) % size;
            self.count -= 1;
        }
        let low = self.needs[self.first].1;
        self.held = low.min(self.held + (1.0 - self.held) * self.back);
        let at = (self.frame % AHEAD as u64) as usize;
        self.sum += f64::from(self.held) - f64::from(self.last[at]);
        self.last[at] = self.held;
        self.frame += 1;
        let out = std::mem::replace(&mut self.wait[at], frame);
        let gain = ((self.sum / AHEAD as f64) as f32).min(1.0);
        (out.map(|v| (v * gain).clamp(-CEILING, CEILING)), gain)
    }
}

/// How often the limiter had to work. Read by others while it plays.
#[derive(Debug, Default)]
pub struct Limited {
    frames: AtomicU64,
    limited: AtomicU64,
    /// The most it took, in hundredths of a dB.
    most: AtomicU64,
}
impl Limited {
    pub fn read(&self) -> MixLimited {
        let of = |value: &AtomicU64| value.load(Ordering::Relaxed) as f64;
        MixLimited {
            share: of(&self.limited) / of(&self.frames).max(1.0),
            most_db: of(&self.most) / 100.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixLimited {
    /// Part of the time, 0 to 1.
    pub share: f64,
    pub most_db: f64,
}

struct Track {
    from: usize,
    strip: Strip,
    /// To the left and the right.
    level: [f32; 2],
    reverb: f64,
    delay: f64,
}

pub struct MixPlayer {
    tracks: Vec<Track>,
    /// The mix as it was recorded, left and right.
    main: Option<[usize; 2]>,
    input: f64,
    before: f32,
    lift: f32,
    hall: Hall,
    echo: Echo,
    limiter: Limiter,
    /// The sound without the mix waits as long as the limiter looks ahead.
    dry: [[f32; 2]; AHEAD],
    at: usize,
    wet: f32,
    /// Whether all tracks are heard, 0 to 1.
    whole: f32,
    fade: f32,
    limited: Arc<Limited>,
    effects: [f32; 2],
}
impl MixPlayer {
    /// `input` is the gain that the samples already have over the recording.
    pub fn new(
        plan: &MixPlan,
        channels: usize,
        rate: u32,
        input: f64,
        limited: Arc<Limited>,
    ) -> io::Result<Self> {
        let send = |db: Option<f64>| db.map_or(0.0, gain);
        let mut seen = std::collections::BTreeSet::new();
        for track in &plan.tracks {
            let sends = [track.reverb_db, track.delay_db];
            if track.track >= channels
                || !seen.insert(track.track)
                || !(-120.0..=30.0).contains(&track.level_db)
                || !(-1.0..=1.0).contains(&track.pan)
                || !sends.iter().flatten().all(|v| (-120.0..=12.0).contains(v))
            {
                return Err(invalid("invalid mix"));
            }
        }
        if !(-60.0..=60.0).contains(&plan.lift_db)
            || !(-60.0..=60.0).contains(&plan.before_db)
            || !(1e-3..=1e3).contains(&input)
        {
            return Err(invalid("invalid mix"));
        }
        let mains: Vec<usize> = plan
            .tracks
            .iter()
            .filter(|t| t.skipped == Some(Skipped::MainMix))
            .map(|t| t.track)
            .collect();
        let tracks = plan
            .tracks
            .iter()
            .filter(|t| t.skipped.is_none())
            .map(|t| {
                let turn = (t.pan + 1.0) * PI / 4.0;
                let level = gain(t.level_db) * std::f64::consts::SQRT_2;
                Ok(Track {
                    from: t.track,
                    strip: Strip::new(&t.filters, t.gate, t.comp, rate)?,
                    level: [
                        (turn.cos() * level) as f32,
                        (turn.sin() * level) as f32,
                    ],
                    reverb: send(t.reverb_db) * gain(t.level_db),
                    delay: send(t.delay_db) * gain(t.level_db),
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            tracks,
            main: match mains[..] {
                [] => None,
                [one] => Some([one, one]),
                [left, right, ..] => Some([left, right]),
            },
            input: 1.0 / input,
            before: gain(plan.before_db) as f32,
            lift: gain(plan.lift_db) as f32,
            hall: Hall::new(&plan.reverb, rate)?,
            echo: Echo::new(&plan.delay, rate)?,
            limiter: Limiter::new(f64::from(rate)),
            dry: [[0.0; 2]; AHEAD],
            at: 0,
            wet: 0.0,
            whole: 1.0,
            fade: 50.0 / rate as f32,
            limited,
            effects: [0.0; 2],
        })
    }
    /// The tracks that are part of the mix, one bit for each.
    pub fn heard(&self) -> u64 {
        self.tracks.iter().fold(0, |bits, t| bits | 1 << t.from)
    }
    /// The part of the last frame that is reverb and delay, before the limiter.
    pub(crate) fn effects(&self) -> [f32; 2] {
        self.effects
    }
    /// For another place in the take.
    pub fn reset(&mut self) {
        for track in &mut self.tracks {
            track.strip.reset();
        }
        self.hall.reset();
        self.echo.reset();
        self.limiter.reset();
        self.dry = [[0.0; 2]; AHEAD];
        self.at = 0;
    }
    /// One frame on. `levels` is how much of each track is heard, `whole`
    /// whether that is all of them, and `on` compares with the sound before.
    pub fn next(
        &mut self,
        samples: &[f32],
        levels: &[f32],
        whole: bool,
        on: bool,
    ) -> [f32; 2] {
        let (mut mix, mut plain, mut parts) = ([0f32; 2], 0f32, [0f32; 2]);
        let (mut reverb, mut delay) = (0.0, 0.0);
        for track in &mut self.tracks {
            let sample = samples[track.from] * levels[track.from];
            plain += sample;
            let sample = f64::from(sample) * self.input;
            let y = track.strip.next(sample);
            reverb += y * track.reverb;
            delay += y * track.delay;
            for side in 0..2 {
                mix[side] += y as f32 * track.level[side];
                parts[side] += sample as f32 * track.level[side];
            }
        }
        let hall = self.hall.next(reverb);
        let echo = self.echo.next(delay) as f32;
        self.effects = hall.map(|v| (v + echo) * self.lift);
        let ready = std::array::from_fn(|n| mix[n] * self.lift + self.effects[n]);
        let (mix, took) = self.limiter.next(ready);
        if on {
            self.limited.frames.fetch_add(1, Ordering::Relaxed);
            if took < 0.99 {
                self.limited.limited.fetch_add(1, Ordering::Relaxed);
                let db = (-2_000.0 * took.log10()) as u64;
                self.limited.most.fetch_max(db, Ordering::Relaxed);
            }
        }
        let toward = |value: f32, up: bool| {
            (value + if up { self.fade } else { -self.fade }).clamp(0.0, 1.0)
        };
        self.whole = toward(self.whole, whole);
        self.wet = toward(self.wet, on);
        let plain = plain * self.input as f32 * self.before;
        // Only some tracks: they keep their level and place in the mix.
        let whole = match self.main {
            Some(main) => main.map(|n| samples[n] * self.input as f32 * self.before),
            None => [plain; 2],
        };
        let dry = std::array::from_fn(|n| {
            let part = parts[n] * self.lift;
            part + (whole[n] - part) * self.whole
        });
        let dry = std::mem::replace(&mut self.dry[self.at], dry);
        self.at = (self.at + 1) % AHEAD;
        std::array::from_fn(|n| dry[n] + (mix[n] - dry[n]) * self.wet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::take_mix::{Role, TrackMix};

    const RATE: u32 = 48_000;

    fn tone(hz: f64, db: f64, n: usize) -> f64 {
        gain(db) * std::f64::consts::SQRT_2 * (TAU * hz * n as f64 / f64::from(RATE)).sin()
    }
    fn level(samples: &[f64]) -> f64 {
        10.0 * (samples.iter().map(|v| v * v).sum::<f64>() / samples.len() as f64).log10()
    }
    fn track(track: usize) -> TrackMix {
        TrackMix {
            track,
            role: Role::Other,
            sure: true,
            low: None,
            skipped: None,
            filters: Vec::new(),
            gate: None,
            comp: None,
            level_db: 0.0,
            pan: 0.0,
            reverb_db: None,
            delay_db: None,
        }
    }
    fn plan(tracks: Vec<TrackMix>) -> MixPlan {
        MixPlan {
            version: 1,
            tracks,
            reverb: Reverb {
                seconds: 2.0,
                predelay_ms: 40.0,
                low_cut_hz: 100.0,
                high_cut_hz: 10_000.0,
            },
            delay: Delay {
                ms: 300.0,
                feedback_db: -10.0,
                low_cut_hz: 100.0,
                high_cut_hz: 10_000.0,
            },
            lift_db: 0.0,
            before_db: 0.0,
            place_frame: 0,
            leads: Vec::new(),
        }
    }

    #[test]
    fn a_strip_presses_loud_and_closes_quiet_sound_without_dirt() {
        let gate = Gate {
            threshold_db: -50.0,
            range_db: 12.0,
            attack_ms: 5.0,
            hold_ms: 50.0,
            release_ms: 100.0,
        };
        let comp = Comp {
            threshold_db: -30.0,
            ratio: 4.0,
            attack_ms: 15.0,
            release_ms: 200.0,
            makeup_db: 3.0,
        };
        for (db, want) in [(-18.0, -24.0), (-40.0, -37.0), (-60.0, -69.0)] {
            let mut strip = Strip::new(&[], Some(gate), Some(comp), RATE).unwrap();
            let out: Vec<f64> = (0..96_000)
                .map(|n| strip.next(tone(200.0, db, n)))
                .collect();
            let end = &out[48_000..];
            assert!((level(end) - want).abs() < 0.3, "{db}: {}", level(end));
            // What is left without the tone itself.
            let part = |turn: f64| -> f64 {
                let wave = |n: usize| (TAU * 200.0 * n as f64 / f64::from(RATE) + turn).sin();
                let sum = end.iter().enumerate().map(|(n, v)| v * wave(n));
                2.0 * sum.sum::<f64>() / end.len() as f64
            };
            let (s, c) = (part(0.0), part(PI / 2.0));
            let own = 10.0 * ((s * s + c * c) / 2.0).log10();
            let all = gain(level(end)).powi(2) - gain(own).powi(2);
            assert!(10.0 * all.max(1e-20).log10() - own < -50.0);
        }
    }

    #[test]
    fn the_mix_is_limited_and_the_sound_before_is_untouched() {
        let limited = Arc::new(Limited::default());
        let mut plan = plan(vec![track(0), track(1)]);
        plan.tracks[1].skipped = Some(Skipped::MainMix);
        plan.lift_db = 12.0;
        let mut player = MixPlayer::new(&plan, 2, RATE, 1.0, limited.clone()).unwrap();
        let mut most = 0f32;
        let mut jump = 0f32;
        let mut last = [0f32; 2];
        for n in 0..96_000 {
            let frame = [tone(300.0, -8.0, n) as f32, tone(100.0, -20.0, n) as f32];
            let on = n < 48_000;
            let out = player.next(&frame, &[1.0; 2], true, on);
            if (4_000..48_000).contains(&n) {
                most = most.max(out[0].abs());
            }
            if n > 40_000 {
                jump = jump.max((out[0] - last[0]).abs());
            }
            last = out;
            if n > 60_000 {
                let before = tone(100.0, -20.0, n - AHEAD) as f32;
                assert!((out[0] - before).abs() < 1e-6);
            }
        }
        assert!((0.85..CEILING + 1e-6).contains(&most), "{most}");
        assert!(limited.read().share > 0.9 && limited.read().most_db > 5.0);
        // No faster than the loudest tone itself: switching does not click.
        assert!(jump < 0.045, "{jump}");
        plan.tracks[0].track = 7;
        assert!(MixPlayer::new(&plan, 2, RATE, 1.0, limited).is_err());
    }

    #[test]
    fn the_hall_dies_in_its_time_and_is_as_loud_as_its_send() {
        let set = plan(Vec::new()).reverb;
        let mut hall = Hall::new(&set, RATE).unwrap();
        let mut state = 1u32;
        let mut out = Vec::new();
        let mut sent = Vec::new();
        for n in 0..240_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = f64::from(state) / f64::from(u32::MAX) - 0.5;
            let x = if n < 144_000 { noise } else { 0.0 };
            sent.push(x);
            out.push(f64::from(hall.next(x)[0]));
        }
        // The cuts take a part of the noise.
        assert!((level(&out[96_000..144_000]) - level(&sent[96_000..144_000]) + 3.8).abs() < 1.5);
        let fall = level(&out[156_000..161_000]) - level(&out[204_000..209_000]);
        // Two seconds for sixty decibels, a little less where highs die first.
        assert!((29.0..45.0).contains(&fall), "{fall}");
    }
}
