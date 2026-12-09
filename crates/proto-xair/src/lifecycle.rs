//! Connection lifecycle and mixer identity.
use super::*;

impl XAirDriver {
    /// Connect-time port sweep for a bare host (no `:port`): ping `/info`
    /// on 10024, then the 10023 fallback, each bounded by
    /// [`addrs::CONNECT_PROBE_TIMEOUT`](crate::addrs::CONNECT_PROBE_TIMEOUT);
    /// dial the first responder, preferring 10024. If neither answers,
    /// dial 10024 anyway — venue wifi may drop the ping but pass the
    /// session (same best-effort posture as the old unconditional dial).
    pub(super) async fn sweep_peer(host: &str) -> anyhow::Result<SocketAddr> {
        use openfader_transport::session::resolve_peer;
        if probe_port(host, addrs::PORT).await {
            return resolve_peer(host, addrs::PORT);
        }
        if probe_port(host, addrs::FALLBACK_PORT).await {
            return resolve_peer(host, addrs::FALLBACK_PORT);
        }
        resolve_peer(host, addrs::PORT)
    }

    /// True for X-Air family `/info` models (XR12/XR16/XR18, MR18).
    /// X32/M32 desks answer the same `/info` shape on UDP 10023 with
    /// models like `X32`, `X32RACK`, `M32` (protocol reference protocol v4.09-02);
    /// the connect-time fallback sweep reaches that port, so the model
    /// must be checked before any X-Air map is applied.
    pub(super) fn is_xair_model(model: &str) -> bool {
        let norm: String = model
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        matches!(norm.as_str(), "xr12" | "xr16" | "xr18" | "mr18") || norm.contains("xair")
    }
    /// Map a raw `/info` reply to [`MixerInfo`]. Hardware order (baseline
    /// §1, XR18 FW 1.20 `/info` → `[V0.04, Studio, XR18, 1.20]`):
    /// index 1 = name, 2 = model, 3 = firmware (index 0 is the protocol
    /// revision). Short replies yield empty fields rather than guesses.
    pub(super) fn info_from_strings(strings: Vec<String>, peer: String) -> MixerInfo {
        MixerInfo {
            name: strings.get(1).cloned().unwrap_or_default(),
            model: strings.get(2).cloned().unwrap_or_default(),
            firmware: strings.get(3).cloned().unwrap_or_default(),
            addr: peer,
        }
    }

