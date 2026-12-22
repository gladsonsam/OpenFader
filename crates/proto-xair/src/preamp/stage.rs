//! Channel-local USB trim, polarity and high pass. These are strip addresses,
//! never headamp addresses. On XR18 1.20 all four follow linkcfg/preamp,
//! including HPF with linkcfg/eq disabled and trim on an inactive USB input.
use super::*;
use crate::input_routing::InputRoute;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub(crate) const ID: &str = "xair:input_stage";
pub(crate) const FIELDS: [&str; 4] = ["trim", "polarity", "hpf_on", "hpf_freq"];

#[derive(PartialEq)]
struct Stage {
    generation: u64,
    revision: u64,
    /// Changes that can alter this channel's scope, shown to clients.
    owners: u64,
    linked: bool,
    members: Vec<StripId>,
    routes: Vec<InputRoute>,
}

impl Stage {
    fn descriptor(&self) -> String {
        serde_json::json!({
            "generation": self.generation,
            "revision": self.owners,
            "linked": self.linked,
            "fields": FIELDS,
            "members": self.members.iter().map(|ch| ch.0).collect::<Vec<_>>(),
            "routes": self.routes.iter().map(|r| [r.bank, r.analog, r.usb]).collect::<Vec<_>>(),
        })
        .to_string()
    }

    fn current(&self, driver: &XAirDriver) -> bool {
        driver.known_model()
            && driver.connected.load(Ordering::Acquire)
            && driver.connection_generation.load(Ordering::Acquire) == self.generation
            && driver.preamp_scope.changes.load(Ordering::Acquire) == self.revision
    }

    /// Confirm each physical strip independently, including when USB is
    /// dormant. Never substitute the partner's container for a missing leaf.
    async fn confirm_trim(
        &self,
        session: &OscSession,
        expected: &ParamValue,
    ) -> anyhow::Result<()> {
        for (member, route) in self.members.iter().zip(&self.routes) {
            let path = input::preamp_rtntrim(member.0 + 1);
            let (msg, ()) = tokio::try_join!(
                session.query(&path),
                route.confirm_config(session, member.0)
            )?;
            let db = input::return_trim_from_msg(&msg)?;
            anyhow::ensure!(
                *expected == ParamValue::Float(db),
                "xair: USB trim disagrees with channel preamp"
            );
        }
        Ok(())
    }

    async fn values(&self, session: &OscSession) -> anyhow::Result<Vec<[ParamValue; 4]>> {
        let mut rows = Vec::new();
        for (member, route) in self.members.iter().zip(&self.routes) {
            let path = format!("/ch/{:02}/preamp", member.0 + 1);
            let msg = session.query(&path).await?;
            rows.push(stage_values(&msg, route.bank)?);
        }
        Ok(rows)
    }
}

/// The state clients see for routes that were read together.
pub(super) fn descriptor(
    generation: u64,
    revision: u64,
    owners: u64,
    linked: bool,
    members: Vec<StripId>,
    routes: &[InputRoute],
) -> String {
    let routes = members.iter().map(|ch| routes[usize::from(ch.0)]).collect();
    Stage {
        generation,
        revision,
        owners,
        linked,
        members,
        routes,
    }
    .descriptor()
}

pub(crate) fn stage_values(
    msg: &OscMessage,
    expected_bank: i32,
) -> anyhow::Result<[ParamValue; 4]> {
    let [OscType::Float(trim), OscType::Int(bank), OscType::Int(polarity @ 0..=1), OscType::Int(hpf @ 0..=1), OscType::Float(frequency)] =
        msg.args.as_slice()
    else {
        anyhow::bail!("xair: malformed channel preamp readback")
    };
    anyhow::ensure!(*bank == expected_bank, "xair: input bank changed");
    let trim = input::rtntrim_wire_to_db(*trim)?;
    let native = (trim / input::RETURN_TRIM_STEP_DB).round() * input::RETURN_TRIM_STEP_DB;
    anyhow::ensure!(
        (trim - native).abs() < 0.0001,
        "xair: invalid USB trim step"
    );
    let hz = canonical(
        FIELDS[3],
        &ParamValue::Float(input::hpf_wire_to_hz(*frequency)?),
    )?;
    Ok([
        ParamValue::Float(native),
        ParamValue::Bool(*polarity == 1),
        ParamValue::Bool(*hpf == 1),
        hz,
    ])
}

fn canonical(param: &str, value: &ParamValue) -> anyhow::Result<ParamValue> {
    match (param, value) {
        ("trim", ParamValue::Float(db)) => {
            input::return_trim_to_wire(*db)?;
        }
        ("polarity" | "hpf_on", ParamValue::Bool(_)) => (),
        ("hpf_freq", ParamValue::Float(hz)) => {
            let wire = processor_steps::scale(param)
                .and_then(|scale| scale.exact_wire(param, *hz))
                .ok_or_else(|| anyhow::anyhow!("xair: invalid high-pass step"))?;
            return Ok(ParamValue::Float(input::hpf_wire_to_hz(wire)?));
        }
        _ => anyhow::bail!("xair: invalid channel preamp control"),
    }
    Ok(value.clone())
}

