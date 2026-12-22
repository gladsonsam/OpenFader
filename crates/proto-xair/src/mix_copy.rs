//! XR18 contribution copies. Read individual leaves on the original session.
//! A bus pair shares a level write, but only its odd member has a pan leaf.
//! A stereo return is a single strip, unlike two linked input strips.
mod dispatch;
mod monitor_group;
pub use monitor_group::TargetMixReview;
mod presets;
mod protection;
use openfader_core::mix_copy::Source as MixSource;
use presets::Origin;
mod taps;
pub(crate) use taps::TapAdmission;

use super::*;
use dispatch::MonitorDispatch;
use openfader_core::{
    mix_copy::{
        Capabilities, Check, Contribution, CopyProgress, Endpoint, Plan, Progress, Readback, Row,
        Selection,
    },
    monitor_group::Member,
    strip_index_for_key, strip_key_for_index, StripKind,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::{sync::atomic::Ordering, time::Duration};

pub(super) const SEND_INTERVALS: f32 = 160.0; // firmware level(161)
pub(crate) const TAP_LABELS: [&str; 6] = [
    "Input",
    "Pre EQ",
    "Post EQ",
    "Pre fader",
    "Post fader",
    "Subgroup",
];

fn strip_id(key: &str) -> anyhow::Result<StripId> {
    let index = strip_index_for_key(&XAIR_TOPOLOGY, key)
        .filter(|&i| strip_key_for_index(&XAIR_TOPOLOGY, i).as_deref() == Some(key))
        .ok_or_else(|| anyhow::anyhow!("Unknown mix member {key}"))?;
    Ok(StripId(u16::try_from(index)?))
}

fn bus_slot(key: &str) -> anyhow::Result<u8> {
    let (_, root) = strip_root(strip_id(key)?.0)?;
    let slot = root
        .strip_prefix("/bus/")
        .ok_or_else(|| anyhow::anyhow!("Expected a monitor bus"))?;
    mix::aux_slot(slot.parse()?)
}

async fn read(session: &OscSession, address: String) -> anyhow::Result<OscType> {
    let msg = session
        .query_timeout(&address, Duration::from_millis(450))
        .await?;
    anyhow::ensure!(
        msg.addr == address && msg.args.len() == 1,
        "Invalid reply at {address}"
    );
    let [arg] = msg
        .args
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid reply at {address}"))?;
    Ok(arg)
}

async fn unit(session: &OscSession, address: String) -> anyhow::Result<f32> {
    match read(session, address.clone()).await? {
        OscType::Float(v) if (0.0..=1.0).contains(&v) => Ok(v),
        _ => anyhow::bail!("Invalid level or pan at {address}"),
    }
}

async fn switch(session: &OscSession, address: String) -> anyhow::Result<bool> {
    match read(session, address.clone()).await? {
        OscType::Int(v @ 0..=1) => Ok(v == 1),
        _ => anyhow::bail!("Invalid switch at {address}"),
    }
}

async fn name(session: &OscSession, root: &str) -> anyhow::Result<String> {
    match read(session, strip_config_name(root)).await? {
        OscType::String(name) => Ok(name),
        _ => anyhow::bail!("Invalid strip name at {root}"),
    }
}

fn db(v: f32) -> anyhow::Result<Option<f32>> {
    Ok((v != 0.0).then_some(mix::wire_to_send_db(v)?))
}

// Also watch previously checked rows while the remaining sends are copied.
// Query replies are handled by the independent reads, not this receiver.
struct MixWatch {
    updates: std::sync::Mutex<broadcast::Receiver<OscMessage>>,
    guarded: HashSet<String>,
    bus_links: HashMap<usize, bool>,
    target_source: Option<monitor_group::TargetSource>,
    target_fx: Option<fx_routes::MonitorRoute>,
    echoes: HashMap<String, f32>,
    expected_ints: HashMap<String, i32>,
    protection: Option<protection::MuteWatch>,
}

impl MixWatch {
    fn new<'a>(
        session: &OscSession,
        source: Option<&'a Endpoint>,
        destination: &'a Endpoint,
        keys: impl Iterator<Item = &'a String>,
        guard_fader_policy: bool,
    ) -> anyhow::Result<Self> {
        let updates = std::sync::Mutex::new(session.subscribe_updates());
        let mut guarded = HashSet::new();
        if guard_fader_policy {
            guarded.insert("/config/linkcfg".to_owned());
            guarded.insert("/config/linkcfg/fdrmute".to_owned());
        }
        let mut expected_ints = HashMap::new();
        if destination.muted.is_some() {
            for (index, key) in destination.members.iter().enumerate() {
                let (_, root) = strip_root(strip_id(key)?.0)?;
                // Telemetry renews the raw mute mask for every bus. Accept
                // only an exact typed repeat of the reviewed membership.
                let mask = destination.identity[index]["mute_mask"]
                    .as_i64()
                    .and_then(|v| i32::try_from(v).ok())
                    .filter(|v| (0..=groups::GROUP_MASK).contains(v))
                    .ok_or_else(|| anyhow::anyhow!("Destination membership unavailable"))?;
                guarded.insert(format!("{root}/grp"));
                guarded.insert(groups::grp_mute(&root));
                expected_ints.insert(groups::grp_mute(&root), mask);
            }
        }
        let mut bus_links = HashMap::new();
        for mix in source.into_iter().chain([destination]) {
            if mix.key != "main" {
                let pair = usize::from((bus_slot(&mix.key)? - 1) / 2);
                bus_links.insert(pair, mix.members.len() > 1);
            }
        }
        let endpoints = source
            .into_iter()
            .flat_map(|endpoint| &endpoint.members)
            .chain(&destination.members);
        for key in endpoints.clone().chain(keys) {
            let (_, root) = strip_root(strip_id(key)?.0)?;
            for leaf in [
                "config",
                "config/name",
                "config/insrc",
                "config/rtnsrc",
                "preamp",
                "preamp/rtnsw",
                "mix",
                "mix/on",
                "mix/fader",
                "mix/lr",
                "mix/pan",
            ] {
                guarded.insert(format!("{root}/{leaf}"));
            }
            for bus in endpoints.clone().filter(|b| b.as_str() != "main") {
                let send = format!("{root}/mix/{:02}", bus_slot(bus)?);
                for leaf in ["", "/level", "/tap", "/grpon", "/pan"] {
                    guarded.insert(format!("{send}{leaf}"));
                }
            }
        }
        Ok(Self {
            updates,
            guarded,
            bus_links,
            target_source: None,
            target_fx: None,
            echoes: HashMap::new(),
            expected_ints,
            protection: None,
        })
    }

    fn check(&self) -> anyhow::Result<()> {
        self.drain(None)
    }

    // A held target can await the first update. Apply exactly the same
    // conflict checks to it as to every other frame still in this receiver.
    fn drain(&self, mut first: Option<OscMessage>) -> anyhow::Result<()> {
        if let Some(fx) = &self.target_fx {
            fx.check()?;
        }
        if let Some(protection) = &self.protection {
            protection.check()?;
        }
        let mut updates = self.updates.lock().unwrap();
        loop {
            let msg = match first.take().map_or_else(|| updates.try_recv(), Ok) {
                Ok(msg) => msg,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Mix update stream interrupted"),
            };
            if self
                .protection
                .as_ref()
                .is_some_and(|guard| guard.is_mute_echo(&msg))
            {
                continue;
            }
            if let (Some(expected), [OscType::Int(value)]) =
                (self.expected_ints.get(&msg.addr), msg.args.as_slice())
            {
                if expected == value {
                    continue;
                }
            }
            if let (Some(expected), [OscType::Float(value)]) =
                (self.echoes.get(&msg.addr), msg.args.as_slice())
            {
                if (expected - value).abs() < 1e-6 {
                    continue;
                }
            }
            // Keepalive renews every bus link and link policy with raw
            // queries. Their replies also reach this stream. Only accept
            // unchanged switches for the mixes covered by this capture.
            if self.target_refresh(&msg) {
                continue;
            }
            if let Some((pair, linked)) = assignments::parse_bus_link(&msg) {
                if self.bus_links.get(&pair).is_none_or(|v| *v == linked) {
                    continue;
                }
            }
            if msg.addr == "/config/linkcfg/fdrmute"
                && matches!(msg.args.as_slice(), [OscType::Int(1)])
            {
                continue;
            }
            anyhow::ensure!(
                !self.guarded.contains(&msg.addr)
                    && !msg.addr.starts_with("/config/chlink")
                    && !msg.addr.starts_with("/config/buslink"),
                "Another mixer edit interrupted the operation"
            );
        }
    }
}

