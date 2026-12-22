//! Scenes saved on one X Air model and recalled on another. All models share
//! one address tree, so a scene keeps its shape; only connectors differ.
//! Settings for a connector this model lacks are left out and reported.
use super::xair_returns;
use crate::drivers::FittedScene;
use crate::engine::{RecallScope, StoredRoute, StoredScene};
use anyhow::{anyhow, ensure, Result};
use openfader_core::{StripFamily, StripId};
use openfader_proto_xair::{
    addrs::INPUT_CHANNELS,
    input::parse_source_label,
    input_routing::InputRoute,
    models::ModelFacts,
    monitor_settings,
    output_routing, XAirDriver, XAIR_CAPABILITIES,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Skipped items by kind, reported as "Aux out 5-6".
#[derive(Default)]
struct Skipped(Vec<(String, BTreeSet<u16>)>);

impl Skipped {
    fn add(&mut self, kind: &str, number: Option<u16>) {
        let at = match self.0.iter().position(|(name, _)| name == kind) {
            Some(at) => at,
            None => {
                self.0.push((kind.to_owned(), BTreeSet::new()));
                self.0.len() - 1
            }
        };
        self.0[at].1.extend(number);
    }

    fn output(&mut self, label: &str) {
        match label.rsplit_once(' ') {
            Some((kind, n)) if n.parse::<u16>().is_ok() => self.add(kind, n.parse().ok()),
            _ => self.add(label, None),
        }
    }

    fn labels(self) -> Vec<String> {
        self.0
            .into_iter()
            .map(|(kind, numbers)| {
                let mut ranges: Vec<(u16, u16)> = Vec::new();
                for n in numbers {
                    match ranges.last_mut() {
                        Some((_, end)) if *end + 1 == n => *end = n,
                        _ => ranges.push((n, n)),
                    }
                }
                let list: Vec<_> = ranges
                    .into_iter()
                    .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                    .collect();
                format!("{kind} {}", list.join(", ")).trim_end().to_owned()
            })
            .collect()
    }
}

fn source_missing(model: &ModelFacts, row: &StoredRoute) -> bool {
    match (row.target.as_str(), row.group.as_str()) {
        ("bank", "Bank") => row.index == 2 && !model.usb_audio(),
        ("analog", "Mic") => u16::from(row.index) > model.inputs,
        _ => false,
    }
}

/// The gain control beside a saved source label. Line inputs have none.
fn preamp_missing(model: &ModelFacts, source: &str) -> Option<(&'static str, Option<u16>)> {
    match parse_source_label(source)? {
        (0, n @ 0..=15) => {
            let input = n as u16 + 1;
            (input > model.mic_preamps).then_some(("Preamp settings for input", Some(input)))
        }
        (0, 16 | 17) => (!model.aux_input()).then_some(("Aux input gain", None)),
        _ => None,
    }
}

fn set_input_route(row: &mut StoredRoute, live: InputRoute) {
    let (group, index) = match row.target.as_str() {
        "analog" => match live.analog {
            n @ 0..=15 => ("Mic", n + 1),
            n @ 16..=17 => ("Aux", n - 15),
            _ => ("", 0),
        },
        "usb" => ("USB", live.usb + 1),
        _ => ("Bank", live.bank + 1),
    };
    row.group = group.into();
    row.index = index as u8;
}

pub(crate) async fn fit(
    driver: &XAirDriver,
    provider: &str,
    scene: &StoredScene,
    scope: Option<&RecallScope>,
    topo: &[StripFamily],
) -> Result<Option<FittedScene>> {
    let Some(model) = driver.model_facts() else {
        return Ok(None);
    };
    if let Some(taps) = scene
        .output_taps
        .as_ref()
        .filter(|taps| taps.provider == provider)
    {
        ensure!(
            output_routing::complete_roster(taps.values.iter().map(|t| t.target.as_str())),
            "snapshot output tap roster incomplete"
        );
    }
    let routing = scope.is_none_or(|s| s.allows_global("routing"));
    let mut scene = scene.clone();
    let mut skipped = Skipped::default();

    scene.routing.retain(|row| {
        let Some(label) = output_routing::missing_route(model, &row.target, &row.group) else {
            return true;
        };
        if routing {
            skipped.output(&label);
        }
        false
    });
    if let Some(taps) = scene
        .output_taps
        .as_mut()
        .filter(|taps| taps.provider == provider)
    {
        taps.values.retain(|tap| {
            let group = tap.source.split(' ').next().unwrap_or_default();
            output_routing::missing_route(model, &tap.target, group).is_none()
        });
    }
    if !model.usb_audio() {
        let saved = scene.routing.len();
        scene
            .routing
            .retain(|row| !xair_returns::is_target(&row.target));
        if routing && scene.routing.len() < saved {
            skipped.add("USB return sources", None);
        }
    }

    let monitor = scope.is_none_or(|s| s.names_global("monitor"));
    if let Some(saved) = scene.monitor.as_mut().filter(|m| monitor && m.provider == provider) {
        let source = saved
            .values
            .iter_mut()
            .find(|row| row.id == monitor_settings::SOURCE && monitor_settings::source_missing(model, row.value));
        if let Some(row) = source {
            // Keep what the mixer uses now.
            let live = driver.read_monitor_snapshot().await?;
            row.value = live
                .iter()
                .find(|c| c.id == row.id)
                .and_then(|c| c.current.as_ref())
                .ok_or_else(|| anyhow!("snapshot monitor source unavailable"))?
                .value;
            skipped.add("Monitor source", None);
        }
    }

    let resolve = |key: Option<&str>, position: u16| {
        key.and_then(|k| openfader_core::strip_index_for_key(topo, k))
            .map_or(position, |i| i as u16)
    };
    // The selectors of one channel are one choice. Where the saved source has
    // no connector here, keep the source that the mixer uses now.
    let mut sources = BTreeMap::new();
    let saved = |target: &str| scene.routing.iter().any(|r| r.target == target);
    // Mixers without USB audio store the analog selector alone.
    let analog_only = saved("analog") && !saved("bank");
    if saved("analog")
        && (!model.usb_audio() || model.inputs < INPUT_CHANNELS || analog_only)
    {
        let mut live = BTreeMap::new();
        for left in (0..INPUT_CHANNELS).step_by(2) {
            let [a, b] = driver.input_pair_review(StripId(left)).await?;
            live.extend([(left, a.route), (left + 1, b.route)]);
        }
        let mut missing = BTreeMap::new();
        for row in scene.routing.iter().filter(|r| source_missing(model, r)) {
            let strip = resolve(row.key.as_deref(), row.strip);
            *missing.entry(strip).or_insert(true) &= live_matches(&live, strip, row);
        }
        for row in &mut scene.routing {
            if !matches!(row.target.as_str(), "analog" | "usb" | "bank") {
                continue;
            }
            let strip = resolve(row.key.as_deref(), row.strip);
            let current = *live
                .get(&strip)
                .ok_or_else(|| anyhow!("snapshot input route unavailable"))?;
            if missing.contains_key(&strip) {
                set_input_route(row, current);
            }
        }
        if !model.usb_audio() {
            scene
                .routing
                .retain(|row| !matches!(row.target.as_str(), "usb" | "bank"));
        } else if analog_only {
            let analog: Vec<_> = scene.routing.iter().filter(|r| r.target == "analog").cloned().collect();
            for row in analog {
                let route = live
                    .get(&resolve(row.key.as_deref(), row.strip))
                    .ok_or_else(|| anyhow!("snapshot input route unavailable"))?;
                for target in ["usb", "bank"] {
                    let mut added = StoredRoute { target: target.into(), ..row.clone() };
                    set_input_route(&mut added, InputRoute { bank: 0, ..*route });
                    scene.routing.push(added);
                }
            }
        }
        for (strip, unchanged) in missing {
            let source = if model.usb_audio() {
                live[&strip]
            } else {
                InputRoute { bank: 0, ..live[&strip] }
            };
            sources.insert(strip, source.active_label(Some(model)));
            if routing && !unchanged {
                skipped.add("Source of channel", Some(strip + 1));
            }
        }
    }

    for strip in &mut scene.strips {
        let index = resolve(strip.key.as_deref(), strip.strip);
        let selected = scope.is_none_or(|s| s.matches_strip(index, topo));
        // A control of the shared set that this model does not offer.
        strip.params.retain(|id, _| {
            !XAIR_CAPABILITIES.contains(&id.as_str())
                || openfader_core::MixerDriver::capabilities(driver).contains(&id.as_str())
        });
        let source = strip.params.get("source").and_then(|v| v.as_str());
        let lost = source.and_then(|label| preamp_missing(model, label));
        let had_gain = ["gain", "phantom"]
            .iter()
            .any(|id| strip.params.contains_key(*id));
        if lost.is_some() || sources.contains_key(&index) {
            strip.params.remove("gain");
            strip.params.remove("phantom");
        }
        if let Some((kind, number)) = lost.filter(|_| had_gain && selected) {
            if scope.is_none_or(|s| s.allows_param("gain")) {
                skipped.add(kind, number);
            }
        }
        if let Some(label) = sources.get(&index) {
            strip.params.insert("source".into(), json!(label));
        }
    }
    Ok(Some(FittedScene {
        scene,
        skipped: skipped.labels(),
    }))
}

fn live_matches(live: &BTreeMap<u16, InputRoute>, strip: u16, row: &StoredRoute) -> bool {
    live.get(&strip).is_some_and(|route| {
        let mut current = row.clone();
        set_input_route(&mut current, *route);
        (current.group, current.index) == (row.group.clone(), row.index)
    })
}
