//! Session configuration, stored scene values, recall scope, and shared state models.

use super::*;

/// A scene of the library. Copies share it, and so they share its text in the
/// file. Whoever changes a copy gets a scene of their own without a text.
#[derive(Clone, Debug)]
pub struct KeptScene {
    scene: Arc<StoredScene>,
    text: Arc<std::sync::OnceLock<String>>,
}

impl KeptScene {
    /// Its text in the file, from `make` where there is none yet.
    pub(crate) fn text_or(
        &self,
        make: impl FnOnce(&StoredScene) -> Result<String, String>,
    ) -> Result<&str, String> {
        if let Some(text) = self.text.get() {
            return Ok(text);
        }
        let text = make(&self.scene)?;
        Ok(self.text.get_or_init(|| text))
    }

    pub fn to_scene(&self) -> StoredScene {
        StoredScene::clone(&self.scene)
    }
}

impl From<StoredScene> for KeptScene {
    fn from(scene: StoredScene) -> Self {
        Self {
            scene: Arc::new(scene),
            text: Arc::default(),
        }
    }
}

impl std::ops::Deref for KeptScene {
    type Target = StoredScene;
    fn deref(&self) -> &StoredScene {
        &self.scene
    }
}

impl std::ops::DerefMut for KeptScene {
    fn deref_mut(&mut self) -> &mut StoredScene {
        self.text = Arc::default();
        Arc::make_mut(&mut self.scene)
    }
}

/// Named scene with an optional full typed snapshot.
#[derive(Clone, Debug)]
pub struct StoredNamedScene {
    legacy: Arc<openfader_core::show::Scene>,
    full: Option<KeptScene>,
}

impl StoredNamedScene {
    pub fn from_full(snapshot: impl Into<KeptScene>) -> Self {
        let mut snapshot = snapshot.into();
        // Identity is internal only; named scenes never occupy a numbered slot.
        snapshot.number = 1;
        let legacy = openfader_core::show::Scene {
            name: snapshot.name.clone(),
            main_fader: snapshot.main_fader,
            strips: snapshot
                .strips
                .iter()
                .map(|s| openfader_core::show::SceneStrip {
                    strip: openfader_core::StripId(s.strip),
                    name: s.name.clone(),
                    fader: s.fader,
                    mute: s.mute,
                    params: s
                        .params
                        .iter()
                        .filter_map(|(k, v)| {
                            let value = match v {
                                serde_json::Value::Bool(b) => openfader_core::ParamValue::Bool(*b),
                                serde_json::Value::String(s) => {
                                    openfader_core::ParamValue::Text(s.clone())
                                }
                                serde_json::Value::Number(n) => {
                                    openfader_core::ParamValue::Float(n.as_f64()? as f32)
                                }
                                _ => return None,
                            };
                            Some((k.clone(), value))
                        })
                        .collect(),
                })
                .collect(),
            notes: Default::default(),
        };
        Self {
            legacy: Arc::new(legacy),
            full: Some(snapshot),
        }
    }
    pub fn full(&self) -> Option<&StoredScene> {
        self.full.as_deref()
    }
    pub(crate) fn kept(&self) -> Option<&KeptScene> {
        self.full.as_ref()
    }
    pub fn into_legacy(self) -> anyhow::Result<openfader_core::show::Scene> {
        if self.full.is_some() {
            anyhow::bail!("full named scene requires full-state recall");
        }
        Ok(Arc::unwrap_or_clone(self.legacy))
    }
}
impl From<openfader_core::show::Scene> for StoredNamedScene {
    fn from(legacy: openfader_core::show::Scene) -> Self {
        Self {
            legacy: Arc::new(legacy),
            full: None,
        }
    }
}
impl std::ops::Deref for StoredNamedScene {
    type Target = openfader_core::show::Scene;
    fn deref(&self) -> &Self::Target {
        &self.legacy
    }
}

/// Engine-owned ordered named-show library.
#[derive(Clone, Debug)]
pub struct StoredShow {
    pub name: String,
    pub scenes: Vec<StoredNamedScene>,
    /// Keys of the strips that a recall from this show leaves as they are.
    pub protected: Vec<String>,
}

