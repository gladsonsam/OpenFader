//! Guarded canonical input processor snapshots. OSC observations are not desk CAS.
mod paired;

use crate::{
    codec,
    driver::readback_agrees,
    mapping::{mapping, Mapping, WireKind},
    presentation, X32Driver, QUERY_TIMEOUT,
};
use anyhow::{ensure, Context};
use openfader_core::{
    input_processors::{member, segmented_domain_with, value, writable, RecallCheck},
    ParamValue, StripId,
};
use openfader_transport::OscSession;
use rosc::OscMessage;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock, Mutex,
    },
    time::Duration,
};

/// Wait this long when a write does not show yet.
const SETTLE: Duration = Duration::from_millis(35);

struct Observation {
    wire: String,
    revision: u64,
}
/// By session, then by address. Several sessions can be live at once, and none
/// of them may push out what another one saw.
type Observed = HashMap<u64, HashMap<String, Observation>>;
static OBSERVED: LazyLock<Mutex<Observed>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Track unsolicited observations as well as independent query replies.
/// A matching A→B→A push advances the revision; unseen transitions cannot be detected.
pub(crate) fn observe(generation: u64, msg: &OscMessage) -> anyhow::Result<u64> {
    let wire = format!("{:?}", msg.args);
    let mut cache = OBSERVED
        .lock()
        .map_err(|_| anyhow::anyhow!("x32: processor observation unavailable"))?;
    if !cache.contains_key(&generation) {
        cache.retain(|session, _| crate::routing::is_live(*session));
    }
    let entry = cache
        .entry(generation)
        .or_default()
        .entry(msg.addr.clone())
        .or_insert_with(|| Observation {
            wire: wire.clone(),
            revision: NEXT.fetch_add(1, Ordering::AcqRel),
        });
    if entry.wire != wire {
        entry.wire = wire;
        entry.revision = NEXT.fetch_add(1, Ordering::AcqRel);
    }
    Ok(entry.revision)
}

fn unchanged(cache: &Observed, generation: u64, path: &str, revision: u64) -> bool {
    let entry = cache.get(&generation).and_then(|rows| rows.get(path));
    entry.is_some_and(|entry| entry.revision == revision)
}

fn fields(strip: StripId, processor: &str) -> anyhow::Result<Vec<&'static str>> {
    ensure!(
        ["eq", "gate", "compressor", "channel_processing"].contains(&processor),
        "Unknown input processor"
    );
    let family = crate::X32_TOPOLOGY
        .iter()
        .find(|f| f.contains(strip.0 as usize))
        .context("Invalid strip")?;
    let scopes = presentation::scopes();
    let defs = presentation::defs();
    let ids = presentation::capabilities()
        .iter()
        .copied()
        .filter(|id| {
            if !member(processor, id) || matches!(*id, "gate_gr" | "comp_gr") {
                return false;
            }
            let scope = scopes
                .iter()
                .find(|(name, _)| name == id)
                .map(|(_, scopes)| *scopes)
                .or_else(|| defs.iter().find(|d| d.id == *id).map(|d| d.scopes))
                .or_else(|| openfader_core::params::find(id).map(|d| d.scopes));
            scope.is_some_and(|s| s.contains(&family.kind)) && mapping(strip, id).is_ok()
        })
        .collect::<Vec<_>>();
    ensure!(!ids.is_empty(), "Input processor unavailable");
    Ok(ids)
}

async fn read(
    session: &Arc<OscSession>,
    generation: u64,
    m: &Mapping,
) -> anyhow::Result<(ParamValue, u64)> {
    let reply = session.query_timeout(&m.path, QUERY_TIMEOUT).await?;
    let value = m.decode(&reply)?;
    Ok((value, observe(generation, &reply)?))
}

fn snapshot_still_observed(snapshot: &Value, generation: u64) -> anyhow::Result<()> {
    let cache = OBSERVED
        .lock()
        .map_err(|_| anyhow::anyhow!("Processor observations unavailable"))?;
    for row in snapshot["rows"]
        .as_array()
        .context("Missing processor rows")?
        .iter()
        .chain(
            snapshot["links"]
                .as_array()
                .context("Missing link witness")?,
        )
    {
        let path = row["native"].as_str().context("Invalid processor path")?;
        let revision = row["revision"]
            .as_u64()
            .context("Invalid processor revision")?;
        ensure!(
            unchanged(&cache, generation, path, revision),
            "Input processor changed; refresh before dispatch"
        );
    }
    Ok(())
}

