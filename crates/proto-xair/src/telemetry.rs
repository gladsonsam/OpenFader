//! Meter subscriptions, renewal, caches, and spectrum access.
use super::*;

const AUTOMIX_METER_STREAM: &str = "/meters/7";
const INPUT_METER_STREAM: &str = "/meters/2";
const FX_METER_STREAM: &str = "/meters/3";
const DCA_METER_STREAM: &str = "/meters/8";
const OUTPUT_METER_STREAM: &str = "/meters/5";

type FxReturnPairs = [[f32; 2]; fx::SLOT_MAX as usize];

/// Only a complete 40-level /meters/1 packet carries a return bank.
/// An abbreviated legacy frame can feed input strips but cannot establish
/// the identity of an FX return. Preserve the stereo pair for the rack.
fn fx_return_pairs(levels: &[f32]) -> Option<FxReturnPairs> {
    if levels.len() != meter_banks::PRIMARY_COUNT {
        return None;
    }
    let pairs = std::array::from_fn(|i| [levels[18 + i * 2], levels[19 + i * 2]]);
    pairs
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(pairs)
}

impl XAirDriver {
    // XR18 1.20: assigning each muted input changed its slot from 0 to -1
    // (raw). Linked 7–8, 11–12 and 15–16 changed as pairs, so this check
    // cannot distinguish the two sides. Two tones confirmed dB gain on 3/14.
    pub(super) fn decode_automix_gain(msg: &OscMessage) -> Option<[f32; 16]> {
        if meter_banks::address(msg) != "meters/7" {
            return None;
        }
        let [OscType::Blob(blob)] = msg.args.as_slice() else {
            return None;
        };
        if blob.len() != 36 || i32::from_le_bytes(blob[..4].try_into().ok()?) != 16 {
            return None;
        }
        let mut values = [0.0; 16];
        for (i, value) in values.iter_mut().enumerate() {
            *value = f32::from(i16::from_le_bytes([blob[4 + i * 2], blob[5 + i * 2]])) / 256.0;
        }
        Some(values)
    }

    pub(super) async fn cached_automix_gain(&self, strip: StripId) -> anyhow::Result<f32> {
        let cache = self.automix_gain_cache.lock().await;
        let (_, values) = cache
            .as_ref()
            .filter(|(at, _)| at.elapsed() <= std::time::Duration::from_millis(500))
            .ok_or_else(|| anyhow::anyhow!("xair: automix gain unavailable or stale"))?;
        values
            .get(usize::from(strip.0))
            .copied()
            .ok_or_else(|| anyhow::anyhow!("xair: no automix gain slot"))
    }

    pub async fn last_dyn(&self) -> Option<dyn_gr::DynMeters> {
        self.dyn_cache
            .lock()
            .await
            .as_ref()
            .filter(|(at, _)| at.elapsed() <= std::time::Duration::from_millis(500))
            .map(|(_, meters)| meters.clone())
    }

    /// Meter subscribe with an explicit renewal interval (tests pass a short
    /// interval; production uses [`addrs::METER_RENEW_INTERVAL`]).
    pub async fn subscribe_meters_with_interval(
        &self,
        interval: std::time::Duration,
    ) -> anyhow::Result<broadcast::Receiver<openfader_core::MeterFrame>> {
        let guard = self.session().await?;
        let session = guard.as_ref().unwrap();
        let rx = session.subscribe_meters();
        drop(guard);
        self.spawn_meter_renewal(interval).await?;
        // Keep the receiver/drain and watchdog installed even after an
        // initial send failure; its same-session retry can then recover.
        if let Err(error) = self.subscribe_meters_once().await {
            openfader_core::diagnostic!(
                "xair: initial stream subscribe failed: {error}; watchdog will retry"
            );
        }
        Ok(rx)
    }

