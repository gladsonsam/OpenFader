//! Reviewed stereo links between buses. Switching one on copies the odd bus,
//! and sends to it, onto the even bus.
use super::input_link::{
    changes::{describe, number},
    drain,
    sample::{bus_rows, Sample},
    Observer,
};
use super::models::{BusLinkRules, LinkCopy};
use super::*;
use anyhow::{ensure, Context, Result};
use openfader_core::{setup_action::*, ParamUpdate};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

const PAIRS: [&str; 3] = ["pair_1_2", "pair_3_4", "pair_5_6"];
const EQ_MODES: [&str; 3] = ["PEQ", "GEQ", "TEQ"];

pub struct BusLinkReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    pair: usize,
    linked: bool,
    review: SetupReview,
    before: Arc<Sample>,
    after: Sample,
    observer: Observer,
}

/// Strips with a send to every bus: 16 channels, aux and four FX returns.
fn senders() -> impl Iterator<Item = (String, String)> {
    let channels = (1..=addrs::INPUT_CHANNELS)
        .map(|n| (openfader_core::strip_key("ch", n), format!("/ch/{n:02}")));
    let aux = [("aux".to_owned(), "/rtn/aux".to_owned())];
    let returns = (1..=4).map(|n| (openfader_core::strip_key("fxret", n), format!("/rtn/{n}")));
    channels.chain(aux).chain(returns)
}

fn solo(bus: usize) -> String {
    format!("{}/{}", addrs::SOLO_SW, bus + 39)
}

async fn capture(session: &Arc<OscSession>, pair: usize) -> Result<Sample> {
    let odd = pair * 2 + 1;
    let mut rows = vec![
        ("/config/buslink".to_owned(), "bbb"),
        (address(pair), "b"),
        ("/config/linkcfg".to_owned(), "bbbb"),
        (solo(odd), "b"),
        (solo(odd + 1), "b"),
    ];
    bus_rows(odd, &mut rows);
    bus_rows(odd + 1, &mut rows);
    for (_, root) in senders() {
        rows.push((format!("{root}/mix/{odd:02}"), "fbif"));
        rows.push((format!("{root}/mix/{:02}", odd + 1), "fbi"));
    }
    let mut sample = Sample::default();
    sample.query(session, rows).await?;
    Ok(sample)
}

fn address(pair: usize) -> String {
    format!("/config/buslink/{}-{}", pair * 2 + 1, pair * 2 + 2)
}

/// The link preferences of the mixer.
struct Policy {
    eq: bool,
    dynamics: bool,
    fader: bool,
}

impl Policy {
    fn allows(&self, copy: LinkCopy) -> bool {
        match copy {
            LinkCopy::Never => false,
            LinkCopy::Always => true,
            LinkCopy::Eq => self.eq,
            LinkCopy::Dynamics => self.dynamics,
            LinkCopy::Fader => self.fader,
        }
    }
}

fn copied(rules: &BusLinkRules, leaf: &str) -> Result<LinkCopy> {
    Ok(match leaf {
        "config/name" | "insert/sel" => LinkCopy::Never,
        "config/color" => LinkCopy::Always,
        "insert/on" => rules.insert_on,
        "mix/lr" | "grp/dca" | "grp/mute" => rules.assignments,
        "mix/on" | "mix/fader" => LinkCopy::Fader,
        "dyn/keysrc" => rules.key_source,
        _ if leaf.starts_with("dyn/filter/") => rules.key_filter,
        _ if leaf.starts_with("dyn/") => LinkCopy::Dynamics,
        _ if leaf.starts_with("eq/") || leaf.starts_with("geq/") => LinkCopy::Eq,
        _ => anyhow::bail!("Unknown bus setting {leaf}"),
    })
}

fn label(driver: &XAirDriver, path: &str, value: &OscType) -> Result<(String, String)> {
    if path.ends_with("/eq/mode") {
        let OscType::Int(mode) = value else {
            anyhow::bail!("Invalid EQ mode")
        };
        let mode = usize::try_from(*mode).ok().and_then(|i| EQ_MODES.get(i));
        return Ok((
            "EQ mode".into(),
            mode.context("Unknown EQ mode")?.to_string(),
        ));
    }
    if let Some((_, band)) = path.split_once("/geq/") {
        let OscType::Float(wire) = value else {
            anyhow::bail!("Invalid GEQ gain")
        };
        return Ok((
            format!("GEQ {}", output_geq::band_label(band)),
            number(wire * 30.0 - 15.0, "dB"),
        ));
    }
    let (_, label, text) = describe(driver, &Sample::default(), path, value)?;
    Ok((label, text))
}

