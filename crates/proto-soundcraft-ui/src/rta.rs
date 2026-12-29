//! Shared analyzer selection and spectrum frames.
use crate::params::State;
use crate::link::Live;
use crate::strips::{self, Family};
use crate::wire::Value;
use crate::SoundcraftUiDriver;
use anyhow::{anyhow, bail, ensure};
use openfader_core::destinations::{
    DestinationChoice, DestinationControl, DestinationValue,
};
use openfader_core::{AudioSpectrum, StripId};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::OnceLock;

const BANDS: usize = 122;

fn center(index: usize) -> f64 {
    1000.0 * 2_f64.powf((index as f64 - 67.0) / 12.0)
}

fn band_edges() -> &'static [f32] {
    static EDGES: OnceLock<Vec<f32>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let centers: Vec<f64> = (0..BANDS).map(center).collect();
        let mut edges = Vec::with_capacity(BANDS + 1);
        let mid0 = (centers[0] * centers[1]).sqrt();
        edges.push(centers[0] * centers[0] / mid0);
        for pair in centers.windows(2) {
            edges.push((pair[0] * pair[1]).sqrt());
        }
        let mid_last = (centers[BANDS - 2] * centers[BANDS - 1]).sqrt();
        edges.push(centers[BANDS - 1] * centers[BANDS - 1] / mid_last);
        edges.into_iter().map(|edge| edge as f32).collect()
    })
}

pub(crate) struct Loan {
    owner: String,
    original: String,
    selected: String,
}

fn current_text(live: &Live) -> anyhow::Result<String> {
    match live.get("var.rta") {
        Some(Value::Text(text)) => Ok(text),
        Some(_) => bail!("soundcraft-ui: var.rta is not text"),
        None => bail!("soundcraft-ui: var.rta not reported by the mixer"),
    }
}

fn strip_source(strip: StripId, live: &Live) -> Option<String> {
    let (Family::Ch, index) = strips::resolve(strip, live.facts)? else {
        return None;
    };
    Some(format!("i.{index}"))
}

fn source_name(index: usize, state: &State) -> String {
    match state.get(&format!("i.{index}.name")) {
        Some(Value::Text(name)) if !name.trim().is_empty() => name.trim().to_string(),
        _ => format!("Input {}", index + 1),
    }
}

fn revision(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish() >> 11
}

pub(crate) fn controls_for(live: &Live, state: &State) -> Vec<DestinationControl> {
    let Some(Value::Text(text)) = state.get("var.rta") else {
        return Vec::new();
    };
    let generation = live.meters.generation;
    let revision = revision(text);
    let main_value = live.facts.inputs as f32 + 1.0;
    let mut choices: Vec<DestinationChoice> = Vec::new();
    choices.push(DestinationChoice {
        value: 0.0,
        label: "Off".into(),
    });
    for index in 0..usize::from(live.facts.inputs) {
        choices.push(DestinationChoice {
            value: index as f32 + 1.0,
            label: source_name(index, state),
        });
    }
    choices.push(DestinationChoice {
        value: main_value,
        label: "Main".into(),
    });
    let current = if text.is_empty() {
        Some(0.0)
    } else if text.as_str() == "m" {
        Some(main_value)
    } else if let Some(index) = text.as_str().strip_prefix("i.").and_then(|n| n.parse::<usize>().ok()) {
        (index < usize::from(live.facts.inputs)).then_some(index as f32 + 1.0)
    } else {
        None
    };
    vec![DestinationControl {
        active_when: None,
        read_only: false,
        revision: Some(revision),
        generation: Some(generation),
        preset: false,
        members: Vec::new(),
        target: "rta".into(),
        target_label: "Analyzer".into(),
        target_name: None,
        send_slot: None,
        surface: "output_rta".into(),
        description: "Changes the shared analyzer source.".into(),
        id: "source".into(),
        label: "Source".into(),
        tap_tempo: false,
        switch: None,
        gesture: None,
        choices,
        range: None,
        current: current.map(|value| DestinationValue {
            value,
            verified: true,
        }),
    }]
}

