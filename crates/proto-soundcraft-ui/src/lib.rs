//! Soundcraft Ui12, Ui16 and Ui24R driver. Text state over WebSocket.
pub mod automix;
mod console;
pub mod dynamics;
pub mod effects;
pub mod eq;
pub mod groups;
pub mod input;
pub mod law;
pub mod library;
pub mod meters;
pub mod models;
pub mod outputs;
pub mod params;
mod rta;
pub mod sends;
pub mod solo;
pub mod stereo;
pub mod strips;
pub mod wire;

pub mod defaults;
mod driver;
mod link;

use openfader_transport::session_slot::SessionSlot;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct SoundcraftUiDriver {
    pub session: SessionSlot<link::Live>,
    planned: &'static models::ModelFacts,
    spectrum: std::sync::Mutex<Option<rta::Loan>>,
}

impl Default for SoundcraftUiDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundcraftUiDriver {
    pub fn new() -> Self {
        Self {
            session: SessionSlot::default(),
            planned: models::offline(),
                                    spectrum: std::sync::Mutex::new(None),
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

    /// Facts for the connected model, or the Ui24R before connecting.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let guard = self.session.read();
        guard.as_ref().map_or(self.planned, |live| live.facts)
    }
}
