//! One-client meter sampling for the meters, diagnose and check_mix tools.
use super::names::{build_strip_infos, resolve_strip, StripInfo};
use super::*;
use std::time::{Duration, Instant};

pub(super) const FLOOR_DB: f64 = -80.0;
pub(super) const STALE_MS: u64 = 1000;

#[derive(Clone, Default)]
pub(super) struct Stats {
    sum: f64,
    count: u64,
    max: f64,
    last: Option<Instant>,
    source_age_ms: u64,
}

impl Stats {
    fn add(&mut self, value: f64, at: Instant, source_age_ms: u64) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        self.sum += value;
        self.count += 1;
        if value > self.max {
            self.max = value;
        }
        self.last = Some(at);
        self.source_age_ms = source_age_ms;
    }

    pub(super) fn peak_db(&self) -> Option<f64> {
        (self.count > 0).then(|| linear_db(self.max))
    }

    pub(super) fn average_db(&self) -> Option<f64> {
        (self.count > 0).then(|| linear_db(self.sum / self.count as f64))
    }

    pub(super) fn age_ms(&self, now: Instant) -> Option<u64> {
        self.last.map(|at| {
            let since = now.saturating_duration_since(at).as_millis();
            self.source_age_ms
                .saturating_add(since.min(u128::from(u64::MAX)) as u64)
        })
    }

    pub(super) fn fresh_age(&self, now: Instant) -> Option<u64> {
        self.age_ms(now).filter(|age| *age > STALE_MS)
    }
}

#[derive(Clone, Default)]
pub(super) struct ReductionStats {
    sum: f64,
    count: u64,
    last: f64,
    last_at: Option<Instant>,
}

impl ReductionStats {
    fn add(&mut self, value: f64, at: Instant) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        self.sum += value;
        self.count += 1;
        self.last = value;
        self.last_at = Some(at);
    }

    pub(super) fn average(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / self.count as f64)
    }

    pub(super) fn latest(&self) -> Option<f64> {
        self.last_at.map(|_| self.last)
    }

    pub(super) fn age_ms(&self, now: Instant) -> Option<u64> {
        self.last_at
            .map(|at| now.saturating_duration_since(at).as_millis())
            .map(|since| since.min(u128::from(u64::MAX)) as u64)
    }
}

#[derive(Default)]
pub(super) struct Sample {
    pub seconds: u64,
    pub(super) flat: HashMap<usize, Stats>,
    pub(super) taps: HashMap<String, HashMap<usize, Stats>>,
    pub outputs: HashMap<String, Stats>,
    pub output_reductions: HashMap<String, ReductionStats>,
    pub output_targets: Vec<String>,
    output_layouts: HashMap<u64, Vec<String>>,
    pub gate: HashMap<u16, ReductionStats>,
    pub comp: HashMap<u16, ReductionStats>,
}

fn linear_db(value: f64) -> f64 {
    if value > 0.0 && value.is_finite() {
        20.0 * value.log10()
    } else {
        FLOOR_DB - 120.0
    }
}

fn round1(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn values_array(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .collect()
        })
        .unwrap_or_default()
}

fn max_value(values: &[f64]) -> Option<f64> {
    values.iter().copied().reduce(f64::max)
}

fn target_name(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value["target"].as_str().map(str::to_owned))
}

fn apply_frame(sample: &mut Sample, value: &Value, at: Instant, fallback_targets: &[String]) {
    match value["type"].as_str() {
        Some("meters") => {
            for (index, level) in values_array(&value["levels"]).into_iter().enumerate() {
                sample
                    .flat
                    .entry(index)
                    .or_default()
                    .add(level, at, 0);
            }
        }
        Some("taps") => {
            let Some(tap) = value["tap"].as_str() else {
                return;
            };
            if !matches!(tap, "in" | "post") {
                return;
            }
            let map = sample.taps.entry(tap.to_owned()).or_default();
            for (index, level) in values_array(&value["levels"]).into_iter().enumerate() {
                map.entry(index).or_default().add(level, at, 0);
            }
        }
        Some("output_levels") => {
            let layout = value["layout"].as_u64().unwrap_or(0);
            if let Some(targets) = value["targets"].as_array() {
                let names: Vec<String> = targets.iter().filter_map(target_name).collect();
                if !names.is_empty() {
                    sample.output_layouts.insert(layout, names.clone());
                    sample.output_targets = names;
                }
            }
            let names = sample
                .output_layouts
                .get(&layout)
                .cloned()
                .or_else(|| (!fallback_targets.is_empty()).then(|| fallback_targets.to_vec()))
                .unwrap_or_default();
            let age = value["age_ms"].as_u64().unwrap_or(0);
            for (index, row) in value["levels"].as_array().into_iter().flatten().enumerate() {
                let Some(target) = names.get(index) else {
                    continue;
                };
                if let Some(level) = max_value(&values_array(row)) {
                    sample
                        .outputs
                        .entry(target.clone())
                        .or_default()
                        .add(level, at, age);
                }
            }
            for row in value["reduction_db"].as_array().into_iter().flatten() {
                let Some(index) = row.get(0).and_then(Value::as_u64).map(|n| n as usize) else {
                    continue;
                };
                let Some(target) = names.get(index) else {
                    continue;
                };
                if let Some(db) = max_value(&values_array(&row[1])) {
                    sample
                        .output_reductions
                        .entry(target.clone())
                        .or_default()
                        .add(db, at);
                }
            }
        }
        Some("output_meters") => {
            let age = value["age_ms"].as_u64().unwrap_or(0);
            for row in value["frames"].as_array().into_iter().flatten() {
                let Some(target) = row["target"].as_str() else {
                    continue;
                };
                if let Some(level) = max_value(&values_array(&row["levels"])) {
                    sample
                        .outputs
                        .entry(target.to_owned())
                        .or_default()
                        .add(level, at, age);
                }
                if let Some(db) =
                    max_value(&values_array(&row["compressor_gr"]["reduction_db"]))
                {
                    sample
                        .output_reductions
                        .entry(target.to_owned())
                        .or_default()
                        .add(db, at);
                }
            }
        }
        Some("dynamics_meters") => {
            for row in value["frames"].as_array().into_iter().flatten() {
                let Some(ch) = row["ch"].as_u64().and_then(|ch| u16::try_from(ch).ok()) else {
                    continue;
                };
                if let Some(db) = row["gate_reduction"].as_f64() {
                    sample.gate.entry(ch).or_default().add(db, at);
                }
                if let Some(db) = row["comp_reduction"].as_f64() {
                    sample.comp.entry(ch).or_default().add(db, at);
                }
            }
        }
        _ => {}
    }
}

