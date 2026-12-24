//! Session readiness, generation changes and broadcast ingest lifecycle.
use crate::addrs::dl32s_inputs;
use crate::input::decode_push;
use crate::native::NativeCache;
use crate::preamp::{affects_preamp_binding, routed_preamp_updates};
use crate::telemetry::{
    decode_dynamics_meters, decode_input_meters, decode_rta_bins, rta_enable_from_push,
    rta_selector_from_push, MeterState, RTA_ENABLE_ADDR, RTA_SELECTOR_ADDR,
};
use crate::{addrs, Dl32sDriver};
use openfader_transport::mackie::{MackieSession, PushEvent};
use std::sync::{atomic::Ordering, Arc};
use tokio::sync::{broadcast, MutexGuard};

/// Bulk-state readiness bound: prior hardware runs saw the whole-space
/// push settle tens of seconds after init on a slow path, so 60 s keeps
/// headroom without hanging `Cmd::Connect` forever.
const INITIAL_STATE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Wait until the mixer's initial bulk push has populated the session
/// cache. Sentinel choice is deliberate: CH1 and CH32 mute+fader are
/// verified input leaves at opposite ends of the bulk, so their presence
/// proves both chunks landed; the main fader word proves the master
/// block did (its field domain is unverified, but the word itself is
/// expected in the whole-space push). Returns an `awaiting initial mixer
/// state` error on timeout — never TCP-success with zero audio data.
async fn wait_for_initial_state(session: &MackieSession) -> anyhow::Result<()> {
    let (inputs, main) = (dl32s_inputs(), addrs::dl32s_main());
    let sentinels = [
        ("ch1 mute", inputs, 1, "mute"),
        ("ch1 fader", inputs, 1, "fader"),
        ("ch32 mute", inputs, 32, "mute"),
        ("ch32 fader", inputs, 32, "fader"),
        ("main fader", main, 1, "fader"),
    ]
    .map(|(name, table, channel, key)| (name, table.address(channel, key).expect("table static")));
    let deadline = std::time::Instant::now() + INITIAL_STATE_TIMEOUT;
    loop {
        // Liveness gate (r50): check BEFORE the sentinel-success test so a
        // closed transport can never report ready from stale cache words.
        if !session.is_alive() {
            anyhow::bail!(
                "dl32s: transport closed before initial mixer state arrived; reconnect once the mixer is reachable"
            );
        }
        if sentinels
            .iter()
            .all(|(_, addr)| session.cached(*addr).is_some())
        {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            let missing: Vec<String> = sentinels
                .iter()
                .filter(|(_, addr)| session.cached(*addr).is_none())
                .map(|(name, addr)| format!("{name} ({addr})"))
                .collect();
            anyhow::bail!(
                "dl32s: awaiting initial mixer state: no bulk push for {} after {:?}; reconnect once the mixer is broadcasting",
                missing.join(", "),
                INITIAL_STATE_TIMEOUT
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// The RTA enable word: 0 off, 1 on, anything else unknown.
fn rta_enabled(word: u32) -> Option<bool> {
    (word <= 1).then_some(word == 1)
}

impl Dl32sDriver {
    /// A correlated, read-only device-name query on the existing control TCP
    /// session. A cached main-fader word and a writable TCP buffer cannot
    /// detect a silent/half-open Wi-Fi route. Uses the same captured request
    /// as identification; it never initializes or writes mixer state.
    pub async fn check_control_health(&self) -> anyhow::Result<()> {
        let reply = self
            .session()
            .await?
            .request_general_info(3, openfader_transport::mackie::REQUEST_TIMEOUT)
            .await?;
        anyhow::ensure!(
            reply.body.starts_with(&3u32.to_be_bytes()) && reply.body.len() >= 8,
            "dl32s: invalid control health reply"
        );
        Ok(())
    }

    /// How long this mixer has left a request without any answer.
    pub fn silent_for(&self) -> std::time::Duration {
        self.silence.lock().unwrap().silent_for()
    }

    /// Whether the connection to this mixer is closed. Not known while the
    /// session is in use.
    pub fn connection_ended(&self) -> bool {
        self.session.try_lock().is_ok_and(|session| {
            session.as_ref().is_some_and(|session| !session.is_alive())
        })
    }

    /// The live session, locked for the guard's lifetime.
    pub(super) async fn session(&self) -> anyhow::Result<LiveSession<'_>> {
        let guard = self.session.lock().await;
        let Some(session) = guard.as_ref() else {
            anyhow::bail!("not connected: call connect() first");
        };
        // Liveness gate (r50): a stored session whose transport tasks have
        // finished is a closed TCP connection, not a live desk. Report it as
        // a transport closure (wording avoids the engine's drop-class
        // substrings) so callers reconnect instead of serving stale cache.
        if !session.is_alive() {
            anyhow::bail!(
                "dl32s: transport closed: connection lost; reconnect once the mixer is reachable"
            );
        }
        Ok(LiveSession(guard))
    }
}

/// Session lock guard that holds a connected session.
pub(super) struct LiveSession<'a>(MutexGuard<'a, Option<Arc<MackieSession>>>);

impl std::ops::Deref for LiveSession<'_> {
    type Target = Arc<MackieSession>;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("checked on construction")
    }
}
impl Dl32sDriver {
    pub(super) async fn lifecycle_connect(&self, addr: &str) -> anyhow::Result<()> {
        addrs::model_status("dl32s")?;
        let session = MackieSession::connect(addr).await?;
        crate::native_refresh::register_admission(&session);
        // Readiness gate: the wire init handshake is best-effort and
        // returns once the TCP exchange completes, but the live value
        // space only lands in the push cache as the mixer broadcasts it
        // (bulk chunks arrive seconds later on a slow path). Exposing the
        // session before that serves fabricated snapshot defaults as real
        // state, so wait for the sentinel words before publishing. On
        // timeout the session is closed (transport tasks abort on close /
        // drop) and no ingest task is spawned, so nothing leaks.
        if let Err(e) = wait_for_initial_state(&session).await {
            session.close();
            return Err(e);
        }
        // Desk-broadcast ingest: decode every pushed frame into the stable
        // update channel (one task per connection; it exits when the next
        // connect bumps the generation or the session drops). Mirrors the
        // X-Air session->driver forward path. Type-1 meter blocks ride a
        // separate telemetry branch; `decode_push` never treats them as params.
        // The per-client 307-entry layout preserves the input/RTA prefix
        // (input0..31, RTA62..92), then appends six dynamics words per
        // input, 16 output GR words and two Return compressor triplets.
        // A refused override leaves extended telemetry unavailable while
        // the default input stream can continue.
        if let Err(e) = session
            .request_meter_layout(&openfader_transport::mackie::dl32s_return_comp_meter_addresses())
            .await
        {
            openfader_core::diagnostic!("dl32s: output GR/dynamics/RTA meter layout override failed (input meters continue, extended telemetry unavailable): {e:#}");
        }
        // Re-establish complete values after selecting the 307-word meter
        // layout. Native monolithic sync can contain invalid Bool words;
        // correlated bounded GET replies provide the initialization evidence.
        if let Err(error) = crate::native_refresh::complete_values(&session).await {
            session.close();
            return Err(error.context("dl32s: bounded initial state readback failed"));
        }
        // Liveness recheck (r50): the layout override above awaited two
        // correlated round trips. Recheck BEFORE publishing the session or
        // spawning ingest so a transport that died mid-await never becomes
        // the stored session. Cleanup mirrors the readiness-gate failure:
        // close the local session (aborts transport tasks on close/drop),
        // spawn nothing, assign nothing.
        if !session.is_alive() {
            session.close();
            anyhow::bail!(
                "dl32s: transport closed before initial mixer state arrived; reconnect once the mixer is reachable"
            );
        }
        // Retire the previous session's ingest/cache only after all
        // fallible readiness checks succeed. A failed replacement must
        // leave the retained session's generation and telemetry intact.
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut m) = self.meters.lock() {
            *m = MeterState {
                generation,
                ..MeterState::default()
            };
        }
        // Initial shared-source read: the rig-confirmed initial bulk carries
        // the type-2 addr-22 selector (5000 = Return 1–2). Treated as a
        // source change (fresh settle window) so early frames are never
        // misattributed.
        // Subscribe before sampling the cache so a selector update cannot
        // land between the initial read and the live subscription.
        let session = Arc::new(session);
        let mut rx = session.subscribe_pushes();
        let initial_selector = session.cached_type2(RTA_SELECTOR_ADDR);
        if let Ok(mut s) = self.spectrum.lock() {
            s.generation = generation;
            s.enabled = session.cached_type2(RTA_ENABLE_ADDR).and_then(rta_enabled);
            s.selector = initial_selector;
            s.epoch = generation << 32;
            s.switched_at = Some(std::time::Instant::now());
            s.updated_at = None;
            s.bins_db.clear();
        }
        let tx = self.update_tx.clone();
        let gen = self.generation.clone();
        let meters = self.meters.clone();
        let spectrum = self.spectrum.clone();
        // Seed the read-only native snapshot view from the session's
        // push-only verified stores (covers snapshot pushes that arrived
        // before this subscription; the broadcast channel buffers anything
        // newer until the task below drains it). Verified stores only —
        // own-save optimism never seeds this view.
        let native = self.native.clone();
        if let Ok(mut n) = native.lock() {
            n.seed(generation, &session);
        }
        *self.session.lock().await = Some(session.clone());
        *self.silence.lock().unwrap() = session.silence();
        let live = Arc::downgrade(&session);
        let refresh = self.start_input_refresh(generation);
        tokio::spawn(async move {
            'ingest: loop {
                let pushes = match rx.recv().await {
                    Ok(push) => vec![push],
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        // The session keeps every confirmed value. Take them
                        // all; the pushes that follow are newer or the same.
                        openfader_core::diagnostic!("dl32s: missed {missed} mixer messages; taking the confirmed state again");
                        let Some(session) = live.upgrade() else {
                            break;
                        };
                        session.confirmed_as_pushes()
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                for push in pushes {
                    if gen.load(Ordering::Acquire) != generation {
                        break 'ingest;
                    }
                    if let PushEvent::Rejected {
                        value_type,
                        start,
                        count,
                    } = push
                    {
                        refresh.repair(value_type, start, count);
                        continue;
                    }
                    if matches!(push, PushEvent::SnapshotRecall(_)) {
                        refresh.everything();
                    }
                    // Passive shared-source tracking (no writes): a
                    // type-2 push covering addr 22 reselects the source —
                    // clear the cache, bump the epoch, restart the
                    // settle window.
                    let selector = rta_selector_from_push(&push);
                    let enabled = rta_enable_from_push(&push).map(rta_enabled);
                    if selector.is_some() || enabled.is_some() {
                        if let Ok(mut s) = spectrum.lock() {
                            if s.generation == generation
                                && (selector.is_some_and(|sel| s.selector != Some(sel))
                                    || enabled.is_some_and(|value| s.enabled != value))
                            {
                                if let Some(sel) = selector {
                                    s.selector = Some(sel);
                                }
                                if let Some(value) = enabled {
                                    s.enabled = value;
                                }
                                s.epoch += 1;
                                s.bins_db.clear();
                                s.updated_at = None;
                                s.switched_at = Some(std::time::Instant::now());
                            }
                        }
                    }
                    if let Some(levels) = decode_input_meters(&push) {
                        if let Ok(mut m) = meters.lock() {
                            m.generation = generation;
                            m.updated_at = Some(std::time::Instant::now());
                            m.levels = levels;
                            // A legacy input-only shape cannot retain output GR,
                            // and a shorter/invalid frame withdraws previous
                            // processor data.
                            let outputs = crate::output_meters::decode(&push);
                            m.outputs_at = outputs.is_some().then(std::time::Instant::now);
                            m.outputs = outputs.unwrap_or_default();
                            let frames = decode_dynamics_meters(&push);
                            m.dynamics_at = frames.is_some().then(std::time::Instant::now);
                            m.dynamics = frames.unwrap_or_default();
                        }
                        // The explicit frame carries RTA after the 62-word strip
                        // prefix. Legacy 60-word frames supply input IN only;
                        // their output aliases must never be labelled DL32S.
                        // Short shapes and transition/invalid bins withdraw RTA.
                        let bins = decode_rta_bins(&push);
                        if let Ok(mut s) = spectrum.lock() {
                            if s.generation == generation {
                                s.updated_at = bins.is_some().then(std::time::Instant::now);
                                s.bins_db = bins.unwrap_or_default();
                            }
                        }
                        continue;
                    }
                    // Read-only native snapshot tracking: genuine desk
                    // recall/rename pushes update the view (received
                    // marks PARTIAL observed metadata — even a bare
                    // recall with no names proves only the last
                    // reported recall, never a full inventory). No
                    // param fanout: `decode_push` already maps these to
                    // nothing, and this view is sampled by the engine
                    // ticker, never fanned out as strip updates. The
                    // inside-lock generation check closes the
                    // seed race: a stale task that passed the outer
                    // check above must not write into the newer
                    // session's view.
                    if !crate::native::ingest_native(&native, generation, &push) {
                        break 'ingest;
                    }
                    let refresh_preamp = affects_preamp_binding(&push);
                    let mut updates = Vec::new();
                    if refresh_preamp {
                        let Some(session) = live.upgrade() else {
                            break 'ingest;
                        };
                        updates.extend(routed_preamp_updates(&session, &push));
                    }
                    for update in decode_push(push).into_iter().chain(updates) {
                        let _ = tx.send(update);
                    }
                }
            }
        });
        crate::native_library::start_inventory_load(
            session,
            self.native.clone(),
            self.generation.clone(),
            generation,
        );
        *self.addr.lock().await = Some(addr.to_string());
        Ok(())
    }

    pub(super) async fn lifecycle_disconnect(&self) -> anyhow::Result<()> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.input_refresh.lock().unwrap().take();
        if let Some(session) = self.session.lock().await.take() {
            session.close();
        }
        *self.silence.lock().unwrap() = Arc::default();
        *self.addr.lock().await = None;
        if let Ok(mut m) = self.meters.lock() {
            *m = MeterState {
                generation: m.generation,
                ..MeterState::default()
            };
        }
        if let Ok(mut s) = self.spectrum.lock() {
            s.updated_at = None;
            s.bins_db.clear();
        }
        // The last desk must not survive disconnect: the private
        // generation tag and the view reset together (the engine emits
        // `unavailable`, never stale slots; the getter would withhold a
        // mismatched generation either way).
        if let Ok(mut n) = self.native.lock() {
            *n = NativeCache::default();
        }
        Ok(())
    }
}
