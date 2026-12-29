//! Behringer WING family provider. OSC control on UDP 2223; native meter
//! requests on TCP 2222. Reference: WING Remote Protocols V3.0.5-1 and
//! <https://github.com/dannyfiresnake/libwing> (protocol cross-check only).
//! No successful UDP send is treated as a confirmed desk value.
mod catalogue;
mod changes;
mod console_controls;
mod console_metadata;
mod control;
mod current_scene;
pub mod delay;
mod discovery;
mod driver;
mod effect_inserts;
pub mod filters;
pub mod fx;
mod gain_reduction;
pub mod groups;
mod input_processors;
mod inserts;
mod key_listen;
mod lifecycle;
pub mod mapping;
mod media;
mod meters;
mod mixer_setup;
pub mod models;
pub mod native;
pub mod outputs;
mod preamp_users;
mod presentation;
mod push;
mod processors;
mod routing;
mod rta;
mod scene_check;
mod section_read;
pub mod sends;
mod shared;
mod shared_reads;
mod show_library;
mod sidechain;
pub mod soundcheck;
pub mod source;
mod told;
mod words;
pub(crate) use catalogue::capabilities;
pub use inserts::WEIGHT_STEP as AUTOMIX_WEIGHT_STEP;
pub use processors::validate_complete_native_processor_snapshot;
pub use routing::{side_names, ROUTING_GROUPS};
pub use shared::monitor_page;
pub use sidechain::{listen as key_listen_of, loads_later, KEY_LISTENS};

use lifecycle::Link;
use openfader_core::ParamUpdate;
use std::{
    sync::{atomic::{AtomicBool, AtomicU64}, Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, watch};
const QUERY_TIMEOUT: Duration = Duration::from_millis(700);

pub struct WingDriver {
    link: RwLock<Option<Link>>,
    /// The model described while no console is connected.
    planned: Option<&'static models::ModelFacts>,
    generation: AtomicU64,
    native_revision: AtomicU64,
    show_library: Mutex<show_library::State>,
    snapshot_log: openfader_core::snapshot_history::SnapshotLog,
    lifecycle: tokio::sync::Mutex<()>,
    shared_reads: shared_reads::SharedReads,
    changes: changes::Changes,
    scene_writes: scene_check::SceneWrites,
    preamp_users: Arc<preamp_users::PreampUsers>,
    pushes: push::SharedPushes,
    observed: Arc<input_processors::Observed>,
    outputs: outputs::Outputs,
    key_listen: key_listen::KeyListen,
    shared: Arc<openfader_core::shared_controls::SharedControls>,
    shared_defs: shared::Definitions,
    inserts: Arc<openfader_core::effect_inserts::EffectInserts>,
    rta: openfader_core::analyzer::Analyzer,
    rta_loan: rta::SharedLoan,
    rta_resting: watch::Sender<bool>,
    /// Held alone by a change that other strips depend on, and shared by the
    /// plain settings, which only exclude others on the same strip.
    writes: tokio::sync::RwLock<()>,
    strip_writes: Vec<tokio::sync::Mutex<()>>,
    /// The same for outputs, by group and number.
    output_writes: Vec<tokio::sync::Mutex<()>>,
    updates: broadcast::Sender<ParamUpdate>,
    last_control: Arc<Mutex<Option<Instant>>>,
    name_changes: watch::Sender<openfader_core::mixer_name::Change>,
    /// What the mixer's OSC remote lock last answered.
    remote_locked: AtomicBool,
    remote_lock_supported: AtomicBool,
    /// Send pan links read from the mixer, by strip and send slot.
    send_pan_links: Mutex<control::SendPanLinks>,
}
impl Default for WingDriver {
    fn default() -> Self {
        Self::new()
    }
}
impl WingDriver {
    pub fn new() -> Self {
        Self {
            link: RwLock::new(None),
            planned: None,
            generation: AtomicU64::new(0),
            native_revision: AtomicU64::new(0),
            show_library: Mutex::new(show_library::State::default()),
            snapshot_log: Default::default(),
            lifecycle: tokio::sync::Mutex::new(()),
            shared_reads: Default::default(),
            changes: Default::default(),
            scene_writes: Default::default(),
            preamp_users: Default::default(),
            pushes: Default::default(),
            observed: Default::default(),
            outputs: Default::default(),
            key_listen: Default::default(),
            shared: Default::default(),
            shared_defs: Default::default(),
            inserts: Default::default(),
            rta: Default::default(),
            rta_loan: Default::default(),
            rta_resting: watch::channel(false).0,
            writes: tokio::sync::RwLock::new(()),
            strip_writes: (0..mapping::STRIPS).map(|_| Default::default()).collect(),
            output_writes: (0..outputs::WRITE_LANES).map(|_| Default::default()).collect(),
            updates: broadcast::channel(2048).0,
            last_control: Arc::new(Mutex::new(None)),
            name_changes: watch::channel(Default::default()).0,
            remote_locked: AtomicBool::new(false),
            remote_lock_supported: AtomicBool::new(false),
            send_pan_links: Default::default(),
        }
    }
    /// A driver that describes this model without a connection.
    pub fn planned(model: &str) -> Option<Self> {
        Some(Self {
            planned: Some(models::facts(model)?),
            ..Self::new()
        })
    }
    pub(crate) fn has_legacy_dynamics_selectors(&self) -> bool {
        let link = self.link.read().unwrap();
        link.as_ref()
            .is_some_and(|link| catalogue::has_legacy_dynamics_selectors(&link.info.firmware))
    }
    /// What was proven about the mixer before this no longer holds.
    pub(crate) fn invalidate_native(&self) {
        self.native_revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
    pub fn param_scopes() -> Vec<(&'static str, &'static [openfader_core::StripKind])> {
        presentation::scopes()
    }
}
