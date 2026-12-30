//! Parameter table of the StudioLive.
//!
//! Every read, write and incoming state key goes through [`rows`]. Adding a
//! control means adding one row to the part it belongs to; capabilities,
//! scopes and family extras follow from the rows.
use crate::groups;
use crate::law;
use crate::models::Facts;
use crate::strips::{self, Family};
use crate::wire::{self, Value};
use anyhow::{anyhow, bail, ensure};
pub use openfader_core::params::{ParamDef, ParamKindRange, ParamPresentation, ParamSwatch};
use openfader_core::{ParamValue, StripId, StripKind};
use std::collections::HashMap;
use std::sync::OnceLock;

pub(crate) type State = HashMap<String, Value>;

/// Palette offered for channel colours. The mixer takes any RGBA value.
pub const COLOR_MAX: f32 = 11.0;
const COLOR_RGBA: [[u8; 4]; 12] = [
    [0, 0, 0, 0],
    [255, 255, 255, 255],
    [200, 200, 200, 255],
    [128, 128, 128, 255],
    [220, 70, 70, 255],
    [230, 140, 60, 255],
    [225, 205, 90, 255],
    [90, 180, 100, 255],
    [70, 180, 180, 255],
    [70, 130, 210, 255],
    [150, 100, 190, 255],
    [220, 120, 170, 255],
];

pub static COLOR_SWATCHES: [ParamSwatch; 12] = [
    ParamSwatch {
        value: 0.0,
        label: "None",
        rgb: None,
    },
    ParamSwatch {
        value: 1.0,
        label: "White",
        rgb: Some(0xff_ffff),
    },
    ParamSwatch {
        value: 2.0,
        label: "Light gray",
        rgb: Some(0xc8_c8c8),
    },
    ParamSwatch {
        value: 3.0,
        label: "Gray",
        rgb: Some(0x80_8080),
    },
    ParamSwatch {
        value: 4.0,
        label: "Red",
        rgb: Some(0xdc_4646),
    },
    ParamSwatch {
        value: 5.0,
        label: "Orange",
        rgb: Some(0xe6_8c3c),
    },
    ParamSwatch {
        value: 6.0,
        label: "Yellow",
        rgb: Some(0xe1_cd5a),
    },
    ParamSwatch {
        value: 7.0,
        label: "Green",
        rgb: Some(0x5a_b464),
    },
    ParamSwatch {
        value: 8.0,
        label: "Teal",
        rgb: Some(0x46_b4b4),
    },
    ParamSwatch {
        value: 9.0,
        label: "Blue",
        rgb: Some(0x46_82d2),
    },
    ParamSwatch {
        value: 10.0,
        label: "Purple",
        rgb: Some(0x96_64be),
    },
    ParamSwatch {
        value: 11.0,
        label: "Pink",
        rgb: Some(0xdc_78aa),
    },
];

