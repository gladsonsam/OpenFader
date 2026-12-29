//! [`Cmd`] in, [`Event`] out: the single protocol every adapter speaks.
//!
//! The JSON is byte-compatible with the `openfader-serve` WebSocket protocol
//! (see the private engine protocol notes): same `cmd`/`type` tags, same field
//! names, same shapes. Existing clients must not notice the move.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_driver() -> String {
    "sim".to_string()
}

/// Cancel a single pending FX preset write on the issuing client.
/// A confirmation already in progress continues to its normal receipt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FxPresetCancel {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub generation: u64,
    pub slot: u8,
}

/// A captured input group never accepts client fader values, mute states,
/// or saved restore positions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalGroupCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub destination: Option<String>,
    pub strips: Option<Vec<String>>,
    pub token: Option<String>,
    pub choice: Option<usize>,
}

/// Inputs that move together, kept for every device of this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedGroup {
    pub id: String,
    pub name: String,
    pub strips: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<[String; 2]>,
}

/// One group added or replaced by its id, or the id of one to remove.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedGroupChange {
    Save(SharedGroup),
    Remove(String),
}

/// Reads the shared groups of a mix. With `change` it changes one of them, and
/// with `groups` it replaces all, when `expected_revision` is still the last
/// one. A mix of linked buses is named by both keys with `+` between them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedGroupsCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<SharedGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<SharedGroupChange>,
}

/// A comparison can only name an engine-retained capture and desired
/// values. Never accept baseline values, scope or device data from a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixDraftCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub capture_id: Option<String>,
    pub edits: Option<Vec<MixDraftEdit>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebase: Option<Box<MixDraftReference>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<Vec<MixDraftField>>,
}

/// Detached, read-only history. It may request a new capture, never a
/// review or a write. Transport tokens are intentionally absent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixDraftReference {
    pub version: u8,
    pub driver: String,
    pub fader_intervals: u16,
    pub truncate_scale_bits: u32,
    pub targets: Vec<String>,
    pub rows: Vec<MixDraftOrigin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixDraftOrigin {
    pub key: String,
    pub name: String,
    pub source: String,
    pub source_witness: Option<String>,
    pub original_tick: u16,
    pub original_mute: bool,
    pub tick: u16,
    pub mute: bool,
}

/// Selection refers only to proposed fields on a one-use review.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixDraftField {
    pub key: String,
    pub field: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixDraftEdit {
    pub key: String,
    pub field: String,
    pub value: Value,
}

/// A temporary selection permits a single common threshold displacement.
/// No caller-provided per-input values, native guards or routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessorGroupCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub field: Option<String>,
    pub strips: Option<Vec<String>>,
    pub token: Option<String>,
    pub delta_db: Option<f64>,
}

/// Apply can only choose an exact relative dB offset from the private
/// provider review. Clients never supply targets or native routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GainCompensationCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    /// Absence retains the original control. Any alternative must come
    /// from the current provider and is bound for the whole review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub key: Option<String>,
    pub preview_id: Option<String>,
    pub delta_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all_monitors: Option<bool>,
}

/// Preview identifies a pair by one stable key. Only the issuing client
/// may consume the server's single-use review.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputLinkCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub key: String,
    pub linked: bool,
    pub operation: String,
    pub preview_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputLinkChange {
    pub key: String,
    pub field: String,
    pub label: String,
    pub before: String,
    pub after: String,
}

/// Values carry the chosen settings of a preview. A secret is accepted only
/// with the confirmed change.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupActionCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub action: String,
    pub operation: String,
    #[serde(default)]
    pub values: openfader_core::setup_action::Values,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<openfader_core::setup_action::Secret>,
}

/// Only a read-only preset review accepts a stored document. Apply consumes
/// the server's preview for this client, connection and selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixCopyCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub source: Option<String>,
    pub destination: Option<String>,
    pub strips: Option<Vec<String>>,
    pub preview_id: Option<String>,
    /// Decoded strictly after correlation, so malformed documents get a
    /// normal rejected mix_copy_result without touching the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<Value>,
    /// Apply-only consent for the reviewed open destination. Omission by
    /// an older client cannot grant permission to mute a bus.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute_destination: Option<bool>,
}

/// The driver names eligible destinations, participants and tap choices.
/// Apply consumes one preview and can only repeat the original selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendTapBatchCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub destination: Option<String>,
    pub strips: Option<Vec<String>>,
    pub tap: Option<u16>,
    pub preview_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute_destination: Option<bool>,
}

/// A reviewed send accepts a relative offset. A separately captured Main
/// fader accepts one native tick. The two permit types never interchange.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorGroupCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub destination: Option<String>,
    pub strips: Option<Vec<String>>,
    pub capture_id: Option<String>,
    pub offset_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<u16>,
}

/// One explicit strip action. A level must match a complete provider
/// preset, including its displayed units. The engine pins it at review.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum LayerStep {
    Mute {
        strip: String,
        muted: bool,
    },
    Level {
        strip: String,
        fader: openfader_core::layer_action::Number,
    },
}

/// A named or numbered OpenFader scene, never a mixer snapshot slot.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerScene {
    pub revision: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show: Option<String>,
}

/// What to do with a show that was prepared without a connection. What touches
/// a mixer names the connection it was meant for.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PrepareAction {
    /// Every model with a driver, and what was prepared for it.
    Models,
    /// Read out everything that was prepared, for a file.
    Read,
    /// Put shows from a file in their places. Either all of them fit or
    /// nothing changes.
    Restore { shows: Vec<PreparedCopy> },
    /// Forget what was prepared for a model.
    Discard { driver: String, model: String },
    /// Take what the connected mixer has now, to work on it later. Without
    /// `replace`, earlier work is kept and its size is the answer.
    Take {
        epoch: u64,
        #[serde(default)]
        replace: bool,
    },
    /// Show where the connected mixer differs from the changes made to
    /// `model`, or with `whole` from everything known about it. The answer
    /// names what each row reaches of the `protected` strip keys.
    Compare {
        epoch: u64,
        model: String,
        #[serde(default)]
        whole: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        protected: Vec<String>,
    },
    /// Put these rows and effect slots of a comparison on the mixer, and
    /// nothing else. A row whose `needs` are not all there is refused. What
    /// reaches one of the `protected` strip keys is left out.
    Put {
        epoch: u64,
        review: u64,
        #[serde(default)]
        rows: Vec<usize>,
        #[serde(default)]
        effects: Vec<u8>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        protected: Vec<String>,
    },
    /// Show what `undo` would bring back, as rows of a comparison.
    Undoable { epoch: u64 },
    /// Bring back what was on the mixer before.
    Undo { epoch: u64, review: u64 },
}

impl PrepareAction {
    /// Whether it asks or changes the connected mixer.
    pub fn uses_mixer(&self) -> bool {
        !matches!(
            self,
            Self::Models | Self::Read | Self::Restore { .. } | Self::Discard { .. }
        )
    }
}

/// A prepared show outside of its place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreparedCopy {
    pub driver: String,
    pub model: String,
    /// The show as `read` gave it.
    pub show: Value,
    /// Another show of this model stays, unless this says otherwise.
    #[serde(default)]
    pub replace: bool,
}

/// Full local recall uses the same reviewed identity as selective recall.
/// The engine owns the fade and scope. A partial selection is never promoted
/// to full recall by ignoring unknown fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalRecallCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub scene: LayerScene,
    /// How long the levels take. The usual time without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_ms: Option<u64>,
}

/// Move the fader of one strip to a level in the given time. A hand, another
/// change of the fader or a recall ends it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelFadeCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    /// The stable key of the strip.
    pub key: String,
    /// Without a level, a fade of this fader ends where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f32>,
    #[serde(default)]
    pub fade_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelFadeStatus {
    Arrived,
    /// Somebody moved the fader or ended the fade.
    Taken,
    /// The fade could not go on. The level is somewhere on its way.
    Stopped,
    Refused,
}

/// Success means the engine finished its plan. A hardware write may carry
/// only provider acceptance. Partial means writes may already have occurred.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalRecallStatus {
    Success,
    Partial,
    Refused,
}

/// One explicit source from a local scene and the live input chosen
/// for its control. A mapping never carries the control's value.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerRemap {
    pub from: String,
    pub to: String,
    pub name: String,
    pub source: String,
}

// A present but null map must not fall through to same-strip recall.
fn deserialize_remap<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<LayerRemap>>, D::Error> {
    Vec::<LayerRemap>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerActionCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub actions: Option<Vec<LayerStep>>,
    /// The field + strips form resolves targets only from a pinned local scene.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<openfader_core::layer_action::Control>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strips: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<LayerScene>,
    #[serde(
        default,
        deserialize_with = "deserialize_remap",
        skip_serializing_if = "Option::is_none"
    )]
    pub remap: Option<Vec<LayerRemap>>,
    pub token: Option<String>,
    pub index: Option<usize>,
}

/// Preview identifies a live observation. Subsequent actions can only
/// reference the operator's own server-side review or verified receipt.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackEqCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub operation: String,
    pub key: Option<String>,
    pub token: Option<String>,
}

