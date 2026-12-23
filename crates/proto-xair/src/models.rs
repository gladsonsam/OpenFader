//! Physical facts for each X Air and M Air console.
//!
//! All six models share one DSP and one OSC address tree. They differ in
//! connectors. A model string says what was plugged in; it does not prove that
//! a feature was checked on that hardware.

use openfader_core::{FaderGrid, FaderRounding};

/// What the USB port does. No model offers both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbPort {
    /// 18x18 audio interface to a computer.
    Interface,
    /// Stereo recorder and player on a USB stick.
    Storage,
}

/// What the console does with a new date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Calendar {
    /// Dates the files on a USB stick.
    Used,
    Ignored,
    /// No evidence for this model.
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelFacts {
    pub name: &'static str,
    /// Input channels with a connector, counted from channel 1. The desk still
    /// answers `/ch/01` to `/ch/16` on every model.
    pub inputs: u16,
    /// Preamps with remote gain and phantom power, counted from input 1.
    pub mic_preamps: u16,
    pub aux_outputs: u16,
    pub ultranet: bool,
    pub usb: UsbPort,
    /// OpenFader may switch USB routing for virtual soundcheck. Set it only
    /// after a review of that model, never because a sibling has it.
    pub soundcheck_routing: bool,
    pub(crate) calendar: Calendar,
}

const fn full(name: &'static str, soundcheck_routing: bool, calendar: Calendar) -> ModelFacts {
    ModelFacts {
        name,
        inputs: 16,
        mic_preamps: 16,
        aux_outputs: 6,
        ultranet: true,
        usb: UsbPort::Interface,
        soundcheck_routing,
        calendar,
    }
}

const fn twelve(name: &'static str) -> ModelFacts {
    ModelFacts {
        name,
        inputs: 12,
        mic_preamps: 4,
        aux_outputs: 2,
        ultranet: false,
        usb: UsbPort::Storage,
        soundcheck_routing: false,
        calendar: Calendar::Used,
    }
}

static XR18: ModelFacts = full("XR18", true, Calendar::Ignored);
static X18: ModelFacts = full("X18", false, Calendar::Ignored);
static MR18: ModelFacts = full("MR18", true, Calendar::Unknown);
static XR16: ModelFacts = ModelFacts {
    name: "XR16",
    inputs: 16,
    mic_preamps: 8,
    aux_outputs: 4,
    ultranet: false,
    usb: UsbPort::Storage,
    soundcheck_routing: false,
    calendar: Calendar::Used,
};
static XR12: ModelFacts = twelve("XR12");
static MR12: ModelFacts = twelve("MR12");

/// Every model, in the order people choose from.
pub static ALL: [&ModelFacts; 6] = [&XR18, &X18, &MR18, &XR16, &XR12, &MR12];

/// Facts for the model string in an `/info` reply. Later hardware can append
/// `V2` or `W` for its network and USB modules; the protocol is the same.
pub fn facts(model: &str) -> Option<&'static ModelFacts> {
    let name: String = model
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_lowercase();
    let base = name
        .strip_suffix("v2")
        .or_else(|| name.strip_suffix('w'))
        .unwrap_or(&name);
    Some(match base {
        "xr18" => &XR18,
        "x18" => &X18,
        "mr18" => &MR18,
        "xr16" => &XR16,
        "xr12" => &XR12,
        "mr12" => &MR12,
        _ => return None,
    })
}

/// Facts for a console before it connects.
pub(crate) fn offline() -> &'static ModelFacts {
    &XR18
}

/// Stored file format names. Saved libraries use them, so they keep the name of
/// the first supported model although every model shares the format.
pub(crate) const SCENE_FORMAT: &str = "xr18-scn";
pub(crate) const CHANNEL_FORMAT: &str = "xr18-chn";

impl ModelFacts {
    /// The stereo aux input exists beside the 16 mic preamps. The other models
    /// use the same source numbers for their USB player.
    pub fn aux_input(&self) -> bool {
        self.usb_audio()
    }

    /// A mic preamp with remote gain and phantom power feeds this analog
    /// source. Line inputs and the stereo source have none.
    pub(crate) fn has_mic_preamp(&self, source: i32) -> bool {
        (0..i32::from(self.mic_preamps)).contains(&source)
    }