impl StoredShow {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scenes: Vec::new(),
            protected: Vec::new(),
        }
    }

    pub fn add_scene(&mut self, scene: impl Into<StoredNamedScene>) {
        let scene = scene.into();
        if let Some(slot) = self.scenes.iter_mut().find(|s| s.name == scene.name) {
            *slot = scene;
        } else {
            self.scenes.push(scene);
        }
    }

    pub fn get(&self, name: &str) -> Option<&StoredNamedScene> {
        self.scenes.iter().find(|s| s.name == name)
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.scenes.len();
        self.scenes.retain(|s| s.name != name);
        self.scenes.len() != before
    }
}

/// Link re-broadcast interval (R2): the `link` event goes out on every
/// change plus on this cadence with a fresh round-trip measurement.
pub const LINK_INTERVAL: Duration = Duration::from_secs(2);
/// Clients hear that a connected mixer does not answer after this long.
pub const SILENT_AFTER: Duration = Duration::from_secs(2);
/// A longer gap between two looks at the clock means that this device slept.
/// Mixers stop to report changes ten seconds after the last request, and that
/// one can be five seconds old when the sleep starts.
pub const SLEPT_AFTER: Duration = Duration::from_secs(4);
/// Faders wait at most this long for the levels to be read again after that.
pub const LEVELS_AGAIN: Duration = Duration::from_secs(3);
/// How long the mixer has to answer when somebody waits for the verdict.
pub const LINK_CHECK_TIMEOUT: Duration = Duration::from_secs(1);
/// Pause after a missed answer in such a check.
pub const LINK_CHECK_PAUSE: Duration = Duration::from_millis(300);

/// R2 file-transfer upload cap (16 MiB): bounds one WS JSON frame's base64
/// payload so a bad client cannot blow the engine's memory.
pub const FILE_MAX_BYTES: usize = 16 << 20;

/// Per-desk verify cap inside [`Cmd::Scan`]: the linked-desk info query plus
/// the unicast probe fallback. Keeps a connected-but-unresponsive driver from
/// stretching a scan past the broadcast budget (the UI allows ~10 s).
pub(super) const SCAN_VERIFY_TIMEOUT: Duration = Duration::from_millis(2200);

// A directed address may traverse a relay. Budget the complete protocol
// identification (TCP dial plus correlated reply), not just one local RTT.
// All registered providers share the bound; port reachability is never proof.
pub(super) const DIRECT_IDENTIFY_TIMEOUT: Duration = Duration::from_secs(10);

/// Validate a desk filename for `file_download` / `file_upload` (mirrors
/// the driver-side rules so bad names fail before touching the desk).
pub fn check_filename(name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 128 {
        anyhow::bail!("filename must be 1..=128 chars");
    }
    if name.contains(['/', '\\', '\0']) {
        anyhow::bail!("filename {name:?} must not contain path separators");
    }
    Ok(name.to_string())
}

/// R2 scene slot range: numbered library slots `001..=999`.
pub const SCENE_MIN: u16 = 1;
pub const SCENE_MAX: u16 = 999;

/// R2 FX poll interleave: every Nth param-poller tick also refreshes one
/// FX slot param (cache-only broadcast on change; silent on error).
pub const FX_POLL_EVERY: u64 = 4;

/// R2 default desk sample rate reported in `link`/`info` (all supported
/// desks run 48 kHz; a desk reporting otherwise is a finding, not a const
/// change).
pub const DESK_SAMPLE_RATE: u32 = 48000;

/// R2 scene numbers live in `001..=999` (`scene_save`/`scene_recall`).
pub fn validate_scene_n(n: u16) -> anyhow::Result<u16> {
    if !(SCENE_MIN..=SCENE_MAX).contains(&n) {
        anyhow::bail!("scene number {n} out of range 001..=999");
    }
    Ok(n)
}