/// Client -> engine command.
///
/// Deserializes both `{"cmd":"focus","ch":N}` and
/// `{"cmd":"focus","chs":[...]}` into [`Cmd::Focus`]; `set_main_fader` is
/// accepted as an alias of `main_fader` (legacy command name).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Cmd {
    ConsoleControls {
        request_id: String,
        path: String,
    },
    ConsoleControlSet {
        request_id: String,
        epoch: u64,
        path: String,
        value: Value,
        revision: Value,
    },
    Connect {
        #[serde(default = "default_driver")]
        driver: String,
        addr: Option<String>,
    },
    Fader {
        ch: u16,
        value: f32,
        /// Stable strip key (`ch/01`, `bus/01`, …, `main`): accepted on
        /// every strip-targeted command and authoritative when it resolves
        /// against the active desk topology (desk-switch survival). `ch`
        /// stays required for wire compat; old clients never send `key`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    #[serde(alias = "set_main_fader")]
    MainFader {
        value: f32,
    },
    /// R2 Main LR master mute (`{"cmd":"main_mute","muted":true}`): all
    /// drivers with a main master (sim in-memory, X-Air `/lr/mix/on`
    /// rig-verified, DL32S native). Honest `unsupported` elsewhere.
    MainMute {
        muted: bool,
    },
    Mute {
        ch: u16,
        muted: bool,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 per-strip solo (`{"cmd":"solo","ch":0,"soloed":true}`, monitor
    /// bus only, never touches the FOH mix). Sim in-memory; X-Air
    /// `/-stat/solosw/NN` 1-based for channel strips (write + bank
    /// readback + clear live-verified XR18 FW 1.20 2026-10-18); honest
    /// `unsupported` elsewhere.
    Solo {
        ch: u16,
        soloed: bool,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Param {
        ch: u16,
        field: String,
        value: serde_json::Value,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// Apply only while captured parameter context still matches.
    ParamGuarded {
        ch: u16,
        field: String,
        value: serde_json::Value,
        #[serde(default)]
        key: Option<String>,
        expect: std::collections::BTreeMap<String, serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// Shared desk RTA interest while EQ is visible; null releases this client.
    SpectrumTarget {
        ch: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        epoch: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spectrum_epoch: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resume: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        solo_priority: bool,
    },
    Focus {
        ch: Option<u16>,
        chs: Option<Vec<serde_json::Value>>,
        /// The effect that is open, counted from 1. It is read before the
        /// other effects. 0 when none is open; without it nothing changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fx: Option<u8>,
    },
    /// The user selected this strip. Clients that follow select it too.
    SelectStrip {
        key: String,
    },
    /// The values behind the faders on screen, such as the send levels of one
    /// mix. Every load reads them right after the levels of the strips.
    ReadFirst {
        fields: Vec<String>,
    },
    /// The strips whose faders this client shows now. A mixer that is polled
    /// is asked more often for these.
    Shown {
        chs: Vec<u16>,
    },
    Lock {
        ch: u16,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Unlock {
        ch: u16,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    ListShows,
    CaptureScene {
        show: String,
        name: String,
    },
    RecallScene {
        show: String,
        name: String,
        #[serde(default)]
        fade_ms: Option<u64>,
    },
    DeleteScene {
        show: String,
        name: String,
    },
    /// R2 devices/connection: `{"cmd":"scan"}` re-runs discovery and
    /// broadcasts a fresh [`Event::Devices`] frame to every client.
    Scan,
    /// Verify only the supplied recent hosts, without connecting or sweeping.
    RefreshDevices {
        request_id: String,
        hosts: Vec<String>,
    },
    /// Broadcast discovery merged into the existing list; never connects.
    DiscoverDevices {
        request_id: String,
    },
    /// R2: connect one discovered device (`{"cmd":"connect_device",
    /// "id":"mon"}`). On sim this re-links the local model; on hardware
    /// drivers it dials the device address (UNVERIFIED-ON-RIG).
    ConnectDevice {
        id: String,
    },
    /// R2: add one desk by IP (`{"cmd":"probe","addr":"192.168.1.120"}`):
    /// directed unicast `/xinfo` (cross-subnet desks never answer broadcast
    /// discovery, but they DO answer unicast). On a reply the desk is
    /// upserted into the device list (`via: "manual"`), remembered
    /// (persisted for later scans) and the engine CONNECTS to it through
    /// the same path as [`Cmd::ConnectDevice`], Add-by-IP is a one-tap
    /// connect, and the refresh frames (`link`/`state`/`caps`/…) plus a
    /// [`Event::Devices`] frame go out. Silence is an honest error naming
    /// the address; a verified desk whose connect fails stays listed with a
    /// unicast [`Event::Error`]. Additive: older clients never send it.
    Probe {
        addr: String,
    },
    /// R2: forget saved mixer addresses
    /// (`{"cmd":"forget_saved_mixers","request_id":"…"}`): pure-local
    /// metadata clear — empties the in-memory remembered desk map and
    /// durably persists the empty map (`desks.json`) without any
    /// driver/query/connect/disconnect/probe/scan/native-view work.
    /// The correlated [`Event::DeviceOperationComplete`] (`operation:
    /// "forget_saved_mixers"`) always acks a valid `request_id`; without
    /// a data dir memory still clears with no error. Failures name only
    /// local storage (never audio state); pre-replace failures preserve
    /// map and disk, post-replace directory-sync failures report that
    /// saved mixers may have cleared.
    ForgetSavedMixers {
        request_id: String,
    },
    /// R2: drop the desk link (`{"cmd":"disconnect"}`); the engine keeps
    /// serving the last model read-only until the next connect.
    Disconnect,
    /// R2: request the [`Event::Info`] identity block (also sent on every
    /// connect).
    Info,
    Diagnostics {
        #[serde(default)]
        offset: usize,
    },
    /// Start or stop the check of the connected mixer. It only reads.
    MixerCheck {
        run: bool,
    },
    /// R2 numbered scene save (`{"cmd":"scene_save","n":1,"name":"Set 1"}`).
    /// Captures the FULL param-plane cache (every catalogue value of every
    /// strip + main), not just fader/mute.
    SceneSave {
        n: u16,
        name: String,
    },
    /// R2 numbered scene recall (`{"cmd":"scene_recall","n":1,
    /// "fade_ms":400}`). Faders ride the existing fade; every other param
    /// is applied through `set_param` in catalogue order. The optional
    /// `scope` (`{"strips":[0,1],"groups":["eq","mute"],
    /// "globals":["main"]}`) restricts the recall to those strips /
    /// param groups / globals (`None` = full plane).
    SceneRecall {
        n: u16,
        #[serde(default)]
        fade_ms: Option<u64>,
        #[serde(default)]
        scope: Option<crate::engine::RecallScope>,
    },
    /// R2: rename a numbered scene slot.
    SceneRename {
        n: u16,
        name: String,
    },
    /// R2: delete one numbered scene slot.
    SceneDelete {
        n: u16,
    },
    /// R2: delete the whole numbered scene library.
    SceneClear,
    /// R2 local-library status query (`{"cmd":"local_library_status"}`):
    /// unicasts a [`Event::LocalLibraryStatus`] with the durability health
    /// (`mode` memory|device, `status` ready|error|uncertain, monotonic
    /// `revision`, `error`, `bytes`). Works in memory mode too.
    LocalLibraryStatus,
    /// All shows and numbered snapshots as one document, for a backup. The
    /// `import` action of [`Cmd::LocalLibraryMutate`] takes it back.
    LocalLibraryDocument {
        request_id: String,
    },
    LocalLibraryRecall(LocalRecallCommand),
    LevelFade(LevelFadeCommand),
    /// Offline document operation. Does not select or access a mixer.
    SceneFile {
        request_id: String,
        action: Value,
    },
    LocalGroup(LocalGroupCommand),
    SharedGroups(SharedGroupsCommand),
    ProcessorGroup(ProcessorGroupCommand),
    MixDraft(MixDraftCommand),
    GainCompensation(GainCompensationCommand),
    InputLink(InputLinkCommand),
    SetupAction(SetupActionCommand),
    MixCopy(MixCopyCommand),
    SendTapBatch(SendTapBatchCommand),
    MonitorGroup(MonitorGroupCommand),
    LayerAction(LayerActionCommand),
    FeedbackEq(FeedbackEqCommand),
    NativeLibrary {
        request_id: String,
        driver: String,
        epoch: u64,
        action: Value,
        expected: Option<Value>,
    },
    MixerName {
        request_id: String,
        writer: String,
        driver: String,
        epoch: u64,
        action: openfader_core::mixer_name::Action,
    },
    LanRead {
        request_id: String,
        driver: String,
        epoch: u64,
    },
    LanWrite {
        request_id: String,
        driver: String,
        epoch: u64,
        expected: openfader_core::lan::LanSnapshot,
        desired: openfader_core::lan::LanConfiguration,
        apply_requested: bool,
    },
    NativeLibraryCancel {
        request_id: String,
    },
    /// R2 durable local-library mutation (`{"cmd":"local_library_mutate",
    /// `"request_id":"…","expected_revision":N,
    /// `"action":{"op":"save","n":1,"name":"Set 1"}}`): every numbered and
    /// named library write through one serialized atomic commit. The
    /// `expected_revision` must match the engine's current revision (stale
    /// dialogs are rejected); the result always arrives as a unicast
    /// [`Event::LocalLibraryResult`] correlated by `request_id`, plus
    /// `scenes`/`shows`/`local_library_status` broadcasts on success.
    LocalLibraryMutate {
        request_id: String,
        expected_revision: u64,
        action: LibraryAction,
    },
    /// R2: switch an FX slot's design type
    /// (`{"cmd":"fx_set_type","slot":1,"type":"Hall"}`).
    FxSetType {
        slot: u8,
        #[serde(rename = "type", alias = "fx_type")]
        fx_type: String,
    },
    FxSetTypeGuarded(openfader_core::fx::edit::Replace),
    /// R2: set one normalized FX param by id
    /// (`{"cmd":"fx_param","slot":1,"id":"mix","value":0.8}`).
    FxParam {
        slot: u8,
        id: String,
        value: f32,
    },
    /// A live parameter edit based on the slot's most recent FX event.
    FxParamGuarded(openfader_core::fx::edit::Edit),
    FxPresetCancel(FxPresetCancel),
    /// R2: bypass switch per FX slot.
    FxBypass {
        slot: u8,
        bypass: bool,
    },
    /// R2: on switch per FX slot.
    FxOn {
        slot: u8,
        on: bool,
    },
    /// One reviewed mapping step. Retain the other destinations as witnesses.
    RouteStep(RouteStepCommand),
    /// Provider destination identity, session and expected display guard.
    /// A null source clears; legacy patch commands remain supported.
    RoutePatch {
        driver: String,
        epoch: u64,
        destination: String,
        /// Exact `destinations[].guard` required for non-strip outputs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        guard: Option<serde_json::Value>,
        expected: String,
        source: Option<RoutingSource>,
    },
    /// R2: patch an input strip to a source socket
    /// (`{"cmd":"patch_set","strip":0,"group":"Lcl","index":1}`).
    PatchSet {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        target: String,
        strip: u16,
        group: String,
        index: u8,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2: clear one strip's patch (source reads back unpatched).
    PatchClear {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        target: String,
        strip: u16,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// Open a model of `driver` without a connection, to prepare a show for
    /// it. `fresh` forgets what was prepared so far. Without a driver, open
    /// the local simulator under a requested model label. Its topology and
    /// starting values come from the simulator itself then.
    Offline {
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    /// Shows prepared without a connection. Answered by `prepare_result`, with
    /// `prepare_progress` before it while something is sent.
    Prepare {
        request_id: String,
        action: PrepareAction,
    },
    /// Confirm retained local edits at the current epoch. This command
    /// has no device-bound review or hardware write authority.
    OfflinePush {
        #[serde(default)]
        confirm: bool,
    },
    /// Discard the recorded local change list at the current epoch.
    OfflineDiscard,
    /// Realtime negotiation (MR1): `{"cmd":"hello","binary_meters":true}`.
    /// Stores the per-client binary-meter preference and unicasts a
    /// [`Event::Hello`] ack. Missing `binary_meters` just re-acks the
    /// current preference (default off: JSON `meters`/`gr`/`spectrum`).
    /// R2 adds `"taps":true`: the client additionally wants per-strip meter
    /// taps (JSON `taps` frames, or WS BINARY type 3 when negotiated).
    /// `"meter_batches":true` replaces the per-channel `gr` and
    /// `automix_gain` frames with one `gr_batch` and one
    /// `automix_gain_batch` per meter tick.
    /// `"output_levels":true` replaces `output_meters` with `output_levels`,
    /// which names its outputs only now and then.
    /// `"strip_params":true`: the client follows `param` and `params` for
    /// strip names, faders and mutes, so it needs no full `state` after such
    /// a write. Every other `state` still arrives.
    /// `"destination_changes":true`: once a client holds the whole
    /// `destination_controls`, a change of a few rows arrives as
    /// `destination_changes` with only those rows. A client that cannot use
    /// one sends this again and gets the whole `destination_controls`.
    /// `"binary_outputs":true`: `output_levels` without names arrive as
    /// binary frames, see [`Event::levels_to_binary`].
    /// `"joined_params":true`: one text message can hold several `params`
    /// events, one per line.
    /// `"quiet":true`: nobody looks at this client now. It gets no meters
    /// until it sends `"quiet":false`. Everything else still arrives.
    /// `"spectrum":false`: the client shows no analyzer now. It gets no
    /// `spectrum` or `audio_spectrum` until it sends `"spectrum":true`.
    /// Without it a client gets them.
    /// `"meters":false`: the client shows no levels now. It gets none until
    /// it sends `"meters":true`, unlike with `quiet` the mixer goes on as
    /// before. The analyzer has its own word, see above. Without it a client
    /// gets them.
    Hello {
        binary_meters: Option<bool>,
        #[serde(default)]
        taps: Option<bool>,
        #[serde(default)]
        meter_batches: Option<bool>,
        #[serde(default)]
        strip_params: Option<bool>,
        #[serde(default)]
        output_levels: Option<bool>,
        #[serde(default)]
        destination_changes: Option<bool>,
        #[serde(default)]
        binary_outputs: Option<bool>,
        #[serde(default)]
        joined_params: Option<bool>,
        #[serde(default)]
        quiet: Option<bool>,
        #[serde(default)]
        spectrum: Option<bool>,
        #[serde(default)]
        meters: Option<bool>,
    },
    /// Provider-backed complete-block capture or guarded input recall step.
    InputProcessor {
        request_id: String,
        epoch: u64,
        ch: u16,
        key: String,
        /// A linked block must name its peer on capture and every step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        partner: Option<String>,
        processor: String,
        field: Option<String>,
        value: Option<serde_json::Value>,
        guard: Option<serde_json::Value>,
    },
    /// Complete native algorithm/parameter transaction with current block witness.
    FxPreset {
        request_id: String,
        epoch: u64,
        target: String,
        values: openfader_core::fx::FxPresetValues,
        guard: Vec<serde_json::Value>,
    },
    /// Provider-owned native reset, admitted only for explicitly witnessed sources.
    FxReset {
        request_id: String,
        epoch: u64,
        target: String,
        guard: Vec<serde_json::Value>,
    },
    /// Captured destination-wide edit; distinct from strip-local send taps.
    DestinationParam {
        /// Complete original processor descriptors for a guarded recall step.
        #[serde(default)]
        guard: Option<Vec<serde_json::Value>>,
        request_id: String,
        target: String,
        control: String,
        value: f32,
        expected: f32,
        /// Captured SyncEpoch; stale dialogs cannot edit another session.
        epoch: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 mix-bus master fader (`{"cmd":"bus_fader","bus":0,"value":0.75}`):
    /// 0-based bus over `0..bus_count()` (sim/XR18 bus strips, DL32S aux
    /// masters). Honest `unsupported` where the driver has no bus masters.
    BusFader {
        bus: u8,
        value: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 mix-bus master mute (`{"cmd":"bus_mute","bus":0,"muted":true}`).
    BusMute {
        bus: u8,
        muted: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 subgroup master fader (`{"cmd":"subgroup_fader","group":0,
    /// "value":0.75}`): 0-based over `0..subgroup_count()` (sim in-memory,
    /// DL32S native; XR18 has no subgroups, honest `unsupported`).
    SubgroupFader {
        group: u8,
        value: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 subgroup master mute.
    SubgroupMute {
        group: u8,
        muted: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 channel -> subgroup membership (`{"cmd":"subgroup_assign","ch":0,
    /// "group":0,"member":true}`).
    SubgroupAssign {
        ch: u16,
        group: u8,
        member: bool,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_relationship: Option<openfader_core::output_relationships::OutputRelationship>,
    },
    /// R2 mute-group master mute (`{"cmd":"mute_group","group":0,
    /// "muted":true}`): 0-based over `0..mute_group_count()` (sim
    /// in-memory, DL32S native, X-Air `/config/mute/1..4` masters on XR18
    /// FW 1.20, assign path stays `unsupported` there, no desk leaf).
    MuteGroup {
        group: u8,
        muted: bool,
    },
    /// R2 channel -> mute-group membership.
    MuteGroupAssign {
        ch: u16,
        group: u8,
        member: bool,
        /// Stable strip key (see [`Cmd::Fader`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 desk file download (`{"cmd":"file_download",
    /// "filename":"Show.zip"}`): replies with [`Event::File`] carrying
    /// base64 `data` (DL32S native, sim in-memory; XR18: unsupported).
    FileDownload {
        filename: String,
    },
    /// R2 desk file upload (`{"cmd":"file_upload","filename":"Show.zip",
    /// "data":"<base64>","file_type":0}`): replies with an [`Event::File`]
    /// ack (`data` absent, `size` = bytes written).
    FileUpload {
        filename: String,
        data: String,
        file_type: u32,
    },
    /// R2: clear all soloed channels on the desk (fire-and-forget, no echo).
    /// X-Air `/-action/clearsolo` (rig-verified answering on XR18 FW 1.20);
    /// other drivers: honest `unsupported`.
    ClearSolo,
}

/// What a typed command does to the mixer, for safety gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandAccess {
    /// Reads or observes; changes no mixer setting.
    Read,
    /// Changes ordinary mixer settings or local presentation.
    Change,
    /// Can remove media, overwrite stored items, replace connections or move
    /// broad state in one step.
    Risky,
}

fn operation_access(operation: &str) -> CommandAccess {
    match operation {
        "inspect" | "preview" | "capabilities" | "read" | "compare" | "formats"
        | "models" | "status" | "undoable" | "inspect_pairs" | "inspect_remap"
        | "review_slot" | "refresh" => CommandAccess::Read,
        "apply" | "execute" | "move" | "restore" | "put" | "undo" | "write"
        | "save" | "replace" | "delete" | "clear" | "reset" | "import" | "copy"
        | "store" | "erase" | "format" => CommandAccess::Risky,
        _ => CommandAccess::Change,
    }
}

fn native_library_access(action: &Value) -> CommandAccess {
    let operation = action["op"].as_str().unwrap_or("");
    if matches!(
        operation,
        "inspect" | "refresh" | "read_show" | "export_file" | "inspect_file"
            | "export_archive" | "inspect_archive" | "review_slot"
    ) {
        return CommandAccess::Read;
    }
    if matches!(
        operation,
        "store" | "replace" | "delete" | "save" | "recall" | "capture" | "copy"
            | "import" | "reset" | "erase" | "format"
    ) || operation.ends_with("_save")
        || operation.ends_with("_delete")
        || operation.contains("copy")
        || operation.contains("import")
        || operation.contains("format")
        || operation.contains("erase")
    {
        return CommandAccess::Risky;
    }
    CommandAccess::Change
}

fn param_access(field: &str, value: &Value, key: Option<&str>) -> CommandAccess {
    if field == "phantom" && value.as_bool() == Some(true) {
        return CommandAccess::Risky;
    }
    if field == "gain" {
        return CommandAccess::Risky;
    }
    if key == Some("main") {
        if field == "fader" {
            return CommandAccess::Risky;
        }
        if field == "mute" && value.as_bool() == Some(false) {
            return CommandAccess::Risky;
        }
    }
    CommandAccess::Change
}

impl Cmd {
    /// Exhaustive safety classification for every typed command.
    pub fn access(&self) -> CommandAccess {
        use CommandAccess::{Change, Read, Risky};
        match self {
            Cmd::ConsoleControls { .. }
            | Cmd::Info
            | Cmd::Diagnostics { .. }
            | Cmd::MixerCheck { .. }
            | Cmd::SceneFile { .. }
            | Cmd::LocalLibraryStatus
            | Cmd::LocalLibraryDocument { .. }
            | Cmd::ListShows
            | Cmd::NativeLibraryCancel { .. }
            | Cmd::FxPresetCancel(_)
            | Cmd::Hello { .. }
            | Cmd::Focus { .. }
            | Cmd::ReadFirst { .. }
            | Cmd::Shown { .. }
            | Cmd::SpectrumTarget { .. }
            | Cmd::RefreshDevices { .. }
            | Cmd::DiscoverDevices { .. }
            | Cmd::FileDownload { .. }
            | Cmd::LanRead { .. } => Read,
            Cmd::MixerName { action, .. } => match action {
                openfader_core::mixer_name::Action::Read => Read,
                openfader_core::mixer_name::Action::Rename { .. } => Change,
            },
            Cmd::Prepare { action, .. } => match action {
                PrepareAction::Models | PrepareAction::Read | PrepareAction::Compare { .. }
                | PrepareAction::Undoable { .. } => Read,
                PrepareAction::Restore { .. } | PrepareAction::Discard { .. }
                | PrepareAction::Take { .. } => Change,
                PrepareAction::Put { .. } | PrepareAction::Undo { .. } => Risky,
            },
            Cmd::NativeLibrary { action, .. } => native_library_access(action),
            Cmd::LocalGroup(request) => operation_access(&request.operation),
            Cmd::SharedGroups(request) => {
                if request.groups.is_some() || request.change.is_some() {
                    if request.change.as_ref().is_some_and(|change| {
                        matches!(change, SharedGroupChange::Remove(_))
                    }) {
                        Risky
                    } else {
                        Change
                    }
                } else {
                    Read
                }
            }
            Cmd::ProcessorGroup(request) => operation_access(&request.operation),
            Cmd::MixDraft(request) => operation_access(&request.operation),
            Cmd::GainCompensation(request) => operation_access(&request.operation),
            Cmd::InputLink(request) => operation_access(&request.operation),
            Cmd::SetupAction(request) => operation_access(&request.operation),
            Cmd::MixCopy(request) => operation_access(&request.operation),
            Cmd::SendTapBatch(request) => operation_access(&request.operation),
            Cmd::MonitorGroup(request) => operation_access(&request.operation),
            Cmd::LayerAction(request) => operation_access(&request.operation),
            Cmd::FeedbackEq(request) => operation_access(&request.operation),
            Cmd::Connect { .. }
            | Cmd::ConnectDevice { .. }
            | Cmd::Probe { .. }
            | Cmd::Disconnect
            | Cmd::ConsoleControlSet { .. }
            | Cmd::CaptureScene { .. }
            | Cmd::RecallScene { .. }
            | Cmd::DeleteScene { .. }
            | Cmd::SceneSave { .. }
            | Cmd::SceneRecall { .. }
            | Cmd::SceneDelete { .. }
            | Cmd::SceneClear
            | Cmd::LocalLibraryRecall(_)
            | Cmd::LocalLibraryMutate { .. }
            | Cmd::FileUpload { .. }
            | Cmd::LanWrite { .. }
            | Cmd::OfflinePush { .. } => Risky,
            Cmd::MainFader { .. } => Risky,
            Cmd::MainMute { muted } => {
                if *muted { Change } else { Risky }
            }
            Cmd::Mute { muted, key, .. } => {
                if !*muted && key.as_deref() == Some("main") { Risky } else { Change }
            }
            Cmd::Fader { key, .. } => {
                if key.as_deref() == Some("main") { Risky } else { Change }
            }
            Cmd::Param { field, value, key, .. }
            | Cmd::ParamGuarded { field, value, key, .. } => {
                param_access(field, value, key.as_deref())
            }
            Cmd::Solo { .. }
            | Cmd::SelectStrip { .. }
            | Cmd::Lock { .. }
            | Cmd::Unlock { .. }
            | Cmd::Scan
            | Cmd::ForgetSavedMixers { .. }
            | Cmd::SceneRename { .. }
            | Cmd::LevelFade(_)
            | Cmd::Offline { .. }
            | Cmd::OfflineDiscard
            | Cmd::InputProcessor { .. }
            | Cmd::FxSetType { .. }
            | Cmd::FxSetTypeGuarded(_)
            | Cmd::FxParam { .. }
            | Cmd::FxParamGuarded(_)
            | Cmd::FxBypass { .. }
            | Cmd::FxOn { .. }
            | Cmd::FxPreset { .. }
            | Cmd::FxReset { .. }
            | Cmd::DestinationParam { .. }
            | Cmd::BusFader { .. }
            | Cmd::BusMute { .. }
            | Cmd::SubgroupFader { .. }
            | Cmd::SubgroupMute { .. }
            | Cmd::SubgroupAssign { .. }
            | Cmd::MuteGroup { .. }
            | Cmd::MuteGroupAssign { .. }
            | Cmd::RouteStep(_)
            | Cmd::RoutePatch { .. }
            | Cmd::PatchSet { .. }
            | Cmd::PatchClear { .. }
            | Cmd::ClearSolo => Change,
        }
    }
}

impl Cmd {
    /// The `cmd` tag string, for unknown-command diagnostics.
    pub fn known_tags() -> &'static [&'static str] {
        &[
            "connect",
            "fader",
            "main_fader",
            "set_main_fader",
            "main_mute",
            "mute",
            "solo",
            "param",
            "param_guarded",
            "input_processor",
            "focus",
            "read_first",
            "shown",
            "select_strip",
            "spectrum_target",
            "lock",
            "unlock",
            "list_shows",
            "capture_scene",
            "recall_scene",
            "delete_scene",
            "hello",
            "scan",
            "refresh_devices",
            "discover_devices",
            "connect_device",
            "probe",
            "forget_saved_mixers",
            "disconnect",
            "info",
            "diagnostics",
            "mixer_check",
            "lan_read",
            "lan_write",
            "mixer_name",
            "scene_save",
            "scene_recall",
            "scene_rename",
            "scene_delete",
            "scene_clear",
            "local_library_status",
            "local_library_document",
            "local_library_recall",
            "level_fade",
            "local_library_mutate",
            "scene_file",
            "local_group",
            "shared_groups",
            "processor_group",
            "mix_draft",
            "gain_compensation",
            "input_link",
            "setup_action",
            "mix_copy",
            "send_tap_batch",
            "monitor_group",
            "layer_action",
            "feedback_eq",
            "native_library",
            "console_controls",
            "console_control_set",
            "native_library_cancel",
            "fx_set_type",
            "fx_set_type_guarded",
            "fx_param",
            "fx_param_guarded",
            "fx_preset_cancel",
            "fx_bypass",
            "fx_on",
            "route_patch",
            "route_step",
            "patch_set",
            "patch_clear",
            "offline",
            "prepare",
            "offline_push",
            "offline_discard",
            "bus_fader",
            "destination_param",
            "fx_preset",
            "fx_reset",
            "bus_mute",
            "subgroup_fader",
            "subgroup_mute",
            "subgroup_assign",
            "mute_group",
            "mute_group_assign",
            "file_download",
            "file_upload",
            "clear_solo",
        ]
    }
}

/// One durable local-library mutation action (the `action` payload of
/// [`Cmd::LocalLibraryMutate`]). Internally tagged on `"op"`: exactly one
/// of `save` / `rename` / `delete` / `clear_numbered` / `capture` /
/// `delete_named` / `delete_empty_show` / `move_named` / `protect` / `import` /
/// `reset`.
/// `save`/`rename`/`delete`/`clear_numbered` target the numbered slots
/// `001..=999`. Named operations target the local show library.
/// `reset` durably empties BOTH libraries plus the current-slot marker
/// without touching the mixer, and is the only overwrite path while the
/// library health latches `error`/`uncertain`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LibraryAction {
    Save {
        n: u16,
        name: String,
    },
    Rename {
        n: u16,
        name: String,
    },
    Delete {
        n: u16,
    },
    ClearNumbered,
    Capture {
        show: String,
        name: String,
    },
    DeleteNamed {
        show: String,
        name: String,
    },
    DeleteEmptyShow(EmptyShow),
    MoveNamed(NamedSceneMove),
    /// Keys of all strips that a recall from this show leaves as they are.
    Protect {
        show: String,
        strips: Vec<String>,
    },
    /// Adds the shows and snapshots of a document beside the present ones.
    Import {
        document: Value,
    },
    Reset,
}

/// Exact name of an existing empty local show. Deleting its last scene
/// never implies permission to remove the show.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyShow {
    pub show: String,
}

/// One-based show positions before moving. The scene ends at the target's
/// former position. Both names must match that revision of the show.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedSceneMove {
    pub show: String,
    pub name: String,
    pub from: u16,
    pub to: u16,
    pub target: String,
}

impl LibraryAction {
    /// Wire/stable operation name for [`Event::LocalLibraryResult`].
    pub fn op_name(&self) -> &'static str {
        match self {
            LibraryAction::Save { .. } => "save",
            LibraryAction::Rename { .. } => "rename",
            LibraryAction::Delete { .. } => "delete",
            LibraryAction::ClearNumbered => "clear_numbered",
            LibraryAction::Capture { .. } => "capture",
            LibraryAction::DeleteNamed { .. } => "delete_named",
            LibraryAction::DeleteEmptyShow(_) => "delete_empty_show",
            LibraryAction::MoveNamed(_) => "move_named",
            LibraryAction::Protect { .. } => "protect",
            LibraryAction::Import { .. } => "import",
            LibraryAction::Reset => "reset",
        }
    }

    /// Only `reset` may overwrite a latched `error`/`uncertain` store.
    pub fn is_reset(&self) -> bool {
        matches!(self, LibraryAction::Reset)
    }
}

/// One mixer strip in a [`Event::State`] frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateStrip {
    pub ch: u16,
    /// Stable strip key (`ch/01`, …, `main`): `None` on old frames; the
    /// engine populates it from the active topology on every emit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub name: String,
    pub fader: f32,
    pub muted: bool,
}

/// One strip in a captured scene.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneStrip {
    pub ch: u16,
    /// Stable strip key (see [`StateStrip::key`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub name: String,
    pub fader: f32,
    pub muted: bool,
}

/// One named scene in a [`Event::Shows`] frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub main_fader: Option<f32>,
    pub strips: Vec<SceneStrip>,
}

/// One show (ordered scene list) in a [`Event::Shows`] frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Show {
    pub name: String,
    pub scenes: Vec<Scene>,
    /// Keys of the strips that a recall from this show leaves as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected: Vec<String>,
}

/// One `caps` catalogue entry (canonical catalogue row). `scope` is the
/// legacy single-scope tag (kept for back-compat); `scopes` is the v2 strip-
/// kind set this id applies to (the poller filters on it).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamDef {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub scopes: Vec<String>,
    pub min: serde_json::Value,
    pub max: serde_json::Value,
    pub unit: String,
    pub default: serde_json::Value,
    pub label: String,
    /// Ordered provider presentations; conditional entries override base labels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presentations: Vec<serde_json::Value>,
}

/// One `caps.topology` family: an ordered strip family in the global strip
/// index space. `params_scope` lists the strip kinds whose catalogue ids
/// apply here (today always `[kind]`). `strip_keys` lists the stable
/// per-strip keys in index order (`ch/01`, …, `main`); empty on old frames.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopologyFamily {
    pub key: String,
    pub kind: String,
    pub label: String,
    pub first: usize,
    pub count: usize,
    pub name_prefix: String,
    pub color_default: u8,
    pub params_scope: Vec<String>,
    /// Stable per-strip keys in index order (see [`StateStrip::key`]).
    /// `#[serde(default)]` so old `caps` fixtures still parse.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strip_keys: Vec<String>,
    /// What the desk calls each strip. Empty when that is the prefix with a
    /// count from 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strip_places: Vec<String>,
    /// Strips with a connector on this model, counted from `first`. Absent
    /// when all of them have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected: Option<usize>,
    /// Strips with a level of their own, counted from `first`. Absent when
    /// all of them have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered: Option<usize>,
    /// The level of these strips is read after the preamp and before the
    /// fader. Absent when it is not or the mixer does not say.
    #[serde(default, skip_serializing_if = "is_false")]
    pub input_level: bool,
}

/// One `caps.fx` param row (R2): a design FX type's param table entry.
/// Ranges are display-only (from the design, never desk documents).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxChoiceCaps {
    pub value: f32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FxPositionCurve {
    Linear,
    Log,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxPositionCaps {
    pub steps: u32,
    pub curve: FxPositionCurve,
    pub precision: u8,
    /// Optional text style understood by the provider's position codec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

/// Optional provider-owned discrete choices in normalized FX space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxParamCaps {
    /// Display bank. Unbanked controls are shared across all pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bank: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<FxPositionCaps>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<FxChoiceCaps>,
    pub id: String,
    pub label: String,
    /// What the mixer itself calls it, where that is not the label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_label: Option<String>,
    pub unit: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub scale: String,
    /// The mixer takes whole numbers only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
}

/// One `caps.fx` FX type row (R2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxTypeCaps {
    /// Stable effect number for stored presets. Absent where the driver
    /// cannot load a preset into a numbered slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<u8>,
    pub id: String,
    pub label: String,
    pub params: Vec<FxParamCaps>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tap_target: Option<String>,
    /// Parameters that turn the whole effect on and off, one per side where
    /// the sides have their own. Empty where the mixer has no such switch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub switches: Vec<String>,
}

/// `caps.fx` (R2): FX slot family of the active driver (`slots` = slot
/// count, `types` = design type tables on sim, desk-native subset on XR18).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FxCaps {
    #[serde(default)]
    pub slots: usize,
    #[serde(default)]
    pub types: Vec<FxTypeCaps>,
    /// The driver exposes independent effect on/off and bypass state controls.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub state_controls: bool,
    /// The mixer keeps each slot's effect type fixed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed_types: bool,
}

/// Independent mute sources for a member strip. DCA entries are master
/// strip indices. Mute groups use their own zero-based group indices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMuteSources {
    pub ch: u16,
    pub dcas: Vec<u16>,
    pub groups: Vec<u8>,
}

/// One `caps.groups` row (R2): addressable master-section counts behind
/// the bus/subgroup/mute-group commands. Zero = honest `unsupported` on
/// the active driver (never faked).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GroupsCaps {
    /// Exact provider coverage of the existing clear-solo action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_solo_scope: Option<String>,
    #[serde(default)]
    pub buses: u8,
    #[serde(default)]
    pub subgroups: u8,
    #[serde(default)]
    pub mute_groups: u8,
    /// Per-channel assignment support, independent of master availability.
    #[serde(default = "default_true")]
    pub mg_assign: bool,
    #[serde(default = "default_true")]
    pub sub_assign: bool,
}

fn default_true() -> bool {
    true
}

/// `caps.files` (R2): desk file-transfer support behind `file_download` /
/// `file_upload` (sim models it in-memory; false on XR18, whose OSC map
/// has no file path).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FilesCaps {
    #[serde(default)]
    pub supported: bool,
}

/// Advertised fader position ↔ dB law. Absence means no fader law.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaderLawCaps {
    /// Quietest level above off, in dB.
    pub lowest_db: f32,
    /// Fader position that is off (0.0).
    pub off_position: f32,
}

