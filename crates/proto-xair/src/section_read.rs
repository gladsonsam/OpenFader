//! Read a whole section of a strip at once. The mixer answers a section
//! address with every value in it, so one reply replaces up to 14 reads.
use super::*;

/// Source, preamp and input controls of all channels. A preamp value counts
/// only for the source it was read with, so these are read together.
const PREAMPS: &str = "preamps";
const PREAMP_IDS: [&str; 10] = [
    "source",
    "gain",
    "phantom",
    "xair:preamp_state",
    preamp::stage::ID,
    "trim",
    "polarity",
    "rtnsw",
    "hpf_on",
    "hpf_freq",
];

/// The section address that holds `param`, relative to the strip.
fn suffix(param: &str) -> Option<String> {
    Some(
        match param {
            "fader" | "mute" | "pan" | "lr_assign" => "mix",
            "name" | "color" | "usbreturn" => "config",
            "insert_on" | "insert_sel" => "insert",
            "automix_on" | "automix_group" | "automix_weight" => "automix",
            "_mg1" | "_mg2" | "_mg3" | "_mg4" => "grp",
            p if p.starts_with("dca") => "grp",
            "gate_gr" | "comp_gr" | "eq_on" => return None,
            p if p.starts_with("gate_filter_") => "gate/filter",
            p if p.starts_with("gate_") => "gate",
            p if p.starts_with("comp_filter_") => "dyn/filter",
            p if p.starts_with("comp_") => "dyn",
            p if p.starts_with("eq") => return Some(format!("eq/{}", eq_leaf(p).ok()?.0)),
            p if p.starts_with("aux") => {
                return Some(format!("mix/{:02}", mix::aux_slot(aux_send(p).ok()?).ok()?))
            }
            p if p.starts_with("fx") => {
                return Some(format!("mix/{:02}", mix::fx_slot(fx_send(p).ok()?).ok()?))
            }
            p if p.starts_with("send") => {
                return Some(format!("mix/{:02}", generic_send(p).ok()?.0))
            }
            _ => return None,
        }
        .into(),
    )
}

impl XAirDriver {
    /// Section that answers `param` together with its neighbours. `None`
    /// keeps the single read.
    pub fn param_section(&self, strip: StripId, param: &str) -> Option<String> {
        if !self.known_model() {
            return None;
        }
        match param {
            "_mute_group" => return Some("/config/mute".into()),
            _ if strip.0 < addrs::INPUT_CHANNELS && PREAMP_IDS.contains(&param) => {
                return Some(PREAMPS.into())
            }
            _ => {}
        }
        let (kind, root) = strip_root(strip.0).ok()?;
        // A DCA keeps its level and mute directly under its own address.
        if kind == openfader_core::StripKind::Dca && matches!(param, "fader" | "mute") {
            return Some(root);
        }
        Some(format!("{root}/{}", suffix(param)?))
    }

    /// Values of one section from [`Self::param_section`]. A value the reply
    /// does not hold is left out, and the caller reads it by itself.
    pub async fn read_section(
        &self,
        section: &str,
    ) -> anyhow::Result<Vec<(u16, &'static str, ParamValue)>> {
        if section == PREAMPS {
            return self.load_preamps().await;
        }
        let reply = self.live_session().await?.query(section).await?;
        if let Some(strip) = section
            .strip_suffix("/automix")
            .and_then(strip_of_root)
        {
            let (group, weight) = automix::automix_group_from_msg(&reply)?;
            return Ok(vec![
                (strip, "automix_on", ParamValue::Bool(group != 0)),
                (strip, "automix_group", ParamValue::Float(group as f32)),
                (strip, "automix_weight", ParamValue::Float(weight)),
            ]);
        }
        Ok(parse_inbound(&reply))
    }
}