/// Current unix time in seconds (scene `saved_at` / devices `scanned_at`).
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One stored R2 numbered scene: full-plane capture (every catalogue
/// writable value supported by each strip + main + FX + routing).
#[derive(Clone, Debug)]
pub struct StoredScene {
    pub number: u16,
    pub name: String,
    pub saved_at: u64,
    pub main_fader: Option<f32>,
    /// Per strip: name + fader + mute + extra catalogue params (JSON
    /// engineering values, excluding fader/mute/name which ride above).
    pub strips: Vec<StoredStrip>,
    /// FX rack snapshot (slot, type, on, bypass, normalized params).
    pub fx: Vec<StoredFx>,
    /// Routing snapshot (positional strip + stable key, group, 1-based index).
    pub routing: Vec<StoredRoute>,
    /// Optional provider-owned mute group state; old scenes omit it.
    pub mute_groups: Option<StoredMuteGroups>,
    pub automix: Option<StoredAutomix>,
    pub output_taps: Option<StoredOutputTaps>,
    pub monitor: Option<StoredMonitor>,
    pub rta: Option<StoredRta>,
    pub output_eq: Option<StoredOutputEq>,
    pub link_settings: Option<StoredLinkSettings>,
    pub native_processors: Option<openfader_core::native_processor::NativeProcessorSnapshot>,
}

#[derive(Clone, Debug)]
pub struct StoredLinkSettings {
    pub provider: String,
    pub settings: openfader_core::link_settings::StereoLinkSettings,
}

#[derive(Clone, Debug)]
pub struct StoredOutputEq {
    pub provider: String,
    pub targets: Vec<StoredOutputEqTarget>,
}

#[derive(Clone, Debug)]
pub struct StoredOutputEqTarget {
    pub target: String,
    pub mode: u8,
    pub gains_db: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct StoredRta {
    pub provider: String,
    pub detector: u8,
    pub decay: f32,
}

#[derive(Clone, Debug)]
pub struct StoredMonitor {
    pub provider: String,
    pub values: Vec<StoredMonitorValue>,
}

#[derive(Clone, Debug)]
pub struct StoredMonitorValue {
    pub id: String,
    pub value: f32,
}

#[derive(Clone, Debug)]
pub struct StoredOutputTaps {
    pub provider: String,
    pub values: Vec<openfader_core::routing::OutputTapState>,
}

#[derive(Clone, Debug)]
pub struct StoredAutomix {
    pub provider: String,
    pub values: [bool; 4],
}

#[derive(Clone, Debug)]
pub struct StoredMuteGroups {
    pub provider: String,
    pub masters: Vec<bool>,
    pub memberships: Vec<StoredMuteGroupMembership>,
}

#[derive(Clone, Debug)]
pub struct StoredMuteGroupMembership {
    pub strip: u16,
    pub key: String,
    pub mask: u32,
}

/// One strip's contribution to a [`StoredScene`].
#[derive(Clone, Debug)]
pub struct StoredStrip {
    pub strip: u16,
    /// Stable strip key at capture (`ch/01`, …, `main`): `None` for scenes
    /// captured before keys existed. Recall resolves it against the active
    /// topology first and falls back to `strip`.
    pub key: Option<String>,
    pub name: String,
    pub fader: f32,
    pub mute: bool,
    pub params: HashMap<String, Value>,
}

/// One routing row in a [`StoredScene`]: the positional strip plus its
/// stable key at capture (desk-switch survival, same rule as
/// [`StoredStrip::key`]). The `group`/`index` are 1-based desk sockets.
#[derive(Clone, Debug)]
pub struct StoredRoute {
    /// Input target, or full `output/.../NN` destination ID for a non-strip
    /// output. Output rows have no strip key and recall with a fresh guard.
    pub target: String,
    pub strip: u16,
    pub key: Option<String>,
    pub group: String,
    pub index: u8,
}

/// Outcome of a serialized library commit (see
/// [`Engine::commit_with_capture_guard`]): memory was swapped in both cases —
/// committed durably, or renamed-but-unproven. Callers publish success
/// frames only on `Committed`.
pub(super) enum CommitDisposition {
    Committed { revision: u64 },
    Uncertain { revision: u64, error: String },
}

/// Scoped recall: which strips / param groups / globals a `scene_recall`
/// applies (`None` scope = full plane, the historical behavior). The
/// groups mirror the desk Edit-Snapshots layout: Source, Input, Config,
/// EQ, Dyn, Fdr-Pan, Mute, per-bus sends, per-FX sends; the globals are
/// Main LR, the FX rack and routing. Unknown group/global names are
/// ignored (never fail a recall); an empty allowlist recalls nothing in
/// that axis.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RecallScope {
    /// Strip allowlist (engine strip indices). `None` = all strips.
    #[serde(default)]
    pub strips: Option<Vec<u16>>,
    /// Stable strip-key allowlist (`ch/01`, …, `main`, `mix/..` legacy
    /// alias accepted): resolved against the active topology and unioned
    /// with `strips`. `None` = no key filter. Unknown keys are ignored
    /// (never fail a recall).
    #[serde(default)]
    pub strip_keys: Option<Vec<String>>,
    /// Param-group allowlist (see [`param_scope_group`]). Providers may override
    /// a parameter's group via `caps.params[].presentations[].recall_group`.
    /// WING adds `sends_matrix` and `sends_main`. `None` = all.
    #[serde(default)]
    pub groups: Option<Vec<String>>,
    /// Global allowlist (`main`, `fx`, `routing`, `mute_groups`, `automix`, `monitor`, `rta`, `link_settings`).
    /// None includes legacy globals. Monitor, RTA and link settings require explicit entries
    /// whenever a scope is supplied; an absent scope includes all three.
    #[serde(default)]
    pub globals: Option<Vec<String>>,
}

impl RecallScope {
    /// Key-aware strip match against the active topology: union semantics
    /// both lists absent means all strips; otherwise a strip matches when
    /// its index is in `strips` OR its canonical key (see
    /// [`openfader_core::strip_key_for_index`]) is in `strip_keys`. Unknown
    /// keys never match (they name strips from another desk, not a failure).
    pub fn matches_strip(&self, strip: u16, topology: &[openfader_core::StripFamily]) -> bool {
        if self.strips.is_none() && self.strip_keys.is_none() {
            return true;
        }
        if self.strips.as_ref().is_some_and(|s| s.contains(&strip)) {
            return true;
        }
        let Some(keys) = self.strip_keys.as_ref() else {
            return false;
        };
        openfader_core::strip_key_for_index(topology, strip as usize).is_some_and(|canon| {
            keys.iter().any(|want| {
                openfader_core::parse_strip_key(want).is_some_and(|(wf, wi)| {
                    openfader_core::parse_strip_key(&canon)
                        .is_some_and(|(cf, ci)| wf == cf && wi == ci)
                })
            })
        })
    }
    pub fn allows_group(&self, group: &str) -> bool {
        self.groups
            .as_ref()
            .is_none_or(|g| g.iter().any(|x| x == group))
    }
    pub fn allows_param(&self, id: &str) -> bool {
        self.allows_group(param_scope_group(id))
    }
    /// Apply the active provider's local-scene classification when present.
    /// The legacy helper above remains available to existing API callers.
    pub fn allows_param_for(&self, driver: &dyn DynDriver, id: &str) -> bool {
        self.allows_group(
            driver
                .param_recall_group(id)
                .unwrap_or_else(|| param_scope_group(id)),
        )
    }
    pub fn allows_global(&self, global: &str) -> bool {
        self.globals
            .as_ref()
            .is_none_or(|g| g.iter().any(|x| x == global))
    }
    /// Opt-in globals: a supplied scope must name them explicitly.
    pub(crate) fn names_global(&self, global: &str) -> bool {
        self.globals
            .as_ref()
            .is_some_and(|g| g.iter().any(|x| x == global))
    }
}

/// Catalogue param id -> recall scope group (the desk Edit-Snapshots
/// columns). `fader`/`pan` ride Fdr-Pan, `mute` rides Mute, `name`/
/// `link`/`color` ride Config. Send numbering differs between mixers, so
/// each driver classifies its own sends in `param_recall_group`.
/// Anything unrecognized falls back to Config (never silently dropped
/// from a partial recall, Config off excludes it like the rest).
pub fn param_scope_group(id: &str) -> &'static str {
    if id == "fader" || id == "pan" || id == "balance" {
        return "fader_pan";
    }
    if id == "mute" {
        return "mute";
    }
    if id == "source" {
        return "source";
    }
    if matches!(
        id,
        "gain" | "trim" | "phantom" | "polarity" | "delay_on" | "delay_ms"
    ) {
        return "input";
    }
    if id == "link" || id == "color" || id == "name" {
        return "config";
    }
    // Bands are numbered, e.g. eq1_gain.
    let band = |rest: &str| rest.starts_with(|c: char| c == '_' || c.is_ascii_digit());
    if id.strip_prefix("eq").is_some_and(band) || id.starts_with("hpf_") {
        return "eq";
    }
    if id.starts_with("gate_") || id.starts_with("comp_") || id.starts_with("dyn_") {
        return "dyn";
    }
    "config"
}