    /// One-shot subscribe (no renewal loop). Shared by
    /// [`MixerDriver::subscribe_meters`] and
    /// [`Self::subscribe_meters_with_interval`].
    pub(super) async fn subscribe_meters_once(
        &self,
    ) -> anyhow::Result<broadcast::Receiver<openfader_core::MeterFrame>> {
        let guard = self.session().await?;
        let session = guard.as_ref().unwrap();
        // Documented working form (xr-meters against real XR hardware, x-Air
        // Remote Protocol doc `/meters ,si <id> <n>`): subscribe by sending
        // the stream id AS A STRING ARG to bare `/meters` — NOT an empty
        // query to `/meters/1` (desk is silent there, baseline T4).
        //
        // A subscription expires after 5 s on firmware 1.26 (see
        // `addrs::METER_RENEW_INTERVAL`). Rig-verified 2026-10-20: every `/meters/N` blob is a
        // 4-byte LE i32 sample count + that many LE i16 dBFSx256 samples
        // (`/meters/1` = 84 B = 40 samples); transport's
        // `parse_xair_meter_blob` strips the count word and decodes
        // dB→linear. The xr-meters 4-header-byte note describes this same
        // count word, not a second header.
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(addrs::METER_SUBSCRIBE.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("meter subscribe: {e}"))?;
        // ALL DYN (gate/comp GR) stream, same subscribe form with the
        // `/meters/6` id (Behringer X AIR OSC doc fw 1.11 — NOT owner-rig
        // verified). A send failure here is local socket I/O (UDP sends
        // cannot fail remotely), so it propagates like the levels
        // subscribe above. The DYN blobs the desk then streams decode via
        // `ingest_dyn_message` into the `gate_gr` / `comp_gr` param reads;
        // the shared hub only carries levels, so nothing else changes here.
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(addrs::METER_DYN_SUBSCRIBE.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("dyn meter subscribe: {e}"))?;
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(DCA_METER_STREAM.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("DCA meter subscribe: {e}"))?;
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(OUTPUT_METER_STREAM.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("output meter subscribe: {e}"))?;
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(INPUT_METER_STREAM.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("input meter subscribe: {e}"))?;
        if self.known_model() {
            session
                .send(
                    addrs::METER_REQUEST,
                    vec![OscType::String(FX_METER_STREAM.to_string())],
                )
                .await
                .map_err(|e| anyhow::anyhow!("FX meter subscribe: {e}"))?;
        }
        session
            .send(
                addrs::METER_REQUEST,
                vec![OscType::String(AUTOMIX_METER_STREAM.to_string())],
            )
            .await
            .map_err(|e| anyhow::anyhow!("automix meter subscribe: {e}"))?;
        Ok(session.subscribe_meters())
    }

    /// Nobody looks at the meters now, or somebody does again.
    pub fn rest_meters(&self, rest: bool) {
        self.meters_rest
            .send_if_modified(|now| std::mem::replace(now, rest) != rest);
    }

