//! One hardware operation per accepted command. Never retry a send or
//! compensate over another operator if a readback is inconclusive.
use super::*;

struct Scope<'a> {
    driver: &'a XAirDriver,
    session: Arc<OscSession>,
    generation: u64,
    action: Action,
    mask: u64,
    check: &'a (dyn Fn() -> bool + Send + Sync),
}

impl Scope<'_> {
    fn admit(&self, c: &Cache, bank: u64, revisions: &[u64; SIZE]) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.driver.connected.load(Ordering::Acquire)
                && self.driver.has_xr18_profile()
                && self.driver.connection_generation.load(Ordering::Acquire) == self.generation
                && c.generation == self.generation
                && c.pending == 0
                && c.fresh()
                && c.bank == Some(bank)
                && bank & !MAPPED == 0
                && c.manual.revisions == *revisions
                && (self.action == Action::Clear || c.owner.is_none())
                && self
                    .action
                    .index()
                    .is_none_or(|i| c.manual.mask(i) == Some(self.mask)),
            "Solo bank, key listen or link changed"
        );
        Ok(())
    }

    fn validate(&self, bank: u64, revisions: &[u64; SIZE]) -> anyhow::Result<()> {
        anyhow::ensure!((self.check)(), "Solo access or session changed");
        self.admit(&self.driver.exclusive_solo.lock().unwrap(), bank, revisions)
    }

    async fn check_link(&self) -> anyhow::Result<()> {
        let Some(i) = self.action.index() else {
            return Ok(());
        };
        let Some((pair, _)) = crate::target_solo::pair(i) else {
            return Ok(());
        };
        let linked = if pair < 8 {
            self.driver
                .read_stereo_link(strip(i).ok_or_else(|| anyhow::anyhow!("Unknown solo input"))?)
                .await?
        } else {
            let first = (pair - 8) * 2 + 1;
            let addr = format!("/config/buslink/{first}-{}", first + 1);
            let msg = self.session.query_timeout(&addr, TIMEOUT).await?;
            assignments::parse_bus_link(&msg)
                .filter(|(p, _)| *p == pair - 8)
                .ok_or_else(|| anyhow::anyhow!("Unknown solo bus link"))?
                .1
        };
        anyhow::ensure!(
            linked == (self.mask.count_ones() == 2),
            "Solo pairing changed"
        );
        Ok(())
    }

    async fn verify(&self, bank: u64, revisions: &[u64; SIZE]) -> anyhow::Result<()> {
        self.check_link().await?;
        for _ in 0..2 {
            let observed = self
                .driver
                .observe_solo_bank(&self.session, self.generation, 0)
                .await?;
            anyhow::ensure!(observed == bank, "Solo bank changed");
            self.validate(bank, revisions)?;
        }
        Ok(())
    }
}

struct Unconfirmed<'a> {
    driver: &'a XAirDriver,
    generation: u64,
    mask: u64,
}

impl Drop for Unconfirmed<'_> {
    fn drop(&mut self) {
        if self.mask != 0 {
            let mut c = self.driver.exclusive_solo.lock().unwrap();
            if c.generation == self.generation {
                // Abandon claims only on uncertain switches. The next
                // complete bank read restores display authority.
                c.manual.changed(self.mask);
                c.full_at = None;
                c.changed();
            }
        }
    }
}

impl XAirDriver {
    pub async fn set_manual_solo_checked(
        &self,
        row: &DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.target_solo_write.lock().await;
        let _key = self.key_listen_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let roster = roster().ok_or_else(|| anyhow::anyhow!("Solo roster unavailable"))?;
        let action = Action::from_row(row)?;
        anyhow::ensure!(
            self.has_xr18_profile()
                && self.connected.load(Ordering::Acquire)
                && check()
                && !writer.is_empty()
                && row.generation == Some(generation)
                && matches!(value, 0. | 1.)
                && row.allows_value(value)
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == 1. - value),
            "Solo unavailable or locked"
        );
        let (mask, before, revisions) = {
            let c = self.exclusive_solo.lock().unwrap();
            anyhow::ensure!(
                c.manual_control(action, &roster).as_ref() == Some(row),
                "Solo state changed"
            );
            let bank = c.bank.ok_or_else(|| anyhow::anyhow!("Unknown solo bank"))?;
            let mask = match action.index() {
                Some(i) => c
                    .manual
                    .mask(i)
                    .ok_or_else(|| anyhow::anyhow!("Unknown solo link"))?,
                None => MAPPED,
            };
            if matches!(action, Action::Toggle(_)) && value == 0. {
                anyhow::ensure!(
                    c.manual.owns(mask, writer, epoch),
                    "Review this operator's solo before releasing"
                );
            }
            (mask, bank, c.manual.revisions)
        };
        let scope = Scope {
            driver: self,
            session: self.session().await?.as_ref().unwrap().clone(),
            generation,
            action,
            mask,
            check,
        };
        scope.validate(before, &revisions)?;
        let info = scope.session.query_timeout(addrs::INFO, TIMEOUT).await?;
        anyhow::ensure!(
            osc::string_args(&info)
                .get(2)
                .is_some_and(|model| model.eq_ignore_ascii_case("XR18")),
            "Solo mixer identity changed"
        );
        scope.verify(before, &revisions).await?;
        let (address, command) = match action.index() {
            Some(i) => (
                format!("{}/{:02}", addrs::SOLO_SW, i + 1),
                i32::from(value == 1.),
            ),
            None => (addrs::CLEAR_SOLO.to_string(), 1),
        };
        let after = if value == 1. {
            before | mask
        } else {
            before & !mask
        };
        let delta = before ^ after;
        anyhow::ensure!(
            delta != 0 && (action == Action::Clear || delta == mask),
            "Inconsistent solo pair"
        );
        let mut next = revisions;
        for (i, n) in next.iter_mut().enumerate() {
            if delta & (1 << i) != 0 {
                *n = n.wrapping_add(1);
            }
        }
        // One transition per affected bit allows either an atomic full bank
        // update or ordered peer leaf updates while detecting a change/reversal.
        let mut pending = Unconfirmed {
            driver: self,
            generation,
            mask: delta,
        };
        scope
            .session
            .send_checked(&address, vec![OscType::Int(command)], &|| {
                scope.validate(before, &revisions)
            })
            .await?;
        scope
            .verify(after, &next)
            .await
            .map_err(|e| anyhow::anyhow!("Solo result uncertain. {e}"))?;
        anyhow::ensure!(check(), "Solo confirmed after access changed");
        let mut c = self.exclusive_solo.lock().unwrap();
        scope.admit(&c, after, &next)?;
        if value == 1. {
            c.manual.claim(mask, writer, epoch);
        }
        let receipt = c
            .manual_control(action, &roster)
            .ok_or_else(|| anyhow::anyhow!("Solo confirmation unavailable"))?;
        pending.mask = 0;
        Ok(receipt)
    }
}