fn nearest_color_index(rgba: [u8; 4]) -> usize {
    let mut best = 0;
    let mut best_distance = u64::MAX;
    for (index, candidate) in COLOR_RGBA.iter().enumerate() {
        let distance: u64 = candidate
            .iter()
            .zip(rgba.iter())
            .map(|(a, b)| {
                let diff = i64::from(*a) - i64::from(*b);
                (diff * diff) as u64
            })
            .sum();
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Raw normalized position 0..1.
    Position,
    /// Wire 0/1 as a bool.
    Switch,
    /// Pan wire 0..1 to -100..100.
    Pan,
    /// Send level wire 0..1 to the send dB range.
    SendLevel,
    /// Preamp gain wire 0..1 to 0..60 dB.
    Gain,
    /// High-pass wire 0..1 to 24..1008 Hz.
    Hpf,
    /// Delay wire 0..1 to 0..85 ms.
    Delay,
    /// Palette index of an arbitrary packed RGBA colour.
    Color,
    /// Text as stored.
    Text,
    /// Read-only input source number as a label.
    Source,
    /// EQ gain wire 0..1 to -15..15 dB.
    EqGain,
    /// EQ frequency wire 0..1 to 36..18000 Hz.
    EqFreq,
    /// EQ Q wire 0..1 to 0.1..10.
    EqQ,
    /// EQ filter type of the standard model.
    EqType,
    /// Bell-only EQ filter type.
    EqTypeBell,
    GateThreshold,
    GateRange,
    GateAttack,
    GateRelease,
    CompThreshold,
    CompMakeup,
    CompRatio,
    CompAttack,
    CompRelease,
    LimiterThreshold,
    KeyFilter,
    SoftKnee,
}

fn number(value: &Value) -> anyhow::Result<f64> {
    match value {
        Value::Number(number) if number.is_finite() => Ok(*number),
        Value::Number(_) => bail!("studiolive: value is not finite"),
        _ => bail!("studiolive: expected a number"),
    }
}

fn position(value: &Value) -> anyhow::Result<f32> {
    let number = number(value)?;
    ensure!(
        (0.0..=1.0).contains(&number),
        "studiolive: position {number} out of range 0..1"
    );
    Ok(number as f32)
}

fn float_in(value: &ParamValue, min: f32, max: f32) -> anyhow::Result<f32> {
    let ParamValue::Float(number) = value else {
        bail!("studiolive: expected a number");
    };
    ensure!(
        number.is_finite() && *number >= min && *number <= max,
        "studiolive: {number} out of range {min}..{max}"
    );
    Ok(*number)
}

impl Codec {
    pub fn decode(&self, value: &Value) -> anyhow::Result<ParamValue> {
        match self {
            Codec::Position => Ok(ParamValue::Float(position(value)?)),
            Codec::Switch => {
                let number = number(value)?;
                match number {
                    0.0 => Ok(ParamValue::Bool(false)),
                    1.0 => Ok(ParamValue::Bool(true)),
                    _ => bail!("studiolive: switch value {number} out of range 0..1"),
                }
            }
            Codec::Pan => Ok(ParamValue::Float(law::pan_from_position(position(value)?))),
            Codec::SendLevel => Ok(ParamValue::Float(law::send_db(position(value)?))),
            Codec::Gain => Ok(ParamValue::Float(law::gain_db(position(value)?))),
            Codec::Hpf => Ok(ParamValue::Float(law::hpf_hz(position(value)?))),
            Codec::Delay => Ok(ParamValue::Float(law::delay_ms(position(value)?))),
            Codec::Color => {
                let rgba = match value {
                    Value::Color(rgba) => *rgba,
                    Value::Number(number) if number.is_finite() => {
                        ensure!(
                            number.fract() == 0.0
                                && *number >= 0.0
                                && *number <= f64::from(u32::MAX),
                            "studiolive: colour value out of range"
                        );
                        (*number as u32).to_le_bytes()
                    }
                    _ => bail!("studiolive: colour requires a number or colour bytes"),
                };
                Ok(ParamValue::Float(nearest_color_index(rgba) as f32))
            }
            Codec::Text => match value {
                Value::Text(text) => Ok(ParamValue::Text(text.clone())),
                _ => bail!("studiolive: expected text"),
            },
            Codec::Source => {
                Ok(ParamValue::Text(
                    match (position(value)? * 3.0).round() as u8 {
                        0 => "Local",
                        1 => "Stage Box",
                        2 => "USB",
                        _ => "SD Card",
                    }
                    .to_string(),
                ))
            }
            Codec::EqGain => Ok(ParamValue::Float(law::eq_gain_db(position(value)?))),
            Codec::EqFreq => Ok(ParamValue::Float(law::eq_freq_hz(position(value)?))),
            Codec::EqQ => Ok(ParamValue::Float(law::eq_q(position(value)?))),
            Codec::EqType => Ok(ParamValue::Float(law::eq_type_from_position(position(
                value,
            )?)?)),
            Codec::EqTypeBell => {
                let shape = law::eq_type_from_position(position(value)?)?;
                ensure!(
                    (shape - 2.0).abs() < 0.01,
                    "studiolive: this EQ band only supports a bell filter"
                );
                Ok(ParamValue::Float(shape))
            }
            Codec::GateThreshold => Ok(ParamValue::Float(law::gate_threshold_db(position(value)?))),
            Codec::GateRange => Ok(ParamValue::Float(law::gate_range_db(position(value)?))),
            Codec::GateAttack => Ok(ParamValue::Float(law::gate_attack_ms(position(value)?))),
            Codec::GateRelease => Ok(ParamValue::Float(law::gate_release_ms(position(value)?))),
            Codec::CompThreshold => Ok(ParamValue::Float(law::comp_threshold_db(position(value)?))),
            Codec::CompMakeup => Ok(ParamValue::Float(law::comp_makeup_db(position(value)?))),
            Codec::CompRatio => Ok(ParamValue::Float(law::comp_ratio(position(value)?))),
            Codec::CompAttack => Ok(ParamValue::Float(law::comp_attack_ms(position(value)?))),
            Codec::CompRelease => Ok(ParamValue::Float(law::comp_release_ms(position(value)?))),
            Codec::LimiterThreshold => Ok(ParamValue::Float(law::limiter_threshold_db(position(
                value,
            )?))),
            Codec::KeyFilter => Ok(ParamValue::Float(law::keyfilter_hz(position(value)?))),
            Codec::SoftKnee => {
                let number = number(value)?;
                match number {
                    0.0 => Ok(ParamValue::Float(0.0)),
                    1.0 => Ok(ParamValue::Float(1.0)),
                    _ => bail!("studiolive: knee value {number} out of range 0..1"),
                }
            }
        }
    }

    pub fn encode(&self, value: &ParamValue) -> anyhow::Result<Value> {
        match self {
            Codec::Position => Ok(Value::Number(f64::from(float_in(value, 0.0, 1.0)?))),
            Codec::Switch => {
                let ParamValue::Bool(on) = value else {
                    bail!("studiolive: expected a switch");
                };
                Ok(Value::Number(if *on { 1.0 } else { 0.0 }))
            }
            Codec::Pan => {
                let ParamValue::Float(pan) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::pan_to_position(*pan)?)))
            }
            Codec::SendLevel => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::send_position(*db)?)))
            }
            Codec::Gain => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::gain_position(*db)?)))
            }
            Codec::Hpf => {
                let ParamValue::Float(hz) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::hpf_position(*hz)?)))
            }
            Codec::Delay => {
                let ParamValue::Float(ms) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::delay_position(*ms)?)))
            }
            Codec::Color => {
                let ParamValue::Float(index) = value else {
                    bail!("studiolive: colour requires a number");
                };
                ensure!(
                    index.is_finite() && index.fract() == 0.0 && (0.0..=COLOR_MAX).contains(index),
                    "studiolive: colour {index} is not a palette entry"
                );
                let index = *index as usize;
                let rgba = *COLOR_RGBA
                    .get(index)
                    .ok_or_else(|| anyhow!("studiolive: colour {index} is not a palette entry"))?;
                Ok(Value::Color(rgba))
            }
            Codec::Text => {
                let ParamValue::Text(text) = value else {
                    bail!("studiolive: expected text");
                };
                ensure!(
                    text.len() <= wire::MAX_TEXT_BYTES,
                    "studiolive: text is too long"
                );
                Ok(Value::Text(text.clone()))
            }
            Codec::Source => bail!("studiolive: input source is read only"),
            Codec::EqGain => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::eq_gain_position(*db)?)))
            }
            Codec::EqFreq => {
                let ParamValue::Float(hz) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::eq_freq_position(*hz)?)))
            }
            Codec::EqQ => {
                let ParamValue::Float(q) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::eq_q_position(*q)?)))
            }
            Codec::EqType => {
                let ParamValue::Float(shape) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::eq_type_position(*shape)?)))
            }
            Codec::EqTypeBell => {
                let ParamValue::Float(shape) = value else {
                    bail!("studiolive: expected a number");
                };
                ensure!(
                    (*shape - 2.0).abs() < 0.01,
                    "studiolive: this EQ band only supports a bell filter"
                );
                Ok(Value::Number(f64::from(law::eq_type_position(*shape)?)))
            }
            Codec::GateThreshold => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::gate_threshold_position(*db)?)))
            }
            Codec::GateRange => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::gate_range_position(*db)?)))
            }
            Codec::GateAttack => {
                let ParamValue::Float(ms) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::gate_attack_position(*ms)?)))
            }
            Codec::GateRelease => {
                let ParamValue::Float(ms) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::gate_release_position(*ms)?)))
            }
            Codec::CompThreshold => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::comp_threshold_position(*db)?)))
            }
            Codec::CompMakeup => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::comp_makeup_position(*db)?)))
            }
            Codec::CompRatio => {
                let ParamValue::Float(ratio) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::comp_ratio_position(*ratio)?)))
            }
            Codec::CompAttack => {
                let ParamValue::Float(ms) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::comp_attack_position(*ms)?)))
            }
            Codec::CompRelease => {
                let ParamValue::Float(ms) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::comp_release_position(*ms)?)))
            }
            Codec::LimiterThreshold => {
                let ParamValue::Float(db) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::limiter_threshold_position(
                    *db,
                )?)))
            }
            Codec::KeyFilter => {
                let ParamValue::Float(hz) = value else {
                    bail!("studiolive: expected a number");
                };
                Ok(Value::Number(f64::from(law::keyfilter_position(*hz)?)))
            }
            Codec::SoftKnee => {
                let ParamValue::Float(value) = value else {
                    bail!("studiolive: knee requires a number");
                };
                if (*value - 0.0).abs() < 0.01 {
                    Ok(Value::Number(0.0))
                } else if (*value - 1.0).abs() < 0.01 {
                    Ok(Value::Number(1.0))
                } else {
                    bail!("studiolive: knee expects hard or soft")
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    /// Path below a strip root, such as `volume`.
    Strip(&'static str),
    /// DCA membership switch `filtergroup/ch<group>/<prefix><strip>`.
    DcaMember { group: u8 },
    /// Mute group master switch `mutegroup/mutegroup<N>`.
    MuteGroup,
    /// Mute group name `mutegroup/mutegroup<N>username`.
    MuteGroupName,
    /// Send level path of a numbered send slot.
    SendLevel { slot: u16 },
    /// Send switch `assign_aux<N>` or `assign_fx<N>`.
    SendOn { slot: u16 },
    /// Stereo aux send pan shared by a linked pair.
    SendPan { slot: u16 },
}

/// Processor model whose scales are known for some controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Eq,
    Comp,
}

pub struct Row {
    pub id: &'static str,
    pub tail: Tail,
    pub codec: Codec,
    pub families: &'static [Family],
    pub pv_flags: [u8; 2],
    pub def: Option<ParamDef>,
    pub public: bool,
    pub range: Option<(f32, f32)>,
    pub model: Option<Model>,
}

pub const fn row(id: &'static str, tail: Tail, codec: Codec, families: &'static [Family]) -> Row {
    Row {
        id,
        tail,
        codec,
        families,
        pv_flags: [0, 0],
        def: None,
        public: true,
        range: None,
        model: None,
    }
}

impl Row {
    pub const fn def(mut self, def: ParamDef) -> Self {
        self.def = Some(def);
        self
    }

    pub const fn flags(mut self, flags: [u8; 2]) -> Self {
        self.pv_flags = flags;
        self
    }

    pub const fn internal(mut self) -> Self {
        self.public = false;
        self
    }

    pub const fn range(mut self, min: f32, max: f32) -> Self {
        self.range = Some((min, max));
        self
    }

    pub const fn model(mut self, model: Model) -> Self {
        self.model = Some(model);
        self
    }

    pub fn applies(&self, family: Family) -> bool {
        self.families.is_empty() || self.families.contains(&family)
    }
}

const ALL_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Mono,
    Family::Dca,
    Family::Main,
];
const WITHOUT_DCA: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
    Family::Mono,
    Family::Main,
];
const INPUT_FAMILIES: &[Family] = &[Family::Ch];
const LR_FAMILIES: &[Family] = &[
    Family::Ch,
    Family::Ret,
    Family::FxRet,
    Family::Sub,
    Family::Bus,
    Family::FxSnd,
];
const INPUT_SIDE: &[Family] = &[Family::Ch, Family::Ret, Family::FxRet];

