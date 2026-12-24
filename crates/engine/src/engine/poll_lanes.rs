//! Poll lanes operations.

use super::*;

/// Longer than the delay and jitter of a usable network.
pub(super) const SETTLE_DELAY: Duration = Duration::from_millis(600);

/// More strips than a wide screen shows.
pub(super) const MOST_SHOWN: usize = 32;

impl Engine {
    /// Levels and mutes of the strips on a screen, in turn.
    pub(super) fn pop_shown_batch(&self, driver: &str, k: usize) -> Vec<(u16, String)> {
        if k == 0 {
            return Vec::new();
        }
        let mut shown: std::collections::BTreeSet<u16> = {
            let clients = self.clients.read().unwrap();
            let shown = self.shown.read().unwrap();
            shown
                .iter()
                .filter(|(client, _)| clients.contains_key(*client))
                .flat_map(|(_, strips)| strips.iter().copied())
                .collect()
        };
        if shown.is_empty() {
            return Vec::new();
        }
        // The main fader stands beside them.
        let topo = self.driver_topology(driver);
        shown.extend(
            topo.iter()
                .find(|family| family.kind == StripKind::Main)
                .map(|family| family.first as u16),
        );
        let list: Vec<_> = self
            .core_poll_list(driver)
            .into_iter()
            .filter(|(ch, id)| is_core_id(id, true) && shown.contains(ch))
            .collect();
        let dropped = self.param_dropped.read().unwrap();
        (0..k.min(list.len()))
            .map(|_| {
                let at = self.shown_cursor.fetch_add(1, Ordering::Relaxed) as usize;
                list[at % list.len()]
            })
            .filter(|(_, id)| !dropped.contains(&(driver.to_string(), id.to_string())))
            .map(|(ch, id)| (ch, id.to_string()))
            .collect()
    }

    pub(super) fn queue_strip_repair(&self, ch: u16) {
        let driver = self.active_driver();
        let list = self.static_poll_list(&driver);
        let mut queue = self.focus_queue.write().unwrap();
        Self::queue_missing(
            &mut queue,
            &driver,
            list.iter().filter(|(strip, _)| *strip == ch),
        );
    }

