//! One output leaf per command. Source and tap share a single guard.
use super::*;
use anyhow::{ensure, Result};

struct Watch {
    packets: StdMutex<broadcast::Receiver<(Instant, OscMessage)>>,
}

impl Watch {
    // The normal observer also receives query replies. Drain a local cursor
    // at dispatch and confirmation so actor scheduling cannot hide an ABA.
    fn check(&self, t: &Target, old: Fields, wanted: Fields) -> Result<()> {
        let mut packets = self.packets.lock().unwrap();
        let mut arrived = false;
        loop {
            let msg = match packets.try_recv() {
                Ok((_, msg)) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Output update stream interrupted"),
            };
            if !msg.addr.starts_with("/routing/") || !t.contains(&msg.addr) {
                continue;
            }
            let observed = t
                .packet(&msg)
                .ok_or_else(|| anyhow::anyhow!("Invalid output routing"))?;
            if !arrived && old.accepts(observed) {
                continue;
            }
            ensure!(wanted.accepts(observed), "Output source or tap changed");
            arrived = true;
        }
    }
}

// A timeout, cancellation or abandoned dispatch must not strand the port
// in pending state. Rehydrate only this row, never replay the command.
struct Pending<'a> {
    cache: &'a StdMutex<Cache>,
    id: &'a str,
    generation: u64,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut cache = self.cache.lock().unwrap();
        if cache.generation == self.generation {
            if let Some(cell) = cache.cells.get_mut(self.id).filter(|c| c.writing()) {
                *cell = Cell {
                    not_before: Some(Instant::now()),
                    ..Cell::default()
                };
                cache.refresh.notify_one();
            }
        }
    }
}

impl Target {
    // The aggregate and its leaves have independent OSC addresses. Neither
    // alone proves the source and tap still describe the same output.
    pub(super) async fn confirm(
        &self,
        session: &OscSession,
        cache: &StdMutex<Cache>,
        generation: u64,
        fields: Fields,
    ) -> Result<()> {
        let timeout = Duration::from_millis(350);
        let (source_at, source) = session.query_received_timeout(&self.src, timeout).await?;
        ensure!(
            self.packet(&source)
                .is_some_and(|v| v.source == fields.source),
            "Output source differs from port"
        );
        let tap_at = if let Some(addr) = &self.tap {
            let (at, tap) = session.query_received_timeout(addr, timeout).await?;
            ensure!(
                self.packet(&tap).is_some_and(|v| v.tap == fields.tap),
                "Output tap differs from port"
            );
            Some(at)
        } else {
            None
        };
        // Drain the actor through both independent receipts before using
        // its revision, including a peer edit undone during preflight.
        for _ in 0..10 {
            {
                let cache = cache.lock().unwrap();
                ensure!(cache.generation == generation, "Output session changed");
                let cell = cache
                    .cells
                    .get(&self.id)
                    .filter(|c| c.pending)
                    .ok_or_else(|| anyhow::anyhow!("Output refresh interrupted"))?;
                if cell.source_at.is_some_and(|ts| ts >= source_at)
                    && tap_at.is_none_or(|at| cell.tap_at.is_some_and(|ts| ts >= at))
                {
                    ensure!(cell.fields == fields, "Output changed during readback");
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        anyhow::bail!("Output observation incomplete")
    }
}

impl XAirDriver {
    pub(super) async fn write_output(
        &self,
        t: &Target,
        tap: bool,
        value: i32,
        expected: &RouteState,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<u64> {
        let _dispatch = self.bus_dispatch.read().await;
        let _lane = self.output_route_write.lock().await;
        let generation = expected.generation;
        let current = || {
            self.has_xr18_profile()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        ensure!(
            current() && self.output_route(&t.id)? == *expected,
            "Output route changed"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let watch = Watch {
            packets: StdMutex::new(session.subscribe_received_updates()),
        };
        {
            let mut cache = self.output_routes.lock().unwrap();
            ensure!(cache.generation == generation, "Output session changed");
            let cell = cache
                .cells
                .get_mut(&t.id)
                .filter(|c| c.available() && c.revision == expected.revision)
                .ok_or_else(|| anyhow::anyhow!("Output source or tap changed"))?;
            cell.pending = true;
        }
        let _pending = Pending {
            cache: &self.output_routes,
            id: &t.id,
            generation,
        };
        let before = t.read(&session).await?;
        t.confirm(&session, &self.output_routes, generation, before)
            .await?;
        let mut wanted = before;
        let address = if tap {
            wanted.tap = Some(value);
            t.tap
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("No tap for output"))?
        } else {
            wanted.source = Some(value);
            &t.src
        };
        ensure!(current(), "Output session changed");
        watch.check(t, before, before)?;
        {
            let mut cache = self.output_routes.lock().unwrap();
            ensure!(
                cache.generation == generation
                    && cache.cells.get(&t.id).is_some_and(|cell| {
                        cell.writing()
                            && cell.fields == before
                            && cell.revision == expected.revision
                    }),
                "Output source or tap changed"
            );
            if wanted == before {
                cache.cells.get_mut(&t.id).unwrap().pending = false;
                return Ok(expected.revision);
            }
        }
        session
            .send_checked(address, vec![OscType::Int(value)], &|| {
                ensure!(current(), "Output session or access changed");
                watch.check(t, before, before)?;
                let cache = self.output_routes.lock().unwrap();
                ensure!(
                    cache.generation == generation
                        && cache.cells.get(&t.id).is_some_and(|cell| {
                            cell.writing() && cell.revision == expected.revision
                        }),
                    "Output changed before dispatch"
                );
                Ok(())
            })
            .await?;

        let confirmed = async {
            // Aggregate reads have a different OSC address from the leaf we
            // wrote. Require two complete matches, allowing only initial
            // replies showing the exact old port while the desk settles.
            let mut matched = false;
            for wait in [0, 15, 35, 50] {
                if wait > 0 {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                }
                ensure!(current(), "Output session changed");
                let read = t.read(&session).await?;
                if !matched && read == before {
                    continue;
                }
                ensure!(read == wanted, "Output source or tap changed");
                if !matched {
                    matched = true;
                    continue;
                }
                t.confirm(&session, &self.output_routes, generation, wanted)
                    .await?;
                ensure!(current(), "Output session changed");
                let mut cache = self.output_routes.lock().unwrap();
                ensure!(cache.generation == generation, "Output session changed");
                let cell = cache
                    .cells
                    .get_mut(&t.id)
                    .filter(|c| c.writing())
                    .ok_or_else(|| anyhow::anyhow!("Output refresh interrupted"))?;
                watch.check(t, before, wanted)?;
                ensure!(cell.fields == wanted, "Output changed during readback");
                cell.pending = false;
                return Ok(cell.revision);
            }
            anyhow::bail!("Output did not settle")
        }
        .await;
        confirmed.map_err(|e| anyhow::anyhow!("Output unconfirmed. Check the mixer. {e}"))
    }
}
