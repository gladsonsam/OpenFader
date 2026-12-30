//! Allen & Heath Qu mixer driver. MIDI over TCP.
pub mod dynamics;
pub mod effects;
pub mod eq;
pub mod groups;
pub mod input;
pub mod law;
pub mod library;
pub mod meters;
pub mod midi;
pub mod models;
pub mod names;
pub mod outputs;
pub mod params;
pub mod sends;
pub mod solo;
pub mod strips;

mod driver;
mod link;
mod links;
mod pad;

use openfader_transport::session_slot::SessionSlot;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct QuDriver {
    pub session: SessionSlot<link::Live>,
    planned: &'static models::ModelFacts,
}

impl Default for QuDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl QuDriver {
    pub fn new() -> Self {
        Self {
            session: SessionSlot::default(),
            planned: models::offline(),
                                }
    }

    /// A driver that describes this model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        let facts = models::facts(model)?;
        Some(Self {
            planned: facts,
            ..Self::new()
        })
    }

    /// Facts for the connected model, or the Qu-32 before connecting.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let guard = self.session.read();
        guard.as_ref().map_or(self.planned, |live| live.facts)
    }
}