    /// Append the reads that are not already waiting.
    pub(super) fn queue_missing<'a>(
        queue: &mut VecDeque<(String, u16, String, String)>,
        driver: &str,
        reads: impl Iterator<Item = &'a (u16, &'static str)>,
    ) {
        let missing: Vec<_> = {
            let mut waiting: HashSet<(u16, &str)> = queue
                .iter()
                .filter(|(d, ..)| d == driver)
                .map(|(_, ch, id, _)| (*ch, id.as_str()))
                .collect();
            reads.filter(|(ch, id)| waiting.insert((*ch, *id))).collect()
        };
        queue.extend(
            missing
                .into_iter()
                .map(|(ch, id)| (driver.to_string(), *ch, id.to_string(), String::new())),
        );
    }

    /// Read a control again shortly after its last live write. Each further
    /// write moves the read back, so a drag costs one extra query.
    pub(super) fn settle_read(&self, ch: u16, param: &str) {
        if self.active_drv().readback_confirms_writes() {
            self.settle_reads
                .lock()
                .unwrap()
                .insert((ch, param.to_string()), Instant::now() + SETTLE_DELAY);
        }
    }

    /// The settle reads that are due. The caller has to do them.
    pub(super) fn take_settled(&self) -> Vec<(u16, String)> {
        let now = Instant::now();
        let mut due = Vec::new();
        self.settle_reads.lock().unwrap().retain(|key, at| {
            let waiting = *at > now;
            if !waiting {
                due.push(key.clone());
            }
            waiting
        });
        due
    }

    /// Move the settle reads that are due to the front of the focus lane.
    pub(super) fn queue_settled(&self, driver: &str) {
        let due = self.take_settled();
        if due.is_empty() {
            return;
        }
        let mut queue = self.focus_queue.write().unwrap();
        queue.retain(|(d, ch, id, _)| {
            d != driver || !due.iter().any(|(c, param)| c == ch && param == id)
        });
        for (ch, param) in due {
            queue.push_front((driver.to_string(), ch, param, String::new()));
        }
    }

    // ================= R2: pipelined poller =================

    /// Visible-group lane: (strip, param) pairs serving the currently
    /// visible strips' EQ/dyn/sends first (R2 priority lane between focus
    /// and background). One full sweep per focus (then disarms, see
    /// `prio_armed`); `k` caps the take; the cursor round-robins within
    /// the sweep.
    pub(super) fn pop_visible_batch(&self, driver: &str, k: usize) -> Vec<(u16, String)> {
        if k == 0
            || (!self.drv(driver).prio_always_armed() && !self.prio_armed.load(Ordering::Relaxed))
        {
            return Vec::new();
        }
        let vis = self.visible.read().unwrap().clone();
        if vis.is_empty() {
            return Vec::new();
        }
        let list = self.visible_poll_list(driver, &vis);
        if list.is_empty() {
            return Vec::new();
        }
        let dropped = self.param_dropped.read().unwrap();
        let mut out = Vec::new();
        let mut skips = 0usize;
        while out.len() < k && skips <= list.len() {
            let i = self.prio_cursor.fetch_add(1, Ordering::Relaxed) as usize % list.len();
            // Sweep wrap (index 0 after serving ≥1 entry): the one-shot
            // boost is done, disarm and yield to the background.
            let taken = self.prio_taken.fetch_add(1, Ordering::Relaxed);
            if i == 0 && taken > 0 {
                self.prio_armed.store(false, Ordering::Relaxed);
                if !self.drv(driver).prio_always_armed() {
                    break;
                }
            }
            let (ch, id) = &list[i];
            if dropped.contains(&(driver.to_string(), id.to_string())) {
                skips += 1;
                continue;
            }
            skips = 0;
            out.push((*ch, id.to_string()));
        }
        out
    }

    /// The next setting of an open strip that the search for changes cannot
    /// see. `tick` counts up and picks the place in the round.
    pub(super) fn next_unseen(&self, driver: &str, tick: u64) -> Option<(u16, String)> {
        let provider = self.drv(driver);
        let params = provider.unseen_params();
        if params.is_empty() {
            return None;
        }
        let topo = self.driver_topology(driver);
        let reg = self.registry(driver);
        let dropped = self.param_dropped.read().unwrap();
        let mut list = Vec::new();
        for &ch in self.visible.read().unwrap().iter() {
            let Some(fam) = topo.iter().find(|family| family.contains(usize::from(ch))) else {
                continue;
            };
            for &id in params {
                if reg
                    .find(id)
                    .is_none_or(|def| provider.param_applies_at(def, fam, StripId(ch)))
                    && !dropped.contains(&(driver.to_string(), id.to_string()))
                {
                    list.push((ch, id));
                }
            }
        }
        let at = (tick % list.len().max(1) as u64) as usize;
        list.get(at).map(|(ch, id)| (*ch, id.to_string()))
    }

    /// Cached visible-group poll list: visible strips × driver caps
    /// filtered to EQ/dyn/sends ids + scopes. Rebuilt when the visible
    /// set or driver changes.
    pub(super) fn visible_poll_list(&self, driver: &str, vis: &[u16]) -> Vec<(u16, &'static str)> {
        {
            let cache = self.poll_visible.read().unwrap();
            if let Some((d, v, list)) = cache.as_ref() {
                if d == driver && v == vis {
                    return list.clone();
                }
            }
        }
        let topo = self.driver_topology(driver);
        let caps = self.driver_capabilities(driver);
        let reg = self.registry(driver);
        let provider = self.drv(driver);
        let family_of = |ch: u16| topo.iter().find(|family| family.contains(usize::from(ch)));
        let mut out = Vec::new();
        for &ch in vis {
            let Some(fam) = family_of(ch) else {
                continue;
            };
            for id in &caps {
                if !is_priority_id(id)
                    || provider.param_loads_later(id) && vis.first() != Some(&ch)
                {
                    continue;
                }
                let scoped = reg
                    .find(id)
                    .map(|def| provider.param_applies_at(def, fam, StripId(ch)))
                    .unwrap_or(true);
                if !scoped {
                    continue;
                }
                out.push((ch, *id));
            }
        }
        *self.poll_visible.write().unwrap() = Some((driver.to_string(), vis.to_vec(), out.clone()));
        out
    }

    /// Cached essentials poll list: every strip × fader/mute/name/pan/
    /// color (caps + scopes filtered, like the static list) plus provider
    /// `solo` backstop ids (same rule as
    /// [`Engine::static_poll_list`]). ~150 pairs on a full-size desk (vs ~2.2k
    /// background): the always-fresh lane for the values every bank
    /// renders, so a reconnected app is desk-fresh in seconds without
    /// waiting out the background sweep. Built once per connection.
    /// Drop-class errors only SKIP
    /// entries at drain time.
    pub(super) fn core_poll_list(&self, driver: &str) -> Vec<(u16, &'static str)> {
        {
            let cache = self.poll_core.read().unwrap();
            if let Some(v) = cache.get(driver) {
                return v.clone();
            }
        }
        let topo = self.driver_topology(driver);
        let caps = self.driver_capabilities(driver);
        let reg = self.registry(driver);
        let provider = self.drv(driver);
        let mut out = Vec::new();
        for fam in &topo {
            for s in fam.first..fam.first + fam.count {
                for id in &caps {
                    if !is_essentials_id(id) {
                        continue;
                    }
                    let scoped = reg
                        .find(id)
                        .map(|def| provider.param_applies_at(def, fam, StripId(s as u16)))
                        .unwrap_or(true);
                    if !scoped {
                        continue;
                    }
                    out.push((s as u16, *id));
                }
                // Solo rides the essentials lane as its own id (same rule
                // as the static list, see `static_poll_list`).
                for id in self.drv(driver).essentials_extra_ids(fam.kind) {
                    out.push((s as u16, id));
                }
            }
        }
        self.poll_core
            .write()
            .unwrap()
            .insert(driver.to_string(), out.clone());
        out
    }

    /// Next `k` essentials entries (round-robin; drop-class pairs skipped in
    /// place). The lane never disarms, it is the perpetual fast path for
    /// fader/mute/name/pan/color/solo, so the background reservation in
    /// [`Engine::poll_tick`] is what keeps the background sweep alive.
    pub(super) fn pop_core_batch(&self, driver: &str, k: usize) -> Vec<(u16, String)> {
        if k == 0 {
            return Vec::new();
        }
        let list = self.core_poll_list(driver);
        if list.is_empty() {
            return Vec::new();
        }
        let searched = self.search_works.load(Ordering::Acquire)
            == self.connection_gen.load(Ordering::Acquire);
        let dropped = self.param_dropped.read().unwrap();
        let mut out = Vec::new();
        let mut skips = 0usize;
        while out.len() < k && skips <= list.len() {
            let i = self.core_cursor.fetch_add(1, Ordering::Relaxed) as usize % list.len();
            let (ch, id) = &list[i];
            if dropped.contains(&(driver.to_string(), id.to_string()))
                // The search for changes finds these soon enough.
                || searched && matches!(*id, "name" | "color")
            {
                skips += 1;
                continue;
            }
            skips = 0;
            out.push((*ch, id.to_string()));
        }
        out
    }
}