/// `caps.native_snapshots`: read-only native desk snapshot slots behind the
/// `native_snapshots` event (`supported:false` where the driver models no
/// native slots, the block is skipped on the wire there, so old frames
/// stay byte-identical). `read_only` is always true when supported: no
/// native recall/save/delete, no `Show.zip` transfer, no slot allocator
/// and no probe ride this surface.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NativeSnapshotsCaps {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub read_only: bool,
}

impl NativeSnapshotsCaps {
    /// `skip_serializing_if` for the additive caps block (keeps
    /// unsupported frames byte-identical while no driver models slots).
    pub fn is_unsupported(v: &Self) -> bool {
        !v.supported
    }
}

/// One `native_snapshots` slot row: the desk's own slot id intact (raw
/// `u32`, never remapped, never zero-defaulted) plus the desk-provided
/// name. Slot ids carry no verified base (native `0` may exist as a
/// Default, unverified) and no invented bounds/labels/count. Slots exist
/// ONLY from desk push evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeSnapshotEntry {
    pub slot: u32,
    pub name: String,
}
/// One `caps.routing` patch group (R2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingGroupCaps {
    pub key: String,
    pub label: String,
    pub count: usize,
    /// Explicit option labels for selectors that are not numbered sockets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mode: bool,
    /// 1-based indexes whose connector this model does not have. The desk can
    /// still report one as selected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unavailable: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingTargetCaps {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub clearable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingSource {
    pub group: String,
    pub index: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteStepCommand {
    pub request_id: String,
    pub driver: String,
    pub epoch: u64,
    pub plane: String,
    pub destination: String,
    pub rows: Vec<ReviewedRoute>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedRoute {
    pub destination: String,
    pub expected: String,
    pub guard: Option<Value>,
    pub source: RoutingSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingDestinationCaps {
    /// Non-strip destinations require the guarded master write lane.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output: bool,
    /// Stable within the provider: plane key plus canonical destination key.
    pub id: String,
    pub key: String,
    pub strip: u16,
    pub label: String,
    pub target: String,
    pub clearable: bool,
    /// Destination-specific allowed groups and their 1-based socket limits.
    pub source_groups: Vec<RoutingGroupCaps>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingPlaneCaps {
    pub key: String,
    pub label: String,
    pub destinations: Vec<RoutingDestinationCaps>,
    /// Why this plane has no destinations on the connected model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Every destination takes the same sources. Clients get them once.
    #[serde(skip)]
    pub shared_sources: bool,
    /// The sources of every destination. They replace the ones a destination
    /// names itself, which older clients read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_groups: Vec<RoutingGroupCaps>,
}

impl RoutingPlaneCaps {
    /// The form clients get, without the same list in every destination.
    pub fn without_repeats(mut self) -> Self {
        if self.shared_sources {
            for destination in &mut self.destinations {
                self.source_groups = std::mem::take(&mut destination.source_groups);
            }
        }
        self
    }
}

impl RoutingDestinationCaps {
    /// Accept a source the user picked, or say why it cannot be used.
    pub fn check_source(&self, group: &str, index: u8) -> anyhow::Result<()> {
        let index = usize::from(index);
        let caps = self
            .source_groups
            .iter()
            .find(|g| g.key == group && (1..=g.count).contains(&index))
            .ok_or_else(|| anyhow::anyhow!("Output source is not advertised"))?;
        anyhow::ensure!(
            !caps.unavailable.contains(&index),
            "This model does not have that connector"
        );
        Ok(())
    }
}

/// `caps.routing` (R2): source-patch support of the active driver.
/// `supported:false` means the UI hides patching (e.g. XR18 insrc is
/// live-silent on FW 1.20). Optional targets describe independent patches
/// within each input; an absent list retains the legacy single target.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RoutingCaps {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planes: Vec<RoutingPlaneCaps>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<RoutingTargetCaps>,
    #[serde(default)]
    pub groups: Vec<RoutingGroupCaps>,
    #[serde(default)]
    pub per_strip: bool,
    #[serde(default)]
    pub supported: bool,
}

/// One `devices` list entry (R2): a discovered console or I/O box.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceDesc {
    pub id: String,
    pub name: String,
    pub model: String,
    /// The model as a person knows it, where that differs from `model`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_name: String,
    pub ip: String,
    pub kind: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub fw: Option<String>,
    /// Where the row came from: `broadcast` (LAN discovery), `linked`
    /// (the relay's configured `--addr`, verified by direct query), or
    /// `manual` (a UI manual-add probe). Absent on older frames; the UI
    /// treats a missing source as undisclosed, never as broadcast.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub via: Option<String>,
}

/// One non-connecting directed verification result. A missing reply is not
/// proof the host is down: only currently supported discovery protocols run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCheck {
    pub addr: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub device: Option<DeviceDesc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MixerCheckResult {
    pub passed: bool,
    pub summary: String,
    /// Functions that may not work, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected: Vec<String>,
    /// The text to attach to a report. `None` when the check could not start.
    pub report: Option<String>,
}

/// One `scenes` library entry (R2): a numbered slot (`001..` display).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneEntry {
    pub number: u16,
    pub name: String,
    pub current: bool,
    #[serde(default)]
    pub saved_at: u64,
}

