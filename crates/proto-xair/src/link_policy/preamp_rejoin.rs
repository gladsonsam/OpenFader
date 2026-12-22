//! XR18 1.20 re-enabling Preamp copies each linked odd channel's complete
//! input stage and its selected mic gain, even with the USB bank active.
use super::*;
use anyhow::{anyhow, ensure, Context, Result};
use std::{
    collections::BTreeMap,
    sync::Mutex as StdMutex,
    time::{Duration, Instant},
};

const POLICY: &str = "/config/linkcfg/preamp";

pub(super) struct Review {
    rows: BTreeMap<String, Vec<OscType>>,
    updates: StdMutex<broadcast::Receiver<(Instant, OscMessage)>>,
    revision: u64,
}

struct Mic {
    number: u16,
    gain: f32,
    phantom: bool,
}

struct Member {
    /// `None` for a line input: it has no gain or 48 V to compare.
    mic: Option<Mic>,
    bank: i32,
    stage: [ParamValue; 4],
}

// Compare only the two selectors in /ch/NN/config. Never retain channel names.
fn fields(msg: &OscMessage) -> Result<&[OscType]> {
    if msg.addr.ends_with("/config") {
        let [OscType::String(_), OscType::Int(_), selectors @ ..] = msg.args.as_slice() else {
            anyhow::bail!("Invalid input routing");
        };
        Ok(selectors)
    } else {
        Ok(&msg.args)
    }
}

async fn read(session: &OscSession, path: &str) -> Result<OscMessage> {
    let msg = session
        .query_timeout(path, Duration::from_millis(350))
        .await?;
    ensure!(msg.addr == path, "Unexpected preamp reply");
    Ok(msg)
}

impl Review {
    pub(super) async fn prepare(driver: &XAirDriver, session: &OscSession) -> Result<Self> {
        let model = driver.model_facts().context("Unknown mixer model")?;
        let mut review = Self {
            rows: BTreeMap::new(),
            updates: StdMutex::new(session.subscribe_received_updates()),
            revision: driver.preamp_scope.changes.load(Ordering::Acquire),
        };
        let flags = read(session, assignments::CHANNEL_LINKS).await?;
        let links = assignments::channel_links(&flags)
            .ok_or_else(|| anyhow!("Input pairing unavailable"))?;
        review.rows.insert(flags.addr, flags.args);
        for (pair, linked) in links.into_iter().enumerate() {
            let a = pair as u16 * 2 + 1;
            let b = a + 1;
            let (_, path) = assignments::channel_link_address(StripId(a - 1))?;
            review
                .rows
                .insert(path, vec![OscType::Int(i32::from(linked))]);
            if !linked {
                continue;
            }
            let left = review.member(session, model, a).await?;
            let right = review.member(session, model, b).await?;
            match (&left.mic, &right.mic) {
                (Some(left), Some(right)) => {
                    let (l, r) = (left.number, right.number);
                    // Checking every edge also covers shared heads across several pairs.
                    // Linked phantom propagation is unknown. Do not risk unequal power.
                    ensure!(
                        left.phantom == right.phantom,
                        "48 V differs on Mic {l}/{r}. Leave Preamp unlinked."
                    );
                    ensure!(
                        left.gain == right.gain,
                        "Match gain on Mic {l}/{r} before linking Preamp."
                    );
                }
                // The line input's stored gain would be copied to the mic.
                (None, Some(right)) => anyhow::bail!(
                    "Gain on Mic {} could change. Leave Preamp unlinked.",
                    right.number
                ),
                (_, None) => {}
            }
            ensure!(
                left.bank == right.bank,
                "Match the input bank on CH {a}/{b} before linking Preamp."
            );
            for (i, label) in ["USB trim", "polarity", "high pass", "high-pass frequency"]
                .into_iter()
                .enumerate()
            {
                ensure!(
                    left.stage[i] == right.stage[i],
                    "Match {label} on CH {a}/{b} before linking Preamp."
                );
            }
        }
        review.verify(session, false).await?;
        Ok(review)
    }

