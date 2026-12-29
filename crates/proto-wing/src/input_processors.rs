//! Reading and writing one processing block of a strip as a whole, for presets
//! and copies. What was seen before a write is compared again right before it.
//! Only the standard model of a processor has known settings, so any other one
//! stays out of a copy and has no presets.
use crate::{
    catalogue,
    control::same_step,
    mapping::{mapping, root, Mapping, WireKind, TOPOLOGY},
    presentation,
    shared_reads::is_value,
    WingDriver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use futures::stream::{StreamExt, TryStreamExt};
use openfader_core::{
    input_processors::{member, segmented_domain_with, value, writable, RecallCheck},
    ParamValue, StripId, StripKind,
};
use openfader_transport::OscSession;
use rosc::OscMessage;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// Wait this long when a write does not show yet.
const SETTLE: Duration = Duration::from_millis(35);

struct Block {
    processor: &'static str,
    prefix: &'static str,
    node: &'static str,
    standard: &'static str,
}
static BLOCKS: [Block; 3] = [
    Block {
        processor: "eq",
        prefix: "eq",
        node: "eq",
        standard: "STD",
    },
    Block {
        processor: "gate",
        prefix: "gate_",
        node: "gate",
        standard: "GATE",
    },
    Block {
        processor: "compressor",
        prefix: "comp_",
        node: "dyn",
        standard: "COMP",
    },
];

struct Seen {
    at: Instant,
    wire: String,
    revision: u64,
}
/// The last value of every setting that was part of a block. A change that was
/// taken back still counts as one, if a message told it.
#[derive(Default)]
pub(crate) struct Observed {
    rows: Mutex<HashMap<String, Seen>>,
    next: AtomicU64,
}
impl Observed {
    pub(crate) fn reset(&self) {
        self.rows.lock().unwrap().clear();
    }
    /// For messages that nobody here asked for.
    pub(crate) fn note(&self, at: Instant, msg: &OscMessage) {
        let mut rows = self.rows.lock().unwrap();
        if let Some(seen) = rows.get_mut(&msg.addr).filter(|_| is_value(msg)) {
            self.update(seen, at, wire(msg));
        }
    }
    fn observe(&self, at: Instant, msg: &OscMessage) -> u64 {
        let wire = wire(msg);
        let mut rows = self.rows.lock().unwrap();
        if let Some(seen) = rows.get_mut(&msg.addr) {
            self.update(seen, at, wire);
            return seen.revision;
        }
        let revision = self.next.fetch_add(1, Ordering::AcqRel);
        rows.insert(msg.addr.clone(), Seen { at, wire, revision });
        revision
    }
    /// The same message arrives here by two ways. The later way must not bring
    /// back an older value.
    fn update(&self, seen: &mut Seen, at: Instant, wire: String) {
        if at < seen.at {
            return;
        }
        seen.at = at;
        if seen.wire != wire {
            seen.wire = wire;
            seen.revision = self.next.fetch_add(1, Ordering::AcqRel);
        }
    }
    fn unchanged(&self, snapshot: &Value) -> anyhow::Result<()> {
        let rows = self.rows.lock().unwrap();
        for part in ["rows", "models"] {
            for row in snapshot[part]
                .as_array()
                .context("Missing processor rows")?
            {
                let path = row["native"].as_str().context("Invalid processor path")?;
                ensure!(
                    rows.get(path)
                        .is_some_and(|seen| Some(seen.revision) == row["revision"].as_u64()),
                    "Input processor changed; refresh before dispatch"
                );
            }
        }
        Ok(())
    }
}
/// A reply to a read has the shown text and the position before the value.
fn wire(msg: &OscMessage) -> String {
    match msg.args.as_slice() {
        [_, _, value] => format!("{value:?}"),
        [value] => format!("{value:?}"),
        other => format!("{other:?}"),
    }
}

/// The settings of the blocks on each strip family, by firmware. The standard
/// model gives every one of them.
fn settings(legacy: bool, strip: StripId) -> &'static [&'static str] {
    static TABLES: [OnceLock<Vec<Vec<&'static str>>>; 2] = [OnceLock::new(), OnceLock::new()];
    let tables = TABLES[usize::from(legacy)].get_or_init(|| {
        let scopes = presentation::scopes();
        let ids = if legacy {
            catalogue::capabilities()
        } else {
            catalogue::capabilities_without_legacy_dynamics_selectors()
        };
        let on = |id: &str, first: usize, kind: StripKind| {
            if kind == StripKind::Ret && id.starts_with("comp_") {
                // The older firmware has another, fixed compressor there.
                return !legacy && has_setting(first, id);
            }
            let scope = scopes
                .iter()
                .find(|(name, _)| *name == id)
                .map(|(_, kinds)| *kinds)
                .or_else(|| {
                    let mut own = presentation::defs().iter();
                    own.find(|def| def.id == id).map(|def| def.scopes)
                })
                .or_else(|| openfader_core::params::find(id).map(|def| def.scopes));
            scope.is_some_and(|kinds| kinds.contains(&kind)) && has_setting(first, id)
        };
        TOPOLOGY
            .iter()
            .map(|family| {
                let own = ids.iter().copied();
                own.filter(|id| {
                    member("channel_processing", id) && on(id, family.first, family.kind)
                })
                .collect()
            })
            .collect()
    });
    let family = TOPOLOGY
        .iter()
        .position(|family| family.contains(usize::from(strip.0)));
    match family {
        Some(index) => tables[index].as_slice(),
        None => &[],
    }
}
/// The middle bands have a shape that is only shown.
fn has_setting(strip: usize, id: &str) -> bool {
    mapping(StripId(strip as u16), id).is_ok_and(|m| !matches!(m.kind, WireKind::Fixed(_)))
}

impl WingDriver {
    /// Whether this kind of strip has the block, whatever model it has loaded.
    pub fn guarded_processor_applicable(&self, strip: StripId, processor: &str) -> bool {
        settings(self.has_legacy_dynamics_selectors(), strip)
            .iter()
            .any(|id| member(processor, id))
    }

    async fn read_observed(
        &self,
        session: &OscSession,
        m: &Mapping,
    ) -> anyhow::Result<(ParamValue, u64)> {
        let (at, reply) = session
            .query_received_shape(&m.path, QUERY_TIMEOUT, is_value)
            .await?;
        let value = m.decode(&reply)?;
        Ok((value, self.observed.observe(at, &reply)))
    }

    /// The loaded models of these blocks, as witnesses of the whole capture.
    async fn processor_models(
        &self,
        session: &OscSession,
        strip: StripId,
        blocks: &[&Block],
    ) -> anyhow::Result<Vec<Value>> {
        let (root, _) = root(strip)?;
        let mut models = Vec::with_capacity(blocks.len());
        for block in blocks {
            let m = Mapping {
                path: format!("{root}/{}/mdl", block.node),
                kind: WireKind::Text(32),
                model: None,
            };
            let (model, revision) = self.read_observed(session, &m).await?;
            models.push(json!({"block":block.processor,"value":value(&model),"revision":revision,"native":m.path}));
        }
        Ok(models)
    }

    async fn processor_snapshot(
        &self,
        session: &Arc<OscSession>,
        generation: u64,
        strip: StripId,
        processor: &str,
    ) -> anyhow::Result<Value> {
        let mut ids: Vec<_> = settings(self.has_legacy_dynamics_selectors(), strip)
            .iter()
            .copied()
            .filter(|id| member(processor, id))
            .collect();
        ensure!(!ids.is_empty(), "Input processor unavailable");
        let blocks: Vec<_> = BLOCKS
            .iter()
            .filter(|block| ids.iter().any(|id| id.starts_with(block.prefix)))
            .collect();
        let models = self.processor_models(session, strip, &blocks).await?;
        for (block, model) in blocks.iter().zip(&models) {
            if model["value"] == block.standard {
                continue;
            }
            ensure!(
                processor == "channel_processing",
                "Only the standard model has presets"
            );
            ids.retain(|id| !id.starts_with(block.prefix));
        }
        ensure!(!ids.is_empty(), "Only standard models can be copied");
        let settings = ids
            .iter()
            .map(|id| mapping(strip, id))
            .collect::<anyhow::Result<Vec<_>>>()?;
        // Built first: a closure inside the stream breaks Send inference.
        let reads: Vec<_> = settings
            .iter()
            .map(|m| self.read_observed(session, m))
            .collect();
        let values: Vec<_> = futures::stream::iter(reads)
            .buffered(session.read_window().max(1))
            .try_collect()
            .await?;
        let rows: Vec<_> = ids
            .iter()
            .zip(&settings)
            .zip(&values)
            .map(|((id, m), (observed, revision))| {
                json!({"id":id,"value":value(observed),"revision":revision,"native":m.path})
            })
            .collect();
        ensure!(
            self.processor_models(session, strip, &blocks).await? == models,
            "Input processor changed during capture"
        );
        self.ensure_current(session)?;
        let snapshot = json!({
            "provider": "wing",
            "generation": generation,
            "ch": strip.0,
            "processor": processor,
            "domain": segmented_domain_with(processor, &ids, presentation::defs())?,
            "rows": rows,
            "models": models,
            "links": [],
            "link_mode": "non_linkable",
        });
        self.observed.unchanged(&snapshot)?;
        Ok(snapshot)
    }

    /// Whether nothing told of a change since this block was read. Sends nothing.
    pub fn processor_unchanged(&self, reviewed: &Value) -> anyhow::Result<()> {
        self.session()?;
        ensure!(
            reviewed["generation"].as_u64() == Some(self.generation.load(Ordering::Acquire)),
            "Connection changed. Review again."
        );
        self.observed.unchanged(reviewed)
    }

    /// `admit` has the last word, right before the write leaves.
    pub async fn guarded_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: RecallCheck<'_>,
        admit: RecallCheck<'_>,
    ) -> anyhow::Result<Value> {
        if write.is_some() {
            self.ensure_writable()?;
        }
        let session = self.session()?;
        let generation = self.generation.load(Ordering::Acquire);
        // Many answers are awaited here, and the other strips must not wait for
        // them. A capture alone needs no turn: a change meanwhile shows in it.
        let _turn = if write.is_some() {
            let shared = self.writes.read().await;
            let strip_turn = self
                .strip_writes
                .get(usize::from(strip.0))
                .context("WING: strip out of range")?
                .lock()
                .await;
            Some((shared, strip_turn))
        } else {
            None
        };
        self.ensure_current(&session)?;
        check()?;
        let before = self
            .processor_snapshot(&session, generation, strip, processor)
            .await?;
        // The first capture is made twice. A later one has to agree with the
        // one that came before.
        if let Some(expected) = expected {
            ensure!(
                openfader_core::input_processors::same_capture(expected, &before),
                "Input processor changed; refresh before dispatch"
            );
        } else {
            let again = self
                .processor_snapshot(&session, generation, strip, processor)
                .await?;
            ensure!(again == before, "Input processor changed during capture");
        }
        check()?;
        let Some((id, desired)) = write else {
            return Ok(before);
        };
        let row = |snapshot: &Value| {
            let rows = snapshot["rows"].as_array()?;
            rows.iter().find(|row| row["id"] == id).cloned()
        };
        let m = mapping(strip, id)?;
        ensure!(
            expected.is_some()
                && writable(processor, id)
                && row(&before).is_some()
                // Another model has other settings, so it cannot be recalled here.
                && !m.path.ends_with("/mdl"),
            "Input setting cannot be recalled"
        );
        let arg = m.encode(desired.clone())?;
        self.ensure_current(&session)?;
        check()?;
        self.observed.unchanged(&before)?;
        admit()?;
        session
            .send(&m.path, vec![arg])
            .await
            .map_err(|e| anyhow::anyhow!("Input write attempted: {e}; result uncertain"))?;
        let capture = || async {
            self.processor_snapshot(&session, generation, strip, processor)
                .await
                .map_err(|e| anyhow::anyhow!("Input write attempted: {e}; result uncertain"))
        };
        let arrived = |snapshot: &Value| {
            row(snapshot).is_some_and(|row| match (&desired, row["value"].as_f64()) {
                (ParamValue::Float(_), Some(now)) => {
                    same_step(&ParamValue::Float(now as f32), &desired)
                }
                _ => row["value"] == value(&desired),
            })
        };
        let mut after = capture().await?;
        if after == before && !arrived(&after) {
            // The answers can be faster than the change.
            tokio::time::sleep(SETTLE).await;
            after = capture().await?;
        }
        self.ensure_current(&session)
            .map_err(|e| anyhow::anyhow!("{e}; result uncertain"))?;
        check().map_err(|e| anyhow::anyhow!("{e}; result uncertain"))?;
        ensure!(
            before["models"] == after["models"] && before["domain"] == after["domain"],
            "Input model or domain changed; result uncertain"
        );
        let others = |snapshot: &Value| -> Vec<Value> {
            let rows = snapshot["rows"].as_array().into_iter().flatten();
            rows.filter(|row| row["id"] != id).cloned().collect()
        };
        ensure!(
            others(&before) == others(&after),
            "Input sibling changed; result uncertain"
        );
        ensure!(arrived(&after), "Input readback differs; result uncertain");
        self.observed
            .unchanged(&after)
            .map_err(|e| anyhow::anyhow!("{e}; result uncertain"))?;
        Ok(after)
    }
}
