//! Connection lifecycle and mixer identity.
use super::*;
use openfader_transport::read_only::{Access, Traffic};

/// The mixer that answered, the session with it, and its `/info` reply.
type Opened = (SocketAddr, std::sync::Arc<OscSession>, OscMessage);

impl XAirDriver {
    /// Open a session with the mixer at `peer` and return its `/info` reply. A
    /// UDP "connect" always succeeds, so only that reply proves a mixer.
    async fn open_session(peer: SocketAddr, access: Access) -> anyhow::Result<Opened> {
        // A mixer reports its changes to a few clients only, so a check takes
        // none of their places.
        let changes = (access == Access::Full).then(KeepaliveConfig::xremote);
        let session = std::sync::Arc::new(OscSession::connect_as(peer, changes, access).await?);
        session.retry_reads();
        let timeout = openfader_transport::session::CONNECT_TIMEOUT;
        let reply = session.query_timeout(addrs::INFO, timeout).await.map_err(|_| {
            anyhow::anyhow!(
                "no reply from {peer} - check the desk is powered, on this network, and the IP is correct"
            )
        })?;
        Ok((peer, session, reply))
    }

    /// The same for an address without a port. The usual port is dialed at
    /// once. Meanwhile the other one is asked, and used only if the usual one
    /// stays silent.
    async fn open_host(host: &str, access: Access) -> anyhow::Result<Opened> {
        use openfader_transport::session::resolve_peer;
        let usual = Self::open_session(resolve_peer(host, addrs::PORT)?, access);
        let other = async {
            if !probe_port(host, addrs::FALLBACK_PORT).await {
                std::future::pending::<()>().await;
            }
        };
        tokio::pin!(usual, other);
        let failed = tokio::select! {
            biased;
            opened = &mut usual => match opened {
                Ok(opened) => return Ok(opened),
                Err(error) => Some(error),
            },
            () = &mut other => None,
        };
        match failed {
            Some(error) => {
                if tokio::time::timeout(addrs::CONNECT_PROBE_TIMEOUT, other)
                    .await
                    .is_err()
                {
                    return Err(error);
                }
            }
            None => {
                if let Ok(Ok(opened)) =
                    tokio::time::timeout(addrs::CONNECT_PROBE_TIMEOUT, usual).await
                {
                    return Ok(opened);
                }
            }
        }
        Self::open_session(resolve_peer(host, addrs::FALLBACK_PORT)?, access).await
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

    /// Connect over a session that refuses everything but reads.
    pub async fn connect_read_only(&self, addr: &str) -> anyhow::Result<std::sync::Arc<Traffic>> {
        self.driver_connect(addr, Access::ReadOnly).await
    }

    pub(super) async fn driver_connect(
        &self,
        addr: &str,
        access: Access,
    ) -> anyhow::Result<std::sync::Arc<Traffic>> {
        let (peer, session, reply) = if has_explicit_port(addr) {
            let peer = openfader_transport::session::resolve_peer(addr, addrs::PORT)?;
            Self::open_session(peer, access).await?
        } else {
            Self::open_host(addr, access).await?
        };
        let traffic = session.traffic();
        // The 10023 fallback can reach an X32 or M32, which answers `/info` the
        // same way. A model missing from the table has unknown connectors and
        // ranges, so it gets no controls, even when its name looks related.
        let strings = openfader_transport::osc::string_args(&reply);
        let model = strings.get(2).cloned().unwrap_or_default();
        anyhow::ensure!(
            models::facts(&model).is_some(),
            openfader_core::unsupported_model("X Air", &model)
        );
        session.set_meter_decoder(meter_banks::primary)?;
        // Never pair an old session with a new desk's FX routing profile.
        let _routes = self.fx_route_write.lock().await;
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        let connection = self
            .connection_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        *self.facts.write().unwrap() = models::facts(&model);
        *self.fader_grid.write().unwrap() =
            (self.known_model() && strings.len() == 4 && reply.args.len() == 4)
                .then(|| models::fader_grid(&strings[3]))
                .flatten();
        *self.model.write().unwrap() = model;
        *self.firmware.write().unwrap() = strings.get(3).cloned().unwrap_or_default();
        if self.known_model() {
            self.native.lock().unwrap().observe(&session)?;
        }
        self.snapshot_ear.close();
        self.snapshot_log.end();
        if self.known_model() && access == Access::Full {
            let log = self.snapshot_log.begin("mixer-snapshots");
            self.keep_task(tokio::spawn(self.snapshot_ear.follow(session.clone(), log)));
        }
        let snapshot_ear = self.snapshot_ear.clone();
        *self.receive_since.lock().unwrap() = std::time::Instant::now();
        *self.meter_banks.lock().unwrap() = meter_banks::Banks {
            generation: connection,
            layout: meter_banks::layout(&reply),
            ..Default::default()
        };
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
        *self.autosave.lock().unwrap() = Default::default();
        *self.clock_rate.lock().unwrap() = Default::default();
        *self.midi_setup.lock().unwrap() = Default::default();
        *self.mute_behavior.lock().unwrap() = Default::default();
        self.usb_interface.lock().unwrap().generation = connection;
        self.safe_levels.lock().unwrap().generation = connection;
        self.autosave.lock().unwrap().generation = connection;
        {
            let mut cache = self.fx_insert.lock().unwrap();
            *cache = Default::default();
            cache.generation = connection;
        }
        *self.exclusive_solo.lock().unwrap() = super::exclusive_solo::Cache::new(connection);
        *self.mute_group.lock().unwrap() = super::mute_group::Cache::new(connection);
        *self.key_listen.lock().unwrap() =
            super::key_listen::Cache::new(connection, self.known_model());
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
        let banks = self.meter_banks.clone();
        let automix_gain_cache = self.automix_gain_cache.clone();
        let receive_since = self.receive_since.clone();
        let generation = self.connection_generation.clone();
        let link_cache = self.link_cache.clone();
        let usb_interface = self.usb_interface.clone();
        let safe_levels = self.safe_levels.clone();
        let autosave = self.autosave.clone();
        let fx_insert = self.fx_insert.clone();
        let exclusive_solo = self.exclusive_solo.clone();
        let mute_group = self.mute_group.clone();
        let key_listen = self.key_listen.clone();
        let clock_rate = self.clock_rate.clone();
        let midi_setup = self.midi_setup.clone();
        let mute_behavior = self.mute_behavior.clone();
        let link_policy_cache = self.link_policy_cache.clone();
        let link_policy_pending = self.link_policy_pending.clone();
        let bus_link_cache = self.bus_link_cache.clone();
        let bus_link_observations = self.bus_link_observations.clone();
        let bus_link_pending = self.bus_link_pending.clone();
        let return_routes = self.observes_returns();
        let return_reviews = self.return_reviews.clone();
        return_reviews.lock().unwrap().reset(connection);
        let known_model = self.known_model();
        let processor_history = self.processor_history.clone();
        let preamp_revision = self.preamp_scope.changes.clone();
        let gain_revisions = self.preamp_scope.gain_revisions.clone();
        let route_revisions = self.preamp_scope.routes.clone();
        let owner_revisions = self.preamp_scope.owners.clone();
        for head in self.preamp_scope.heads.iter() {
            head.store(-1, std::sync::atomic::Ordering::Release);
        }
        let heads = self.preamp_scope.heads.clone();
        let capture_revision = self.capture_revision.clone();
        let task = tokio::spawn(async move {
            let mut preamp = super::preamp::observations::Observations::default();
            use super::preamp::observations::Affected;
            let invalidate_routes = |received_at, channel: Option<usize>, affected: Affected| {
                for (index, revision) in owner_revisions.iter().enumerate() {
                    if affected.includes(index) {
                        revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                }
                preamp_revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                for (index, revision) in route_revisions.iter().enumerate() {
                    if channel.is_none_or(|ch| ch == index + 1) {
                        revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                }
                let _ = tx.send(openfader_core::ParamUpdate {
                    received_at,
                    strip: StripId(u16::MAX),
                    param: "_routing_dirty".into(),
                    value: ParamValue::Bool(true),
                });
                let dirty = |strip| {
                    let _ = tx.send(openfader_core::ParamUpdate {
                        received_at,
                        strip: StripId(strip),
                        param: "_preamp_routes_dirty".into(),
                        value: ParamValue::Bool(true),
                    });
                };
                if affected == Affected::All {
                    return dirty(u16::MAX);
                }
                // The last request is read first. Start with the channel
                // that changed.
                let changed = channel.map(|ch| ch - 1);
                for ch in (0..owner_revisions.len())
                    .filter(|ch| affected.includes(*ch) && Some(*ch) != changed)
                    .chain(changed)
                {
                    dirty(ch as u16);
                }
            };
            let mut fx_types = [None; 4];
            let mut received = 0u8;
            loop {
                match rx.recv().await {
                    Ok((received_at, msg)) => {
                        if received_at < *receive_since.lock().unwrap() {
                            continue;
                        }
                        if generation.load(std::sync::atomic::Ordering::Acquire) != connection {
                            break;
                        }
                        snapshot_ear.hear(received_at, &msg);
                        if known_model && super::soundcheck_readback::capture_route_unverified(&msg)
                        {
                            capture_revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        }
                        if return_routes && msg.addr.starts_with("/rtn/") {
                            let changed = return_reviews.lock().unwrap().observe(
                                &msg,
                                received_at,
                                connection,
                            );
                            if let Some(strip) = changed {
                                let _ = tx.send(openfader_core::ParamUpdate {
                                    received_at,
                                    strip,
                                    param: "_routing_dirty".into(),
                                    value: ParamValue::Bool(true),
                                });
                            }
                        }
                        if known_model && msg.addr.starts_with("/headamp/") {
                            if let Some(i) = preamp.changed_gain(&msg) {
                                gain_revisions[i].fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                            }
                        }
                        if let Some(affected) =
                            known_model.then(|| preamp.observe(&msg)).flatten()
                        {
                            let channel = msg
                                .addr
                                .strip_prefix("/ch/")
                                .and_then(|rest| rest.split_once('/'))
                                .and_then(|(ch, _)| ch.parse::<usize>().ok());
                            invalidate_routes(received_at, channel, affected);
                        }
                        if let Some((ch, head)) = preamp.listening(&msg.addr) {
                            heads[ch].store(head, std::sync::atomic::Ordering::Release);
                        }
                        // Keep the processor guard's own ordered cursor within the
                        // session ring. A command still drains it at dispatch.
                        received = received.wrapping_add(1);
                        if received.is_multiple_of(64) {
                            if let Ok(mut state) = processor_history.try_lock() {
                                if let Some(history) = state.as_mut() {
                                    history.maintain(connection);
                                }
                            }
                        }
                        if known_model {
                            super::exclusive_solo::record(
                                &exclusive_solo,
                                &msg,
                                received_at,
                                connection,
                            );
                            super::mute_group::record(&mute_group, &msg, received_at, connection);
                            // A malformed bank proves no individual switch.
                            if (msg.addr == addrs::SOLO_SW
                                && super::exclusive_solo::decode_bank(&msg).is_none())
                                || (msg.addr.starts_with("/-stat/solosw/")
                                    && !matches!(msg.args.as_slice(), [OscType::Int(0..=1)]))
                            {
                                continue;
                            }
                        }
                        super::key_listen::record(&key_listen, &msg, received_at, connection);
                        for (cache, spec) in [
                            (&usb_interface, &super::prefs::USB_INTERFACE),
                            (&safe_levels, &super::prefs::SAFE_LEVELS),
                            (&autosave, &super::prefs::AUTOSAVE),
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
                        if msg.addr == assignments::CHANNEL_LINKS {
                            let mut links = link_cache.lock().unwrap();
                            if let Some(flags) = assignments::channel_links(&msg) {
                                for (entry, linked) in links.iter_mut().zip(flags) {
                                    // ON always narrows access. OFF cannot grant or
                                    // renew single-strip access without a query.
                                    if linked && entry.is_none_or(|(at, _)| at < received_at) {
                                        *entry = Some((received_at, true));
                                    }
                                }
                            } else {
                                links.fill(None);
                            }
                        } else if let Some((pair, linked)) =
                            super::assignments::parse_channel_link(&msg)
                        {
                            // The guarded send review queries this leaf too. Its
                            // identical OFF echo must neither revoke nor renew
                            // the current five-second admission. As with the
                            // bulk reply, only the soliciting reader can grant
                            // single-strip control. ON protects both immediately.
                            if linked {
                                let mut links = link_cache.lock().unwrap();
                                if links[pair].is_none_or(|(at, _)| at < received_at) {
                                    links[pair] = Some((received_at, true));
                                }
                            }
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
                        if matches!(
                            meter_banks::address(&msg),
                            "meters/2" | "meters/3" | "meters/5" | "meters/8"
                        ) {
                            if known_model {
                                banks.lock().unwrap().record(&msg, received_at, connection);
                            }
                            continue;
                        }
                        if meter_banks::address(&msg) == "meters/7" {
                            if let Some(values) = Self::decode_automix_gain(&msg) {
                                *automix_gain_cache.lock().await = Some((received_at, values));
                            }
                            continue;
                        }
                        if meter_banks::address(&msg) == "meters/6" {
                            if let Ok(dyn_m) = Self::decode_dyn_message(&msg) {
                                *dyn_cache.lock().await = Some((received_at, dyn_m));
                            }
                            continue;
                        }
                        if let Some(rest) = msg.addr.strip_prefix("/fx/") {
                            if super::fx_insert::record(&fx_insert, &msg, received_at, connection)
                                && known_model
                            {
                                let _ = tx.send(openfader_core::ParamUpdate {
                                    received_at,
                                    strip: StripId(u16::MAX),
                                    param: "_fx_editor".into(),
                                    value: ParamValue::Bool(true),
                                });
                            }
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
                        for (strip, param, value) in
                            parse_inbound(&msg).into_iter().chain(if known_model {
                                inbound::non_input_solos(&msg)
                            } else {
                                Vec::new()
                            })
                        {
                            if param == input::RETURN_TRIM_ID && !return_routes {
                                continue;
                            }
                            if !known_model
                                && (aux_fx_send(strip, param)
                                    || cross_fx_send(strip, param).is_some())
                            {
                                continue;
                            }
                            let _ = tx.send(openfader_core::ParamUpdate {
                                received_at,
                                strip: StripId(strip),
                                param: param.to_string(),
                                value,
                            });
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        if known_model {
                            preamp = Default::default();
                            capture_revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                            return_reviews.lock().unwrap().invalidate(connection);
                            invalidate_routes(std::time::Instant::now(), None, Affected::All);
                        }
                        link_cache.lock().unwrap().fill(None);
                        super::exclusive_solo::invalidate(&exclusive_solo, connection);
                        super::mute_group::invalidate(&mute_group, connection);
                        super::key_listen::invalidate(&key_listen, connection);
                        super::fx_insert::invalidate(&fx_insert, connection);
                        fx_types.fill(None);
                        if known_model {
                            let _ = tx.send(openfader_core::ParamUpdate {
                                received_at: std::time::Instant::now(),
                                strip: StripId(u16::MAX),
                                param: "_fx_editor".into(),
                                value: ParamValue::Bool(true),
                            });
                        }
                        for cache in [
                            &usb_interface,
                            &safe_levels,
                            &autosave,
                            &clock_rate,
                            &midi_setup,
                        ] {
                            super::prefs::invalidate(cache, connection);
                        }
                        super::prefs::invalidate_rows(&mute_behavior, connection);
                        openfader_core::diagnostic!(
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
        self.keep_task(task);
        // Learn physical baselines from matched replies in exact socket order.
        // Incidental queries may be the first evidence of a physical change.
        let mut source_updates = session.subscribe_updates_with_replies("/headamp/")?;
        let receive_since = self.receive_since.clone();
        let preamp_tx = self.update_tx.clone();
        let preamp_changes = self.preamp_scope.changes.clone();
        let preamp_owners = self.preamp_scope.owners.clone();
        let listening = self.preamp_scope.heads.clone();
        let generation = self.connection_generation.clone();
        let names = self.mixer_name_changes.clone();
        let endpoint = addr.to_owned();
        let task = tokio::spawn(async move {
            let mut heads = super::preamp::observations::PhysicalReads::default();
            let mut baseline = *receive_since.lock().unwrap();
            let name_changed = |name| {
                if known_model
                    && generation.load(std::sync::atomic::Ordering::Acquire) == connection
                {
                    names.send_replace(openfader_core::mixer_name::Change {
                        endpoint: endpoint.clone(),
                        name,
                    });
                }
            };
            let refresh_routes = |strip| {
                let _ = preamp_tx.send(openfader_core::ParamUpdate {
                    received_at: std::time::Instant::now(),
                    strip,
                    param: "_routing_dirty".into(),
                    value: ParamValue::Bool(true),
                });
            };
            loop {
                let update = match source_updates.recv().await {
                    Ok(update) => update,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        heads = Default::default();
                        name_changed(None);
                        for revision in preamp_owners.iter() {
                            revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        }
                        preamp_changes.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        if return_routes {
                            refresh_routes(StripId(u16::MAX));
                        }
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
                let msg = update.message;
                if msg.addr.starts_with("/headamp/") {
                    let since = *receive_since.lock().unwrap();
                    if update.received_at < since {
                        continue;
                    }
                    if baseline != since {
                        heads = Default::default();
                        baseline = since;
                    }
                    let dirty = if known_model {
                        heads.invalidates(&msg, update.matched) && !update.expected_write
                    } else {
                        !update.matched
                    };
                    if !dirty {
                        continue;
                    }
                }
                // /xremote emits a single string on a peer rename. Only
                // unmatched events wake verification, never its own replies.
                if msg.addr == super::mixer_name::NAME {
                    if let [OscType::String(value)] = msg.args.as_slice() {
                        name_changed(Some(value.clone()));
                    }
                    continue;
                }
                if return_routes {
                    if let Some(strip) = super::return_routing::changed_strip(&msg.addr) {
                        refresh_routes(strip);
                        continue;
                    }
                }
                let strip = if msg.addr.starts_with("/headamp/") {
                    Some(u16::MAX)
                } else if !known_model && msg.addr.starts_with("/ch/") {
                    // XR18 selector changes already passed the ordered
                    // comparison, including late or duplicate replies.
                    let rest = &msg.addr[4..];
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
                let dirty = |strip, param: &str| {
                    let _ = preamp_tx.send(openfader_core::ParamUpdate {
                        received_at: update.received_at,
                        strip: StripId(strip),
                        param: param.into(),
                        value: ParamValue::Bool(true),
                    });
                };
                match strip {
                    Some(u16::MAX) => {
                        dirty(u16::MAX, "_preamp_dirty");
                        // The last request is read first. The channels on this
                        // input must not wait behind all the others.
                        let head = msg
                            .addr
                            .strip_prefix("/headamp/")
                            .and_then(|rest| rest.get(..2)?.parse::<i32>().ok());
                        for (ch, on) in listening.iter().enumerate().rev() {
                            let on = on.load(std::sync::atomic::Ordering::Acquire);
                            if head == Some(on + 1) {
                                dirty(ch as u16, "_preamp_dirty");
                            }
                        }
                    }
                    Some(ch) => dirty(ch, "_preamp_routes_dirty"),
                    None => {}
                }
            }
        });
        self.keep_task(task);
        let old_rta = self.rta.lock().unwrap().take();
        if let Some(old) = old_rta {
            let _ = old.target("", None, true).await;
        }
        // Same OSC session as the selector: XR18 meter provenance is session-bound.
        // The actor runs concurrently; no RTA round trip blocks hydration.
        if self.known_model() {
            let stream = std::sync::Arc::new(rta::RtaStream::start(
                session.clone(),
                connection,
                self.connection_generation.clone(),
                strings
                    .get(3)
                    .is_some_and(|f| models::combined_rta_write(f)),
                self.meters_rest.subscribe(),
            ));
            *self.rta.lock().unwrap() = Some(stream);
            self.start_settings(&super::desk_settings::RTA, session.clone(), connection);
        }
        self.refresh_bus_links(session.clone(), connection);
        self.refresh_link_policies(session.clone(), connection);
        self.refresh_pref(session.clone(), super::prefs::USB_INTERFACE.address);
        self.refresh_pref(session.clone(), super::prefs::SAFE_LEVELS.address);
        self.refresh_pref(session.clone(), super::prefs::AUTOSAVE.address);
        self.refresh_target_solo(session.clone());
        if self.known_model() {
            let _ = session.send(super::key_listen::ADDRESS, vec![]).await;
        }
        self.refresh_pref(session.clone(), super::prefs::CLOCK_RATE.address);
        self.refresh_pref(session.clone(), super::midi_setup::ADDRESS);
        self.refresh_mute_behavior(session.clone());
        self.start_output_routing(session.clone(), connection);
        self.start_output_geq(session.clone(), connection);
        self.start_automix_settings(session.clone(), connection);
        self.start_monitor_settings(session.clone(), connection);
        self.start_output_misc(session.clone(), connection);
        {
            let mut active = self.session.lock().await;
            *self.health_session.lock().unwrap() =
                (connection, std::sync::Arc::downgrade(&session));
            *active = Some(session);
        }
        *self.peer.lock().await = peer.to_string();
        self.connected
            .store(true, std::sync::atomic::Ordering::Release);
        if known_model {
            self.mixer_name_changes
                .send_replace(openfader_core::mixer_name::Change {
                    endpoint: addr.to_owned(),
                    name: None,
                });
        }
        Ok(traffic)
    }

    pub(super) async fn driver_disconnect(&self) -> anyhow::Result<()> {
        self.snapshot_ear.close();
        self.snapshot_log.end();
        *self.health_session.lock().unwrap() = Default::default();
        *self.exclusive_solo.lock().unwrap() = Default::default();
        *self.mute_group.lock().unwrap() = Default::default();
        *self.key_listen.lock().unwrap() = Default::default();
        *self.fx_insert.lock().unwrap() = Default::default();
        *self.usb_interface.lock().unwrap() = Default::default();
        *self.safe_levels.lock().unwrap() = Default::default();
        *self.autosave.lock().unwrap() = Default::default();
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
        *self.meter_banks.lock().unwrap() = Default::default();
        *self.fader_grid.write().unwrap() = None;
        self.firmware.write().unwrap().clear();
        *self.facts.write().unwrap() = Some(models::offline());
        *self.meter_latest.lock().unwrap() = None;
        *self.dyn_cache.lock().await = None;
        *self.automix_gain_cache.lock().await = None;
        Ok(())
    }

    pub(super) async fn driver_query_info(&self) -> anyhow::Result<MixerInfo> {
        let session = self.live_session().await?;
        let reply = session.query(addrs::INFO).await?;
        let peer = self.peer.lock().await.clone();
        Ok(Self::info_from_strings(osc::string_args(&reply), peer))
    }
}
