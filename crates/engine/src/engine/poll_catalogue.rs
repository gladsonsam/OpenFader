//! Poll catalogue operations.

use super::*;
use futures::FutureExt;

impl Engine {
    /// Full param-cache snapshot: one `params` event per channel that has
    /// any cached value (unicast to newly attached clients).
    pub(super) fn params_snapshot(&self) -> Vec<Event> {
        let driver = self.active_driver();
        let topo = self.driver_topology(&driver);
        let cache = self.param_cache.read().unwrap();
        let mut chs: Vec<u16> = cache.keys().copied().collect();
        chs.sort_unstable();
        chs.into_iter()
            .filter_map(|ch| {
                let values = cache.get(&ch)?;
                if values.is_empty() {
                    return None;
                }
                Some(Event::Params {
                    ch,
                    values: values
                        .iter()
                        .filter(|(k, _)| !k.starts_with('_'))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                    key: openfader_core::strip_key_for_index(&topo, ch as usize),
                    // Snapshot of the verified-only cache: every emitted key
                    // is explicitly marked `verified`. Absent/unknown is
                    // NEVER verified, the field is optional only for
                    // backward compatibility with old frames.
                    authority: Some(
                        values
                            .keys()
                            .filter(|k| !k.starts_with('_'))
                            .map(|k| (k.clone(), "verified".to_string()))
                            .collect(),
                    ),
                })
            })
            .collect()
    }

    /// Our own changes that the mixer did not report back yet, as they were
    /// sent. A newcomer has no other way to know them.
    pub(super) fn sent_params(&self, sync: &SyncState) -> Vec<Event> {
        let driver = self.active_drv();
        if driver.readback_confirms_writes() {
            return Vec::new();
        }
        let cache = self.param_cache.read().unwrap();
        let mut rows = BTreeMap::<u16, BTreeMap<String, Value>>::new();
        for ((ch, param), written) in &sync.unconfirmed {
            if *written < sync.epoch
                || param.starts_with('_')
                || cache.get(ch).is_some_and(|values| values.contains_key(param))
            {
                continue;
            }
            let sent = self.read_param(driver.name(), StripId(*ch), param).now_or_never();
            if let Some(Ok(value)) = sent {
                rows.entry(*ch).or_default().insert(param.clone(), param_value_json(&value));
            }
        }
        rows.into_iter()
            .map(|(ch, values)| Event::Params {
                ch,
                key: self.active_strip_key(ch),
                authority: Some(
                    values.keys().map(|id| (id.clone(), "accepted".to_string())).collect(),
                ),
                values,
            })
            .collect()
    }

    /// Round-robin poll list for one driver: every strip of every topology
    /// family crossed with the driver's supported catalogue ids, filtered
    /// by catalogue scopes (DCA strips get fader/mute/name/color only) and
    /// minus dropped pairs. Strip-major: every param of strip N precedes
    /// strip N+1, so one strip's whole set arrives as a block. Built on the
    /// cached static list (zero per-tick allocation in the poller).
    /// Test helper (the poller uses the static list directly).
    #[cfg(test)]
    pub(super) async fn poll_list(&self, driver: &str) -> Vec<(u16, String)> {
        let dropped = self.param_dropped.read().unwrap();
        self.static_poll_list(driver)
            .into_iter()
            .filter(|(_, id)| {
                !id.starts_with('_')
                    && *id != "rtnsw"
                    && !dropped.contains(&(driver.to_string(), id.to_string()))
            })
            .map(|(ch, id)| (ch, id.to_string()))
            .collect()
    }

