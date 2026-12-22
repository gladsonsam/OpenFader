//! The same USB playback channel can feed a mono input and one or more
//! stereo returns. Only the input selectors in the plan may be changed.
use super::{preflight, InputRouteSelectors, Preflight};
use crate::{return_routing::USB_PAIR_COUNT, XAirDriver};
use anyhow::{ensure, Context, Result};
use openfader_core::StripId;
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;

const AUX: u16 = 35;
const RETURNS: [u16; 5] = [16, 17, 18, 19, AUX];

/// Retain the live USB consumers as read-only journal dependencies. Their
/// revisions belong only to the current session, never to crash recovery.
pub fn playback_preflight(readback: &Value) -> Result<(Preflight, Value)> {
    let mut plan = preflight(readback)?;
    let generation = readback["generation"]
        .as_u64()
        .context("Missing mixer session")?;
    let returns = readback["returns"]
        .as_object()
        .context("Missing stereo returns")?;
    ensure!(returns.len() == RETURNS.len(), "Incomplete stereo returns");
    for id in RETURNS {
        let row = returns
            .get(&id.to_string())
            .context("Missing stereo return")?;
        let pair = row["usb_pair"].as_u64().context("Unknown return pair")?;
        let bank = row["bank"].as_u64().context("Unknown return source")?;
        ensure!(
            pair < u64::from(USB_PAIR_COUNT) && bank <= 1 && row["revision"].is_u64(),
            "Unverified stereo return"
        );
        if id == AUX {
            ensure!(
                row["usb_pair"] == readback["aux_usb_pair"] && row["bank"] == readback["aux_bank"],
                "Aux selectors disagree"
            );
        }
        let left = pair as usize * 2;
        ensure!(
            bank == 0 || !(plan.output_mask[left] || plan.output_mask[left + 1]),
            "USB {}/{} also feeds a stereo return. Use manual playback.",
            left + 1,
            left + 2
        );
        // The plan may switch the aux return, under its own journal keys.
        if id != AUX {
            plan.keys
                .extend(["usb_pair", "bank"].map(|field| format!("return/{id}/{field}")));
        }
    }
    let mut live = Map::new();
    for (ch, input) in readback["inputs"]
        .as_array()
        .context("Missing inputs")?
        .iter()
        .enumerate()
    {
        if input["bank"] == 1 {
            let revision = input["revision"]
                .as_u64()
                .context("Unverified live USB input")?;
            live.insert(ch.to_string(), json!(revision));
            plan.keys
                .extend(["analog", "usb", "bank"].map(|field| format!("input/{ch}/{field}")));
            plan.expected.insert(
                ch as u16,
                InputRouteSelectors {
                    analog: input["analog"].as_i64().context("Missing analog input")? as i32,
                    usb: input["usb"].as_i64().context("Missing live USB input")? as i32,
                    bank: 1,
                },
            );
        }
    }
    let expected: Map<_, _> = plan
        .expected
        .iter()
        .map(|(ch, route)| {
            (
                ch.to_string(),
                json!({"analog":route.analog, "usb":route.usb, "bank":route.bank}),
            )
        })
        .collect();
    let state = json!({
        "generation":generation, "expected":expected, "links":plan.links,
        "returns":returns, "live":live
    });
    Ok((plan, state))
}

impl XAirDriver {
    pub(crate) async fn soundcheck_returns(&self) -> Result<Value> {
        let mut rows = Map::new();
        for id in RETURNS {
            let strip = StripId(id);
            let review = self.return_review(strip).await?;
            let (route, revision) = self
                .return_reviews
                .lock()
                .unwrap()
                .selectors(strip)
                .context("Incomplete stereo return")?;
            ensure!(route == review.route, "Stereo return changed");
            rows.insert(
                id.to_string(),
                json!({
                    "usb_pair":route.usb_pair, "bank":route.bank, "revision":revision,
                }),
            );
        }
        Ok(Value::Object(rows))
    }

