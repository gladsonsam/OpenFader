//! Verified interactive edits on the mixer. A strip pair can share its
//! detector filter even when each side is keyed from a different source.
//! A gesture moves one setting, or several of one fully verified PEQ band.
mod identity;
mod peq;
use super::*;
use openfader_core::{params::LinkedControl, StripKind};
use std::{
    collections::BTreeMap,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

type Row = BTreeMap<&'static str, ParamValue>;
type Snapshot = BTreeMap<u16, Row>;
type Check<'a> = dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync + 'a;
type Observations = std::sync::Mutex<broadcast::Receiver<(Instant, OscMessage)>>;

const GATE: &[&str] = &[
    "gate_mode",
    "gate_key_src",
    "gate_filter_on",
    "gate_filter_type",
    "gate_filter_freq",
];
const COMP: &[&str] = &[
    "comp_mode",
    "comp_key_src",
    "comp_filter_on",
    "comp_filter_type",
    "comp_filter_freq",
];
// Normal controls share the complete native record as their readback.
// Each member keeps its own source, including when the pair shares DSP.
const GATE_BLOCK: &[&str] = &[
    "gate_on",
    "gate_mode",
    "gate_thr",
    "gate_range",
    "gate_att",
    "gate_hold",
    "gate_rel",
    "gate_key_src",
];
const COMP_BLOCK: &[&str] = &[
    "comp_on",
    "comp_mode",
    "comp_det",
    "comp_env",
    "comp_thr",
    "comp_ratio",
    "comp_knee",
    "comp_makeup",
    "comp_att",
    "comp_hold",
    "comp_rel",
    "comp_mix",
    "comp_key_src",
    "comp_auto",
];

fn requested(field: &str, value: ParamValue) -> anyhow::Result<ParamValue> {
    if let ("name", ParamValue::Text(name)) = (field, &value) {
        look::validate_name(name)?;
    }
    if field == "pan" {
        let ParamValue::Float(pan) = value else {
            anyhow::bail!("Expected numeric strip pan");
        };
        return mix::nearest_pan(pan).map(ParamValue::Float);
    }
    if field == "automix_weight" {
        let ParamValue::Float(weight) = value else {
            anyhow::bail!("Expected automix weight");
        };
        let count = automix::AUTOMIX_WEIGHT_STEP.recip().round();
        let raw = (automix::weight_to_wire(weight)? * count).round() / count;
        anyhow::ensure!(
            (weight - raw).abs() <= f32::EPSILON,
            "Invalid automix weight step"
        );
        return Ok(ParamValue::Float(raw));
    }
    if let Some(grid) = processor_steps::scale(field) {
        let ParamValue::Float(number) = value else {
            anyhow::bail!("Expected numeric processor value");
        };
        return grid
            .exact_wire(field, number)
            .and_then(|raw| grid.decode(field, raw))
            .map(ParamValue::Float)
            .ok_or_else(|| anyhow::anyhow!("Invalid {field} step"));
    }
    if let ("comp_ratio", ParamValue::Float(ratio)) = (field, &value) {
        let index = comp::ratio_to_index(*ratio)?;
        return Ok(ParamValue::Float(comp::COMP_RATIO_TABLE[index as usize]));
    }
    Ok(value)
}

pub(super) fn matches_display(snapshot: &Snapshot, text: &str) -> bool {
    if text.len() > 2048 {
        return false;
    }
    let Ok(rows) =
        serde_json::from_str::<BTreeMap<String, BTreeMap<String, serde_json::Value>>>(text)
    else {
        return false;
    };
    rows.len() == snapshot.len()
        && snapshot.iter().all(|(ch, row)| {
            rows.get(&ch.to_string()).is_some_and(|display| {
                display.len() == row.len()
                    && row.iter().all(|(field, actual)| {
                        display.get(*field).is_some_and(|v| match actual {
                            ParamValue::Float(n) => v.as_f64().is_some_and(|x| x as f32 == *n),
                            ParamValue::Bool(flag) => v.as_bool() == Some(*flag),
                            ParamValue::Text(text) => v.as_str() == Some(text),
                        })
                    })
            })
        })
}

impl XAirDriver {
    // Query replies and unsolicited changes share this ordered receiver.
    // Catch even a reverted change while reading the two sides, including
    // anything received while waiting for the transport's send lock.
    fn check_linked_observations(
        &self,
        rx: &Observations,
        strip: StripId,
        field: &str,
        linked: bool,
        before: &Snapshot,
        after: Option<&Snapshot>,
    ) -> anyhow::Result<()> {
        let mut rx = rx.lock().unwrap();
        let bus = self.bus_pair(strip)?;
        let policy = self.linked_control(field);
        loop {
            let msg = match rx.try_recv() {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Lost mixer updates"),
            };
            if msg.addr.starts_with("/config/linkcfg") && linked {
                if let Some(LinkedControl::Policy { control, .. }) = policy {
                    let values = link_policy::parse(&msg)
                        .ok_or_else(|| anyhow::anyhow!("Invalid link policy"))?;
                    for (index, state) in values {
                        if link_policy::IDS[index] == control {
                            anyhow::ensure!(state == (before.len() == 2), "Link policy changed");
                        }
                    }
                }
            } else if let Some((pair, _)) = bus.filter(|_| msg.addr.starts_with("/config/buslink"))
            {
                let flag = if msg.addr == "/config/buslink" {
                    msg.args.get(pair) == Some(&OscType::Int(i32::from(linked)))
                } else {
                    assignments::parse_bus_link(&msg)
                        .is_some_and(|(p, value)| p != pair || value == linked)
                };
                anyhow::ensure!(flag, "Bus link changed");
            } else if msg.addr.starts_with("/config/chlink")
                || msg.addr.starts_with("/ch/")
                || msg.addr.starts_with("/rtn/")
                || msg.addr.starts_with("/bus/")
                || msg.addr.starts_with("/dca/")
                || msg.addr.starts_with("/fxsend/")
                || msg.addr.starts_with("/lr/")
            {
                identity::check_update(before, field, &msg)?;
                if field.starts_with("eq") {
                    peq::check_mode(&msg, before)?;
                }
                for (ch, id, value) in parse_inbound(&msg) {
                    if ch == strip.0 && id == "link" {
                        anyhow::ensure!(value == ParamValue::Bool(linked), "Channel link changed");
                    }
                    if let Some(old) = before.get(&ch).and_then(|row| row.get(id)) {
                        anyhow::ensure!(
                            &value == old || after.is_some_and(|rows| rows[&ch][id] == value),
                            "Processor changed during edit"
                        );
                    }
                }
            }
        }
    }

    /// The editor captures each applicable witness for every affected
    /// member. The LR compressor has a filter and no key source.
    pub fn linked_edit_fields(&self, field: &str) -> &'static [&'static str] {
        if !self.known_model() {
            return &[];
        }
        match field {
            p if inbound::DCA_ASSIGN_IDS.contains(&p) => &inbound::DCA_ASSIGN_IDS,
            "gate_key_src" => &GATE[..2],
            "comp_key_src" => &COMP[..2],
            "gate_filter_on" | "gate_filter_type" | "gate_filter_freq" => GATE,
            "comp_filter_on" | "comp_filter_type" | "comp_filter_freq" => COMP,
            "comp_auto" => &["comp_mode", "comp_auto"],
            p if GATE_BLOCK.contains(&p) => GATE_BLOCK,
            p if COMP_BLOCK.contains(&p) => COMP_BLOCK,
            "automix_group" => &["automix_group"],
            "automix_weight" => &["automix_group", "automix_weight"],
            p if p.starts_with("eq") => peq::fields(p),
            _ => identity::fields(field),
        }
    }

    // The assignment is a driver-contributed field. Use its registered
    // scope before falling through to the common catalogue and LR override.
    fn linked_edit_applies(&self, field: &str, kind: StripKind, strip: StripId) -> bool {
        if let Some(def) = self.param_defs().iter().find(|def| def.id == field) {
            return def.scopes.contains(&kind);
        }
        check_scope(field, kind, strip.0, true).is_ok()
    }

    async fn linked_edit_members(
        &self,
        session: &OscSession,
        strip: StripId,
        field: &str,
        expected_link: bool,
    ) -> anyhow::Result<Vec<StripId>> {
        let (kind, _) = strip_root(strip.0)?;
        anyhow::ensure!(
            self.linked_edit_applies(field, kind, strip),
            "Unsupported processor target"
        );
        let linked = match kind {
            StripKind::In => self.read_stereo_link(strip).await?,
            StripKind::Bus => {
                let (pair, first) = self
                    .bus_pair(strip)?
                    .ok_or_else(|| anyhow::anyhow!("Missing bus pair"))?;
                let addr = format!("/config/buslink/{first}-{}", first + 1);
                let response = session.query(&addr).await?;
                assignments::parse_bus_link(&response)
                    .filter(|(index, _)| *index == pair)
                    .ok_or_else(|| anyhow::anyhow!("Invalid bus link readback"))?
                    .1
            }
            StripKind::Main | StripKind::Ret => false,
            StripKind::FxSnd | StripKind::Dca if matches!(field, "name" | "color") => false,
            _ => anyhow::bail!("Unsupported processor target"),
        };
        anyhow::ensure!(linked == expected_link, "Stereo link changed");
        let shared = linked
            && match self.linked_control(field) {
                Some(LinkedControl::Independent) => false,
                Some(LinkedControl::Shared) => true,
                Some(LinkedControl::Policy { control, .. }) => {
                    let msg = session.query(&format!("/config/linkcfg/{control}")).await?;
                    input::source_selector(&msg, 1)? == 1
                }
                None => anyhow::bail!("Unknown processor link policy"),
            };
        let mut members = vec![strip];
        if shared {
            let peer = StripId(strip.0 ^ 1);
            anyhow::ensure!(strip_root(peer.0)?.0 == kind, "Invalid processor pair");
            members.push(peer);
        }
        Ok(members)
    }

    async fn linked_snapshot(
        &self,
        session: &OscSession,
        members: &[StripId],
        field: &str,
        independent: bool,
    ) -> anyhow::Result<Snapshot> {
        if field.starts_with("eq") {
            return peq::read(session, members, field, independent).await;
        }
        if !identity::fields(field).is_empty() {
            return identity::read(session, members, field, independent).await;
        }
        let mut result = Snapshot::new();
        let fields = self.linked_edit_fields(field);
        let block = if field.starts_with("gate_") {
            "gate"
        } else if field.starts_with("automix_") {
            "automix"
        } else {
            "dyn"
        };
        for &member in members {
            let (kind, root) = strip_root(member.0)?;
            let mut row = Row::new();
            let base = format!("{root}/{block}");
            for path in std::iter::once(base.clone())
                .chain(field.contains("_filter_").then(|| format!("{base}/filter")))
            {
                let message = session.query(&path).await?;
                for (ch, id, value) in parse_inbound(&message) {
                    if ch == member.0 && fields.contains(&id) {
                        row.insert(id, value);
                    }
                }
            }
            for &id in fields {
                if self.linked_edit_applies(id, kind, member) {
                    anyhow::ensure!(row.contains_key(id), "Missing {id} readback");
                }
            }
            anyhow::ensure!(row.contains_key(field), "Unsupported processor parameter");
            result.insert(member.0, row);
        }
        Ok(result)
    }

    pub async fn write_linked_edit_checked(
        &self,
        strip: StripId,
        field: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &Check<'_>,
    ) -> anyhow::Result<()> {
        let (Some(ParamValue::Bool(link)), Some(ParamValue::Text(text))) =
            (expected.get("link"), expected.get("members"))
        else {
            anyhow::bail!("Reopen the control to capture the current participants");
        };
        if inbound::DCA_ASSIGN_IDS.contains(&field) {
            return self
                .write_verified_dca_membership(strip, field, value, Some((*link, text)), check)
                .await;
        }
        let generation = self.connection_generation.load(Ordering::Acquire);
        let desired = requested(field, value)?;
        let extra = peq::companions(field, expected.get("coedit"), self.linked_edit_group(field))?;
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.processor_lane.write().await;
        let _mode = if field.starts_with("eq")
            && matches!(strip_root(strip.0)?.0, StripKind::Bus | StripKind::Main)
        {
            Some(self.output_geq_write.lock().await)
        } else {
            None
        };
        let session = self.session().await?.as_ref().unwrap().clone();
        let observations = Observations::new(session.subscribe_received_updates());
        let members = self
            .linked_edit_members(&session, strip, field, *link)
            .await?;
        let authorize = || {
            anyhow::ensure!(
                self.known_model()
                    && self.connected.load(Ordering::Acquire)
                    && generation == self.connection_generation.load(Ordering::Acquire),
                "Mixer connection changed"
            );
            check(&members)
        };
        authorize()?;
        let read = |independent| self.linked_snapshot(&session, &members, field, independent);
        let before = read(false).await?;
        anyhow::ensure!(
            matches_display(&before, text)
                && before
                    .values()
                    .all(|row| row[field] == before[&strip.0][field]),
            "Strip changed. Review this control."
        );
        peq::validate(&before, field, &extra)?;
        anyhow::ensure!(
            self.linked_edit_members(&session, strip, field, *link)
                .await?
                == members
                && read(false).await? == before,
            "Processor changed before dispatch"
        );
        let mut after = before.clone();
        for row in after.values_mut() {
            *row.get_mut(field).unwrap() = desired.clone();
            row.extend(extra.clone());
        }
        let check_wire = |sent: bool| {
            authorize()?;
            let after = sent.then_some(&after);
            self.check_linked_observations(&observations, strip, field, *link, &before, after)
        };
        if before == after {
            return check_wire(false);
        }
        let mut moved = after[&strip.0].clone();
        moved.retain(|id, value| before[&strip.0][*id] != *value);
        let unconfirmed =
            |e: anyhow::Error| anyhow::anyhow!("Edit sent but not confirmed. Check the mixer. {e}");
        // Every setting goes to its own address. Not every firmware takes a
        // write to the address of the whole band.
        for (n, (&id, value)) in moved.iter().enumerate() {
            let check = |_: &[StripId]| check_wire(n > 0);
            self.dispatch_param(strip, id, value.clone(), Some(&check), None)
                .await
                .map_err(|e| if n > 0 { unconfirmed(e) } else { e })?;
        }
        let confirmed = async {
            let ours = |rows: &Snapshot| {
                rows.iter().all(|(ch, row)| {
                    row.iter()
                        .all(|(id, value)| *value == before[ch][*id] || *value == after[ch][*id])
                })
            };
            let first = read(true).await?;
            if first != after {
                anyhow::ensure!(ours(&first), "Concurrent processor edit");
                tokio::time::sleep(Duration::from_millis(35)).await;
                let second = read(true).await?;
                if second != after {
                    anyhow::ensure!(ours(&second), "Concurrent processor edit");
                    // What still has its old value got lost on the way.
                    for (&id, value) in &moved {
                        if second[&strip.0][id] == *value {
                            continue;
                        }
                        let check = |_: &[StripId]| check_wire(true);
                        let again =
                            self.dispatch_param(strip, id, value.clone(), Some(&check), None);
                        Box::pin(again).await?;
                    }
                    tokio::time::sleep(Duration::from_millis(35)).await;
                    anyhow::ensure!(read(true).await? == after, "Processor edit did not settle");
                }
            }
            anyhow::ensure!(
                self.linked_edit_members(&session, strip, field, *link)
                    .await?
                    == members,
                "Link policy changed"
            );
            let sampled = Instant::now();
            let last = read(true).await?;
            anyhow::ensure!(last == after, "Processor changed during readback");
            authorize()?;
            self.check_linked_observations(
                &observations,
                strip,
                field,
                *link,
                &before,
                Some(&after),
            )?;
            for &member in &members {
                for id in std::iter::once(field).chain(extra.keys().copied()) {
                    let _ = self.update_tx.send(openfader_core::ParamUpdate {
                        received_at: sampled,
                        strip: member,
                        param: id.to_owned(),
                        value: last[&member.0][id].clone(),
                    });
                }
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        confirmed.map_err(unconfirmed)
    }
}
