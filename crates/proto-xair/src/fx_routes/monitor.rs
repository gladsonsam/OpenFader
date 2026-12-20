//! A wet return may feed a monitor only while its processor remains in
//! Send mode, unassigned, and isolated from other FX-return sends.
use super::*;
use openfader_core::{destinations::DestinationControl, monitor_group::TargetProcessor};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct MonitorSlot {
    pub(crate) number: u8,
    generation: u64,
    revision: u64,
    owners: u64,
    effect: u8,
}

impl MonitorSlot {
    fn name(self) -> Result<&'static str> {
        fx::fx_effect_name(self.effect).context("FX algorithm unavailable")
    }

    pub(crate) fn label(self) -> Result<String> {
        Ok(format!("FX {} · {}", self.number, self.name()?))
    }

    pub(crate) fn identity(self, driver: &XAirDriver) -> Result<TargetProcessor> {
        Ok(TargetProcessor {
            target: driver
                .fx_slot_target(self.number)
                .context("FX return unavailable")?,
            name: self.name()?.to_owned(),
            generation: self.generation,
            revision: self.revision,
        })
    }

    pub(crate) fn current(self, driver: &XAirDriver) -> Result<()> {
        ensure!(
            driver.insert_assignment_revisions(self.generation)?.1 == self.owners
                && driver.fx_send_state(self.number)? == (self.revision, self.effect),
            "FX {} mode, algorithm or insert assignment changed",
            self.number
        );
        Ok(())
    }
}

pub(crate) struct MonitorRoute {
    pub(crate) slot: MonitorSlot,
    row: DestinationControl,
    // One ordered subscription covers owners, the rack and all edges
    // continuously from the first sample until the last readback.
    proof: ModeOwners,
}

impl MonitorRoute {
    pub(crate) async fn capture(
        driver: &XAirDriver,
        session: &Arc<OscSession>,
        number: u8,
        generation: u64,
    ) -> Result<Self> {
        let (owners, mut proof) = driver.insert_mode_owners(generation, session)?;
        proof.ensure_vacant(number)?;
        for root in insert_roots().filter(|r| !r.starts_with("/ch/")) {
            ensure!(
                owner_slot(&proof.expected, &root)? == 0,
                "A bus or main insert could feed the FX return"
            );
        }
        let target = driver
            .fx_slot_target(number)
            .context("FX slot unavailable")?;
        let row = driver
            .fx_insert_controls()
            .into_iter()
            .find(|r| r.target == target && r.generation == Some(generation))
            .context("FX slot unavailable")?;
        let mode = row
            .current
            .as_ref()
            .filter(|c| c.verified)
            .context("FX mode or algorithm unconfirmed")?;
        ensure!(mode.value == 0., "FX {number} is in Insert mode");
        let (revision, effect) = driver.fx_send_state(number)?;
        let slot = MonitorSlot {
            number,
            generation,
            revision,
            owners,
            effect,
        };
        ensure!(
            row.target_name.as_deref() == Some(slot.name()?) && row.revision == Some(revision),
            "FX slot changed"
        );

        // Include dormant connections both into and out of this processor.
        // Linked monitor buses are separate from these FX send destinations.
        let state = Self::read(session, number).await?;
        ensure!(
            proof.expected.iter().all(|(k, v)| state.get(k) == Some(v)),
            "FX insert owners changed"
        );
        validate_edges(&state, Some(number), None)
            .context("FX return sends must be isolated and confirmed off")?;
        proof.expected = state;
        proof
            .expected
            .insert(fx::fx_type(number)?, OscType::Int(effect.into()));
        proof
            .expected
            .insert(fx::fx_insert(number)?, OscType::Int(0));

        let route = Self { slot, row, proof };
        route.barrier(driver, session).await?;
        Ok(route)
    }

    /// Keep the ordered watcher drained while the operator holds a fader.
    /// A lost packet or a conflicting parent invalidates the whole gesture.
    pub(crate) async fn observe(route: &mut Option<Self>) -> Result<()> {
        let Some(route) = route else {
            return std::future::pending().await;
        };
        let rx = &mut route.proof.watch;
        let first =
            rx.0.get_mut()
                .unwrap()
                .recv()
                .await
                .map_err(|_| anyhow::anyhow!("FX route update stream interrupted"))?;
        rx.drain_from(&route.proof.expected, None, Some(first))
            .context("FX routing changed during review")
    }

    pub(crate) fn check(&self) -> Result<()> {
        self.proof
            .check()
            .context("FX routing changed or unavailable")
    }

    pub(crate) async fn confirm(
        &self,
        driver: &XAirDriver,
        session: &Arc<OscSession>,
    ) -> Result<()> {
        self.check()?;
        let state = Self::read(session, self.slot.number).await?;
        ensure!(
            state
                .iter()
                .all(|(k, v)| self.proof.expected.get(k) == Some(v)),
            "FX routing changed"
        );
        self.barrier(driver, session).await
    }

    async fn read(session: &Arc<OscSession>, number: u8) -> Result<Sample> {
        let paths = owner_paths()
            .chain(matrix_paths(Some(number)))
            .collect::<Vec<_>>();
        sample(session, &paths)
            .await
            .context("FX routing readback incomplete")
    }

    // Paired insert nodes independently confirm the raw selector leaves.
    // The final type and mode replies must reach both ordered observers.
    async fn barrier(&self, driver: &XAirDriver, session: &OscSession) -> Result<()> {
        self.proof
            .confirm(session)
            .await
            .context("FX insert assignments changed or unavailable")?;
        let at = driver
            .confirm_fx_slot(session, self.slot.number, &self.row, false)
            .await?;
        driver
            .await_insert_owners(self.slot.generation, self.slot.owners, at)
            .await?;
        self.slot.current(driver)?;
        self.check()
    }
}
