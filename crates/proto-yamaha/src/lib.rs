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

use link::Live;
use openfader_core::ParamUpdate;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct YamahaDriver {
    link: RwLock<Option<Live>>,
    planned: &'static models::ModelFacts,
    offline_planned: bool,
    lifecycle: tokio::sync::Mutex<()>,
    updates: broadcast::Sender<ParamUpdate>,
    hold: Arc<AtomicBool>,
}

impl Default for YamahaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl YamahaDriver {
    pub fn new() -> Self {
        Self {
            link: RwLock::new(None),
            planned: models::offline(),
            offline_planned: false,
            lifecycle: tokio::sync::Mutex::new(()),
            updates: broadcast::channel(8192).0,
            hold: Arc::new(AtomicBool::new(false)),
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
        let guard = self.link.read().unwrap();
        guard.as_ref().map_or(*self.planned, |live| live.facts)
    }
}