fn predict(
    driver: &XAirDriver,
    rules: &BusLinkRules,
    pair: usize,
    linked: bool,
    before: &Sample,
) -> Result<(Sample, Vec<SetupChange>)> {
    let odd = pair * 2 + 1;
    let even = odd + 1;
    ensure!(
        before.int(&address(pair))? != i32::from(linked),
        "Bus link already changed"
    );
    let mut after = before.clone();
    after
        .values
        .insert(address(pair), OscType::Int(i32::from(linked)));
    let mut changes = Vec::new();
    if !linked {
        return Ok((after, changes));
    }
    // Later solo edits mirror. Whether the link itself copies solo is unknown.
    ensure!(
        before.int(&solo(odd))? == before.int(&solo(even))?,
        "Clear solo on both buses first"
    );
    let policy =
        |id: &str| Ok::<_, anyhow::Error>(before.int(&format!("/config/linkcfg/{id}"))? == 1);
    let policy = Policy {
        eq: policy("eq")?,
        dynamics: policy("dyn")?,
        fader: policy("fdrmute")?,
    };
    let mut change = |target: String, path: &str, next: &OscType| -> Result<()> {
        let old = before.values.get(path).context("Missing bus setting")?;
        if old == next {
            return Ok(());
        }
        let (label, from) = label(driver, path, old)?;
        let (_, to) = self::label(driver, path, next)?;
        ensure!(from != to, "Cannot display change to {label}");
        changes.push(SetupChange {
            target,
            label,
            before: from,
            after: to,
        });
        after.values.insert(path.to_owned(), next.clone());
        Ok(())
    };
    let key = |bus: usize| openfader_core::strip_key("bus", bus as u16);
    let prefix = format!("/bus/{odd}/");
    for (path, value) in &before.values {
        let Some(leaf) = path.strip_prefix(&prefix) else {
            continue;
        };
        let peer = format!("/bus/{even}/{leaf}");
        if leaf == "mix/pan" {
            change(key(odd), path, &OscType::Float(0.0))?;
            change(key(even), &peer, &OscType::Float(1.0))?;
        } else if policy.allows(copied(rules, leaf)?) {
            change(key(even), &peer, value)?;
        }
    }
    for (sender, root) in senders() {
        if root.starts_with("/rtn/") && !policy.allows(rules.return_sends) {
            continue;
        }
        for leaf in ["level", "grpon", "tap"] {
            let value = before
                .values
                .get(&format!("{root}/mix/{odd:02}/{leaf}"))
                .context("Missing bus send")?;
            change(
                sender.clone(),
                &format!("{root}/mix/{even:02}/{leaf}"),
                value,
            )?;
        }
    }
    Ok((after, changes))
}

impl XAirDriver {
    pub fn supports_bus_link_review(&self) -> bool {
        self.connected.load(Ordering::Acquire)
            && self.firmware_rule(models::bus_link_rules).is_some()
    }

    fn bus_link_session(&self, generation: u64) -> Result<()> {
        ensure!(
            self.supports_bus_link_review()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && self.link_policy_pending.load(Ordering::Acquire) == 0
                && self.bus_link_pending.load(Ordering::Acquire) == 0,
            "Mixer session or link settings changed"
        );
        Ok(())
    }

