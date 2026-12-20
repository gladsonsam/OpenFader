//! X AIR Edit 1.8 XR18 FX records. The header selects the meaning of the
//! following 64 columns. A type change would replace the parameter set, so
//! never treat it as an independent scalar edit.
use super::{
    processing::{Choice, Control, Format},
    tokens, Codec, Layout, MAX_LINES, MAX_LINE_BYTES,
};
use crate::fx::{self, FxPositionDef};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

/// Recognize only a complete slot in native load order. The main parser
/// still checks every line, rejects duplicates and preserves unknown rows.
pub(super) fn layouts(body: &str) -> HashMap<(&str, usize), Layout> {
    let mut headers: HashMap<_, &'static Algorithm> = HashMap::new();
    let mut result = HashMap::new();
    let mut leaves = HashSet::new();
    for row in body
        .lines()
        .take(MAX_LINES)
        .filter(|r| r.trim_start().starts_with("/fx/"))
    {
        if row.len() > MAX_LINE_BYTES {
            continue;
        }
        let Ok(parts) = tokens(row) else { continue };
        let path = &row[parts[0].clone()];
        if let Some(root) = path.strip_suffix("/par") {
            let Some(slot) = headers.remove(root) else {
                continue;
            };
            if parts.len() != fx::PARAM_COUNT + 1 {
                continue;
            }
            let key = root[1..].to_owned();
            // Include the algorithm in each ID. A patch prepared for one
            // type must fail if the same slot now hosts another type.
            result.insert(
                (root, 2),
                Layout {
                    key: key.clone(),
                    columns: vec![(
                        1,
                        format!("{}_insert", slot.code),
                        Codec::Processing(Control {
                            label: &slot.insert,
                            format: Format::Toggle,
                        }),
                    )],
                    reason: "FX type retained with its parameter layout",
                },
            );
            const MODD_RTYPE: usize = 9;
            let native_modd = slot.code == "MODD"
                && matches!(&row[parts[MODD_RTYPE].clone()], "AMB" | "SML" | "LRG");
            let columns = slot
                .parameters
                .iter()
                .enumerate()
                .map(|(index, param)| {
                    let format = match &param.domain {
                        Domain::Number(number) => *number,
                        Domain::Options(_) if native_modd && index + 1 == MODD_RTYPE => {
                            Format::Choice(&*MODD_NATIVE)
                        }
                        Domain::Options(choices) => Format::Choice(choices),
                    };
                    (
                        index,
                        format!("{}_par{:02}", slot.code, index + 1),
                        Codec::Processing(Control {
                            label: &param.label,
                            format,
                        }),
                    )
                })
                .collect();
            result.insert(
                (path, fx::PARAM_COUNT),
                Layout {
                    key,
                    columns,
                    reason: "Inactive FX positions preserved",
                },
            );
        } else if path.strip_prefix("/fx/").is_some_and(|s| s.contains('/')) {
            leaves.insert(path);
        } else if let [_, code, insert] = parts.as_slice() {
            if (fx::SLOT_MIN..=fx::SLOT_MAX).any(|n| path == format!("/fx/{n}"))
                && matches!(&row[insert.clone()], "ON" | "OFF")
            {
                if let Some(algorithm) = ALGORITHMS.iter().find(|s| s.code == &row[code.clone()]) {
                    headers.insert(path, algorithm);
                }
            }
        }
    }
    // Leaf addresses can overlap a full slot in either order. Do not
    // assume precedence or decode their arguments as scene tokens.
    if !leaves.is_empty() {
        let present = |address: anyhow::Result<String>| {
            address.is_ok_and(|path| leaves.contains(path.as_str()))
        };
        result.retain(|&(path, _), row| {
            let Some(slot) = row
                .key
                .strip_prefix("fx/")
                .and_then(|s| s.parse::<u8>().ok())
            else {
                return false;
            };
            // A second type invalidates the identity and all parameter IDs.
            if present(fx::fx_type(slot)) {
                return false;
            }
            if path.ends_with("/par") {
                let count = row.columns.len();
                row.columns
                    .retain(|(index, ..)| !present(fx::fx_param(slot, *index as u8)));
                if row.columns.len() != count {
                    row.reason = "Inactive or overlapping FX positions preserved";
                }
            } else if present(fx::fx_insert(slot)) {
                row.columns.clear();
                row.reason = "Overlapping FX insert records preserved";
            }
            true
        });
    }
    result
}

/// Only a registered slot header supplies a comparison identity. The
/// algorithm code qualifies all editable IDs, so two different effects
/// never share a parameter just because both use the same column.
pub(super) fn identity(key: &str, path: &str, line: usize, code: &str) -> Option<Value> {
    if path.strip_prefix('/') != Some(key) {
        return None;
    }
    let types = fx::FX_TYPE_MIN..=fx::FX_TYPE_MAX;
    let value = types
        .clone()
        .find(|&i| fx::fx_effect_name(i) == Some(code))?;
    let choices: Vec<_> = types
        .filter_map(|i| {
            let label = fx::fx_effect_full_name(i)?;
            Some(json!({"value":i, "label":label}))
        })
        .collect();
    Some(json!({"line":line,"path":path,"key":key,"id":"algorithm",
        "kind":"choice","label":"Algorithm","unit":"","value":value,"choices":choices}))
}

struct Algorithm {
    code: &'static str,
    insert: String,
    parameters: Vec<Parameter>,
}

struct Parameter {
    label: String,
    domain: Domain,
}

enum Domain {
    Number(Format),
    Options(Vec<Choice>),
}