async fn bus_members(session: &OscSession, key: &str) -> anyhow::Result<Vec<String>> {
    let slot = bus_slot(key)?;
    let left = (slot - 1) / 2 * 2 + 1;
    let address = format!("/config/buslink/{left}-{}", left + 1);
    if switch(session, address).await? {
        Ok(vec![
            format!("bus/{left:02}"),
            format!("bus/{:02}", left + 1),
        ])
    } else {
        Ok(vec![key.to_owned()])
    }
}

async fn endpoint(session: &OscSession, key: &str) -> anyhow::Result<Endpoint> {
    read_endpoint(session, key, false).await
}

async fn copy_destination(session: &OscSession, key: &str) -> anyhow::Result<Endpoint> {
    read_endpoint(session, key, true).await
}

async fn read_endpoint(session: &OscSession, key: &str, protect: bool) -> anyhow::Result<Endpoint> {
    let members = if key == "main" {
        vec![key.to_owned()]
    } else {
        bus_members(session, key).await?
    };
    let mut identity = Vec::new();
    let mut muted = None;
    for member in &members {
        let (_, root) = strip_root(strip_id(member)?.0)?;
        let (name, on, fader) = tokio::try_join!(
            name(session, &root),
            switch(session, strip_mix_on(&root)),
            unit(session, strip_mix_fader(&root))
        )?;
        if protect {
            anyhow::ensure!(
                muted.is_none_or(|previous| previous == !on),
                "Mute both linked buses before copying"
            );
            muted = Some(!on);
            let (mask, hard) = protection::group_guard(session, &root).await?;
            identity.push(json!({"name":name,"fader":fader,"mute_mask":mask,"hard":hard}));
        } else {
            identity.push(json!([name, on, fader]));
        }
    }
    if protect && members.len() > 1 {
        let linked = switch(session, "/config/linkcfg/fdrmute".into()).await?;
        anyhow::ensure!(
            linked || muted == Some(true),
            "Mute both linked buses before copying"
        );
        identity.push(json!(linked));
    }
    Ok(Endpoint {
        muted,
        key: key.to_owned(),
        stereo: key == "main" || members.len() == 2,
        members,
        identity: json!(identity),
    })
}

