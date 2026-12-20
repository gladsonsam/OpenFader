//! Positional XR18 scene records. File spellings and engineering units are
//! independent of OSC wire values. Only recognize documented record shapes.
use super::{decimal, Codec, Layout};
use crate::{automix, comp, eq, fx, gate, presentations};
use anyhow::{ensure, Context, Result};
use openfader_core::StripKind;
use serde_json::{json, Value};
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(super) struct Control {
    pub label: &'static str,
    pub(super) format: Format,
}

#[derive(Clone, Copy)]
pub(super) enum Format {
    Toggle,
    Level,
    Number {
        min: f32,
        max: f32,
        step: f64,
        unit: &'static str,
        digits: usize,
        signed: bool,
    },
    Choice(&'static [Choice]),
}

pub(super) struct Choice {
    pub(super) value: f64,
    pub(super) token: String,
    pub(super) label: String,
}

fn decimal_bound(value: f32, digits: usize) -> f64 {
    let scale = 10_f64.powi(digits as i32);
    (f64::from(value) * scale).round() / scale
}

impl Control {
    pub(super) fn describe(self, field: &mut Value) {
        match self.format {
            Format::Toggle => Codec::Toggle.describe(field),
            Format::Level => Codec::Level.describe(field),
            Format::Number {
                min,
                max,
                step,
                unit,
                digits,
                ..
            } => {
                field["kind"] = json!("number");
                field["unit"] = json!(unit);
                field["min"] = json!(decimal_bound(min, digits));
                field["max"] = json!(decimal_bound(max, digits));
                field["step"] = json!(step);
            }
            Format::Choice(options) => {
                field["kind"] = json!("choice");
                field["unit"] = json!("");
                field["choices"] = Value::Array(
                    options
                        .iter()
                        .map(|choice| json!({"value":choice.value,"label":choice.label}))
                        .collect(),
                );
            }
        }
    }

    pub(super) fn decode(self, token: &str) -> Result<Value> {
        match self.format {
            Format::Toggle => Codec::Toggle.decode(token),
            Format::Level => Codec::Level.decode(token),
            Format::Number {
                min,
                max,
                step,
                digits,
                ..
            } => {
                let n = decimal(token)?;
                // Check the fixed-decimal grid exactly. Dividing 0.3 by
                // 0.1 in binary wrongly rejects a valid third step.
                let scale = 10_f64.powi(digits as i32);
                let ticks = (n * scale).round();
                ensure!(
                    (decimal_bound(min, digits)..=decimal_bound(max, digits)).contains(&n)
                        && ticks / scale == n
                        && ticks % (step * scale).round() == 0.,
                    "invalid processing step"
                );
                Ok(json!(n))
            }
            Format::Choice(options) => {
                let option = options
                    .iter()
                    .find(|c| c.token == token)
                    .context("unknown processing option")?;
                Ok(json!(option.value))
            }
        }
    }

    pub(super) fn encode(self, value: &Value) -> Result<String> {
        match self.format {
            Format::Toggle => Codec::Toggle.encode(value),
            Format::Level => Codec::Level.encode(value),
            Format::Number { digits, signed, .. } => {
                // The parent requires exact decode(encode(value)) equality.
                let n = value.as_f64().context("expected a number")?;
                Ok(if signed {
                    format!("{n:+.digits$}")
                } else {
                    format!("{n:.digits$}")
                })
            }
            Format::Choice(options) => options
                .iter()
                .find(|c| Some(c.value) == value.as_f64())
                .map(|choice| choice.token.clone())
                .context("invalid processing option"),
        }
    }
}

// Use the native presentation labels, including nonuniform engineering
// ratios. The token vocabulary comes from the XR18 maps in gate.rs and
// comp.rs and the X AIR Edit export, not from another console family.
fn options(id: &str, tokens: &[&str]) -> Vec<Choice> {
    let Some(row) = presentations::PRESENTATIONS.iter().find(|row| row.id == id) else {
        return Vec::new();
    };
    if tokens.len() != row.choices.len() {
        return Vec::new();
    }
    // Match by native value, so sorting the live choices cannot silently
    // relabel a file token. A missing mapping leaves the field opaque.
    tokens
        .iter()
        .enumerate()
        .map(|(index, token)| {
            let value = if id == "comp_ratio" {
                decimal(token).ok()?
            } else {
                index as f64
            };
            let option = row.choices.iter().find(|c| c.value == value as f32)?;
            Some(Choice {
                value,
                token: (*token).to_owned(),
                label: option.label.to_owned(),
            })
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

static GATE: LazyLock<Vec<Choice>> =
    LazyLock::new(|| options("gate_mode", &gate::MODES.map(|mode| mode.0)));
static MODE: LazyLock<Vec<Choice>> = LazyLock::new(|| options("comp_mode", &["COMP", "EXP"]));
static DETECTOR: LazyLock<Vec<Choice>> = LazyLock::new(|| options("comp_det", &["PEAK", "RMS"]));
static ENVELOPE: LazyLock<Vec<Choice>> = LazyLock::new(|| options("comp_env", &["LIN", "LOG"]));
static GROUPS: LazyLock<Vec<Choice>> =
    LazyLock::new(|| options("automix_group", &["OFF", "X", "Y"]));
static EQ_MODES: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    ["PEQ", "GEQ", "TEQ"]
        .into_iter()
        .enumerate()
        .map(|(index, token)| Choice {
            value: index as f64,
            token: token.into(),
            label: token.into(),
        })
        .collect()
});
static GEQ_LABELS: LazyLock<Vec<String>> = LazyLock::new(|| {
    fx::GEQ_BANDS
        .iter()
        .map(|band| format!("GEQ {band} Hz"))
        .collect()
});
static RATIOS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    options(
        "comp_ratio",
        &[
            "1.1", "1.3", "1.5", "2.0", "2.5", "3.0", "4.0", "5.0", "7.0", "10", "20", "100",
        ],
    )
});
static FILTERS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    options(
        "gate_filter_type",
        &[
            "LC6", "LC12", "HC6", "HC12", "1.0", "2.0", "3.0", "5.0", "10.0",
        ],
    )
});
static KEYS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    options(
        "gate_key_src",
        &[
            "SELF", "Ch01", "Ch02", "Ch03", "Ch04", "Ch05", "Ch06", "Ch07", "Ch08", "Ch09", "Ch10",
            "Ch11", "Ch12", "Ch13", "Ch14", "Ch15", "Ch16", "Bus1", "Bus2", "Bus3", "Bus4", "Bus5",
            "Bus6",
        ],
    )
});