impl XAirDriver {
    /// Only the typed interactive command requires client state. Processor
    /// presets have a separate whole-block guard and authorization policy.
    pub fn input_stage_guard(&self, param: &str) -> Option<&'static str> {
        (self.known_model() && FIELDS.contains(&param)).then_some(ID)
    }

    async fn read_input_stage(&self, strip: StripId) -> anyhow::Result<Stage> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let revision = self.preamp_scope.changes.load(Ordering::Acquire);
        let owners = self
            .preamp_scope
            .owners
            .get(usize::from(strip.0))
            .map_or(0, |revision| revision.load(Ordering::Acquire));
        anyhow::ensure!(
            self.known_model() && strip.0 < addrs::INPUT_CHANNELS,
            "xair: channel preamp unavailable"
        );
        let (linked, route) =
            tokio::try_join!(self.read_stereo_link(strip), self.input_route(strip))?;
        let mut stage = Stage {
            generation,
            revision,
            owners,
            linked,
            members: vec![strip],
            routes: vec![route],
        };
        if linked {
            let session = self.session().await?.as_ref().unwrap().clone();
            let policy = session.query("/config/linkcfg/preamp").await?;
            if input::source_selector(&policy, 1)? == 1 {
                let peer = StripId(strip.0 ^ 1);
                stage.members.push(peer);
                stage.routes.push(self.input_route(peer).await?);
            }
        }
        anyhow::ensure!(
            stage.current(self),
            "xair: preamp connection or routes changed"
        );
        Ok(stage)
    }

    pub(crate) async fn input_stage_state(&self, strip: StripId) -> anyhow::Result<ParamValue> {
        let stage = self.read_input_stage(strip).await?;
        // A single container refresh also hydrates all four channel values via
        // the ordered receiver, including after a temporary route change.
        let session = self.session().await?.as_ref().unwrap().clone();
        stage.values(&session).await?;
        anyhow::ensure!(
            stage.current(self),
            "xair: preamp scope changed while reading"
        );
        Ok(ParamValue::Text(stage.descriptor()))
    }

    pub async fn write_input_stage_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn Fn(&[StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let index = FIELDS
            .iter()
            .position(|id| *id == param)
            .ok_or_else(|| anyhow::anyhow!("xair: unknown channel preamp control"))?;
        anyhow::ensure!(
            param != "trim" || self.usb_audio(),
            "xair: this mixer has no USB audio"
        );
        let desired = canonical(param, &value)?;
        let _dispatch = self.bus_dispatch.read().await;
        let _processor = self.processor_lane.write().await;
        let _preamp = self.preamp_write.lock().await;
        let stage = self.read_input_stage(strip).await?;
        let authorize = || {
            anyhow::ensure!(
                stage.current(self),
                "xair: channel preamp changed; reopen the control"
            );
            check(&stage.members)
        };
        authorize()?;
        anyhow::ensure!(
            expected.len() == 2 && expected.get(ID) == Some(&ParamValue::Text(stage.descriptor())),
            "xair: channel preamp route or link changed; reopen the control"
        );
        let observed = canonical(
            param,
            expected
                .get(param)
                .ok_or_else(|| anyhow::anyhow!("xair: missing prior channel preamp value"))?,
        )?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let before = stage.values(&session).await?;
        anyhow::ensure!(
            before.iter().all(|row| row[index] == observed),
            "xair: channel preamp changed or linked values differ"
        );
        anyhow::ensure!(
            self.read_input_stage(strip).await? == stage && stage.values(&session).await? == before,
            "xair: channel preamp changed during preflight"
        );
        if param == "trim" {
            stage.confirm_trim(&session, &observed).await?;
        }
        authorize()?;
        if desired == observed {
            return Ok(());
        }
        let mut after = before.clone();
        for row in &mut after {
            row[index] = desired.clone();
        }
        self.dispatch_param(strip, param, desired.clone(), Some(&|_| authorize()), None)
            .await?;
        let confirm = async {
            let first = stage.values(&session).await?;
            if first != after {
                anyhow::ensure!(
                    first
                        .iter()
                        .enumerate()
                        .all(|(i, row)| *row == before[i] || *row == after[i]),
                    "external channel preamp edit"
                );
                tokio::time::sleep(Duration::from_millis(35)).await;
                anyhow::ensure!(
                    stage.values(&session).await? == after,
                    "channel preamp did not settle"
                );
            }
            let sampled = Instant::now();
            anyhow::ensure!(
                self.read_input_stage(strip).await? == stage
                    && stage.values(&session).await? == after,
                "channel preamp changed during readback"
            );
            if param == "trim" {
                stage.confirm_trim(&session, &desired).await?;
            }
            authorize()?;
            for &member in &stage.members {
                let _ = self.update_tx.send(openfader_core::ParamUpdate {
                    received_at: sampled,
                    strip: member,
                    param: param.into(),
                    value: desired.clone(),
                });
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        confirm.map_err(|e| {
            anyhow::anyhow!("xair: channel preamp sent but not confirmed. Check the mixer. {e}")
        })
    }
}