async fn monitor(
    session: &OscSession,
    root: &str,
    endpoint: &Endpoint,
) -> anyhow::Result<(Contribution, u16)> {
    let mut members = endpoint.members.iter();
    let first = bus_slot(
        members
            .next()
            .ok_or_else(|| anyhow::anyhow!("Missing monitor bus"))?,
    )?;
    let sample = |slot: u8| async move {
        let (level, subgroup, tap) = tokio::try_join!(
            unit(session, format!("{root}/mix/{slot:02}/level")),
            switch(session, mix::send_grpon(root, slot)?),
            read(session, mix::send_tap(root, slot)?)
        )?;
        let OscType::Int(tap @ mix::TAP_MIN..=mix::TAP_MAX) = tap else {
            anyhow::bail!("Invalid tap on monitor {slot}");
        };
        anyhow::ensure!(
            (level * SEND_INTERVALS - (level * SEND_INTERVALS).round()).abs() < 0.0001,
            "Unknown send level step on monitor {slot}"
        );
        Ok::<_, anyhow::Error>((level, subgroup, tap))
    };
    let (level, group, tap) = sample(first).await?;
    for member in members {
        anyhow::ensure!(
            sample(bus_slot(member)?).await? == (level, group, tap),
            "Coupled monitor levels, taps or assignments disagree at {root}"
        );
    }
    let pan = if endpoint.stereo {
        Some(mix::wire_to_pan(
            unit(session, mix::send_pan(root, first)?).await?,
        )?)
    } else {
        None
    };
    Ok((
        Contribution {
            level_db: db(level)?,
            normalized: level,
            pan,
            tap: Some(TAP_LABELS[tap as usize].to_owned()),
            subgroup: Some(group),
        },
        u16::try_from(tap)?,
    ))
}

