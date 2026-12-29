//! What each physical output plays. A source is a group and a number, which one
//! node write sets together (WING Remote Protocols, `/io/out`).
use crate::{
    mapping::{Mapping, WireKind},
    routing::settled,
    WingDriver,
};
use anyhow::{ensure, Context};
use futures::{StreamExt, TryStreamExt};
use openfader_core::{
    routing::{OutputPlane, RouteState},
    ParamValue,
};
use openfader_transport::OscSession;
use rosc::OscType;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Instant,
};

struct Group {
    node: &'static str,
    plane: &'static str,
    label: &'static str,
    count: u8,
}
const fn group(node: &'static str, plane: &'static str, label: &'static str, count: u8) -> Group {
    Group {
        node,
        plane,
        label,
        count,
    }
}
const GROUPS: &[Group] = &[
    group("LCL", "output/LCL", "Local out", 8),
    group("AUX", "output/AUX", "Aux out", 8),
    group("A", "output/A", "AES50 A out", 48),
    group("B", "output/B", "AES50 B out", 48),
    group("C", "output/C", "AES50 C out", 48),
    group("SC", "output/SC", "StageConnect out", 32),
    group("USB", "output/USB", "USB out", 48),
    group("CRD", "output/CRD", "Card out", 64),
    group("MOD", "output/MOD", "Module out", 64),
    group("REC", "output/REC", "USB recorder", 4),
    group("AES", "output/AES", "AES/EBU out", 2),
];
pub(crate) const PARTS: usize = GROUPS.len();
const GROUP_TRIES: usize = 2;
const READS_AT_ONCE: usize = 8;
pub(crate) const WRITE_LANES: usize = 64;

/// Source groups that only an output can play.
const OUTPUT_SOURCES: &[(&str, &str, u8)] = &[("SEND", "FX send", 32), ("MON", "Monitor", 4)];

#[derive(Default)]
struct Known {
    session: Weak<OscSession>,
    /// Counts sessions, so a guard from an earlier one never matches.
    generation: u64,
    revision: u64,
    routes: HashMap<String, Route>,
}
struct Route {
    source: String,
    revision: u64,
    asked: Instant,
}
impl Known {
    fn follow(&mut self, session: &Arc<OscSession>) {
        if !self.session.ptr_eq(&Arc::downgrade(session)) {
            self.session = Arc::downgrade(session);
            self.generation += 1;
            self.routes.clear();
        }
    }
    /// Take a source that was asked for at `begun`. What was asked for later
    /// is newer and stays.
    fn learn(&mut self, id: String, source: String, begun: Instant) -> RouteState {
        let known = self.routes.get(&id);
        if let Some(known) = known.filter(|known| known.asked > begun) {
            return self.state(known);
        }
        let revision = match known {
            Some(known) if known.source == source => known.revision,
            _ => {
                self.revision += 1;
                self.revision
            }
        };
        let route = Route {
            source,
            revision,
            asked: begun,
        };
        let state = self.state(&route);
        self.routes.insert(id, route);
        state
    }
    fn state(&self, route: &Route) -> RouteState {
        RouteState {
            source: route.source.clone(),
            revision: route.revision,
            generation: self.generation,
        }
    }
}
#[derive(Default)]
pub(crate) struct Outputs(Mutex<Known>);

fn id(group: &Group, n: u8) -> String {
    format!("{}/{n:02}", group.plane)
}
fn source_label(group: &str, index: &str) -> String {
    match group {
        "OFF" => "-".into(),
        _ => format!("{group} {index}"),
    }
}
pub(crate) fn node(part: usize) -> Option<String> {
    GROUPS.get(part).map(|g| format!("/io/out/{}", g.node))
}

impl WingDriver {
    fn outputs_of(&self, group: &Group) -> u8 {
        match self.model_facts() {
            Ok(facts) => facts.outputs(group.node, group.count),
            Err(_) => 0,
        }
    }
    fn output_at(&self, id: &str) -> anyhow::Result<(&'static Group, u8)> {
        let (plane, n) = id.rsplit_once('/').context("WING: unknown output")?;
        let group = GROUPS
            .iter()
            .find(|g| g.plane == plane)
            .context("WING: unknown output")?;
        let n = n.parse()?;
        ensure!(
            (1..=self.outputs_of(group)).contains(&n),
            "This model does not have that output"
        );
        Ok((group, n))
    }

    /// Source groups an output can play on the connected model.
    pub fn output_sources(&self) -> Vec<(&'static str, &'static str, u8)> {
        let mut sources = self.source_groups();
        sources.extend(OUTPUT_SOURCES);
        sources
    }
    pub fn output_planes(&self) -> Vec<OutputPlane> {
        let sources: Vec<_> = self
            .output_sources()
            .into_iter()
            .map(|(key, label, count)| (key, label, usize::from(count)))
            .collect();
        GROUPS
            .iter()
            .map(|g| (g, self.outputs_of(g)))
            .filter(|(_, count)| *count > 0)
            .map(|(g, count)| OutputPlane {
                key: g.plane,
                label: g.label,
                count: count.into(),
                clearable: true,
                sources: sources.clone(),
            })
            .collect()
    }
    pub fn output_ids(&self) -> Vec<String> {
        GROUPS
            .iter()
            .flat_map(|g| (1..=self.outputs_of(g)).map(move |n| id(g, n)))
            .collect()
    }

