//! On XR18 1.20 enabling Fader/Mute copies the odd member's complete DCA
//! and mute-group masks to the even member of every existing stereo pair.
use super::*;
use anyhow::{anyhow, ensure, Result};
use std::collections::BTreeMap;

type MaskTable = BTreeMap<String, Vec<OscType>>;

pub(crate) struct Rejoin {
    rows: MaskTable,
    updates: StdMutex<broadcast::Receiver<(Instant, OscMessage)>>,
}

impl Rejoin {
    pub(crate) async fn review(session: &OscSession) -> Result<Self> {
        let updates = StdMutex::new(session.subscribe_received_updates());
        let mut rows = MaskTable::new();
        let channels = session
            .query_timeout(assignments::CHANNEL_LINKS, TIMEOUT)
            .await?;
        let buses = session.query_timeout(BUS_LINKS, TIMEOUT).await?;
        let channel_links = assignments::channel_links(&channels)
            .ok_or_else(|| anyhow!("Input pairing unavailable"))?;
        let bus_links =
            observe::flags::<3>(&buses).ok_or_else(|| anyhow!("Bus pairing unavailable"))?;
        rows.insert(channels.addr, channels.args);
        rows.insert(buses.addr, buses.args);

        for (path, links) in [
            (assignments::CHANNEL_LINKS, channel_links.as_slice()),
            (BUS_LINKS, bus_links.as_slice()),
        ] {
            for (pair, &linked) in links.iter().enumerate() {
                let a = pair * 2 + 1;
                let b = a + 1;
                rows.insert(
                    format!("{path}/{a}-{b}"),
                    vec![OscType::Int(i32::from(linked))],
                );
                if !linked {
                    continue;
                }
                let mut first = None;
                for n in [a, b] {
                    let root = if path == BUS_LINKS {
                        format!("/bus/{n}")
                    } else {
                        format!("/ch/{n:02}")
                    };
                    let reply = session
                        .query_timeout(&format!("{root}/grp"), TIMEOUT)
                        .await?;
                    let [OscType::Int(dca @ 0..=groups::GROUP_MASK), OscType::Int(mute @ 0..=groups::GROUP_MASK)] =
                        reply.args.as_slice()
                    else {
                        anyhow::bail!("Invalid group assignments on {root}");
                    };
                    let masks = (*dca, *mute);
                    if let Some((left_dca, left_mute)) = first {
                        let pair = if path == BUS_LINKS { "Bus" } else { "CH" };
                        ensure!(
                            left_dca == *dca,
                            "Match DCA assignments on {pair} {a}/{b} before linking Fader/Mute."
                        );
                        ensure!(
                            left_mute == *mute,
                            "Match mute groups on {pair} {a}/{b} before linking Fader/Mute."
                        );
                    }
                    first = Some(masks);
                    rows.insert(groups::grp_dca(&root), vec![OscType::Int(*dca)]);
                    rows.insert(groups::grp_mute(&root), vec![OscType::Int(*mute)]);
                    rows.insert(reply.addr, reply.args);
                }
            }
        }
        let review = Self { rows, updates };
        review.verify(session, false).await?;
        Ok(review)
    }

    // The first pass uses typed aggregates. Check individual switches and
    // masks before dispatch, then independently confirm all aggregates.
    pub(crate) async fn verify(&self, session: &OscSession, sent: bool) -> Result<()> {
        for (path, expected) in &self.rows {
            let aggregate = path.ends_with("/grp")
                || matches!(path.as_str(), assignments::CHANNEL_LINKS | BUS_LINKS);
            if aggregate == sent {
                let reply = session.query_timeout(path, TIMEOUT).await?;
                ensure!(
                    &reply.args == expected,
                    "Group assignments or pairing changed at {path}"
                );
            }
        }
        self.check(sent)
    }

    pub(crate) fn check(&self, sent: bool) -> Result<()> {
        let mut updates = self.updates.lock().unwrap();
        loop {
            let (_, msg) = match updates.try_recv() {
                Ok(update) => update,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Group assignment observation interrupted"),
            };
            let unchanged = match msg.addr.as_str() {
                POLICY => observe::binary(&msg) == Some(sent),
                "/config/linkcfg" => observe::flags::<4>(&msg).map(|v| v[3]) == Some(sent),
                path => self.rows.get(path).is_none_or(|args| *args == msg.args),
            };
            ensure!(
                unchanged,
                "Group assignments or pairing changed at {}",
                msg.addr
            );
        }
    }
}