// Firmware 1.20 couples send levels even with Fader/Mute linking off.
// LR faders follow that policy. Never choose one side's gain
// for the other or implicitly include a strip outside the selection.
fn reconcile_levels(rows: &mut [Row], enabled: bool) -> anyhow::Result<()> {
    fn skip(row: &mut Row, reason: &'static str) {
        row.level_members.clear();
        row.after = row.before.clone();
        row.quantized = false;
        if row.omissions.is_empty() {
            row.omissions.push(reason);
        }
    }

    for i in 0..rows.len() {
        let a = &rows[i];
        let Some(peer) = a.level_members.iter().find(|key| *key != &a.key) else {
            continue;
        };
        let Some(j) = rows.iter().position(|row| &row.key == peer) else {
            skip(&mut rows[i], "Select both linked inputs");
            continue;
        };
        let b = &rows[j];
        anyhow::ensure!(
            a.level_members == b.level_members,
            "Input pairing changed while reading"
        );
        if j < i {
            continue;
        }
        let reason = if !enabled {
            "Fader/Mute link is off"
        } else if !a.omissions.is_empty() || !b.omissions.is_empty() {
            "Linked partner unavailable"
        } else if a.source.normalized != b.source.normalized
            || a.before.normalized != b.before.normalized
            || a.after.normalized != b.after.normalized
        {
            "Linked input levels differ"
        } else {
            continue;
        };
        skip(&mut rows[i], reason);
        skip(&mut rows[j], reason);
    }
    Ok(())
}

impl XAirDriver {
    pub fn mix_copy_capabilities(&self) -> Option<Capabilities> {
        if !self.connected.load(Ordering::Acquire) || !self.known_model() {
            return None;
        }
        let mut caps = Capabilities {
            sources: vec![],
            destinations: vec![],
            strips: vec![],
            min_db: mix::SEND_MIN_DB,
            max_db: mix::SEND_MAX_DB,
            off_db: mix::wire_to_send_db(0.0).ok()?,
            destination_mute: true,
            preset_layout: Some(presets::LAYOUT),
            pan_range: Some([mix::PAN_MIN, mix::PAN_MAX]),
        };
        for family in XAIR_TOPOLOGY {
            for index in family.first..family.end() {
                let key = strip_key_for_index(&XAIR_TOPOLOGY, index)?;
                match family.kind {
                    StripKind::Main => caps.sources.push(key),
                    StripKind::Bus => {
                        caps.sources.push(key.clone());
                        caps.destinations.push(key);
                    }
                    StripKind::In | StripKind::Ret => caps.strips.push(key),
                    _ => {}
                }
            }
        }
        Some(caps)
    }