/// All parameters of this driver, one part per area of the mixer.
static PARTS: &[&[Row]] = &[
    BASICS,
    crate::groups::ROWS,
    crate::groups::DCA_PLAIN,
    crate::groups::DCA_DEFINED,
    crate::solo::ROWS,
    crate::sends::LEVEL_PLAIN,
    crate::sends::LEVEL_DEFINED,
    crate::sends::ON_PLAIN,
    crate::sends::ON_DEFINED,
    crate::sends::PAN_PLAIN,
    crate::sends::PAN_DEFINED,
    crate::eq::EQ_ON,
    crate::eq::BAND1,
    crate::eq::BAND2,
    crate::eq::BAND3,
    crate::eq::BAND4,
    crate::eq::BAND5,
    crate::eq::BAND6,
    crate::dynamics::ROWS,
];

pub fn rows() -> impl Iterator<Item = &'static Row> {
    PARTS.iter().copied().flatten()
}

static BASICS: &[Row] = &[
    row(
        "fader",
        Tail::Strip("volume"),
        Codec::Position,
        ALL_FAMILIES,
    ),
    row("mute", Tail::Strip("mute"), Codec::Switch, ALL_FAMILIES),
    row("name", Tail::Strip("username"), Codec::Text, ALL_FAMILIES),
    row("color", Tail::Strip("color"), Codec::Color, WITHOUT_DCA).range(0.0, COLOR_MAX),
    row("pan", Tail::Strip("pan"), Codec::Pan, WITHOUT_DCA),
    row("link", Tail::Strip("link"), Codec::Switch, WITHOUT_DCA),
    row(
        "gain",
        Tail::Strip("preampgain"),
        Codec::Gain,
        INPUT_FAMILIES,
    )
    .range(0.0, law::GAIN_MAX_DB),
    row("phantom", Tail::Strip("48v"), Codec::Switch, INPUT_FAMILIES),
    row(
        "polarity",
        Tail::Strip("polarity"),
        Codec::Switch,
        INPUT_FAMILIES,
    ),
    row(
        "hpf_freq",
        Tail::Strip("filter/hpf"),
        Codec::Hpf,
        WITHOUT_DCA,
    )
    .range(law::HPF_MIN_HZ, law::HPF_MAX_HZ),
    row("lr_assign", Tail::Strip("lr"), Codec::Switch, LR_FAMILIES),
    row(
        "delay_ms",
        Tail::Strip("delay"),
        Codec::Delay,
        INPUT_SIDE,
    )
    .range(0.0, law::DELAY_MAX_MS),
    row(
        "source",
        Tail::Strip("inputsrc"),
        Codec::Source,
        INPUT_FAMILIES,
    ),
    row("_sg1", Tail::Strip("sub1"), Codec::Switch, INPUT_SIDE).internal(),
    row("_sg2", Tail::Strip("sub2"), Codec::Switch, INPUT_SIDE).internal(),
    row("_sg3", Tail::Strip("sub3"), Codec::Switch, INPUT_SIDE).internal(),
    row("_sg4", Tail::Strip("sub4"), Codec::Switch, INPUT_SIDE).internal(),
];

