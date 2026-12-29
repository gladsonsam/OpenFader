//! PreSonus StudioLive Series III driver. UCNet over TCP.
pub mod dynamics;
pub mod effects;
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

use link::Live;
use openfader_core::ParamUpdate;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

/// Default control port.
pub const PORT: u16 = link::PORT;

pub struct StudioLiveDriver {
    link: RwLock<Option<Live>>,
    planned: models::Facts,
    lifecycle: tokio::sync::Mutex<()>,
    updates: broadcast::Sender<ParamUpdate>,
    hold: Arc<AtomicBool>,
}

impl Default for StudioLiveDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioLiveDriver {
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
        let facts = models::offline_facts(model)?;
        Some(Self {
            planned: facts,
            ..Self::new()
        })
    }

    /// Facts for the connected model, or the StudioLive 32SC before connecting.
    pub fn model_facts(&self) -> models::Facts {
        let guard = self.link.read().unwrap();
        guard
            .as_ref()
            .map_or_else(|| self.planned.clone(), |live| live.facts())
    }
}