/// One FX slot's contribution to a [`StoredScene`].
#[derive(Clone, Debug)]
pub struct StoredFx {
    pub slot: u8,
    pub fx_type: String,
    pub on: bool,
    pub bypass: bool,
    pub params: BTreeMap<String, f32>,
    /// Optional provider-specific FX insert state. Legacy scenes omit it.
    pub insert: Option<StoredFxInsert>,
}

#[derive(Clone, Debug)]
pub struct StoredFxInsert {
    pub provider: String,
    pub enabled: bool,
}

pub(super) fn pv_bool(value: &ParamValue) -> Option<bool> {
    if let ParamValue::Bool(v) = value {
        Some(*v)
    } else {
        None
    }
}

/// Stable event keys for 0-based bus, subgroup and mute-group masters.
pub(super) fn bus_event_key(bus: u8) -> Option<String> {
    Some(openfader_core::strip_key(
        "bus",
        bus.saturating_add(1) as u16,
    ))
}
pub(super) fn subgroup_event_key(group: u8) -> Option<String> {
    Some(format!("subgroup/{:02}", group.saturating_add(1)))
}
pub(super) fn mute_group_event_key(group: u8) -> Option<String> {
    Some(format!("mgroup/{:02}", group.saturating_add(1)))
}

/// Whether `index` lies in a topology family of `kind`.
pub(super) fn strip_is_kind(
    topo: &[openfader_core::StripFamily],
    kind: openfader_core::StripKind,
    index: usize,
) -> bool {
    topo.iter()
        .any(|f| f.kind == kind && (f.first..f.first + f.count).contains(&index))
}

