//! Guarded reads and writes of the selectors a soundcheck changes, and the
//! capture layout they produce.
use crate::{addrs::INPUT_CHANNELS, return_routing::ReturnRoute, XAirDriver};
use openfader_core::{soundcheck_selectors, MixerDriver, ParamValue, StripId};
use serde_json::Value;

/// Channels of the USB audio interface in each direction.
pub const USB_CHANNELS: u16 = 18;
const AUX: StripId = StripId(35);

/// The strips and physical sources on each USB capture track.
pub struct RecorderInventory {
    pub interface_name: String,
    pub capture_sources: Vec<String>,
    pub capture_strip_ids: Vec<Vec<u16>>,
}

pub struct SoundcheckPlan {
    pub capture_sources: Vec<String>,
    pub output_mapping: Vec<Option<usize>>,
    pub output_mask: Vec<bool>,
    pub route_changes: Vec<(String, i32)>,
    pub snapshot_keys: Vec<String>,
    pub driver_state: Value,
}

/// Stable identity of the source and tap on each track. The readback has
/// already checked the model and every selector.
fn capture_sources(readback: &Value) -> Vec<String> {
    let model = readback["model"].as_str().unwrap();
    readback["sends"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            format!(
                "xair/{model}/usb-send/source/{}/tap/{}",
                s["source"].as_i64().unwrap(),
                s["tap"].as_i64().unwrap()
            )
        })
        .collect()
}

