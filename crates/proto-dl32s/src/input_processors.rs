//! Guard existing input mappings with transport-observed revisions/fresh pushes.
//! Local serialization and observed-state checks are not atomic desk CAS.
use crate::{addrs::ChannelBlock, input::alias_target, Dl32sDriver, DL32S_CAPABILITIES};
use openfader_core::{
    input_processors::{member, segmented_domain, writable},
    ParamValue, StripId,
};
use openfader_transport::mackie::{
    MackieSession, REQUEST_TIMEOUT, VALUE_TYPE_MUTE_GROUP, VALUE_TYPE_PARAM,
};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

#[derive(Clone)]
pub(super) struct Refresh {
    generation: u64,
    tx: std::sync::Arc<tokio::sync::watch::Sender<()>>,
    pending: std::sync::Arc<std::sync::Mutex<Words>>,
}

/// Reads the words of a write again unless it was confirmed, also when the
/// write was cancelled. Otherwise one lost answer leaves its control unknown
/// until somebody else changes the same setting.
pub(super) struct Unconfirmed<'a> {
    driver: &'a Dl32sDriver,
    bank: u8,
    addresses: Vec<u32>,
}

impl Unconfirmed<'_> {
    pub(super) fn confirmed(mut self) {
        self.addresses.clear();
    }
}

impl Drop for Unconfirmed<'_> {
    fn drop(&mut self) {
        if !self.addresses.is_empty() {
            self.driver
                .schedule_readback(self.bank, std::mem::take(&mut self.addresses));
        }
    }
}

/// Value bank and address of each word to read.
#[derive(Default)]
struct Words {
    written: std::collections::BTreeSet<(u8, u32)>,
    /// From a push that was refused. Read only while still unconfirmed.
    refused: std::collections::BTreeSet<(u8, u32)>,
}

impl Refresh {
    /// Read the words of a refused push, once the mixer pauses.
    pub(super) fn repair(&self, bank: u8, start: u32, count: u32) {
        let limit = match bank {
            VALUE_TYPE_PARAM => crate::native_refresh::PARAMETER_COUNT,
            VALUE_TYPE_MUTE_GROUP => crate::native_refresh::GLOBAL_COUNT,
            _ => return,
        };
        self.pending.lock().unwrap().refused.extend(
            (start..start.saturating_add(count))
                .filter(|address| (1..=limit).contains(address))
                .map(|address| (bank, address)),
        );
        self.tx.send_replace(());
    }

    /// Read every value again, after a snapshot recall changed the mix.
    pub(super) fn everything(&self) {
        use crate::native_refresh::{GLOBAL_COUNT, PARAMETER_COUNT};
        self.pending.lock().unwrap().written.extend(
            (1..=PARAMETER_COUNT)
                .map(|address| (VALUE_TYPE_PARAM, address))
                .chain((1..=GLOBAL_COUNT).map(|address| (VALUE_TYPE_MUTE_GROUP, address))),
        );
        self.tx.send_replace(());
    }
}

/// Words read before the locks are released, so that a complete read does not
/// hold up a fader.
const READ_AT_ONCE: usize = 512;

fn processor_ids(table: &ChannelBlock, processor: &str) -> Vec<&'static str> {
    DL32S_CAPABILITIES
        .iter()
        .copied()
        .filter(|id| member(processor, id) && crate::strips::supports(table, id))
        .collect()
}