    /// The last source read for an output.
    pub fn output_route(&self, id: &str) -> anyhow::Result<RouteState> {
        let session = self.session()?;
        let mut known = self.outputs.0.lock().unwrap();
        known.follow(&session);
        let route = known.routes.get(id);
        let route = route.with_context(|| format!("WING: {id} is not read yet"))?;
        Ok(known.state(route))
    }

    /// Take the sources of a whole group from its node text, asked for at `begun`.
    pub(crate) fn learn_outputs(
        &self,
        session: &Arc<OscSession>,
        part: usize,
        settings: &std::collections::BTreeMap<String, &str>,
        begun: Instant,
    ) -> bool {
        let Some(group) = GROUPS.get(part) else {
            return false;
        };
        let count = self.outputs_of(group);
        let mut known = self.outputs.0.lock().unwrap();
        known.follow(session);
        let mut all = true;
        for n in 1..=count {
            let of = |leaf: &str| settings.get(&format!("{n}/{leaf}"));
            if let (Some(source), Some(index)) = (of("grp"), of("in")) {
                known.learn(id(group, n), source_label(source, index), begun);
            } else {
                all = false;
            }
        }
        all
    }

    /// Read every output again, each group at once where the network carries it.
    pub async fn refresh_outputs(&self) -> anyhow::Result<()> {
        let groups = GROUPS.iter().enumerate();
        let groups = groups.filter(|(_, group)| self.outputs_of(group) > 0);
        let missed = futures::future::join_all(groups.map(|(part, group)| async move {
            for _ in 0..GROUP_TRIES {
                if self.read_output_group(part).await.unwrap_or(false) {
                    return Vec::new();
                }
            }
            (1..=self.outputs_of(group)).map(|n| id(group, n)).collect()
        }))
        .await;
        futures::stream::iter(missed.into_iter().flatten())
            .map(|id| async move { self.read_output(&id).await.map(drop) })
            .buffer_unordered(READS_AT_ONCE)
            .try_collect()
            .await
    }

    /// Read one output by its own addresses.
    pub async fn read_output(&self, id: &str) -> anyhow::Result<RouteState> {
        let (group, n) = self.output_at(id)?;
        let session = self.session()?;
        let leaf = |name: &str, kind| Mapping {
            path: format!("/io/out/{}/{n}/{name}", group.node),
            kind,
            model: None,
        };
        let source = leaf("grp", WireKind::Text(16));
        let index = leaf("in", WireKind::Int(1, 64));
        let begun = Instant::now();
        let (source, index) = futures::try_join!(self.read(&source), self.read(&index))?;
        self.ensure_current(&session)?;
        let (ParamValue::Text(source), ParamValue::Float(index)) = (source, index) else {
            anyhow::bail!("WING: invalid output source")
        };
        let mut known = self.outputs.0.lock().unwrap();
        known.follow(&session);
        let source = source_label(&source, &(index as u8).to_string());
        Ok(known.learn(id.into(), source, begun))
    }

    pub async fn set_output_route(
        &self,
        id: &str,
        source: &str,
        expected: &RouteState,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        self.ensure_writable()?;
        let (group, n) = self.output_at(id)?;
        let node = if source == "-" {
            "grp=OFF".to_string()
        } else {
            let (from, index) = source.split_once(' ').context("invalid WING source")?;
            let index: u8 = index.parse()?;
            ensure!(
                self.output_sources()
                    .iter()
                    .any(|(key, _, count)| *key == from && (1..=*count).contains(&index)),
                "This model does not have that source"
            );
            format!("grp={from},in={index}")
        };
        ensure!(check(), "WING: output session or access changed");
        let session = self.session()?;
        // Someone can set the same output during a recall. The second one finds
        // it changed then, and the two do not overwrite each other in turn.
        let lane = id.bytes().fold(0usize, |sum, byte| {
            (sum * 31 + usize::from(byte)) % WRITE_LANES
        });
        let _one = self.output_writes[lane].lock().await;
        // A recall sets each output once, and they do not depend on each other.
        let (_alone, _shared) = match session.logging_writes() {
            true => (None, Some(self.writes.read().await)),
            false => (Some(self.writes.write().await), None),
        };
        self.ensure_current(&session)?;
        let now = self.read_output(id).await?;
        ensure!(
            now == *expected,
            "WING: {id} changed from {:?} to {:?}; reopen the control",
            expected.source,
            now.source
        );
        if source == expected.source {
            return Ok(());
        }
        ensure!(check(), "WING: output session or access changed");
        let mut actual = String::new();
        for _ in 0..self.write_rounds(&session) {
            session
                .send(
                    &format!("/io/out/{}/{n}", group.node),
                    vec![OscType::String(node.clone())],
                )
                .await?;
            actual = settled(source, || async {
                Ok(self.read_output(id).await?.source)
            })
            .await?;
            if actual == source {
                break;
            }
        }
        ensure!(
            actual == source,
            "WING: {id} plays {actual:?}, not {source:?}"
        );
        self.ensure_current(&session)
    }
}