impl XAirDriver {
    pub async fn recorder_inventory(&self) -> anyhow::Result<RecorderInventory> {
        let readback = self.soundcheck_readback().await?;
        let mut tracks: Vec<Vec<u16>> = vec![Vec::new(); usize::from(USB_CHANNELS)];
        for (strip, route) in readback["inputs"].as_array().unwrap().iter().enumerate() {
            if route["bank"] == 0 {
                for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                    if send["source"] == route["analog"] && send["tap"] == 0 {
                        tracks[track].push(strip as u16);
                    }
                }
            }
        }
        if readback["aux_bank"] == 0 {
            for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                if send["tap"] == 0 && matches!(send["source"].as_i64(), Some(16 | 17)) {
                    tracks[track].push(AUX.0);
                }
            }
        }
        for ids in &mut tracks {
            ids.sort_unstable();
        }
        Ok(RecorderInventory {
            interface_name: readback["model"].as_str().unwrap().into(),
            capture_sources: capture_sources(&readback),
            capture_strip_ids: tracks,
        })
    }

    pub async fn soundcheck_plan(&self) -> anyhow::Result<SoundcheckPlan> {
        let readback = self.soundcheck_readback().await?;
        let (preflight, mut driver_state) = super::playback_preflight(&readback)?;
        self.require_soundcheck_isolation(&driver_state)?;
        driver_state["sends"] = readback["sends"].clone();
        driver_state["aux"] = serde_json::json!([readback["aux_usb_pair"], readback["aux_bank"]]);
        Ok(SoundcheckPlan {
            capture_sources: capture_sources(&readback),
            output_mapping: preflight.output_mapping,
            output_mask: preflight.output_mask.to_vec(),
            route_changes: preflight.plan,
            snapshot_keys: preflight.keys,
            driver_state,
        })
    }

    pub async fn soundcheck_route_read(
        &self,
        key: &str,
        state: &Value,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<i32> {
        if let Some(rest) = key.strip_prefix("usb_send/") {
            let (slot, field) = rest
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("Invalid USB capture key"))?;
            let slot: usize = slot.parse()?;
            check(&[])?;
            let value = self.soundcheck_usb_selector(slot, field).await?;
            if !state.is_null() {
                anyhow::ensure!(
                    state["sends"][slot][field].as_i64() == Some(i64::from(value)),
                    "USB capture routing changed"
                );
            }
            check(&[])?;
            return Ok(value);
        }
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field {
                "usb_pair" => 0,
                "bank" => 1,
                _ => anyhow::bail!("Unknown aux selector"),
            };
            check(&[AUX])?;
            let route = self.soundcheck_aux_route().await?;
            check(&[AUX])?;
            if !state.is_null() {
                anyhow::ensure!(
                    state["aux"] == serde_json::json!(route),
                    "Aux routing changed"
                );
            }
            return Ok(route[index]);
        }
        if key.starts_with("return/") {
            check(&[])?;
            let value = self.soundcheck_return_read(key, state).await?;
            check(&[])?;
            return Ok(value);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(
                left < INPUT_CHANNELS && left.is_multiple_of(2),
                "invalid pair"
            );
            let members = [StripId(left), StripId(left + 1)];
            check(&members)?;
            let linked = matches!(
                MixerDriver::get_param(self, members[0], "link").await?,
                ParamValue::Bool(true)
            );
            check(&members)?;
            if !state.is_null() {
                anyhow::ensure!(
                    state["links"][usize::from(left / 2)].as_bool() == Some(linked),
                    "input link changed"
                );
            }
            if field == "link" {
                return Ok(i32::from(linked));
            }
            anyhow::ensure!(field == "bank" && linked, "input pair link changed");
            let a = self.input_route(members[0]).await?;
            check(&members)?;
            let b = self.input_route(members[1]).await?;
            check(&members)?;
            soundcheck_selectors::guard(state, left, [a.analog, a.usb, a.bank])?;
            soundcheck_selectors::guard(state, left + 1, [b.analog, b.usb, b.bank])?;
            anyhow::ensure!(a.bank == b.bank, "unequal pair banks");
            return Ok(a.bank);
        }
        let (channel, index) = soundcheck_selectors::parse_key(key, USB_CHANNELS)?;
        check(&[StripId(channel)])?;
        let route = self.input_route(StripId(channel)).await?;
        check(&[StripId(channel)])?;
        let route = [route.analog, route.usb, route.bank];
        soundcheck_selectors::guard(state, channel, route)?;
        Ok(route[index])
    }

    pub async fn soundcheck_route_write(
        &self,
        key: &str,
        state: &Value,
        expected: i32,
        desired: i32,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Value> {
        check(&[])?;
        self.guard_soundcheck_dependencies(state).await?;
        check(&[])?;
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field {
                "usb_pair" => 0,
                "bank" => 1,
                _ => anyhow::bail!("Unknown aux selector"),
            };
            check(&[AUX])?;
            let review = self.return_review(AUX).await?;
            let mut values = [review.route.usb_pair, review.route.bank];
            anyhow::ensure!(
                (state.is_null() || state["aux"] == serde_json::json!(values))
                    && i32::from(values[index]) == expected,
                "Aux routing conflict"
            );
            values[index] = u8::try_from(desired)?;
            let route = ReturnRoute {
                usb_pair: values[0],
                bank: values[1],
            };
            self.set_return_route_guarded(AUX, review, route, check)
                .await?;
            let mut next = state.clone();
            if !next.is_null() {
                next["aux"] = serde_json::json!(values);
                // Count only this confirmed step. A change made elsewhere
                // keeps the plan out of date, even after it is reversed.
                let row = &mut next["returns"][AUX.0.to_string()];
                let revision = row["revision"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing aux return"))?;
                *row = serde_json::json!({
                    "usb_pair": route.usb_pair,
                    "bank": route.bank,
                    "revision": revision + u64::from(route != review.route),
                });
            }
            return Ok(next);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(
                field == "bank" && left < INPUT_CHANNELS && left.is_multiple_of(2),
                "invalid pair"
            );
            anyhow::ensure!(
                self.soundcheck_route_read(key, state, check).await? == expected,
                "routing conflict"
            );
            let members = [StripId(left), StripId(left + 1)];
            let a = self.input_route(members[0]).await?;
            check(&members)?;
            let b = self.input_route(members[1]).await?;
            check(&members)?;
            soundcheck_selectors::guard(state, left, [a.analog, a.usb, a.bank])?;
            soundcheck_selectors::guard(state, left + 1, [b.analog, b.usb, b.bank])?;
            anyhow::ensure!(a.bank == expected && b.bank == expected, "routing conflict");
            let guarded = |ids: &[StripId]| {
                check(ids)?;
                if !state.is_null() && desired == 1 {
                    self.require_soundcheck_isolation(state)?;
                }
                Ok(())
            };
            self.set_linked_input_bank_guarded(members[0], [a, b], desired, &guarded)
                .await?;
            check(&members)?;
            let updated = soundcheck_selectors::update(state, left, [a.analog, a.usb, desired]);
            return Ok(soundcheck_selectors::update(
                &updated,
                left + 1,
                [b.analog, b.usb, desired],
            ));
        }
        let (channel, index) = soundcheck_selectors::parse_key(key, USB_CHANNELS)?;
        let member = StripId(channel);
        check(&[member])?;
        anyhow::ensure!(
            state.is_null() || state["live"][channel.to_string()].is_null(),
            "Reserved live USB inputs cannot be changed by playback"
        );
        let route = self.input_route(member).await?;
        check(&[member])?;
        let values = [route.analog, route.usb, route.bank];
        soundcheck_selectors::guard(state, channel, values)?;
        anyhow::ensure!(values[index] == expected, "routing conflict");
        let mut next = route;
        match index {
            0 => next.analog = desired,
            1 => next.usb = desired,
            _ => next.bank = desired,
        };
        let guarded = |ids: &[StripId]| {
            check(ids)?;
            // Closing playback must remain possible after an observed
            // reversal. Recovery uses the journal's physical values.
            if !state.is_null()
                && ((index == 2 && desired == 1) || (index == 1 && desired == route.analog))
            {
                self.require_soundcheck_isolation(state)?;
            }
            Ok(())
        };
        self.set_input_route_guarded(member, route, next, &guarded)
            .await?;
        check(&[member])?;
        let actual = self.input_route(member).await?;
        check(&[member])?;
        anyhow::ensure!(actual == next, "selector readback mismatch");
        Ok(soundcheck_selectors::update(
            state,
            channel,
            [next.analog, next.usb, next.bank],
        ))
    }
}
