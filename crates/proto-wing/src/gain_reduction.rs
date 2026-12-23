//! Gain reduction of gate and dynamics. It arrives with the levels, as a part
//! of a full scale: 60 dB for the standard gate and 20 dB for the other models
//! (WING Remote Protocols, "Meter Data").
use crate::{mapping::root, WingDriver};
use openfader_core::{StripId, StripKind};
use openfader_transport::wing::WingLevel;
use rosc::{OscMessage, OscType};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

const FULL_SCALE_DB: f32 = 20.;
const STANDARD_GATE: &str = "GATE";
const STANDARD_GATE_DB: f32 = 60.;

/// The full scale of each gate, from the model the mixer reported last.
#[derive(Clone, Default)]
pub(crate) struct GateScales(Arc<Mutex<HashMap<String, f32>>>);

impl GateScales {
    pub(crate) fn note(&self, msg: &OscMessage) {
        let Some(strip) = msg.addr.strip_suffix("/gate/mdl") else {
            return;
        };
        if let Some(OscType::String(model)) = msg.args.first() {
            let scale = if model == STANDARD_GATE {
                STANDARD_GATE_DB
            } else {
                FULL_SCALE_DB
            };
            self.0.lock().unwrap().insert(strip.into(), scale);
        }
    }

    fn of(&self, strip: &str) -> Option<f32> {
        self.0.lock().unwrap().get(strip).copied()
    }
}

impl WingDriver {
    /// Reduction of gate and dynamics in dB. `None` for a strip without them,
    /// and while the model of its gate is not known yet.
    pub fn gain_reduction_db(&self, strip: StripId, level: &WingLevel) -> Option<[f32; 2]> {
        let [gate, dynamics] = level.reduction?;
        let (path, kind) = root(strip).ok()?;
        // Only channels have a gate.
        let gate = if kind == StripKind::In {
            let link = self.link.read().unwrap();
            gate * link.as_ref()?.gate_scales.of(&path)?
        } else {
            0.
        };
        Some([gate, dynamics * FULL_SCALE_DB])
    }
}
