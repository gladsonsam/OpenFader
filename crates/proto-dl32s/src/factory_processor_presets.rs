//! Immutable functional factory data, admitted only through this provider's schema.
//! Provenance and exclusions: scripts/mixer-lab/factory-processor-presets/.
use crate::{input::alias_target, Dl32sDriver, DL32S_CAPABILITIES};
use openfader_core::{MixerDriver, ParamValue};
use serde_json::{json, Map, Value};

pub(crate) fn catalogue(driver: &Dl32sDriver) -> Vec<Value> {
    let source: Vec<Value> = serde_json::from_str(include_str!("factory_processor_presets.json"))
        .expect("checked-in functional factory records");
    let mut registry = openfader_core::params::ParamRegistry::canonical();
    registry.register(driver.param_defs());
    for (id, min, max) in driver.param_range_overrides() {
        registry.override_range(id, *min, *max);
    }
    source
        .into_iter()
        .filter_map(|record| {
            let source = record["values"].as_object()?;
            if source.get("model")?.as_i64()? != 0
                || source.get("version").is_some_and(|v| v.as_i64() != Some(2))
            {
                return None;
            }
            let (kind, pairs): (&str, Vec<(String, String)>) =
                match record["metadata"]["presettype"].as_u64()? {
                    0 => (
                        "eq",
                        (1..=4)
                            .flat_map(|band| {
                                ["freq", "gain", "q"].map(move |field| {
                                    (format!("{field}{band}"), format!("eq{band}_{field}"))
                                })
                            })
                            .chain([
                                ("hpffreq".into(), "hpf_freq".into()),
                                ("type1".into(), "eq1_type".into()),
                                ("type4".into(), "eq4_type".into()),
                                ("model".into(), "eq_mode".into()),
                            ])
                            .collect(),
                    ),
                    1 => (
                        "compressor",
                        [
                            ("attack", "comp_att"),
                            ("release", "comp_rel"),
                            ("threshold", "comp_thr"),
                            ("gain", "comp_makeup"),
                            ("ratio", "comp_ratio"),
                            ("knee", "comp_knee"),
                            ("model", "comp_mode"),
                        ]
                        .into_iter()
                        .map(|(a, b)| (a.into(), b.into()))
                        .collect(),
                    ),
                    _ => return None,
                };
            // Unknown source functional fields cannot silently escape validation.
            if source.keys().any(|key| {
                key != "version"
                    && !(kind == "eq" && key == "hpfEnable")
                    && !pairs.iter().any(|(from, _)| from == key)
            }) {
                return None;
            }
            if kind == "eq" && !source.get("hpfEnable").is_some_and(Value::is_boolean) {
                return None;
            }
            let mut values = Map::new();
            for (from, to) in pairs {
                values.insert(to, source.get(&from)?.clone());
            }
            if kind == "eq" {
                values.insert("eq2_type".into(), json!(2));
                values.insert("eq3_type".into(), json!(2));
            }
            let table = crate::addrs::dl32s_inputs();
            for (id, value) in &values {
                if !DL32S_CAPABILITIES.contains(&id.as_str()) || !crate::strips::supports(table, id)
                {
                    return None;
                }
                let v = value.as_f64()? as f32;
                if !v.is_finite() || registry.validate(id, &ParamValue::Float(v)).is_err() {
                    return None;
                }
                let field = table.field(alias_target(id).unwrap_or(id)).ok()?;
                if field.limits.is_some_and(|(lo, hi)| !(lo..=hi).contains(&v))
                    || (!field.encoding.is_float() && (v.fract() != 0. || v < 0.))
                    || (id.ends_with("_type") && ![2., 3., 4.].contains(&v))
                    || (id == "comp_knee" && ![0., 1.].contains(&v))
                {
                    return None;
                }
            }
            Some(
                json!({"id":format!("factory:dl32s:processor:{}",record["record_index"].as_u64()?),
            "name":record["metadata"]["presetname"].as_str()?.trim(),"driver":"dl32s",
            "family":"ch","kind":kind,"values":values}),
            )
        })
        .collect()
}
