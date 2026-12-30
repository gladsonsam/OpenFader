//! Gates and compressors, from how the level of each track moves.
use super::{
    db, habit, half, is_vocal, joined, pairs, power, Comp, Gate, Part, Role, Studio, TrackMix,
};
use crate::{mix_player::COMP_MS, take_eq::Filter};
use std::io;

impl Studio<'_> {
    /// Low cut and gate, from the recorded sound. Returns that sound.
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
        let parts = self.parts(tracks, 5.0)?;
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let Some((most, attack_ms, hold_ms, release_ms)) = habit(track.role).gate else {
                continue;
            };
            let levels = joined(&parts[track.track]);
            let loud = levels.part(0.95, levels.part(0.5, -100.0));
            let Some((valley, apart)) = levels.split(-100.0) else {
                continue;
            };
            // It never stops, so there is nothing to close it for.
            if apart < 12.0 {
                continue;
            }
            let (low, high) = if is_vocal(track.role) || track.role == Role::Speech {
                (loud - 28.0, loud - 17.0)
            } else {
                (loud - 24.0, loud - 12.0)
            };
            track.gate = Some(Gate {
                threshold_db: half(valley.clamp(low, high)),
                range_db: (apart * 0.5).clamp(6.0, most).round(),
                attack_ms,
                hold_ms,
                release_ms,
            });
        }
        Ok(parts)
    }

    /// Compressors, from how much the level of each track moves.
    pub(super) fn press(&self, tracks: &mut [TrackMix]) -> io::Result<()> {
        for track in tracks.iter_mut() {
            track.comp = None;
        }
        let parts = self.parts(tracks, COMP_MS)?;
        for track in tracks.iter_mut().filter(|t| t.skipped.is_none()) {
            let Some((most, least_ratio, most_ratio, attack_ms, release_ms)) =
                habit(track.role).comp
            else {
                continue;
            };
            let levels = joined(&parts[track.track]);
            let peak = levels.part(0.99, -100.0);
            let from = peak - 24.0;
            let loud = levels.part(0.95, from);
            let spread = loud - levels.part(0.25, from);
            let ratio = half((1.0 + spread / 5.0).clamp(least_ratio, most_ratio));
            // A steady track needs less.
            let most = most * (spread / 10.0).clamp(0.6, 1.2);
            let threshold = half(loud - most / (1.0 - 1.0 / ratio)).clamp(-80.0, -3.0);
            let (mut before, mut after) = (0.0, 0.0);
            for (level, count) in levels.steps().filter(|s| s.0 >= from) {
                let cut = (level - threshold).max(0.0) * (1.0 - 1.0 / ratio);
                before += count * power(level);
                after += count * power(level - cut);
            }
            track.comp = Some(Comp {
                threshold_db: threshold,
                ratio,
                attack_ms,
                release_ms,
                makeup_db: half(db(before / f64::max(after, 1e-20))),
            });
        }
        for (one, other) in pairs(tracks, &self.take.manifest.channel_names) {
            tracks[other].comp = tracks[one].comp;
            tracks[other].gate = tracks[one].gate;
        }
        Ok(())
    }
}