// output_misc.rs distinguishes dual mono A/B sources from stereo Main.
// The sanitized scene confirms the case-sensitive Fx4A/Fx4B syntax.
static INSERTS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    let mut options = vec![Choice {
        value: 0.,
        token: "OFF".into(),
        label: "Off".into(),
    }];
    for slot in 1..=4 {
        for side in ['A', 'B'] {
            options.push(Choice {
                value: options.len() as f64,
                token: format!("Fx{slot}{side}"),
                label: format!("FX {slot} {side}"),
            });
        }
    }
    options
});

// Cchinsert::ccsinsertlr has four stereo slots, without A/B suffixes.
static MAIN_INSERTS: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    (0..=fx::SLOT_MAX)
        .map(|slot| Choice {
            value: f64::from(slot),
            token: if slot == 0 {
                "OFF".into()
            } else {
                format!("Fx{slot}")
            },
            label: if slot == 0 {
                "Off".into()
            } else {
                format!("FX {slot}")
            },
        })
        .collect()
});

// The XR18 has 101 log-spaced times, not a uniform millisecond step.
// Keep exact text choices after the file's engineering-unit rounding.
pub(super) fn times(min: f32, max: f32) -> Vec<Choice> {
    (0..=100)
        .filter_map(|i| {
            let ms = gate::wire_to_log(i as f32 / 100., min, max, "time").ok()?;
            let digits = if ms >= 100. {
                0
            } else if ms >= 10. {
                1
            } else if ms >= 1. {
                2
            } else {
                3
            };
            let token = format!("{ms:.digits$}");
            Some(Choice {
                value: decimal(&token).ok()?,
                label: format!("{token} ms"),
                token,
            })
        })
        .collect()
}

static HOLD: LazyLock<Vec<Choice>> =
    LazyLock::new(|| times(gate::GATE_HOLD_MIN_MS, gate::GATE_HOLD_MAX_MS));
static RELEASE: LazyLock<Vec<Choice>> =
    LazyLock::new(|| times(gate::GATE_REL_MIN_MS, gate::GATE_REL_MAX_MS));
static FREQUENCIES: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    (0..=200)
        .filter_map(|i| {
            let hz = f64::from(gate::wire_to_filter_hz(i as f32 / 200.).ok()?);
            let hz = if hz >= 1000. {
                (hz / 10.).round() * 10.
            } else {
                (hz * 10.).round() / 10.
            };
            let token = Codec::EqFrequency.encode(&json!(hz)).ok()?;
            Some(Choice {
                value: hz,
                label: format!("{hz} Hz"),
                token,
            })
        })
        .collect()
});