// MODD parameter 09 only. XR18 1.20 /node tokens and integer readbacks
// share indices with X AIR Edit 1.8 fx_moddelrev_enum::ccs_size labels.
// Use the source vocabulary for edits. AMB is common to both, so default
// to the desk vocabulary. Both variants expose identical comparison data.
static MODD_NATIVE: LazyLock<[Choice; 3]> = LazyLock::new(|| {
    [(0., "AMB", "AMB"), (1., "SML", "CLUB"), (2., "LRG", "HALL")].map(|(value, token, label)| {
        Choice {
            value,
            token: token.into(),
            label: label.into(),
        }
    })
});

static ALGORITHMS: LazyLock<Vec<Algorithm>> = LazyLock::new(|| {
    (fx::FX_TYPE_MIN..=fx::FX_TYPE_MAX)
        .filter_map(|algorithm| {
            let code = fx::fx_effect_name(algorithm)?;
            let count = fx::fx_param_count(algorithm)?;
            let parameters = (1..=count)
                .map(|n| {
                    let def = fx::fx_param_def(algorithm, n).filter(|d| !d.inferred)?;
                    let position = fx::fx_position_def(algorithm, n);
                    let (name, domain) = if let Some(p) = position {
                        (
                            p.registered_label.unwrap_or(def.label),
                            numeric(p, p.unit.unwrap_or(def.unit)),
                        )
                    } else {
                        let choices = def
                            .options?
                            .iter()
                            .enumerate()
                            .map(|(index, &token)| Choice {
                                value: index as f64,
                                token: token.into(),
                                label: token.into(),
                            })
                            .collect();
                        (def.label, Domain::Options(choices))
                    };
                    let label = match def.bank {
                        Some(bank) if position.is_none() || !name.ends_with(bank) => {
                            format!("{code} {name} {bank}")
                        }
                        _ => format!("{code} {name}"),
                    };
                    Some(Parameter { label, domain })
                })
                .collect::<Option<_>>()?;
            Some(Algorithm {
                code,
                insert: format!("{code} insert"),
                parameters,
            })
        })
        .collect()
});

fn numeric(p: FxPositionDef, unit: &'static str) -> Domain {
    // A number field must offer exactly the native positions on the
    // editor's zero-based step grid. Other controls need explicit options.
    let scale = 10_f64.powi(i32::from(p.precision));
    let lo = (f64::from(p.min) * scale).round();
    let hi = (f64::from(p.max) * scale).round();
    let step = (hi - lo) / f64::from(p.steps);
    if !p.logarithmic && step.fract() == 0. && lo % step == 0. {
        return Domain::Number(Format::Number {
            min: p.min,
            max: p.max,
            step: step / scale,
            unit,
            digits: p.precision.into(),
            signed: p.format == Some("signed"),
        });
    }

    // Cfxunit::update and Cparam::getFloat use single-precision positions.
    let steps = p.steps as f32;
    let log_step = if p.logarithmic {
        (p.max / p.min).ln() / steps
    } else {
        0.
    };
    let entries = (0..=p.steps)
        .map(|i| {
            let value = if p.logarithmic {
                p.min * (log_step * i as f32).exp()
            } else {
                p.min + (p.max - p.min) * i as f32 / steps
            };
            displayed(value, p, unit)
        })
        .collect::<Vec<_>>();
    // Equal display tokens can identify multiple positions. Some truncated
    // kHz strings also select a different position on re-import. Neither
    // case is safe to edit, even if it originated from an Edit export.
    let choices = entries
        .iter()
        .enumerate()
        .filter(|&(i, entry)| {
            if (i > 0 && entries[i - 1].token == entry.token)
                || entries
                    .get(i + 1)
                    .is_some_and(|next| next.token == entry.token)
            {
                return false;
            }
            let value = entry.value as f32;
            let position = if p.logarithmic {
                (value / p.min).ln() / log_step
            } else {
                (value - p.min) * steps / (p.max - p.min)
            };
            (position + 0.5) as usize == i
        })
        .map(|(_, entry)| Choice {
            value: entry.value,
            token: entry.token.clone(),
            label: entry.label.clone(),
        })
        .collect();
    Domain::Options(choices)
}

/// Edit's myspf adds a single-precision half-step *before* scaling to
/// kHz, then truncates fractional digits. Rounding in kHz changes tokens.
fn displayed(value: f32, p: FxPositionDef, unit: &str) -> Choice {
    let mut magnitude =
        f64::from(value.abs()) + f64::from(0.5_f32 / 10_f32.powi(i32::from(p.precision)));
    let kilo = p.format == Some("kilo") && magnitude >= 1000.;
    let multiplier = if kilo { 1000. } else { 1. };
    magnitude /= multiplier;
    let digits = p.precision + u8::from(kilo);
    let mut integer = magnitude as i32;
    let mut token = integer.to_string();
    if digits > 0 {
        token.push(if kilo { 'k' } else { '.' });
        for _ in 0..digits {
            magnitude = magnitude.fract() * 10.;
            let digit = magnitude as u8;
            token.push(char::from(b'0' + digit));
            integer = 10 * integer + i32::from(digit);
        }
    }
    if value < 0. {
        token.insert(0, '-');
        integer = -integer;
    } else if p.format == Some("signed") {
        token.insert(0, '+');
    }
    let value = f64::from(integer) * multiplier / 10_f64.powi(i32::from(digits));
    let label = if unit.is_empty() {
        token.clone()
    } else {
        format!("{token} {unit}")
    };
    Choice {
        value,
        token,
        label,
    }
}
