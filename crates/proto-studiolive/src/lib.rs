//! PreSonus StudioLive Series III driver. UCNet over TCP.
pub mod dynamics;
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
pub mod tree;
pub mod wire;

mod driver;
mod link;

use openfader_transport::session_slot::SessionSlot;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct StudioLiveDriver {
    pub session: SessionSlot<link::Live>,
    planned: models::Facts,
}

impl Default for StudioLiveDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioLiveDriver {
    pub fn new() -> Self {
        Self {
            session: SessionSlot::default(),
            planned: models::offline(),
                                }
    }

    /// A driver that describes this model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        let facts = models::offline_facts(model)?;
        Some(Self {
            planned: facts,
            ..Self::new()
        })
    }

    /// Facts for the connected model, or the StudioLive 32SC before connecting.
    pub fn model_facts(&self) -> models::Facts {
        let guard = self.session.read();
        guard
            .as_ref()
            .map_or_else(|| self.planned.clone(), |live| live.facts())
    }
}
