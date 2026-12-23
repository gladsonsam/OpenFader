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

/// Read all of these. A silent one is `None`, as long as others answer.
async fn answered(
    session: &OscSession,
    paths: &[String],
) -> anyhow::Result<Vec<Option<OscMessage>>> {
    let reads: Vec<_> = paths.iter().map(|path| session.query(path)).collect();
    let mut replies = Vec::new();
    let mut lost = None;
    for reply in futures::future::join_all(reads).await {
        match reply {
            Ok(reply) => replies.push(Some(reply)),
            Err(error) if timed_out(&error) => {
                replies.push(None);
                lost = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    match lost {
        Some(error) if replies.iter().all(Option::is_none) => Err(error),
        _ => Ok(replies),
    }
}

fn routes(replies: &[Option<OscMessage>]) -> anyhow::Result<Vec<Option<InputRoute>>> {
    replies
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| match pair {
            [Some(config), Some(preamp)] => route(config, preamp).map(Some),
            _ => Ok(None),
        })
        .collect()
}

impl XAirDriver {
    /// The same values as one read per channel and control. The routes are
    /// read before and after the preamps, so no value can belong to another
    /// source, and a change in between discards all of them. What a silent
    /// channel or preamp decides is left out, and the rest is returned.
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
        let (before, (linked_at, links), policy) = tokio::try_join!(
            answered(&session, &paths),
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
        let mut known = routes(&before)?;
        // Nothing that follows from the place of a silent channel is used.
        let nowhere = InputRoute {
            analog: 18,
            usb: 0,
            bank: 0,
        };
        let bank = Bank {
            started,
            model: self.model_facts(),
            generation,
            revision,
            owners,
            routes: known.iter().map(|route| route.unwrap_or(nowhere)).collect(),
            links,
            preamp_link: input::source_selector(&policy, 1)? == 1,
        };

        // Every mic or aux input in use, plus the partners of linked pairs.
        let scopes: Vec<_> = (0..addrs::INPUT_CHANNELS)
            .map(|ch| {
                known[usize::from(ch)]?;
                bank.scope(StripId(ch)).ok()
            })
            .collect();
        let mut wanted = std::collections::BTreeMap::new();
        for scope in scopes.iter().flatten() {
            let target = scope.source.preamp(scope.model)?;
            for &head in std::iter::once(&target.headamp).chain(&scope.heads) {
                wanted.insert(headamp::headamp_gain(head), ("gain", target));
            }
            if target.phantom {
                wanted.insert(
                    headamp::headamp_phantom(target.headamp),
                    ("phantom", target),
                );
            }
        }
        let addresses: Vec<_> = wanted.keys().cloned().collect();
        let replies = answered(&session, &addresses).await?;
        let heads = wanted
            .into_iter()
            .zip(&replies)
            .filter_map(|(row, msg)| Some((row, msg.as_ref()?)))
            .map(|((path, (field, target)), msg)| Ok((path, target.native_value(field, msg)?)))
            .collect::<anyhow::Result<std::collections::BTreeMap<_, _>>>()?;

        let after = routes(&answered(&session, &paths).await?)?;
        let mut same = true;
        for (route, now) in known.iter_mut().zip(after) {
            same &= route.is_none() || now.is_none() || *route == now;
            // Silent now, so nobody knows what its preamp was read for.
            *route = route.and(now);
        }
        anyhow::ensure!(
            same && generation == self.connection_generation.load(Ordering::Acquire)
                && revision == self.preamp_scope.changes.load(Ordering::Acquire),
            "xair: input routes changed while reading"
        );

        let mut values: Values = before
            .iter()
            .flatten()
            .filter(|msg| msg.addr.ends_with("/preamp"))
            .flat_map(parse_inbound)
            .collect();
        let all_known = known.iter().all(Option::is_some);
        for (index, scope) in scopes.iter().enumerate() {
            if known[index].is_none() {
                continue;
            }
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
                let pair: Option<Vec<_>> = if scope.gain && scope.heads.len() > 1 {
                    scope.heads.iter().map(|&head| gain(head)).collect()
                } else {
                    Some(Vec::new())
                };
                match pair.filter(|_| all_known) {
                    Some(pair) => Some(scope.descriptor(self, &pair)?),
                    None => None,
                }
            } else {
                Some(self.preamp_state_of(strip, &source).await?)
            };
            if let Some(state) = state {
                values.push((strip.0, "xair:preamp_state", ParamValue::Text(state)));
            }
            let linked = bank.links[index / 2];
            let mut members = vec![strip];
            if linked && bank.preamp_link {
                if known[index ^ 1].is_none() {
                    continue;
                }
                members.push(StripId(strip.0 ^ 1));
            }
            let owners = bank.owners[index];
            let state =
                stage::descriptor(generation, revision, owners, linked, members, &bank.routes);
            values.push((strip.0, stage::ID, ParamValue::Text(state)));
        }
        Ok(values)
    }
}
