//! Watches the reviewed mix for edits made elsewhere during an operation.
use super::*;

// Also watch previously checked rows while the remaining sends are copied.
// Query replies are handled by the independent reads, not this receiver.
pub(super) struct MixWatch {
    pub(super) updates: std::sync::Mutex<broadcast::Receiver<OscMessage>>,
    pub(super) guarded: HashSet<String>,
    pub(super) bus_links: HashMap<usize, bool>,
    pub(super) target_source: Option<monitor_group::TargetSource>,
    pub(super) target_fx: Option<fx_routes::MonitorRoute>,
    pub(super) echoes: HashMap<String, f32>,
    pub(super) expected_ints: HashMap<String, i32>,
    pub(super) protection: Option<protection::MuteWatch>,
}

impl MixWatch {
    pub(super) fn new<'a>(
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

    pub(super) fn check(&self) -> anyhow::Result<()> {
        self.drain(None)
    }

    // A held target can await the first update. Apply exactly the same
    // conflict checks to it as to every other frame still in this receiver.
    pub(super) fn drain(&self, mut first: Option<OscMessage>) -> anyhow::Result<()> {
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
