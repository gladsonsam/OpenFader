use super::prefs::{confirm, parse, Pending, CLOCK_RATE, TIMEOUT};
use super::*;
use openfader_core::destinations::DestinationControl;
use std::sync::atomic::Ordering;

const ADDRESS: &str = CLOCK_RATE.address;

impl XAirDriver {
    pub(super) fn clock_rate_controls(&self) -> Vec<DestinationControl> {
        self.toggle_controls(&CLOCK_RATE, &self.clock_rate)
    }
    pub(super) async fn set_clock_rate_checked(
        &self,
        id: &str,
        value: f32,
        expected: f32,
        snapshot: &[DestinationControl],
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<DestinationControl> {
        anyhow::ensure!(
            id == "clockrate" && (value == 0.0 || value == 1.0),
            "Invalid Clock rate control or value"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.clock_rate_write.lock().await;
        let _dispatch = self.bus_dispatch.write().await;
        let _preamp = self.preamp_write.lock().await;
        let valid = || {
            self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && check()
        };
        anyhow::ensure!(
            valid()
                && snapshot.len() == 1
                && self.clock_rate_controls() == snapshot
                && snapshot[0]
                    .current
                    .as_ref()
                    .is_some_and(|v| v.verified && v.value == expected),
            "Clock rate state or access changed"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        anyhow::ensure!(valid(), "Clock rate session changed");
        let (read_at, reply) = session.query_received_timeout(ADDRESS, TIMEOUT).await?;
        anyhow::ensure!(
            valid()
                && parse(&reply, ADDRESS, 1).is_some_and(|v| v as f32 == expected)
                && self.clock_rate_controls() == snapshot,
            "Clock rate state or access changed"
        );
        if value == expected {
            anyhow::ensure!(valid(), "Clock rate access or session changed");
            {
                let mut c = self.clock_rate.lock().unwrap();
                anyhow::ensure!(
                    c.generation == generation
                        && !c.pending
                        && Some(c.revision) == snapshot[0].revision
                        && c.value == Some(expected as i32)
                        && c.not_before.is_none_or(|floor| read_at >= floor)
                        && c.observed.is_none_or(|prior| read_at >= prior),
                    "Clock rate state changed"
                );
                c.observed = Some(read_at);
                c.not_before = Some(read_at);
            }
            return self.toggle_result(&CLOCK_RATE, &self.clock_rate, value);
        }
        let _main_lane = self.main_mute_write.lock().await;
        let mute = session.query_timeout("/lr/mix/on", TIMEOUT).await?;
        anyhow::ensure!(valid(), "Clock rate access or session changed");
        anyhow::ensure!(
            mute.addr == "/lr/mix/on" && matches!(mute.args.as_slice(), [OscType::Int(0)]),
            "Mute Main LR before changing clock rate"
        );
        anyhow::ensure!(
            self.clock_rate_controls() == snapshot,
            "Clock rate state changed"
        );
        {
            let mut c = self.clock_rate.lock().unwrap();
            anyhow::ensure!(
                c.admits(generation, snapshot[0].revision, expected as i32),
                "Clock rate state changed"
            );
            c.pending = true;
            c.invalidate();
        }
        let mut pending = Pending {
            cache: &self.clock_rate,
            generation,
            confirmed: false,
        };
        let guard = self.session().await?;
        anyhow::ensure!(
            valid()
                && guard
                    .as_ref()
                    .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
            "Clock rate session changed"
        );
        session
            .send_checked(ADDRESS, vec![OscType::Int(value as i32)], &|| {
                anyhow::ensure!(valid(), "Clock rate access or session changed");
                Ok(())
            })
            .await?;
        drop(guard);
        let (received_at, reply) = session.query_received_timeout(ADDRESS, TIMEOUT).await?;
        let current_session = self.session().await?;
        anyhow::ensure!(
            valid()
                && current_session
                    .as_ref()
                    .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session))
                && parse(&reply, ADDRESS, 1) == Some(value as i32),
            "Clock rate result uncertain"
        );
        confirm(
            &self.clock_rate,
            generation,
            value as i32,
            received_at,
            CLOCK_RATE.noun,
        )?;
        pending.confirmed = true;
        if !valid() {
            pending.confirmed = false;
            anyhow::bail!("Clock rate result uncertain");
        }
        drop(pending);
        self.toggle_result(&CLOCK_RATE, &self.clock_rate, value)
    }
}
