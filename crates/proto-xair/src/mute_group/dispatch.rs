use super::*;
use anyhow::{anyhow, ensure, Result};

struct Pending<'a> {
    cache: &'a StdMutex<Cache>,
    generation: u64,
    sent: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut c = self.cache.lock().unwrap();
        if c.generation == self.generation && c.pending {
            c.pending = false;
            if self.sent {
                observe::clear(&mut c);
            }
        }
    }
}

#[derive(Clone)]
struct Change<'a> {
    driver: &'a XAirDriver,
    session: Arc<OscSession>,
    group: usize,
    generation: u64,
    revision: u64,
    edits: u64,
    members: Vec<usize>,
    check: &'a (dyn Fn() -> bool + Send + Sync),
}

impl Change<'_> {
    fn authorize(&self, local: &[(usize, bool)]) -> Result<()> {
        ensure!(
            self.driver.connected.load(Ordering::Acquire)
                && self.driver.has_xr18_profile()
                && self.driver.connection_generation.load(Ordering::Acquire) == self.generation
                && (self.check)(),
            "Mute group access or connection changed"
        );
        let c = self.driver.mute_group.lock().unwrap();
        ensure!(
            c.pending
                && c.generation == self.generation
                && c.revision == self.revision
                && c.group_edits[self.group] == self.edits
                && c.complete()
                && local.iter().all(|&(s, on)| c.local[s] == Some(on)),
            "Mute group, member or preference changed"
        );
        Ok(())
    }

    /// Sample the whole membership domain, including strips that were
    /// outside the group at review. Bound in-flight reads and fence the
    /// ordered receiver with a bank query before admitting the one write.
    async fn sample(&self, muted: bool) -> Result<Vec<(usize, bool)>> {
        let mut paths = mask_addresses().collect::<Result<Vec<_>>>()?;
        paths.extend([HARD, POLICY, assignments::CHANNEL_LINKS, BUS_LINKS].map(String::from));
        for &s in &self.members {
            paths.push(strip_mix_on(&strip_root(s as u16)?.1));
        }
        paths.push(addrs::mute_group(self.group as u8)?);
        let mut reads = tokio::task::JoinSet::new();
        let mut observed = Cache::new(self.generation);
        let mut paths = paths.into_iter();
        loop {
            while reads.len() < 8 {
                let Some(path) = paths.next() else {
                    break;
                };
                let session = self.session.clone();
                reads.spawn(async move { session.query_received_timeout(&path, TIMEOUT).await });
            }
            let Some(result) = reads.join_next().await else {
                break;
            };
            let (at, msg) = result??;
            if msg.addr.starts_with("/config/mute/") {
                ensure!(observe::binary(&msg) == Some(muted), "Mute switch changed");
            } else {
                observed.update(&msg, at);
            }
        }
        let (at, msg) = self.session.query_received_timeout(BANK, TIMEOUT).await?;
        observed.update(&msg, at);
        ensure!(
            observed.complete()
                && observed
                    .bank
                    .fresh()
                    .is_some_and(|b| b[self.group] == muted),
            "Incomplete or changed mute bank"
        );
        let local = self
            .members
            .iter()
            .map(|&s| {
                Ok((
                    s,
                    observed.local[s].ok_or_else(|| anyhow!("Missing member mute"))?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let received = self.driver.mute_group.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                {
                    let c = self.driver.mute_group.lock().unwrap();
                    ensure!(
                        c.generation == self.generation,
                        "Mute group session changed"
                    );
                    if c.full_at.is_some_and(|t| t >= at) {
                        ensure!(
                            c.hard.fresh() == observed.hard.fresh()
                                && c.linked_mute.fresh() == observed.linked_mute.fresh()
                                && c.channels.fresh() == observed.channels.fresh()
                                && c.buses.fresh() == observed.buses.fresh()
                                && c.bank.fresh() == observed.bank.fresh()
                                && eligible()
                                    .all(|s| c.masks[s].fresh() == observed.masks[s].fresh()),
                            "Mute group observation changed"
                        );
                        return Ok::<_, anyhow::Error>(());
                    }
                }
                next.await;
            }
        })
        .await
        .map_err(|_| anyhow!("Incomplete mute group observation"))??;
        self.authorize(&local)?;
        Ok(local)
    }

    fn expected(&mut self, muted: bool, local: &mut [(usize, bool)]) -> Result<()> {
        let c = self.driver.mute_group.lock().unwrap();
        let mut bank = c.bank.fresh().ok_or_else(|| anyhow!("Stale mute bank"))?;
        bank[self.group] = muted;
        if c.hard.fresh() == Some(false) {
            for (s, on) in local {
                let mask = c.masks[*s]
                    .fresh()
                    .ok_or_else(|| anyhow!("Stale mute mask"))?;
                // Soft release opens a member only when no other assigned
                // group remains active, even if it started locally muted.
                let next = !bank
                    .iter()
                    .enumerate()
                    .any(|(i, &v)| v && mask & (1 << i) != 0);
                if *on != next {
                    self.edits = self.edits.wrapping_add(1);
                }
                *on = next;
            }
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

impl XAirDriver {
    pub async fn set_mute_group_checked(
        &self,
        row: &DestinationControl,
        value: f32,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DestinationControl> {
        ensure!(
            matches!(value, 0.0 | 1.0)
                && row
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == 1.0 - value),
            "Mute group unavailable"
        );
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.mute_group_write.lock().await;
        let session = self.session().await?.as_ref().unwrap().clone();
        let generation = self.connection_generation.load(Ordering::Acquire);
        let change = {
            let mut c = self.mute_group.lock().unwrap();
            let group = (0..COUNT)
                .find(|&g| c.row(g) == *row)
                .ok_or_else(|| anyhow!("Mute group changed"))?;
            ensure!(c.generation == generation, "Mute group session changed");
            c.pending = true;
            Change {
                driver: self,
                session,
                generation,
                group,
                revision: c.revision,
                edits: c.group_edits[group],
                members: c.assigned(group).collect(),
                check,
            }
        };
        let mut pending = Pending {
            cache: &self.mute_group,
            generation,
            sent: false,
        };
        change.authorize(&[])?;
        let muted = value == 1.0;
        let mut local = change.sample(!muted).await?;
        let mut expected = local.clone();
        let mut post = change.clone();
        post.expected(muted, &mut expected)?;
        let guard = self.session().await?;
        ensure!(
            guard
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &change.session)),
            "Mute group session changed"
        );
        change
            .session
            .send_checked(
                &addrs::mute_group(change.group as u8)?,
                vec![OscType::Int(i32::from(muted))],
                &|| change.authorize(&local),
            )
            .await?;
        pending.sent = true;
        drop(guard);
        // The first immediate reply can still contain the previous value.
        tokio::time::sleep(Duration::from_millis(20)).await;
        local = post
            .sample(muted)
            .await
            .map_err(|e| anyhow!("Mute group result uncertain. {e}"))?;
        ensure!(
            local == expected,
            "Mute group result uncertain. Member mute changed"
        );
        let mut c = self.mute_group.lock().unwrap();
        ensure!(
            c.generation == generation
                && c.revision == post.revision
                && c.group_edits[post.group] == post.edits
                && c.pending
                && c.complete()
                && local.iter().all(|&(s, on)| c.local[s] == Some(on)),
            "Mute group result uncertain. Scope changed"
        );
        c.pending = false;
        Ok(c.row(post.group))
    }
}
