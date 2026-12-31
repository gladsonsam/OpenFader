//! DL32S output patching, desk-verified.
//! DLF32 descriptor rows: type5 PID5214..5257.
//! Sources are those explicit descriptor rows, NOT the 0..17000 envelope.
//! NONE is a named enum but absent from these compiled selection lists: no
//! clear is advertised. USB omits generator/monitor; neither list has Dante.
//! Static intent only: firmware semantics and USB taps await owner live proof.
use crate::Dl32sDriver;
use openfader_core::routing::{OutputPlane, RouteState};
use openfader_transport::mackie::{
    MackieSession, MackieValueCache, REQUEST_TIMEOUT, VALUE_TYPE_PARAM,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
};

pub const USB_SEND_COUNT: u16 = 32;

/// Labels derived from reported selectors, independent of soundcheck eligibility.
/// This describes the desk's patch; it does not certify its physical audio tap.
pub struct RecorderCaptureMapping {
    pub source_labels: Vec<String>,
    pub capture_sources: Vec<String>,
    pub strip_ids: Vec<Vec<u16>>,
    /// Channel gains behind each source and before the dynamics, where known.
    pub gains: Vec<Option<Vec<&'static str>>>,
}

pub fn planes() -> Vec<OutputPlane> {
    [
        ("output/xlr", "XLR outputs", 10),
        ("output/headphone", "Headphones", 2),
        ("output/usb", "USB sends", 32),
    ]
    .into_iter()
    .map(|(key, label, count)| OutputPlane {
        key,
        label,
        count,
        clearable: false,
        sources: groups(key),
    })
    .collect()
}

fn groups(plane: &str) -> Vec<(&'static str, &'static str, usize)> {
    let mut groups = vec![
        ("Mic", "Mic Pre", 32),
        ("Input", "Input post processing", 32),
        ("Return", "Return post processing", 2),
        ("FxReturn", "FX return post processing", 8),
        ("MainPre", "Main pre fader", 2),
        ("Main", "Main", 2),
        ("Sub", "Subgroup", 6),
        ("Aux", "Aux", 8),
        ("FxSend", "FX send", 4),
    ];
    if plane != "output/usb" {
        groups.extend([
            ("Osc", "Oscillator", 1),
            ("Monitor", "Monitor", 2),
            ("USB", "USB return", 32),
        ]);
    }
    groups
}

fn source_base(group: &str) -> Option<u32> {
    Some(match group {
        "Mic" => 1000,
        "USB" => 2000,
        "Input" => 4000,
        "Return" => 5000,
        "FxSend" => 6000,
        "FxReturn" => 7000,
        "MainPre" => 9000,
        "Main" => 10000,
        "Monitor" => 11000,
        "Sub" => 12000,
        "Aux" => 13000,
        "Osc" => 17000,
        _ => return None,
    })
}

fn address(id: &str) -> anyhow::Result<(u32, &str)> {
    let (plane, slot) = id
        .rsplit_once('/')
        .ok_or_else(|| anyhow::anyhow!("Unknown output"))?;
    let slot: u16 = slot.parse()?;
    let (start, count) = match plane {
        "output/xlr" => (5214, 10),
        "output/headphone" => (5224, 2),
        "output/usb" => (5226, 32),
        _ => anyhow::bail!("Unknown output plane"),
    };
    anyhow::ensure!(
        slot > 0 && slot <= count && id == format!("{plane}/{slot:02}"),
        "Unknown output slot"
    );
    Ok((start + u32::from(slot - 1), plane))
}

pub(crate) fn usb_send_address(slot: u32) -> anyhow::Result<u32> {
    Ok(address(&format!("output/usb/{slot:02}"))?.0)
}

fn raw_source(plane: &str, source: &str) -> anyhow::Result<u32> {
    let (group, index) = source
        .split_once(' ')
        .ok_or_else(|| anyhow::anyhow!("Unknown source"))?;
    let index: usize = index.parse()?;
    anyhow::ensure!(
        groups(plane)
            .iter()
            .any(|(g, _, n)| *g == group && index > 0 && index <= *n),
        "Source is not advertised for this output"
    );
    Ok(source_base(group).expect("listed source") + index as u32 - 1)
}

fn label(plane: &str, raw: u32) -> Option<String> {
    // Display NONE if independently observed, without licensing a clear write.
    if raw == 0 {
        return Some("-".into());
    }
    groups(plane).into_iter().find_map(|(group, _, count)| {
        let base = source_base(group)?;
        (raw >= base && raw < base + count as u32).then(|| format!("{group} {}", raw - base + 1))
    })
}