/// R2 visible-lane priority ids: EQ + dynamics + sends (+HPF). Everything
/// else drains on the background lane.
pub(super) fn is_priority_id(id: &str) -> bool {
    id == "eq_on"
        || id.starts_with("eq")
        || id.starts_with("gate_")
        || id.starts_with("comp_")
        || id.starts_with("send")
        || id.starts_with("aux")
        || id.starts_with("fx")
        || id.starts_with("hpf")
}

/// R2 focus core ids: the mixer strip essentials (`fader`+`mute` first
/// wave, `name`+`pan` second, see [`Engine::request_focus`]). `first`
/// selects the fader/mute wave; `false` the name/pan wave.
pub(super) fn is_core_id(id: &str, first: bool) -> bool {
    if first {
        id == "fader" || id == "mute"
    } else {
        id == "name" || id == "pan" || id == "balance"
    }
}

/// Whether more of this number makes a channel or a send louder.
pub(super) fn is_level(param: &str) -> bool {
    param == "fader" || param == "gain" || param.ends_with("trim") || param.ends_with("_level")
}

/// Safe recall order for full-plane scene params: input stage first
/// (gain → HPF), then gate → comp → EQ → sends, then placement/look.
/// Faders/mutes/names ride outside this order (fade block + name block).
pub(super) fn safe_order_key(id: &str) -> (u8, u8, &str) {
    let lane = if matches!(
        id,
        "source_a" | "source_b" | "source_select" | "wing:source_mode" | "wing:source_link"
    ) {
        1u8
    } else if [
        "gain",
        "trim",
        "phantom",
        "polarity",
        "delay_on",
        "delay_ms",
        "wing:delay_unit",
        "wing:delay_value",
        "wing:input_balance",
    ]
    .contains(&id)
    {
        2u8
    } else if id.starts_with("hpf") || id.starts_with("wing:hcf_") || id.starts_with("wing:filter_")
    {
        3
    } else if id.starts_with("gate_") || id == "wing:gate_model" {
        4
    } else if id.starts_with("comp_") || id == "wing:comp_model" {
        5
    } else if id == "eq_on" || id.starts_with("eq") {
        6
    } else if id.starts_with("send") || id.starts_with("aux") || id.starts_with("fx") {
        7
    } else if id == "link" || id == "pan" || id == "balance" || id == "wing:width" {
        8
    } else {
        9
    };
    let priority = match id {
        "gate_mode" | "comp_mode" | "eq_mode" | "wing:gate_model" | "wing:comp_model" | "wing:delay_unit" | "wing:filter_model" => 0,
        "delay_on" | "hpf_on" | "wing:hcf_on" | "wing:filter_on" | "wing:source_mode" => 2,
        // A subgroup switch needs its send tap set first.
        _ if id.ends_with("_grpon") => 2,
        // Linking two strips centers their balance.
        "link" => 0,
        _ => 1,
    };
    (lane, priority, id)
}
