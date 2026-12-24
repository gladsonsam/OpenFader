//! Poll reads operations.

use super::*;

/// A read that failed rests this long before the mixer is asked again.
const READ_REST: Duration = Duration::from_secs(15);

/// Longer each time the mixer leaves the same read without an answer.
fn read_rest(strikes: u8) -> Duration {
    READ_REST * (1u32 << strikes.saturating_sub(POLL_TIMEOUT_STRIKES).min(2))
}

impl Engine {
    pub(super) fn note_read_ok(&self, driver: &str, ch: u16, param: &str) {
        self.read_failures
            .write()
            .unwrap()
            .remove(&(driver.to_string(), ch, param.to_string()));
    }

    /// The mixer answered others, but not this one however often it was asked.
    /// It rests, so that the reads after it do not wait for it.
    pub(super) fn rest_read(&self, driver: &str, ch: u16, param: &str) {
        let mut failures = self.read_failures.write().unwrap();
        let key = (driver.to_string(), ch, param.to_string());
        let (strikes, retry) = failures.entry(key).or_insert((0, Instant::now()));
        *strikes = strikes.saturating_add(1).max(POLL_TIMEOUT_STRIKES);
        *retry = Instant::now() + read_rest(*strikes);
    }

    pub(super) fn note_read_error(
        &self,
        driver: &str,
        ch: u16,
        param: &str,
        error: &anyhow::Error,
    ) {
        let transient_preamp = self.drv(driver).preamp_invalidation_fields(true).contains(&param)
            && (is_timeout_error(error) || error.to_string().contains("changed"));
        if !transient_preamp && !is_unsupported_error(error) {
            return;
        }
        let mut failures = self.read_failures.write().unwrap();
        let (strikes, retry) = failures
            .entry((driver.to_string(), ch, param.to_string()))
            .or_insert((0, Instant::now()));
        *strikes = strikes.saturating_add(1);
        if transient_preamp && *strikes < POLL_TIMEOUT_STRIKES {
            drop(failures);
            let mut queue = self.focus_queue.write().unwrap();
            if !queue.iter().any(|(d, c, id, _)| d == driver && *c == ch && id == param) {
                queue.push_front((driver.into(), ch, param.into(), String::new()));
            }
            return;
        }
        if !is_timeout_error(error) || *strikes >= POLL_TIMEOUT_STRIKES {
            let rest = if is_timeout_error(error) {
                read_rest(*strikes)
            } else {
                READ_REST
            };
            *retry = Instant::now() + rest;
            openfader_core::diagnostic!(
                "engine: {driver} strip {ch} {param}: {error}; retry in {rest:?} (capability retained)"
            );
        }
    }

    /// Whether this read failed before and rests now.
    pub(super) fn read_rests(&self, driver: &str, ch: StripId, param: &str) -> bool {
        self.read_failures
            .read()
            .unwrap()
            .get(&(driver.to_string(), ch.0, param.to_string()))
            .is_some_and(|(_, retry)| *retry > Instant::now())
    }

    /// A read that nobody waits for. It leaves out what the mixer did not
    /// answer a short time ago, so that others do not wait for it.
    pub(super) async fn read_unless_resting(
        &self,
        driver: &str,
        ch: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        if self.read_rests(driver, ch, param) {
            anyhow::bail!("read in scoped retry cooldown");
        }
        self.read_param(driver, ch, param).await
    }

    /// Read one catalogue param from the named driver. This always asks: an
    /// edit or a save must not fail because an earlier read got no answer.
    pub(super) async fn read_param(
        &self,
        driver: &str,
        ch: StripId,
        param: &str,
    ) -> anyhow::Result<ParamValue> {
        // Solo is a poll-set id, not a catalogue param (no `get_param`
        // arm serves it): drivers with solo state answer the bank read
        // directly; the rest stay honestly unsupported.
        let drv = self.drv(driver);
        if group_updates::master_field(param).is_some() {
            let index = u8::try_from(ch.0)?;
            return tokio::time::timeout(drv.initial_read_timeout(), async {
                match param {
                    "_main_fader" => drv.get_main_fader().await.map(ParamValue::Float),
                    "_main_mute" => drv.get_main_mute().await.map(ParamValue::Bool),
                    "_bus_fader" => drv.get_bus_fader(index).await.map(ParamValue::Float),
                    "_bus_mute" => drv.get_bus_mute(index).await.map(ParamValue::Bool),
                    "_subgroup_fader" => drv.get_subgroup_fader(index).await.map(ParamValue::Float),
                    "_subgroup_mute" => drv.get_subgroup_mute(index).await.map(ParamValue::Bool),
                    _ => anyhow::bail!("unknown master"),
                }
            })
            .await?;
        }
        if param == "_mute_group" {
            return drv
                .get_mute_group_verified(ch.0 as u8)
                .await
                .map(ParamValue::Bool);
        }
        if param == "_mute_group_name" {
            return drv
                .get_mute_group_name(ch.0 as u8)
                .await
                .map(ParamValue::Text);
        }
        if let Some(group) = param.strip_prefix("_mg").and_then(|g| g.parse::<u8>().ok()) {
            return drv
                .get_mute_group_assign_verified(ch, group - 1)
                .await
                .map(ParamValue::Bool);
        }
        // Solo is a poll-set id, not a catalogue param (no `get_param`
        // arm serves it): drivers with solo state answer the bank read
        // directly; the rest stay honestly unsupported.
        if param == "solo" {
            return drv.get_solo_verified(ch).await.map(ParamValue::Bool);
        }
        drv.get_param(ch, param).await
    }