/// One `fx` slot state row (R2). `params` maps param id -> normalized
/// 0.0..=1.0 value in the slot type's table order. `return_meter` is
/// the provider's stable strip key for live telemetry. `level` is the
/// current return peak (linear amplitude) only when a fresh sample is available.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxSlotState {
    pub slot: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<openfader_core::fx::edit::Guard>,
    #[serde(rename = "type")]
    pub fx_type: String,
    pub on: bool,
    pub bypass: bool,
    pub ret_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_meter: Option<String>,
    /// Destination identity for extra controls belonging to this rack slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f32>,
    pub params: BTreeMap<String, f32>,
}

/// One `routing` patch row (R2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// Provider display may contain accepted cache continuity, not wire verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub strip: u16,
    /// Stable strip key (see [`StateStrip::key`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub group: String,
    pub index: u8,
    pub label: String,
}

/// One `offline_diff` change row (R2): a param write recorded while
/// offline (`from` = original editor value, `to` = edited value).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineChange {
    pub strip: u16,
    /// Canonical strip key, `main` for the main fader or `fx/NN` for
    /// a rack slot. Historical rows without a key remain display-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub id: String,
    pub from: serde_json::Value,
    pub to: serde_json::Value,
}

/// A setting that a recall could not bring to its saved value. One without a
/// strip belongs to the whole mixer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingLeft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ch: Option<u16>,
    pub field: String,
}

