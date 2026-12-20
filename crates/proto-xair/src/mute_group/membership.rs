//! The mask read used for a membership edit is a preimage. Confirm the whole
//! mask and its linked peer before publishing the command result.
use super::*;
use anyhow::{anyhow, ensure, Result};
use openfader_core::ParamUpdate;

mod recall;
pub use recall::ReviewedMemberships;

#[derive(Clone, Copy)]
enum Change<'a> {
    Bit(u8, bool),
    Recall(&'a recall::Move),
}

#[derive(Clone, Copy)]
enum Membership<'a> {
    Mute,
    Dca(Option<(bool, &'a str)>),
}

impl Membership<'_> {
    fn name(self) -> &'static str {
        match self {
            Self::Mute => "mute group",
            Self::Dca(_) => "DCA",
        }
    }

    fn path(self, root: &str) -> String {
        match self {
            Self::Mute => groups::grp_mute(root),
            Self::Dca(_) => groups::grp_dca(root),
        }
    }
}

fn dca_fields(mask: i32) -> impl Iterator<Item = (&'static str, ParamValue)> {
    inbound::DCA_ASSIGN_IDS
        .into_iter()
        .enumerate()
        .map(move |(index, id)| (id, ParamValue::Bool(mask & (1 << index) != 0)))
}

#[derive(PartialEq)]
struct Link {
    pair: usize,
    path: String,
    peer: StripId,
    channel: bool,
    linked: bool,
    follows: bool,
}

impl Link {
    async fn read(
        driver: &XAirDriver,
        session: &OscSession,
        strip: StripId,
    ) -> Result<Option<Self>> {
        let (kind, root) = driver.assign_root(strip.0, "group assignment")?;
        let (pair, peer, channel, path) = match kind {
            StripKind::In => {
                let (pair, path) = assignments::channel_link_address(strip)?;
                (pair, StripId(strip.0 ^ 1), true, path)
            }
            StripKind::Bus => {
                let (pair, first) = driver
                    .bus_pair(strip)?
                    .ok_or_else(|| anyhow!("Missing bus pair"))?;
                let other = if root == format!("/bus/{first}") {
                    first + 1
                } else {
                    first
                };
                let peer = strip_of_root(&format!("/bus/{other}"))
                    .ok_or_else(|| anyhow!("Missing bus peer"))?;
                (
                    pair,
                    StripId(peer),
                    false,
                    format!("/config/buslink/{first}-{}", first + 1),
                )
            }
            _ => return Ok(None),
        };
        let read = |path: String| async move {
            let reply = session.query_timeout(&path, TIMEOUT).await?;
            observe::binary(&reply).ok_or_else(|| anyhow!("Invalid link switch at {path}"))
        };
        let linked = read(path.clone()).await?;
        let follows = linked && read(POLICY.to_owned()).await?;
        Ok(Some(Self {
            pair,
            path,
            peer,
            channel,
            linked,
            follows,
        }))
    }

    fn check(&self, msg: &OscMessage) -> Result<()> {
        let address = msg.addr.as_str();
        let flag = match address {
            assignments::CHANNEL_LINKS if self.channel => {
                assignments::channel_links(msg).map(|v| v[self.pair])
            }
            BUS_LINKS if !self.channel => observe::flags::<3>(msg).map(|v| v[self.pair]),
            "/config/linkcfg" if self.linked => {
                ensure!(
                    observe::flags::<4>(msg).map(|v| v[3]) == Some(self.follows),
                    "Fader/Mute link policy changed"
                );
                return Ok(());
            }
            POLICY if self.linked => {
                ensure!(
                    observe::binary(msg) == Some(self.follows),
                    "Fader/Mute link policy changed"
                );
                return Ok(());
            }
            _ if address == self.path => observe::binary(msg),
            _ => return Ok(()),
        };
        ensure!(flag == Some(self.linked), "Group pairing changed");
        Ok(())
    }
}

struct Mask {
    strip: StripId,
    path: String,
    before: i32,
    wanted: i32,
    affected: bool,
}

