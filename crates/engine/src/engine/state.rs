//! State operations.

use super::*;

impl Engine {
    /// Last cached observed value for a strip field, without querying the mixer.
    pub fn cached_param_json(&self, key: &str, field: &str) -> Option<Value> {
        let driver = self.active_driver();
        let topology = self.driver_topology(&driver);
        let index = openfader_core::strip_index_for_key(&topology, key)?;
        let ch = u16::try_from(index).ok()?;
        let cache = self.param_cache.read().unwrap();
        cache.get(&ch)?.get(field).cloned()
    }

    /// Full `state` event for the active driver, optionally tagged with the
    /// mutation writer (`by` is `None` for snapshots).
    pub(super) async fn state_message(&self, by: Option<&str>) -> Event {
        let main_fader = self.active_main_fader().await;
        self.state_message_with(by, main_fader).await
    }

    async fn state_message_with(&self, by: Option<&str>, main_fader: Option<f32>) -> Event {
        let name = self.active_driver();
        let strips = snapshot_strips(&*self.drv(&name)).await;
        Event::State {
            output_meter_targets: self.drv(&name).output_meter_targets(),
            driver: name,
            strips,
            main_fader,
            by: by.map(str::to_string),
            repeats_params: false,
        }
    }

    /// The state as observed. Rows are asked for only while one is missing,
    /// such as right after a write.
    pub(super) async fn known_state_message(&self) -> Event {
        match self.observed_state_message(None) {
            Event::State { strips, .. } if strips.is_empty() => self.state_message(None).await,
            state => state,
        }
    }

    /// Collect the writer-tagged `state` broadcast for `out` (flushed after
    /// the unicast reply, mirroring the relay socket order).
    pub(super) async fn push_state_with_by(&self, by: &str, out: &mut Vec<Event>) {
        if self.active_drv().mutation_state_from_observations() {
            out.push(self.observed_state_message(Some(by)));
        } else {
            out.push(self.state_message(Some(by)).await);
        }
    }

    /// `push_state_with_by` after a strip write. The write cannot move the main
    /// fader, so the last confirmed value stands and a drag costs no extra
    /// query. Without one, the desk is asked as usual.
    ///
    /// Where `param` and `params` already carry every value the write moved,
    /// the state goes only to clients that did not say they follow those.
    pub(super) async fn push_state_after_strip(
        &self,
        ch: u16,
        field: &str,
        members: &[StripId],
        by: &str,
        out: &mut Vec<Event>,
    ) {
        let follows = |all: bool| {
            let clients = self.clients.read().unwrap();
            if all {
                clients.values().all(|e| e.strip_params)
            } else {
                clients.values().any(|e| e.strip_params)
            }
        };
        let covered = follows(false) && self.params_cover_write(ch, field, members);
        if covered && follows(true) {
            return;
        }
        let drv = self.active_drv();
        let known = self.confirmed_main_fader(&drv.topology(), ch);
        if known.is_none() || drv.mutation_state_from_observations() {
            self.push_state_with_by(by, out).await;
        } else {
            out.push(self.state_message_with(Some(by), known).await);
        }
        if let Some(Event::State { repeats_params, .. }) = out.last_mut() {
            *repeats_params = covered;
        }
    }

    /// Whether every strip this write moves is read back and reported through
    /// `param` or `params`. A linked partner the driver does not read back
    /// still needs the state.
    fn params_cover_write(&self, ch: u16, field: &str, members: &[StripId]) -> bool {
        let peers = self.active_drv().linked_readbacks(StripId(ch), field);
        !members.is_empty() && members.iter().all(|member| {
            member.0 == ch || peers.iter().any(|(peer, id)| peer == member && id == field)
        })
    }

    /// The main fader as last read, unless `ch` is the main strip itself or a
    /// main fader command was sent after that read.
    fn confirmed_main_fader(&self, topology: &[openfader_core::StripFamily], ch: u16) -> Option<f32> {
        let family = topology
            .iter()
            .find(|family| family.kind == openfader_core::StripKind::Main)?;
        if family.contains(usize::from(ch)) {
            return None;
        }
        let main = u16::try_from(family.first).ok()?;
        let sync = self.sync_state.lock().unwrap();
        let at = |ch: u16, field: &str| {
            sync.received
                .get(&(ch, field.to_string()))
                .map(|(at, _)| *at)
        };
        if at(main, "fader")? <= at(0, "_main_fader").unwrap_or(sync.epoch) {
            return None;
        }
        let cache = self.param_cache.read().unwrap();
        let value = cache.get(&main)?.get("fader")?.as_f64()? as f32;
        value.is_finite().then_some(value)
    }