    async fn member(
        &mut self,
        session: &OscSession,
        model: &crate::models::ModelFacts,
        ch: u16,
    ) -> Result<Member> {
        let config = self
            .sample(session, format!("/ch/{ch:02}/config"), &["insrc", "rtnsrc"])
            .await?;
        let [OscType::Int(source @ 0..=15), OscType::Int(0..=17)] = config.args.as_slice() else {
            anyhow::bail!("Cannot verify the input on CH {ch}. Leave Preamp unlinked.");
        };
        let mic = if model.has_mic_preamp(*source) {
            let number = *source as u16 + 1;
            let head = self
                .sample(
                    session,
                    format!("/headamp/{number:02}"),
                    &["gain", "phantom"],
                )
                .await?;
            let [OscType::Float(wire), OscType::Int(on @ 0..=1)] = head.args.as_slice() else {
                anyhow::bail!("Invalid Mic {number} readback");
            };
            Some(Mic {
                number,
                gain: preamp::mic_gain_db(*wire)?,
                phantom: *on == 1,
            })
        } else {
            None
        };
        let stage = self
            .sample(
                session,
                format!("/ch/{ch:02}/preamp"),
                &["rtntrim", "rtnsw", "invert", "hpon", "hpf"],
            )
            .await?;
        let OscType::Int(bank @ 0..=1) = stage.args[1] else {
            anyhow::bail!("Invalid input bank on CH {ch}");
        };
        Ok(Member {
            mic,
            bank,
            stage: preamp::stage::stage_values(&stage, bank)?,
        })
    }

    async fn sample(
        &mut self,
        session: &OscSession,
        addr: String,
        leaves: &[&str],
    ) -> Result<OscMessage> {
        if let Some(args) = self.rows.get(&addr) {
            return Ok(OscMessage {
                addr,
                args: args.clone(),
            });
        }
        let reply = read(session, &addr).await?;
        let args = fields(&reply)?;
        ensure!(
            args.len() == leaves.len(),
            "Incomplete preamp readback at {addr}"
        );
        for (leaf, value) in leaves.iter().zip(args) {
            self.rows
                .insert(format!("{addr}/{leaf}"), vec![value.clone()]);
        }
        self.rows.insert(addr.clone(), args.to_vec());
        Ok(OscMessage {
            addr,
            args: args.to_vec(),
        })
    }

    // Cross-check all leaves before sending, then re-read the aggregates.
    // The ordered receiver includes solicited replies and intervening changes.
    pub(super) async fn verify(&self, session: &OscSession, sent: bool) -> Result<()> {
        for (path, expected) in &self.rows {
            let aggregate = expected.len() > 1;
            if aggregate == sent {
                let reply = read(session, path).await?;
                ensure!(
                    fields(&reply)? == expected,
                    "Preamp or routing changed at {path}"
                );
            }
        }
        let policy = read(session, POLICY).await?;
        ensure!(
            input::source_selector(&policy, 1)? == i32::from(sent),
            "Preamp link changed"
        );
        self.check(sent)
    }

    pub(super) fn before_send(&self, driver: &XAirDriver) -> Result<()> {
        ensure!(
            driver.known_model()
                && driver.preamp_scope.changes.load(Ordering::Acquire) == self.revision,
            "Input routing changed. Reopen the control."
        );
        self.check(false)
    }

    fn check(&self, sent: bool) -> Result<()> {
        let mut updates = self.updates.lock().unwrap();
        loop {
            let (_, msg) = match updates.try_recv() {
                Ok(update) => update,
                Err(broadcast::error::TryRecvError::Empty) => return Ok(()),
                Err(_) => anyhow::bail!("Preamp observation interrupted"),
            };
            let same = match msg.addr.as_str() {
                POLICY | "/config/linkcfg" => parse(&msg).is_some_and(|v| v.contains(&(0, sent))),
                path => self
                    .rows
                    .get(path)
                    .is_none_or(|expected| fields(&msg).is_ok_and(|args| args == expected)),
            };
            ensure!(same, "Preamp or routing changed at {}", msg.addr);
        }
    }
}
