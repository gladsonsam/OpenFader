//! Sends to the mixes, the effects and the matrices.

use crate::models::{ModelFacts, ALL_MODELS, LARGE, QU32, QUPAC, QUSB};
use crate::params::{row, Codec, Key, Row, State, Vx, Wire};
use crate::strips::{self, Family};
use crate::QuDriver;
use openfader_core::params::{
    ParamChoice, ParamDefault, ParamDef, ParamKind, ParamPresentation, ParamScope, SCOPES_SEND,
};
use openfader_core::strip_key;

const TO_SEND: &[Family] = &[Family::Ch, Family::St, Family::FxRet, Family::Grp];
const TO_PAN: &[Family] = &[Family::Ch, Family::St, Family::FxRet];
const FOUR_GROUPS: u8 = QU32 | QUPAC | QUSB;
/// The matrices take the outputs, not the inputs.
const TO_MATRIX: &[Family] = &[Family::Grp, Family::Bus, Family::Main];
const PRE: f32 = 3.0;
const POST: f32 = 4.0;
const TAP: Codec = Codec::Choice(&[(0, POST), (1, PRE)]);

macro_rules! table {
    ($($send:literal $vx:literal $from:ident $models:expr;)* pan $($pan:literal $pvx:literal $pan_from:ident $pan_models:expr;)*) => {
        &[
            $(
                row(
                    concat!("send", $send, "_level"),
                    Wire::Nrpn {
                        id: 0x20,
                        vx: Vx::Keyed($vx),
                    },
                    Codec::Level,
                    $from,
                )
                .models($models),
                row(
                    concat!("send", $send, "_on"),
                    Wire::Nrpn {
                        id: 0x55,
                        vx: Vx::Keyed($vx),
                    },
                    Codec::Switch,
                    $from,
                )
                .models($models),
                row(
                    concat!("send", $send, "_tap"),
                    Wire::Nrpn {
                        id: 0x50,
                        vx: Vx::Keyed($vx),
                    },
                    TAP,
                    $from,
                )
                .models($models),
            )*
            $(
                row(
                    concat!("send", $pan, "_pan"),
                    Wire::Nrpn {
                        id: 0x16,
                        vx: Vx::Keyed($pvx),
                    },
                    Codec::Pan,
                    $pan_from,
                )
                .models($pan_models),
            )*
        ]
    };
}

pub static ROWS: &[Row] = table! {
    1 0x00 TO_SEND ALL_MODELS;
    2 0x01 TO_SEND ALL_MODELS;
    3 0x02 TO_SEND ALL_MODELS;
    4 0x03 TO_SEND ALL_MODELS;
    5 0x04 TO_SEND ALL_MODELS;
    6 0x05 TO_SEND ALL_MODELS;
    7 0x06 TO_SEND ALL_MODELS;
    8 0x10 TO_SEND ALL_MODELS;
    9 0x11 TO_SEND ALL_MODELS;
    10 0x12 TO_SEND LARGE;
    11 0x13 TO_SEND LARGE;
    12 0x0C TO_MATRIX LARGE;
    13 0x0D TO_MATRIX LARGE;
    14 0x08 TO_PAN LARGE;
    15 0x09 TO_PAN LARGE;
    16 0x0A TO_PAN FOUR_GROUPS;
    17 0x0B TO_PAN FOUR_GROUPS;
    pan
    5 0x04 TO_PAN ALL_MODELS;
    6 0x05 TO_PAN ALL_MODELS;
    7 0x06 TO_PAN ALL_MODELS;
    12 0x0C TO_MATRIX LARGE;
    13 0x0D TO_MATRIX LARGE;
    14 0x08 TO_PAN LARGE;
    15 0x09 TO_PAN LARGE;
    16 0x0A TO_PAN FOUR_GROUPS;
    17 0x0B TO_PAN FOUR_GROUPS;
};