// The desk sends a single mask on a leaf, or both masks in a /grp read.
// Include both wire shapes when checking for a concurrent edit.
impl Mask {
    fn observed(&self, msg: &OscMessage) -> Result<Option<i32>> {
        if msg.addr == self.path {
            return groups::mask_from_msg(msg).map(Some);
        }
        let Some((root, field)) = self.path.rsplit_once('/') else {
            return Ok(None);
        };
        if msg.addr != root {
            return Ok(None);
        }
        let [OscType::Int(dca @ 0..=groups::GROUP_MASK), OscType::Int(mute @ 0..=groups::GROUP_MASK)] =
            msg.args.as_slice()
        else {
            anyhow::bail!("Invalid group assignments at {root}");
        };
        Ok(Some(if field == "dca" { *dca } else { *mute }))
    }
}

// Observe all replies and unsolicited edits, including a change followed by
// a reversal between two reads. After the first match the old value is stale.
struct Watch {
    updates: broadcast::Receiver<(Instant, OscMessage)>,
    matched: [bool; 2],
    late: [bool; 2],
}

impl Watch {
    fn check(&mut self, link: &Option<Link>, masks: &[Mask], sent: bool) -> Result<()> {
        loop {
            let (_, msg) = match self.updates.try_recv() {
                Ok(update) => update,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Group observation interrupted"),
            };
            if let Some(link) = link {
                link.check(&msg)?;
            }
            for (index, mask) in masks.iter().enumerate() {
                let Some(value) = mask.observed(&msg)? else {
                    continue;
                };
                if sent && value == mask.wanted {
                    self.matched[index] = true;
                } else {
                    ensure!(
                        value == mask.before && !self.matched[index] && !self.late[index],
                        "Group mask changed at {}",
                        mask.path
                    );
                    self.late[index] = sent;
                }
            }
        }
    }
}

impl XAirDriver {
    pub async fn set_verified_mute_membership(
        &self,
        strip: StripId,
        group: u8,
        member: bool,
        check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
    ) -> Result<Vec<ParamUpdate>> {
        self.set_verified_membership(strip, Change::Bit(group, member), Membership::Mute, check)
            .await
    }

    pub(crate) async fn write_verified_dca_membership(
        &self,
        strip: StripId,
        field: &str,
        value: ParamValue,
        reviewed: Option<(bool, &str)>,
        check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
    ) -> Result<()> {
        let ParamValue::Bool(member) = value else {
            anyhow::bail!("Expected a DCA assignment switch");
        };
        ensure!(
            inbound::DCA_ASSIGN_IDS.contains(&field),
            "Unknown DCA assignment"
        );
        let kind = Membership::Dca(reviewed);
        let updates = self
            .set_verified_membership(strip, Change::Bit(dca_assign(field)?, member), kind, check)
            .await?;
        for update in updates {
            let _ = self.update_tx.send(update);
        }
        Ok(())
    }