    // Matched selector reads can reveal a repatch and its reversal without
    // producing any unsolicited push. Keep the observed revision private
    // alongside the exact selector values in every reviewed contribution.
    fn monitor_route_revision(&self, strip: StripId) -> u64 {
        match self.preamp_scope.routes.get(usize::from(strip.0)) {
            Some(revision) => revision.load(Ordering::Acquire),
            None => self.return_reviews.lock().unwrap().selector_revision(strip),
        }
    }

    // Re-reading the plan checks the original revisions. Also pin all selected
    // members throughout execution, including previously verified rows, so
    // the next write cannot slip through after another owner took a send.
    fn monitor_guard<'a>(
        &'a self,
        keys: &[String],
        check: Check<'a>,
    ) -> anyhow::Result<impl Fn() -> anyhow::Result<()> + Send + Sync + 'a> {
        let pins = keys
            .iter()
            .map(|key| {
                let strip = strip_id(key)?;
                Ok((strip, self.monitor_route_revision(strip)))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(move || {
            check()?;
            anyhow::ensure!(
                pins.iter()
                    .all(|&(strip, rev)| self.monitor_route_revision(strip) == rev),
                "Monitor input changed. Review again."
            );
            Ok(())
        })
    }

    async fn monitor_member(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<(Member, u16)> {
        let (member, tap, _) = self.monitor_sample(session, destination, key).await?;
        Ok((member, tap))
    }

    async fn monitor_sample(
        &self,
        session: &OscSession,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<(Member, u16, String)> {
        let strip = strip_id(key)?;
        let (kind, root) = strip_root(strip.0)?;
        let revision = self.monitor_route_revision(strip);
        let (route, linked, logical) = match kind {
            StripKind::In => {
                let (r, linked) =
                    tokio::try_join!(self.input_route(strip), self.read_stereo_link(strip))?;
                (
                    json!([r.analog, r.usb, r.bank]),
                    linked,
                    r.active_label(self.model_facts()),
                )
            }
            StripKind::Ret => {
                let r = self.return_route(strip).await?;
                let active = if r.bank == 0 {
                    "Local".to_owned()
                } else {
                    format!("USB pair {}", r.usb_pair + 1)
                };
                (json!([r.usb_pair, r.bank]), false, active)
            }
            _ => anyhow::bail!("Unsupported contribution {key}"),
        };
        let (name, on, (before, tap)) = tokio::try_join!(
            name(session, &root),
            switch(session, strip_mix_on(&root)),
            monitor(session, &root, destination)
        )?;
        let mut level_members = Vec::new();
        if linked {
            let (pair, _) = assignments::channel_link_address(strip)?;
            for index in [pair * 2, pair * 2 + 1] {
                level_members.push(
                    strip_key_for_index(&XAIR_TOPOLOGY, index)
                        .ok_or_else(|| anyhow::anyhow!("Missing stereo input"))?,
                );
            }
        }
        Ok((
            Member {
                level_members,
                key: key.to_owned(),
                name,
                muted: !on,
                before,
                identity: json!([route, linked, revision]),
            },
            tap,
            logical,
        ))
    }

    async fn copy_row(
        &self,
        session: &OscSession,
        source: &Endpoint,
        destination: &Endpoint,
        key: &str,
    ) -> anyhow::Result<Row> {
        let (member, _) = self.monitor_member(session, destination, key).await?;
        let (_, root) = strip_root(strip_id(key)?.0)?;
        let before = member.before;
        let (from, assigned) = if source.key == "main" {
            let (level, pan, assigned) = tokio::try_join!(
                unit(session, strip_mix_fader(&root)),
                unit(session, format!("{root}/mix/pan")),
                switch(session, mix::mix_lr(&root))
            )?;
            (
                Contribution {
                    level_db: db(level)?,
                    normalized: level,
                    pan: Some(mix::wire_to_pan(pan)?),
                    tap: None,
                    subgroup: None,
                },
                assigned,
            )
        } else {
            (monitor(session, &root, source).await?.0, true)
        };
        let mut after = before.clone();
        let mut omissions = vec![];
        let subgroup = Some(TAP_LABELS[mix::TAP_MAX as usize]);
        if !assigned {
            omissions.push("Not assigned to LR");
        }
        if from.tap.as_deref() == subgroup {
            omissions.push("Source uses subgroup mode");
        }
        if before.tap.as_deref() == subgroup {
            omissions.push("Destination uses subgroup mode");
        }
        let mut quantized = false;
        if omissions.is_empty() {
            // The fine LR fader and the bus send share the same law, but
            // differ in resolution. Never silently turn a finite signal off.
            let wire = (from.normalized * SEND_INTERVALS).round() / SEND_INTERVALS;
            if wire == 0.0 && from.normalized != 0.0 {
                omissions.push("Below the first audible send step");
            } else {
                after.normalized = wire;
                after.level_db = db(wire)?;
                quantized = wire != from.normalized;
                if source.stereo && destination.stereo {
                    after.pan = from.pan;
                }
            }
        }
        Ok(Row {
            key: member.key,
            level_members: member.level_members,
            name: member.name,
            muted: member.muted,
            source: from,
            before,
            after,
            quantized,
            omissions,
            route: None,
            identity: json!([member.identity, assigned]),
        })
    }

    async fn copy_rows(
        &self,
        session: &OscSession,
        origin: Origin<'_>,
        destination: &Endpoint,
        keys: &[String],
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Vec<Row>> {
        let source = match origin {
            Origin::Live(mix) => mix,
            Origin::Capture | Origin::Saved(_) => {
                let saved = if let Origin::Saved(preset) = origin {
                    Some(preset)
                } else {
                    None
                };
                return self
                    .preset_rows(session, saved, destination, keys, generation, check)
                    .await;
            }
        };
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            self.copy_ready(generation, check)?;
            rows.push(self.copy_row(session, source, destination, key).await?);
        }
        if rows.iter().any(|row| !row.level_members.is_empty()) {
            let linked =
                source.key != "main" || switch(session, "/config/linkcfg/fdrmute".into()).await?;
            reconcile_levels(&mut rows, linked)?;
        }
        // This is informational. It does not prevent a level copy.
        if source.stereo != destination.stereo {
            for row in rows.iter_mut().filter(|row| row.omissions.is_empty()) {
                row.omissions.push("Pan requires two stereo mixes");
            }
        }
        self.copy_ready(generation, check)?;
        Ok(rows)
    }

    fn copy_ready(&self, generation: u64, check: Check<'_>) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.known_model()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.bus_link_pending.load(Ordering::Acquire) == 0,
            "Mixer session or bus links changed"
        );
        check()
    }

    async fn copy_capture(
        &self,
        session: &OscSession,
        selection: &Selection,
        generation: u64,
        check: Check<'_>,
    ) -> anyhow::Result<Plan> {
        self.copy_ready(generation, check)?;
        let caps = self
            .mix_copy_capabilities()
            .ok_or_else(|| anyhow::anyhow!("Mix copy unavailable"))?;
        let mut unique = std::collections::HashSet::new();
        anyhow::ensure!(
            caps.destinations.contains(&selection.destination)
                && !selection.strips.is_empty()
                && selection.strips.len() <= caps.strips.len()
                && selection
                    .strips
                    .iter()
                    .all(|k| caps.strips.contains(k) && unique.insert(k)),
            "Invalid mix selection"
        );
        let source = match &selection.source {
            MixSource::Live(key) => {
                anyhow::ensure!(caps.sources.contains(key), "Invalid mix source");
                Some(endpoint(session, key).await?)
            }
            MixSource::Capture | MixSource::Saved(_) => {
                anyhow::ensure!(selection.strips == caps.strips, "Incomplete monitor preset");
                if let MixSource::Saved(saved) = &selection.source {
                    saved.validate(&caps)?;
                }
                None
            }
        };
        let destination = if matches!(selection.source, MixSource::Capture) {
            endpoint(session, &selection.destination).await?
        } else {
            copy_destination(session, &selection.destination).await?
        };
        anyhow::ensure!(
            source.as_ref().is_none_or(|mix| {
                !destination
                    .members
                    .iter()
                    .any(|key| mix.members.contains(key))
            }),
            "Choose different mixes"
        );
        let rows = self
            .copy_rows(
                session,
                Origin::new(&selection.source, source.as_ref())?,
                &destination,
                &selection.strips,
                generation,
                check,
            )
            .await?;
        Ok(Plan {
            source,
            destination,
            rows,
            generation,
        })
    }

    pub async fn mix_copy_preview(
        &self,
        selection: &Selection,
        check: Check<'_>,
    ) -> anyhow::Result<Plan> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let plan = self
            .copy_capture(&session, selection, generation, check)
            .await?;
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == plan,
            "Mix changed while reading. Preview again."
        );
        Ok(plan)
    }

    pub async fn mix_copy_apply(
        &self,
        selection: &Selection,
        plan: &Plan,
        mute_destination: bool,
        check: Check<'_>,
        outcome: &mut CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(selection.source, MixSource::Capture)
                && plan.rows.iter().any(|r| r.writes() > 0)
                && plan.destination.muted == Some(!mute_destination),
            "Review the destination mute before copying"
        );
        let session = self.session().await?.as_ref().unwrap().clone();
        let generation = plan.generation;
        let guard = self.monitor_guard(&selection.strips, check)?;
        let check: Check<'_> = &guard;
        let source = plan.source.as_ref();
        let origin = Origin::new(&selection.source, source)?;
        let mut watch = MixWatch::new(
            &session,
            source,
            &plan.destination,
            plan.rows.iter().map(|row| &row.key),
            mute_destination && plan.destination.members.len() > 1
                || source.is_some_and(|mix| mix.key == "main")
                    && plan.rows.iter().any(|row| !row.level_members.is_empty()),
        )?;
        // Complete preflight before the first write. A client cannot supply
        // arbitrary target levels, even via a malformed or incomplete plan.
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == *plan,
            "Mix changed since preview. Preview again."
        );
        let leader = &plan.destination.members[0];
        let dispatch = MonitorDispatch::new(self, &session, &plan.destination, generation, check)?;
        dispatch.check_pairing().await?;
        for row in plan.rows.iter().filter(|row| row.changes() > 0) {
            dispatch
                .with_inputs(&row.level_members)?
                .preflight(&row.key)?;
        }
        watch.check()?;
        let mut expected = plan.clone();
        expected.destination.muted = Some(true);
        dispatch
            .protect(source, &expected.destination, &mut watch, outcome)
            .await?;
        let progress = &mut outcome.sends;
        for row in plan.rows.iter().filter(|r| r.level_scope()[0] == r.key) {
            let keys = row.level_scope();
            let mut group = keys
                .iter()
                .map(|key| {
                    plan.rows
                        .iter()
                        .find(|r| &r.key == key)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("Missing linked input {key}"))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let dispatch = dispatch.with_inputs(&row.level_members)?;
            // Pan both inputs before raising their shared level. When
            // attenuating, lower the shared level before either pan.
            let mut edits = Vec::new();
            let level_changed = row.before.level_db != row.after.level_db;
            let raising = row.after.normalized > row.before.normalized;
            if level_changed && !raising {
                edits.push((0, "level"));
            }
            for (index, input) in group.iter().enumerate() {
                if input.before.pan != input.after.pan {
                    edits.push((index, "pan"));
                }
            }
            if level_changed && raising {
                edits.push((0, "level"));
            }
            for (index, leaf) in edits {
                let row = &group[index];
                // Hold the same lanes as link and route writes only around
                // this field. Re-read after acquiring, even on a second field.
                let _dispatch = self.bus_dispatch.write().await;
                let _preamp = self.preamp_write.lock().await;
                self.copy_ready(generation, check)?;
                if let Some(live) = source {
                    anyhow::ensure!(
                        endpoint(&session, &live.key).await? == *live,
                        "Source mix or master changed"
                    );
                }
                let destination = &expected.destination;
                dispatch.check_pairing().await?;
                anyhow::ensure!(
                    self.copy_rows(&session, origin, destination, keys, generation, check)
                        .await?
                        == group,
                    "Contribution changed on {}",
                    row.key
                );
                // Do not let two previously independent buses become the
                // same mix between the level capture and dispatch.
                anyhow::ensure!(
                    match source {
                        Some(live) if live.key != "main" =>
                            bus_members(&session, &live.key).await? == live.members,
                        _ => true,
                    } && copy_destination(&session, &destination.key).await? == *destination,
                    "Mix pairing, destination mute or master changed before dispatch"
                );
                let wire = if leaf == "level" {
                    row.after.normalized
                } else {
                    let pan = row
                        .after
                        .pan
                        .ok_or_else(|| anyhow::anyhow!("Missing stereo pan"))?;
                    if source.is_none() {
                        presets::pan_wire(pan)?
                    } else {
                        mix::pan_to_wire(pan)?
                    }
                };

                // The row checks can wait behind other reads. Sample each local
                // master again immediately before the socket admission check.
                watch.confirm_muted(&session).await?;
                dispatch
                    .send(&row.key, leaf, wire, &mut watch, progress)
                    .await?;
                let prior = group.clone();
                if leaf == "level" {
                    for input in &mut group {
                        input.before.level_db = input.after.level_db;
                        input.before.normalized = input.after.normalized;
                    }
                } else {
                    group[index].before.pan = group[index].after.pan;
                }
                // A single delayed old echo can satisfy a query. Require two
                // complete desired samples without ever retrying the write.
                let mut old_seen = false;
                let mut matched = false;
                let (observed, started) = loop {
                    self.copy_ready(generation, check)?;
                    let started = std::time::Instant::now();
                    let actual = self
                        .copy_rows(&session, origin, destination, keys, generation, check)
                        .await?;
                    if actual == group {
                        if matched {
                            break (actual, started);
                        }
                        matched = true;
                    } else if !old_seen && actual == prior {
                        old_seen = true;
                        matched = false;
                    } else {
                        anyhow::bail!("Unexpected readback on {}. Check the mixer.", keys[index]);
                    }
                };
                for (i, input) in observed.iter().enumerate() {
                    for member in &destination.members {
                        if leaf == "pan" && (i != index || member != leader) {
                            continue;
                        }
                        progress.readbacks.push(Readback {
                            key: input.key.clone(),
                            field: format!("send{}_{leaf}", bus_slot(member)?),
                            started,
                            value: if leaf == "level" {
                                mix::wire_to_send_db(input.before.normalized)?
                            } else {
                                input
                                    .before
                                    .pan
                                    .ok_or_else(|| anyhow::anyhow!("Pan readback missing"))?
                            },
                        });
                    }
                }
                progress.confirmed += 1;
                progress.pending = None;
                watch.check()?;
            }
        }
        // Include skipped and unchanged rows, the source mix and its routing,
        // masters and coupling. A mismatch never triggers a corrective write.
        for row in &mut expected.rows {
            if row.before.level_db != row.after.level_db {
                row.before.normalized = row.after.normalized;
                row.before.level_db = row.after.level_db;
            }
            row.before.pan = row.after.pan;
        }
        anyhow::ensure!(
            self.copy_capture(&session, selection, generation, check)
                .await?
                == expected,
            "Mix changed during final verification. Check the mixer."
        );
        let started = std::time::Instant::now();
        watch.confirm_muted(&session).await?;
        self.copy_ready(generation, check)?;
        outcome.mute_observed = Some(started);
        outcome.destination_muted = Some(true);
        Ok(())
    }
}