/// Engine -> client event.
///
/// Field declaration order matches the historical `serde_json::json!`
/// construction order (`type` first), and `Option` fields skip serializing
/// when `None` so frames without a writer tag carry no `by` key at all.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    ConsoleControls {
        request_id: String,
        driver: String,
        epoch: u64,
        node: openfader_core::console_controls::ConsoleControlNode,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    ConsoleControlResult {
        request_id: String,
        driver: String,
        epoch: u64,
        #[serde(flatten)]
        result: openfader_core::console_controls::ConsoleControlResult,
    },
    You {
        id: String,
    },
    /// Private read-only projection for the attached actor. A null list
    /// allows every strip, while an empty list allows none.
    ClientPolicy {
        id: String,
        role: String,
        allowed_strips: Option<Vec<u16>>,
        allow_main: bool,
        allow_main_faders: bool,
        allow_rename: bool,
        allow_recall: bool,
        allow_files: bool,
        /// Whether `select_strip` of this client reaches the others.
        allow_select: bool,
        max_fader: f32,
        /// Mix buses whose level and mute this client may change.
        #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
        own_mixes: std::collections::BTreeSet<u16>,
        /// Mixes and effects without a strip that this client may feed, by
        /// destination key. Only there for a client limited to some strips.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destinations: Option<std::collections::BTreeSet<String>>,
        /// As `own_mixes`, for mixes without a strip.
        #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
        own_destinations: std::collections::BTreeSet<String>,
        /// Strips that this client gets no frames of.
        #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
        hidden_strips: std::collections::BTreeSet<u16>,
    },
    /// Another client selected this strip.
    StripSelected {
        key: String,
    },
    State {
        driver: String,
        strips: Vec<StateStrip>,
        main_fader: Option<f32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        output_meter_targets: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        by: Option<String>,
        /// Holds nothing that `param` and `params` did not already report.
        /// Internal: clients with `strip_params` are not sent these.
        #[serde(skip)]
        repeats_params: bool,
    },
    Param {
        ch: u16,
        field: String,
        value: serde_json::Value,
        /// Stable strip key (see [`StateStrip::key`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        by: Option<String>,
        /// Readback provenance for this value (R2 preset-truth contract):
        /// - `"verified"`: the value carries desk evidence, a poll read, a
        ///   desk push, or a post-write re-read that agreed with the write.
        ///   The engine only caches values with this provenance.
        /// - `"accepted"`: the write was accepted by the desk (or queued to
        ///   it) but no readback proves the value. DL32S writes always land
        ///   here: the desk never echoes own writes and its `get_param`
        ///   reads the same push cache the write just populated, so any
        ///   "agreement" would be our own optimism, not the desk. Frontends
        ///   must NOT count `accepted` echoes as recall/save confirmation;
        ///   report them as uncertain instead of claiming complete.
        ///
        /// Absent on old frames: unknown provenance, never verified.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        authority: Option<String>,
    },
    Shows {
        shows: Vec<Show>,
    },
    /// Additive connection-generation barrier. Never a parameter reset in steady state.
    SyncEpoch {
        epoch: u64,
    },
    /// What a connection attempt is doing. `stage` is `finding`, `opening`,
    /// then what is being read, and `done` at the end. Counts are values of
    /// this mixer; they are 0 before its layout is known.
    LoadProgress {
        epoch: u64,
        stage: String,
        stage_done: usize,
        stage_total: usize,
        done: usize,
        total: usize,
        /// Values the mixer did not answer. They are asked again later.
        missing: usize,
    },
    /// Retire same-session control proofs after an unscoped native write.
    NativeControlsInvalidated {
        epoch: u64,
    },
    /// Everything was read again after [`Event::NativeControlsInvalidated`]. A
    /// value that was not sent since then does not exist any more.
    NativeControlsRead {
        epoch: u64,
    },
    /// Provider-described controls shared by all sends to a destination.
    DestinationControls {
        #[serde(default)]
        output_relationships: Vec<openfader_core::output_relationships::OutputRelationship>,
        #[serde(default)]
        fx_reset_targets: Vec<String>,
        #[serde(default)]
        factory_fx_presets: Vec<openfader_core::fx::FxFactoryPreset>,
        epoch: u64,
        controls: Vec<serde_json::Value>,
    },
    /// Rows of the last `destination_controls` that changed, each with its
    /// place in that list of `count` rows.
    DestinationChanges {
        epoch: u64,
        count: usize,
        rows: Vec<(usize, serde_json::Value)>,
    },
    /// A snapshot means verified provider state, never mere write acceptance.
    /// Errors after dispatch may represent partial writes; no rollback occurs.
    InputProcessorResult {
        request_id: String,
        epoch: u64,
        snapshot: Option<serde_json::Value>,
        message: Option<String>,
    },
    FxPresetResult {
        request_id: String,
        epoch: u64,
        accepted: bool,
        message: Option<String>,
    },
    DestinationControlResult {
        /// Exact independently observed guarded-write receipt, captured under
        /// the provider write lock. Never inferred from a later cache value.
        #[serde(skip_serializing_if = "Option::is_none")]
        applied: Option<serde_json::Value>,
        request_id: String,
        epoch: u64,
        accepted: bool,
        message: Option<String>,
    },
    Meters {
        levels: Vec<f32>,
    },
    Spectrum {
        ch: u16,
        bins: Vec<f32>,
    },
    /// Only the operator who requested the selector receives this receipt.
    SpectrumTargetResult {
        request_id: u64,
        epoch: u64,
        ch: Option<u16>,
        selection: Option<openfader_core::rta::SpectrumSelection>,
        message: Option<String>,
    },
    /// Verified provider audio-frequency bins; legacy `spectrum` is envelope activity.
    AudioSpectrum {
        ch: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority_base: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector_epoch: Option<u64>,
        bins_db: Vec<f32>,
        band_edges_hz: Vec<f32>,
        /// Possible sustained tone, indexed into this exact measurement.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feedback_candidate_bin: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feedback_candidate_id: Option<String>,
        source: String,
        position: String,
        epoch: u64,
    },
    OutputMeters {
        epoch: u64,
        source_generation: u64,
        age_ms: u64,
        frames: Vec<serde_json::Value>,
    },
    /// The levels of `output_meters` in the order of `targets`. The names come
    /// again about once a second and belong to every frame with the same
    /// `layout`. A target is a name, or a row of `output_meters` without its
    /// readings. `reduction_db` has compressor readings as `[index, dB]`.
    OutputLevels {
        epoch: u64,
        source_generation: u64,
        age_ms: u64,
        layout: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        targets: Option<Vec<serde_json::Value>>,
        levels: Vec<Vec<f64>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reduction_db: Vec<(usize, Vec<f64>)>,
        /// The name of every row, also when `targets` is not sent. Only for
        /// the engine, which takes out what a client is not told about.
        #[serde(skip)]
        names: std::sync::Arc<Vec<String>>,
    },
    DynamicsMeters {
        frames: Vec<serde_json::Value>,
    },
    Gr {
        ch: u16,
        gate: f32,
        comp: f32,
    },
    AutomixGain {
        epoch: u64,
        ch: u16,
        db: Option<f32>,
    },
    /// Every channel's reduction as `[ch, gate, comp]`. Sent when a value
    /// moved by a visible step, and as a refresh for late joiners.
    GrBatch {
        rows: Vec<(u16, f32, f32)>,
    },
    /// Every live channel's automix gain as `[ch, db]`. A channel that is
    /// missing has no current gain.
    AutomixGainBatch {
        epoch: u64,
        rows: Vec<(u16, f32)>,
    },
    Caps {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        factory_processor_presets: Vec<serde_json::Value>,
        /// Exact provider-supported guarded processor targets; absent for legacy providers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        guarded_processor_targets:
            Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>>,
        #[serde(default, skip_serializing_if = "is_false")]
        input_link_preview: bool,
        /// Reviewed setup changes, including unavailable ones with a reason.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        setup_actions: Vec<openfader_core::setup_action::SetupAction>,
        #[serde(default, skip_serializing_if = "is_false")]
        input_processor_guard: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        channel_processing_guard: bool,
        driver: String,
        params: Vec<ParamDef>,
        unsupported: Vec<String>,
        #[serde(default)]
        topology: Vec<TopologyFamily>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stereo_pairs: Vec<[u16; 2]>,
        #[serde(default)]
        meter_taps: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        dynamics_meters: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dynamics_meter_channels: Option<Vec<u16>>,
        /// The mixer has controls of its own to browse.
        #[serde(default)]
        console_controls: bool,
        /// What a page for monitor, talkback and oscillator shows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        monitor_page: Option<openfader_core::shared_controls::MonitorPage>,
        /// Faders on screen are read first, so a client says which with
        /// [`Cmd::Shown`].
        #[serde(default, skip_serializing_if = "is_false")]
        shown_first: bool,
        /// Optional functions this mixer has. Clients leave out the others.
        /// Absent from hosts that do not say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        functions: Option<Vec<String>>,
        /// R2 FX family (`slots` + type tables). `#[serde(default)]` so old
        /// `caps` fixtures still parse.
        #[serde(default)]
        fx: FxCaps,
        /// R2 routing support block. Same back-compat default.
        #[serde(default)]
        routing: RoutingCaps,
        /// R2 master-section counts (buses/subgroups/mute groups). Same
        /// back-compat default (all zero = unsupported).
        #[serde(default)]
        groups: GroupsCaps,
        /// R2 file-transfer support. Same back-compat default.
        #[serde(default)]
        files: FilesCaps,
        /// Read-only native desk snapshot slots. Skipped on the wire while
        /// unsupported (same back-compat default).
        #[serde(default, skip_serializing_if = "NativeSnapshotsCaps::is_unsupported")]
        native_snapshots: NativeSnapshotsCaps,
        /// Provider fader law; absent when the provider has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fader_law: Option<FaderLawCaps>,
    },
    Params {
        ch: u16,
        values: BTreeMap<String, serde_json::Value>,
        /// Stable strip key (see [`StateStrip::key`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// Per-param readback provenance, same vocabulary as the `param`
        /// event's `authority` field: only the explicit value `"verified"`
        /// counts as desk proof (per-key: `authority[field] == "verified"`).
        /// Absent (or absent for a key) means UNKNOWN provenance, never
        /// verified (old engine frames predate the field). The field is
        /// optional only for backward compatibility. The engine always emits
        /// an explicit `"verified"` entry for every key it broadcasts from
        /// the verified-only cache (poll/push/snapshot paths).
        #[serde(skip_serializing_if = "Option::is_none", default)]
        authority: Option<BTreeMap<String, String>>,
    },
    /// Clear values whose source identity is no longer known.
    ParamInvalidated {
        ch: u16,
        fields: Vec<String>,
    },
    Locks {
        holds: BTreeMap<String, String>,
    },
    /// Which of the locks belong to a client with limited access. Sent to
    /// clients with full access, which can take these over. `locks` clears
    /// the list; this follows it when there are any.
    LimitedLocks {
        chs: Vec<u16>,
    },
    Clients {
        count: usize,
        writers: Vec<String>,
    },
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        locked_by: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        ch: Option<u16>,
        /// The id of the request that was refused, as the client gave it.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        request_id: Option<serde_json::Value>,
    },
    /// A control was moved while the mixer did not answer. Sent to the client
    /// that moved it; the value the mixer had follows as `param`.
    EditNotSent {
        /// The `cmd` tag of the edit.
        cmd: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        ch: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        field: Option<String>,
        /// The edit left just as the mixer went silent, so nobody knows
        /// whether it arrived. It is not sent again.
        #[serde(skip_serializing_if = "is_false", default)]
        uncertain: bool,
        /// The id of the edit, if the client gave it one.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        request_id: Option<serde_json::Value>,
    },
    Recalled {
        overrode_locks: Vec<u16>,
        /// Saved settings this mixer has no hardware for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skipped: Vec<String>,
    },
    /// R2 devices event: `{"type":"devices","list":[{id,name,model,ip,
    /// kind,state,fw?}...],"scanned_at":<unix secs>}`. Broadcast after
    /// every `scan` (and unicast in the attach snapshot).
    Devices {
        list: Vec<DeviceDesc>,
        scanned_at: u64,
    },
    /// Untrusted server hints, separate from mixer devices. Native URLs use
    /// HTTPS; browser URLs must open in the browser to preserve same-origin auth.
    /// Emitted on discover_devices (correlated ID) and scan (null ID), including
    /// empty results and transport failures. Never auto-connect or trust a TLS
    /// fingerprint based on this frame. URLs contain no credentials or paths.
    Servers {
        request_id: Option<String>,
        list: Vec<openfader_transport::server_discovery::DiscoveredServer>,
        scanned_at: u64,
        error: Option<String>,
    },
    /// Explicit mixer completion. A server transport failure is reported on
    /// the separate correlated servers event, without discarding mixer rows.
    DeviceOperationComplete {
        request_id: String,
        operation: String,
        results: Vec<DeviceCheck>,
        error: Option<String>,
    },
    /// R2 link status: `{"type":"link","state":"connected|reconnecting|
    /// disconnected|offline","name","ip","fs":48000,"latency_ms":1.2}`.
    /// `reconnecting` = the control-health query failed
    /// [`POLL_TIMEOUT_STRIKES`](crate::engine::POLL_TIMEOUT_STRIKES) times in
    /// a row (provider query timeout + link cadence); a single miss holds
    /// `connected` while arming the bounded
    /// poller reconciliation. Steady-state `name` is the console name from
    /// `/info` (or the discovered device name); the bare model (`XR18`) only
    /// appears as a degraded fallback when `/info` did not answer. Re-emitted on
    /// every link change and every ~2 s. `latency_ms` measures the health
    /// operation: a read-only round trip on hardware (a correlated device-name
    /// query for push-cache providers), and deterministic jitter on sim.
    /// `silent` is only there, and true, while a connected mixer has not
    /// answered for [`SILENT_AFTER`](crate::engine::SILENT_AFTER). The session
    /// goes on: it ends with the next packet, or the link is lost.
    /// `unread` is only there, and true, after the device of the engine slept,
    /// or after nobody looked at a mixer that does not report its changes,
    /// until the levels and mutes have been read again.
    Link {
        state: String,
        name: String,
        ip: String,
        fs: u32,
        latency_ms: f32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        silent: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unread: bool,
        /// A model that is prepared without a connection, by its name.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offline: bool,
    },
    /// R2 desk identity: model, firmware, sample rate, console name.
    /// Sent on connect and as the `info` reply.
    Info {
        model: String,
        /// The model as a person knows it, where that differs from `model`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        model_name: String,
        firmware: String,
        sample_rate: u32,
        console_name: String,
        driver: String,
    },
    Diagnostics {
        epoch: u64,
        driver: String,
        data: serde_json::Value,
    },
    /// Progress of a mixer check. The last one carries the result.
    MixerCheck {
        done: usize,
        total: usize,
        result: Option<MixerCheckResult>,
    },
    /// R2 numbered scene library: slots `001..` with names, the current
    /// slot flag and save timestamps. Broadcast after every scene
    /// mutation; unicast in the attach snapshot.
    Scenes {
        scenes: Vec<SceneEntry>,
    },
    /// R2 local-library durability status: `mode` is `memory` (no data
    /// dir: valid in-memory commands) or `device` (backed by
    /// `scenes.json`); `status` is `ready`, `error` (load failure latched:
    /// writes that would overwrite are blocked until reset or restart) or
    /// `uncertain` (post-replace sync/stat failure latched: same block).
    /// `revision` is the monotonic engine library revision
    /// (`expected_revision` guards stale dialogs); `error` carries the
    /// latch message; `bytes` is the owned library file size (`None` in
    /// memory mode, or when the stat itself failed). Unicasts on
    /// `local_library_status`; rides attach/resume only in device mode
    /// (memory snapshots stay byte-identical); broadcasts after every
    /// successful or uncertain commit.
    LocalLibraryStatus {
        mode: String,
        status: String,
        revision: u64,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        error: Option<String>,
        /// What became of a damaged library file at the last start.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        notice: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        bytes: Option<u64>,
        /// This engine understands move_named. Write policy still applies.
        #[serde(default, skip_serializing_if = "is_false")]
        move_named: bool,
        /// A separate action can remove an empty local show.
        #[serde(default, skip_serializing_if = "is_false")]
        delete_empty_show: bool,
        /// Reviewed full recall with a correlated terminal outcome.
        #[serde(default, skip_serializing_if = "is_false")]
        guarded_recall: bool,
        /// The library can be read out and merged as one document.
        #[serde(default, skip_serializing_if = "is_false")]
        document: bool,
        /// This engine understands protect.
        #[serde(default, skip_serializing_if = "is_false")]
        protect: bool,
        /// The prepared shows can be read out and put back.
        #[serde(default, skip_serializing_if = "is_false")]
        prepared: bool,
    },
    /// Unicast answer to `local_library_document`.
    LocalLibraryDocument {
        request_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Unicast, tied to one reviewed library target and mixer session. The
    /// others get it too when the recall ended half way and its client is gone
    /// or may not recall any more.
    LocalLibraryRecallResult {
        request_id: String,
        driver: String,
        epoch: u64,
        scene: LayerScene,
        revision: u64,
        status: LocalRecallStatus,
        overrode_locks: Vec<u16>,
        /// Saved settings this mixer has no hardware for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skipped: Vec<String>,
        /// Levels that somebody moved on their way. They stay there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kept_levels: Option<u16>,
        /// Strips whose level or mute is not the saved one after the recall. When
        /// it ended half way, the ones that it was to open and that are muted.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missed: Vec<u16>,
        /// The mixer did not answer when the levels were read back.
        #[serde(default, skip_serializing_if = "is_false")]
        unchecked: bool,
        /// Other settings that are not as saved after the recall.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        wrong: Vec<SettingLeft>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// R2 durable-mutation result (unicast, always correlated by
    /// `request_id`): `operation` names the mutation (`save`, `rename`,
    /// `delete`, `clear_numbered`, `capture`, `delete_named`, `delete_empty_show`,
    /// `move_named`, `protect`, `import`, `reset`).
    /// `status` is `committed`, `rejected` or `uncertain`; `revision` is
    /// the current revision (bumped on committed/uncertain, unchanged on
    /// rejected). Rejections and uncertain outcomes also arrive as a
    /// unicast `error`; success additionally broadcasts the `scenes`,
    /// `shows` and `local_library_status` frames.
    LocalLibraryResult {
        request_id: String,
        operation: String,
        revision: u64,
        status: String,
        mode: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        error: Option<String>,
    },
    /// R2 FX rack state: one row per slot (type/on/bypass/return/level/
    /// params). Broadcast on every FX mutation; diffs ride the same
    /// frame (the whole rack is small).
    Fx {
        slots: Vec<FxSlotState>,
    },
    /// Only a matching hardware readback produces an applied value.
    FxParamResult {
        request_id: String,
        applied: Option<f32>,
        param_revision: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paired_revision: Option<u64>,
        /// True only when a matching stop prevented dispatch.
        #[serde(default, skip_serializing_if = "is_false")]
        stopped: bool,
        message: Option<String>,
    },
    FxTypeResult {
        request_id: String,
        applied: Option<String>,
        revision: Option<u64>,
        message: Option<String>,
    },
    /// Direct reply when a fade of one fader ends or is refused.
    LevelFadeResult {
        request_id: String,
        driver: String,
        epoch: u64,
        key: String,
        status: LevelFadeStatus,
        message: Option<String>,
    },
    /// Direct reply to the author of one mapping step, before the routing broadcast.
    RouteStepResult {
        request_id: String,
        driver: String,
        epoch: u64,
        destination: String,
        status: String,
        message: String,
        observed: Option<Box<PatchEntry>>,
    },
    /// R2 routing patches: one row per patched input strip.
    Routing {
        /// Complete provider display, including explicit unpatched destinations.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        destinations: Vec<PatchEntry>,
        patches: Vec<PatchEntry>,
        /// The socket behind each input source, by source group. Empty names are
        /// not known.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        sockets: BTreeMap<String, Vec<String>>,
    },
    /// Pending local values for review. The legacy confirmation cannot
    /// authorize writes to a connected mixer.
    OfflineDiff {
        changes: Vec<OfflineChange>,
        count: usize,
    },
    /// R2 meter taps: one frame per tap per tick (`in` pre-fader,
    /// `post` post-fader 0..1; `gr_gate`/`gr_comp` dB reduction `>= 0`).
    /// Old clients ignore the frame; taps-aware clients negotiate it
    /// with `hello {"taps":true}` (JSON) or take WS BINARY type 3.
    Taps {
        tap: String,
        levels: Vec<f32>,
    },
    /// R2 mix-bus master echo (`bus_fader`/`bus_mute`): full master state
    /// after the write (both fields re-read from the driver).
    Bus {
        bus: u8,
        fader: f32,
        muted: bool,
        /// Stable master key (`bus/01`): `None` on old frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 subgroup master echo (`subgroup_fader`/`subgroup_mute`).
    Subgroup {
        group: u8,
        fader: f32,
        muted: bool,
        /// Stable master key (`subgroup/1`): `None` on old frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 subgroup-membership echo (`subgroup_assign`).
    SubgroupAssign {
        ch: u16,
        group: u8,
        member: bool,
        /// Stable strip key (see [`StateStrip::key`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 mute-group master echo (`mute_group`).
    MuteGroup {
        group: u8,
        muted: bool,
        /// Stable master key (`mgroup/1`): `None` on old frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Master {
        target: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        fader: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
    /// Native mute-group label, independent of master mute availability.
    MuteGroupName {
        group: u8,
        name: String,
    },
    /// Full read-only overlay. Empty rows clear the prior indication.
    GroupMutes {
        epoch: u64,
        rows: Vec<GroupMuteSources>,
    },
    /// R2 mute-group-membership echo (`mute_group_assign`).
    MuteGroupAssign {
        ch: u16,
        group: u8,
        member: bool,
        /// Stable strip key (see [`StateStrip::key`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 Main LR master echo (`main_mute`): full master state after the
    /// write (fader + mute re-read from the driver). Also unicast in the
    /// attach snapshot so fresh pages learn the master without a write.
    Main {
        fader: Option<f32>,
        muted: Option<bool>,
    },
    /// R2 per-strip solo echo (`solo`): the confirmed solo state after the
    /// write. Sparse in the attach snapshot (only soloed strips emit).
    Solo {
        ch: u16,
        soloed: bool,
        /// Stable strip key (see [`StateStrip::key`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// R2 file frame: `file_download` replies carry base64 `data` (`size`
    /// = decoded bytes); `file_upload` replies are acks (`data` absent,
    /// `size` = bytes written).
    File {
        filename: String,
        size: usize,
        file_type: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
    },
    MixerNameResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    LanResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    /// Document data is unicast only to the requesting client.
    SceneFileResult {
        request_id: String,
        result: Value,
    },
    /// The answer to [`Cmd::Prepare`], only for the client that asked.
    PrepareResult {
        request_id: String,
        result: Value,
    },
    /// How far a prepared show is, only for the client that sends it.
    PrepareProgress {
        request_id: String,
        done: usize,
        total: usize,
    },
    ProcessorGroupResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    LocalGroupResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    /// The shared groups of a mix. Without `request_id` another device has
    /// changed them. With `error` there is no list.
    SharedGroups {
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        driver: String,
        epoch: u64,
        destination: String,
        /// Which list it is. Empty until there is a first group.
        list: String,
        /// Counts the changes for this mix.
        revision: u64,
        groups: Vec<SharedGroup>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    MixDraftResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    GainCompensationResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        key: Option<String>,
        result: Value,
    },
    InputLinkResult {
        request_id: String,
        driver: String,
        epoch: u64,
        key: String,
        linked: bool,
        operation: String,
        status: String,
        message: String,
        members: Vec<String>,
        changes: Vec<InputLinkChange>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview_id: Option<String>,
    },
    SetupActionResult {
        request_id: String,
        driver: String,
        epoch: u64,
        action: String,
        operation: String,
        status: String,
        message: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<openfader_core::setup_action::SetupField>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review: Option<openfader_core::setup_action::SetupReview>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview_id: Option<String>,
    },
    MixCopyResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    SendTapBatchResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    MonitorGroupResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    LayerActionResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    FeedbackEqResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    NativeLibraryResult {
        request_id: String,
        driver: String,
        epoch: u64,
        operation: String,
        result: Value,
    },
    /// Read-only native desk snapshot slots (DL32S push evidence; distinct
    /// from the app-local numbered `scenes` library `001..999`).
    /// `supported:false` where the driver models no native slots (sim,
    /// xair, never faked); `read_only` is always true when supported.
    /// `status` is `unsupported` (not modelled), `unavailable` (modelled
    /// but no live desk session), `loading` (live session, no slot data
    /// pushed yet) or `ready` (push-observed metadata, PARTIAL only:
    /// `slots` empty with `current: Some(n)` proves only the last reported
    /// recall, never a full inventory or a non-empty desk). `slots`
    /// carries ONLY desk-pushed ids/names in id order (native raw `u32`
    /// ids intact, no verified base, no invented bounds/labels/count);
    /// `current` is the last desk-observed recall slot (`None` = no
    /// recall observed, never a slot-0 default). `epoch` is the ENGINE
    /// connection generation (`connection_gen`, the same barrier as
    /// `SyncEpoch`, NOT the RTA `epoch`): the frontend must strictly
    /// reject frames whose `epoch` is missing or mismatched. Read-only:
    /// no command writes these slots.
    /// Unicast in the attach/resume snapshots; broadcast on change (no
    /// audio-param fanout, this frame carries no strip params).
    NativeSnapshots {
        complete: bool,
        error: Option<String>,
        driver: String,
        supported: bool,
        read_only: bool,
        status: String,
        slots: Vec<NativeSnapshotEntry>,
        current: Option<u32>,
        epoch: u64,
    },
    /// Realtime negotiation ack (MR1): unicast reply to [`Cmd::Hello`],
    /// carrying the client's current binary-meter preference. Never
    /// broadcast. Old clients never see it (they never send `hello`).
    /// R2 adds `taps`: the client's meter-tap preference (skipped on the
    /// wire while false, so the MR1 ack stays byte-identical).
    Hello {
        binary_meters: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        taps: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        meter_batches: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        strip_params: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        output_levels: bool,
        /// The version of the engine, for reports.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
}

impl Event {
    pub fn tag(&self) -> &'static str {
        match self {
            Event::You { .. } => "you",
            Event::ClientPolicy { .. } => "client_policy",
            Event::StripSelected { .. } => "strip_selected",
            Event::State { .. } => "state",
            Event::Param { .. } => "param",
            Event::Shows { .. } => "shows",
            Event::SyncEpoch { .. } => "sync_epoch",
            Event::LoadProgress { .. } => "load_progress",
            Event::NativeControlsInvalidated { .. } => "native_controls_invalidated",
            Event::NativeControlsRead { .. } => "native_controls_read",
            Event::DestinationControls { .. } => "destination_controls",
            Event::DestinationChanges { .. } => "destination_changes",
            Event::InputProcessorResult { .. } => "input_processor_result",
            Event::FxPresetResult { .. } => "fx_preset_result",
            Event::DestinationControlResult { .. } => "destination_control_result",
            Event::Meters { .. } => "meters",
            Event::Spectrum { .. } => "spectrum",
            Event::SpectrumTargetResult { .. } => "spectrum_target_result",
            Event::AudioSpectrum { .. } => "audio_spectrum",
            Event::Gr { .. } => "gr",
            Event::AutomixGain { .. } => "automix_gain",
            Event::GrBatch { .. } => "gr_batch",
            Event::AutomixGainBatch { .. } => "automix_gain_batch",
            Event::OutputMeters { .. } => "output_meters",
            Event::OutputLevels { .. } => "output_levels",
            Event::DynamicsMeters { .. } => "dynamics_meters",
            Event::Caps { .. } => "caps",
            Event::Params { .. } => "params",
            Event::ParamInvalidated { .. } => "param_invalidated",
            Event::Locks { .. } => "locks",
            Event::LimitedLocks { .. } => "limited_locks",
            Event::Clients { .. } => "clients",
            Event::Error { .. } => "error",
            Event::EditNotSent { .. } => "edit_not_sent",
            Event::Recalled { .. } => "recalled",
            Event::Hello { .. } => "hello",
            Event::Devices { .. } => "devices",
            Event::Servers { .. } => "servers",
            Event::DeviceOperationComplete { .. } => "device_operation_complete",
            Event::Link { .. } => "link",
            Event::Info { .. } => "info",
            Event::Diagnostics { .. } => "diagnostics",
            Event::MixerCheck { .. } => "mixer_check",
            Event::MixerNameResult { .. } => "mixer_name_result",
            Event::Scenes { .. } => "scenes",
            Event::LocalLibraryStatus { .. } => "local_library_status",
            Event::LocalLibraryDocument { .. } => "local_library_document",
            Event::LocalLibraryRecallResult { .. } => "local_library_recall_result",
            Event::LocalLibraryResult { .. } => "local_library_result",
            Event::Fx { .. } => "fx",
            Event::FxParamResult { .. } => "fx_param_result",
            Event::FxTypeResult { .. } => "fx_type_result",
            Event::Routing { .. } => "routing",
            Event::RouteStepResult { .. } => "route_step_result",
            Event::LevelFadeResult { .. } => "level_fade_result",
            Event::OfflineDiff { .. } => "offline_diff",
            Event::Taps { .. } => "taps",
            Event::Bus { .. } => "bus",
            Event::Subgroup { .. } => "subgroup",
            Event::SubgroupAssign { .. } => "subgroup_assign",
            Event::MuteGroup { .. } => "mute_group",
            Event::MuteGroupName { .. } => "mute_group_name",
            Event::GroupMutes { .. } => "group_mutes",
            Event::Master { .. } => "master",
            Event::MuteGroupAssign { .. } => "mute_group_assign",
            Event::Main { .. } => "main",
            Event::Solo { .. } => "solo",
            Event::File { .. } => "file",
            Event::NativeSnapshots { .. } => "native_snapshots",
            Event::LanResult { .. } => "lan_result",
            Event::SceneFileResult { .. } => "scene_file_result",
            Event::PrepareResult { .. } => "prepare_result",
            Event::PrepareProgress { .. } => "prepare_progress",
            Event::ProcessorGroupResult { .. } => "processor_group_result",
            Event::LocalGroupResult { .. } => "local_group_result",
            Event::SharedGroups { .. } => "shared_groups",
            Event::MixDraftResult { .. } => "mix_draft_result",
            Event::GainCompensationResult { .. } => "gain_compensation_result",
            Event::InputLinkResult { .. } => "input_link_result",
            Event::SetupActionResult { .. } => "setup_action_result",
            Event::MixCopyResult { .. } => "mix_copy_result",
            Event::SendTapBatchResult { .. } => "send_tap_batch_result",
            Event::MonitorGroupResult { .. } => "monitor_group_result",
            Event::LayerActionResult { .. } => "layer_action_result",
            Event::FeedbackEqResult { .. } => "feedback_eq_result",
            Event::NativeLibraryResult { .. } => "native_library_result",
            Event::ConsoleControls { .. } => "console_controls",
            Event::ConsoleControlResult { .. } => "console_control_result",
        }
    }

    /// Serialize to the wire JSON string (what adapters put on the socket).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("Event is always serializable")
    }

    /// Encode a meter-class event as a compact WS BINARY frame (MR1).
    ///
    /// Layout (little-endian, documented in the private engine protocol notes):
    /// `[u8 type (1=meters, 2=gr, 3=taps), u8 version=1, u16 n, u32 seq,
    /// u32 t_ms]`, then for meters `n × u16` (linear 0..1 → 0..65535),
    /// for gr `n × (u8 ch, u8 gate dB×4, u8 comp dB×4)` (currently one
    /// entry per frame: each per-channel `Gr` event encodes as `n=1`),
    /// for taps `[u8 tap id]` then `n × u16` (tap-native values mapped to
    /// 0..1 first: `in`/`post` are already 0..1, `gr_gate`/`gr_comp` dB
    /// are divided by [`TAPS_GR_DB_FULLSCALE`] = 24 dB and clamped).
    /// Returns `None` for every other event: binary is an encoding choice
    /// for meter fan-out only, so the adapter falls back to JSON text for
    /// control frames (and for `spectrum`, which stays JSON).
    ///
    /// `seq` is a per-client monotonic frame counter (adapter-owned),
    /// `t_ms` the engine monotonic clock in ms (`Engine::now_ms`).
    pub fn to_binary(&self, seq: u32, t_ms: u32) -> Option<Vec<u8>> {
        let header = |kind: u8, n: usize, body: usize| {
            let mut out = Vec::with_capacity(BIN_HEADER_LEN + body);
            out.push(kind);
            out.push(BIN_VERSION);
            out.extend_from_slice(&(n as u16).to_le_bytes());
            out.extend_from_slice(&seq.to_le_bytes());
            out.extend_from_slice(&t_ms.to_le_bytes());
            out
        };
        match self {
            Event::Meters { levels } => {
                let n = levels.len().min(u16::MAX as usize);
                let mut out = header(BIN_TYPE_METERS, n, n * 2);
                for level in levels.iter().take(n) {
                    out.extend_from_slice(&level_to_u16(*level).to_le_bytes());
                }
                Some(out)
            }
            Event::Gr { ch, gate, comp } => {
                let mut out = header(BIN_TYPE_GR, 1, 3);
                out.push((*ch).min(u16::from(u8::MAX)) as u8);
                out.push(db_to_u8(*gate));
                out.push(db_to_u8(*comp));
                Some(out)
            }
            Event::GrBatch { rows } => {
                let n = rows.len().min(usize::from(u8::MAX));
                let mut out = header(BIN_TYPE_GR, n, n * 3);
                for (ch, gate, comp) in rows.iter().take(n) {
                    out.push((*ch).min(u16::from(u8::MAX)) as u8);
                    out.push(db_to_u8(*gate));
                    out.push(db_to_u8(*comp));
                }
                Some(out)
            }
            Event::Taps { tap, levels } => {
                let n = levels.len().min(u16::MAX as usize);
                let mut out = header(BIN_TYPE_TAPS, n, 1 + n * 2);
                out.push(tap_id(tap));
                for level in levels.iter().take(n) {
                    out.extend_from_slice(&taps_level_to_u16(tap, *level).to_le_bytes());
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// [`Event::OutputLevels`] as a compact frame, for a client that asked
    /// for `binary_outputs`. After the header of [`Event::to_binary`] come
    /// `u64 epoch, u64 source_generation, u32 age_ms, u32 layout`, then `n`
    /// rows: `u8` with the number of levels in the low and of reductions in
    /// the high four bits, the levels as `u16` like those of meters, and the
    /// reductions as `u16` in 1/100 dB.
    /// `None` for a frame with names and for anything the layout cannot hold:
    /// those stay JSON.
    pub fn levels_to_binary(&self, seq: u32, t_ms: u32) -> Option<Vec<u8>> {
        let Event::OutputLevels {
            epoch,
            source_generation,
            age_ms,
            layout,
            targets: None,
            levels,
            reduction_db,
            ..
        } = self
        else {
            return None;
        };
        let n = u16::try_from(levels.len()).ok()?;
        let mut out = Vec::with_capacity(BIN_HEADER_LEN + 24 + levels.len() * 7);
        out.push(BIN_TYPE_OUTPUTS);
        out.push(BIN_VERSION);
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&t_ms.to_le_bytes());
        out.extend_from_slice(&epoch.to_le_bytes());
        out.extend_from_slice(&source_generation.to_le_bytes());
        for number in [*age_ms, *layout] {
            out.extend_from_slice(&u32::try_from(number).ok()?.to_le_bytes());
        }
        let mut reductions = reduction_db.iter().peekable();
        for (i, row) in levels.iter().enumerate() {
            let db = reductions
                .next_if(|(at, _)| *at == i)
                .map(|(_, db)| db.as_slice());
            if row.len() > 15 || db.is_some_and(|db| db.is_empty() || db.len() > 15) {
                return None;
            }
            let db = db.unwrap_or_default();
            out.push((row.len() as u8) | ((db.len() as u8) << 4));
            for level in row {
                out.extend_from_slice(&level_to_u16(*level as f32).to_le_bytes());
            }
            for db in db {
                let hundredths = (db.max(0.0) * 100.0).round().min(f64::from(u16::MAX));
                out.extend_from_slice(&(hundredths as u16).to_le_bytes());
            }
        }
        // A reduction that belongs to no row would be lost.
        reductions.next().is_none().then_some(out)
    }
}

/// The wire JSON of an event, made when somebody first reads it and then
/// shared. Most meter frames leave as binary and never need the text.
#[derive(Debug, Clone)]
pub struct WireJson {
    event: std::sync::Arc<Event>,
    text: std::sync::Arc<std::sync::OnceLock<String>>,
}

impl std::ops::Deref for WireJson {
    type Target = str;

    fn deref(&self) -> &str {
        self.text.get_or_init(|| self.event.to_json())
    }
}

impl std::fmt::Display for WireJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

/// One engine-to-mailbox frame: the typed [`Event`] plus its wire JSON,
/// serialized at most once.
///
/// `broadcast` builds one `SharedEvent` per event and hands an `Arc` clone
/// to every client's mailbox, so N clients share one `serde_json` run and
/// one backing allocation instead of paying N serializations. Adapters use
/// [`SharedEvent::json`] for the text path (control frames, and stream
/// frames for clients that did not negotiate binary) and fall back to
/// [`Event::to_binary`] per client only where the encoding is inherently
/// per-client (binary meter frames carry a per-connection sequence
/// number). Ordering and per-client filtering (unicast vs broadcast,
/// `broadcast_except` skips) are unchanged, only the serialization and
/// the per-client `Event` clone are deduped.
#[derive(Debug, Clone)]
pub struct SharedEvent {
    /// The typed event (shared: cloning this is one `Arc` bump, never a
    /// deep clone of the level/bin/holdings vectors).
    pub event: std::sync::Arc<Event>,
    /// `event.to_json()`, computed once for every client that reads it.
    pub json: WireJson,
}

impl SharedEvent {
    /// Wrap `event` for every client.
    pub fn new(event: Event) -> Self {
        let event = std::sync::Arc::new(event);
        Self {
            json: WireJson {
                event: std::sync::Arc::clone(&event),
                text: Default::default(),
            },
            event,
        }
    }

    /// The `type` tag string (see [`Event::tag`]).
    pub fn tag(&self) -> &'static str {
        self.event.tag()
    }
}

impl std::ops::Deref for SharedEvent {
    type Target = Event;

    fn deref(&self) -> &Event {
        &self.event
    }
}

/// Parse one wire JSON line into a [`Cmd`].
///
/// Unknown `cmd` tags keep the historical `unknown cmd "bogus"` message;
/// other shape errors become `invalid command: ...`. Both are plain errors
/// for the adapter to wrap in an [`Event::Error`] unicast, the connection
/// stays open either way.
pub fn parse_cmd(text: &str) -> Result<Cmd, String> {
    parse_session_cmd(text).map(|(cmd, _)| cmd)
}

/// Hot edits carry the viewer's sync_epoch in a top-level `epoch` field.
/// Keep the public typed command shapes intact. Reviewed operations continue
/// to own their own session fields, parsing and correlated rejection replies.
pub(crate) fn parse_session_cmd(text: &str) -> Result<(Cmd, Option<u64>), String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    if let Some(tag) = v.get("cmd").and_then(serde_json::Value::as_str) {
        if tag == "processor_group" && text.len() > 4096 {
            return Err("processor group command too large".into());
        }
        if tag == "local_group" && text.len() > 4096 {
            return Err("local group command too large".into());
        }
        if tag == "shared_groups" && text.len() > 128 * 1024 {
            return Err("shared groups command too large".into());
        }
        if tag == "mix_draft" && text.len() > 32 * 1024 {
            return Err("mix draft command too large".into());
        }
        if tag == "gain_compensation" && text.len() > 2048 {
            return Err("gain compensation command too large".into());
        }
        if tag == "input_link" && text.len() > 2048 {
            return Err("input link command too large".into());
        }
        if tag == "setup_action" && text.len() > 4096 {
            return Err("setup action command too large".into());
        }
        if tag == "level_fade" && text.len() > 2048 {
            return Err("level fade command too large".into());
        }
        if tag == "route_step" && text.len() > 128 * 1024 {
            return Err("routing review too large".into());
        }
        if tag == "mix_copy" {
            let limit = if v.get("operation").and_then(Value::as_str) == Some("preview_preset") {
                128 * 1024
            } else {
                16 * 1024
            };
            if text.len() > limit {
                return Err("mix copy command too large".into());
            }
        }
        if tag == "send_tap_batch" && text.len() > 16 * 1024 {
            return Err("send tap batch command too large".into());
        }
        if tag == "monitor_group" && text.len() > 16 * 1024 {
            return Err("monitor group command too large".into());
        }
        if tag == "layer_action" && text.len() > 4096 {
            return Err("layer action command too large".into());
        }
        if tag == "local_library_recall" && text.len() > 8192 {
            return Err("local recall command too large".into());
        }
        if tag == "feedback_eq" && text.len() > 2048 {
            return Err("feedback EQ command too large".into());
        }
        if !Cmd::known_tags().contains(&tag) {
            return Err(format!("unknown cmd {tag:?}"));
        }
    }
    let epoch = v.get("epoch").map(Value::as_u64);
    let cmd: Cmd = serde_json::from_value(v).map_err(|e| format!("invalid command: {e}"))?;
    // Anyone who joins can send these, and their names are kept for a while.
    if text.len() > 16 * 1024
        && (cmd.live_edit()
            || matches!(
                cmd,
                Cmd::Focus { .. } | Cmd::Shown { .. } | Cmd::ReadFirst { .. }
            ))
    {
        return Err("command too large".into());
    }
    if cmd.live_edit() && epoch == Some(None) {
        return Err("invalid command: epoch must be an unsigned integer".into());
    }
    Ok((cmd, epoch.flatten()))
}

/// The request id in a command that could not be read as one.
pub(crate) fn request_id_in(text: &str) -> Option<serde_json::Value> {
    take_request_id(serde_json::from_str(text).ok()?)
}

fn take_request_id(mut command: serde_json::Value) -> Option<serde_json::Value> {
    let id = command.get_mut("request_id")?.take();
    (id.is_string() || id.is_number()).then_some(id)
}

impl Cmd {
    /// The id by which the client knows the answer, if it gave one.
    pub(crate) fn request_id(&self) -> Option<serde_json::Value> {
        match self {
            // These can be large, so they are not written out for their id.
            Self::LocalLibraryMutate { request_id, .. }
            | Self::Prepare { request_id, .. }
            | Self::SceneFile { request_id, .. } => Some(request_id.as_str().into()),
            // A cancel names the request that it ends, not itself.
            Self::FileUpload { .. } | Self::NativeLibraryCancel { .. } => None,
            // These have none, and there are many of them.
            _ if self.live_edit() => None,
            _ => take_request_id(serde_json::to_value(self).ok()?),
        }
    }

    /// Moves of one control share a key. Each sets an absolute value, so the
    /// newest one replaces those that still wait.
    pub fn control_key(&self) -> Option<String> {
        if matches!(self, Self::Param { field, .. } if field == "link")
            || !matches!(
                self,
                Self::Fader { .. }
                    | Self::Mute { .. }
                    | Self::MainFader { .. }
                    | Self::MainMute { .. }
                    | Self::Param { .. }
                    | Self::BusFader { .. }
                    | Self::BusMute { .. }
                    | Self::SubgroupFader { .. }
                    | Self::SubgroupMute { .. }
                    | Self::MuteGroup { .. }
                    | Self::FxParam { .. }
                    | Self::FxBypass { .. }
                    | Self::FxOn { .. }
            )
        {
            return None;
        }
        let mut control = serde_json::to_value(self).ok()?;
        let fields = control.as_object_mut()?;
        for value in ["value", "muted", "on", "bypass"] {
            fields.remove(value);
        }
        Some(control.to_string())
    }

    /// A move of a fader, a send level or a pan. No other control depends on
    /// it, so it need not wait for moves of other levels. A switch does wait,
    /// and holds up what comes after it: a mute must be on before its fader
    /// goes up.
    pub fn moves_level(&self) -> bool {
        match self {
            Self::Fader { .. }
            | Self::MainFader { .. }
            | Self::BusFader { .. }
            | Self::SubgroupFader { .. } => true,
            Self::Param { field, value, .. } => {
                value.is_number()
                    && (matches!(field.as_str(), "fader" | "pan")
                        || matches!(
                            openfader_core::access::send_field(field),
                            Some((_, _, "level" | "pan"))
                        ))
            }
            _ => false,
        }
    }

    /// Whether it ends the connection that is there now.
    pub fn leaves_mixer(&self) -> bool {
        matches!(
            self,
            Self::Connect { .. }
                | Self::ConnectDevice { .. }
                | Self::Disconnect
                | Self::Offline { .. }
        )
    }

    /// Work of several writes that belong together, with something to do after
    /// the last one.
    pub(crate) fn writes_in_steps(&self) -> bool {
        matches!(
            self,
            Self::LocalLibraryRecall(_)
                | Self::Prepare { .. }
                | Self::LocalGroup(_)
                | Self::ProcessorGroup(_)
                | Self::MixDraft(_)
                | Self::GainCompensation(_)
                | Self::InputLink(_)
                | Self::SetupAction(_)
                | Self::MixCopy(_)
                | Self::SendTapBatch(_)
                | Self::MonitorGroup(_)
                | Self::LayerAction(_)
                | Self::NativeLibrary { .. }
        )
    }

    /// Edits that must not arrive long after they were made.
    pub(crate) fn expires(&self) -> bool {
        match self {
            Self::InputProcessor { value, .. } => value.is_some(),
            Self::DestinationParam { .. } => true,
            Self::FxParamGuarded(edit) => edit.preset.is_none(),
            Self::OfflinePush { .. } | Self::OfflineDiscard | Self::FxSetType { .. } => false,
            _ => self.live_edit(),
        }
    }

    /// The name of the command, and the strip and control it moves.
    pub(crate) fn edited(&self) -> (String, Option<u16>, Option<String>) {
        let edit = serde_json::to_value(self).unwrap_or_default();
        let text = |name: &str| Some(edit.get(name)?.as_str()?.to_string());
        let cmd = text("cmd").unwrap_or_default();
        let field = match self {
            Self::Fader { .. } | Self::Mute { .. } => Some(cmd.clone()),
            Self::DestinationParam { .. } => text("control"),
            _ => text("field"),
        };
        let ch = edit.get("ch").and_then(|ch| ch.as_u64()?.try_into().ok());
        (cmd, ch, field)
    }

    /// The surface commands which predate epoch-bearing review requests.
    pub(crate) fn live_edit(&self) -> bool {
        matches!(
            self,
            Self::OfflinePush { .. }
                | Self::OfflineDiscard
                | Self::Fader { .. }
                | Self::Mute { .. }
                | Self::MainFader { .. }
                | Self::MainMute { .. }
                | Self::Solo { .. }
                | Self::ClearSolo
                | Self::Param { .. }
                | Self::ParamGuarded { .. }
                | Self::BusFader { .. }
                | Self::BusMute { .. }
                | Self::SubgroupFader { .. }
                | Self::SubgroupMute { .. }
                | Self::SubgroupAssign { .. }
                | Self::MuteGroup { .. }
                | Self::MuteGroupAssign { .. }
                | Self::FxSetType { .. }
                | Self::FxParam { .. }
                | Self::FxBypass { .. }
                | Self::FxOn { .. }
        )
    }
}

/// `skip_serializing_if` for additive bools that default false (keeps
/// older frames byte-identical while the flag is off).
pub fn is_false(v: &bool) -> bool {
    !*v
}

pub const BIN_TYPE_METERS: u8 = 1;
pub const BIN_TYPE_GR: u8 = 2;
pub const BIN_TYPE_TAPS: u8 = 3;
pub const BIN_TYPE_OUTPUTS: u8 = 4;
/// Binary meter frame layout version (bump on any layout change).
pub const BIN_VERSION: u8 = 1;
/// Binary meter frame header length in bytes
/// (`type u8, version u8, n u16, seq u32, t_ms u32`, all LE).
pub const BIN_HEADER_LEN: usize = 12;
/// Max GR value representable in the `u8 dB×4` binary encoding
/// (255 / 4 = 63.75 dB reduction; larger values saturate).
pub const GR_DB_MAX: f32 = 63.75;
/// Full-scale dB for GR taps in binary taps frames: `gr_gate`/`gr_comp`
/// dB values are divided by this before `u16` quantization (sim GR taps
/// peak near 12 dB, so 24 dB keeps headroom without wasting codes).
pub const TAPS_GR_DB_FULLSCALE: f32 = 24.0;

/// Meter-tap wire id for binary taps frames (`in`=0, `post`=1,
/// `gr_gate`=2, `gr_comp`=3; anything else = 255).
pub fn tap_id(tap: &str) -> u8 {
    match tap {
        "in" => 0,
        "post" => 1,
        "gr_gate" => 2,
        "gr_comp" => 3,
        _ => 255,
    }
}

/// Tap-native value → `u16` binary taps sample: `in`/`post` ride
/// [`level_to_u16`]; GR dB values scale by [`TAPS_GR_DB_FULLSCALE`].
pub fn taps_level_to_u16(tap: &str, v: f32) -> u16 {
    match tap {
        "gr_gate" | "gr_comp" => level_to_u16(v.max(0.0) / TAPS_GR_DB_FULLSCALE),
        _ => level_to_u16(v),
    }
}

/// `u16` binary taps sample → tap-native value (inverse of
/// [`taps_level_to_u16`]).
pub fn u16_to_taps_level(tap: &str, q: u16) -> f32 {
    match tap {
        "gr_gate" | "gr_comp" => u16_to_level(q) * TAPS_GR_DB_FULLSCALE,
        _ => u16_to_level(q),
    }
}

/// Linear 0..1 level → `u16` binary meter sample (clamped, rounded).
pub fn level_to_u16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

/// `u16` binary meter sample → linear 0..1 level.
pub fn u16_to_level(q: u16) -> f32 {
    f32::from(q) / 65535.0
}

/// GR dB reduction (>= 0) → `u8` binary sample at 1/4 dB
/// (clamped to `0..=GR_DB_MAX`, rounded).
pub fn db_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, GR_DB_MAX) * 4.0).round() as u8
}

/// `u8` binary GR sample → dB reduction.
pub fn u8_to_db(q: u8) -> f32 {
    f32::from(q) / 4.0
}