    async fn set_verified_membership(
        &self,
        strip: StripId,
        change: Change<'_>,
        kind: Membership<'_>,
        check: &(dyn Fn(&[StripId]) -> Result<()> + Send + Sync),
    ) -> Result<Vec<ParamUpdate>> {
        let _dispatch = self.bus_dispatch.read().await;
        let _preamp = self.preamp_write.lock().await;
        let _group = self.mute_group_write.lock().await;
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let watch = StdMutex::new(Watch {
            updates: session.subscribe_received_updates(),
            matched: [false; 2],
            late: [false; 2],
        });
        let link = Link::read(self, &session, strip).await?;
        if let Change::Recall(row) = change {
            ensure!(link == row.link, "Assignment pairing changed since review");
        }
        let mut members = vec![strip];
        if let Some(peer) = link.as_ref().filter(|l| l.linked) {
            members.push(peer.peer);
        }
        // An independent peer must stay unchanged, but its lock does not
        // govern a DCA edit that only addresses this strip.
        let follows = link.as_ref().is_some_and(|l| l.follows);
        let authorize = || {
            ensure!(
                self.has_xr18_profile()
                    && self.connected.load(Ordering::Acquire)
                    && self.connection_generation.load(Ordering::Acquire) == generation,
                "Group session changed"
            );
            if !follows
                && (matches!(kind, Membership::Dca(_)) || matches!(change, Change::Recall(_)))
            {
                check(&[strip])
            } else {
                check(&members)
            }
        };
        authorize()?;
        let mut masks = Vec::new();
        for &id in &members {
            let (_, root) = self.assign_root(id.0, kind.name())?;
            let path = kind.path(&root);
            let before = groups::mask_from_msg(&session.query_timeout(&path, TIMEOUT).await?)?;
            let affected = id == strip || follows;
            let wanted = if affected {
                match change {
                    Change::Bit(group, member) => {
                        groups::mask_with(before, group, member, kind.name())?
                    }
                    Change::Recall(row) => {
                        ensure!(
                            before == row.before,
                            "Group assignments changed since review"
                        );
                        row.wanted
                    }
                }
            } else {
                before
            };
            masks.push(Mask {
                strip: id,
                path,
                before,
                wanted,
                affected,
            });
        }
        if masks.len() == 2 && masks[1].affected {
            ensure!(
                masks[0].before == masks[1].before,
                "Linked {} masks disagree",
                kind.name()
            );
        }
        if let Membership::Dca(Some((linked, text))) = kind {
            let snapshot = masks
                .iter()
                .filter(|mask| mask.affected)
                .map(|mask| (mask.strip.0, dca_fields(mask.before).collect()))
                .collect();
            ensure!(
                linked == link.as_ref().is_some_and(|l| l.linked)
                    && linked_edits::matches_display(&snapshot, text),
                "DCA assignments changed. Review and try again."
            );
        }
        for mask in &masks {
            ensure!(
                groups::mask_from_msg(&session.query_timeout(&mask.path, TIMEOUT).await?)?
                    == mask.before,
                "Group mask changed before dispatch"
            );
        }
        ensure!(
            Link::read(self, &session, strip).await? == link,
            "Group pairing changed"
        );
        let admit = || {
            watch.lock().unwrap().check(&link, &masks, false)?;
            authorize()
        };
        admit()?;
        let sent = masks[0].wanted != masks[0].before;
        if sent {
            session
                .send_checked(&masks[0].path, vec![OscType::Int(masks[0].wanted)], &admit)
                .await?;
        }
        let confirm = async {
            let mut matches = 0;
            for attempt in 0..3 {
                let mut updates = Vec::new();
                let mut complete = true;
                for mask in &masks {
                    let (received_at, msg) =
                        session.query_received_timeout(&mask.path, TIMEOUT).await?;
                    let actual = groups::mask_from_msg(&msg)?;
                    ensure!(
                        actual == mask.wanted || attempt == 0 && actual == mask.before,
                        "Group readback changed"
                    );
                    complete &= actual == mask.wanted;
                    if mask.affected && matches!(kind, Membership::Dca(_)) {
                        updates.extend(dca_fields(actual).map(|(id, value)| ParamUpdate {
                            strip: mask.strip,
                            received_at,
                            param: id.to_owned(),
                            value,
                        }));
                    } else if mask.affected {
                        let bits = match change {
                            Change::Bit(group, _) => group..group + 1,
                            Change::Recall(_) => 0..addrs::MUTE_GROUPS,
                        };
                        for group in bits {
                            updates.push(ParamUpdate {
                                strip: mask.strip,
                                received_at,
                                param: format!("_mg{}", group + 1),
                                value: ParamValue::Bool(groups::mask_has(
                                    actual,
                                    group,
                                    "mute group",
                                )?),
                            });
                        }
                    }
                }
                watch.lock().unwrap().check(&link, &masks, sent)?;
                authorize()?;
                if complete {
                    matches += 1;
                    if matches == 2 {
                        ensure!(
                            Link::read(self, &session, strip).await? == link,
                            "Group pairing changed"
                        );
                        watch.lock().unwrap().check(&link, &masks, sent)?;
                        authorize()?;
                        return Ok(updates);
                    }
                } else {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
            anyhow::bail!("Incomplete group confirmation")
        }
        .await;
        confirm.map_err(|error| anyhow!("{} membership uncertain. {error}", kind.name()))
    }
}