/// The value of `id` now. Fails when anything else moved.
fn only_changed<'a>(before: &Value, after: &'a Value, id: &str) -> anyhow::Result<&'a Value> {
    ensure!(
        before["links"] == after["links"] && before["domain"] == after["domain"],
        "Input link or domain changed; result uncertain"
    );
    let before_rows = before["rows"]
        .as_array()
        .context("Missing processor rows")?;
    let after_rows = after["rows"].as_array().context("Missing processor rows")?;
    ensure!(
        before_rows.len() == after_rows.len()
            && before_rows
                .iter()
                .filter(|r| r["id"] != id)
                .all(|r| after_rows.contains(r)),
        "Input sibling changed; result uncertain"
    );
    let actual = after_rows
        .iter()
        .find(|r| r["id"] == id)
        .context("Input readback missing; result uncertain")?;
    Ok(&actual["value"])
}

/// The same number. A value that went to the mixer and back can differ in its
/// last digit.
fn reads(shown: &Value, desired: &ParamValue) -> bool {
    match (desired, shown.as_f64()) {
        (ParamValue::Float(wanted), Some(now)) => {
            (now - f64::from(*wanted)).abs() <= 1e-6 * f64::from(wanted.abs()).max(10.0)
        }
        _ => *shown == value(desired),
    }
}

/// The lowest threshold in dB. The highest one is 0.
fn lowest_threshold(param: &str) -> Option<f32> {
    match param {
        "gate_thr" => Some(-80.0),
        "comp_thr" => Some(-60.0),
        _ => None,
    }
}

/// How many equal steps a threshold has.
pub fn threshold_steps(param: &str) -> Option<u16> {
    let lowest = lowest_threshold(param)?;
    let step = codec::linf_step(lowest, 0.0)?;
    let values = codec::linf_wire_steps(lowest, 0.0, step)?;
    u16::try_from(values - 1).ok()
}

/// Whether the mixer shows this threshold, in its own steps.
pub fn threshold_agrees(param: &str, read: &ParamValue, written: &ParamValue) -> Option<bool> {
    let kind = WireKind::Linf(lowest_threshold(param)?, 0.0);
    Some(readback_agrees(written, read, &kind))
}

impl X32Driver {
    /// Static processor-plane applicability, independent of live hydration.
    pub fn guarded_processor_applicable(&self, strip: StripId, processor: &str) -> bool {
        fields(strip, processor).is_ok()
    }

    async fn processor_snapshot(
        &self,
        session: &Arc<OscSession>,
        generation: u64,
        strip: StripId,
        processor: &str,
        linked: bool,
    ) -> anyhow::Result<Value> {
        let ids = fields(strip, processor)?;
        let link = if crate::stereo_link::STEREO_PAIRS
            .iter()
            .any(|pair| pair.contains(&strip.0))
        {
            let mapping = crate::stereo_link::link_mapping(strip)?;
            let (value, revision) = read(session, generation, &mapping).await?;
            ensure!(
                value == ParamValue::Bool(linked),
                "Stereo link changed. Review again."
            );
            Some((mapping, revision))
        } else {
            None
        };
        let settings = ids
            .iter()
            .map(|id| mapping(strip, id))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let paths: Vec<_> = settings.iter().map(|m| m.path.as_str()).collect();
        let replies = session.query_all(&paths, QUERY_TIMEOUT).await?;
        let mut rows = Vec::with_capacity(ids.len());
        for ((id, m), (_, reply)) in ids.iter().zip(&settings).zip(&replies) {
            let observed = m.decode(reply)?;
            let revision = observe(generation, reply)?;
            rows.push(json!({"id":id,"value":value(&observed),"revision":revision,"native":m.path,"encoding":format!("{:?}",m.kind)}));
        }
        if let Some((mapping, revision)) = &link {
            let (after, after_revision) = read(session, generation, mapping).await?;
            ensure!(
                after == ParamValue::Bool(linked) && after_revision == *revision,
                "Stereo link changed during processor capture"
            );
        }
        self.ensure_current(session)?;
        {
            let observed = OBSERVED
                .lock()
                .map_err(|_| anyhow::anyhow!("Processor observations unavailable"))?;
            for row in &rows {
                let path = row["native"].as_str().context("Invalid processor path")?;
                let revision = row["revision"]
                    .as_u64()
                    .context("Invalid processor revision")?;
                ensure!(
                    unchanged(&observed, generation, path, revision),
                    "Input processor changed during capture"
                );
            }
            if let Some((mapping, revision)) = &link {
                ensure!(
                    unchanged(&observed, generation, &mapping.path, *revision),
                    "Stereo link changed during processor capture"
                );
            }
        }
        let links = link
            .map(|(mapping, revision)| {
                vec![json!({"value":linked,"revision":revision,"native":mapping.path})]
            })
            .unwrap_or_default();
        let link_mode = if links.is_empty() {
            "non_linkable"
        } else if linked {
            "linked"
        } else {
            "unlinked"
        };
        Ok(
            json!({"provider":"x32","generation":generation,"ch":strip.0,"processor":processor,"domain":segmented_domain_with(processor, &ids, presentation::defs())?,"rows":rows,"links":links,"link_mode":link_mode}),
        )
    }