/// The shared list of parameters ends at send 16.
pub(crate) const SEND17: [ParamDef; 4] = [
    def17("send17_level", "send17", ParamKind::Float, (-90.0, 10.0), "dB", ParamDefault::Float(-90.0)),
    def17("send17_on", "send17 on", ParamKind::Bool, (0.0, 0.0), "", ParamDefault::Bool(true)),
    def17("send17_tap", "send17 tap", ParamKind::Enum, (0.0, 5.0), "", ParamDefault::Float(POST)),
    def17("send17_pan", "send17 pan", ParamKind::Float, (-100.0, 100.0), "L/R", ParamDefault::Float(0.0)),
];

const fn def17(
    id: &'static str,
    label: &'static str,
    kind: ParamKind,
    (min, max): (f32, f32),
    unit: &'static str,
    default: ParamDefault,
) -> ParamDef {
    ParamDef { id, kind, scope: ParamScope::Channel, scopes: SCOPES_SEND, min, max, unit, default, label }
}

/// The group that a send goes to.
pub(crate) fn group_of(row: &Row, key: Key) -> Option<u8> {
    let group = key.vx.checked_sub(0x08).filter(|group| *group < 4)?;
    row.id.starts_with("send").then_some(group)
}

/// Whether the mixer uses a group as a mix, with a level for each input.
pub(crate) fn is_mix(state: &State, group: u8) -> bool {
    let mode = Key { ch: 0x68 + group, id: 0x5E, vx: 0 };
    state.values.get(&mode) == Some(&1)
}

const TAPS: &[ParamChoice] = &[
    ParamChoice {
        value: PRE,
        label: "Pre fader",
    },
    ParamChoice {
        value: POST,
        label: "Post fader",
    },
];

const fn tap(id: &'static str) -> ParamPresentation {
    ParamPresentation {
        id,
        when: None,
        choices: TAPS,
        value_labels: &[],
        limiter_value: None,
        hidden: false,
        curve: None,
    }
}

pub static PRESENTATIONS: &[ParamPresentation] = &[
    tap("send1_tap"),
    tap("send2_tap"),
    tap("send3_tap"),
    tap("send4_tap"),
    tap("send5_tap"),
    tap("send6_tap"),
    tap("send7_tap"),
    tap("send8_tap"),
    tap("send9_tap"),
    tap("send10_tap"),
    tap("send11_tap"),
    tap("send12_tap"),
    tap("send13_tap"),
    tap("send14_tap"),
    tap("send15_tap"),
    tap("send16_tap"),
    tap("send17_tap"),
];

pub struct Destination {
    pub key: String,
    pub label: String,
    pub master_key: Option<String>,
    pub stereo: bool,
}

/// Name of a mix counted from 1. The stereo ones follow the mono ones.
pub(crate) fn mix_label(mix: u16, facts: &ModelFacts) -> String {
    if mix <= facts.mono_mixes {
        return format!("Mix {mix}");
    }
    let last = facts.mono_mixes + 2 * (mix - facts.mono_mixes);
    format!("Mix {}-{last}", last - 1)
}

impl QuDriver {
    /// Where the send with this number, from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        let facts = self.model_facts();
        let mixes = facts.mono_mixes + facts.stereo_mixes;
        if send == 0 {
            return None;
        }
        if send <= mixes {
            return Some(Destination {
                key: strip_key("bus", send),
                label: mix_label(send, facts),
                master_key: None,
                stereo: send > facts.mono_mixes,
            });
        }
        let effect = send - mixes;
        if effect <= facts.fx_sends {
            return Some(Destination {
                key: strip_key("fx", effect),
                label: format!("FX {effect}"),
                master_key: Some(strip_key("fxsnd", effect)),
                stereo: false,
            });
        }
        let matrix = effect - facts.fx_sends;
        if matrix <= facts.matrices {
            return Some(Destination {
                key: strip_key("mtx", matrix),
                label: format!("Matrix {}", strips::pair(matrix)),
                master_key: None,
                stereo: true,
            });
        }
        let group = matrix - facts.matrices;
        (group <= facts.groups && self.group_is_mix(group)).then(|| Destination {
            key: strip_key("grp", group),
            label: format!("Group {}", strips::pair(group)),
            master_key: None,
            stereo: true,
        })
    }

    fn group_is_mix(&self, group: u16) -> bool {
        let guard = self.link.read().unwrap();
        guard.as_ref().is_some_and(|live| is_mix(&live.state(), (group - 1) as u8))
    }
}
