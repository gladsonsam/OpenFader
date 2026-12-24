//! Processor preset and channel clipboard guard. The desk has no
//! compare-and-set. Serialize local writers, keep the observed revision of
//! every field (including bypass and link witnesses) and read the whole
//! block back from the wire. A matching UDP write alone proves nothing.
mod group;
pub use group::GroupInput;
mod paired;
use super::*;
use openfader_core::{
    input_processors::{
        member, segmented_domain, value, writable, GuardedProcessorTargets, RecallCheck,
    },
    StripKind,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

struct Layout<'a> {
    strip: StripId,
    processor: &'a str,
    fields: Vec<(&'static str, String)>,
    groups: BTreeSet<String>,
    link: Option<String>,
    mode: Option<String>,
    identity: Vec<String>,
}

fn input_identity_paths(root: &str) -> [String; 4] {
    [
        "config/name",
        "config/insrc",
        "config/rtnsrc",
        "preamp/rtnsw",
    ]
    .map(|suffix| format!("{root}/{suffix}"))
}

pub(super) fn address(strip: StripId, root: &str, id: &str) -> anyhow::Result<String> {
    let ch = || addrs::channel_in(strip.0, addrs::INPUT_CHANNELS);
    match id {
        "hpf_on" => Ok(input::preamp_hpf_on(ch()?)),
        "hpf_freq" => Ok(input::preamp_hpf(ch()?)),
        "eq_on" => Ok(eq::eq_on_r(root)),
        id if id.starts_with("eq") => {
            let (band, leaf) = eq_leaf(id)?;
            match leaf {
                "gain" => eq::eq_gain_r(root, band),
                "freq" => eq::eq_freq_r(root, band),
                "q" => eq::eq_q_r(root, band),
                "type" => eq::eq_type_r(root, band),
                _ => anyhow::bail!("Unknown EQ parameter"),
            }
        }
        _ => sync_decode::address(strip.0, id)
            .ok_or_else(|| anyhow::anyhow!("Missing processor address for {id}")),
    }
}

impl<'a> Layout<'a> {
    fn new(
        driver: &XAirDriver,
        strip: StripId,
        processor: &'a str,
        paired: bool,
    ) -> anyhow::Result<Self> {
        let (kind, root) = strip_root(strip.0)?;
        anyhow::ensure!(
            processor != "channel_processing" || matches!(kind, StripKind::In | StripKind::Ret),
            "Whole-channel processing requires an input or return"
        );
        let fields = XAIR_CAPABILITIES
            .iter()
            .copied()
            .filter(|id| member(processor, id) && check_scope(id, kind, strip.0, true).is_ok())
            .map(|id| Ok((id, address(strip, &root, id)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        anyhow::ensure!(!fields.is_empty(), "Processor unavailable for this strip");
        let mut groups: BTreeSet<_> = fields
            .iter()
            .map(|(_, path)| path.rsplit_once('/').unwrap().0.to_owned())
            .collect();
        // A pair already samples both identities under its common guard.
        // An unlinked channel must also stop if the reviewed source changes.
        let identity = if !paired && processor == "channel_processing" && kind == StripKind::In {
            groups.extend([format!("{root}/config"), format!("{root}/preamp")]);
            input_identity_paths(&root).to_vec()
        } else {
            Vec::new()
        };
        let link = match kind {
            StripKind::In => Some(assignments::channel_link_address(strip)?.1),
            StripKind::Bus => {
                let (_, first) = driver
                    .bus_pair(strip)?
                    .ok_or_else(|| anyhow::anyhow!("Missing bus pair"))?;
                Some(format!("/config/buslink/{first}-{}", first + 1))
            }
            _ => None,
        };
        let mode = (processor == "eq" && matches!(kind, StripKind::Bus | StripKind::Main))
            .then(|| format!("{root}/eq/mode"));
        Ok(Self {
            strip,
            processor,
            fields,
            groups,
            link,
            mode,
            identity,
        })
    }

    fn paths(&self) -> impl Iterator<Item = &String> {
        self.fields
            .iter()
            .map(|(_, path)| path)
            .chain(&self.link)
            .chain(&self.mode)
            .chain(&self.identity)
    }
}

impl XAirDriver {
    /// Strips whose complete block can be captured and recalled.
    pub fn guarded_processor_targets(&self) -> Vec<GuardedProcessorTargets> {
        let topology = self.topology();
        ["eq", "gate", "compressor", "channel_processing"]
            .into_iter()
            .map(|processor| GuardedProcessorTargets {
                processor: processor.into(),
                strip_keys: (0..XAIR_STRIPS)
                    .filter(|&strip| {
                        Layout::new(self, StripId(strip as u16), processor, false).is_ok()
                    })
                    .filter_map(|strip| openfader_core::strip_key_for_index(&topology, strip))
                    .collect(),
            })
            .collect()
    }
}

// Watch only native paths requested by a registered layout. The receiver is
// ordered before the session resolves each query. Draining it at the final
// socket check also catches a peer changing a field and putting it back.
#[derive(Default)]
struct Cell {
    raw: Option<OscType>,
    revision: u64,
}
impl Cell {
    fn observe(&mut self, next: Option<&OscType>) {
        if self.raw.as_ref() != next {
            self.revision += 1;
            self.raw = next.cloned();
        }
    }
}

pub(super) struct History {
    generation: u64,
    losses: u64,
    rx: broadcast::Receiver<(Instant, OscMessage)>,
    paths: BTreeMap<String, Cell>,
    groups: BTreeSet<String>,
    strict_groups: BTreeSet<String>,
}

fn expanded(msg: &OscMessage) -> Vec<OscMessage> {
    let mut leaves = sync_decode::expand(msg);
    if msg.addr.ends_with("/eq") && msg.args.len() == 2 {
        leaves.push(OscMessage {
            addr: format!("{}/mode", msg.addr),
            args: vec![msg.args[1].clone()],
        });
    }
    leaves
}

impl History {
    fn new(session: &OscSession, generation: u64) -> Self {
        Self {
            generation,
            losses: 0,
            rx: session.subscribe_received_updates(),
            paths: BTreeMap::new(),
            groups: BTreeSet::new(),
            strict_groups: BTreeSet::new(),
        }
    }

    fn invalidate(&mut self, path: &str) {
        for (key, cell) in &mut self.paths {
            if key == path || key.strip_prefix(path).is_some_and(|s| s.starts_with('/')) {
                cell.observe(None);
            }
        }
    }

    /// The ordered receiver also sees meters. Consume it between operator
    /// commands, otherwise an idle preview loses its history within seconds.
    /// A real receiver overrun must still invalidate every older capture.
    pub(super) fn maintain(&mut self, generation: u64) {
        if self.generation == generation && self.drain().is_err() {
            self.lost_updates();
        }
    }

    fn lost_updates(&mut self) {
        self.losses += 1;
        for cell in self.paths.values_mut() {
            cell.observe(None);
        }
    }

    fn drain(&mut self) -> anyhow::Result<()> {
        loop {
            let msg = match self.rx.try_recv() {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(broadcast::error::TryRecvError::Closed) => anyhow::bail!("Mixer disconnected"),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.lost_updates();
                    continue;
                }
            };
            if super::meter_banks::address(&msg).starts_with("meters/") {
                continue;
            }
            if let Some(cell) = self.paths.get_mut(&msg.addr) {
                cell.observe(match msg.args.as_slice() {
                    [arg] => Some(arg),
                    _ => None,
                });
            } else if self.groups.contains(&msg.addr) {
                let strict = self.strict_groups.contains(&msg.addr);
                if strict && !paired::valid_group(&msg) {
                    self.invalidate(&msg.addr);
                    continue;
                }
                let leaves = if strict {
                    paired::leaves(&msg)
                } else {
                    expanded(&msg)
                };
                for leaf in leaves {
                    if let Some(cell) = self.paths.get_mut(&leaf.addr) {
                        cell.observe(leaf.args.first());
                    }
                }
            } else if msg.addr == "/node" {
                if let Some(OscType::String(text)) = msg.args.first() {
                    for line in text.lines().take(256) {
                        if let Some(path) = line.split_whitespace().next() {
                            self.invalidate(path);
                        }
                    }
                }
            } else if let Some(flags) = assignments::channel_links(&msg) {
                for (pair, linked) in flags.into_iter().enumerate() {
                    let (_, path) = assignments::channel_link_address(StripId((pair * 2) as u16))?;
                    if let Some(cell) = self.paths.get_mut(&path) {
                        cell.observe(Some(&OscType::Int(i32::from(linked))));
                    }
                }
            } else if let ("/config/buslink", [a, b, c]) = (msg.addr.as_str(), msg.args.as_slice())
            {
                // Read in the background too, so equal states must not count
                // as a change.
                for (pair, state) in ["1-2", "3-4", "5-6"].into_iter().zip([a, b, c]) {
                    if let Some(cell) = self.paths.get_mut(&format!("/config/buslink/{pair}")) {
                        cell.observe(Some(state).filter(|s| matches!(s, OscType::Int(0..=1))));
                    }
                }
            } else if matches!(msg.addr.as_str(), "/config/chlink" | "/config/buslink") {
                self.invalidate(&msg.addr);
            }
        }
    }
}

type Stamp = (u64, Vec<u64>);
struct Capture {
    active_input: Option<preamp::ActiveSource>,
    snapshot: Value,
    stamp: Stamp,
    values: Vec<ParamValue>,
}

// Dispatch succeeded. A subsequent timeout or conflicting observation
// cannot tell the operator whether this particular setting took effect.
fn unconfirmed(field: &str, reason: anyhow::Error) -> anyhow::Error {
    let label = openfader_core::params::find(field).map_or(field, |d| d.label);
    anyhow::anyhow!("Unconfirmed {label}. {reason}")
}

impl XAirDriver {
    fn processor_stamp(
        &self,
        generation: u64,
        layout: &Layout<'_>,
        fresh: Option<&BTreeMap<String, OscMessage>>,
    ) -> anyhow::Result<Stamp> {
        let mut state = self.processor_history.lock().unwrap();
        let history = state
            .as_mut()
            .filter(|h| h.generation == generation)
            .ok_or_else(|| anyhow::anyhow!("Mixer connection changed"))?;
        history.drain()?;
        let mut revisions = Vec::new();
        for path in layout.paths() {
            let cell = &history.paths[path];
            if let Some(read) = fresh {
                let reply = read
                    .get(path)
                    .ok_or_else(|| anyhow::anyhow!("Missing processor readback for {path}"))?;
                anyhow::ensure!(
                    reply.args.len() == 1 && cell.raw.as_ref() == reply.args.first(),
                    "Processor changed during readback"
                );
            }
            revisions.push(cell.revision);
        }
        Ok((history.losses, revisions))
    }

    async fn capture_processor(
        &self,
        session: &OscSession,
        generation: u64,
        layout: &Layout<'_>,
        paired: bool,
    ) -> anyhow::Result<Capture> {
        const WAIT: Duration = Duration::from_millis(350);
        let mut fresh = BTreeMap::new();
        let strict = paired || !layout.identity.is_empty();
        for group in &layout.groups {
            let reply = session.query_timeout(group, WAIT).await?;
            let leaves = if strict {
                anyhow::ensure!(paired::valid_group(&reply), "Invalid input processor reply");
                paired::leaves(&reply)
            } else {
                expanded(&reply)
            };
            for leaf in leaves {
                fresh.insert(leaf.addr.clone(), leaf);
            }
        }
        if let Some(link) = &layout.link {
            fresh.insert(link.clone(), session.query_timeout(link, WAIT).await?);
        }
        let stamp = self.processor_stamp(generation, layout, Some(&fresh))?;
        if let Some(path) = &layout.link {
            anyhow::ensure!(
                fresh[path].args == [OscType::Int(i32::from(paired))],
                "{}",
                if paired {
                    "Input pair changed."
                } else {
                    "Unlink the pair before recalling a preset."
                }
            );
        }
        if let Some(path) = &layout.mode {
            anyhow::ensure!(
                matches!(fresh[path].args.as_slice(), [OscType::Int(0)]),
                "Switch to parametric EQ first."
            );
        }
        let mut rows = vec![];
        let mut values = vec![];
        for (i, (id, path)) in layout.fields.iter().enumerate() {
            let leaf = &fresh[path];
            let decoded = parse_inbound(leaf)
                .into_iter()
                .find(|(strip, field, _)| *strip == layout.strip.0 && field == id)
                .map(|(_, _, v)| v)
                .ok_or_else(|| anyhow::anyhow!("Invalid processor readback for {id}"))?;
            let valid = match (&decoded, &leaf.args[0]) {
                (ParamValue::Bool(_), OscType::Int(0 | 1)) => true,
                (ParamValue::Float(v), OscType::Int(_)) => v.is_finite(),
                (ParamValue::Float(v), OscType::Float(raw)) => {
                    v.is_finite() && (0.0..=1.0).contains(raw)
                }
                _ => false,
            };
            anyhow::ensure!(valid, "Invalid wire value for {id}");
            if paired {
                paired::validate_position(id, &decoded)?;
            }
            rows.push(json!({"id":id,"value":value(&decoded),"revision":stamp.1[i]}));
            values.push(decoded);
        }
        let ids: Vec<_> = layout.fields.iter().map(|(id, _)| *id).collect();
        let witnesses: Vec<_> = layout
            .link
            .iter()
            .chain(&layout.mode)
            .zip(&stamp.1[ids.len()..])
            .map(|(path, revision)| json!({"address":path, "raw":i32::from(paired), "revision":revision}))
            .collect();
        let mut snapshot = json!({"provider":self.name(),"generation":generation,"ch":layout.strip.0,
            "processor":layout.processor,"domain":segmented_domain(layout.processor, &ids),"rows":rows,"links":witnesses,"losses":stamp.0});
        if !layout.identity.is_empty() {
            let start = stamp.1.len() - layout.identity.len();
            snapshot["identity"] = json!(layout
                .identity
                .iter()
                .zip(&stamp.1[start..])
                .collect::<BTreeMap<_, _>>());
        }
        // The two selectors and active bank were typed by valid_group.
        // An inactive analog selector need not be patched in USB mode.
        let active_input = match layout.identity.as_slice() {
            [_, analog, usb, bank] => {
                let mode = input::source_selector(&fresh[bank], 1)?;
                let index = if mode == 1 {
                    input::source_selector(&fresh[usb], 17)?
                } else {
                    input::source_selector(&fresh[analog], 18)?
                };
                (mode == 1 || index != 18).then_some(preamp::ActiveSource { mode, index })
            }
            _ => None,
        };
        Ok(Capture {
            active_input,
            snapshot,
            stamp,
            values,
        })
    }

    /// Returns the last independent leaf receipt time where available.
    /// A grouped read is dated conservatively at the start of its capture.
    pub async fn guarded_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: RecallCheck<'_>,
        before_dispatch: Option<RecallCheck<'_>>,
    ) -> anyhow::Result<(Value, Instant)> {
        let (capture, observed) = self
            .guarded_capture(strip, processor, write, expected, check, before_dispatch)
            .await?;
        Ok((capture.snapshot, observed))
    }

    async fn guarded_capture(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: RecallCheck<'_>,
        before_dispatch: Option<RecallCheck<'_>>,
    ) -> anyhow::Result<(Capture, Instant)> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let connected = || {
            anyhow::ensure!(
                self.input_processor_guard()
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "Processor connection changed"
            );
            check()
        };
        connected()?;
        let layout = Layout::new(self, strip, processor, false)?;
        let _bus = self.bus_dispatch.read().await;
        let _processor = self.processor_lane.write().await;
        let _link = if layout.link.is_some() {
            Some(self.preamp_write.lock().await)
        } else {
            None
        };
        let _mode = if layout.mode.is_some() {
            Some(self.output_geq_write.lock().await)
        } else {
            None
        };
        connected()?;
        let session = self.session().await?.as_ref().unwrap().clone();
        if let Some(members) = self.bus_control_members(strip).await? {
            anyhow::ensure!(
                members == [strip],
                "Bus presets require a verified unlinked bus"
            );
        }
        {
            let mut state = self.processor_history.lock().unwrap();
            if state
                .as_ref()
                .is_none_or(|history| history.generation != generation)
            {
                *state = Some(History::new(&session, generation));
            }
            let history = state.as_mut().unwrap();
            history.drain()?;
            history.groups.extend(layout.groups.iter().cloned());
            if !layout.identity.is_empty() {
                history.strict_groups.extend(layout.groups.iter().cloned());
            }
            for path in layout.paths() {
                history.paths.entry(path.clone()).or_default();
            }
        }
        let started = Instant::now();
        let before = self
            .capture_processor(&session, generation, &layout, false)
            .await?;
        connected()?;
        if let Some(guard) = expected {
            anyhow::ensure!(
                openfader_core::input_processors::same_capture(guard, &before.snapshot),
                "Processor or link changed. Review again."
            );
        }
        let Some((field, requested)) = write else {
            return Ok((before, started));
        };
        let index = layout
            .fields
            .iter()
            .position(|(id, _)| *id == field)
            .ok_or_else(|| anyhow::anyhow!("Setting is outside this processor"))?;
        anyhow::ensure!(
            expected.is_some() && writable(processor, field),
            "Processor setting cannot be recalled"
        );
        let mut registry = openfader_core::params::ParamRegistry::canonical();
        registry.register(self.param_defs());
        registry.validate(field, &requested)?;
        if let (ParamValue::Float(v), Some(grid)) = (&requested, processor_steps::scale(field)) {
            anyhow::ensure!(
                grid.exact_wire(field, *v).is_some(),
                "Preset value is between mixer steps."
            );
        }
        let admit = |members: &[StripId]| {
            connected()?;
            anyhow::ensure!(
                members == [strip]
                    && self.processor_stamp(generation, &layout, None)? == before.stamp,
                "Processor or stereo partner changed before dispatch"
            );
            // A successful gain change can remove the measured peak. Check
            // it at the socket, never require it for independent readback.
            if let Some(before_dispatch) = before_dispatch {
                before_dispatch()?;
            }
            Ok(())
        };
        let matches_request = |actual: &ParamValue| match (actual, &requested) {
            (ParamValue::Float(a), ParamValue::Float(b)) => {
                self.processor_matches(field, *a, *b).unwrap_or(a == b)
            }
            (a, b) => a == b,
        };
        if matches_request(&before.values[index]) {
            admit(&[strip])?;
            return Ok((before, started));
        }
        self.dispatch_param(strip, field, requested.clone(), Some(&admit), None)
            .await?;
        // A first packet on this desk can predate the DSP update. Never
        // resend a write. Require two matching full queries after dispatch.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut wanted = before.stamp.clone();
        wanted.1[index] += 1;
        let read_back = || async {
            connected()?;
            self.capture_processor(&session, generation, &layout, false)
                .await
        };
        let validate = |after: &Capture| {
            anyhow::ensure!(
                matches_request(&after.values[index])
                    && after.stamp == wanted
                    && before
                        .values
                        .iter()
                        .enumerate()
                        .all(|(i, v)| i == index || *v == after.values[i]),
                "Processor, bypass or link readback differs. Check the strip."
            );
            Ok::<_, anyhow::Error>(())
        };
        let combined_input = !layout.identity.is_empty();
        let verify = async {
            let mut first = read_back().await?;
            if combined_input && first.stamp == before.stamp && first.values == before.values {
                // Only an unchanged preimage can settle late. A peer change,
                // reversal, incomplete read or extra revision is terminal.
                tokio::time::sleep(Duration::from_millis(35)).await;
                first = read_back().await?;
            }
            validate(&first)?;
            let mut observed = Instant::now();
            let after = read_back().await?;
            validate(&after)?;
            if combined_input {
                let receipt = layout.receipt(&session, index).await?;
                observed = receipt.received_at;
                anyhow::ensure!(
                    receipt.value == after.values[index],
                    "Processor leaf differs from block."
                );
            }
            connected()?;
            anyhow::ensure!(
                self.processor_stamp(generation, &layout, None)? == after.stamp,
                "Processor changed during confirmation"
            );
            Ok::<_, anyhow::Error>((after, observed))
        }
        .await;
        if combined_input
            && verify.is_err()
            && generation == self.connection_generation.load(Ordering::Acquire)
        {
            // Refresh the visible field independently, never promote a
            // recovered leaf to a successful full-block receipt.
            if let Ok(read) = layout.receipt(&session, index).await {
                if generation == self.connection_generation.load(Ordering::Acquire) {
                    let _ = self.update_tx.send(read);
                }
            }
        }
        verify.map_err(|e| {
            if combined_input {
                unconfirmed(field, e)
            } else {
                anyhow::anyhow!("Processor readback uncertain. {e}")
            }
        })
    }
}
