//! The bus pair and the EQ link preference are independent settings.
//! A disabled preference makes a linked bus a single-output EQ edit.
use super::*;

const FRESH: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Output(u8);

impl Output {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        (1..=6).chain([0]).map(Self)
    }
    pub(super) fn find(key: &str) -> anyhow::Result<Self> {
        Self::all()
            .find(|o| o.key() == key)
            .ok_or_else(|| anyhow::anyhow!("Unknown output EQ target"))
    }
    pub(super) fn split(addr: &str) -> Option<(Self, &str)> {
        if let Some(leaf) = addr.strip_prefix("/lr/") {
            return Some((Self(0), leaf));
        }
        let (bus, leaf) = addr.strip_prefix("/bus/")?.split_once('/')?;
        match bus.as_bytes() {
            [n @ b'1'..=b'6'] => Some((Self(*n - b'0'), leaf)),
            _ => None,
        }
    }
    pub(super) fn key(self) -> String {
        if self.0 == 0 {
            "main".into()
        } else {
            format!("bus/{:02}", self.0)
        }
    }
    pub(super) fn label(self) -> String {
        if self.0 == 0 {
            "Main LR".into()
        } else {
            format!("Bus {}", self.0)
        }
    }
    pub(super) fn root(self) -> String {
        if self.0 == 0 {
            "/lr".into()
        } else {
            format!("/bus/{}", self.0)
        }
    }
    fn pair(self) -> Option<usize> {
        self.0.checked_sub(1).map(|n| usize::from(n / 2))
    }
    fn peer(self) -> Self {
        Self(((self.0 - 1) ^ 1) + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) target: Output,
    link: Option<(u64, bool)>,
    policy: Option<(u64, bool)>,
}

impl Scope {
    pub(super) fn peer(self) -> Option<Output> {
        self.policy
            .is_some_and(|(_, shared)| shared)
            .then(|| self.target.peer())
    }
    pub(super) fn members(self) -> impl Iterator<Item = Output> {
        std::iter::once(self.target).chain(self.peer())
    }
    pub(super) fn check(self, msg: &OscMessage) -> anyhow::Result<()> {
        let Some(pair) = self.target.pair() else {
            return Ok(());
        };
        if msg.addr.starts_with("/config/buslink") {
            let (_, linked) = self.link.unwrap();
            let matches = if msg.addr == "/config/buslink" {
                msg.args.len() == 3
                    && msg.args.iter().all(|x| matches!(x, OscType::Int(0..=1)))
                    && msg.args[pair] == OscType::Int(i32::from(linked))
            } else {
                assignments::parse_bus_link(msg)
                    .is_some_and(|(p, state)| p != pair || state == linked)
            };
            anyhow::ensure!(matches, "Output EQ link changed");
        }
        if let Some((_, shared)) = self
            .policy
            .filter(|_| msg.addr.starts_with("/config/linkcfg"))
        {
            let states = link_policy::parse(msg)
                .ok_or_else(|| anyhow::anyhow!("Invalid EQ link preference"))?;
            for (i, state) in states {
                anyhow::ensure!(
                    link_policy::IDS[i] != "eq" || state == shared,
                    "EQ link preference changed"
                );
            }
        }
        Ok(())
    }
    // Keep the wire check separate from subscription freshness and the
    // provider's cached revision. Neither alone proves the current scope.
    pub(super) async fn verify(self, session: &OscSession) -> anyhow::Result<()> {
        let Some(pair) = self.target.pair() else {
            return Ok(());
        };
        let first = pair * 2 + 1;
        let addr = format!("/config/buslink/{first}-{}", first + 1);
        let link = session.query_timeout(&addr, TIMEOUT);
        if self.policy.is_some() {
            let (link, policy) =
                tokio::try_join!(link, session.query_timeout("/config/linkcfg/eq", TIMEOUT))?;
            self.check(&link)?;
            self.check(&policy)?;
        } else {
            self.check(&link.await?)?;
        }
        Ok(())
    }
}

impl XAirDriver {
    pub(super) fn geq_scope(&self, target: Output) -> Option<Scope> {
        let mut scope = Scope {
            target,
            link: None,
            policy: None,
        };
        let Some(pair) = target.pair() else {
            return Some(scope);
        };
        let (version, observed) = self.bus_link_observations.lock().unwrap()[pair];
        let (at, linked) = observed?;
        if at.elapsed() > FRESH || self.bus_link_pending.load(Ordering::Acquire) & (1 << pair) != 0
        {
            return None;
        }
        scope.link = Some((version, linked));
        if linked {
            let index = link_policy::IDS.iter().position(|id| *id == "eq")?;
            let (version, observed) = self.link_policy_cache.lock().unwrap()[index];
            let (at, shared) = observed?;
            if at.elapsed() > FRESH
                || self.link_policy_pending.load(Ordering::Acquire) & (1 << index) != 0
            {
                return None;
            }
            scope.policy = Some((version, shared));
        }
        Some(scope)
    }

    pub(in crate::output_geq) fn check_geq_scope(
        &self,
        generation: u64,
        scope: Scope,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.has_xr18_profile()
                && self.connected.load(Ordering::Acquire)
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.geq_scope(scope.target) == Some(scope),
            "Output EQ session or link changed"
        );
        Ok(())
    }

    pub(crate) fn geq_members(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<Option<Vec<StripId>>> {
        if param != "eq_mode"
            && !(param.starts_with("geq") && (1..FIELDS).any(|i| field_id(i) == param))
        {
            return Ok(None);
        }
        anyhow::ensure!(self.has_xr18_profile(), "Output EQ unavailable");
        let topology = self.topology();
        let key = openfader_core::strip_key_for_index(&topology, usize::from(strip.0))
            .ok_or_else(|| anyhow::anyhow!("Unknown output EQ strip"))?;
        let output = Output::find(&key)?;
        let scope = self
            .geq_scope(output)
            .ok_or_else(|| anyhow::anyhow!("Output EQ link unavailable"))?;
        let mut members = vec![strip];
        if let Some(peer) = scope.peer() {
            let peer = openfader_core::strip_index_for_key(&topology, &peer.key())
                .ok_or_else(|| anyhow::anyhow!("Output EQ peer unavailable"))?;
            members.push(StripId(u16::try_from(peer)?));
        }
        Ok(Some(members))
    }
}
