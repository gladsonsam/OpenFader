//! Background control ingest, telemetry fan-out, polling, and lock-sweep task wiring.

use super::*;

pub(super) mod feedback;

/// Smallest change worth sending: one step of the finest readout.
const VISIBLE_DB: f32 = 0.1;
/// Clients drop a value they have not heard about for 500 ms.
const VALUE_REFRESH: Duration = Duration::from_millis(250);

/// Most desk updates applied before their events go out.
const INBOUND_BATCH: usize = 64;

/// Rows last sent for one per-channel meter family.
#[derive(Default)]
struct ValueFeed<const N: usize> {
    sent: HashMap<u16, [f32; N]>,
    at: Option<Instant>,
}

impl<const N: usize> ValueFeed<N> {
    /// Channels that were sent and have no value now.
    fn lost(&mut self, rows: &[(u16, [f32; N])]) -> Vec<u16> {
        let mut lost = Vec::new();
        self.sent.retain(|ch, _| {
            let live = rows.iter().any(|(row, _)| row == ch);
            if !live {
                lost.push(*ch);
            }
            live
        });
        lost
    }

    /// Rows to send, or None when nothing moved and no refresh is due.
    fn moved(&mut self, rows: &[(u16, [f32; N])], refresh: bool) -> Option<Vec<(u16, [f32; N])>> {
        let all = refresh || self.at.is_none_or(|at| at.elapsed() >= VALUE_REFRESH);
        let moved: Vec<_> = rows
            .iter()
            .filter(|(ch, values)| {
                all || self.sent.get(ch).is_none_or(|sent| {
                    sent.iter()
                        .zip(values)
                        .any(|(a, b)| (a - b).abs() >= VISIBLE_DB)
                })
            })
            .copied()
            .collect();
        if moved.is_empty() {
            return None;
        }
        if all {
            self.at = Some(Instant::now());
        }
        self.sent.extend(moved.iter().copied());
        Some(moved)
    }
}