pub fn row_by_id(id: &str) -> Option<&'static Row> {
    rows().find(|row| row.id == id)
}

pub fn row_for(id: &str, family: Family) -> Option<&'static Row> {
    rows().find(|row| row.id == id && row.applies(family))
}

pub fn lookup(id: &str, strip: StripId, facts: &Facts) -> anyhow::Result<(&'static Row, String)> {
    let (family, _) = strips::resolve(strip, facts)
        .ok_or_else(|| anyhow!("studiolive: strip {} does not exist", strip.0))?;
    let row = row_for(id, family)
        .ok_or_else(|| anyhow!("studiolive: {id} is not available on this strip"))?;
    let key = wire_key(row, strip, facts)?;
    Ok((row, key))
}

pub(crate) fn wire_key(row: &Row, strip: StripId, facts: &Facts) -> anyhow::Result<String> {
    match row.tail {
        Tail::Strip(suffix) => strips::key(strip, suffix, facts)
            .ok_or_else(|| anyhow!("studiolive: strip {} has no key", strip.0)),
        Tail::DcaMember { group } => {
            let (family, index) = strips::resolve(strip, facts)
                .ok_or_else(|| anyhow!("studiolive: strip {} does not exist", strip.0))?;
            groups::dca_member_path(group, family, index, facts)
                .ok_or_else(|| anyhow!("studiolive: {} is not available on this strip", row.id))
        }
        Tail::MuteGroup => u8::try_from(strip.0)
            .ok()
            .and_then(groups::mute_group_path)
            .ok_or_else(|| anyhow!("studiolive: mute group not available")),
        Tail::MuteGroupName => u8::try_from(strip.0)
            .ok()
            .and_then(groups::mute_group_name_path)
            .ok_or_else(|| anyhow!("studiolive: mute group not available")),
        Tail::SendLevel { .. } | Tail::SendOn { .. } | Tail::SendPan { .. } => {
            crate::sends::path_for(row.tail, strip, facts)
                .ok_or_else(|| anyhow!("studiolive: {} is not available on this strip", row.id))
        }
    }
}

