//! Behringer X32 / Midas M32 family provider. OSC control on UDP 10023.
//!
//! Unconfirmed writes are not reported as readback.
//!
//! Layout mirrors `proto-wing`: this file owns the session struct,
//! `addrs` the topology + wire roots, `codec` the engineering-unit
//! conversions, `mapping` the param plane, `lifecycle` the session +
//! identity validation, and the remaining modules one domain each.
pub mod addrs;
mod codec;
pub mod console_controls;
mod discovery;
mod driver;
pub mod fx;
pub mod groups;
mod inbound;
mod input_processors;
mod lifecycle;
mod link;
mod mapping;
pub mod models;
pub mod native;
mod observed;
mod preamp;
mod presentation;
mod recall;
pub mod routing;
mod rta;
pub mod sends;
mod solo;
pub mod soundcheck;
pub(crate) mod telemetry;

pub use addrs::{X32_STRIPS, X32_TOPOLOGY};
pub use driver::send_level_agrees;
pub use link::STEREO_PAIRS;

use lifecycle::Link;
use openfader_core::ParamUpdate;
use std::{
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

const QUERY_TIMEOUT: Duration = Duration::from_millis(700);

pub struct X32Driver {
    link: RwLock<Option<Link>>,
    lifecycle: tokio::sync::Mutex<()>,
    writes: tokio::sync::RwLock<()>,
    /// Writes to one setting take turns when they share `writes`.
    setting_writes: [tokio::sync::Mutex<()>; 64],
    /// Edits that need the same stereo link read it once.
    link_reads: [tokio::sync::Mutex<()>; link::STEREO_PAIRS.len()],
    console_epoch: std::sync::atomic::AtomicU64,
    updates: broadcast::Sender<ParamUpdate>,
    last_control: Arc<Mutex<Option<Instant>>>,
    pub(crate) telemetry: Arc<telemetry::Telemetry>,
    rta: Mutex<Option<rta::RtaStream>>,
    rta_loan: rta::SharedLoan,
    shared: Arc<openfader_core::shared_controls::SharedControls>,
    pub(crate) native: std::sync::Mutex<native::NativeState>,
}

impl Default for X32Driver {
    fn default() -> Self {
        Self::new()
    }
}

impl X32Driver {
    pub fn new() -> Self {
        Self {
            link: RwLock::new(None),
            lifecycle: tokio::sync::Mutex::new(()),
            writes: tokio::sync::RwLock::new(()),
            setting_writes: std::array::from_fn(|_| tokio::sync::Mutex::new(())),
            link_reads: std::array::from_fn(|_| tokio::sync::Mutex::new(())),
            console_epoch: std::sync::atomic::AtomicU64::new(1),
            updates: broadcast::channel(2048).0,
            last_control: Arc::new(Mutex::new(None)),
            telemetry: Arc::new(telemetry::Telemetry::default()),
            rta: Mutex::new(None),
            rta_loan: rta::SharedLoan::default(),
            shared: Default::default(),
            native: std::sync::Mutex::new(native::NativeState::default()),
        }
    }

    /// Facts for the connected console. A console without them never connects.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let link = self.link.read().unwrap();
        link.as_ref().map_or(models::offline(), |link| link.facts)
    }

    /// Whether the connected firmware has group assignments on every strip.
    pub fn has_output_groups(&self) -> bool {
        let link = self.link.read().unwrap();
        link.as_ref()
            .is_none_or(|link| models::has_output_groups(&link.info.firmware))
    }

    pub fn param_scopes() -> Vec<(&'static str, &'static [openfader_core::StripKind])> {
        presentation::scopes()
    }
}