#[derive(Debug, Default)]
pub(super) struct OutputRoutes {
    cache: Option<MackieValueCache>,
    // Local reservations/readbacks invalidate guards even for no-op writes.
    revisions: BTreeMap<u32, u64>,
    pending: BTreeSet<u32>,
}
impl OutputRoutes {
    pub(super) fn seed(&mut self, session: &MackieSession) {
        self.cache = Some(session.value_cache());
        self.revisions.clear();
        self.pending.clear();
    }
    pub(super) fn ingest(&mut self, start: u32, raws: &[u32]) {
        for i in 0..raws.len() {
            let pid = start + i as u32;
            if self.pending.remove(&pid) {
                let revision = self.revisions.entry(pid).or_default();
                *revision = revision.wrapping_add(1);
            }
        }
    }
    fn observed(&self, pid: u32) -> Option<(u32, u64, u64)> {
        self.cache.as_ref()?.verified(pid)
    }
    fn revision(&self, pid: u32, wire_revision: u64) -> u64 {
        wire_revision.wrapping_add(self.revisions.get(&pid).copied().unwrap_or_default())
    }
}

impl Dl32sDriver {
    pub async fn recorder_capture_mapping(&self) -> anyhow::Result<RecorderCaptureMapping> {
        let snapshot = self
            .fresh_routing_snapshot(std::time::Duration::from_millis(800))
            .await?;
        let values: BTreeMap<_, _> = snapshot
            .second_pass
            .iter()
            .map(|r| (r.pid, r.value))
            .collect();
        let mut source_labels = Vec::new();
        let mut capture_sources = Vec::new();
        let mut strip_ids = Vec::new();
        let mut gains = Vec::new();
        for slot in 1..=u32::from(USB_SEND_COUNT) {
            let raw = values[&usb_send_address(slot)?];
            let source = label("output/usb", raw)
                .ok_or_else(|| anyhow::anyhow!("USB send {slot}: unknown source selector {raw}"))?;
            let ids = match raw {
                1000..=1031 => {
                    let mut ids = Vec::new();
                    for channel in 1..=crate::addrs::INPUT_COUNT {
                        let table = crate::addrs::dl32s_inputs();
                        let selected = values[&table.address(channel, "source_select")?];
                        let leaf = match selected {
                            1 => "source_a",
                            0 => "source_b",
                            _ => anyhow::bail!(
                                "Input {channel}: unknown source selection {selected}"
                            ),
                        };
                        let mut live = values[&table.address(channel, leaf)?];
                        if selected == 0 && (2000..=2031).contains(&live) {
                            // It hears its own input by way of the computer.
                            live = values[&table.address(channel, "source_a")?];
                        }
                        if live == raw {
                            ids.push((channel - 1) as u16);
                        }
                    }
                    ids
                }
                4000..=4031 => vec![(raw - 4000) as u16],
                5000..=5001 => vec![(raw - 5000 + 32) as u16],
                _ => Vec::new(),
            };
            capture_sources.push(format!("dl32s/usb-send/source/{raw}"));
            source_labels.push(source);
            strip_ids.push(ids);
            // Only the mic preamps are known to be sent before the trim.
            gains.push((1000..=1031).contains(&raw).then(|| vec!["trim"]));
        }
        anyhow::ensure!(
            self.generation.load(Ordering::Acquire) == snapshot.generation,
            "Mixer connection changed while reading recorder names"
        );
        Ok(RecorderCaptureMapping {
            source_labels,
            capture_sources,
            strip_ids,
            gains,
        })
    }

    pub fn output_route(&self, id: &str) -> anyhow::Result<RouteState> {
        let (pid, plane) = address(id)?;
        let generation = self.generation.load(Ordering::Acquire);
        let native = self.native_at(
            generation,
            "Output cache unavailable",
            "Output session unavailable",
        )?;
        anyhow::ensure!(
            !native.output_routes.pending.contains(&pid),
            "Output write awaits independent readback"
        );
        let (raw, wire_revision, _) = native
            .output_routes
            .observed(pid)
            .ok_or_else(|| anyhow::anyhow!("Waiting for independent output readback"))?;
        Ok(RouteState {
            source: label(plane, raw)
                .ok_or_else(|| anyhow::anyhow!("Unresolved output source {raw}"))?,
            revision: native.output_routes.revision(pid, wire_revision),
            generation,
        })
    }