fn model_supported(row: &Row, strip: StripId, facts: &Facts, state: &State) -> anyhow::Result<()> {
    let Some(model) = row.model else {
        return Ok(());
    };
    let (suffix, scale): (&str, f64) = match model {
        Model::Eq => ("opt/eqmodel", 9.0),
        Model::Comp => ("opt/compmodel", 10.0),
    };
    let key = strips::key(strip, suffix, facts)
        .ok_or_else(|| anyhow!("studiolive: strip {} has no model", strip.0))?;
    let value = state
        .get(&key)
        .ok_or_else(|| anyhow!("studiolive: {key} not reported"))?;
    let raw = number(value)?;
    let index = raw * scale;
    ensure!(
        (0.0..=1.0).contains(&raw) && (index - index.round()).abs() <= 0.25 && index.round() == 0.0,
        "studiolive: {} model is not the standard model",
        row.id
    );
    Ok(())
}

pub(crate) fn read(
    row: &Row,
    strip: StripId,
    facts: &Facts,
    state: &State,
) -> anyhow::Result<ParamValue> {
    if row.id == "name" {
        let user_key = strips::key(strip, "username", facts)
            .ok_or_else(|| anyhow!("studiolive: strip {} has no key", strip.0))?;
        let value = state
            .get(&user_key)
            .ok_or_else(|| anyhow!("studiolive: {user_key} not reported"))?;
        let ParamValue::Text(name) = row.codec.decode(value)? else {
            bail!("studiolive: invalid name");
        };
        if !name.is_empty() {
            return Ok(ParamValue::Text(name));
        }
        let factory_key = strips::key(strip, "name", facts)
            .ok_or_else(|| anyhow!("studiolive: strip {} has no key", strip.0))?;
        let value = state
            .get(&factory_key)
            .ok_or_else(|| anyhow!("studiolive: {factory_key} not reported"))?;
        row.codec.decode(value)
    } else {
        model_supported(row, strip, facts, state)?;
        if let Tail::SendPan { slot } = row.tail {
            ensure!(
                crate::sends::aux_pair_linked(slot, facts, state),
                "studiolive: send pan is not available on an unlinked aux pair"
            );
        }
        let key = wire_key(row, strip, facts)?;
        let value = state
            .get(&key)
            .ok_or_else(|| anyhow!("studiolive: {key} not reported"))?;
        row.codec.decode(value)
    }
}