pub(super) type ReadFailures = HashMap<(String, u16, String), (u8, Instant)>;

/// Output relationships, resettable FX targets and factory FX presets, as last
/// sent beside the destination controls.
pub(super) type DestinationExtras = (
    Vec<openfader_core::output_relationships::OutputRelationship>,
    Vec<String>,
    Vec<openfader_core::fx::FxFactoryPreset>,
);

/// Receive ordering and snapshot publication share one short, non-async lock.
pub(super) struct SyncState {
    pub(super) epoch: Instant,
    pub(super) revision: u64,
    pub(super) received: HashMap<(u16, String), (Instant, u64)>,
    /// When a write ended that the mixer did not confirm yet. A read sent
    /// before then may hold the value from before the write.
    pub(super) unconfirmed: HashMap<(u16, String), Instant>,
    /// When a value changed on a mixer that is searched for changes. The
    /// search cannot see one that changes back before the next look.
    pub(super) moved: HashMap<(u16, String), Instant>,
    pub(super) typed: BTreeMap<String, Event>,
    pub(super) master_recovery: Option<super::master_recovery::MasterRecovery>,
    pub(super) destination_controls: Vec<openfader_core::destinations::DestinationControl>,
    pub(super) destination_sample: Option<Instant>,
    pub(super) destination_sent: Option<Instant>,
    pub(super) destination_refresh: bool,
    /// None until the whole view went out, and again when clients drop it.
    pub(super) destination_extras: Option<DestinationExtras>,
    /// Driver and labels in the catalogue that opened this session.
    pub(super) caps_labels: Option<(String, Vec<(&'static str, String)>)>,
}
impl Default for SyncState {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            revision: 0,
            received: HashMap::new(),
            unconfirmed: HashMap::new(),
            moved: HashMap::new(),
            typed: BTreeMap::new(),
            master_recovery: None,
            destination_controls: Vec::new(),
            destination_sample: None,
            destination_sent: None,
            destination_refresh: false,
            destination_extras: None,
            caps_labels: None,
        }
    }
}

/// Engine-side FX rack row (runtime mirror of the driver's rack).
#[derive(Clone, Debug)]
pub(super) struct FxSlotRt {
    pub(super) slot: u8,
    pub(super) fx_type: String,
    pub(super) on: bool,
    pub(super) bypass: bool,
    pub(super) params: BTreeMap<String, f32>,
}