    /// Cached static poll list: topology × capabilities × scopes, built
    /// once per connection. Drop-class filtering happens at drain time.
    pub(super) fn static_poll_list(&self, driver: &str) -> Vec<(u16, &'static str)> {
        {
            let cache = self.poll_static.read().unwrap();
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
                    let scoped = reg
                        .find(id)
                        .map(|def| provider.param_applies_at(def, fam, StripId(s as u16)))
                        .unwrap_or(true);
                    if !scoped {
                        continue;
                    }
                    out.push((s as u16, *id));
                }
                // Solo rides the poll set as its own id (never a catalogue
                // param, a solosw bank has no per-strip query address,
                // so it can never enter `caps`): strips carrying the
                // extra id re-read the bank via `get_solo`
                // (`read_param` routes it). Appended to the strip's own block, so the list
                // stays strip-major. This is the desk→app backstop for
                // solos the live ingest never saw (attach gaps, dropped
                // broadcasts); the ingest is the fast path.
                for id in self.drv(driver).essentials_extra_ids(fam.kind) {
                    out.push((s as u16, id));
                }
            }
        }
        for (ch, id) in self.drv(driver).static_extra_rows(&topo) {
            out.push((ch, id));
        }
        out.sort_by_key(|(ch, _)| *ch);
        self.poll_static
            .write()
            .unwrap()
            .insert(driver.to_string(), out.clone());
        out
    }

    /// Move `chs` to the front of the poll queue (the `focus` command,
    /// attributed to `writer`). Most-recent-first: pending entries for the
    /// focused strips are dropped (a new focus supersedes older ones, this
    /// also de-duplicates floods) and the fresh set is pushed at the FRONT
    /// in catalogue order, so it drains before everything queued before.
    /// The queue is capped (~4 sweeps, oldest dropped from the back). A
    /// detached client's pending focus is dropped with it (see
    /// [`Engine::remove_client`]).
    ///
    /// Drain order is core-first across the whole focused set: pass 1 queues
    /// `fader`+`mute` of every strip (a 16-strip mixer bank is fader-live
    /// after ~32 ticks ≈ 1.6 s at the 20 q/s budget instead of waiting out
    /// a full strip-major catalogue sweep), pass 2 `name`+`pan`, pass 3 the
    /// remaining scoped ids in catalogue order. A single-strip focus still
    /// drains as one unbroken block ahead of the background sweep.
    ///
    /// R2: the focused strips also become the visible set (capped at 16,
    /// most-recent-first) backing the poller's visible-group lane
    /// (EQ/dyn/sends of visible strips ahead of the background sweep).
    pub(super) fn request_focus(&self, writer: &str, chs: &[u16]) {
        self.queue_focus(writer, chs, false);
    }

    /// As [`Self::request_focus`], after everything that waits already. The
    /// strips do not become the visible set.
    pub(super) fn focus_behind(&self, writer: &str, chs: &[u16]) {
        self.queue_focus(writer, chs, true);
    }

    /// Whether what this client looks at is read after what others look at: it
    /// cannot change the whole mixer, and somebody who can is here.
    pub(super) fn reads_behind(&self, writer: &str) -> bool {
        let clients = self.clients.read().unwrap();
        let full = |id: &str| {
            let policy = clients.get(id).map(|client| &client.policy);
            policy.is_none_or(|policy| policy.allow_shared_change().is_ok())
        };
        !full(writer) && clients.keys().any(|id| full(id))
    }

    fn queue_focus(&self, writer: &str, chs: &[u16], behind: bool) {
        let driver = self.active_driver();
        let nstrips = self.driver_strips(&driver);
        let valid: Vec<u16> = chs
            .iter()
            .copied()
            .filter(|c| (*c as usize) < nstrips)
            .collect();
        let dropped = self.param_dropped.read().unwrap();
        let ids: Vec<String> = self
            .driver_capabilities(&driver)
            .iter()
            .filter(|id| !dropped.contains(&(driver.clone(), id.to_string())))
            .map(|s| s.to_string())
            .collect();
        drop(dropped);
        // Use the same kind and family scopes as the background poll.
        let topo = self.driver_topology(&driver);
        let reg = self.registry(&driver);
        let provider = self.drv(&driver);
        let family_of = |ch: u16| topo.iter().find(|family| family.contains(usize::from(ch)));
        let cache = self.param_cache.read().unwrap();
        let mut q = self.focus_queue.write().unwrap();
        let ahead = if behind {
            q.retain(|(_, _, _, asked)| asked != writer);
            std::mem::take(&mut *q)
        } else {
            q.retain(|(d, c, _, _)| d != &driver || !chs.contains(c));
            Default::default()
        };
        // Core-first drain order (three push waves; each wave pushes its
        // strips back-to-front so the queue head ends up in `chs` order):
        // fader+mute for every strip, then name+pan, then the rest.
        for &ch in chs.iter().rev() {
            if (ch as usize) >= nstrips {
                continue;
            }
            let Some(fam) = family_of(ch) else {
                continue;
            };
            let mut scoped: Vec<&String> = ids
                .iter()
                .filter(|id| {
                    !is_core_id(id, true)
                        && !is_core_id(id, false)
                        && reg
                            .find(id)
                            .map(|def| provider.param_applies_at(def, fam, StripId(ch)))
                            .unwrap_or(true)
                })
                .collect();
            // What the page does not have yet comes before a second look.
            let known = cache.get(&ch);
            scoped.sort_by_key(|id| known.is_some_and(|values| values.contains_key(*id)));
            for id in scoped.iter().rev() {
                q.push_front((driver.clone(), ch, (*id).clone(), writer.to_string()));
            }
        }
        for wave in [&["pan", "balance", "name"][..], &["mute", "fader"]] {
            for &ch in chs.iter().rev() {
                if (ch as usize) >= nstrips {
                    continue;
                }
                let Some(fam) = family_of(ch) else {
                    continue;
                };
                for id in wave.iter().rev() {
                    let supported = reg
                        .find(id)
                        .is_none_or(|def| provider.param_applies_at(def, fam, StripId(ch)));
                    if supported && ids.iter().any(|s| s == id) {
                        q.push_front((driver.clone(), ch, id.to_string(), writer.to_string()));
                    }
                }
            }
        }
        if behind {
            let own = std::mem::replace(&mut *q, ahead);
            q.extend(own);
        }
        let max = 4 * nstrips * ids.len().max(1);
        while q.len() > max {
            q.pop_back();
        }
        drop(q);
        drop(cache);
        // R2 visible set: most-recent focused strips first, capped at 16.
        // Re-arms the one-shot visible boost (one full sweep of the new
        // set's EQ/dyn/sends, then the background owns the wire again).
        if !valid.is_empty() && !behind {
            let fresh = {
                let vis = self.visible.read().unwrap().clone();
                let mut fresh: Vec<u16> = valid;
                fresh.extend(vis.iter().copied());
                fresh.dedup();
                fresh.truncate(16);
                fresh
            };
            *self.visible.write().unwrap() = fresh;
            self.prio_cursor.store(0, Ordering::Relaxed);
            self.prio_taken.store(0, Ordering::Relaxed);
            self.prio_armed.store(true, Ordering::Relaxed);
        }
    }

    /// What the open strip waits for because the load left it out. These few go
    /// together: a page must not fill one step of the poller after the other.
    pub(super) fn take_opened(&self, driver: &str) -> Vec<(u16, String)> {
        let Some(open) = self.visible.read().unwrap().first().copied() else {
            return Vec::new();
        };
        let drv = self.drv(driver);
        let cache = self.param_cache.read().unwrap();
        let known = cache.get(&open);
        let mut taken = Vec::new();
        self.focus_queue.write().unwrap().retain(|(d, ch, id, _)| {
            let own = d == driver
                && *ch == open
                && drv.param_loads_later(id)
                && !known.is_some_and(|values| values.contains_key(id));
            if own {
                taken.push((*ch, id.clone()));
            }
            !own
        });
        let dropped = self.param_dropped.read().unwrap();
        taken.retain(|(_, id)| !dropped.contains(&(driver.to_string(), id.clone())));
        taken
    }

    /// Pop the next focus entry for `driver`, skipping stale entries and
    /// params dropped since they were queued.
    pub(super) fn pop_focus(&self, driver: &str) -> Option<(u16, String)> {
        let dropped = self.param_dropped.read().unwrap();
        let mut q = self.focus_queue.write().unwrap();
        while let Some((d, ch, param, _)) = q.pop_front() {
            if d != driver {
                continue;
            }
            if dropped.contains(&(d, param.clone())) {
                continue;
            }
            return Some((ch, param));
        }
        None
    }
}
