//! The way back from USB inputs on a mixer without USB audio. A scene file or
//! another app can select them, and those strips then have no signal.
use super::*;
use anyhow::{bail, ensure, Context, Result};
use openfader_core::setup_action::*;
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

const READ: Duration = Duration::from_millis(350);

/// One strip on the USB bank: selector address, strip key and both sources.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    address: String,
    key: String,
    from: String,
    to: String,
}

pub(super) struct AnalogReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    rows: Vec<Row>,
    review: SetupReview,
}

async fn int(session: &OscSession, address: &str, max: i32) -> Result<i32> {
    input::source_selector(&session.query_timeout(address, READ).await?, max)
}

impl XAirDriver {
    async fn usb_strips(&self, session: &OscSession) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        for n in 1..=addrs::INPUT_CHANNELS {
            let address = format!("/ch/{n:02}/preamp/rtnsw");
            if int(session, &address, 1).await? == 0 {
                continue;
            }
            let analog = int(session, &format!("/ch/{n:02}/config/insrc"), 18).await?;
            let usb = int(session, &input::config_rtnsrc(n), 17).await?;
            rows.push(Row {
                address,
                key: openfader_core::strip_key("ch", n),
                from: input::source_label(self.model_facts(), 1, usb),
                to: input::source_label(self.model_facts(), 0, analog),
            });
        }
        let effects = (1..=4).map(|n| {
            (
                format!("/rtn/{n}"),
                openfader_core::strip_key("fxret", n),
                format!("FX {n}"),
            )
        });
        let player = ("/rtn/aux".into(), "aux".into(), "USB player".into());
        for (root, key, to) in std::iter::once(player).chain(effects) {
            let address = format!("{root}/preamp/rtnsw");
            if int(session, &address, 1).await? == 1 {
                let pair = int(session, &format!("{root}/config/rtnsrc"), 8).await?;
                rows.push(Row {
                    address,
                    key,
                    from: format!("USB {}/{}", pair * 2 + 1, pair * 2 + 2),
                    to,
                });
            }
        }
        Ok(rows)
    }

    pub(super) async fn review_analog_inputs(
        self: Arc<Self>,
        values: &Values,
    ) -> Result<AnalogReview> {
        ensure!(
            values.is_empty() && self.known_model() && !self.usb_audio(),
            "Setup action unavailable"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let session = self.session().await?.as_ref().unwrap().clone();
        let rows = self.usb_strips(&session).await?;
        self.setup_session(generation, &|| true)?;
        ensure!(!rows.is_empty(), "All inputs are analog already.");
        Ok(AnalogReview {
            driver: self,
            generation,
            review: SetupReview {
                changes: rows
                    .iter()
                    .map(|row| SetupChange {
                        target: row.key.clone(),
                        label: "Input".into(),
                        before: row.from.clone(),
                        after: row.to.clone(),
                    })
                    .collect(),
                warnings: vec!["These inputs can carry signal at once. Check their levels.".into()],
                confirm: "Use analog".into(),
                ..Default::default()
            },
            rows,
        })
    }
}

impl PreparedSetup for AnalogReview {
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
            let driver = &self.driver;
            let allowed = || driver.setup_session(self.generation, check);
            let _dispatch = driver.bus_dispatch.write().await;
            let _preamp = driver.preamp_write.lock().await;
            let session = driver.session().await?.as_ref().unwrap().clone();
            allowed()?;
            ensure!(
                driver.usb_strips(&session).await? == self.rows,
                "Inputs changed. Review again."
            );
            for row in &self.rows {
                *attempted = true;
                session
                    .send_checked(&row.address, vec![OscType::Int(0)], &allowed)
                    .await?;
            }
            driver.preamp_routes_changed();
            for wait in [20, 100, 300] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                let left = driver
                    .usb_strips(&session)
                    .await
                    .context("Inputs not confirmed. Check the mixer.")?;
                if left.is_empty() {
                    allowed()?;
                    return Ok(SetupReceipt {
                        confirmed: true,
                        message: "All inputs are analog.".into(),
                        reread: true,
                        ..Default::default()
                    });
                }
            }
            bail!("Some inputs stayed on USB. Check the mixer.")
        })
    }
}
