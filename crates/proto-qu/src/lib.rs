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

use link::Live;
use openfader_core::ParamUpdate;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct QuDriver {
    link: RwLock<Option<Live>>,
    planned: &'static models::ModelFacts,
    lifecycle: tokio::sync::Mutex<()>,
    updates: broadcast::Sender<ParamUpdate>,
    hold: Arc<AtomicBool>,
}

impl Default for QuDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl QuDriver {
    pub fn new() -> Self {
        Self {
            link: RwLock::new(None),
            planned: models::offline(),
            lifecycle: tokio::sync::Mutex::new(()),
            updates: broadcast::channel(8192).0,
            hold: Arc::new(AtomicBool::new(false)),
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
        let guard = self.link.read().unwrap();
        guard.as_ref().map_or(self.planned, |live| live.facts)
    }
}
