//! Main/alternate input patching and selected physical preamp addressing.
use crate::{
    mapping::{root, Mapping, WireKind},
    models::ModelFacts,
    WingDriver,
};
use anyhow::{ensure, Context};
use openfader_core::{
    params::{ParamCondition, ParamSteps},
    ParamValue, StripId,
};
use rosc::OscType;
pub const ROUTING_GROUPS: &[(&str, &str, u8)] = &[
    ("OFF", "Off", 0),
    ("LCL", "Local", 24),
    ("AUX", "Aux", 8),
    ("A", "AES50 A", 48),
    ("B", "AES50 B", 48),
    ("C", "AES50 C", 48),
    ("SC", "StageConnect", 32),
    ("USB", "USB", 48),
    ("CRD", "Card", 64),
    ("MOD", "Module", 64),
    ("PLAY", "USB player", 4),
    ("AES", "AES/EBU", 2),
    // 24 user signals and 32 user patches. Firmware 3.0 has 24 patches.
    ("USR", "User signals", 56),
    ("OSC", "Oscillator", 2),
    // Left and right of these have a number each.
    ("BUS", "Bus", 32),
    ("MAIN", "Main", 8),
    ("MTX", "Matrix", 16),
];

/// User signals and patches of firmware 3.0.
const OLD_USER_SIGNALS: u8 = 48;

/// Names for the numbers of a source group that counts left and right.
pub fn side_names(group: &str, label: &str, count: usize) -> Vec<String> {
    if !matches!(group, "BUS" | "MAIN" | "MTX") {
        return Vec::new();
    }
    (0..count)
        .map(|n| format!("{label} {} {}", n / 2 + 1, ["L", "R"][n % 2]))
        .collect()
}

/// Numeric source: group position times 1000 plus the socket.
fn source_number(label: &str) -> anyhow::Result<f32> {
    if label == "-" {
        return Ok(0.);
    }
    let (group, index) = label.split_once(' ').context("invalid WING source")?;
    let group = ROUTING_GROUPS
        .iter()
        .position(|(g, _, _)| *g == group)
        .context("unknown WING source group")?;
    Ok((group * 1000 + index.parse::<usize>()?) as f32)
}

/// While a strip plays one of these numeric sources.
macro_rules! playing {
    ($min:expr, $max:expr) => {
        ParamCondition::Any {
            any: &[
                playing!("source_a", 0., $min, $max),
                playing!("source_b", 1., $min, $max),
            ],
        }
    };
    ($source:expr, $selected:expr, $min:expr, $max:expr) => {
        ParamCondition::All {
            all: &[
                ParamCondition::Equals {
                    id: "source_select",
                    value: $selected,
                },
                ParamCondition::Range {
                    id: $source,
                    min: $min,
                    max: $max,
                },
            ],
        }
    };
}
const LOCAL: ParamCondition = playing!(1001., 1024.);
const STAGEBOXES: ParamCondition = playing!(3001., 5048.);
/// Lowest and highest gain of a stagebox preamp and its step, in dB.
const STAGEBOX_GAIN: [f32; 3] = [-3., 45.5, 0.5];

fn route_prefix(strip: StripId, target: &str) -> anyhow::Result<String> {
    ensure!(
        strip.0 < 48,
        "WING: only channels and aux inputs have input patches"
    );
    ensure!(
        matches!(target, "" | "main" | "alt"),
        "WING: unknown routing target"
    );
    Ok(format!(
        "{}/in/conn/{}",
        root(strip)?.0,
        if target == "alt" { "alt" } else { "" }
    ))
}

/// Read a source after writing it. An answer from before the write can still be
/// on its way, so another source counts only when it is read twice in a row.
pub(crate) async fn settled<F>(wanted: &str, read: impl Fn() -> F) -> anyhow::Result<String>
where
    F: std::future::Future<Output = anyhow::Result<String>>,
{
    const LOOKS: usize = 3;
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(30);
    let mut now = read().await?;
    for _ in 0..LOOKS {
        if now == wanted {
            break;
        }
        tokio::time::sleep(PAUSE).await;
        let before = std::mem::replace(&mut now, read().await?);
        if before == now {
            break;
        }
    }
    Ok(now)
}

/// The sources with a preamp that can be set from here.
fn has_preamp(group: &str) -> bool {
    matches!(group, "LCL" | "A" | "B" | "C")
}