fn initial_output_targets(initial: &[Value]) -> Vec<String> {
    frame(initial, "state")
        .and_then(|state| state["output_meter_targets"].as_array())
        .map(|targets| {
            targets
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) async fn collect(client: &mut ClientHandle, initial: &[Value], seconds: u64) -> Sample {
    let fallback_targets = initial_output_targets(initial);
    let mut sample = Sample {
        seconds,
        ..Default::default()
    };
    let _ = client
        .send_json(
            r#"{"cmd":"hello","binary_meters":false,"taps":true,"meter_batches":true,"strip_params":true,"output_levels":true,"quiet":false,"spectrum":false}"#,
        )
        .await;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match tokio::time::timeout(deadline - now, client.events.recv()).await {
            Ok(Some(event)) => {
                let at = Instant::now();
                if let Ok(value) = serde_json::from_str::<Value>(&event.json) {
                    apply_frame(&mut sample, &value, at, &fallback_targets);
                }
            }
            _ => break,
        }
    }
    sample
}

pub(super) fn strip_metered(caps: &Value, ch: u16) -> bool {
    let Some(families) = caps["topology"].as_array() else {
        return true;
    };
    let Some(family) = families.iter().find(|family| {
        let first = family["first"].as_u64().unwrap_or(u64::MAX);
        let count = family["count"].as_u64().unwrap_or(0);
        (first..first.saturating_add(count)).contains(&u64::from(ch))
    }) else {
        return true;
    };
    let first = family["first"].as_u64().unwrap_or(0);
    let local = u64::from(ch).saturating_sub(first);
    family["metered"]
        .as_u64()
        .is_none_or(|metered| local < metered)
}

fn tap_supported(caps: &Value, tap: &str) -> bool {
    caps["meter_taps"]
        .as_array()
        .is_some_and(|taps| taps.iter().any(|value| value.as_str() == Some(tap)))
}

pub(super) fn strip_series<'a>(
    sample: &'a Sample,
    caps: &Value,
    ch: u16,
) -> Option<(&'a Stats, Option<&'static str>)> {
    if !strip_metered(caps, ch) {
        return None;
    }
    let index = usize::from(ch);
    for tap in ["in", "post"] {
        if !tap_supported(caps, tap) {
            continue;
        }
        if let Some(stats) = sample
            .taps
            .get(tap)
            .and_then(|map| map.get(&index))
        {
            return Some((stats, Some(tap)));
        }
    }
    sample.flat.get(&index).map(|stats| (stats, None))
}

fn strip_reading(key: &str, name: &str, stats: &Stats, tap: Option<&str>, now: Instant) -> Value {
    let mut row = serde_json::Map::new();
    row.insert("key".into(), json!(key));
    row.insert("name".into(), json!(name));
    row.insert(
        "peak_db".into(),
        json!(round1(stats.peak_db().unwrap_or(FLOOR_DB))),
    );
    row.insert(
        "average_db".into(),
        json!(round1(stats.average_db().unwrap_or(FLOOR_DB))),
    );
    if let Some(tap) = tap {
        row.insert("tap".into(), json!(tap));
    }
    if let Some(age) = stats.fresh_age(now) {
        row.insert("age_ms".into(), json!(age));
    }
    Value::Object(row)
}