pub(super) fn layout(
    key: &str,
    kind: Option<StripKind>,
    suffix: &str,
    count: usize,
) -> Option<Layout> {
    use Format::{Choice, Number, Toggle};
    use StripKind::{Bus, In, Main};
    let mut row = Layout {
        key: key.to_owned(),
        columns: Vec::new(),
        reason: "Unrecognized processing layout preserved",
    };
    let mut add = |id: &str, label, format| {
        let i = row.columns.len();
        row.columns.push((
            i,
            id.to_owned(),
            Codec::Processing(Control { label, format }),
        ));
    };
    let number = |min, max, step, unit, digits| Number {
        min,
        max,
        step,
        unit,
        digits,
        signed: false,
    };
    match (kind, suffix, count) {
        // X AIR Edit stores the output mode beside the EQ switch. Its
        // separate graphic curve is retained even while PEQ is selected.
        (Some(Bus | Main), "eq", 2) => {
            add("eq_on", "EQ enabled", Toggle);
            add("eq_mode", "EQ mode", Choice(&EQ_MODES));
        }
        (Some(Bus | Main), "geq", n) if n == fx::GEQ_BANDS.len() => {
            for (index, label) in GEQ_LABELS.iter().enumerate() {
                add(
                    &format!("geq{:02}_gain", index + 1),
                    label,
                    number(eq::EQ_GAIN_MIN_DB, eq::EQ_GAIN_MAX_DB, 0.5, "dB", 1),
                );
            }
        }
        (Some(In | Bus), "dyn", 14) | (Some(Main), "dyn", 13) => {
            add("comp_on", "Dynamics enabled", Toggle);
            add("comp_mode", "Dynamics mode", Choice(&MODE));
            add("comp_det", "Dynamics detector", Choice(&DETECTOR));
            add("comp_env", "Dynamics envelope", Choice(&ENVELOPE));
            add(
                "comp_thr",
                "Dynamics threshold",
                number(comp::COMP_THR_MIN_DB, comp::COMP_THR_MAX_DB, 0.5, "dB", 1),
            );
            add("comp_ratio", "Dynamics ratio", Choice(&RATIOS));
            add(
                "comp_knee",
                "Dynamics knee",
                number(comp::COMP_KNEE_MIN, comp::COMP_KNEE_MAX, 1., "", 0),
            );
            add(
                "comp_makeup",
                "Dynamics makeup gain",
                number(
                    comp::COMP_MAKEUP_MIN_DB,
                    comp::COMP_MAKEUP_MAX_DB,
                    0.5,
                    "dB",
                    2,
                ),
            );
            add(
                "comp_att",
                "Dynamics attack",
                number(comp::COMP_ATT_MIN_MS, comp::COMP_ATT_MAX_MS, 1., "ms", 0),
            );
            add("comp_hold", "Dynamics hold", Choice(&HOLD));
            add("comp_rel", "Dynamics release", Choice(&RELEASE));
            add(
                "comp_mix",
                "Dynamics mix",
                number(comp::COMP_MIX_MIN, comp::COMP_MIX_MAX, 2., "%", 0),
            );
            // Like the OSC record, the .scn row ends with key source
            // then Auto. LR has no key source.
            if kind != Some(Main) {
                add("comp_key_src", "Dynamics key source", Choice(&KEYS));
            }
            add("comp_auto", "Dynamics auto time", Toggle);
        }
        (Some(In), "gate", 8) => {
            add("gate_on", "Gate enabled", Toggle);
            add("gate_mode", "Gate mode", Choice(&GATE));
            add(
                "gate_thr",
                "Gate threshold",
                number(gate::GATE_THR_MIN_DB, gate::GATE_THR_MAX_DB, 0.5, "dB", 1),
            );
            add(
                "gate_range",
                "Gate range",
                number(
                    gate::GATE_RANGE_MIN_DB,
                    gate::GATE_RANGE_MAX_DB,
                    1.,
                    "dB",
                    1,
                ),
            );
            add(
                "gate_att",
                "Gate attack",
                number(gate::GATE_ATT_MIN_MS, gate::GATE_ATT_MAX_MS, 1., "ms", 0),
            );
            add("gate_hold", "Gate hold", Choice(&HOLD));
            add("gate_rel", "Gate release", Choice(&RELEASE));
            add("gate_key_src", "Gate key source", Choice(&KEYS));
        }
        (Some(In | Bus | Main), "dyn/filter", 3) => {
            add("comp_filter_on", "Dynamics key filter", Toggle);
            add("comp_filter_type", "Dynamics filter type", Choice(&FILTERS));
            add(
                "comp_filter_freq",
                "Dynamics filter frequency",
                Choice(&FREQUENCIES),
            );
        }
        (Some(In), "gate/filter", 3) => {
            add("gate_filter_on", "Gate key filter", Toggle);
            add("gate_filter_type", "Gate filter type", Choice(&FILTERS));
            add(
                "gate_filter_freq",
                "Gate filter frequency",
                Choice(&FREQUENCIES),
            );
        }
        (Some(In), "automix", 2) => {
            add("automix_group", "Automix group", Choice(&GROUPS));
            add(
                "automix_weight",
                "Automix weight",
                Number {
                    min: -12.,
                    max: 12.,
                    step: f64::from(24. * automix::AUTOMIX_WEIGHT_STEP),
                    unit: "dB",
                    digits: 1,
                    signed: true,
                },
            );
        }
        (None, "amixenable", 2) => {
            add("enable_x", "Automix X enabled", Toggle);
            add("enable_y", "Automix Y enabled", Toggle);
        }
        (None, "amixlock", 2) => {
            add("lock_x", "Automix X lock", Toggle);
            add("lock_y", "Automix Y lock", Toggle);
        }
        (Some(In | Bus | Main), "insert", 2) => {
            add("insert_on", "Insert enabled", Toggle);
            if kind == Some(Main) {
                add("insert_sel", "Insert source", Choice(&MAIN_INSERTS));
            } else {
                add("insert_sel", "Insert source", Choice(&INSERTS));
            }
        }
        _ => return None,
    }
    Some(row)
}
