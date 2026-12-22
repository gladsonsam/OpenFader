//! Ordered, per-return source and trim observations. The two selectors and
//! USB trim belong to the same strip, including when USB is dormant.
use super::*;
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const TIMEOUT: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReturnReview {
    pub route: ReturnRoute,
    pub trim_db: f32,
    pub generation: u64,
    pub revision: u64,
}

#[derive(Default)]
struct Row {
    revision: u64,
    // A valid trim move does not change the USB playback destination.
    selector_revision: u64,
    pair: Option<u8>,
    bank: Option<u8>,
    trim: Option<f32>,
    at: Option<Instant>,
    refresh_sent: bool,
}

#[derive(Default)]
pub(crate) struct Cache {
    generation: u64,
    rows: BTreeMap<u16, Row>,
    received: Arc<Notify>,
}

// A cancelled or unacknowledged datagram can still have reached the desk.
// Never replay it or let an unchanged cache authorize the same review again.
pub(super) struct Pending<'a> {
    driver: &'a XAirDriver,
    strip: StripId,
    review: ReturnReview,
    pub(super) sent: bool,
}

impl<'a> Pending<'a> {
    pub(super) fn new(driver: &'a XAirDriver, strip: StripId, review: ReturnReview) -> Self {
        Self {
            driver,
            strip,
            review,
            sent: false,
        }
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.sent {
            return;
        }
        let mut cache = self.driver.return_reviews.lock().unwrap();
        if cache.current(self.strip) != Some(self.review) {
            // A newer observation or session already superseded this guard.
            return;
        }
        cache.rows.insert(
            self.strip.0,
            Row {
                revision: self.review.revision.wrapping_add(1),
                selector_revision: self.review.revision.wrapping_add(1),
                refresh_sent: true,
                ..Row::default()
            },
        );
        cache.received.notify_waiters();
        drop(cache);
        let _ = self.driver.update_tx.send(openfader_core::ParamUpdate {
            received_at: Instant::now(),
            strip: self.strip,
            param: "_routing_dirty".into(),
            value: ParamValue::Bool(true),
        });
    }
}

impl Cache {
    pub(crate) fn reset(&mut self, generation: u64) {
        self.generation = generation;
        self.rows.clear();
        self.received.notify_waiters();
    }

    pub(crate) fn invalidate(&mut self, generation: u64) {
        if self.generation == generation {
            for row in self.rows.values_mut() {
                *row = Row {
                    revision: row.revision.wrapping_add(1),
                    selector_revision: row.selector_revision.wrapping_add(1),
                    ..Row::default()
                };
            }
            self.received.notify_waiters();
        }
    }

    fn current(&self, strip: StripId) -> Option<ReturnReview> {
        let row = self.rows.get(&strip.0)?;
        Some(ReturnReview {
            route: ReturnRoute {
                usb_pair: row.pair?,
                bank: row.bank?,
            },
            trim_db: row.trim?,
            generation: self.generation,
            revision: row.revision,
        })
    }

    // A monitor mix reads both selectors directly. Track intervening
    // ownership changes without adding a requirement for a USB trim read.
    pub(crate) fn selector_revision(&self, strip: StripId) -> u64 {
        self.rows
            .get(&strip.0)
            .map_or(0, |row| row.selector_revision)
    }

    pub(crate) fn selectors(&self, strip: StripId) -> Option<(ReturnRoute, u64)> {
        Some((
            self.current(strip)?.route,
            self.rows.get(&strip.0)?.selector_revision,
        ))
    }

    pub(crate) fn observe(
        &mut self,
        msg: &OscMessage,
        at: Instant,
        generation: u64,
    ) -> Option<StripId> {
        if generation != self.generation {
            return None;
        }
        let strip = changed_strip(&msg.addr)?;
        let row = self.rows.entry(strip.0).or_default();
        let old = (row.pair, row.bank, row.trim);
        let pair = |args: &[OscType]| match args {
            [OscType::Int(n)] => u8::try_from(*n).ok().filter(|v| *v < USB_PAIR_COUNT),
            _ => None,
        };
        let bank = |args: &[OscType]| match args {
            [OscType::Int(n @ 0..=1)] => Some(*n as u8),
            _ => None,
        };
        let args = msg.args.as_slice();
        match msg.addr.rsplit('/').next()? {
            "rtnsrc" => row.pair = pair(args),
            "rtnsw" => row.bank = bank(args),
            "rtntrim" => row.trim = input::return_trim_from_msg(msg).ok(),
            "config" => {
                row.pair = match args {
                    [OscType::String(_), OscType::Int(_), value] => {
                        pair(std::slice::from_ref(value))
                    }
                    _ => None,
                }
            }
            "preamp" => {
                (row.trim, row.bank) = match args {
                    [OscType::Float(v), value] => (
                        input::return_trim_db(*v).ok(),
                        bank(std::slice::from_ref(value)),
                    ),
                    _ => (None, None),
                };
            }
            _ => return None,
        }
        row.at = Some(at);
        self.received.notify_waiters();
        // First samples establish a baseline. A lost value revokes that
        // baseline, even when the next packet restores the old value.
        let selector_changed =
            (old.0.is_some() && old.0 != row.pair) || (old.1.is_some() && old.1 != row.bank);
        if selector_changed {
            row.selector_revision = row.selector_revision.wrapping_add(1);
        }
        if selector_changed || (old.2.is_some() && old.2 != row.trim) {
            row.revision = row.revision.wrapping_add(1);
            // Conflicting aggregate/leaf replies must not keep scheduling
            // another routing poll. Unsolicited pushes still request refresh.
            if !std::mem::replace(&mut row.refresh_sent, true) {
                return Some(strip);
            }
        }
        None
    }
}

