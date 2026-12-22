//! Review one whole assignment mask per effective stereo pair. The topology
//! used here is the one the scene asks to install before restoring assignments.
use super::*;
use openfader_core::link_settings::StereoLinkSettings;
use std::collections::BTreeMap;

pub(super) struct Move {
    pub(super) strip: StripId,
    pub(super) link: Option<Link>,
    pub(super) before: i32,
    pub(super) wanted: i32,
}

pub struct ReviewedMemberships<'a> {
    driver: &'a XAirDriver,
    generation: u64,
    moves: BTreeMap<(bool, u16), Move>,
}

impl XAirDriver {
    pub fn scene_membership_fields(&self) -> Option<&'static [&'static str]> {
        self.known_model().then_some(&inbound::DCA_ASSIGN_IDS)
    }

    pub async fn review_memberships(
        &self,
        dcas: &BTreeMap<(u16, String), bool>,
        mutes: &BTreeMap<u16, u32>,
        settings: Option<StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
    ) -> Result<ReviewedMemberships<'_>> {
        ensure!(self.known_model(), "Assignment recall unavailable");
        let _dispatch = self.bus_dispatch.read().await;
        let _group = self.mute_group_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut requested = BTreeMap::<_, Vec<_>>::new();
        for ((strip, id), value) in dcas {
            ensure!(
                inbound::DCA_ASSIGN_IDS.contains(&id.as_str()),
                "Invalid saved DCA assignment"
            );
            requested
                .entry((false, *strip))
                .or_default()
                .push((dca_assign(id)?, *value));
        }
        for (&strip, &mask) in mutes {
            ensure!(
                mask <= groups::GROUP_MASK as u32,
                "Invalid saved mute-group mask"
            );
            requested.insert(
                (true, strip),
                (0..addrs::MUTE_GROUPS)
                    .map(|bit| (bit, mask & (1 << bit) != 0))
                    .collect(),
            );
        }

        let current = observe::binary(&session.query_timeout(POLICY, TIMEOUT).await?)
            .ok_or_else(|| anyhow!("Fader/Mute policy unavailable"))?;
        let policy = settings.map_or(current, |s| s.policies[3]);
        if !current && policy {
            // A rejoin can change existing pairs before their masks are restored.
            Rejoin::review(&session).await?;
        }
        let session = &session;
        let reads = requested.keys().map(|&(mute, index)| async move {
            let kind = if mute {
                Membership::Mute
            } else {
                Membership::Dca(None)
            };
            let (_, root) = self.assign_root(index, kind.name())?;
            let path = kind.path(&root);
            let (link, reply) = tokio::try_join!(
                Link::read(self, session, StripId(index)),
                session.query_timeout(&path, TIMEOUT)
            )?;
            Ok::<_, anyhow::Error>((link, groups::mask_from_msg(&reply)?))
        });
        let reads = futures::future::try_join_all(reads).await?;
        let mut moves = BTreeMap::new();
        for (((mute, index), edits), (mut link, before)) in requested.into_iter().zip(reads) {
            let strip = StripId(index);
            let kind = if mute {
                Membership::Mute
            } else {
                Membership::Dca(None)
            };
            if let Some(link) = &mut link {
                if link.channel {
                    if let Some((pair, on)) = inputs.iter().find(|(pair, _)| pair.contains(&index))
                    {
                        ensure!(pair.contains(&link.peer.0), "Invalid saved assignment pair");
                        link.linked = *on;
                    }
                } else if let Some(settings) = settings {
                    link.linked = settings.bus_links[link.pair];
                }
                link.follows = link.linked && policy;
            }
            let wanted = edits.into_iter().try_fold(before, |mask, (bit, value)| {
                groups::mask_with(mask, bit, value, kind.name())
            })?;
            moves.insert(
                (mute, index),
                Move {
                    strip,
                    link,
                    before,
                    wanted,
                },
            );
        }
        for (&(mute, _), row) in &moves {
            if let Some(link) = row.link.as_ref().filter(|link| link.follows) {
                let peer = moves.get(&(mute, link.peer.0));
                if peer.is_none() && row.before == row.wanted {
                    continue;
                }
                ensure!(
                    peer.is_some_and(|other| {
                        other.link.as_ref().is_some_and(|l| l.follows)
                            && row.before == other.before
                            && row.wanted == other.wanted
                    }),
                    "Include both linked strips with matching group assignments"
                );
            }
        }
        ensure!(
            generation == self.connection_generation.load(Ordering::Acquire),
            "Assignment session changed"
        );
        Ok(ReviewedMemberships {
            driver: self,
            generation,
            moves,
        })
    }
}

impl ReviewedMemberships<'_> {
    pub async fn restore(
        &self,
        mute: bool,
        check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
    ) -> Result<Vec<ParamUpdate>> {
        let current = |members: &[StripId]| {
            ensure!(
                self.generation == self.driver.connection_generation.load(Ordering::Acquire),
                "Assignment session changed"
            );
            check(members)
        };
        let mut results = Vec::new();
        let mut unchanged = Vec::new();
        for (&(group, index), row) in &self.moves {
            if group != mute {
                continue;
            }
            let kind = if mute {
                Membership::Mute
            } else {
                Membership::Dca(None)
            };
            if row.before == row.wanted {
                // No write or lock override for a no-op, including an unchanged
                // side of a scoped pair. Do not silently accept later drift.
                let (_, root) = self.driver.assign_root(index, kind.name())?;
                unchanged.push((kind.path(&root), row.wanted));
                continue;
            }
            if row
                .link
                .as_ref()
                .is_some_and(|l| l.follows && l.peer.0 < index)
            {
                continue;
            }
            let updates = self
                .driver
                .set_verified_membership(row.strip, Change::Recall(row), kind, &current)
                .await?;
            for update in &updates {
                let _ = self.driver.update_tx.send(update.clone());
            }
            results.extend(updates);
        }
        if !unchanged.is_empty() {
            current(&[])?;
            let session = self.driver.live_session().await?;
            let paths: Vec<_> = unchanged.iter().map(|(path, _)| path).collect();
            let replies = session.query_all(&paths, TIMEOUT).await?;
            for ((_, reply), (_, wanted)) in replies.iter().zip(&unchanged) {
                ensure!(
                    groups::mask_from_msg(reply)? == *wanted,
                    "Group assignments changed since review"
                );
            }
        }
        current(&[])?;
        Ok(results)
    }
}