impl SoundcraftUiDriver {
    pub(crate) fn rta_controls(&self) -> Vec<DestinationControl> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let state = live.state();
        controls_for(live, &state)
    }

    pub(crate) fn write_rta_control(
        &self,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: Option<&[DestinationControl]>,
    ) -> anyhow::Result<()> {
        ensure!(control == "source", "soundcraft-ui: unknown analyzer control");
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let state = live.state();
        let rows = controls_for(live, &state);
        let row = rows
            .first()
            .ok_or_else(|| anyhow!("soundcraft-ui: analyzer source not reported"))?;
        if let Some(snapshot) = snapshot {
            ensure!(
                snapshot.len() == rows.len() && snapshot.iter().all(|r| rows.contains(r)),
                "Analyzer changed; reopen the control"
            );
        }
        let current = row
            .current
            .as_ref()
            .map_or(f32::NAN, |current| current.value);
        ensure!(row.allows_value(value), "Analyzer source out of range");
        ensure!(
            (current - expected).abs() <= 1e-4,
            "Analyzer changed; reopen the control"
        );
        let text = if value == 0.0 {
            String::new()
        } else if value == live.facts.inputs as f32 + 1.0 {
            "m".to_string()
        } else {
            let index = (value - 1.0).round();
            ensure!(
                (0.0..f32::from(live.facts.inputs)).contains(&index),
                "Analyzer source out of range"
            );
            format!("i.{}", index as usize)
        };
        drop(state);
        if text != current_text(live)? {
            live.write_value("var.rta", &Value::Text(text.clone()))?;
            live.meters.clear_rta();
            if let Some(loan) = self.spectrum.lock().unwrap().as_mut() {
                loan.selected = text;
            }
        }
        Ok(())
    }

    pub(crate) fn follow_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
    ) -> anyhow::Result<()> {
        let guard = self.link.read().unwrap();
        let live = guard
            .as_ref()
            .ok_or_else(|| anyhow!("soundcraft-ui: not connected"))?;
        let Some(strip) = strip else {
            let mut spectrum = self.spectrum.lock().unwrap();
            let ours = spectrum
                .as_ref()
                .is_some_and(|loan| owner.is_empty() || loan.owner == owner);
            if !ours {
                return Ok(());
            }
            let Some(loan) = spectrum.take() else {
                return Ok(());
            };
            drop(spectrum);
            if current_text(live)? == loan.selected && loan.selected != loan.original {
                live.write_value("var.rta", &Value::Text(loan.original))?;
                live.meters.clear_rta();
            }
            return Ok(());
        };
        let source = strip_source(strip, live)
            .ok_or_else(|| anyhow!("soundcraft-ui: no analyzer source for this strip"))?;
        let mut spectrum = self.spectrum.lock().unwrap();
        if let Some(loan) = spectrum.as_ref() {
            ensure!(
                loan.owner == owner,
                "Analyzer is in use by another OpenFader client"
            );
        }
        let current = current_text(live)?;
        if current != source {
            live.write_value("var.rta", &Value::Text(source.clone()))?;
            live.meters.clear_rta();
        }
        match spectrum.as_mut() {
            Some(loan) => loan.selected = source,
            None => {
                *spectrum = Some(Loan {
                    owner: owner.to_string(),
                    original: current,
                    selected: source,
                });
            }
        }
        Ok(())
    }

    pub(crate) fn spectrum_frames(&self) -> Vec<AudioSpectrum> {
        let guard = self.link.read().unwrap();
        let Some(live) = guard.as_ref() else {
            return Vec::new();
        };
        let Some((received_at, bins_db, epoch)) = live.meters.rta() else {
            return Vec::new();
        };
        let state = live.state();
        let Some(Value::Text(text)) = state.get("var.rta") else {
            return Vec::new();
        };
        let (strip, source) = if text.as_str() == "m" {
            (None, "Main".to_string())
        } else if let Some(index) = text.as_str().strip_prefix("i.").and_then(|n| n.parse::<usize>().ok()) {
            if index >= usize::from(live.facts.inputs) {
                return Vec::new();
            }
            let Some(strip) = strips::strip_of(Family::Ch, index, live.facts) else {
                return Vec::new();
            };
            (Some(strip), source_name(index, &state))
        } else {
            return Vec::new();
        };
        vec![AudioSpectrum {
            strip,
            priority_base: None,
            selector_epoch: None,
            received_at,
            bins_db: (*bins_db).clone(),
            band_edges_hz: band_edges().to_vec(),
            source,
            position: "shared".into(),
            epoch,
        }]
    }
}
