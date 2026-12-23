//! Poll tick operations.

use super::poll_lanes::SETTLE_DELAY;
use super::*;

/// While every client is quiet, one tick in this many reads in the background.
const QUIET_POLL_EVERY: u64 = 10;

impl Engine {
    /// One pipelined poller tick (R2): up to `effective_inflight` driver
    /// queries per tick, strict lanes (focus > visible-group one-shot >
    /// essentials > background), results applied in batch order. At default
    /// inflight 1 this is exactly `Engine::poll_once`'s budget with the
    /// lanes interleaved; `Engine::poll_once` itself is untouched (exact
    /// legacy single-step for tests).
    ///
    /// Fairness: the essentials cursor round-robins without end, so a
    /// perpetual essentials lane would starve the background sweep forever.
    /// The background therefore keeps one slot every `max(2, n)` ticks, at
    /// xair/sim n=4 that is 20 q/s, exactly the pre-lane steady-state
    /// background rate, while the essentials lane takes the other ~60 q/s
    /// (≈2-3 s per sweep of the ~150 fader/mute/name/pan/color/solo pairs).
    /// At n=1 whole ticks alternate (lanes one tick, background the next).
    ///
    /// Public so integration tests and diagnostics can drive (and time)
    /// the poller deterministically; the background task calls this every
    /// `poll_interval`.
    pub async fn poll_tick(self: &Arc<Self>) {
        if self.reads_suspended.load(Ordering::Acquire) {
            return;
        }
        if self.hydrating.load(Ordering::Acquire) != 0 {
            return self.read_settled().await;
        }
        let generation = self.connection_gen.load(Ordering::Acquire);
        if Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed)) {
            self.poll_skips.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self.routing_dirty.swap(false, Ordering::AcqRel) {
            self.broadcast(self.routing_message().await);
        }
        let driver = self.active_driver();
        let n = self.effective_inflight(&driver);
        if self.repair_dirty.swap(false, Ordering::AcqRel) {
            let mut list = self.static_poll_list(&driver);
            let drv = self.drv(&driver);
            list.sort_by_key(|(_, id)| (drv.param_loads_later(id), initial_load_priority(id)));
            let mut queue = self.focus_queue.write().unwrap();
            Self::queue_missing(&mut queue, &driver, list.iter());
            openfader_core::diagnostic!("engine: {driver} reconciliation queued {} keys; regular query budget, no snapshot reset", list.len());
        }
        self.finish_reread(&driver);
        self.queue_settled(&driver);
        let mut batch: Vec<(u16, String)> = Vec::with_capacity(n);
        if n > 0 {
            if let Some(read) = self.sync_state.lock().unwrap().master_recovery.as_mut()
                .and_then(master_recovery::MasterRecovery::next_read)
            {
                batch.push(read);
            }
        }
        let focus_limit = self.drv(&driver).poll_focus_limit(n);
        while batch.len() < focus_limit {
            match self.pop_focus(&driver) {
                Some(e) => batch.push(e),
                None => break,
            }
        }
        // The mixer reports its changes. What the poller only looks at once
        // more can wait while nobody looks.
        if batch.is_empty()
            && self.all_quiet()
            && !self
                .quiet_tick
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(QUIET_POLL_EVERY)
        {
            return;
        }
        // Everything that was not asked for is read again elsewhere.
        let rechecked = self.drv(&driver).reports_can_get_lost();
        if batch.len() < n && !rechecked {
            // Lanes with guaranteed background progress: the background
            // keeps one slot every max(2, n) ticks; the visible one-shot
            // boost takes the next share, the perpetual essentials lane the
            // rest. At n=1 this alternates whole ticks (lanes, background,
            // …); at n=4 the background keeps 1 slot in 4 (20 q/s, the
            // pre-lane steady-state rate) while the lanes take ~60 q/s.
            // Without the reservation the perpetual essentials lane would
            // starve the background sweep forever (its cursor wraps without
            // end, like the visible lane's did).
            let remaining = n - batch.len();
            let t = self.lane_tick.fetch_add(1, Ordering::Relaxed);
            let bg_share = self.drv(&driver).poll_bg_share(n, t, remaining);
            let mut rest = remaining - bg_share;
            if rest > 0 {
                if let Some(unseen) = self.next_unseen(&driver, t) {
                    batch.push(unseen);
                    rest -= 1;
                }
            }
            let vis = self.pop_visible_batch(&driver, self.drv(&driver).poll_visible_take(rest));
            rest -= vis.len();
            batch.extend(vis);
            let shown = self.pop_shown_batch(&driver, self.drv(&driver).poll_shown_take(rest));
            rest -= shown.len();
            batch.extend(shown);
            batch.extend(self.pop_core_batch(&driver, rest));
        }
        if batch.len() < n && !rechecked {
            let list = self.static_poll_list(&driver);
            if !list.is_empty() {
                let dropped = self.param_dropped.read().unwrap();
                let mut skips = 0usize;
                while batch.len() < n && skips <= list.len() {
                    let i = self.poll_cursor.fetch_add(1, Ordering::Relaxed) as usize % list.len();
                    let (ch, id) = &list[i];
                    if dropped.contains(&(driver.clone(), id.to_string())) {
                        skips += 1;
                        continue;
                    }
                    skips = 0;
                    batch.push((*ch, id.to_string()));
                }
            }
        }
        if batch.is_empty() {
            if rechecked {
                self.poll_fx().await;
            }
            return;
        }
        let t0 = Instant::now();
        let unanswered = self.poll_reads(&driver, generation, batch).await;
        if self.connection_gen.load(Ordering::Acquire) != generation {
            return;
        }
        self.ask_again(&driver, unanswered);
        // Adaptive pipelining: EMA of the batch wall time.
        let dt_us = t0.elapsed().as_micros() as u64;
        let prev = self.rtt_ema_us.load(Ordering::Relaxed);
        let ema = if prev == 0 {
            dt_us
        } else {
            (prev * 3 + dt_us) / 4
        };
        self.rtt_ema_us.store(ema, Ordering::Relaxed);
        self.poll_fx().await;
    }

    /// A value nobody has yet must not wait for the next full round because a
    /// reply got lost. After a few losses the read rests and leaves the queue.
    fn ask_again(&self, driver: &str, unanswered: Vec<(u16, String)>) {
        let cache = self.param_cache.read().unwrap();
        let mut queue = self.focus_queue.write().unwrap();
        for (ch, id) in unanswered {
            let known = cache.get(&ch).is_some_and(|values| values.contains_key(&id));
            if !known && !queue.iter().any(|(d, c, p, _)| d == driver && *c == ch && *p == id) {
                queue.push_back((driver.to_string(), ch, id, String::new()));
            }
        }
    }

    async fn poll_fx(&self) {
        if self
            .fx_tick
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(FX_POLL_EVERY)
        {
            self.fx_refresh_one().await;
        }
    }

    /// Read these at the same time and return the ones that got no answer.
    async fn poll_reads(
        self: &Arc<Self>,
        driver: &str,
        generation: u64,
        batch: Vec<(u16, String)>,
    ) -> Vec<(u16, String)> {
        let mut set = tokio::task::JoinSet::new();
        for (ch, param) in batch {
            let engine = Arc::clone(self);
            let driver = driver.to_owned();
            set.spawn(async move {
                let started = Instant::now();
                let result = engine.read_param(&driver, StripId(ch), &param).await;
                if engine.connection_gen.load(Ordering::Acquire) != generation {
                    return None;
                }
                match result {
                    Ok(pv) => {
                        engine.note_read_ok(&driver, ch, &param);
                        engine.apply_received(ch, &param, &pv, Instant::now(), Some(started));
                        None
                    }
                    Err(e) => {
                        engine.note_read_error(&driver, ch, &param, &e);
                        is_timeout_error(&e).then_some((ch, param))
                    }
                }
            });
        }
        let mut unanswered = Vec::new();
        while let Some(read) = set.join_next().await {
            unanswered.extend(read.ok().flatten());
        }
        unanswered
    }

    /// While the mixer is loaded the poller rests, but a control that was
    /// just moved must not wait for the end of the load to show its value.
    async fn read_settled(self: &Arc<Self>) {
        let due = self.take_settled();
        if due.is_empty() {
            return;
        }
        let generation = self.connection_gen.load(Ordering::Acquire);
        let driver = self.active_driver();
        for (ch, param) in self.poll_reads(&driver, generation, due).await {
            self.settle_reads
                .lock()
                .unwrap()
                .entry((ch, param))
                .or_insert_with(|| Instant::now() + SETTLE_DELAY);
        }
    }
}
