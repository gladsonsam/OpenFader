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

use link::Live;
use openfader_core::ParamUpdate;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

/// Default control port.
pub const PORT: u16 = link::PORT;
/// UDP port where the mixer answers discovery.
pub const DISCOVERY_PORT: u16 = link::DISCOVERY_PORT;

pub struct SqDriver {
    pub(crate) link: RwLock<Option<Live>>,
    pub(crate) planned: &'static models::ModelFacts,
    pub(crate) planned_known: bool,
    pub(crate) lifecycle: tokio::sync::Mutex<()>,
    pub(crate) updates: broadcast::Sender<ParamUpdate>,
    pub(crate) hold: Arc<AtomicBool>,
}

impl Default for SqDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl SqDriver {
    pub fn new() -> Self {
        Self {
            link: RwLock::new(None),
            planned: models::offline(),
            planned_known: false,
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
            planned_known: true,
            ..Self::new()
        })
    }

    /// Facts for the connected model, or the SQ-6 before connecting.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let guard = self.link.read().unwrap();
        guard.as_ref().map_or(self.planned, |live| live.facts)
    }
}
