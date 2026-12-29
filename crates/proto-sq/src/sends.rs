//! Sends to the auxes, the FX sends and the matrices.

use crate::models::ModelFacts;
use crate::params::{row, Codec, MidiField, Row, Wire};
use crate::strips::Family;
use crate::SqDriver;
use openfader_core::params::{ParamDefault, ParamDef, ParamKind, ParamScope};
use openfader_core::{strip_key, StripKind};

const SOURCE_FAMILIES: &[Family] = &[Family::Ch, Family::St, Family::FxRet, Family::Grp];
const MATRIX_FAMILIES: &[Family] = &[Family::Grp, Family::Bus, Family::Main];
const MATRIX_SCOPES: &[StripKind] =
    &[StripKind::Custom("grp"), StripKind::Bus, StripKind::Main];

macro_rules! send_rows {
    ($($send:literal $families:expr;)*) => {
        &[
            $(
                row(
                    concat!("send", $send, "_level"),
                    Wire::Midi(MidiField::SendLevel($send)),
                    Codec::Level,
                    $families,
                ),
                row(
                    concat!("send", $send, "_on"),
                    Wire::Midi(MidiField::SendOn($send)),
                    Codec::Switch,
                    $families,
                ),
            )*
        ]
    };
}

macro_rules! pan_rows {
    ($($send:literal $families:expr;)*) => {
        &[
            $(
                row(
                    concat!("send", $send, "_pan"),
                    Wire::Midi(MidiField::SendPan($send)),
                    Codec::Pan,
                    $families,
                ),
            )*
        ]
    };
}

pub static ROWS: &[Row] = send_rows! {
    1 SOURCE_FAMILIES;
    2 SOURCE_FAMILIES;
    3 SOURCE_FAMILIES;
    4 SOURCE_FAMILIES;
    5 SOURCE_FAMILIES;
    6 SOURCE_FAMILIES;
    7 SOURCE_FAMILIES;
    8 SOURCE_FAMILIES;
    9 SOURCE_FAMILIES;
    10 SOURCE_FAMILIES;
    11 SOURCE_FAMILIES;
    12 SOURCE_FAMILIES;
    13 SOURCE_FAMILIES;
    14 SOURCE_FAMILIES;
    15 SOURCE_FAMILIES;
    16 SOURCE_FAMILIES;
    17 MATRIX_FAMILIES;
    18 MATRIX_FAMILIES;
    19 MATRIX_FAMILIES;
};

pub static PAN_ROWS: &[Row] = pan_rows! {
    1 SOURCE_FAMILIES;
    2 SOURCE_FAMILIES;
    3 SOURCE_FAMILIES;
    4 SOURCE_FAMILIES;
    5 SOURCE_FAMILIES;
    6 SOURCE_FAMILIES;
    7 SOURCE_FAMILIES;
    8 SOURCE_FAMILIES;
    9 SOURCE_FAMILIES;
    10 SOURCE_FAMILIES;
    11 SOURCE_FAMILIES;
    12 SOURCE_FAMILIES;
    17 MATRIX_FAMILIES;
    18 MATRIX_FAMILIES;
    19 MATRIX_FAMILIES;
};

macro_rules! matrix_defs {
    ($($send:literal),*) => {
        &[
            $(
                ParamDef {
                    id: concat!("send", $send, "_level"),
                    kind: ParamKind::Float,
                    scope: ParamScope::Channel,
                    scopes: MATRIX_SCOPES,
                    min: -90.0,
                    max: 10.0,
                    unit: "dB",
                    default: ParamDefault::Float(-90.0),
                    label: concat!("send", $send),
                },
                ParamDef {
                    id: concat!("send", $send, "_on"),
                    kind: ParamKind::Bool,
                    scope: ParamScope::Channel,
                    scopes: MATRIX_SCOPES,
                    min: 0.0,
                    max: 0.0,
                    unit: "",
                    default: ParamDefault::Bool(true),
                    label: concat!("send", $send, " on"),
                },
                ParamDef {
                    id: concat!("send", $send, "_pan"),
                    kind: ParamKind::Float,
                    scope: ParamScope::Channel,
                    scopes: MATRIX_SCOPES,
                    min: -100.0,
                    max: 100.0,
                    unit: "L/R",
                    default: ParamDefault::Float(0.0),
                    label: concat!("send", $send, " pan"),
                },
            )*
        ]
    };
}

/// Definitions of the matrix sends beyond the shared table.
pub static DEFS: &[ParamDef] = matrix_defs!(17, 18, 19);

#[derive(Clone, Debug)]
pub struct Destination {
    pub key: String,
    pub label: String,
    pub master_key: Option<String>,
    pub stereo: bool,
}

impl SqDriver {
    /// Where the send with this number, from 1, goes.
    pub fn destination(&self, send: u16) -> Option<Destination> {
        let facts: &ModelFacts = self.model_facts();
        if send == 0 {
            return None;
        }
        if send <= facts.mixes {
            return Some(Destination {
                key: strip_key("bus", send),
                label: format!("Aux {send}"),
                master_key: None,
                stereo: false,
            });
        }
        let after_mixes = send - facts.mixes;
        if after_mixes <= facts.fx_sends {
            return Some(Destination {
                key: strip_key("fx", after_mixes),
                label: format!("FX {after_mixes}"),
                master_key: Some(strip_key("fxsnd", after_mixes)),
                stereo: false,
            });
        }
        let matrix = after_mixes - facts.fx_sends;
        (matrix <= facts.matrices).then(|| Destination {
            key: strip_key("mtx", matrix),
            label: format!("Mtx {matrix}"),
            master_key: None,
            stereo: false,
        })
    }
}