/// State bytes sent with a PV or PC write. Filter-group paths use `00 01`.
pub(crate) fn write_flags(row: &Row, key: &str) -> [u8; 2] {
    if key.starts_with("filtergroup/") {
        [0, 1]
    } else {
        row.pv_flags
    }
}

pub(crate) fn encode_write(
    row: &Row,
    strip: StripId,
    facts: &Facts,
    state: &State,
    value: &ParamValue,
) -> anyhow::Result<(String, Value)> {
    if row.id == "name" {
        let ParamValue::Text(name) = value else {
            bail!("studiolive: name requires text");
        };
        ensure!(
            wire::valid_name(name),
            "studiolive: name may not contain control characters and has at most 32 bytes"
        );
        let key = strips::key(strip, "username", facts)
            .ok_or_else(|| anyhow!("studiolive: strip {} has no key", strip.0))?;
        ensure!(state.contains_key(&key), "studiolive: {key} not reported");
        return Ok((key, Value::Text(name.clone())));
    }
    if matches!(row.id, "source" | "link") {
        bail!("studiolive: {} is read only", row.id);
    }
    model_supported(row, strip, facts, state)?;
    if let Tail::SendPan { slot } = row.tail {
        ensure!(
            crate::sends::aux_pair_linked(slot, facts, state),
            "studiolive: send pan is not available on an unlinked aux pair"
        );
    }
    let key = wire_key(row, strip, facts)?;
    ensure!(state.contains_key(&key), "studiolive: {key} not reported");
    Ok((key, row.codec.encode(value)?))
}