    /// Project confirmed values only: refresh_param evicts unconfirmed writes.
    /// An incomplete cache emits no legacy rows; descriptor-driven clients
    /// preserve topology and receive individual observed parameter events.
    pub(super) fn observed_state_message(&self, by: Option<&str>) -> Event {
        let name = self.active_driver();
        let driver = self.drv(&name);
        let topology = driver.topology();
        let cache = self.param_cache.read().unwrap();
        let strips = topology
            .iter()
            .flat_map(|family| family.first..family.first + family.count)
            .map(|index| {
                let ch = u16::try_from(index).ok()?;
                let values = cache.get(&ch)?;
                let fader = values.get("fader")?.as_f64()? as f32;
                if !fader.is_finite() {
                    return None;
                }
                Some(crate::protocol::StateStrip {
                    ch,
                    key: openfader_core::strip_key_for_index(&topology, index),
                    name: values.get("name")?.as_str()?.to_owned(),
                    fader,
                    muted: values.get("mute")?.as_bool()?,
                })
            })
            .collect::<Option<Vec<_>>>()
            .filter(|strips| strips.len() == driver.strip_count())
            .unwrap_or_default();
        let main = topology
            .iter()
            .find(|family| family.kind == openfader_core::StripKind::Main);
        let main_fader = main
            .and_then(|family| u16::try_from(family.first).ok())
            .and_then(|ch| cache.get(&ch))
            .and_then(|values| values.get("fader"))
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .filter(|value| value.is_finite());
        Event::State {
            output_meter_targets: driver.output_meter_targets(),
            driver: name,
            strips,
            main_fader,
            by: by.map(str::to_owned),
            repeats_params: false,
        }
    }

    /// Write-priority decision (MR1): the poller skips its tick while any
    /// command is inside [`apply`](Engine::apply) (`writes_in_flight > 0`).
    /// Pure function so the latency test can assert the rule directly.
    pub(super) fn poller_yields(writes_in_flight: u64) -> bool {
        writes_in_flight > 0
    }

    /// Monotonic engine clock in ms since [`Engine::new`] (source of the
    /// `t_ms` field in binary meter frames). Wraps at ~49.7 days; clients
    /// must treat it as monotonic-per-connection, not wall time.
    pub fn now_ms(&self) -> u32 {
        self.boot.elapsed().as_millis() as u32
    }

    /// Poller ticks skipped while a write was in flight (diagnostic for
    /// the MR1 latency test: proves the yield path executes).
    pub fn poll_skips(&self) -> u64 {
        self.poll_skips.load(Ordering::Relaxed)
    }

    /// This client's binary-meter preference (set by [`Cmd::Hello`]).
    /// Adapters read it after every inbound command to pick the `Meters`/`Gr`
    /// encoding; unknown clients read `false` (JSON).
    pub fn client_binary_meters(&self, id: &str) -> bool {
        self.clients
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.binary_meters)
    }

    /// Whether this client reads output levels as binary frames.
    pub fn client_binary_outputs(&self, id: &str) -> bool {
        self.clients
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.binary_outputs)
    }

    /// Whether this client reads several `params` events from one message.
    pub fn client_joined_params(&self, id: &str) -> bool {
        self.clients
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.joined_params)
    }

    /// Detach a client by id (adapter path: the inbound or sender task owns
    /// no [`ClientHandle`]). Idempotent, like [`ClientHandle::detach`].
    pub async fn detach_client(&self, id: &str) {
        self.remove_client(id);
        self.finish_due_signals().await;
    }
}

pub(super) async fn snapshot_strips(d: &dyn DynDriver) -> Vec<crate::protocol::StateStrip> {
    let topo = d.topology();
    match d.snapshot().await {
        Ok(snap) => snap
            .strips
            .iter()
            .map(|s| crate::protocol::StateStrip {
                ch: s.id.0,
                key: openfader_core::strip_key_for_index(&topo, s.id.0 as usize),
                name: s.name.clone(),
                fader: s.fader,
                muted: s.mute,
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}