/// The selected model is a label. Only the original editor has these values.
/// A device review must establish its own identity, baseline and receipts.
#[derive(Clone, Debug, Default)]
pub struct OfflineState {
    pub active: bool,
    pub changes: Vec<OfflineChange>,
    pub(super) draft: Option<offline::Draft>,
    pub(super) review: Option<offline::Review>,
}

/// R2 link state behind the `link` event.
#[derive(Clone, Debug)]
pub struct LinkState {
    pub state: String,
    pub name: String,
    pub ip: String,
    pub fs: u32,
    pub latency_ms: f32,
    pub device_id: Option<String>,
    /// A model that is prepared without a connection.
    pub offline: bool,
}

impl Default for LinkState {
    fn default() -> Self {
        Self {
            state: "disconnected".to_string(),
            name: String::new(),
            ip: String::new(),
            fs: DESK_SAMPLE_RATE,
            latency_ms: 0.0,
            device_id: None,
            offline: false,
        }
    }
}

/// Legacy simulator envelope-activity budget (first N inputs only).
/// Driver audio spectra use the full topology and never use this cap.
///
/// 16 covers a full drum/band layer on typical 16/24/32ch surfaces while
/// keeping the source-rate fanout bounded: 16 msgs x 64 floats/tick stays
/// well under one MTU-friendly JSON burst per tick. Channels beyond this cap
/// still stream `meters` levels.
pub const SPECTRUM_CHANNELS: usize = 16;

/// Legacy simulator GR fanout budget. Hardware uses its full topology.
pub const GR_CHANNELS: usize = 16;

/// Default per-strip lock TTL: holder id + expiry, refreshed by holder
/// activity, auto-released on disconnect/expiry.
pub const LOCK_TTL: Duration = Duration::from_secs(60);

/// Param-plane poller tick: one pipelined batch per tick (`max_inflight`
/// driver queries per tick; the 50 ms tick = 80 q/s at the default budget
/// of 4). The poller runs on its own task and never blocks
/// fader/meter traffic.
pub const PARAM_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Consecutive-timeout tolerance before a poll pair drops: a single lost
/// datagram on venue wifi must not evict a live param (eviction also flips
/// `caps.unsupported`, hiding the control until reconnect). Unknown/
/// unsupported params still drop on the first failure.
pub const POLL_TIMEOUT_STRIKES: u8 = 3;

/// Startup options for [`Engine::new`].
#[derive(Clone)]
pub struct EngineConfig {
    /// Strip-lock TTL (production: [`LOCK_TTL`]).
    pub lock_ttl: Duration,
    /// Param-plane poll tick (production: [`PARAM_POLL_INTERVAL`]).
    pub poll_interval: Duration,
    /// Interactive hosts need a full parameter view on startup and session
    /// switches, including local sources that otherwise fill on demand.
    pub hydrate_on_connect: bool,
    /// Optional sim desk preset (hardware drivers ignore it).
    pub preset: Option<openfader_sim::SimPreset>,
    /// R2 scene library directory: the combined numbered+named library
    /// persists as versioned `scenes.json` here and reloads on the next
    /// [`Engine::new`]. Load is strict whole-document: a corrupt file
    /// latches a visible library error and blocks overwriting writes
    /// until reset or restart. `None` = in-memory only (tests default
    /// here and pass a temp dir when they want persistence).
    pub data_dir: Option<PathBuf>,
    /// Also keep the addresses of found mixers in `data_dir`, so that a scan
    /// asks them again after a restart.
    pub keep_addresses: bool,
    /// R2 poller pipelining: max concurrent driver queries per tick.
    /// `None` in config = per-driver default (see [`DynDriver::poll_inflight`]).
    /// `--poll-inflight` sets this.
    pub poll_inflight: Option<usize>,
    /// R2 LAN scanner (default: [`RealScanner`]). Tests inject a fake so
    /// discovery never touches the network.
    pub scanner: Option<Arc<dyn DeviceScanner>>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            lock_ttl: LOCK_TTL,
            poll_interval: PARAM_POLL_INTERVAL,
            hydrate_on_connect: false,
            preset: None,
            data_dir: None,
            keep_addresses: true,
            poll_inflight: None,
            scanner: None,
        }
    }
}
