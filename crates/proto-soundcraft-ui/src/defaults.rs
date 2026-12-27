//! Settings of an input as the mixer leaves the factory.
use crate::models::ModelFacts;
use crate::params::rows;
use crate::wire::Value;
use openfader_core::ParamValue;

/// Keys and values as they are on the wire.
const FACTORY: &[(&str, f64)] = &[
    ("eq.hpf.freq", 0.0),
    ("eq.lpf.freq", 1.0),
    ("eq.b1.freq", 0.3286901902),
    ("eq.b2.freq", 0.5584347738),
    ("eq.b3.freq", 0.7563259869),
    ("eq.b4.freq", 0.887124964),
    ("eq.b1.gain", 0.5),
    ("eq.b2.gain", 0.5),
    ("eq.b3.gain", 0.5),
    ("eq.b4.gain", 0.5),
    ("eq.b1.q", 0.5252185347),
    ("eq.b2.q", 0.5252185347),
    ("eq.b3.q", 0.5252185347),
    ("eq.b4.q", 0.5252185347),
    ("deesser.freq", 0.773310034),
    ("deesser.threshold", 0.46875),
    ("deesser.ratio", 0.4),
    ("gate.thresh", 0.0),
    ("gate.depth", 0.0),
    ("gate.attack", 0.0),
    ("gate.hold", 0.3042441765),
    ("gate.release", 0.3150737134),
    ("dyn.threshold", 0.875),
    ("dyn.ratio", 1.0),
    ("dyn.attack", 0.34375),
    ("dyn.release", 0.4887695312),
    ("dyn.outgain", 0.3334960938),
    ("delay", 0.0),
];

/// Value that a control goes back to.
pub fn numeric_default(id: &str, facts: &ModelFacts) -> Option<f32> {
    if id == "gain" {
        return Some(0.0);
    }
    let row = rows().find(|row| row.id == id && row.models & facts.model.bit() != 0)?;
    let (_, raw) = FACTORY.iter().find(|(suffix, _)| *suffix == row.suffix)?;
    match row.codec.decode(&Value::Number(*raw)) {
        Ok(ParamValue::Float(value)) => Some(value),
        _ => None,
    }
}
