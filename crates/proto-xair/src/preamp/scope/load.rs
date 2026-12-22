//! First read of every channel's source and preamp after connecting.
use super::*;
use crate::preamp::stage;

type Values = Vec<(u16, &'static str, ParamValue)>;

/// Stored selectors of one channel, from its two container replies.
fn route(config: &OscMessage, preamp: &OscMessage) -> anyhow::Result<InputRoute> {
    match (config.args.as_slice(), preamp.args.as_slice()) {
        (
            [OscType::String(_), OscType::Int(_), OscType::Int(analog @ 0..=18), OscType::Int(usb @ 0..=17)],
            [OscType::Float(_), OscType::Int(bank @ 0..=1), ..],
        ) => Ok(InputRoute {
            analog: *analog,
            usb: *usb,
            bank: *bank,
        }),
        _ => anyhow::bail!("xair: malformed input selectors"),
    }
}

impl XAirDriver {
    /// The same values as one read per channel and control. The routes are
    /// read before and after the preamps, so no value can belong to another
    /// source, and a change in between discards all of them.
    pub(crate) async fn load_preamps(&self) -> anyhow::Result<Values> {
        const TIMEOUT: Duration = openfader_transport::session::DEFAULT_QUERY_TIMEOUT;
        let started = Instant::now();
        let generation = self.connection_generation.load(Ordering::Acquire);
        let revision = self.preamp_scope.changes.load(Ordering::Acquire);
        let owners = self.preamp_scope.owners();
        let session = self.session().await?.as_ref().unwrap().clone();
        let paths: Vec<_> = (1..=addrs::INPUT_CHANNELS)
            .flat_map(|ch| ["config", "preamp"].map(|part| format!("/ch/{ch:02}/{part}")))
            .collect();
        let routes = |replies: &[(Instant, OscMessage)]| {
            replies
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[config, preamp]| route(&config.1, &preamp.1))
                .collect::<anyhow::Result<Vec<_>>>()
        };
        let (before, (linked_at, links), policy) = tokio::try_join!(
            session.query_all(&paths, TIMEOUT),
            session.query_received_timeout(assignments::CHANNEL_LINKS, TIMEOUT),
            session.query("/config/linkcfg/preamp"),
        )?;
        let links = assignments::channel_links(&links)
            .ok_or_else(|| anyhow::anyhow!("xair: invalid input links"))?;
        assignments::admit_input_links(
            &self.link_cache,
            &self.link_writes,
            started,
            linked_at,
            links.into_iter().enumerate(),
            || generation == self.connection_generation.load(Ordering::Acquire),
        )?;
        let bank = Bank {
            started,
            model: self.model_facts(),
            generation,
            revision,
            owners,
            routes: routes(&before)?,
            links,
            preamp_link: input::source_selector(&policy, 1)? == 1,
        };

        // Every mic or aux input in use, plus the partners of linked pairs.
        let scopes: Vec<_> = (0..addrs::INPUT_CHANNELS)
            .map(|ch| bank.scope(StripId(ch)).ok())
            .collect();
        let mut wanted = std::collections::BTreeMap::new();
        for scope in scopes.iter().flatten() {
            let target = scope.source.preamp(scope.model)?;
            for &head in std::iter::once(&target.headamp).chain(&scope.heads) {
                wanted.insert(headamp::headamp_gain(head), ("gain", target));
            }
            if target.phantom {
                wanted.insert(headamp::headamp_phantom(target.headamp), ("phantom", target));
            }
        }
        let addresses: Vec<_> = wanted.keys().cloned().collect();
        let replies = session.query_all(&addresses, TIMEOUT).await?;
        let heads = wanted
            .into_iter()
            .zip(&replies)
            .map(|((path, (field, target)), (_, msg))| Ok((path, target.native_value(field, msg)?)))
            .collect::<anyhow::Result<std::collections::BTreeMap<_, _>>>()?;

        anyhow::ensure!(
            routes(&session.query_all(&paths, TIMEOUT).await?)? == bank.routes
                && generation == self.connection_generation.load(Ordering::Acquire)
                && revision == self.preamp_scope.changes.load(Ordering::Acquire),
            "xair: input routes changed while reading"
        );

        let mut values: Values = before
            .iter()
            .filter(|(_, msg)| msg.addr.ends_with("/preamp"))
            .flat_map(|(_, msg)| parse_inbound(msg))
            .collect();
        for (index, scope) in scopes.iter().enumerate() {
            let strip = StripId(index as u16);
            let source = bank.routes[index].active_source();
            let label = source.label(self.model_facts());
            values.push((strip.0, "source", ParamValue::Text(label)));
            let state = if let Some(scope) = scope {
                let target = source.preamp(self.model_facts())?;
                let gain = |head| heads.get(&headamp::headamp_gain(head)).cloned();
                let phantom = heads.get(&headamp::headamp_phantom(target.headamp));
                values.extend(gain(target.headamp).map(|v| (strip.0, "gain", v)));
                if target.phantom {
                    values.extend(phantom.cloned().map(|v| (strip.0, "phantom", v)));
                }
                let pair: Vec<_> = if scope.gain && scope.heads.len() > 1 {
                    scope.heads.iter().filter_map(|&head| gain(head)).collect()
                } else {
                    Vec::new()
                };
                scope.descriptor(self, &pair)?
            } else {
                self.preamp_state_of(strip, &source).await?
            };
            values.push((strip.0, "xair:preamp_state", ParamValue::Text(state)));
            let linked = bank.links[index / 2];
            let mut members = vec![strip];
            if linked && bank.preamp_link {
                members.push(StripId(strip.0 ^ 1));
            }
            let owners = bank.owners[index];
            let state = stage::descriptor(generation, revision, owners, linked, members, &bank.routes);
            values.push((strip.0, stage::ID, ParamValue::Text(state)));
        }
        Ok(values)
    }
}