    /// Spawn the meter renewal loop: re-send `/xremote` and all `/meters`
    /// subscribes every `interval` so the desk keeps streaming. Fire-and-forget detached task over a
    /// cloned [`std::sync::Arc`] socket — no driver/session lock held, so
    /// renewals never block queries and tolerate resubscribes.
    pub(super) async fn spawn_meter_renewal(
        &self,
        interval: std::time::Duration,
    ) -> anyhow::Result<()> {
        let guard = self.session().await?;
        let session = guard.as_ref().unwrap().clone();
        let sock = std::sync::Arc::clone(session.socket());
        let dyn_cache = self.dyn_cache.clone();
        let generation = self.connection_generation.clone();
        let connection = generation.load(std::sync::atomic::Ordering::Acquire);
        drop(guard);
        let xremote = (!session.reads_only())
            .then(|| osc::query_message(addrs::XREMOTE))
            .transpose()?;
        let sub_levels = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(addrs::METER_SUBSCRIBE.to_string())],
        )?;
        let sub_dyn = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(addrs::METER_DYN_SUBSCRIBE.to_string())],
        )?;
        let sub_dca = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(DCA_METER_STREAM.to_string())],
        )?;
        let sub_outputs = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(OUTPUT_METER_STREAM.to_string())],
        )?;
        let sub_inputs = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(INPUT_METER_STREAM.to_string())],
        )?;
        let sub_fx = self
            .known_model()
            .then(|| {
                osc::encode_message(
                    addrs::METER_REQUEST,
                    vec![OscType::String(FX_METER_STREAM.to_string())],
                )
            })
            .transpose()?;
        let sub_automix = osc::encode_message(
            addrs::METER_REQUEST,
            vec![OscType::String(AUTOMIX_METER_STREAM.to_string())],
        )?;
        let link_cache = self.link_cache.clone();
        let link_writes = self.link_writes.clone();
        let bus_links = self.bus_link_cache.clone();
        let bus_pending = self.bus_link_pending.clone();
        let renew_links = self.known_model();
        let link_queries = ["1-2", "3-4", "5-6"]
            .into_iter()
            .filter(|_| !renew_links)
            .map(|pair| osc::query_message(&format!("/config/buslink/{pair}")))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let policy_queries = super::link_policy::IDS
            .map(|id| osc::query_message(&format!("/config/linkcfg/{id}")))
            .into_iter()
            .collect::<anyhow::Result<Vec<_>>>()?;
        // Link changes can copy the entire EQ without leaf notifications.
        let eq_queries = super::output_geq::addresses()
            .filter(|_| self.known_model())
            .map(|address| osc::query_message(&address))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut eq_half = 0;
        let group_bank = renew_links
            .then(|| osc::query_message(super::mute_group::BANK))
            .transpose()?;
        let group_masks = super::mute_group::mask_addresses()
            .filter(|_| renew_links)
            .map(|path| osc::query_message(&path?))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut mask_phase = 0;
        let clock_query = osc::query_message("/-prefs/clockrate")?;
        let mute_queries = [
            osc::query_message("/-prefs/hardmute")?,
            osc::query_message("/-prefs/dcamute")?,
        ];
        let safe_query = osc::query_message("/-prefs/ponmute")?;
        let fx_queries = (fx::SLOT_MIN..=fx::SLOT_MAX)
            .filter(|_| self.known_model())
            .flat_map(|slot| [fx::fx_type(slot), fx::fx_insert(slot)])
            .map(|address| osc::query_message(&address?))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let usb_query = osc::query_message("/-prefs/usbifcmode")?;
        let solo_query = osc::query_message(addrs::SOLO_SW)?;
        let automix_queries = super::automix_settings::PARENTS
            .into_iter()
            .filter(|_| self.known_model())
            .map(osc::query_message)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let monitor_query = self
            .known_model()
            .then(|| osc::query_message(super::monitor_settings::PARENT))
            .transpose()?;
        let key_listen_query = self
            .known_model()
            .then(|| osc::query_message(super::key_listen::ADDRESS))
            .transpose()?;
        let midi_query = osc::query_message("/-prefs/midiconfig")?;
        let known_model = self.known_model();
        let mut resting = self.meters_rest.subscribe();
        let task = tokio::spawn(async move {
            let mut ticker = openfader_transport::session::keepalive_ticker(
                interval.min(std::time::Duration::from_secs(1)),
            );
            if known_model {
                for query in &fx_queries {
                    let _ = sock.send(query).await;
                }
                let _ = sock.send(&usb_query).await;
                let _ = sock.send(&safe_query).await;
                for query in &mute_queries {
                    let _ = sock.send(query).await;
                }
                let _ = sock.send(&clock_query).await;
                let _ = sock.send(&midi_query).await;
                let _ = sock.send(&solo_query).await;
            }
            if let Some(query) = &group_bank {
                let _ = sock.send(query).await;
            }
            let mut renewed = std::time::Instant::now();
            let mut links_renewed = std::time::Instant::now();
            // `keepalive_ticker` fires immediately; consume it so the first
            // renewal lands one full `interval` after the initial subscribe.
            ticker.tick().await;
            let meters = [
                &sub_levels,
                &sub_dyn,
                &sub_dca,
                &sub_outputs,
                &sub_inputs,
                &sub_automix,
            ];
            loop {
                let turned = tokio::select! {
                    _ = ticker.tick() => false,
                    Ok(()) = resting.changed() => true,
                };
                if generation.load(std::sync::atomic::Ordering::Acquire) != connection {
                    break;
                }
                let rest = *resting.borrow();
                let streams = if rest { 0 } else { usize::MAX };
                if turned {
                    // Somebody looks again, and the meters come back at once.
                    for bytes in meters.into_iter().chain(sub_fx.iter()).take(streams) {
                        let _ = sock.send(bytes).await;
                    }
                    continue;
                }
                // Rotate complete output pairs across successive ticks so
                // every bank is refreshed within two seconds without a burst.
                for pair in eq_queries.chunks(4).skip(eq_half).step_by(2) {
                    for query in pair {
                        let _ = sock.send(query).await;
                    }
                }
                eq_half ^= 1;
                // Keep the complete membership set fresh on idle clients
                // without adding a full bank burst to each renewal.
                for query in group_masks.iter().skip(mask_phase).step_by(3) {
                    let _ = sock.send(query).await;
                }
                mask_phase = (mask_phase + 1) % 3;
                // A recall relies on this evidence throughout. Refresh it on
                // every tick then, so a few lost replies cannot expire it.
                let period = std::time::Duration::from_secs(2);
                if session.logging_writes() || links_renewed.elapsed() >= period {
                    links_renewed = std::time::Instant::now();
                    if known_model {
                        for query in &fx_queries {
                            let _ = sock.send(query).await;
                        }
                        let _ = sock.send(&usb_query).await;
                        let _ = sock.send(&safe_query).await;
                        for query in &mute_queries {
                            let _ = sock.send(query).await;
                        }
                        let _ = sock.send(&clock_query).await;
                        let _ = sock.send(&midi_query).await;
                        let _ = sock.send(&solo_query).await;
                        if let Some(query) = &group_bank {
                            let _ = sock.send(query).await;
                        }
                        for query in &automix_queries {
                            let _ = sock.send(query).await;
                        }
                        if let Some(query) = &monitor_query {
                            let _ = sock.send(query).await;
                        }
                        if let Some(query) = &key_listen_query {
                            let _ = sock.send(query).await;
                        }
                    }
                    for query in link_queries.iter().chain(policy_queries.iter()) {
                        if let Err(error) = sock.send(query).await {
                            openfader_core::diagnostic!("xair: bus link read failed: {error}");
                        }
                    }
                    // Keep both banks fresh off the fader path. On loss,
                    // the five-second expiry still protects both strips.
                    if renew_links {
                        assignments::renew_bus_links(&session, &bus_links, |pair| {
                            generation.load(std::sync::atomic::Ordering::Acquire) == connection
                                && bus_pending.load(std::sync::atomic::Ordering::Acquire)
                                    & (1 << pair)
                                    == 0
                        })
                        .await;
                        let started = std::time::Instant::now();
                        if let Ok((at, msg)) = session
                            .query_received_timeout(
                                assignments::CHANNEL_LINKS,
                                std::time::Duration::from_millis(100),
                            )
                            .await
                        {
                            if let Some(flags) = assignments::channel_links(&msg) {
                                let _ = assignments::admit_input_links(
                                    &link_cache,
                                    &link_writes,
                                    started,
                                    at,
                                    flags.into_iter().enumerate(),
                                    || {
                                        generation.load(std::sync::atomic::Ordering::Acquire)
                                            == connection
                                    },
                                );
                            }
                        }
                    }
                }
                let stale_levels = session
                    .latest_meter_sample()
                    .is_none_or(|(at, _)| at.elapsed() > std::time::Duration::from_millis(500));
                let stale_dyn = dyn_cache
                    .lock()
                    .await
                    .as_ref()
                    .is_none_or(|(at, _)| at.elapsed() > std::time::Duration::from_millis(500));
                // A timer tick can land just before the interval is over.
                let due = renewed.elapsed() + std::time::Duration::from_millis(200) >= interval;
                if !due && (rest || !stale_levels && !stale_dyn) {
                    continue;
                }
                renewed = std::time::Instant::now();
                // The changes made on the mixer still arrive while the meters rest.
                let streams = meters.into_iter().chain(sub_fx.iter()).take(streams);
                for bytes in xremote.iter().chain(streams) {
                    if let Err(error) = sock.send(bytes).await {
                        openfader_core::diagnostic!("xair: subscription renewal failed: {error}");
                    }
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        Ok(())
    }

    /// Decode one raw `/meters/6` OSC message into [`DynMeters`]
    /// (shared by [`Self::ingest_dyn_message`] and the per-connection
    /// ingest task in `connect`).
    pub(super) fn decode_dyn_message(msg: &OscMessage) -> anyhow::Result<dyn_gr::DynMeters> {
        if meter_banks::address(msg) != "meters/6" {
            anyhow::bail!("ingest_dyn_message: unsupported meter {}", msg.addr);
        }
        let [OscType::Blob(blob)] = msg.args.as_slice() else {
            anyhow::bail!("ingest_dyn_message: /meters/6 requires one blob");
        };
        dyn_gr::parse_dyn_blob(blob)
    }

    /// Ingest one raw `/meters/6` OSC message into the GR cache (the
    /// documented ALL DYN shape — see [`crate::dyn_gr`]). Any other address
    /// (or a non-blob payload) bails: no guessing at unknown meter layouts.
    ///
    /// Ingestion also runs live: the per-connection task in `connect`
    /// routes every streamed DYN blob through `decode_dyn_message`
    /// into the same cache, so the `gate_gr` / `comp_gr` param reads serve
    /// live reduction once the desk streams (see `subscribe_meters_once`).
    pub async fn ingest_dyn_message(&self, msg: &OscMessage) -> anyhow::Result<()> {
        let dyn_meters = Self::decode_dyn_message(msg)?;
        *self.dyn_cache.lock().await = Some((std::time::Instant::now(), dyn_meters));
        Ok(())
    }

    /// GR read for one strip from the DYN cache. Errors when no blob has
    /// been ingested yet (caller keeps the static scale) or the strip is
    /// out of range — never a fabricated zero.
    pub(super) async fn cached_gr(&self, strip: StripId, gate: bool) -> anyhow::Result<f32> {
        let cache = self.dyn_cache.lock().await;
        let Some((_, dyn_meters)) = cache
            .as_ref()
            .filter(|(at, _)| at.elapsed() <= std::time::Duration::from_millis(500))
        else {
            anyhow::bail!("xair: no DYN meter data yet (desk not streaming /meters/6)");
        };
        if gate {
            dyn_meters.gate_gr(strip.0)
        } else {
            // Resolve family-local slots from topology; returns, FX sends,
            // aux and DCAs have no slot in the ALL DYN payload.
            let family = XAIR_TOPOLOGY.iter().find(|f| {
                usize::from(strip.0) >= f.first && usize::from(strip.0) < f.first + f.count
            });
            match family.map(|f| (f.key, usize::from(strip.0) - f.first)) {
                Some(("ch", i)) => Ok(dyn_meters.comp[i]),
                Some(("bus", i)) => Ok(dyn_meters.bus[i]),
                Some(("main", 0)) => Ok(dyn_meters.lr),
                _ => anyhow::bail!("xair: no compressor GR slot for strip {}", strip.0),
            }
        }
    }

    pub(super) fn driver_telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)> {
        let levels = self
            .meter_latest
            .lock()
            .unwrap()
            .as_ref()
            .map(|(at, _)| *at);
        let gr = self
            .dyn_cache
            .try_lock()
            .ok()
            .and_then(|cache| cache.as_ref().map(|(at, _)| *at));
        Some((levels, gr))
    }

    pub(super) async fn driver_refresh_streams(&self) -> anyhow::Result<()> {
        let generation = self
            .connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        // Drain pre-suspend socket traffic through a lightweight reply
        // barrier, then require new samples. No cached replay becomes fresh.
        let info = session
            .query_timeout(
                addrs::INFO,
                openfader_transport::session::CONNECT_BURST_TIMEOUT,
            )
            .await;
        anyhow::ensure!(
            self.connection_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == generation,
            "Meter session changed"
        );
        *self.receive_since.lock().unwrap() = std::time::Instant::now();
        if self.known_model() {
            // Do not carry an earlier firmware's port proof across suspension.
            let mut banks = self.meter_banks.lock().unwrap();
            if banks.generation == generation {
                banks.layout = info.as_ref().ok().and_then(meter_banks::layout);
            }
            drop(banks);
            // A peer's rename may have been missed while suspended.
            self.mixer_name_changes.send_modify(|hint| hint.name = None);
        }
        *self.meter_latest.lock().unwrap() = None;
        *self.dyn_cache.lock().await = None;
        *self.automix_gain_cache.lock().await = None;
        if !session.reads_only() {
            session.send(addrs::XREMOTE, Vec::new()).await?;
        }
        self.subscribe_meters_once().await?;
        super::fx_insert::invalidate(&self.fx_insert, generation);
        self.return_reviews.lock().unwrap().invalidate(generation);
        super::key_listen::invalidate(&self.key_listen, generation);
        super::exclusive_solo::invalidate(&self.exclusive_solo, generation);
        super::mute_group::invalidate(&self.mute_group, generation);
        self.refresh_output_geq(session.clone(), generation);
        self.refresh_automix_settings(session.clone(), generation);
        self.refresh_output_misc(session.clone(), generation);
        self.refresh_bus_links(session.clone(), generation);
        self.refresh_output_routing(generation);
        Ok(())
    }

    /// Strip-ordered meter levels (one entry per strip, [`XAIR_STRIPS`]).
    /// /meters/1 has inputs 0..16, Aux 16/17, returns 18..26, buses
    /// 26..32 and sends 32..36 pre-fader. Main 36/37 is post-fader.
    /// The final monitor pair is not a strip. DCAs use their own timestamp.
    pub(super) fn driver_poll_meters(&self) -> openfader_core::MeterFrame {
        let since = *self.receive_since.lock().unwrap();
        let sample = self.meter_latest.lock().unwrap();
        let Some((_, latest)) = sample
            .as_ref()
            .filter(|(at, _)| *at >= since && at.elapsed() <= meter_banks::FRESH)
        else {
            return openfader_core::MeterFrame { levels: Vec::new() };
        };
        let mut levels = vec![0.0f32; XAIR_STRIPS];
        let inputs = latest.len().min(meter_banks::INPUT_COUNT);
        levels[..inputs].copy_from_slice(&latest[..inputs]);
        if self.known_model() && latest.len() == meter_banks::PRIMARY_COUNT {
            levels[35] = latest[16].max(latest[17]);
            if let Some(returns) = fx_return_pairs(latest) {
                for (i, [left, right]) in returns.into_iter().enumerate() {
                    levels[16 + i] = left.max(right);
                }
            }
            levels[20..30].copy_from_slice(&latest[26..36]);
            levels[30] = latest[36].max(latest[37]);
            if let Some((_, dca)) = self.meter_banks.lock().unwrap().fresh_dca(since) {
                levels[31..35].copy_from_slice(&dca);
            }
        }
        openfader_core::MeterFrame { levels }
    }

    pub(super) fn driver_poll_spectrum(&self) -> Vec<openfader_core::AudioSpectrum> {
        self.rta
            .lock()
            .unwrap()
            .as_ref()
            .map_or_else(Vec::new, |rta| rta.poll())
    }

    /// One stable /rtn/N strip per FX slot. The separate aux return has no slot.
    pub fn fx_return_targets(&self) -> impl Iterator<Item = (u8, String)> {
        let supported = self.known_model();
        (fx::SLOT_MIN..=fx::SLOT_MAX)
            .filter(move |_| supported)
            .map(|slot| (slot, openfader_core::strip_key("fxret", slot.into())))
    }

    /// /meters/3 on XR18 1.20 carries 14 values per slot. Slots 1–3
    /// were isolated in send mode and slot 4 via a stereo insert. Only
    /// the first and last pairs are levels common to these algorithms.
    /// The middle fields are algorithm-specific, not more audio taps.
    pub(super) fn fx_processor_taps(&self) -> impl Iterator<Item = (String, usize)> + '_ {
        (fx::SLOT_MIN..=fx::SLOT_MAX)
            .filter_map(|slot| self.fx_slot_target(slot))
            .enumerate()
            .flat_map(|(index, key)| {
                let start = index * meter_banks::FX_WIDTH;
                [
                    (format!("{key}/input"), start),
                    (format!("{key}/output"), start + meter_banks::FX_WIDTH - 2),
                ]
            })
    }

    /// Age of the actual primary sample and its stereo returns in slot order.
    pub fn fx_return_sample(&self) -> Option<(u64, FxReturnPairs)> {
        if !self.known_model() || !self.connected.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        let since = *self.receive_since.lock().unwrap();
        let sample = self.meter_latest.lock().unwrap();
        let (at, levels) = sample.as_ref()?;
        let age = at.elapsed();
        if *at < since || age > std::time::Duration::from_millis(500) {
            return None;
        }
        Some((age.as_millis() as u64, fx_return_pairs(levels)?))
    }

    pub(super) fn dca_meter_targets() -> impl Iterator<Item = String> {
        (1..=4).map(|n| openfader_core::strip_key("dca", n))
    }

    pub(super) fn driver_poll_output_meters(&self) -> openfader_core::OutputMeterSnapshot {
        use std::sync::atomic::Ordering;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let mut snapshot = openfader_core::OutputMeterSnapshot {
            generation,
            age_ms: 0,
            frames: Vec::new(),
        };
        let Some(facts) = self.model_facts() else {
            return snapshot;
        };
        if !self.connected.load(Ordering::Acquire) {
            return snapshot;
        }
        if let Some((age, returns)) = self.fx_return_sample() {
            snapshot.age_ms = age;
            for ((_, target), pair) in self.fx_return_targets().zip(returns) {
                snapshot.frames.push(openfader_core::OutputMeterFrame {
                    target,
                    levels: pair.to_vec(),
                    // Send isolation and independent USB L/R markers on 1.20.
                    inferred: false,
                    compressor_gr: None,
                });
            }
        }
        let since = *self.receive_since.lock().unwrap();
        let banks = self.meter_banks.lock().unwrap();
        if banks.generation != generation {
            return snapshot;
        }
        if let Some((at, values)) = banks.fx.as_ref().filter(|(at, values)| {
            *at >= since
                && at.elapsed() <= meter_banks::FRESH
                && values.len() == meter_banks::FX_COUNT
        }) {
            snapshot.age_ms = snapshot.age_ms.max(at.elapsed().as_millis() as u64);
            snapshot
                .frames
                .extend(self.fx_processor_taps().map(|(target, offset)| {
                    openfader_core::OutputMeterFrame {
                        target,
                        levels: values[offset..offset + 2].to_vec(),
                        inferred: false,
                        compressor_gr: None,
                    }
                }));
        }
        if let Some((at, values)) = banks.fresh_dca(since) {
            snapshot.age_ms = snapshot.age_ms.max(at.elapsed().as_millis() as u64);
            for (target, level) in Self::dca_meter_targets().zip(values) {
                snapshot.frames.push(openfader_core::OutputMeterFrame {
                    target,
                    levels: vec![level],
                    inferred: banks.layout != Some(models::MeterLayout::V126),
                    compressor_gr: None,
                });
            }
        }
        meter_banks::OUTPUTS.append(facts, &banks.output, banks.layout, since, &mut snapshot);
        meter_banks::INPUTS.append(facts, &banks.input, banks.layout, since, &mut snapshot);
        snapshot
    }

    pub(super) async fn driver_set_spectrum_target(
        &self,
        owner: &str,
        strip: Option<StripId>,
    ) -> anyhow::Result<()> {
        let stream = self.rta.lock().unwrap().clone();
        if let Some(stream) = stream {
            stream.target(owner, strip, false).await?;
        } else if strip.is_some() {
            anyhow::bail!("xair: RTA unavailable for this connection");
        }
        Ok(())
    }

    pub(super) async fn driver_subscribe_meters(
        &self,
    ) -> anyhow::Result<broadcast::Receiver<openfader_core::MeterFrame>> {
        let rx = self
            .subscribe_meters_with_interval(addrs::METER_RENEW_INTERVAL)
            .await?;
        // Blob-order cache drain feeding `poll_meters`: a resubscribed
        // clone sees every frame alongside the caller's receiver.
        let mut drain = rx.resubscribe();
        let cache = self.meter_latest.clone();
        let receive_since = self.receive_since.clone();
        let session = self.session().await?.as_ref().unwrap().clone();
        let generation = self.connection_generation.clone();
        let connection = generation.load(std::sync::atomic::Ordering::Acquire);
        let task = tokio::spawn(async move {
            loop {
                match drain.recv().await {
                    Ok(_frame) => {
                        if generation.load(std::sync::atomic::Ordering::Acquire) != connection {
                            break;
                        }
                        if let Ok(mut guard) = cache.lock() {
                            *guard = session
                                .latest_meter_sample()
                                .filter(|(at, _)| *at >= *receive_since.lock().unwrap())
                                .map(|(at, frame)| (at, frame.levels));
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        Ok(rx)
    }
}