    pub async fn set_output_route(
        &self,
        id: &str,
        source: &str,
        expected: &RouteState,
    ) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, &|| true)
            .await
    }

    /// Recheck engine authority and received route evidence at socket dispatch.
    pub async fn set_output_route_guarded(
        &self,
        id: &str,
        source: &str,
        expected: &RouteState,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        let (pid, plane) = address(id)?;
        let raw = raw_source(plane, source)?;
        anyhow::ensure!(
            label(plane, raw).as_deref() == Some(source),
            "Output source must use its canonical identity"
        );
        let _lane = self.output_write.lock().await;
        let guard = self.session().await?;
        let session = &*guard;
        anyhow::ensure!(context(), "Output engine session or policy changed");
        anyhow::ensure!(
            session.is_alive() && &self.output_route(id)? == expected,
            "Output source/revision/session changed"
        );
        anyhow::ensure!(
            self.generation.load(Ordering::Acquire) == expected.generation
                && session
                    .cached_verified(pid)
                    .and_then(|raw| label(plane, raw))
                    .as_ref()
                    == Some(&expected.source),
            "Output native source/session changed before write"
        );
        // Reserve a revision and hide the row BEFORE writing. ACK never creates
        // confirmed state. A subsequent push must release the reservation.
        anyhow::ensure!(context(), "Output engine session or policy changed");
        let (observed, reservation) = {
            let mut native = self
                .native
                .lock()
                .map_err(|_| anyhow::anyhow!("Output cache unavailable"))?;
            // Engine authority is checked outside this mutex and repeated
            // outside it again in the final socket authorization callback.
            anyhow::ensure!(
                session.is_alive()
                    && native.generation == expected.generation
                    && !native.output_routes.pending.contains(&pid),
                "Output changed before write"
            );
            let observed = native
                .output_routes
                .observed(pid)
                .ok_or_else(|| anyhow::anyhow!("Waiting for independent output readback"))?;
            anyhow::ensure!(
                native.output_routes.revision(pid, observed.1) == expected.revision
                    && label(plane, observed.0).as_ref() == Some(&expected.source),
                "Output changed before write"
            );
            let revision = native.output_routes.revisions.entry(pid).or_default();
            *revision = revision.wrapping_add(1);
            let reservation = *revision;
            native.output_routes.pending.insert(pid);
            (observed, reservation)
        };
        // No native/output/session lock acquisition here: the caller already
        // owns the session and output lanes. Transport evidence is updated by
        // RX before native ingest, so even blocked-ingest A→B→A is rejected.
        let cache = session.value_cache();
        let rejected = AtomicBool::new(false);
        let unconfirmed = self.unconfirmed(VALUE_TYPE_PARAM, vec![pid]);
        let authorize = || {
            let allowed = context()
                && session.is_alive()
                && self.generation.load(Ordering::Acquire) == expected.generation
                && cache
                    .verified(pid)
                    .is_some_and(|v| v.0 == observed.0 && v.1 == observed.1);
            if !allowed {
                rejected.store(true, Ordering::Release);
            }
            allowed
        };
        if let Err(error) = session
            .write_int_guarded(pid, raw, VALUE_TYPE_PARAM, &authorize)
            .await
        {
            if rejected.load(Ordering::Acquire) {
                // Only callback rejection proves no bytes left the socket.
                // Keep the advanced revision, but release this reservation so
                // readers need no subsequent push to recover. Ingest or a new
                // generation/reservation must never be undone by this cleanup.
                if let Ok(mut native) = self.native.lock() {
                    if self.generation.load(Ordering::Acquire) == expected.generation
                        && native.generation == expected.generation
                        && native.output_routes.revisions.get(&pid) == Some(&reservation)
                    {
                        native.output_routes.pending.remove(&pid);
                    }
                }
                anyhow::bail!("Output not sent; dispatch authorization rejected: {error}");
            }
            anyhow::bail!("Output write not confirmed; result uncertain: {error}");
        }
        crate::native_refresh::parameters(session, &[pid])
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "Output accepted but readback request failed; result uncertain: {e}"
                )
            })?;
        drop(guard);
        let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
        loop {
            anyhow::ensure!(
                self.generation.load(Ordering::Acquire) == expected.generation,
                "Output session changed; result uncertain"
            );
            // Transport provenance is independent of ACK: verified
            // withholds pending own writes even when their numeric value agrees.
            let session_guard = self.session().await?;
            if let Some(evidence) = cache.verified(pid) {
                anyhow::ensure!(
                    evidence.0 == raw
                        && evidence.1 == observed.1.wrapping_add(u64::from(raw != observed.0))
                        && evidence.2 != observed.2,
                    "Output readback differs; result uncertain"
                );
                if let Ok(state) = self.output_route(id) {
                    anyhow::ensure!(
                        state.generation == expected.generation
                            && state.source == source
                            && state.revision
                                == expected
                                    .revision
                                    .wrapping_add(2)
                                    .wrapping_add(u64::from(raw != observed.0)),
                        "Output changed during readback; result uncertain"
                    );
                    unconfirmed.confirmed();
                    return Ok(());
                }
            }
            drop(session_guard);
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "Output accepted without independent readback; result uncertain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}