fn master_update(id: &str, family: Family, index: usize) -> Option<(StripId, &'static str)> {
    match (family, id) {
        (Family::Bus, "fader") => Some((StripId(index as u16), "_bus_fader")),
        (Family::Bus, "mute") => Some((StripId(index as u16), "_bus_mute")),
        (Family::Sub, "fader") => Some((StripId(index as u16), "_subgroup_fader")),
        (Family::Sub, "mute") => Some((StripId(index as u16), "_subgroup_mute")),
        _ => None,
    }
}

/// What a change of this key means, read from the state it is already part of.
pub fn updates_for_key(
    key: &str,
    facts: &Facts,
    state: &State,
) -> Vec<(StripId, &'static str, ParamValue)> {
    let mut out = Vec::new();
    if let Some((strip, id)) = groups::dca_member_parse(key, facts) {
        if let Some(row) = row_by_id(id) {
            if let Ok(value) = read(row, strip, facts, state) {
                out.push((strip, id, value));
            }
        }
        return out;
    }
    if let Some((strip, id)) = groups::mute_group_parse(key) {
        if let Some(row) = row_by_id(id) {
            if let Ok(value) = read(row, strip, facts, state) {
                out.push((strip, row.id, value));
            }
        }
        return out;
    }
    for (strip, id) in crate::sends::parse_key(key, facts) {
        if let Some(row) = row_by_id(id) {
            if let Ok(value) = read(row, strip, facts, state) {
                out.push((strip, id, value));
            }
        }
    }
    let Some((parsed, suffix)) = strips::parse(key, facts) else {
        return out;
    };
    if suffix == "name" {
        if let Some(row) = row_for("name", parsed.family) {
            if let Ok(value) = read(row, parsed.strip, facts, state) {
                out.push((parsed.strip, row.id, value));
            }
        }
        return out;
    }
    for row in rows() {
        let Tail::Strip(tail) = row.tail else {
            continue;
        };
        if tail != suffix || !row.applies(parsed.family) {
            continue;
        }
        let Ok(value) = read(row, parsed.strip, facts, state) else {
            continue;
        };
        out.push((parsed.strip, row.id, value.clone()));
        if let Some((master, alias)) = master_update(row.id, parsed.family, parsed.index) {
            out.push((master, alias, value));
        }
    }
    out
}