    /// One poller tick: yield to any in-flight write first (MR1 write
    /// priority), then drain one focus entry, else read the next (strip,
    /// param) in round-robin order; broadcast a diff frame on change, or
    /// drop the param on unsupported/unknown/timeout reads. Drop-class
    /// pairs are skipped in place (cursor already advanced) so a dropout
    /// costs one tick, not a rebuild.
    ///
    /// Legacy single-step: the background task runs [`Engine::poll_tick`]
    /// (R2 pipelining); this stays as the exact one-query-per-call path
    /// for tests.
    #[cfg(test)]
    pub(super) async fn poll_once(&self) {
        if Self::poller_yields(self.writes_in_flight.load(Ordering::Relaxed)) {
            self.poll_skips.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let driver = self.active_driver();
        if let Some((ch, param)) = self.pop_focus(&driver) {
            self.poll_read(&driver, ch, &param).await;
            return;
        }
        let list = self.static_poll_list(&driver);
        if list.is_empty() {
            return;
        }
        let i = self.poll_cursor.fetch_add(1, Ordering::Relaxed) as usize % list.len();
        let (ch, param) = &list[i];
        if self
            .param_dropped
            .read()
            .unwrap()
            .contains(&(driver.clone(), param.to_string()))
        {
            return;
        }
        self.poll_read(&driver, *ch, param).await;
    }

    /// Read one (channel, param) and broadcast the diff frame on change.
    #[cfg(test)]
    pub(super) async fn poll_read(&self, driver: &str, ch: u16, param: &str) {
        let started = Instant::now();
        let generation = self.connection_gen.load(Ordering::Acquire);
        match self.read_unless_resting(driver, StripId(ch), param).await {
            Ok(pv) => {
                self.note_read_ok(driver, ch, param);
                if self.connection_gen.load(Ordering::Acquire) == generation {
                    self.apply_received(ch, param, &pv, Instant::now(), Some(started));
                }
            }
            Err(e) => {
                self.note_read_error(driver, ch, param, &e);
            }
        }
    }

    /// Handle one poll-read error: unknown/unsupported params drop from the
    /// poll set at once (rebroadcasting `caps` once); QUERY TIMEOUTS drop
    /// only after [`POLL_TIMEOUT_STRIKES`] consecutive timeouts with no
    /// success in between, one lost datagram on venue wifi must not evict
    /// a live param (eviction also flips `caps.unsupported`, hiding the
    /// control until reconnect). Everything else keeps polling silently.
    /// Returns true when the param was dropped.
    #[cfg(test)]
    pub(super) async fn note_poll_error(
        &self,
        driver: &str,
        param: &str,
        e: &anyhow::Error,
    ) -> bool {
        if !is_unsupported_error(e) {
            return false;
        }
        if is_timeout_error(e) {
            let strikes = {
                let mut pending = self.poll_timeouts.write().unwrap();
                let c = pending
                    .entry((driver.to_string(), param.to_string()))
                    .or_insert(0);
                *c = c.saturating_add(1);
                *c
            };
            if strikes < POLL_TIMEOUT_STRIKES {
                return false;
            }
            self.poll_timeouts
                .write()
                .unwrap()
                .remove(&(driver.to_string(), param.to_string()));
        }
        let fresh = {
            let mut dropped = self.param_dropped.write().unwrap();
            dropped.insert((driver.to_string(), param.to_string()))
        };
        if fresh {
            self.broadcast(self.caps_message());
        }
        fresh
    }

    /// Clear consecutive-timeout strikes after a successful read: a desk
    /// that answers again is alive and must never be evicted.
    #[cfg(test)]
    pub(super) fn note_poll_ok(&self, driver: &str, param: &str) {
        self.poll_timeouts
            .write()
            .unwrap()
            .remove(&(driver.to_string(), param.to_string()));
    }
}

/// Drop-class poll errors: the param has no wire address on this driver
/// (unknown/unsupported) or the desk never answers (timeouts). Everything
/// else, empty sim slots (`no value yet`), unpushed dl32s cache
/// (`no value pushed yet`), own-write-pending dl32s words with no desk
/// proof (`no desk-confirmed value yet`), `not connected`, transient
/// I/O, keeps polling.
pub(super) fn is_unsupported_error(e: &anyhow::Error) -> bool {
    let m = format!("{e:#}");
    m.contains("not supported") || m.contains("unknown param") || m.contains("timed out")
}

/// Timeout-class poll errors (a subset of [`is_unsupported_error`]): the
/// desk never answered. Transient on wifi, [`Engine::note_poll_error`]
/// evicts only after [`POLL_TIMEOUT_STRIKES`] in a row.
pub(super) fn is_timeout_error(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("timed out")
}

/// Connection-fill priority only; steady-state polling retains its lanes.
pub(super) fn initial_load_priority(id: &str) -> u8 {
    match id {
        "fader" => 0,
        "mute" | "pan" | "balance" => 1,
        "name" | "color" | "icon" => 2,
        id if id.starts_with("eq") || id.starts_with("hpf_") => 4,
        _ => 5,
    }
}

/// R2 essentials-lane ids: strip basics + pan + look. Everything deeper
/// rides focus (visible strips) or the background sweep, see
/// [`Engine::core_poll_list`].
pub(super) fn is_essentials_id(id: &str) -> bool {
    matches!(id, "fader" | "mute" | "name" | "pan" | "balance" | "color")
}

pub(super) use crate::local_library::param_value_json;
