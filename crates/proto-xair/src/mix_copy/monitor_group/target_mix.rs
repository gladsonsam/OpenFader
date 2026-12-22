//! One absolute monitor contribution. Retain the observer across the
//! gesture so a repatch or link change cannot be hidden by changing back.
use super::*;
use crate::return_routing::{ReturnReview, USB_TARGET};
use anyhow::{ensure, Result};
use openfader_core::monitor_group::{
    TargetIdentity, TargetInput, TargetOutput, TargetParam, TargetRoute,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct TargetMixReview {
    driver: Arc<XAirDriver>,
    selection: Selection,
    capture: Capture,
    watch: HeldWatch,
    source: TargetSource,
}

/// Background desk refreshes can fill the subscription during a gesture.
/// Keep one receiver from review through dispatch. An error ends the task
/// with the first conflict latched, even if the peer changes back later.
struct HeldWatch {
    resume: Arc<tokio::sync::Notify>,
    task: tokio::task::JoinHandle<Result<MixWatch>>,
}

impl HeldWatch {
    fn start(mut watch: MixWatch, deadline: std::time::Instant) -> Self {
        let resume = Arc::new(tokio::sync::Notify::new());
        let requested = resume.clone();
        let task = tokio::spawn(async move {
            let expires = tokio::time::sleep_until(deadline.into());
            tokio::pin!(expires);
            loop {
                let received = tokio::select! {
                    biased;
                    _ = &mut expires => anyhow::bail!("Target review expired"),
                    _ = requested.notified() => return Ok(watch),
                    next = watch.updates.get_mut().unwrap().recv() => next,
                    result = fx_routes::MonitorRoute::observe(&mut watch.target_fx) => {
                        result?;
                        continue;
                    }
                };
                let msg = received.map_err(|_| anyhow::anyhow!("Mix update stream interrupted"))?;
                watch.drain(Some(msg))?;
            }
        });
        Self { resume, task }
    }

    async fn resume(mut self) -> Result<MixWatch> {
        self.resume.notify_one();
        let watch = (&mut self.task).await??;
        // An update may have raced the handoff. The same receiver owns it.
        watch.check()?;
        Ok(watch)
    }
}

impl Drop for HeldWatch {
    fn drop(&mut self) {
        // Dropping a permit (including a superseded one) must not detach
        // a reader. Closing a session also ends recv independently.
        self.task.abort();
    }
}

impl TargetMixReview {
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// Project only the public fields of the same snapshot that move_monitor
    /// rechecks. Never query again here or expose inactive source selectors.
    pub fn identity(&self) -> Result<TargetIdentity> {
        let dest = &self.capture.destination;
        let rows: Vec<(String, bool, f32)> = serde_json::from_value(dest.identity.clone())?;
        ensure!(
            rows.len() == dest.members.len(),
            "Missing monitor output identity"
        );
        let outputs = dest
            .members
            .iter()
            .cloned()
            .zip(rows)
            .map(|(key, (name, on, position))| TargetOutput {
                key,
                name,
                muted: !on,
                position,
            })
            .collect();
        let mut inputs = Vec::with_capacity(self.capture.members.len());
        for member in &self.capture.members {
            let tap = TAP_LABELS
                .iter()
                .position(|label| Some(*label) == member.before.tap.as_deref())
                .ok_or_else(|| anyhow::anyhow!("Missing monitor tap"))?;
            let group = member
                .before
                .subgroup
                .ok_or_else(|| anyhow::anyhow!("Missing monitor assignment"))?;
            let mut params = BTreeMap::new();
            for (index, bus) in dest.members.iter().enumerate() {
                let slot = bus_slot(bus)?;
                params.insert(format!("send{slot}_tap"), TargetParam::Number(tap as f32));
                params.insert(format!("send{slot}_grpon"), TargetParam::Switch(group));
                if let (0, Some(pan)) = (index, member.before.pan) {
                    params.insert(format!("send{slot}_pan"), TargetParam::Number(pan));
                }
            }
            let (source, route) =
                self.source
                    .identity(self.driver.model_facts(), member, &mut params)?;
            inputs.push(TargetInput {
                key: member.key.clone(),
                source,
                route,
                processor: self
                    .source
                    .processor()
                    .map(|s| s.identity(&self.driver))
                    .transpose()?,
                params,
            });
        }
        Ok(TargetIdentity { inputs, outputs })
    }

    pub async fn apply(self, step: &Step, check: Check<'_>, progress: &mut Progress) -> Result<()> {
        let current = || {
            check()?;
            self.source.current(&self.driver)
        };
        self.driver
            .move_monitor(
                &self.selection,
                &self.capture,
                step,
                &current,
                progress,
                Some(self.watch.resume().await?),
            )
            .await
    }
}

impl XAirDriver {
    pub fn target_mix_capabilities(&self) -> Option<(Capabilities, f32)> {
        let mut caps = self.monitor_group_capabilities()?;
        // Structural support only. The capture must prove the live
        // assignment, owners and all edges touching the selected processor.
        caps.strips.retain(|key| {
            strip_id(key).is_ok_and(|s| {
                strip_root(s.0).is_ok_and(|(kind, _)| {
                    kind == StripKind::In
                        || kind == StripKind::Ret
                            && self.supports_return_routing()
                            && (key == "aux" || self.known_model() && fx_return_slot(s.0).is_some())
                })
            })
        });
        Some((caps, mix::SEND_MIN_DB))
    }

    pub fn target_mix_grid(&self) -> Result<Vec<Target>> {
        detents().collect()
    }

    pub async fn review_target_mix(
        self: Arc<Self>,
        selection: &Selection,
        check: Check<'_>,
        deadline: std::time::Instant,
    ) -> Result<TargetMixReview> {
        let (caps, _) = self
            .target_mix_capabilities()
            .ok_or_else(|| anyhow::anyhow!("Target mix unavailable"))?;
        ensure!(
            selection.strips.iter().all(|s| caps.strips.contains(s))
                && caps.destinations.contains(&selection.destination),
            "Unavailable target mix"
        );
        let (mut capture, watch) = self.review_monitor(selection, check, true).await?;
        let source = watch.target_source()?;
        capture.steps = choices(&capture.members, source)?;
        source.current(&self)?;
        watch.check()?;
        check()?;
        Ok(TargetMixReview {
            driver: self,
            selection: selection.clone(),
            capture,
            watch: HeldWatch::start(watch, deadline),
            source,
        })
    }
}

// Identity was captured together with the level and independently reread.
fn input_route(member: &Member) -> Result<crate::input_routing::InputRoute> {
    let ([analog, usb, bank], linked, _): ([i32; 3], bool, u64) =
        serde_json::from_value(member.identity.clone())?;
    let shared = !member.level_members.is_empty();
    ensure!(
        (0..=18).contains(&analog)
            && (0..=17).contains(&usb)
            && (0..=1).contains(&bank)
            && linked == shared,
        "Unknown input route"
    );
    ensure!(bank == 1 || analog != 18, "No input source");
    Ok(crate::input_routing::InputRoute { analog, usb, bank })
}

/// One stereo return has two audio channels but exactly one send per bus.
/// A channel pair has a different link policy and two actual input strips.
#[derive(Clone, Copy)]
pub(in crate::mix_copy) enum TargetSource {
    Channel {
        pair: usize,
        linked: bool,
    },
    Return {
        strip: StripId,
        review: ReturnReview,
        processor: Option<fx_routes::MonitorSlot>,
    },
}

impl MixWatch {
    pub(super) async fn bind_source(
        &mut self,
        driver: &XAirDriver,
        session: &Arc<OscSession>,
        capture: &Capture,
    ) -> Result<()> {
        let first = capture
            .members
            .first()
            .ok_or_else(|| anyhow::anyhow!("Select a send"))?;
        let strip = strip_id(&first.key)?;
        let slot = fx_return_slot(strip.0);
        let source = if first.key == "aux" || slot.is_some() {
            ensure!(capture.members.len() == 1, "Select one stereo return");
            let (_, root) = strip_root(strip.0)?;
            self.guarded.insert(format!("{root}/preamp/rtntrim"));
            let review = driver.return_review(strip).await?;
            ensure!(
                review.generation == capture.generation,
                "Return session changed"
            );
            self.target_fx = if let Some(number) = slot {
                ensure!(review.route.bank == 0, "FX {number} return uses USB");
                Some(
                    tokio::time::timeout(
                        fx_routes::REVIEW_LIMIT,
                        fx_routes::MonitorRoute::capture(
                            driver,
                            session,
                            number,
                            review.generation,
                        ),
                    )
                    .await
                    .map_err(|_| anyhow::anyhow!("FX route check expired"))??,
                )
            } else {
                None
            };
            TargetSource::Return {
                strip,
                review,
                processor: self.target_fx.as_ref().map(|p| p.slot),
            }
        } else {
            let (pair, _) = assignments::channel_link_address(strip)?;
            TargetSource::Channel {
                pair,
                linked: !first.level_members.is_empty(),
            }
        };
        self.target_source = Some(source);
        Ok(())
    }

    pub(super) async fn confirm_source(
        &self,
        driver: &XAirDriver,
        session: &Arc<OscSession>,
    ) -> Result<()> {
        let source = self.target_source()?;
        ensure!(
            self.target_fx.as_ref().map(|p| p.slot) == source.processor(),
            "FX route unavailable"
        );
        if let Some(fx) = &self.target_fx {
            return tokio::time::timeout(fx_routes::REVIEW_LIMIT, async {
                fx.confirm(driver, session).await?;
                source.confirm(driver).await
            })
            .await
            .map_err(|_| anyhow::anyhow!("FX route check expired"))?;
        }
        source.confirm(driver).await
    }

    pub(super) fn target_source(&self) -> Result<TargetSource> {
        self.target_source
            .ok_or_else(|| anyhow::anyhow!("Missing send source"))
    }
}

impl TargetSource {
    fn processor(self) -> Option<fx_routes::MonitorSlot> {
        match self {
            Self::Return { processor, .. } => processor,
            Self::Channel { .. } => None,
        }
    }

    fn current(self, driver: &XAirDriver) -> Result<()> {
        if let Self::Return {
            strip,
            review,
            processor,
        } = self
        {
            driver.require_return_review(strip, review)?;
            if let Some(slot) = processor {
                slot.current(driver)?;
            }
        }
        Ok(())
    }

    async fn confirm(self, driver: &XAirDriver) -> Result<()> {
        if let Self::Return { strip, review, .. } = self {
            ensure!(
                driver.return_review(strip).await? == review,
                "Stereo return changed"
            );
        }
        self.current(driver)
    }

    fn validate(self, member: &Member) -> Result<()> {
        match self {
            Self::Channel { .. } => {
                input_route(member)?;
            }
            Self::Return {
                strip,
                review,
                processor,
            } => {
                let route = review.route;
                let (selectors, linked, _): ([u8; 2], bool, u64) =
                    serde_json::from_value(member.identity.clone())?;
                ensure!(
                    strip_id(&member.key)? == strip
                        && fx_return_slot(strip.0) == processor.map(|p| p.number)
                        && (processor.is_none() || route.bank == 0)
                        && member.level_members.is_empty()
                        && route.valid()
                        && review.trim_db.is_finite()
                        && !linked
                        && selectors == [route.usb_pair, route.bank],
                    "Stereo return source changed"
                );
            }
        }
        Ok(())
    }

    fn identity(
        self,
        model: Option<&models::ModelFacts>,
        member: &Member,
        params: &mut BTreeMap<String, TargetParam>,
    ) -> Result<(String, Option<TargetRoute>)> {
        match self {
            Self::Channel { .. } => Ok((input_route(member)?.active_label(model), None)),
            Self::Return {
                review, processor, ..
            } => {
                self.validate(member)?;
                let route = review.route;
                params.insert(
                    input::RETURN_TRIM_ID.to_owned(),
                    TargetParam::Number(review.trim_db),
                );
                let label = if let Some(slot) = processor {
                    slot.label()?
                } else if route.bank == 0 {
                    "Aux L/R".to_owned()
                } else {
                    let first = 2 * route.usb_pair + 1;
                    format!("USB {first}–{}", first + 1)
                };
                Ok((
                    label,
                    Some(TargetRoute {
                        target: USB_TARGET,
                        generation: review.generation,
                        revision: review.revision,
                    }),
                ))
            }
        }
    }
}

/// Index zero is the console's off detent. The relative group path keeps
/// its own intersection, which deliberately never opens or silences a send.
pub(super) fn choices(members: &[Member], source: TargetSource) -> Result<Vec<Step>> {
    let Some(first) = members.first() else {
        anyhow::bail!("Select a send");
    };
    ensure!(
        first
            .level_scope()
            .iter()
            .eq(members.iter().map(|m| &m.key))
            && members
                .iter()
                .all(|m| m.level_scope() == first.level_scope()
                    && m.before.level_db == first.before.level_db
                    && m.before.normalized == first.before.normalized
                    && m.before.tap == first.before.tap
                    && m.before.subgroup == first.before.subgroup),
        "Select one complete send"
    );
    for member in members {
        source.validate(member)?;
    }
    let before = first.before.level_db.unwrap_or(mix::SEND_MIN_DB);
    let mut steps = Vec::with_capacity(SEND_INTERVALS as usize);
    for point in detents() {
        let Target { db, normalized } = point?;
        if db == before {
            ensure!(
                (normalized - first.before.normalized).abs() <= 1e-6,
                "Unknown send position"
            );
            continue;
        }
        steps.push(Step {
            offset_db: db - before,
            targets: vec![Some(Target { db, normalized }); members.len()],
        });
    }
    ensure!(steps.len() == SEND_INTERVALS as usize, "Unknown send step");
    Ok(steps)
}

fn detents() -> impl Iterator<Item = Result<Target>> {
    (0..=SEND_INTERVALS as u16).map(|i| {
        let normalized = f32::from(i) / SEND_INTERVALS;
        let db = f32::from(ticks(mix::wire_to_send_db(normalized)?)?) / 4.0;
        Ok(Target { db, normalized })
    })
}

// Watch one input pair and one destination pair, including whole-bank
// refreshes. An unrelated pair is independent. A malformed bank still
// interrupts the gesture through the ordinary MixWatch checks.
impl MixWatch {
    pub(in crate::mix_copy) fn target_refresh(&self, msg: &OscMessage) -> bool {
        let Some(source) = self.target_source else {
            return false;
        };
        if let Some((other, current)) = assignments::parse_channel_link(msg) {
            return match source {
                TargetSource::Channel { pair, linked } => other != pair || current == linked,
                TargetSource::Return { .. } => true,
            };
        }
        if let Some(bank) = assignments::channel_links(msg) {
            return match source {
                TargetSource::Channel { pair, linked } => bank.get(pair) == Some(&linked),
                TargetSource::Return { .. } => true,
            };
        }
        if msg.addr == "/config/buslink" {
            let [OscType::Int(a @ 0..=1), OscType::Int(b @ 0..=1), OscType::Int(c @ 0..=1)] =
                msg.args.as_slice()
            else {
                return false;
            };
            return self.bus_links.iter().all(|(&slot, &expected)| {
                [a, b, c]
                    .get(slot)
                    .is_some_and(|flag| (**flag == 1) == expected)
            });
        }
        false
    }
}