impl Engine {
    pub(super) fn ensure_tasks(self: &Arc<Self>) {
        if self.tasks_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.me.set(Arc::downgrade(self));
        // R2 desk-broadcast ingest: drivers that publish desk-originated
        // mix-surface updates (another client's moves, echoed to every
        // subscriber) get one task each, apply them to the param cache
        // live as `params` diffs, no poll-sweep wait. While another driver
        // is active, a driver's updates never touch the cache.
        for name in self.driver_order.clone() {
            self.watch_mixer_name(&name);
            let Some(mut rx) = self.drv(&name).subscribe_updates() else {
                continue;
            };
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                loop {
                    let update = match rx.recv().await {
                        Ok(u) => u,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            if let Some(engine) = weak.upgrade() {
                                openfader_core::diagnostic!(
                                    "engine: {name} control update lagged {n}; repair queued"
                                );
                                engine.repair_dirty.store(true, Ordering::Release);
                            }
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    };
                    // One mixer message can carry several values, and a linked
                    // edit several messages. Let the ready ones join.
                    tokio::task::yield_now().await;
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    let mut batch = vec![update];
                    while batch.len() < INBOUND_BATCH {
                        match rx.try_recv() {
                            Ok(update) => batch.push(update),
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => {
                                openfader_core::diagnostic!(
                                    "engine: {name} control update lagged {n}; repair queued"
                                );
                                engine.repair_dirty.store(true, Ordering::Release);
                            }
                            Err(_) => break,
                        }
                    }
                    engine.apply_inbound_batch(&name, batch);
                }
            });
        }
        // Param-plane poller: pipelined batch per tick (R2; one query per
        // tick at default inflight 1, more when configured), diff
        // broadcasts on change, caps updates on unsupported-dropout.
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            let interval = self.poll_interval;
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(interval);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    match weak.upgrade() {
                        Some(engine) => {
                            engine.poll_tick().await;
                            // What somebody asked for does not wait.
                            if engine.focus_queue.read().unwrap().is_empty()
                                && engine.hydrating.load(Ordering::Acquire) == 0
                            {
                                engine.rest_unseen().await;
                            }
                        }
                        None => break,
                    }
                }
            });
        }
        // The second look at values whose change reports can get lost.
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut state = recheck::Recheck::default();
                let mut tick = tokio::time::interval(recheck::RECHECK_TICK);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    match weak.upgrade() {
                        Some(engine) => {
                            engine.recheck_tick(&mut state);
                            engine.rest_unseen().await;
                        }
                        None => break,
                    }
                }
            });
        }
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut state = changes::ChangeWatch::default();
                let mut tick = tokio::time::interval(changes::CHANGE_TICK);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    match weak.upgrade() {
                        Some(engine) => {
                            engine.change_tick(&mut state);
                            engine.rest_unseen().await;
                        }
                        None => break,
                    }
                }
            });
        }
        // Expiry sweeper: releases + broadcasts expired pins so an idle
        // session still notifies siblings, and prunes detached mailboxes.
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            let interval =
                (self.lock_ttl / 2).clamp(Duration::from_millis(50), Duration::from_secs(5));
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(interval);
                loop {
                    tick.tick().await;
                    match weak.upgrade() {
                        Some(engine) => {
                            engine.prune_closed();
                            engine.processor_groups.expire(engine.connection_gen.load(Ordering::Acquire));
                            engine.local_groups.expire(engine.connection_gen.load(Ordering::Acquire));
                            engine.monitor_groups.lock().unwrap().expire(engine.connection_gen.load(Ordering::Acquire));
                            engine.mix_drafts.expire();
                            engine.gain_reviews.expire(engine.connection_gen.load(Ordering::Acquire));
                            engine.input_links.expire(engine.connection_gen.load(Ordering::Acquire));
                            engine.setup_actions.expire(engine.connection_gen.load(Ordering::Acquire));
                            if engine.prune_expired_locks() {
                                engine.broadcast(engine.locks_message_inner());
                            }
                        }
                        None => break,
                    }
                }
            });
        }
        // Meter/spectrum/GR ticker at the SOURCE rate
        // ([`METER_INTERVAL`](openfader_transport::METER_INTERVAL) = 50 ms =
        // 20 Hz, the desk rate): no adapter-side downsampling. GR rides the
        // same tick (cache-only reads, no extra wire traffic). Slow clients
        // get latest-only delivery in the adapter (`crates/serve`), so the
        // engine always fans out the freshest frame. R2 taps ride here too,
        // but only while at least one client negotiated them (old clients
        // see no new traffic).
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut had_audio_spectrum = false;
                let mut audio_spectrum_generation = 0;
                let mut last_audio_spectrum_epoch = 0;
                let mut spectrum_receipts = std::collections::HashMap::new();
                let mut feedback = feedback::Tracker::default();
                let mut meters_live = false;
                let mut live_taps = std::collections::HashSet::new();
                let mut dynamics_live = false;
                let mut meter_clients = 0;
                let mut gr_feed = ValueFeed::<2>::default();
                let mut automix_feed = ValueFeed::<1>::default();
                let mut outputs_live = false;
                let mut output_source_generation = 0;
                let mut output_layout = output_levels::OutputLayout::default();
                let mut output_clients = 0;
                let mut parameter_labels_last = None;
                let mut catalogue_last = None;
                let mut fx_catalogue_last: Option<(u64, String, FxFlavor, usize)> = None;
                let mut group_mutes_last = None;
                let mut output_routes_last = None;
                let mut last_level_sample = None;
                let mut last_gr_sample = None;
                let mut tick = tokio::time::interval(openfader_transport::METER_INTERVAL);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                // Skip the immediate first tick so a fresh client gets
                // state first.
                tick.tick().await;
                loop {
                    tick.tick().await;
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    engine.rest_unseen().await;
                    let meter_generation = engine.connection_gen.load(Ordering::Acquire);
                    let drv = engine.active_drv();
                    // Offline telemetry is generated on demand. After the last
                    // mailbox detaches, no one consumes these samples. A new
                    // client gets its own attach snapshot and the next tick.
                    // Keep hardware sampling, control polling, link and recorder
                    // tasks independent of presentation clients.
                    if !drv.is_hardware() && engine.clients.read().unwrap().is_empty() {
                        last_level_sample = None;
                        last_gr_sample = None;
                        continue;
                    }
                    drv.rest_meters(engine.all_quiet());
                    let stamps = drv.telemetry_timestamps();
                    let level_updated =
                        stamps.is_none_or(|(at, _)| at.is_some() && at != last_level_sample);
                    let gr_updated =
                        stamps.is_none_or(|(_, at)| at.is_some() && at != last_gr_sample);
                    if let Some((levels, gr)) = stamps {
                        last_level_sample = levels;
                        last_gr_sample = gr;
                    }
                    let levels = engine.meter_levels().await;
                    let frame = MeterFrame { levels };
                    // poll_taps samples the entire provider. Share one snapshot
                    // between negotiated tap vectors and all per-channel GR
                    // frames so a tick is linear in the number of strips.
                    let send_taps = engine.any_taps_client() && (level_updated || gr_updated);
                    let gr_count = if gr_updated {
                        drv.gr_channel_count()
                    } else {
                        0
                    };
                    let taps = if (send_taps || gr_count > 0)
                        && !engine.reads_suspended.load(Ordering::Acquire)
                    {
                        drv.poll_taps()
                    } else {
                        None
                    };
                    let tap_frames = if send_taps {
                        engine.tap_frames(drv.as_ref(), taps.as_deref()).await
                    } else {
                        Vec::new()
                    };
                    {
                        let _sync = engine.sync_state.lock().unwrap();
                        if engine.connection_gen.load(Ordering::Acquire) != meter_generation {
                            continue;
                        }
                        let suspended = engine.reads_suspended.load(Ordering::Acquire);
                        if !frame.levels.is_empty() && !suspended {
                            if level_updated {
                                engine.broadcast(Event::Meters {
                                    levels: frame.levels.clone(),
                                });
                            }
                            meters_live = true;
                        } else if meters_live {
                            // Fresh -> unavailable transition (DL32S stale >1 s,
                            // disconnect, or suspended switch): clear the UI once
                            // instead of leaving the last levels frozen (stuck
                            // clip). One-shot; stays silent until live again.
                            // Mirrors the `had_audio_spectrum` clear below, on
                            // the same tick, no new timers.
                            meters_live = false;
                            engine.broadcast(Event::Meters { levels: Vec::new() });
                            for tap in live_taps.drain() {
                                engine.broadcast(Event::Taps {
                                    tap,
                                    levels: Vec::new(),
                                });
                            }
                        }
                        if !suspended && !frame.levels.is_empty() {
                            for (tap, tap_levels) in tap_frames {
                                if ((tap == "post" || tap == "in") && !level_updated)
                                    || (tap.starts_with("gr_") && !gr_updated)
                                {
                                    continue;
                                }
                                if tap_levels.is_empty() {
                                    live_taps.remove(&tap);
                                } else {
                                    live_taps.insert(tap.clone());
                                }
                                engine.broadcast(Event::Taps {
                                    tap,
                                    levels: tap_levels,
                                });
                            }
                        }
                    }
                    let spectrum_generation = engine.connection_gen.load(Ordering::Acquire);
                    if spectrum_generation != meter_generation {
                        continue;
                    }
                    if spectrum_generation != audio_spectrum_generation {
                        audio_spectrum_generation = spectrum_generation;
                        had_audio_spectrum = false;
                        last_audio_spectrum_epoch = 0;
                        automix_feed = ValueFeed::default();
                        gr_feed = ValueFeed::default();
                        spectrum_receipts.clear();
                        feedback.reset();
                        engine.feedback_eq.lock().unwrap().clear_signal();
                    }
                    let mut supplied = std::collections::HashSet::new();
                    let mut frames = if engine.reads_suspended.load(Ordering::Acquire) {
                        Vec::new()
                    } else {
                        drv.poll_spectrum()
                    };
                    if engine.connection_gen.load(Ordering::Acquire) != spectrum_generation
                        || engine.reads_suspended.load(Ordering::Acquire)
                    {
                        frames.clear();
                    }
                    let single_source = frames.len() == 1;
                    frames.retain(|frame| {
                        let n = frame.bins_db.len();
                        (1..=1024).contains(&n)
                            && frame.band_edges_hz.len() == n + 1
                            && frame
                                .strip
                                .is_none_or(|s| usize::from(s.0) < drv.strip_count())
                            && frame.bins_db.iter().all(|v| v.is_finite())
                            && frame
                                .band_edges_hz
                                .iter()
                                .all(|v| v.is_finite() && *v > 0.0)
                            && frame.band_edges_hz.windows(2).all(|w| w[0] < w[1])
                    });
                    if !single_source || frames.is_empty() {
                        feedback.reset();
                        if had_audio_spectrum {
                            engine.feedback_eq.lock().unwrap().clear_signal();
                        }
                    }
                    if frames.is_empty() && had_audio_spectrum {
                        spectrum_receipts.clear();
                        engine.broadcast(Event::AudioSpectrum {
                            ch: None,
                            priority_base: None,
                            selector_epoch: None,
                            bins_db: Vec::new(),
                            band_edges_hz: Vec::new(),
                            feedback_candidate_bin: None,
                            feedback_candidate_id: None,
                            source: "unavailable".into(),
                            position: String::new(),
                            epoch: last_audio_spectrum_epoch,
                        });
                    }
                    had_audio_spectrum = !frames.is_empty();
                    {
                        for frame in frames {
                            if let Some(strip) = frame.strip {
                                supplied.insert(usize::from(strip.0));
                            }
                            // A provider can return its latest valid cache many
                            // times. Only a new measurement advances history.
                            let receipt = (
                                frame.epoch,
                                frame.received_at,
                                frame.source.clone(),
                                frame.position.clone(),
                            );
                            if spectrum_receipts.get(&frame.strip) == Some(&receipt) {
                                continue;
                            }
                            spectrum_receipts.insert(frame.strip, receipt);
                            last_audio_spectrum_epoch = frame.epoch;
                            let eligible = single_source
                                && frame.priority_base.is_none()
                                && drv.feedback_spectrum_eligible(&frame);
                            let candidate = if eligible {
                                feedback.observe(&frame, Instant::now())
                            } else {
                                feedback.reset();
                                None
                            };
                            let reviewable = candidate.filter(|_| drv.feedback_eq_available());
                            let feedback_candidate_id = engine.feedback_eq.lock().unwrap().observe(
                                spectrum_generation,
                                &frame,
                                reviewable,
                            );
                            engine.broadcast(Event::AudioSpectrum {
                                ch: frame.strip.map(|s| s.0),
                                priority_base: frame.priority_base.map(|s| s.0),
                                selector_epoch: frame.selector_epoch,
                                bins_db: frame.bins_db,
                                band_edges_hz: frame.band_edges_hz,
                                feedback_candidate_bin: candidate.map(|peak| peak.bin),
                                feedback_candidate_id,
                                source: frame.source,
                                position: frame.position,
                                epoch: frame.epoch,
                            });
                        }
                    }
                    // Demo spectra come from the simulator's stable frequency
                    // profile, never an FFT of control-rate meter envelopes.
                    for ch in 0..frame.levels.len().min(SPECTRUM_CHANNELS) {
                        if supplied.contains(&ch) {
                            continue;
                        }
                        if let Some(bins) = drv.demo_spectrum(ch) {
                            engine.broadcast(Event::Spectrum {
                                ch: ch as u16,
                                bins,
                            });
                        }
                    }
                    let outputs = if engine.reads_suspended.load(Ordering::Acquire) {
                        None
                    } else {
                        drv.poll_output_meters()
                    };
                    if engine.connection_gen.load(Ordering::Acquire) == spectrum_generation
                        && (outputs.as_ref().is_some_and(|s| !s.frames.is_empty()) || outputs_live)
                    {
                        let snapshot = outputs.unwrap_or(openfader_core::OutputMeterSnapshot {
                            generation: output_source_generation,
                            age_ms: 0,
                            frames: Vec::new(),
                        });
                        output_source_generation = snapshot.generation;
                        let clients = engine.meter_audience();
                        let joined = std::mem::replace(&mut output_clients, clients) != clients;
                        outputs_live = !snapshot.frames.is_empty();
                        let row = |m: &openfader_core::OutputMeterFrame| {
                            // Seven decimals reach below the quietest meter step.
                            let levels: Vec<f64> = m
                                .levels
                                .iter()
                                .map(|v| (f64::from(*v) * 1e7).round() / 1e7)
                                .collect();
                            let mut row = json!({"target": m.target, "levels": levels});
                            if m.inferred {
                                row["inferred"] = json!(true);
                            }
                            if let Some(gr) = &m.compressor_gr {
                                row["compressor_gr"] = json!({
                                    "reduction_db": gr.reduction_db,
                                    "inferred": gr.inferred,
                                });
                            }
                            row
                        };
                        engine.broadcast_outputs(
                            || output_layout.event(spectrum_generation, &snapshot, joined),
                            || Event::OutputMeters {
                                epoch: spectrum_generation,
                                source_generation: snapshot.generation,
                                age_ms: snapshot.age_ms,
                                frames: snapshot.frames.iter().map(row).collect(),
                            },
                        );
                    }
                    let dynamics = if engine.reads_suspended.load(Ordering::Acquire) {
                        Vec::new()
                    } else {
                        drv.poll_dynamics_meters().unwrap_or_default()
                    };
                    if !dynamics.is_empty() || dynamics_live {
                        dynamics_live = !dynamics.is_empty();
                        engine.broadcast(Event::DynamicsMeters { frames: dynamics.into_iter().map(|m| json!({
                            "ch": m.ch, "gate_in": m.gate_in, "gate_reduction": m.gate_reduction,
                            "gate_out": m.gate_out, "comp_in": m.comp_in,
                            "comp_reduction": m.comp_reduction, "comp_out": m.comp_out,
                        })).collect() });
                    }
                    // A new client needs every current value.
                    let joined = engine.meter_audience();
                    let refresh = joined != meter_clients;
                    meter_clients = joined;
                    if gr_count > 0 {
                        let mut rows = Vec::with_capacity(gr_count);
                        for ch in 0..gr_count {
                            if let Some((gate, comp)) =
                                engine.gr_db(drv.as_ref(), taps.as_deref(), ch).await
                            {
                                rows.push((ch as u16, [gate, comp]));
                            }
                        }
                        let _sync = engine.sync_state.lock().unwrap();
                        if engine.connection_gen.load(Ordering::Acquire) == meter_generation {
                            if let Some(moved) = gr_feed.moved(&rows, refresh) {
                                engine.broadcast_batch(
                                    Event::GrBatch {
                                        rows: rows
                                            .iter()
                                            .map(|(ch, [g, c])| (*ch, *g, *c))
                                            .collect(),
                                    },
                                    moved.into_iter().map(|(ch, [gate, comp])| Event::Gr {
                                        ch,
                                        gate,
                                        comp,
                                    }),
                                );
                            }
                        }
                    }
                    if let Some(param) = drv
                        .automix_gain_param()
                        .filter(|_| !engine.reads_suspended.load(Ordering::Acquire))
                    {
                        let epoch = spectrum_generation;
                        let mut rows = Vec::new();
                        for ch in 0..drv.channel_count() {
                            if let Ok(ParamValue::Float(db)) =
                                drv.get_param(StripId(ch as u16), param).await
                            {
                                if db.is_finite() {
                                    rows.push((ch as u16, [db]));
                                }
                            }
                        }
                        let _sync = engine.sync_state.lock().unwrap();
                        if epoch == engine.connection_gen.load(Ordering::Acquire)
                            && engine.active_driver() == drv.name()
                            && !engine.reads_suspended.load(Ordering::Acquire)
                        {
                            // An unavailable lane needs one clear after its last
                            // live sample, including when a subscription lapses.
                            let lost = automix_feed.lost(&rows);
                            let moved = automix_feed.moved(&rows, refresh);
                            if moved.is_some() || !lost.is_empty() {
                                engine.broadcast_batch(
                                    Event::AutomixGainBatch {
                                        epoch,
                                        rows: rows.iter().map(|(ch, [db])| (*ch, *db)).collect(),
                                    },
                                    lost.into_iter()
                                        .map(|ch| (ch, None))
                                        .chain(
                                            moved
                                                .into_iter()
                                                .flatten()
                                                .map(|(ch, [db])| (ch, Some(db))),
                                        )
                                        .map(|(ch, db)| Event::AutomixGain { epoch, ch, db }),
                                );
                            }
                        }
                    }
                    // Read-only native desk snapshots: re-sample the driver
                    // hook on this same tick (lock-local session-cache
                    // reads, no I/O, no new timer) and broadcast only on
                    // change or session-generation change. The generation
                    // is captured BEFORE the driver/view sampling, and the
                    // dedup + broadcast run under the `sync_state` barrier
                    // with a final generation + `reads_suspended` recheck
                    // so an old sample can never land after a newer
                    // `SyncEpoch` (the frontend rejects a mismatched
                    // `epoch`). No audio-param fanout: the frame carries
                    // slot ids, names, the current marker and the engine
                    // `epoch` only. No guard is held across an await (no
                    // await below); `invalidate_connection` shares the same
                    // barrier.
                    {
                        let generation = engine.connection_gen.load(Ordering::Acquire);
                        let driver = engine.active_driver();
                        let view = engine.drv(&driver).native_snapshots();
                        let labels = engine.drv(&driver).param_label_overrides();
                        let revision = engine.drv(&driver).catalogue_revision();
                        let sampled = Instant::now();
                        let destination_controls = engine.drv(&driver).destination_controls();
                        let output_routes = engine.output_routing_fingerprint(&driver);
                        // Held to the end of the block: the barrier shared
                        // with `invalidate_connection`.
                        let mut sync = engine.sync_state.lock().unwrap();
                        if engine.connection_gen.load(Ordering::Acquire) == generation
                            && !engine.reads_suspended.load(Ordering::Acquire)
                        {
                            let output_key = (generation, driver.clone(), output_routes);
                            if output_routes_last.as_ref() != Some(&output_key) {
                                engine.routing_dirty.store(true, Ordering::Release);
                                output_routes_last = Some(output_key);
                            }
                            let group_key = (generation, engine.group_mute_sources());
                            if group_mutes_last.as_ref() != Some(&group_key) {
                                if !group_key.1.is_empty()
                                    || group_mutes_last.as_ref().is_some_and(|last| {
                                        last.0 == generation && !last.1.is_empty()
                                    })
                                {
                                    engine.broadcast(Event::GroupMutes {
                                        epoch: generation,
                                        rows: group_key.1.clone(),
                                    });
                                }
                                group_mutes_last = Some(group_key);
                            }
                            // A direct edit or client replay may have published
                            // a newer view while this sample waited on the barrier.
                            if sync.destination_sample.is_none_or(|at| at < sampled)
                                && !engine.destination_view_waits(&sync)
                            {
                                engine.publish_destination_controls(
                                    &mut sync,
                                    destination_controls,
                                    None,
                                );
                            }
                            // Existing metadata frames carry dynamic provider
                            // names; no separate UI timer or parameter writes.
                            let labels_key = (generation, driver.clone(), labels);
                            if parameter_labels_last.as_ref() != Some(&labels_key) {
                                let has_labels = !labels_key.2.is_empty()
                                    || parameter_labels_last
                                        .as_ref()
                                        .is_some_and(|last| !last.2.is_empty());
                                // The catalogue of a new session may hold them already.
                                let sent = sync.caps_labels.take().is_some_and(|known| {
                                    known.0 == labels_key.1 && known.1 == labels_key.2
                                });
                                parameter_labels_last = Some(labels_key);
                                if has_labels && !sent {
                                    engine.broadcast(engine.caps_message());
                                }
                            }
                            let catalogue = (generation, driver.clone(), revision);
                            if catalogue_last.as_ref() != Some(&catalogue) {
                                let same_session = catalogue_last.as_ref().is_some_and(
                                    |last: &(u64, String, u64)| {
                                        last.0 == generation && last.1 == driver
                                    },
                                );
                                catalogue_last = Some(catalogue);
                                if same_session {
                                    engine.broadcast(engine.caps_message());
                                }
                            }
                            let fx_driver = engine.drv(&driver);
                            let fx_key = (
                                generation,
                                driver.clone(),
                                fx_driver.fx_flavor(),
                                fx_driver.fx_slot_count(),
                            );
                            if fx_catalogue_last.as_ref() != Some(&fx_key) {
                                let same_session = fx_catalogue_last.as_ref().is_some_and(
                                    |last| last.0 == generation && last.1 == driver,
                                );
                                let changed_slots = fx_catalogue_last.as_ref().is_some_and(
                                    |last| last.2 != fx_key.2 || last.3 != fx_key.3,
                                );
                                fx_catalogue_last = Some(fx_key);
                                if same_session && changed_slots {
                                    engine.fx_refill_requested.store(true, Ordering::Release);
                                }
                            }
                            let key = (generation, view);
                            let changed = *engine.native_last.read().unwrap() != key;
                            if changed {
                                *engine.native_last.write().unwrap() = key.clone();
                                engine.broadcast(Self::native_message_for(
                                    &driver, &key.1, generation,
                                ));
                            }
                        }
                    }
                }
            });
        }
        // R2 link ticker: re-emit `link` every ~2 s with a fresh
        // round-trip measurement (spec: on change + periodic).
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(LINK_INTERVAL);
                // A delayed health probe represents one observation. Do not
                // replay missed probes in a burst when the socket recovers.
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                // Skip the immediate first tick (connect paths emit link).
                tick.tick().await;
                let Some(check) = weak.upgrade().map(|e| Arc::clone(&e.link_check)) else {
                    return;
                };
                let mut revival = link::Revival::default();
                loop {
                    let asked = tokio::select! {
                        _ = tick.tick() => false,
                        () = check.notified() => true,
                    };
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    if asked {
                        engine.run_link_check().await;
                        revival.now();
                    } else {
                        engine.publish_link().await;
                    }
                    engine.revive_link(&mut revival).await;
                }
            });
        }
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_millis(250));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    engine.notice_sleep();
                    engine.watch_silence();
                    if engine.signals_due() {
                        // A mixer that does not answer must not hold up the rest.
                        tokio::spawn(async move { engine.finish_due_signals().await });
                    }
                }
            });
        }
        // Type pushes invalidate immediately; refill missing FX values
        // separately from snapshots, yielding to control writes. No timer
        // reads happen unless a type actually changed.
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_millis(50));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    if engine.reads_suspended.load(Ordering::Acquire)
                        || engine.hydrating.load(Ordering::Acquire) != 0
                    {
                        continue;
                    }
                    // Set first, so there is no moment without either flag.
                    engine.fx_refilling.store(true, Ordering::Release);
                    let fx_flavor = engine.active_drv().fx_flavor();
                    if matches!(fx_flavor, FxFlavor::Numbered | FxFlavor::None)
                        && engine.fx_refill_requested.swap(false, Ordering::AcqRel)
                    {
                        let changed = engine.connection_changed.notified();
                        tokio::pin!(changed);
                        changed.as_mut().enable();
                        tokio::select! {
                            _ = &mut changed => {},
                            _ = engine.refresh_fx_cache() => {},
                        }
                        if engine.active_drv().fx_flavor() != FxFlavor::Numbered {
                            engine.broadcast(engine.fx_message_cached());
                        }
                    }
                    engine.fx_refilling.store(false, Ordering::Release);
                    engine.rest_unseen().await;
                }
            });
        }
        // R2 connect-fill worker: completes the deferred remainder of
        // `post_switch` (state + info refresh, full FX fill, routing,
        // masters) off the command path, one broadcast per frame as it
        // lands. Woken per switch; coalesced by generation so a second
        // switch while a fill is in flight restarts it once instead of
        // piling fills up.
        {
            let weak: Weak<Self> = Arc::downgrade(self);
            tokio::spawn(async move {
                loop {
                    let notified = match weak.upgrade() {
                        Some(engine) => Arc::clone(&engine.fill_notify),
                        None => break,
                    };
                    notified.notified().await;
                    let Some(engine) = weak.upgrade() else {
                        break;
                    };
                    loop {
                        let recovery = engine.control_recoveries.load(Ordering::Acquire);
                        let gen = engine.fill_gen.load(Ordering::Acquire);
                        let changed = engine.connection_changed.notified();
                        tokio::pin!(changed);
                        changed.as_mut().enable();
                        let connection = engine.fill_connection_gen.load(Ordering::Acquire);
                        tokio::select! {
                            _ = &mut changed => {},
                            _ = engine.deferred_fill(connection) => {},
                            // Do not wait for reads from before the mixer
                            // came back: its controls are read again first.
                            _ = async {
                                while engine.control_recoveries.load(Ordering::Acquire) == recovery {
                                    engine.fill_notify.notified().await;
                                }
                            } => {},
                        }
                        if engine.fill_gen.load(Ordering::Acquire) == gen {
                            break;
                        }
                    }
                }
            });
        }
    }
}
