//! Latest measured level per stable strip key, for the Companion bridge.
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Bridge cadence. Samples between ticks are replaced, never queued.
pub(super) const INTERVAL: Duration = Duration::from_millis(100);
/// Measured silence and anything below reads as this value.
const FLOOR_DB: f64 = -60.0;
const STALE_AFTER: Duration = Duration::from_secs(1);

/// Linear amplitudes and the time their sample expires.
struct Sample<T> {
    expires: Instant,
    levels: T,
}

impl<T> Sample<T> {
    fn fresh(&self, now: Instant) -> Option<&T> {
        (now < self.expires).then_some(&self.levels)
    }
}

#[derive(Default)]
pub(super) struct Levels {
    epoch: Option<u64>,
    connected: bool,
    /// Strip index to stable key, as reported by the connected provider.
    roster: HashMap<usize, String>,
    /// Positional `meters`, indexed like the roster.
    strips: Option<Sample<Vec<Option<f64>>>>,
    /// Keyed `output_meters`.
    outputs: Option<Sample<Vec<(String, f64)>>>,
    published: bool,
}

impl Levels {
    /// Read the roster from a polled snapshot. A snapshot from another
    /// connection must not name this connection's positional samples.
    pub(super) fn snapshot(&mut self, frames: &[Value]) {
        let latest = |kind: &str| frames.iter().rev().find(|frame| frame["type"] == kind);
        if latest("sync_epoch").and_then(|frame| frame["epoch"].as_u64()) != self.epoch {
            return;
        }
        self.roster = latest("state")
            .and_then(|state| state["strips"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|strip| {
                let index = usize::try_from(strip["ch"].as_u64()?).ok()?;
                Some((index, strip["key"].as_str()?.to_owned()))
            })
            .collect();
    }

    /// Apply one live event from the host socket.
    pub(super) fn observe(&mut self, frame: &Value, now: Instant) {
        match frame["type"].as_str() {
            Some("sync_epoch") if frame["epoch"].as_u64() != self.epoch => {
                self.epoch = frame["epoch"].as_u64();
                self.roster.clear();
                self.strips = None;
                self.outputs = None;
            }
            Some("link") => self.connected = frame["state"] == "connected",
            Some("meters") => {
                self.strips = Some(Sample {
                    expires: now + STALE_AFTER,
                    levels: frame["levels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(Value::as_f64)
                        .collect(),
                });
            }
            Some("output_meters") if frame["epoch"].as_u64() == self.epoch => {
                // A relayed cache keeps the age of its original sample.
                let age = Duration::from_millis(frame["age_ms"].as_u64().unwrap_or(0));
                self.outputs = Some(Sample {
                    expires: now + STALE_AFTER.saturating_sub(age),
                    levels: frame["frames"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| {
                            // Stereo targets show their louder side.
                            let peak = row["levels"]
                                .as_array()?
                                .iter()
                                .filter_map(Value::as_f64)
                                .reduce(f64::max)?;
                            Some((row["target"].as_str()?.to_owned(), peak))
                        })
                        .collect(),
                });
            }
            _ => {}
        }
    }

    /// The next message, or `None` while there is nothing to report. Losing
    /// every level sends one empty message.
    pub(super) fn message(&mut self, instance: &str, now: Instant) -> Option<Value> {
        let mut levels = Map::new();
        if self.connected {
            if let Some(strips) = self.strips.as_ref().and_then(|sample| sample.fresh(now)) {
                for (index, level) in strips.iter().enumerate() {
                    if let (Some(key), Some(level)) = (self.roster.get(&index), level) {
                        levels.insert(key.clone(), json!(dbfs(*level)));
                    }
                }
            }
            // A keyed output sample is more specific than a flat strip level.
            if let Some(outputs) = self.outputs.as_ref().and_then(|sample| sample.fresh(now)) {
                for (key, level) in outputs {
                    levels.insert(key.clone(), json!(dbfs(*level)));
                }
            }
        }
        if levels.is_empty() && !self.published {
            return None;
        }
        self.published = !levels.is_empty();
        Some(
            json!({"schema":"openfader.companion","version":1,"type":"levels",
            "instance_id":instance,"floor_db":FLOOR_DB,"levels":levels}),
        )
    }
}

/// Linear amplitude to dBFS with one decimal, within the published range.
fn dbfs(level: f64) -> f64 {
    let db = (20.0 * level.log10()).clamp(FLOOR_DB, 0.0);
    // Adding zero turns a rounded -0.0 into 0.0.
    (db * 10.0).round() / 10.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connected(epoch: u64, now: Instant) -> Levels {
        let mut levels = Levels::default();
        levels.observe(&json!({"type":"sync_epoch","epoch":epoch}), now);
        levels.observe(&json!({"type":"link","state":"connected"}), now);
        levels
    }
    fn roster(epoch: u64, keys: &[&str]) -> Vec<Value> {
        let strips: Vec<_> = keys
            .iter()
            .enumerate()
            .map(|(ch, key)| json!({"ch":ch,"key":key}))
            .collect();
        vec![
            json!({"type":"sync_epoch","epoch":epoch}),
            json!({"type":"state","strips":strips}),
        ]
    }

    #[test]
    fn levels_use_the_reported_roster_and_output_targets() {
        let now = Instant::now();
        let mut levels = connected(3, now);
        assert!(levels.message("host", now).is_none());
        levels.observe(&json!({"type":"meters","levels":[1.0,0.5,0.0]}), now);
        assert!(levels.message("host", now).is_none(), "no roster yet");
        levels.snapshot(&roster(3, &["ch/01", "aux/01", "rtn/07", "dca/01"]));
        levels.observe(
            &json!({"type":"output_meters","epoch":3,"age_ms":0,"frames":[
                {"target":"main","levels":[0.1,0.25]},{"target":"rtn/07","levels":[0.001]},
                {"target":"bus/01","levels":[]}]}),
            now,
        );
        let value = levels.message("host", now).unwrap();
        assert_eq!(value["type"], "levels");
        assert_eq!(value["instance_id"], "host");
        assert_eq!(value["floor_db"], -60.0);
        assert_eq!(
            value["levels"],
            json!({"ch/01":0.0,"aux/01":-6.0,"rtn/07":-60.0,"main":-12.0})
        );
    }

    #[test]
    fn missing_samples_become_unavailable_once() {
        let now = Instant::now();
        let mut levels = connected(1, now);
        levels.snapshot(&roster(1, &["ch/01"]));
        let sample = json!({"type":"meters","levels":[0.5]});
        levels.observe(&sample, now);
        levels.observe(
            &json!({"type":"output_meters","epoch":1,"age_ms":900,"frames":[{"target":"main","levels":[0.5]}]}),
            now,
        );
        assert_eq!(
            levels.message("host", now).unwrap()["levels"],
            json!({"ch/01":-6.0,"main":-6.0})
        );
        let later = now + Duration::from_millis(200);
        assert_eq!(
            levels.message("host", later).unwrap()["levels"],
            json!({"ch/01":-6.0}),
            "relayed output age counts towards expiry"
        );
        let stale = now + STALE_AFTER;
        assert_eq!(levels.message("host", stale).unwrap()["levels"], json!({}));
        assert!(levels.message("host", stale).is_none());

        levels.observe(&sample, stale);
        assert!(levels.message("host", stale).is_some());
        levels.observe(&json!({"type":"link","state":"reconnecting"}), stale);
        assert_eq!(levels.message("host", stale).unwrap()["levels"], json!({}));
    }

    #[test]
    fn a_new_connection_never_borrows_the_previous_roster() {
        let now = Instant::now();
        let mut levels = connected(1, now);
        levels.snapshot(&roster(1, &["ch/01"]));
        levels.observe(&json!({"type":"sync_epoch","epoch":2}), now);
        levels.observe(&json!({"type":"meters","levels":[0.5]}), now);
        levels.snapshot(&roster(1, &["ch/01"]));
        assert!(levels.message("host", now).is_none());
        levels.snapshot(&roster(2, &["bus/01"]));
        assert_eq!(
            levels.message("host", now).unwrap()["levels"],
            json!({"bus/01":-6.0})
        );
    }
}
