//! Output meters without the names of the outputs in every frame.
use super::*;

/// How often the names are sent again. A client that missed them, or a new
/// one, waits at most this long.
const NAMES_EVERY: Duration = Duration::from_secs(1);
/// A client that is behind keeps only its newest frame, so new names go out
/// with more than one of them.
const NAMES_AT_FIRST: u8 = 5;

type Output = (String, bool, Option<bool>);

/// The outputs that the levels of one meter task belong to, in order: name,
/// inferred, and whether a compressor reading is inferred, if it has one.
#[derive(Default)]
pub(super) struct OutputLayout {
    epoch: u64,
    number: u64,
    outputs: Vec<Output>,
    names: Arc<Vec<String>>,
    named: Option<Instant>,
    first: u8,
}

/// Three digits, at most seven decimals: finer than any meter shows.
fn level(value: f32) -> f64 {
    let value = f64::from(value);
    if value == 0.0 || !value.is_finite() {
        return 0.0;
    }
    let decimals = (2.0 - value.abs().log10().floor()).clamp(0.0, 7.0) as i32;
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

fn output(row: &openfader_core::OutputMeterFrame) -> (&str, bool, Option<bool>) {
    let gr = row.compressor_gr.as_ref().map(|gr| gr.inferred);
    (&row.target, row.inferred, gr)
}

/// Only the name, or a row of `output_meters` without its readings.
fn describe((target, inferred, gr): &Output) -> Value {
    if !inferred && gr.is_none() {
        return json!(target);
    }
    let mut row = json!({"target": target});
    if *inferred {
        row["inferred"] = json!(true);
    }
    if let Some(inferred) = gr {
        row["compressor_gr"] = json!({"inferred": inferred});
    }
    row
}

impl OutputLayout {
    pub(super) fn event(
        &mut self,
        epoch: u64,
        snapshot: &openfader_core::OutputMeterSnapshot,
        refresh: bool,
    ) -> Event {
        let rows = &snapshot.frames;
        let same = self.epoch == epoch
            && self.outputs.len() == rows.len()
            && rows
                .iter()
                .zip(&self.outputs)
                .all(|(row, (name, inferred, gr))| output(row) == (name, *inferred, *gr));
        if !same {
            self.epoch = epoch;
            self.number += 1;
            self.outputs = rows
                .iter()
                .map(output)
                .map(|(name, inferred, gr)| (name.to_owned(), inferred, gr))
                .collect();
            self.names = Arc::new(rows.iter().map(|row| row.target.clone()).collect());
        }
        if !same || refresh {
            self.first = NAMES_AT_FIRST;
        }
        let named = self.first > 0 || self.named.is_none_or(|at| at.elapsed() >= NAMES_EVERY);
        self.first = self.first.saturating_sub(1);
        if named {
            self.named = Some(Instant::now());
        }
        let short = |values: &[f32]| values.iter().map(|v| level(*v)).collect();
        Event::OutputLevels {
            epoch,
            source_generation: snapshot.generation,
            age_ms: snapshot.age_ms,
            layout: self.number,
            targets: named.then(|| self.outputs.iter().map(describe).collect()),
            levels: rows.iter().map(|row| short(&row.levels)).collect(),
            reduction_db: rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| {
                    let db = row.compressor_gr.as_ref()?.reduction_db.as_ref()?;
                    Some((i, short(db)))
                })
                .collect(),
            names: Arc::clone(&self.names),
        }
    }
}
