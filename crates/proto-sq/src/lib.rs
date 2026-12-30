//! Allen & Heath SQ, CQ and Qu-5/6/7 mixer driver. MIDI and app connections over TCP.
pub mod groups;
pub mod law;
pub mod library;
pub mod midi;
pub mod models;
pub mod numbers;
mod pad;
pub mod params;
pub mod sends;
pub mod strips;

mod driver;
mod link;

use openfader_transport::session_slot::SessionSlot;

/// Default control port.
pub const PORT: u16 = link::PORT;
/// UDP port where the mixer answers discovery.
pub const DISCOVERY_PORT: u16 = link::DISCOVERY_PORT;

pub struct SqDriver {
    pub session: SessionSlot<link::Live>,
}

impl Default for SqDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl SqDriver {
    pub fn new() -> Self {
        Self {
            session: SessionSlot::new((models::offline(), false)),
        }
    }

    /// A driver that describes this model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        Some(Self {
            session: SessionSlot::new((models::facts(model)?, true)),
        })
    }

    /// Facts for the connected model, or the SQ-6 before connecting.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let guard = self.session.read();
        guard.as_ref().map_or(self.session.plan.0, |live| live.facts)
    }
}