impl WingDriver {
    /// The gain steps of each kind of preamp, where they are known.
    pub fn gain_steps(&self) -> Vec<ParamSteps> {
        let local = self.model_facts().ok().and_then(|facts| facts.local_gain);
        let steps = |when, [min, max, step]: [f32; 3]| ParamSteps {
            when,
            min,
            max,
            step,
        };
        let mut found = vec![steps(STAGEBOXES, STAGEBOX_GAIN)];
        found.extend(local.map(|gain| steps(LOCAL, gain)));
        found
    }
    pub(crate) fn model_facts(&self) -> anyhow::Result<&'static ModelFacts> {
        let link = self.link.read().unwrap();
        link.as_ref()
            .map(|link| link.facts)
            .or(self.planned)
            .context("WING: not connected")
    }

    /// Source groups of the connected model, without the ones it has no
    /// connectors for.
    pub fn source_groups(&self) -> Vec<(&'static str, &'static str, u8)> {
        let facts = self.model_facts().ok();
        ROUTING_GROUPS
            .iter()
            .map(|&(key, label, count)| {
                let count = match facts {
                    Some(facts) => self.sources(facts, key, count),
                    // Without a model, its own connectors are unknown.
                    None if matches!(key, "LCL" | "AUX") => 0,
                    None => count,
                };
                (key, label, count)
            })
            .filter(|(_, _, count)| *count > 0)
            .collect()
    }

    /// Inputs of a source group on this model and firmware.
    fn sources(&self, facts: &ModelFacts, group: &str, shared: u8) -> u8 {
        if group == "USR" && self.has_legacy_dynamics_selectors() {
            return OLD_USER_SIGNALS;
        }
        facts.sources(group, shared)
    }

    /// Refuse a source this mixer does not have.
    pub(crate) fn check_source(&self, group: &str, index: u8) -> anyhow::Result<()> {
        let shared = ROUTING_GROUPS
            .iter()
            .find(|(g, _, _)| *g == group)
            .map(|(_, _, n)| *n)
            .context("WING: unknown source group")?;
        let facts = self.model_facts()?;
        ensure!(
            (1..=shared).contains(&index),
            "WING: source index out of range"
        );
        ensure!(
            index <= self.sources(facts, group, shared),
            "The {} does not have {group} input {index}",
            facts.name
        );
        Ok(())
    }

    /// The source parameter a patch changed and its new value.
    pub fn patched_source(
        &self,
        target: &str,
        label: &str,
    ) -> anyhow::Result<(&'static str, ParamValue)> {
        let param = if target == "alt" {
            "source_b"
        } else {
            "source_a"
        };
        Ok((param, ParamValue::Float(source_number(label)?)))
    }

    pub(crate) async fn source_id(&self, strip: StripId, target: &str) -> anyhow::Result<f32> {
        source_number(&self.routing_source(strip, target).await?)
    }
    /// The source of an input, the gain of its preamp and the trim behind it.
    /// It is the same text on every connection while none of them changes.
    pub async fn source_level(&self, strip: StripId) -> anyhow::Result<String> {
        let source = self.selected_source(strip).await?;
        let bits = |value: ParamValue| match value {
            ParamValue::Float(value) => Ok(format!("{:08x}", value.to_bits())),
            _ => anyhow::bail!("WING: invalid gain"),
        };
        let gain = match source.split_once(' ') {
            Some((group, _)) if has_preamp(group) => {
                let gain = self.preamp_mapping(strip, "gain").await?;
                bits(self.read(&gain).await?)?
            }
            _ => "none".to_owned(),
        };
        let trim = bits(self.read(&crate::mapping::mapping(strip, "trim")?).await?)?;
        ensure!(
            self.selected_source(strip).await? == source,
            "WING: selected source changed during read"
        );
        Ok(format!("v1:{source}:{gain}:{trim}"))
    }

    pub(crate) async fn preamp_mapping(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<Mapping> {
        let source = self.selected_source(strip).await?;
        let (group, index) = source
            .split_once(' ')
            .context("WING: input has no physical preamp")?;
        ensure!(
            has_preamp(group),
            "WING: selected source has no controllable preamp"
        );
        let index: u8 = index.parse()?;
        self.check_source(group, index)?;
        Ok(Mapping {
            path: format!(
                "/io/in/{group}/{index}/{}",
                if param == "gain" { "g" } else { "vph" }
            ),
            kind: if param == "gain" {
                WireKind::Float(-3., 45.5)
            } else {
                WireKind::Bool
            },
            model: None,
        })
    }
    pub async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        let prefix = route_prefix(strip, target)?;
        let leaf = |name: &str, kind| Mapping {
            path: format!("{prefix}{name}"),
            kind,
            model: None,
        };
        let group = leaf("grp", WireKind::Text(16));
        let index = leaf("in", WireKind::Int(1, 64));
        // Together, so that a change cannot fall between the two.
        let (group, index) = futures::try_join!(self.read(&group), self.read(&index))?;
        let (ParamValue::Text(group), ParamValue::Float(index)) = (group, index) else {
            unreachable!()
        };
        if group == "OFF" {
            return Ok("-".into());
        }
        Ok(format!("{group} {}", index as u8))
    }
    pub async fn patch(
        &self,
        strip: StripId,
        target: &str,
        group: &str,
        index: u8,
    ) -> anyhow::Result<String> {
        self.ensure_writable()?;
        route_prefix(strip, target)?;
        if group != "OFF" {
            self.check_source(group, index)?;
        }
        let session = self.session()?;
        let _guard = self.writes.write().await;
        self.ensure_current(&session)?;
        // One documented node update carries both assignments (manual p.21).
        // The protocol does not guarantee atomic application of the pair;
        // confirm both fields afterward rather than assuming it did so.
        let alt = if target == "alt" { "alt" } else { "" };
        let node = if group == "OFF" {
            format!("{alt}grp=OFF")
        } else {
            format!("{alt}grp={group},{alt}in={index}")
        };
        let expected = if group == "OFF" {
            "-".into()
        } else {
            format!("{group} {index}")
        };
        let mut actual = String::new();
        for _ in 0..self.write_rounds(&session) {
            session
                .send(
                    &format!("{}/in/conn", root(strip)?.0),
                    vec![OscType::String(node.clone())],
                )
                .await?;
            actual = settled(&expected, || self.routing_source(strip, target)).await?;
            if actual == expected {
                break;
            }
        }
        ensure!(
            actual == expected,
            "WING: routing readback did not match requested source at {}/in/conn ({target:?}): expected {expected:?}, got {actual:?}", root(strip)?.0
        );
        self.scene_writes
            .source(&session, strip, target == "alt", &actual);
        Ok(actual)
    }
}
