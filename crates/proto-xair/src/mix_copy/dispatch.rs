//! Shared admission for guarded monitor writes. Each physical write targets
//! the controlling bus once, even if the selected mix is its linked peer.

use super::*;

#[derive(Clone)]
pub(super) struct MonitorDispatch<'a> {
    driver: &'a XAirDriver,
    session: &'a OscSession,
    destination: &'a Endpoint,
    generation: u64,
    check: Check<'a>,
    fields: Vec<StripId>,
    inputs: Vec<StripId>,
    slot: u8,
}

impl<'a> MonitorDispatch<'a> {
    pub(super) fn new(
        driver: &'a XAirDriver,
        session: &'a OscSession,
        destination: &'a Endpoint,
        generation: u64,
        check: Check<'a>,
    ) -> anyhow::Result<Self> {
        let leader = destination
            .members
            .first()
            .ok_or_else(|| anyhow::anyhow!("Missing monitor bus"))?;
        let fields = destination
            .members
            .iter()
            .map(|key| strip_id(key))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            driver,
            session,
            destination,
            generation,
            check,
            fields,
            inputs: Vec::new(),
            slot: bus_slot(leader)?,
        })
    }

    pub(super) fn with_inputs(&self, members: &[String]) -> anyhow::Result<Self> {
        let inputs = members
            .iter()
            .map(|key| strip_id(key))
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            inputs,
            ..self.clone()
        })
    }

    pub(super) async fn check_pairing(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.driver
                .bus_control_members(self.fields[0])
                .await?
                .as_ref()
                == Some(&self.fields),
            "Monitor pairing changed or unconfirmed"
        );
        Ok(())
    }

    pub(super) fn admit(&self, strip: StripId, members: &[StripId]) -> anyhow::Result<()> {
        self.driver.copy_ready(self.generation, self.check)?;
        // A stale or unknown link also widens ordinary send admission.
        // A shared level requires positive evidence of the link itself.
        let inputs = if self.inputs.is_empty() {
            std::slice::from_ref(&strip)
        } else {
            let (pair, _) = assignments::channel_link_address(strip)?;
            anyhow::ensure!(
                self.inputs.contains(&strip)
                    && self.driver.link_policy_pending.load(Ordering::Acquire) == 0
                    && self.driver.link_cache.lock().unwrap()[pair].is_some_and(|(at, linked)| {
                        linked && at.elapsed() <= Duration::from_secs(5)
                    }),
                "Input pair changed or unconfirmed"
            );
            self.inputs.as_slice()
        };
        anyhow::ensure!(
            members.strip_prefix(inputs) == Some(self.fields.as_slice()),
            "Send scope changed before dispatch"
        );
        Ok(())
    }

    pub(super) fn preflight(&self, key: &str) -> anyhow::Result<()> {
        let strip = strip_id(key)?;
        self.driver.authorize_send(
            strip,
            self.slot.into(),
            Some(&|members| self.admit(strip, members)),
        )
    }

    pub(super) async fn send(
        &self,
        key: &str,
        leaf: &str,
        wire: f32,
        watch: &mut MixWatch,
        progress: &mut Progress,
    ) -> anyhow::Result<()> {
        let strip = strip_id(key)?;
        let param = format!("send{}_{leaf}", self.slot);
        let address = sync_decode::address(strip.0, &param)
            .ok_or_else(|| anyhow::anyhow!("Unsupported send target"))?;
        let check_scope = |members: &[StripId]| {
            self.admit(strip, members)?;
            watch.check()
        };
        let authorize = || {
            self.driver
                .authorize_send(strip, self.slot.into(), Some(&check_scope))
        };
        authorize()?;
        progress.attempted += 1;
        progress.pending = Some((key.to_owned(), param));
        // The number of the tap counts from 0 and is exact as a float.
        let tap = (leaf == "tap").then_some(wire as i32);
        let arg = tap.map_or(OscType::Float(wire), OscType::Int);
        self.session
            .send_checked(&address, vec![arg], &authorize)
            .await?;
        let affected = if leaf != "pan" && !self.inputs.is_empty() {
            self.inputs.as_slice()
        } else {
            std::slice::from_ref(&strip)
        };
        for input in affected {
            for (index, member) in self.destination.members.iter().enumerate() {
                if leaf != "pan" || index == 0 {
                    let field = format!("send{}_{leaf}", bus_slot(member)?);
                    let echo = sync_decode::address(input.0, &field)
                        .ok_or_else(|| anyhow::anyhow!("Missing send readback"))?;
                    if let Some(tap) = tap {
                        watch.expected_ints.insert(echo, tap);
                    } else {
                        watch.echoes.insert(echo, wire);
                    }
                }
            }
        }
        Ok(())
    }
}

impl MonitorDispatch<'_> {
    /// Complete the whole-plan preflight before this one permitted master
    /// write. Keep link and surface writers out until both samples agree.
    pub(super) async fn protect(
        &self,
        source: Option<&Endpoint>,
        muted: &Endpoint,
        watch: &mut MixWatch,
        progress: &mut CopyProgress,
    ) -> anyhow::Result<()> {
        let _dispatch = self.driver.bus_dispatch.write().await;
        let ready = || self.driver.copy_ready(self.generation, self.check);
        ready()?;
        if let Some(source) = source {
            anyhow::ensure!(
                endpoint(self.session, &source.key).await? == *source,
                "Mix source changed"
            );
        }
        anyhow::ensure!(
            copy_destination(self.session, &self.destination.key).await? == *self.destination,
            "Mix changed since preview"
        );
        self.check_pairing().await?;
        let paths = self
            .fields
            .iter()
            .map(|field| {
                let (_, root) = strip_root(field.0)?;
                Ok(strip_mix_on(&root))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let protection = protection::MuteWatch::new(self.session, paths.clone());
        if self.destination.muted == Some(false) {
            let authorize = || {
                ready()?;
                anyhow::ensure!(
                    self.driver
                        .current_bus_control_members(self.fields[0])?
                        .as_ref()
                        == Some(&self.fields),
                    "Destination mute scope changed"
                );
                watch.check()
            };
            authorize()?;
            progress.mute_attempted = true;
            // Use the controlling member once. Failure to observe its linked
            // peer muted blocks the copy. Never retry or unmute on any exit.
            self.session
                .send_checked(&paths[0], vec![osc::on_arg(true)], &authorize)
                .await?;
        }
        watch.protection = Some(protection);
        for _ in 0..2 {
            ready()?;
            anyhow::ensure!(
                copy_destination(self.session, &self.destination.key).await? == *muted,
                "Destination mute unconfirmed"
            );
            watch.check()?;
        }
        ready()
    }
}