struct Derived {
    capabilities: Vec<&'static str>,
    defs: Vec<ParamDef>,
    ranges: Vec<(&'static str, f32, f32)>,
    scopes: Vec<(&'static str, &'static [StripKind])>,
    extras: Vec<(&'static str, &'static [&'static str])>,
}

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

fn push_new<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

fn build() -> Derived {
    let mut ids: Vec<&'static str> = Vec::new();
    let mut defs: Vec<ParamDef> = Vec::new();
    for row in rows().filter(|row| row.public) {
        push_new(&mut ids, row.id);
        if let Some(def) = row.def {
            defs.push(def);
        }
    }
    let mut ranges = Vec::new();
    let mut scopes = Vec::new();
    let mut extras = Vec::new();
    for id in &ids {
        let mut range: Option<(f32, f32)> = None;
        for row in rows().filter(|row| row.id == *id) {
            if let Some((min, max)) = row.range {
                range = Some(match range {
                    Some((low, high)) => (low.min(min), high.max(max)),
                    None => (min, max),
                });
            }
        }
        if let Some((min, max)) = range {
            ranges.push((*id, min, max));
        }
        let mut canonical: Vec<StripKind> = Vec::new();
        let mut custom: Vec<StripKind> = Vec::new();
        let mut families: Vec<&'static str> = Vec::new();
        for family in rows()
            .filter(|row| row.id == *id)
            .flat_map(|row| row.families.iter().copied())
        {
            match family.kind() {
                kind @ StripKind::Custom(_) => {
                    push_new(&mut custom, kind);
                    push_new(&mut families, family.key());
                }
                kind => push_new(&mut canonical, kind),
            }
        }
        scopes.push((
            *id,
            leak(if canonical.is_empty() {
                custom
            } else {
                canonical
            }),
        ));
        if !families.is_empty() {
            extras.push((*id, leak(families)));
        }
    }
    Derived {
        capabilities: ids,
        defs,
        ranges,
        scopes,
        extras,
    }
}

fn derived() -> &'static Derived {
    static DERIVED: OnceLock<Derived> = OnceLock::new();
    DERIVED.get_or_init(build)
}

pub fn capabilities() -> &'static [&'static str] {
    &derived().capabilities
}

/// Capabilities for the counts of a session. Send slots follow the aux count.
pub fn capabilities_for(facts: &Facts) -> &'static [&'static str] {
    let aux = crate::sends::aux_count(facts);
    let sends = crate::sends::send_count(facts);
    type Known = ((u16, u16), &'static [&'static str]);
    static CACHE: OnceLock<std::sync::Mutex<Vec<Known>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(found) = guard.iter().find(|entry| entry.0 == (aux, sends)) {
            return found.1;
        }
    }
    let mut ids = Vec::new();
    for &id in &derived().capabilities {
        if let Some(rest) = id.strip_prefix("send") {
            let Some((slot, leaf)) = rest.split_once('_') else {
                continue;
            };
            let Ok(slot) = slot.parse::<u16>() else {
                continue;
            };
            if slot > sends {
                continue;
            }
            if leaf == "pan" && slot > aux {
                continue;
            }
        }
        ids.push(id);
    }
    let list: &'static [&'static str] = Box::leak(ids.into_boxed_slice());
    if let Ok(mut guard) = cache.lock() {
        guard.push(((aux, sends), list));
    }
    list
}

pub fn param_defs() -> &'static [ParamDef] {
    &derived().defs
}

pub fn range_overrides() -> &'static [(&'static str, f32, f32)] {
    &derived().ranges
}

pub fn scope_restrictions() -> Vec<(&'static str, &'static [StripKind])> {
    derived().scopes.clone()
}

pub fn extra_param_families(id: &str) -> &'static [&'static str] {
    derived()
        .extras
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(&[], |(_, families)| *families)
}

pub fn swatches(param: &str) -> &'static [ParamSwatch] {
    if param == "color" {
        &COLOR_SWATCHES
    } else {
        &[]
    }
}

/// Strips of the session that offer this parameter.
pub fn applicable_strips(id: &str, facts: &Facts, state: Option<&State>) -> Vec<u16> {
    let mut out = Vec::new();
    for index in 0..strips::strip_count(facts) {
        let strip = StripId(index as u16);
        let Some((family, _)) = strips::resolve(strip, facts) else {
            continue;
        };
        let Some(row) = row_for(id, family) else {
            continue;
        };
        let Ok(key) = wire_key(row, strip, facts) else {
            continue;
        };
        if let Some(state) = state {
            if !state.contains_key(&key) || read(row, strip, facts, state).is_err() {
                continue;
            }
        }
        out.push(strip.0);
    }
    out
}

pub fn kind_ranges() -> &'static [ParamKindRange] {
    &[]
}

pub fn presentations() -> &'static [ParamPresentation] {
    static ALL: OnceLock<Vec<ParamPresentation>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut items = Vec::new();
        items.extend_from_slice(crate::eq::PRESENTATIONS);
        items.extend_from_slice(crate::dynamics::PRESENTATIONS);
        items
    })
}