    /// Journal keys are read-only. A recovered session must re-observe the
    /// hardware values, without requiring the previous session's revisions.
    pub async fn soundcheck_return_read(&self, key: &str, state: &Value) -> Result<i32> {
        let (id, field) = key
            .strip_prefix("return/")
            .and_then(|k| k.split_once('/'))
            .context("Invalid return selector")?;
        let strip: u16 = id.parse()?;
        ensure!(
            RETURNS.contains(&strip) && matches!(field, "usb_pair" | "bank"),
            "Invalid return selector"
        );
        let route = self.return_review(StripId(strip)).await?.route;
        if !state.is_null() {
            let expected = &state["returns"][id];
            ensure!(
                expected["usb_pair"] == route.usb_pair && expected["bank"] == route.bank,
                "Stereo return changed"
            );
        }
        Ok(i32::from(if field == "usb_pair" {
            route.usb_pair
        } else {
            route.bank
        }))
    }

    /// Synchronous check for guarded selector dispatch and transport polls.
    /// The ordered observers invalidate a review even after a change and reversal.
    pub fn require_soundcheck_isolation(&self, state: &Value) -> Result<()> {
        ensure!(
            self.observes_returns()
                && self.connected.load(Ordering::Acquire)
                && state["generation"].as_u64()
                    == Some(self.connection_generation.load(Ordering::Acquire)),
            "Mixer disconnected during playback"
        );
        let cache = self.return_reviews.lock().unwrap();
        for id in RETURNS {
            let (route, revision) = cache
                .selectors(StripId(id))
                .context("Incomplete stereo return")?;
            let row = &state["returns"][id.to_string()];
            ensure!(
                row["usb_pair"] == route.usb_pair
                    && row["bank"] == route.bank
                    && row["revision"].as_u64() == Some(revision),
                "Stereo return changed. Review soundcheck routing."
            );
        }
        for (ch, revision) in state["live"]
            .as_object()
            .context("Missing live USB selectors")?
        {
            let current = self
                .preamp_scope
                .routes
                .get(ch.parse::<usize>()?)
                .context("Unknown live USB input")?
                .load(Ordering::Acquire);
            ensure!(
                revision.as_u64() == Some(current),
                "Live USB input changed. Review soundcheck routing."
            );
        }
        Ok(())
    }

    /// Validate all intended and excluded consumers before each playback start.
    /// The updated selector state now includes the confirmed journal writes.
    pub async fn verify_soundcheck_playback(&self, state: &mut Value, fresh: bool) -> Result<()> {
        self.require_soundcheck_isolation(state)?;
        // Before entry our own switches are expected to move this revision.
        // Pin it once, after the final read. Never accept a new baseline on
        // resume, including after a change and reversal while paused.
        let revision = || self.preamp_scope.changes.load(Ordering::Acquire);
        if !fresh || state.get("engaged_revision").is_some() {
            ensure!(
                state["engaged_revision"].as_u64() == Some(revision()),
                "Input routing changed. Review soundcheck routing."
            );
        }
        if fresh {
            let observed = self.soundcheck_readback().await?;
            ensure!(
                state["links"] == observed["input_links"]
                    && state["returns"] == observed["returns"],
                "Soundcheck links or stereo returns changed"
            );
            for (ch, input) in observed["inputs"]
                .as_array()
                .context("Missing inputs")?
                .iter()
                .enumerate()
            {
                let intended = &state["expected"][ch.to_string()];
                // The plan leaves a channel without an input as it is.
                ensure!(
                    (input["bank"] == 1 || input["analog"] == 18)
                        && ["analog", "usb", "bank"]
                            .iter()
                            .all(|key| input[key] == intended[key]),
                    "Soundcheck route changed on channel {}",
                    ch + 1
                );
            }
            let current = revision();
            ensure!(
                observed["route_revision"].as_u64() == Some(current)
                    && state
                        .get("engaged_revision")
                        .is_none_or(|v| v.as_u64() == Some(current)),
                "Input routing changed during playback review"
            );
            self.require_soundcheck_isolation(state)?;
            state["engaged_revision"] = current.into();
        }
        Ok(())
    }
}