    pub async fn review_bus_link(
        self: Arc<Self>,
        values: &Values,
        check: Check<'_>,
    ) -> Result<BusLinkReview> {
        ensure!(values.len() == 2, "Choose a bus pair");
        let pair = values
            .get("pair")
            .and_then(|id| PAIRS.iter().position(|p| p == id))
            .context("Unknown bus pair")?;
        let linked = match values.get("linked").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            _ => anyhow::bail!("Choose linked or unlinked"),
        };
        let generation = self.connection_generation.load(Ordering::Acquire);
        self.bus_link_session(generation)?;
        let rules = self
            .firmware_rule(models::bus_link_rules)
            .context("Bus links were not measured on this firmware")?;
        let session = self.session().await?.as_ref().unwrap().clone();
        let mut rx = session.subscribe_received_updates();
        let before = Arc::new(capture(&session, pair).await?);
        let (after, changes) = predict(&self, rules, pair, linked, &before)?;
        drain(&mut rx, &before)?;
        self.bus_link_session(generation)?;
        ensure!(check(), "Mixer access changed");
        let (odd, even) = (pair * 2 + 1, pair * 2 + 2);
        let notes = if linked {
            vec![
                format!("Bus {even} takes over the settings of bus {odd}."),
                rules.separate.into(),
            ]
        } else {
            vec!["Both buses keep their current settings.".into()]
        };
        let observer = Observer::start(rx, before.clone());
        Ok(BusLinkReview {
            driver: self,
            generation,
            pair,
            linked,
            review: SetupReview {
                changes,
                notes,
                confirm: if linked { "Link buses" } else { "Unlink buses" }.into(),
                ..Default::default()
            },
            before,
            after,
            observer,
        })
    }
}

impl PreparedSetup for BusLinkReview {
    fn review(&self) -> &SetupReview {
        &self.review
    }
    fn apply<'a>(
        self: Box<Self>,
        secret: Option<Secret>,
        check: Check<'a>,
        attempted: &'a mut bool,
    ) -> Applying<'a> {
        Box::pin(async move {
            ensure!(secret.is_none(), "Unexpected secret");
            self.commit(check, attempted).await
        })
    }
}

impl BusLinkReview {
    async fn commit(self, check: Check<'_>, attempted: &mut bool) -> Result<SetupReceipt> {
        let Self {
            driver,
            generation,
            pair,
            linked,
            before,
            after,
            observer,
            ..
        } = self;
        let authorize = || {
            driver.bus_link_session(generation)?;
            ensure!(check(), "Mixer access changed");
            Ok::<_, anyhow::Error>(())
        };
        authorize()?;
        let _lane = driver.bus_link_write.lock().await;
        let _dispatch = driver.bus_dispatch.write().await;
        let _processor = driver.processor_lane.write().await;
        let session = driver.session().await?.as_ref().unwrap().clone();
        authorize()?;
        // Also catches edits from this app, which the desk does not echo.
        ensure!(
            capture(&session, pair).await? == *before,
            "Buses changed. Review again."
        );
        let guard = driver.session().await?;
        ensure!(
            guard.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)),
            "Mixer session changed"
        );
        let rx = std::sync::Mutex::new(observer.finish().await?);
        let checked = || {
            ensure!(
                check()
                    && driver.connected.load(Ordering::Acquire)
                    && driver.connection_generation.load(Ordering::Acquire) == generation,
                "Mixer session or access changed"
            );
            drain(&mut rx.lock().unwrap(), &before)
        };
        authorize()?;
        checked()?;
        let pending = assignments::BusLinkPending::start(&driver, pair, generation, |_| true)?;
        *attempted = true;
        session
            .send_checked(
                &address(pair),
                vec![OscType::Int(i32::from(linked))],
                &checked,
            )
            .await?;
        drop(guard);
        let mut started = Instant::now();
        for wait in [50, 150, 300] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            started = Instant::now();
            if capture(&session, pair).await? == after {
                break;
            }
            ensure!(wait < 300, "Bus link readback differs. Check both buses.");
        }
        drain(&mut rx.into_inner().unwrap(), &after)?;
        ensure!(check(), "Mixer access changed. Check both buses.");
        pending.confirm(linked)?;
        let mut updates = Vec::new();
        for (path, value) in &after.values {
            if before.values.get(path) == Some(value) {
                continue;
            }
            let msg = OscMessage {
                addr: path.clone(),
                args: vec![value.clone()],
            };
            for (strip, param, value) in parse_inbound(&msg) {
                updates.push(ParamUpdate {
                    received_at: started,
                    strip: StripId(strip),
                    param: param.into(),
                    value,
                });
            }
        }
        Ok(SetupReceipt {
            confirmed: true,
            updates,
            ..Default::default()
        })
    }
}