fn parse_seconds(args: &Value) -> anyhow::Result<u64> {
    match args.get("seconds") {
        Some(value) => value
            .as_u64()
            .filter(|seconds| (1..=10).contains(seconds))
            .ok_or_else(|| anyhow::anyhow!("seconds must be an integer in 1..=10")),
        None => Ok(2),
    }
}

pub(super) fn sample_seconds(args: &Value) -> anyhow::Result<u64> {
    parse_seconds(args)
}

pub(super) fn meters_result(
    args: &Value,
    initial: &[Value],
    sample: &Sample,
) -> anyhow::Result<Value> {
    let now = Instant::now();
    let caps = frame(initial, "caps").ok_or_else(|| anyhow::anyhow!("Capabilities unavailable"))?;
    let infos = build_strip_infos(initial);
    let requested: Option<Vec<String>> = match args.get("targets") {
        Some(value) => Some(
            value
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("targets must be an array"))?
                .iter()
                .map(|target| {
                    let target = target
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("targets must contain names or keys"))?;
                    Ok(resolve_strip(initial, target)?.key)
                })
                .collect::<anyhow::Result<Vec<_>>>()?,
        ),
        None => None,
    };
    let selected: Vec<&StripInfo> = match &requested {
        Some(keys) => infos
            .iter()
            .filter(|strip| keys.contains(&strip.key))
            .collect(),
        None => infos.iter().collect(),
    };
    let dynamics_ok = caps["dynamics_meters"] == true;
    let mut rows = Vec::new();
    let mut quiet = 0u64;
    for strip in selected {
        let explicit = requested.is_some();
        let Some((stats, tap)) = strip_series(sample, caps, strip.ch) else {
            rows.push(json!({
                "key": strip.key,
                "name": strip.name,
                "meter": "not available",
            }));
            continue;
        };
        let peak = stats.peak_db().unwrap_or(FLOOR_DB);
        if peak < FLOOR_DB && !explicit {
            quiet += 1;
            continue;
        }
        let mut row = strip_reading(&strip.key, &strip.name, stats, tap, now);
        if dynamics_ok {
            if let Some(gate) = sample.gate.get(&strip.ch).and_then(ReductionStats::average) {
                row["gate_reduction_db"] = json!(round1(gate));
                if let Some(age) = sample
                    .gate
                    .get(&strip.ch)
                    .and_then(|stats| stats.age_ms(now))
                    .filter(|age| *age > STALE_MS)
                {
                    row["gate_age_ms"] = json!(age);
                }
            }
            if let Some(comp) = sample.comp.get(&strip.ch).and_then(ReductionStats::average) {
                row["comp_reduction_db"] = json!(round1(comp));
                if let Some(age) = sample
                    .comp
                    .get(&strip.ch)
                    .and_then(|stats| stats.age_ms(now))
                    .filter(|age| *age > STALE_MS)
                {
                    row["comp_age_ms"] = json!(age);
                }
            }
        }
        rows.push(row);
    }
    let mut out = serde_json::Map::new();
    out.insert("seconds".into(), json!(sample.seconds));
    out.insert("strips".into(), json!(rows));
    out.insert("below_80_db".into(), json!(quiet));
    let output_targets: Vec<String> = if !sample.output_targets.is_empty() {
        sample.output_targets.clone()
    } else {
        initial_output_targets(initial)
    };
    if !output_targets.is_empty() {
        let filter = requested.as_ref().map(|keys| {
            keys.iter()
                .map(|key| key.as_str())
                .collect::<Vec<_>>()
        });
        let mut outputs = Vec::new();
        let mut quiet_outputs = 0u64;
        for target in &output_targets {
            let skipped = filter
                .as_ref()
                .is_some_and(|keys| keys.iter().all(|key| *key != target.as_str()));
            if skipped {
                continue;
            }
            if let Some(stats) = sample.outputs.get(target) {
                let peak = stats.peak_db().unwrap_or(FLOOR_DB);
                if peak < FLOOR_DB && filter.is_none() {
                    quiet_outputs += 1;
                    continue;
                }
                let mut row = serde_json::Map::new();
                row.insert("target".into(), json!(target));
                row.insert(
                    "peak_db".into(),
                    json!(round1(peak)),
                );
                row.insert(
                    "average_db".into(),
                    json!(round1(stats.average_db().unwrap_or(FLOOR_DB))),
                );
                if let Some(age) = stats.fresh_age(now) {
                    row.insert("age_ms".into(), json!(age));
                }
                let reduction = sample
                    .output_reductions
                    .get(target)
                    .and_then(ReductionStats::average)
                    .filter(|_| caps["dynamics_meters"] == true);
                if let Some(reduction) = reduction {
                    row.insert("comp_reduction_db".into(), json!(round1(reduction)));
                }
                outputs.push(Value::Object(row));
            } else {
                outputs.push(json!({"target": target, "meter": "not available"}));
            }
        }
        out.insert("outputs".into(), json!(outputs));
        out.insert("outputs_below_80_db".into(), json!(quiet_outputs));
    }
    Ok(Value::Object(out))
}