    /// Whether nothing told of a change since this block was read. Sends nothing.
    pub fn processor_unchanged(&self, reviewed: &Value) -> anyhow::Result<()> {
        let generation = crate::routing::generation_for_session(&self.session()?)?;
        ensure!(
            reviewed["generation"].as_u64() == Some(generation),
            "Connection changed. Review again."
        );
        snapshot_still_observed(reviewed, generation)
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
        let session = self.session()?;
        let generation = crate::routing::generation_for_session(&session)?;
        // A capture alone takes no turn, so that no fader waits for its many
        // answers. A change meanwhile shows in it.
        let _lane = if write.is_some() {
            Some(self.writes.write().await)
        } else {
            None
        };
        self.ensure_current(&session)?;
        check()?;
        let before = self
            .processor_snapshot(&session, generation, strip, processor, false)
            .await?;
        // The first capture of a control is made twice. A later one has to
        // agree with the one that came before.
        if let Some(expected) = expected {
            ensure!(
                openfader_core::input_processors::same_capture(expected, &before),
                "Input processor changed; refresh before dispatch"
            );
        } else {
            ensure!(
                self.processor_snapshot(&session, generation, strip, processor, false)
                    .await?
                    == before,
                "Input processor changed during capture"
            );
        }
        check()?;
        let Some((id, desired)) = write else {
            return Ok(before);
        };
        ensure!(
            expected.is_some()
                && writable(processor, id)
                && fields(strip, processor)?.contains(&id),
            "Input setting cannot be recalled"
        );
        let m = mapping(strip, id)?;
        let arg = m.encode(desired.clone())?;
        self.ensure_current(&session)?;
        check()?;
        snapshot_still_observed(&before, generation)?;
        admit()?;
        session
            .send(&m.path, vec![arg])
            .await
            .map_err(|e| anyhow::anyhow!("Input write attempted: {e}; result uncertain"))?;
        let capture = || async {
            self.processor_snapshot(&session, generation, strip, processor, false)
                .await
                .map_err(|e| anyhow::anyhow!("Input write attempted: {e}; result uncertain"))
        };
        let mut after = capture().await?;
        let moves = |row: &Value| row["id"] == id && !reads(&row["value"], &desired);
        if after == before
            && before["rows"]
                .as_array()
                .is_some_and(|r| r.iter().any(moves))
        {
            // The answers can be faster than the change.
            tokio::time::sleep(SETTLE).await;
            after = capture().await?;
        }
        self.ensure_current(&session)
            .map_err(|e| anyhow::anyhow!("{e}; result uncertain"))?;
        check().map_err(|e| anyhow::anyhow!("{e}; result uncertain"))?;
        ensure!(
            reads(only_changed(&before, &after, id)?, &desired),
            "Input readback differs; result uncertain"
        );
        snapshot_still_observed(&after, generation)
            .map_err(|error| anyhow::anyhow!("{error}; result uncertain"))?;
        Ok(after)
    }
}
