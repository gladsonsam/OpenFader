//! Direct input controls on a linked pair. Firmware 1.20 couples both Aux
//! and FX send levels and taps independently of the LR fader/mute preference.
mod sends;
use super::*;
use openfader_core::params::LinkedControl;
use std::{sync::atomic::Ordering, time::Duration};

impl XAirDriver {
    pub fn linked_control(&self, param: &str) -> Option<LinkedControl> {
        if !self.known_model() {
            return None;
        }
        match param {
            "name" | "pan" | "gate_key_src" | "comp_key_src" => Some(LinkedControl::Independent),
            "color" => Some(LinkedControl::Shared),
            p if matches!(p, "fader" | "mute" | "lr_assign")
                || inbound::DCA_ASSIGN_IDS.contains(&p) =>
            {
                Some(LinkedControl::Policy {
                    target: "link_policies",
                    control: "fdrmute",
                    shared: 1.0,
                    independent: 0.0,
                })
            }
            // Both assignments and weights follow the pair regardless of
            // the preamp, EQ, dynamics or fader/mute link preferences.
            "automix_group" | "automix_weight" => Some(LinkedControl::Shared),
            p if p.starts_with("eq") && !self.linked_edit_fields(p).is_empty() => {
                Some(LinkedControl::Policy {
                    target: "link_policies",
                    control: "eq",
                    shared: 1.0,
                    independent: 0.0,
                })
            }
            p if !self.linked_edit_fields(p).is_empty() => Some(LinkedControl::Policy {
                target: "link_policies",
                control: "dyn",
                shared: 1.0,
                independent: 0.0,
            }),
            p if preamp::stage::FIELDS.contains(&p) => Some(LinkedControl::Policy {
                target: "link_policies",
                control: "preamp",
                shared: 1.0,
                independent: 0.0,
            }),
            p if self.send_edit_fields(p).is_some() => Some(if p.ends_with("_pan") {
                LinkedControl::Independent
            } else {
                LinkedControl::Shared
            }),
            _ => None,
        }
    }

    /// No additional wire reads in gesture admission. Unknown or stale
    /// evidence must never grant permission to edit just one input.
    fn shared_input(&self, strip: StripId, param: &str) -> Option<bool> {
        let coupling = self.linked_control(param)?;
        let (pair, _) = assignments::channel_link_address(strip).ok()?;
        let (at, linked) = self.link_cache.lock().unwrap()[pair]?;
        if at.elapsed() > Duration::from_secs(5) {
            return None;
        }
        if !linked {
            return Some(false);
        }
        match coupling {
            LinkedControl::Independent => Some(false),
            LinkedControl::Shared => Some(true),
            LinkedControl::Policy { control, .. } => {
                let index = link_policy::IDS.iter().position(|id| *id == control)?;
                let cache = self.link_policy_cache.lock().unwrap();
                let (at, shared) = cache[index].1?;
                (self.link_policy_pending.load(Ordering::Acquire) & (1 << index) == 0
                    && at.elapsed() <= Duration::from_secs(5))
                .then_some(shared)
            }
        }
    }

    pub(super) fn direct_control_members(
        &self,
        strip: StripId,
        param: &str,
    ) -> anyhow::Result<Vec<StripId>> {
        // This legacy read alias collapses X and Y. An interactive write
        // through it would rewrite the whole block, including the weight,
        // outside the reviewed group and linked-peer checks.
        anyhow::ensure!(
            param != "automix_on",
            "Use the reviewed automix group control."
        );
        // Routing preflight addresses one selector. The guarded writer
        // resolves and authorizes actual peers and physical listeners.
        if param == "source" && self.known_model() {
            return Ok(vec![strip]);
        }
        if param.ends_with("_pan") && self.send_edit_fields(param).is_some() {
            return Ok(vec![strip]);
        }
        // These never follow the pair, whatever its link preferences say.
        if matches!(self.linked_control(param), Some(LinkedControl::Independent)) {
            return Ok(vec![strip]);
        }
        if (matches!(param, "fader" | "mute") || self.input_stage_guard(param).is_some())
            && self.shared_input(strip, param) == Some(false)
        {
            return Ok(vec![strip]);
        }
        self.stereo_control_members(strip, param)
    }

    /// Peers are independently read after dispatch. The addressed strip's
    /// response is never copied into another strip's verified cache.
    pub fn linked_readbacks(&self, strip: StripId, param: &str) -> Vec<(StripId, String)> {
        if self.linked_control(param).is_none() {
            return vec![];
        }
        let mut peers = Vec::new();
        let shared = self.shared_input(strip, param) == Some(true);
        let partner = StripId(strip.0 ^ 1);
        if shared {
            peers.push((partner, param.to_owned()));
        }
        if let Ok((slot, leaf @ ("level" | "tap" | "grpon"))) = generic_send(param) {
            let pair = usize::from((slot - 1) / 2);
            if slot <= mix::AUX_SENDS
                && self.bus_link_pending.load(Ordering::Acquire) & (1 << pair) == 0
                && self.bus_link_cache.lock().unwrap()[pair]
                    .1
                    .is_some_and(|(at, linked)| linked && at.elapsed() <= Duration::from_secs(5))
            {
                let field = format!("send{}_{leaf}", ((slot - 1) ^ 1) + 1);
                peers.push((strip, field.clone()));
                if shared {
                    peers.push((partner, field));
                }
            }
        }
        peers
    }
}