/// Field words, then both native stereo words: left link state and right
/// direction.
fn native_addresses(table: &ChannelBlock, channel: u32, ids: &[&str]) -> anyhow::Result<Vec<u32>> {
    let mut addresses = ids
        .iter()
        .map(|id| table.address(channel, alias_target(id).unwrap_or(id)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    if table.field("stereo_link").is_ok() {
        let left = channel - (channel - 1) % 2;
        addresses.extend([
            table.address(left, "stereo_link")?,
            table.address(left + 1, "stereo_link")?,
        ]);
    }
    Ok(addresses)
}

fn processor_addresses(strip: StripId, processor: &str) -> anyhow::Result<Vec<u32>> {
    let (table, channel) = crate::strips::resolve(strip)?;
    native_addresses(table, channel, &processor_ids(table, processor))
}

/// One setting on the strip and on the strip it can be linked to.
fn pair_addresses(strip: StripId, native: &str) -> anyhow::Result<Vec<u32>> {
    let (table, channel) = crate::strips::resolve(strip)?;
    if table.field("stereo_link").is_err() {
        return Ok(vec![table.address(channel, native)?]);
    }
    let left = channel - (channel - 1) % 2;
    [left, left + 1]
        .into_iter()
        .map(|member| table.address(member, native))
        .collect()
}

fn capture(
    session: &MackieSession,
    ch: u16,
    processor: &str,
    generation: u64,
) -> anyhow::Result<(Value, Vec<u64>)> {
    anyhow::ensure!(
        ["eq", "gate", "compressor", "channel_processing"].contains(&processor),
        "Unknown input processor"
    );
    let (table, channel) = crate::strips::resolve(StripId(ch))?;
    let ids = processor_ids(table, processor);
    anyhow::ensure!(!ids.is_empty(), "Input processor unavailable");
    let addresses = native_addresses(table, channel, &ids)?;
    let observed = session.verified_value_snapshot(&addresses).ok_or_else(|| {
        anyhow::anyhow!("Waiting for complete verified input processor and stereo link readback")
    })?;
    if addresses.len() > ids.len() {
        anyhow::ensure!(
            observed[ids.len()].0 == 0 && observed[ids.len() + 1].0 == 0,
            "Input presets require verified unlinked channels and known link direction"
        );
    }
    let rows = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let native = alias_target(id).unwrap_or(id);
            let field = table.field(native)?;
            let (raw, revision, _) = observed[i];
            let v = if field.encoding.is_float() {
                let value = f32::from_bits(raw);
                anyhow::ensure!(value.is_finite(), "{id}: the mixer reports no number");
                json!(value)
            } else if field.encoding == crate::addrs::Encoding::Bool {
                json!(raw != 0)
            } else {
                json!(raw)
            };
            Ok(json!({"id":id,"value":v,"revision":revision,"raw":raw,
            "native":native,"encoding":format!("{:?}",field.encoding),"limits":field.limits}))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let links = observed[ids.len()..]
        .iter()
        .map(|(raw, revision, _)| json!({"raw":raw,"revision":revision}))
        .collect::<Vec<_>>();
    Ok((
        json!({"provider":"dl32s","generation":generation,"ch":ch,"processor":processor,"domain":segmented_domain(processor, &ids),"rows":rows,"links":links}),
        observed.iter().map(|r| r.2).collect(),
    ))
}
impl Dl32sDriver {
    pub(crate) async fn guarded_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<Value> {
        let (table, channel) = crate::strips::resolve(strip)?;
        let generation = self.generation.load(Ordering::Acquire);
        let _write = self.output_write.lock().await;
        let session_guard = self.session().await?;
        let session = &*session_guard;
        let connected = || -> anyhow::Result<()> {
            anyhow::ensure!(
                session.is_alive() && generation == self.generation.load(Ordering::Acquire),
                "Input connection changed; result uncertain"
            );
            Ok(())
        };
        connected()?;
        check()?;
        let (before, _) = capture(session, strip.0, processor, generation)?;
        if let Some(expected) = expected {
            anyhow::ensure!(
                openfader_core::input_processors::same_capture(expected, &before),
                "Input processor changed; recall stopped before dispatch"
            );
        }
        let Some((id, pv)) = write else {
            return Ok(before);
        };
        anyhow::ensure!(
            expected.is_some() && writable(processor, id) && DL32S_CAPABILITIES.contains(&id),
            "Input setting cannot be recalled"
        );
        self.param_registry().validate(id, &pv)?;
        let native = alias_target(id).unwrap_or(id);
        let field = table.field(native)?;
        if matches!(id, "eq_mode" | "gate_mode" | "comp_mode" | "comp_knee") {
            anyhow::ensure!(
                matches!(pv,ParamValue::Float(v) if v == 0. || v == 1.),
                "Input native mode must be 0 or 1"
            );
        }
        if let Some(band) = id.strip_prefix("eq").and_then(|s| s.strip_suffix("_q")) {
            let shape = format!("eq{band}_type");
            anyhow::ensure!(
                before["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["id"] == shape && r["value"] == json!(2)),
                "Inactive DL32S Q is not recalled"
            );
        }
        // Same address table, alias map, encoding, and limits as set_field.
        let raw = match (&pv, field.encoding) {
            (ParamValue::Bool(v), crate::addrs::Encoding::Bool) => u32::from(*v),
            (ParamValue::Float(v), enc) if v.is_finite() => {
                if let Some((lo, hi)) = field.limits {
                    anyhow::ensure!((lo..=hi).contains(v), "Input value outside native limits");
                }
                if enc.is_float() {
                    v.to_bits()
                } else {
                    anyhow::ensure!(v.fract() == 0. && *v >= 0., "Invalid native enum");
                    *v as u32
                }
            }
            _ => anyhow::bail!("Invalid input value type"),
        };
        // Final complete transport capture immediately before dispatch.
        connected()?;
        check()?;
        anyhow::ensure!(
            capture(session, strip.0, processor, generation)?.0 == before,
            "Input processor changed before dispatch"
        );
        let address = table.address(channel, native)?;
        let unconfirmed =
            self.unconfirmed(VALUE_TYPE_PARAM, processor_addresses(strip, processor)?);
        session.write_int(address, raw, VALUE_TYPE_PARAM).await?;
        // Accepted is not verified. Baseline the receipt counter after ACK;
        // only a subsequent independent push may complete this command.
        let sequence = session.observed_value_sequence(address).unwrap_or(0);
        crate::native_refresh::parameters(session, &processor_addresses(strip, processor)?)
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "Input write accepted; readback request failed: {e}; result uncertain"
                )
            })?;
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        let old_rows = before["rows"].as_array().expect("snapshot rows");
        let old = old_rows
            .iter()
            .find(|r| r["id"] == id)
            .expect("advertised field");
        let expected_revision =
            old["revision"].as_u64().unwrap() + u64::from(old["raw"] != json!(raw));
        loop {
            connected()?;
            let captured = capture(session, strip.0, processor, generation);
            if let Err(error) = &captured {
                anyhow::ensure!(
                    error.to_string().starts_with("Waiting for complete"),
                    "{error}; result uncertain"
                );
            }
            if let Ok((current, receipts)) = captured {
                let rows = current["rows"].as_array().expect("snapshot rows");
                anyhow::ensure!(
                    current["links"] == before["links"]
                        && current["domain"] == before["domain"]
                        && rows.len() == old_rows.len()
                        && old_rows
                            .iter()
                            .filter(|r| r["id"] != id)
                            .all(|r| rows.contains(r)),
                    "Input sibling or link changed during readback; result uncertain"
                );
                let index = rows
                    .iter()
                    .position(|r| r["id"] == id)
                    .expect("advertised field");
                let row = &rows[index];
                anyhow::ensure!(
                    row["revision"].as_u64().unwrap() <= expected_revision,
                    "Input changed again during readback; result uncertain"
                );
                if receipts[index] > sequence {
                    anyhow::ensure!(
                        row["raw"] == json!(raw) && row["revision"] == json!(expected_revision),
                        "Input write accepted but fresh mixer readback differs; result uncertain"
                    );
                    connected()?;
                    check()?;
                    unconfirmed.confirmed();
                    return Ok(current);
                }
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "Input write accepted without matching fresh mixer readback; result uncertain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

impl Dl32sDriver {
    /// One worker per live session, one read-only request after a quiet
    /// burst of edits. A continuous drag postpones the bulk read instead of flooding
    /// the desk. No-op writes also need proof: ACK never clears pending words.
    pub(super) fn start_input_refresh(&self, generation: u64) -> Refresh {
        let (tx, mut rx) = tokio::sync::watch::channel(());
        let pending = std::sync::Arc::new(std::sync::Mutex::new(Words::default()));
        let refresh = Refresh {
            generation,
            tx: std::sync::Arc::new(tx),
            pending: pending.clone(),
        };
        *self.input_refresh.lock().unwrap() = Some(refresh.clone());
        let sessions = std::sync::Arc::downgrade(&self.session);
        let gen = self.generation.clone();
        let writes = self.output_write.clone();
        tokio::spawn(async move {
            'edits: while rx.changed().await.is_ok() {
                loop {
                    tokio::select! {
                        changed = rx.changed() => {
                            if changed.is_err() { return; }
                        }
                        _ = tokio::time::sleep(std::time::Duration::from_millis(300)) => break,
                    }
                }
                loop {
                    // Same lane as manual/preamp and guarded processor writes.
                    // Check again after waiting for both locks: old-session work
                    // must never run on a replacement connection.
                    let _write = writes.lock().await;
                    let Some(sessions) = sessions.upgrade() else {
                        return;
                    };
                    let guard = sessions.lock().await;
                    if gen.load(Ordering::Acquire) != generation {
                        return;
                    }
                    if rx.has_changed().unwrap_or(true) {
                        continue 'edits;
                    }
                    let Some(session) = guard.as_ref().filter(|s| s.is_alive()) else {
                        return;
                    };
                    let words = {
                        let mut pending = pending.lock().unwrap();
                        let Words {
                            written: mut words,
                            refused,
                        } = std::mem::take(&mut *pending);
                        words.extend(refused.into_iter().filter(|(bank, address)| {
                            if *bank == VALUE_TYPE_PARAM {
                                session.cached_verified(*address).is_none()
                            } else {
                                session.cached_type2_verified(*address).is_none()
                            }
                        }));
                        if let Some(next) = words.iter().nth(READ_AT_ONCE).copied() {
                            pending.written = words.split_off(&next);
                        }
                        words
                    };
                    if words.is_empty() {
                        continue 'edits;
                    }
                    let bank = |wanted: u8| {
                        words
                            .iter()
                            .filter(|(bank, _)| *bank == wanted)
                            .map(|(_, address)| *address)
                            .collect::<Vec<_>>()
                    };
                    let read = async {
                        crate::native_refresh::parameters(session, &bank(VALUE_TYPE_PARAM)).await?;
                        crate::native_refresh::globals(session, &bank(VALUE_TYPE_MUTE_GROUP)).await
                    };
                    if let Err(error) = read.await {
                        // No write is repeated and no value is assumed. The words
                        // stay unconfirmed and are read with the next edit.
                        openfader_core::diagnostic!("dl32s: readback request failed (edits remain unverified): {error:#}");
                        pending.lock().unwrap().written.extend(words);
                        continue 'edits;
                    }
                }
            }
        });
        refresh
    }

    /// Read back a strip setting: with its whole processor, or else with the
    /// same setting of the strip it can be linked to.
    pub(super) fn schedule_input_refresh(&self, strip: StripId, native: &str) {
        let id = crate::input::canonical_for_table_key(native).unwrap_or(native);
        let processor = ["eq", "gate", "compressor"]
            .into_iter()
            .find(|p| member(p, id));
        let addresses = match processor {
            Some(processor) => processor_addresses(strip, processor),
            None => pair_addresses(strip, native),
        };
        if let Ok(addresses) = addresses {
            self.schedule_readback(VALUE_TYPE_PARAM, addresses);
        }
    }

    /// Hold this from before a write until its readback has arrived.
    pub(super) fn unconfirmed(&self, bank: u8, addresses: Vec<u32>) -> Unconfirmed<'_> {
        Unconfirmed {
            driver: self,
            bank,
            addresses,
        }
    }

    /// Ask for these words once the edits pause. The mixer never reports a
    /// change to the client that made it. Also after a write without an
    /// answer, which may have arrived.
    pub(super) fn schedule_readback(&self, bank: u8, addresses: impl IntoIterator<Item = u32>) {
        if let Some(refresh) = self.input_refresh.lock().unwrap().as_ref() {
            if refresh.generation == self.generation.load(Ordering::Acquire) {
                refresh
                    .pending
                    .lock()
                    .unwrap()
                    .written
                    .extend(addresses.into_iter().map(|address| (bank, address)));
                refresh.tx.send_replace(());
            }
        }
    }
}