impl XAirDriver {
    pub(crate) fn require_return_review(&self, strip: StripId, review: ReturnReview) -> Result<()> {
        let mut cache = self.return_reviews.lock().unwrap();
        ensure!(
            self.supports_return_routing()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == review.generation
                && cache.current(strip) == Some(review),
            "Stereo return changed. Reopen the control."
        );
        cache
            .rows
            .get_mut(&strip.0)
            .context("Incomplete stereo return.")?
            .refresh_sent = false;
        Ok(())
    }

    async fn read_return(
        &self,
        strip: StripId,
        session: &OscSession,
        root: &str,
        generation: u64,
    ) -> Result<ReturnReview> {
        let pair = format!("{root}/config/rtnsrc");
        let bank = format!("{root}/preamp/rtnsw");
        let trim = format!("{root}/preamp/rtntrim");
        let ((a, pair), (b, bank), (c, trim)) = tokio::try_join!(
            session.query_received_timeout(&pair, TIMEOUT),
            session.query_received_timeout(&bank, TIMEOUT),
            session.query_received_timeout(&trim, TIMEOUT),
        )?;
        let route = ReturnRoute {
            usb_pair: input::source_selector(&pair, i32::from(USB_PAIR_COUNT - 1))? as u8,
            bank: input::source_selector(&bank, i32::from(BANK_COUNT - 1))? as u8,
        };
        let trim_db = input::return_trim_from_msg(&trim)?;
        let state = self
            .observed_return(strip, generation, a.max(b).max(c))
            .await?;
        ensure!(
            state.route == route && state.trim_db == trim_db,
            "Stereo return changed during readback."
        );
        Ok(state)
    }

    async fn observed_return(
        &self,
        strip: StripId,
        generation: u64,
        end: Instant,
    ) -> Result<ReturnReview> {
        let received = self.return_reviews.lock().unwrap().received.clone();
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let next = received.notified();
                tokio::pin!(next);
                next.as_mut().enable();
                {
                    let cache = self.return_reviews.lock().unwrap();
                    ensure!(
                        cache.generation == generation,
                        "Stereo return session changed."
                    );
                    if cache
                        .rows
                        .get(&strip.0)
                        .and_then(|r| r.at)
                        .is_some_and(|at| at >= end)
                    {
                        return cache.current(strip).context("Incomplete stereo return.");
                    }
                }
                next.await;
            }
        })
        .await
        .context("Missing stereo return observation.")?
    }

    // Parent and leaf replies use independent OSC addresses. The ordered
    // observer decodes both typed parents and bumps the revision even if a
    // newer packet restores a missing or contradictory value.
    async fn confirm_return(
        &self,
        strip: StripId,
        session: &OscSession,
        root: &str,
        expected: ReturnReview,
    ) -> Result<()> {
        let config = format!("{root}/config");
        let preamp = format!("{root}/preamp");
        let ((a, _), (b, _)) = tokio::try_join!(
            session.query_received_timeout(&config, TIMEOUT),
            session.query_received_timeout(&preamp, TIMEOUT),
        )?;
        ensure!(
            self.observed_return(strip, expected.generation, a.max(b))
                .await?
                == expected,
            "Stereo return disagrees with its source or trim."
        );
        self.require_return_review(strip, expected)
    }

    pub async fn return_review(&self, strip: StripId) -> Result<ReturnReview> {
        let root = self.return_route_root(strip)?;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let before = self.read_return(strip, &session, &root, generation).await?;
        ensure!(
            self.read_return(strip, &session, &root, generation).await? == before,
            "Stereo return changed during review."
        );
        self.confirm_return(strip, &session, &root, before).await?;
        Ok(before)
    }

    /// Permit a delayed pre-write observation only until the first
    /// confirmation. Never repeat a write, even when the result is unclear.
    pub(super) async fn settle_return(
        &self,
        strip: StripId,
        session: &OscSession,
        root: &str,
        before: ReturnReview,
        desired: ReturnReview,
    ) -> Result<()> {
        let mut confirmed = false;
        for _ in 0..4 {
            let read = self
                .read_return(strip, session, root, before.generation)
                .await?;
            if read == desired {
                if confirmed {
                    return self.confirm_return(strip, session, root, read).await;
                }
                confirmed = true;
            } else if read != before || confirmed {
                break;
            }
        }
        anyhow::bail!("Source or trim did not settle. Check the mixer.")
    }
}
