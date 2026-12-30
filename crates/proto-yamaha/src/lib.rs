//! Yamaha TF, DM3 and DM7 mixer driver. Text protocol over TCP.
mod editor;
pub mod eq;
pub mod groups;
pub mod law;
pub mod library;
pub mod meters;
pub mod models;
pub mod outputs;
pub mod params;
pub mod sends;
pub mod solo;
pub mod strips;
pub mod wire;

mod driver;
mod link;

use openfader_transport::session_slot::SessionSlot;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct YamahaDriver {
    pub session: SessionSlot<link::Live>,
    planned: &'static models::ModelFacts,
    offline_planned: bool,
}

impl Default for YamahaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl YamahaDriver {
    pub fn new() -> Self {
        Self {
            session: SessionSlot::default(),
            planned: models::offline(),
            offline_planned: false,
                                }
    }

    /// A driver that describes a model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        let facts = models::facts(model)?;
        Some(Self {
            planned: facts,
            offline_planned: true,
            ..Self::new()
        })
    }

    /// Facts for the connected model, or the TF5 before connecting.
    pub fn model_facts(&self) -> models::ModelFacts {
        let guard = self.session.read();
        guard.as_ref().map_or(*self.planned, |live| live.facts)
    }
}
