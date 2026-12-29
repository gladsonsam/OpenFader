//! Behringer X32 and Midas M32. OSC over UDP port 10023.
//!
//! A setting counts as written only after it was read back.
pub mod addrs;
mod codec;
pub mod console_controls;
mod discovery;
mod driver;
mod effect_inserts;
pub mod fx;
pub mod groups;
mod headamp_table;
mod inbound;
mod input_processors;
mod lifecycle;
mod mapping;
mod mixer_setup;
pub mod models;
pub mod native;
mod observed;
mod preamp;
mod presentation;
mod recall;
pub mod routing;
pub mod scene_file;
mod rta;
pub mod sends;
mod solo;
pub mod soundcheck;
mod stereo_link;
pub(crate) mod telemetry;

pub use addrs::{X32_STRIPS, X32_TOPOLOGY};
pub use codec::{db_to_fader as fader_position, fader_db};
pub use driver::send_level_agrees;
pub use input_processors::{threshold_agrees, threshold_steps};
pub use stereo_link::STEREO_PAIRS;
pub use telemetry::{fx_return_strips, fx_target};

use lifecycle::Link;
use openfader_core::ParamUpdate;
use std::{
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

/// Equal steps of the whole fader travel.
pub const FADER_STEPS: u16 = (codec::FADER_WIRE_STEPS - 1) as u16;

const QUERY_TIMEOUT: Duration = Duration::from_millis(700);

pub struct X32Driver {
    link: RwLock<Option<Link>>,
    /// The model described while no console is connected.
    planned: &'static models::ModelFacts,
    lifecycle: tokio::sync::Mutex<()>,
    writes: tokio::sync::RwLock<()>,
    /// Writes to one setting take turns when they share `writes`.
    setting_writes: [tokio::sync::Mutex<()>; 64],
    /// Edits that need the same stereo link read it once.
    link_reads: [tokio::sync::Mutex<()>; stereo_link::STEREO_PAIRS.len()],
    console_epoch: std::sync::atomic::AtomicU64,
    updates: broadcast::Sender<ParamUpdate>,
    last_control: Arc<Mutex<Option<Instant>>>,
    pub(crate) telemetry: Arc<telemetry::Telemetry>,
    rta: openfader_core::analyzer::Analyzer,
    rta_loan: rta::SharedLoan,
    shared: Arc<openfader_core::shared_controls::SharedControls>,
    inserts: Arc<openfader_core::effect_inserts::EffectInserts>,
    pub(crate) native: std::sync::Mutex<native::NativeState>,
    scene_names: Arc<Mutex<native::SceneNames>>,
    snapshot_log: openfader_core::snapshot_history::SnapshotLog,
    position_ear: Arc<native::current::Ear>,
    name_changes: tokio::sync::watch::Sender<openfader_core::mixer_name::Change>,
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
            planned: models::offline(),
            lifecycle: tokio::sync::Mutex::new(()),
            writes: tokio::sync::RwLock::new(()),
            setting_writes: std::array::from_fn(|_| tokio::sync::Mutex::new(())),
            link_reads: std::array::from_fn(|_| tokio::sync::Mutex::new(())),
            console_epoch: std::sync::atomic::AtomicU64::new(1),
            updates: broadcast::channel(2048).0,
            last_control: Arc::new(Mutex::new(None)),
            telemetry: Arc::new(telemetry::Telemetry::default()),
            rta: Default::default(),
            rta_loan: rta::SharedLoan::default(),
            shared: Default::default(),
            inserts: Default::default(),
            native: std::sync::Mutex::new(native::NativeState::default()),
            scene_names: Default::default(),
            snapshot_log: Default::default(),
            position_ear: Default::default(),
            name_changes: tokio::sync::watch::channel(Default::default()).0,
        }
    }

    /// A driver that describes this model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        Some(Self {
            planned: models::facts(model)?,
            ..Self::new()
        })
    }

    /// Facts for the connected console. A console without them never connects.
    pub fn model_facts(&self) -> &'static models::ModelFacts {
        let link = self.link.read().unwrap();
        link.as_ref().map_or(self.planned, |link| link.facts)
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