    /// USB return sources, USB trim and the USB interface mode exist.
    pub fn usb_audio(&self) -> bool {
        self.usb == UsbPort::Interface
    }
}

pub(crate) fn soundcheck_routing(model: &str) -> bool {
    facts(model).is_some_and(|m| m.soundcheck_routing)
}

/// Why soundcheck routing is refused, for a model where it is off.
pub(crate) fn soundcheck_refusal(model: &str) -> &'static str {
    if facts(model).is_some_and(ModelFacts::usb_audio) {
        "Soundcheck routing is not tested on this model"
    } else {
        "This model has no configured multichannel USB audio interface"
    }
}

/// Firmware is shared by all models, so its behaviour is keyed by version.
/// 1.20 was measured on a desk: it truncates a fader write. The evidence for
/// 1.26 is a simulator that was measured on a 1.26 desk: it rounds to the
/// nearest step. Other versions are unmeasured.
pub(crate) fn fader_grid(firmware: &str) -> Option<FaderGrid> {
    let rounding = match firmware {
        "1.20" => FaderRounding::Truncate(crate::mix::FADER_WRITE_SCALE),
        "1.26" => FaderRounding::Nearest,
        _ => return None,
    };
    Some(FaderGrid {
        intervals: crate::mix::FADER_INTERVALS,
        rounding,
    })
}

/// Firmware whose meter slots were checked against an XR18. The slot order is
/// the same in both; they differ in which slots were checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeterLayout {
    /// Outputs and USB returns, one signal at a time.
    V120,
    /// Every slot, as recorded by the simulator project.
    V126,
}

/// Meters still work on other firmware, but their lanes are marked uncertain.
pub(crate) fn meter_layout(firmware: &str) -> Option<MeterLayout> {
    match firmware {
        "1.20" => Some(MeterLayout::V120),
        "1.26" => Some(MeterLayout::V126),
        _ => None,
    }
}

/// 1.20 takes the RTA source and position in one write to their parent. That
/// form is unmeasured elsewhere, so other firmware gets the two documented leaves.
pub(crate) fn combined_rta_write(firmware: &str) -> bool {
    firmware == "1.20"
}

/// When switching a bus link on copies a setting from the odd to the even bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkCopy {
    Never,
    Always,
    /// With the EQ, dynamics or fader and mute link preference.
    Eq,
    Dynamics,
    Fader,
}

/// The bus settings that firmware versions treat differently. Everything else
/// is the same in both and stands in `bus_link`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BusLinkRules {
    pub key_source: LinkCopy,
    pub key_filter: LinkCopy,
    pub insert_on: LinkCopy,
    /// LR assign, DCA and mute groups.
    pub assignments: LinkCopy,
    /// Sends of the aux and FX returns. Channel sends are always copied.
    pub return_sends: LinkCopy,
    /// What the review says stays separate.
    pub separate: &'static str,
}

/// Measured on an XR18 with firmware 1.20 on 2026-12-22. Solo was
/// not measured.
static BUS_LINK_120: BusLinkRules = BusLinkRules {
    key_source: LinkCopy::Never,
    key_filter: LinkCopy::Always,
    insert_on: LinkCopy::Dynamics,
    assignments: LinkCopy::Fader,
    return_sends: LinkCopy::Never,
    separate: "Names, insert slots, key sources and return sends stay separate.",
};

/// From a simulator that was measured on a 1.26 desk. Its project reports the
/// sends from a user and did not measure the key source, key filter or insert
/// of a bus.
static BUS_LINK_126: BusLinkRules = BusLinkRules {
    key_source: LinkCopy::Dynamics,
    key_filter: LinkCopy::Dynamics,
    insert_on: LinkCopy::Never,
    assignments: LinkCopy::Always,
    return_sends: LinkCopy::Always,
    separate: "Names and inserts stay separate.",
};

/// Other firmware is unmeasured. Its link is switched without a review.
pub(crate) fn bus_link_rules(firmware: &str) -> Option<&'static BusLinkRules> {
    match firmware {
        "1.20" => Some(&BUS_LINK_120),
        "1.26" => Some(&BUS_LINK_126),
        _ => None,
    }
}

/// What a full reset changes is known. The evidence is the 1.26 simulator.
pub(crate) fn known_reset(firmware: &str) -> bool {
    firmware == "1.26"
}