    pub(super) async fn driver_connect(&self, addr: &str) -> anyhow::Result<()> {
        // Connect-time port sweep: bare hosts try 10024 then the 10023
        // fallback (sub-second probes each); an explicit `:port` is dialed
        // as-is with no sweep. Neither path touches the steady-state 2 s
        // query timeout.
        let peer = if has_explicit_port(addr) {
            openfader_transport::session::resolve_peer(addr, addrs::PORT)?
        } else {
            Self::sweep_peer(addr).await?
        };
        let session =
            std::sync::Arc::new(OscSession::connect(peer, Some(KeepaliveConfig::xremote())).await?);
        // Authoritative discovery ping: a UDP "connect" always succeeds, so
        // without this a silent desk would link as connected and then time
        // out every query (phantom link, tap-to-connect looks dead with no
        // message). Two attempts absorb one lost datagram on flaky venue
        // wifi; a desk that answers nothing fails fast with the address in
        // the message so the UI can offer a retry. Attempts use the
        // connect-burst budget (not the steady-state 2 s query timeout).
        let mut verified: Option<Vec<String>> = None;
        for _ in 0..2 {
            if let Ok(reply) = session
                .query_timeout(
                    addrs::INFO,
                    openfader_transport::session::CONNECT_BURST_TIMEOUT,
                )
                .await
            {
                verified = Some(openfader_transport::osc::string_args(&reply));
                break;
            }
        }
        let Some(strings) = verified else {
            anyhow::bail!(
                "no reply from {peer} - check the desk is powered, on this network, and the IP is correct"
            );
        };
        // Provider-owned identity: the 10023 fallback can reach an
        // X32/M32 desk whose `/info` shape matches ours. Never apply
        // X-Air maps to a foreign model.
        let model = strings.get(2).cloned().unwrap_or_default();
        anyhow::ensure!(
            Self::is_xair_model(&model),
            "not an X-Air mixer (model {model:?} at {peer}) - refusing to apply X-Air maps"
        );
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        let connection = self
            .connection_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        *self.receive_since.lock().unwrap() = std::time::Instant::now();
        *self.meter_latest.lock().unwrap() = None;
        *self.link_cache.lock().unwrap() = [None; 8];
        {
            let mut cache = self.bus_link_cache.lock().unwrap();
            for entry in cache.iter_mut() {
                entry.0 = entry.0.wrapping_add(1);
                entry.1 = None;
            }
        }
        *self.bus_link_observations.lock().unwrap() = [(0, None); 3];
        *self.link_policy_cache.lock().unwrap() = [(0, None); 4];
        *self.usb_interface.lock().unwrap() = Default::default();
        *self.safe_levels.lock().unwrap() = Default::default();
        *self.target_solo.lock().unwrap() = Default::default();
        *self.clock_rate.lock().unwrap() = Default::default();
        *self.midi_setup.lock().unwrap() = Default::default();
        *self.mute_behavior.lock().unwrap() = Default::default();
        self.usb_interface.lock().unwrap().generation = connection;
        self.safe_levels.lock().unwrap().generation = connection;
        self.target_solo.lock().unwrap().generation = connection;
        self.clock_rate.lock().unwrap().generation = connection;
        self.midi_setup.lock().unwrap().generation = connection;
        self.mute_behavior.lock().unwrap().generation = connection;
        self.bus_link_pending
            .store(0, std::sync::atomic::Ordering::Release);
        self.link_policy_pending
            .store(0, std::sync::atomic::Ordering::Release);
        *self.link_writes.lock().unwrap() = [None; 8];
        *self.dyn_cache.lock().await = None;
        *self.automix_gain_cache.lock().await = None;
        // Desk-broadcast ingest: parse every unmatched inbound message into
        // the stable update channel (one task per connection; it exits when
        // the next connect drops this session). `/meters/6` ALL DYN blobs
        // ride along here too (the transport hub only forwards levels, so
        // the session files DYN blobs as unmatched traffic): route them
        // into the GR cache backing the `gate_gr` / `comp_gr` param reads.
        let mut rx = session.subscribe_received_updates();
        let tx = self.update_tx.clone();
        let dyn_cache = self.dyn_cache.clone();
        let automix_gain_cache = self.automix_gain_cache.clone();
        let receive_since = self.receive_since.clone();
        let generation = self.connection_generation.clone();
        let link_cache = self.link_cache.clone();
        let usb_interface = self.usb_interface.clone();
        let safe_levels = self.safe_levels.clone();
        let target_solo = self.target_solo.clone();
        let clock_rate = self.clock_rate.clone();
        let midi_setup = self.midi_setup.clone();
        let mute_behavior = self.mute_behavior.clone();
        let link_policy_cache = self.link_policy_cache.clone();
        let link_policy_pending = self.link_policy_pending.clone();
        let bus_link_cache = self.bus_link_cache.clone();
        let bus_link_observations = self.bus_link_observations.clone();
        let bus_link_pending = self.bus_link_pending.clone();
        let model = self.model;
        let task = tokio::spawn(async move {
            let mut fx_types = [None; 4];
            loop {
                match rx.recv().await {
                    Ok((received_at, msg)) => {
                        if received_at < *receive_since.lock().unwrap() {
                            continue;
                        }
                        if generation.load(std::sync::atomic::Ordering::Acquire) != connection {
                            break;
                        }
                        super::target_solo::record(&target_solo, &msg, received_at, connection);
                        for (cache, spec) in [
                            (&usb_interface, &super::prefs::USB_INTERFACE),
                            (&safe_levels, &super::prefs::SAFE_LEVELS),
                            (&clock_rate, &super::prefs::CLOCK_RATE),
                        ] {
                            super::prefs::record(
                                cache,
                                &msg,
                                received_at,
                                connection,
                                spec.address,
                                1,
                            );
                        }
                        super::prefs::record(
                            &midi_setup,
                            &msg,
                            received_at,
                            connection,
                            super::midi_setup::ADDRESS,
                            super::midi_setup::MAX,
                        );
                        super::mute_behavior::record(&mute_behavior, &msg, received_at, connection);
                        if msg.addr == "/config/linkcfg" || msg.addr.starts_with("/config/linkcfg/")
                        {
                            super::link_policy::record(
                                &link_policy_cache,
                                &link_policy_pending,
                                &msg,
                                received_at,
                                &generation,
                                connection,
                            );
                        }
                        if let Some((pair, linked)) = super::assignments::parse_channel_link(&msg) {
                            // An unsolicited OFF or a late query reply can race a
                            // link write. Only an explicit fresh read may grant
                            // single-strip control; ON always protects both.
                            link_cache.lock().unwrap()[pair] =
                                linked.then_some((received_at, true));
                        }
                        if msg.addr == "/config/buslink" || msg.addr.starts_with("/config/buslink/")
                        {
                            let mut cache = bus_link_cache.lock().unwrap();
                            let mut observations = bus_link_observations.lock().unwrap();
                            let observed = if msg.addr == "/config/buslink" {
                                match msg.args.as_slice() {
                                    [OscType::Int(a @ 0..=1), OscType::Int(b @ 0..=1), OscType::Int(c @ 0..=1)] => {
                                        Some(vec![(0, *a == 1), (1, *b == 1), (2, *c == 1)])
                                    }
                                    _ => None,
                                }
                            } else {
                                super::assignments::parse_bus_link(&msg).map(|entry| vec![entry])
                            };
                            if let Some(observed) = observed {
                                for (pair, linked) in observed {
                                    if bus_link_pending.load(std::sync::atomic::Ordering::Acquire)
                                        & (1 << pair)
                                        != 0
                                    {
                                        cache[pair].0 = cache[pair].0.wrapping_add(1);
                                        cache[pair].1 = None;
                                        continue;
                                    }
                                    if observations[pair]
                                        .1
                                        .is_none_or(|(_, prior)| prior != linked)
                                    {
                                        cache[pair].0 = cache[pair].0.wrapping_add(1);
                                        cache[pair].1 = None;
                                        observations[pair].0 = observations[pair].0.wrapping_add(1);
                                    }
                                    // Display freshness never refreshes the separate
                                    // explicit-read evidence used for admission.
                                    observations[pair].1 = Some((received_at, linked));
                                }
                            } else {
                                for entry in cache.iter_mut().chain(observations.iter_mut()) {
                                    entry.0 = entry.0.wrapping_add(1);
                                    entry.1 = None;
                                }
                            }
                        }
                        if msg.addr == "/meters/7" {
                            if let Some(values) = Self::decode_automix_gain(&msg) {
                                *automix_gain_cache.lock().await = Some((received_at, values));
                            }
                            continue;
                        }
                        if msg.addr == addrs::METER_DYN_SUBSCRIBE {
                            if let Ok(dyn_m) = Self::decode_dyn_message(&msg) {
                                *dyn_cache.lock().await = Some((received_at, dyn_m));
                            }
                            continue;
                        }
                        if let Some(rest) = msg.addr.strip_prefix("/fx/") {
                            if let Some((slot, leaf)) = rest.split_once('/') {
                                if let Ok(slot @ 1..=4) = slot.parse::<u16>() {
                                    let type_args = if leaf == "type" {
                                        Some(msg.args.as_slice())
                                    } else {
                                        None
                                    };
                                    if let Some(args) = type_args {
                                        if let Ok(index) = fx::parse_fx_type(args) {
                                            fx_types[slot as usize - 1] = Some(index);
                                            let _ = tx.send(openfader_core::ParamUpdate {
                                                received_at,
                                                strip: StripId(slot),
                                                param: "_fx_type".into(),
                                                value: ParamValue::Float(index as f32),
                                            });
                                        }
                                    } else if let Some(index) = leaf
                                        .strip_prefix("par/")
                                        .and_then(|n| n.parse::<u8>().ok())
                                        .filter(|n| (1..=64).contains(n))
                                    {
                                        if let Some(effect) = fx_types[slot as usize - 1] {
                                            if let Some(def) = fx::fx_param_def(effect, index) {
                                                if let Ok(value) =
                                                    fx::parse_fx_param(&msg.args, Some(&def))
                                                {
                                                    let _ = tx.send(openfader_core::ParamUpdate {
                                                        received_at,
                                                        strip: StripId(slot),
                                                        param: format!("_fx_par{index:02}"),
                                                        value: ParamValue::Float(value),
                                                    });
                                                }
                                            }
                                        } else {
                                            let _ = tx.send(openfader_core::ParamUpdate {
                                                received_at,
                                                strip: StripId(slot),
                                                param: "_fx_dirty".into(),
                                                value: ParamValue::Bool(true),
                                            });
                                        }
                                    } else if leaf == "par" {
                                        if let Some(effect) = fx_types[slot as usize - 1] {
                                            for (i, arg) in msg.args.iter().take(64).enumerate() {
                                                if let Some(def) =
                                                    fx::fx_param_def(effect, i as u8 + 1)
                                                {
                                                    if let Ok(value) = fx::parse_fx_param(
                                                        std::slice::from_ref(arg),
                                                        Some(&def),
                                                    ) {
                                                        let _ =
                                                            tx.send(openfader_core::ParamUpdate {
                                                                received_at,
                                                                strip: StripId(slot),
                                                                param: format!(
                                                                    "_fx_par{:02}",
                                                                    i + 1
                                                                ),
                                                                value: ParamValue::Float(value),
                                                            });
                                                    }
                                                }
                                            }
                                        }
                                    } else if leaf.is_empty() {
                                        // No positional guessing for unknown FX containers.
                                    }
                                }
                            } else if let Ok(slot @ 1..=4) = rest.parse::<u16>() {
                                if let Ok(index) = fx::parse_fx_type(&msg.args) {
                                    fx_types[slot as usize - 1] = Some(index);
                                    let _ = tx.send(openfader_core::ParamUpdate {
                                        received_at,
                                        strip: StripId(slot),
                                        param: "_fx_type".into(),
                                        value: ParamValue::Float(index as f32),
                                    });
                                }
                            }
                            continue;
                        }
                        if msg.addr == "/node" {
                            // Display-unit node text is never decoded as normalized
                            // OSC. Re-read a captured typed container at normal budget.
                            if let Some(OscType::String(text)) = msg.args.first() {
                                for line in text.lines().take(256) {
                                    let Some(path) = line.split_whitespace().next() else {
                                        continue;
                                    };
                                    let route = XAIR_TOPOLOGY
                                        .iter()
                                        .flat_map(|f| f.first..f.first + f.count)
                                        .find_map(|i| {
                                            let (_, root) = strip_root(i as u16).ok()?;
                                            if path == root {
                                                return Some((i as u16, None));
                                            }
                                            path.strip_prefix(&(root + "/"))
                                                .map(|suffix| (i as u16, Some(suffix.to_string())))
                                        });
                                    let (strip, value) = match route {
                                        Some((strip, Some(suffix))) => {
                                            (strip, ParamValue::Text(suffix))
                                        }
                                        Some((strip, None)) => (strip, ParamValue::Bool(true)),
                                        None if path.starts_with("/fx/") => {
                                            let _ = tx.send(openfader_core::ParamUpdate {
                                                received_at,
                                                strip: StripId(0),
                                                param: "_fx_dirty".into(),
                                                value: ParamValue::Bool(true),
                                            });
                                            continue;
                                        }
                                        None => (u16::MAX, ParamValue::Bool(true)),
                                    };
                                    let _ = tx.send(openfader_core::ParamUpdate {
                                        received_at,
                                        strip: StripId(strip),
                                        param: "_sync_dirty".into(),
                                        value,
                                    });
                                }
                            }
                            continue;
                        }
                        for (strip, param, value) in parse_inbound(&msg).into_iter().chain(
                            if model == addrs::XAirModel::Xr18 {
                                inbound::non_input_solos(&msg)
                            } else {
                                Vec::new()
                            },
                        ) {
                            let _ = tx.send(openfader_core::ParamUpdate {
                                received_at,
                                strip: StripId(strip),
                                param: param.to_string(),
                                value,
                            });
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        super::target_solo::invalidate(&target_solo, connection);
                        for cache in [&usb_interface, &safe_levels, &clock_rate, &midi_setup] {
                            super::prefs::invalidate(cache, connection);
                        }
                        super::mute_behavior::invalidate(&mute_behavior, connection);
                        eprintln!(
                            "xair: control receive lagged {n}; requesting bounded reconciliation"
                        );
                        let _ = tx.send(openfader_core::ParamUpdate {
                            received_at: std::time::Instant::now(),
                            strip: StripId(u16::MAX),
                            param: "_sync_dirty".into(),
                            value: ParamValue::Bool(true),
                        });
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        // Only unsolicited traffic enters this lane: query replies are
        // matched before `subscribe_updates`. A routing or physical-headamp
        // change invalidates any previously displayed source-bound preamp.
        let mut source_updates = session.subscribe_updates();
        let preamp_tx = self.update_tx.clone();
        let generation = self.connection_generation.clone();
        let task = tokio::spawn(async move {
            loop {
                let msg = match source_updates.recv().await {
                    Ok(msg) => msg,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = preamp_tx.send(openfader_core::ParamUpdate {
                            received_at: std::time::Instant::now(),
                            strip: StripId(u16::MAX),
                            param: "_preamp_routes_dirty".into(),
                            value: ParamValue::Bool(true),
                        });
                        continue;
                    }
                    Err(_) => break,
                };
                if generation.load(std::sync::atomic::Ordering::Acquire) != connection {
                    break;
                }
                let strip = if msg.addr.starts_with("/headamp/") {
                    Some(u16::MAX)
                } else if let Some(rest) = msg.addr.strip_prefix("/ch/") {
                    rest.split_once('/').and_then(|(ch, leaf)| {
                        if !matches!(
                            leaf,
                            "config/insrc" | "config/rtnsrc" | "preamp/rtnsw" | "config" | "preamp"
                        ) {
                            return None;
                        }
                        ch.parse::<u16>()
                            .ok()
                            .filter(|ch| (1..=16).contains(ch))
                            .map(|ch| ch - 1)
                    })
                } else {
                    None
                };
                if let Some(strip) = strip {
                    let _ = preamp_tx.send(openfader_core::ParamUpdate {
                        received_at: std::time::Instant::now(),
                        strip: StripId(strip),
                        param: "_preamp_dirty".into(),
                        value: ParamValue::Bool(true),
                    });
                }
            }
        });
        self.tasks.lock().unwrap().push(task);
        let old_rta = self.rta.lock().unwrap().take();
        if let Some(old) = old_rta {
            let _ = old.target("", None, true).await;
        }
        // Same OSC session as the selector: XR18 meter provenance is session-bound.
        // The actor runs concurrently; no RTA round trip blocks hydration.
        let stream = std::sync::Arc::new(rta::RtaStream::start(session.clone(), connection));
        *self.rta.lock().unwrap() = Some(stream);
        self.refresh_bus_links(session.clone(), connection);
        self.refresh_link_policies(session.clone(), connection);
        self.refresh_pref(session.clone(), super::prefs::USB_INTERFACE.address);
        self.refresh_pref(session.clone(), super::prefs::SAFE_LEVELS.address);
        self.refresh_target_solo(session.clone());
        self.refresh_pref(session.clone(), super::prefs::CLOCK_RATE.address);
        self.refresh_pref(session.clone(), super::midi_setup::ADDRESS);
        self.refresh_mute_behavior(session.clone());
        self.start_output_routing(session.clone(), connection);
        self.start_blocks(
            &super::output_geq::SPEC,
            &self.output_geq,
            session.clone(),
            connection,
        );
        self.start_blocks(
            &super::automix_settings::SPEC,
            &self.automix_settings,
            session.clone(),
            connection,
        );
        self.start_settings(&super::desk_settings::RTA, session.clone(), connection);
        self.start_settings(&super::desk_settings::MONITOR, session.clone(), connection);
        self.start_blocks(
            &super::output_misc::SPEC,
            &self.output_misc,
            session.clone(),
            connection,
        );
        *self.session.lock().await = Some(session);
        *self.peer.lock().await = peer.to_string();
        self.connected
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    pub(super) async fn driver_disconnect(&self) -> anyhow::Result<()> {
        *self.usb_interface.lock().unwrap() = Default::default();
        *self.safe_levels.lock().unwrap() = Default::default();
        *self.target_solo.lock().unwrap() = Default::default();
        *self.clock_rate.lock().unwrap() = Default::default();
        *self.midi_setup.lock().unwrap() = Default::default();
        *self.mute_behavior.lock().unwrap() = Default::default();
        self.connected
            .store(false, std::sync::atomic::Ordering::Release);
        *self.link_cache.lock().unwrap() = [None; 8];
        {
            let mut cache = self.bus_link_cache.lock().unwrap();
            for entry in cache.iter_mut() {
                entry.0 = entry.0.wrapping_add(1);
                entry.1 = None;
            }
        }
        *self.bus_link_observations.lock().unwrap() = [(0, None); 3];
        {
            let mut cache = self.link_policy_cache.lock().unwrap();
            self.connection_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            *cache = [(0, None); 4];
        }
        self.bus_link_pending
            .store(0, std::sync::atomic::Ordering::Release);
        self.link_policy_pending
            .store(0, std::sync::atomic::Ordering::Release);
        *self.link_writes.lock().unwrap() = [None; 8];
        let old_rta = self.rta.lock().unwrap().take();
        if let Some(old) = old_rta {
            let _ = old.target("", None, true).await;
        }
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        self.session.lock().await.take();
        self.peer.lock().await.clear();
        *self.meter_latest.lock().unwrap() = None;
        *self.dyn_cache.lock().await = None;
        *self.automix_gain_cache.lock().await = None;
        Ok(())
    }

    pub(super) async fn driver_query_info(&self) -> anyhow::Result<MixerInfo> {
        let guard = self.session().await?;
        let reply = guard.as_ref().unwrap().query(addrs::INFO).await?;
        let peer = self.peer.lock().await.clone();
        Ok(Self::info_from_strings(osc::string_args(&reply), peer))
    }
}
