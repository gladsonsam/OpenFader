//! Erased driver registry: every desk provider behind one object-safe
//! trait, so the session holds a `HashMap<String, RegisteredDriver>` and
//! never names a concrete driver type.
//!
//! [`MixerDriver`] itself is not dyn-compatible (async methods in traits
//! desugar to per-method `impl Future`, which is not object-safe), so this
//! module mirrors its full surface on [`DynDriver`] with
//! [`async_trait`](async_trait::async_trait) erasure and adds the
//! engine-only extensions that used to be concrete-type branches in
//! `engine.rs` (FX design rack, patch plane, meter taps, GR, hardware
//! flags). The `impl_dyn_driver` macro forwards the whole
//! [`MixerDriver`] surface; each provider then overrides only the
//! extensions it supports (defaults are honestly unsupported).
//!
//! A new provider: implement [`DynDriver`] here (mirror macro +
//! extension overrides) and append one [`RegisteredDriver`] row in
//! [`registered_drivers`]. `engine.rs` needs zero edits.

pub mod routing;
mod send_destinations;
mod xair_input_link;

use crate::engine::providers::xair_returns;
use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use openfader_core::{
    params::{ParamDef, ParamRegistry},
    MeterFrame, MixerDriver, MixerInfo, MixerSnapshot, ParamUpdate, ParamValue, StripFamily,
    StripId, StripKind,
};

/// Neutral FX slot view: the sim design rack projected off the sim type so
/// session logic never names a provider type.
#[derive(Clone, Debug, Default)]
pub struct FxSlotView {
    pub fx_type: String,
    pub on: bool,
    pub bypass: bool,
    pub params: Vec<f32>,
}

/// The strip metering a rack slot and its current peak, when sampled.
pub struct FxReturnMeter {
    pub key: String,
    pub label: String,
    pub level: Option<f32>,
}

/// Group masters that can independently hold a strip muted. A provider
/// can also change member switches directly, requiring fresh observations.
#[derive(Clone, Copy, Default)]
pub struct GroupMutePolicy {
    pub mute_groups: bool,
    pub dcas: bool,
    pub refresh_members: &'static [StripKind],
}

/// Neutral routing group behind `caps.routing` (key/label/count).
#[derive(Clone, Debug)]
pub struct RoutingGroup {
    pub key: &'static str,
    pub label: &'static str,
    pub count: usize,
}

/// Accepted route plus its parameter-plane projection, when one exists.
/// The engine uses its normal accepted/verified provenance for that projection.
pub struct RoutingPatch {
    pub label: String,
    pub param: Option<(&'static str, ParamValue)>,
}

/// A provider-named patch destination within each input (e.g. A/B).
#[derive(Clone, Debug)]
pub struct RoutingTarget {
    pub key: &'static str,
    pub label: &'static str,
    pub clearable: bool,
}

/// Neutral meter taps behind the `taps` frames (sim `poll_taps` projected
/// off the sim type).
#[derive(Clone, Debug)]
pub struct TapLevels {
    pub input: f32,
    pub post: f32,
    pub gr_gate_db: f32,
    pub gr_comp_db: f32,
}

/// FX rack flavor: which write path a rack supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxFlavor {
    /// No FX rack (zero slots, every write honestly unsupported).
    None,
    /// Design rack with string param ids (full read/write mirror).
    Design,
    /// Desk-native rack: numbered `parNN` writes only.
    Numbered,
}

/// Provider-owned generic-send destination. Stable strip keys preserve the
/// destination's live name without assuming a particular console's slot order.
#[derive(Clone, Debug, serde::Serialize)]
pub struct SendDestination {
    pub key: String,
    /// Opt into a strip-backed sends-on-faders mix. The send destination
    /// identity may differ from the master strip (e.g. an effect slot).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master_key: Option<String>,
    pub label: String,
    pub stereo: bool,
    pub allow_self: bool,
}

/// Provider-neutral description of a soundcheck route and its guards.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundcheckProfile {
    pub capture_channels: u16,
    /// Provider-owned stable physical source/tap identity for each capture lane.
    pub capture_sources: Vec<String>,
    /// Capture lane to interface output; None means this lane is not covered.
    pub output_mapping: Vec<Option<usize>>,
    pub output_channels: u16,
    pub output_mask: Vec<bool>,
    pub route_changes: Vec<(String, i32)>,
    pub snapshot_keys: Vec<String>,
    pub driver_state: serde_json::Value,
}

/// Provider-owned USB interface hints and capture labels from routing readback.
#[derive(Clone, Debug, serde::Serialize)]
pub struct RecorderDescriptor {
    /// Stable physical source/tap identities; empty when capture provenance is unknown.
    pub capture_sources: Vec<String>,
    pub interface_names: Vec<String>,
    /// Shared ASIO driver name accepted only for a matching capture layout.
    pub capture_asio_driver: Option<&'static str>,
    pub capture_channels: u16,
    pub output_channels: u16,
    pub channel_names: Vec<String>,
    pub capture_strip_ids: Vec<Vec<u16>>,
    pub input_channel_names: BTreeMap<u16, String>,
}

impl SoundcheckProfile {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=64).contains(&self.capture_channels),
            "invalid capture channel count"
        );
        anyhow::ensure!(
            (1..=64).contains(&self.output_channels),
            "invalid output channel count"
        );
        anyhow::ensure!(
            self.output_mask.len() == usize::from(self.output_channels),
            "output mask length mismatch"
        );
        anyhow::ensure!(
            self.capture_sources.len() == usize::from(self.capture_channels),
            "capture source count mismatch"
        );
        anyhow::ensure!(
            self.output_mapping.len() == usize::from(self.capture_channels),
            "playback mapping length mismatch"
        );
        let mut used = std::collections::HashSet::new();
        for (lane, output) in self.output_mapping.iter().enumerate() {
            if let Some(output) = output {
                anyhow::ensure!(
                    *output < usize::from(self.output_channels)
                        && self.output_mask[*output]
                        && used.insert(*output),
                    "invalid or duplicate playback output"
                );
                anyhow::ensure!(
                    !self.capture_sources[lane].is_empty()
                        && self.capture_sources[lane].len() <= 256
                        && !self.capture_sources[lane].chars().any(char::is_control),
                    "missing or invalid capture source identity"
                );
            }
        }
        anyhow::ensure!(!used.is_empty(), "no covered playback outputs");
        Ok(())
    }
}

/// One provider-validated selector to restore, in provider-defined order.
#[derive(Debug, Clone)]
pub struct SceneRouteChange {
    pub target: &'static str,
    pub desired: i32,
    pub max: i64,
    pub source: Option<(&'static str, u8)>,
}

/// A provider explicitly opts a pair of document formats into transfer.
/// Inputs are the existing destination, source, and one canonical scope key.
#[derive(Clone, Copy)]
pub struct SceneFileTransfer {
    pub source_format: &'static str,
    pub preview: fn(&[u8], &[u8], &str) -> anyhow::Result<serde_json::Value>,
}

/// Pure document transforms. Function pointers deliberately receive no
/// driver instance, connection, storage root or mixer control session.
#[derive(Clone, Copy)]
pub struct SceneFileCodec {
    pub format: &'static str,
    pub label: &'static str,
    pub extensions: &'static [&'static str],
    pub max_bytes: usize,
    pub transfers: &'static [SceneFileTransfer],
    pub inspect: fn(&[u8]) -> anyhow::Result<serde_json::Value>,
    pub preview: fn(&[u8], &serde_json::Value) -> anyhow::Result<serde_json::Value>,
}

/// A rack guard describes the slot after the reviewed strip changes.
/// The provider owns both the prediction and its validation at dispatch.
#[derive(Default)]
pub struct SceneInsertReview {
    pub strips: Vec<(openfader_core::destinations::DestinationControl, f32)>,
    pub rack: BTreeMap<u8, openfader_core::destinations::DestinationControl>,
}

/// A scene without the settings the connected model has no hardware for.
pub struct FittedScene {
    pub scene: crate::engine::StoredScene,
    /// What was left out, in words for the user.
    pub skipped: Vec<String>,
}

/// A provider binds scene assignment changes to its live physical scopes.
/// Restore DCA fields with the strip controls and mute groups before their masters.
#[async_trait::async_trait]
pub trait SceneMemberships: Send + Sync {
    async fn restore_memberships(
        &self,
        mute_groups: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<ParamUpdate>>;
}

#[async_trait::async_trait]
impl SceneMemberships for openfader_proto_xair::ReviewedMemberships<'_> {
    async fn restore_memberships(
        &self,
        mute_groups: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<ParamUpdate>> {
        self.restore(mute_groups, check).await
    }
}

/// A provider-owned snapshot of both the pair and the settings changed
/// implicitly by the console. The engine retains it until apply or expiry.
#[async_trait::async_trait]
pub trait PreparedInputLink: Send + Sync {
    fn members(&self) -> &[StripId];
    fn changes(&self) -> Vec<crate::protocol::InputLinkChange>;
    async fn apply(
        self: Box<Self>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
        attempted: &mut bool,
    ) -> anyhow::Result<Vec<ParamUpdate>>;
}

/// Display eligibility only. The provider still verifies the entire live
/// route, processing scope and level grid before issuing a review.
#[derive(serde::Serialize)]
pub struct GainEligibility {
    pub field: &'static str,
    pub source_field: &'static str,
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_control: Option<openfader_core::gain_compensation::SourceControl>,
    pub all_monitors: bool,
}

/// A complete independent-input review. current() must reject intervening
/// observations, including changes which have reverted. move_to() updates
/// this review only after confirming the complete block and a fresh leaf.
#[async_trait::async_trait]
pub trait PreparedProcessorInput: Send + Sync {
    fn current(&self) -> anyhow::Result<f32>;
    async fn recheck(&self, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<()>;
    async fn move_to(
        &mut self,
        db: f32,
        check: openfader_core::input_processors::RecallCheck<'_>,
        before_dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<std::time::Instant>;
}

#[async_trait::async_trait]
impl PreparedProcessorInput for openfader_proto_xair::GroupInput {
    fn current(&self) -> anyhow::Result<f32> { self.current() }
    async fn recheck(&self, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<()> {
        self.recheck(check).await
    }
    async fn move_to(
        &mut self,
        db: f32,
        check: openfader_core::input_processors::RecallCheck<'_>,
        before_dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<std::time::Instant> {
        self.move_to(db, check, before_dispatch).await
    }
}

/// One absolute send and its observer. The provider owns the physical
/// coupling, routing selectors, native grid and fresh post-write evidence.
#[async_trait::async_trait]
pub trait PreparedTargetMix: Send + Sync {
    fn capture(&self) -> &openfader_core::monitor_group::Capture;
    fn identity(&self) -> anyhow::Result<openfader_core::monitor_group::TargetIdentity>;
    async fn apply(
        self: Box<Self>,
        step: &openfader_core::monitor_group::Step,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::mix_copy::Progress,
    ) -> anyhow::Result<()>;
}

#[async_trait::async_trait]
impl PreparedTargetMix for openfader_proto_xair::TargetMixReview {
    fn capture(&self) -> &openfader_core::monitor_group::Capture {
        self.capture()
    }
    fn identity(&self) -> anyhow::Result<openfader_core::monitor_group::TargetIdentity> {
        self.identity()
    }
    async fn apply(
        self: Box<Self>,
        step: &openfader_core::monitor_group::Step,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::mix_copy::Progress,
    ) -> anyhow::Result<()> {
        (*self).apply(step, check, progress).await
    }
}

#[async_trait::async_trait]
pub trait PreparedLocalGroup: Send + Sync {
    fn capture(&self) -> &openfader_core::local_group::Capture;
    async fn apply(
        &mut self,
        action: openfader_core::local_group::Action<'_>,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::local_group::Progress,
    ) -> anyhow::Result<Vec<openfader_core::local_group::Member>>;
}

#[async_trait::async_trait]
impl PreparedLocalGroup for openfader_proto_xair::local_group::Review {
    fn capture(&self) -> &openfader_core::local_group::Capture {
        self.capture()
    }
    async fn apply(
        &mut self,
        action: openfader_core::local_group::Action<'_>,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::local_group::Progress,
    ) -> anyhow::Result<Vec<openfader_core::local_group::Member>> {
        self.apply(action, check, progress).await
    }
}

/// One physical Main fader. A linked change must return both independent
/// observations. The permit is consumed even on an ambiguous write.
#[async_trait::async_trait]
pub trait PreparedMainLevel: Send + Sync {
    fn members(&self) -> &[openfader_core::local_group::Member];
    async fn set(
        self: Box<Self>,
        level: &openfader_core::layer_action::Number,
        check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<Vec<openfader_core::mix_copy::Readback>>;
}

#[async_trait::async_trait]
impl PreparedMainLevel for openfader_proto_xair::local_group::MainLevel {
    fn members(&self) -> &[openfader_core::local_group::Member] {
        self.members()
    }
    async fn set(
        self: Box<Self>,
        level: &openfader_core::layer_action::Number,
        check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<Vec<openfader_core::mix_copy::Readback>> {
        (*self).set(level, check).await
    }
}

/// Private, live provider scope. A step must dispatch once and report a
/// fresh, exact receipt for just the requested independent control.
#[async_trait::async_trait]
pub trait PreparedMixDraft: Send + Sync {
    async fn step(
        &mut self,
        strip: StripId,
        desired: &openfader_core::layer_action::Setting,
        last: bool,
        check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<openfader_core::ParamUpdate>;
}

#[async_trait::async_trait]
impl PreparedMixDraft for openfader_proto_xair::local_group::DraftReview {
    async fn step(
        &mut self,
        strip: StripId,
        desired: &openfader_core::layer_action::Setting,
        last: bool,
        check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<openfader_core::ParamUpdate> {
        self.step(strip, desired, last, check).await
    }
}

#[async_trait::async_trait]
pub trait PreparedGainCompensation: Send + Sync {
    fn preview(&self) -> &openfader_core::gain_compensation::Preview;
    async fn apply(
        self: Box<Self>,
        delta_db: f32,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::gain_compensation::Progress,
    ) -> anyhow::Result<()>;
}

#[async_trait::async_trait]
impl PreparedGainCompensation for openfader_proto_xair::gain_compensation::Review {
    fn preview(&self) -> &openfader_core::gain_compensation::Preview {
        self.preview()
    }
    async fn apply(
        self: Box<Self>,
        delta_db: f32,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::gain_compensation::Progress,
    ) -> anyhow::Result<()> {
        (*self).apply(delta_db, check, progress).await
    }
}

/// Object-safe mirror of [`MixerDriver`] plus the engine-only extensions.
/// Extension defaults are honestly unsupported; providers override what they serve.
#[async_trait::async_trait]
pub trait DynDriver: Send + Sync {
    fn console_controls_capability(
        &self,
    ) -> openfader_core::console_controls::ConsoleControlsCapability;
    async fn console_controls_node(
        &self,
        path: &str,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode>;
    async fn console_control_write(
        &self,
        request: &openfader_core::console_controls::ConsoleControlWrite,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult>;
    /// Explicit opt-in, limited to linear dB fields with an exact native grid.
    fn processor_group_fields(&self) -> &'static [&'static str] { &[] }
    async fn prepare_processor_input(
        self: Arc<Self>,
        _strip: StripId,
        _field: &str,
        _check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        anyhow::bail!("Processor groups unavailable")
    }
    fn main_level_profile(&self) -> Option<openfader_core::local_group::MainLevelProfile> {
        None
    }
    async fn prepare_main_level(
        self: Arc<Self>,
        _strips: &[StripId],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMainLevel>> {
        anyhow::bail!("Main level unavailable")
    }
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> {
        None
    }
    async fn local_group_targets(&self, _strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        anyhow::bail!("Input groups unavailable")
    }
    async fn local_group_pairs(&self, _strips: &[StripId]) -> anyhow::Result<Vec<[StripId; 2]>> {
        Ok(Vec::new())
    }
    async fn prepare_paired_local_group(
        self: Arc<Self>,
        _strips: &[StripId],
        _pairs: &[[StripId; 2]],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        anyhow::bail!("Paired groups unavailable")
    }
    async fn prepare_local_group(
        self: Arc<Self>,
        _strips: &[StripId],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        anyhow::bail!("Input groups unavailable")
    }

    fn gain_compensation_targets(&self) -> Vec<String> {
        Vec::new()
    }
    fn gain_eligibility(&self) -> Option<GainEligibility> {
        None
    }
    /// Additional controls require explicit selection and full mix access.
    fn gain_alternatives(&self) -> Vec<GainEligibility> {
        Vec::new()
    }
    async fn prepare_gain_compensation(
        self: Arc<Self>,
        _strip: StripId,
        _field: Option<&str>,
        _all_monitors: bool,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedGainCompensation>> {
        anyhow::bail!("Gain compensation unavailable")
    }

    fn input_link_preview(&self) -> bool {
        false
    }
    async fn prepare_input_link(
        self: Arc<Self>,
        _strip: StripId,
        _linked: bool,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Box<dyn PreparedInputLink>> {
        anyhow::bail!("Stereo pair review unavailable")
    }

    fn scene_file_codec(&self) -> Option<SceneFileCodec> {
        None
    }

    /// Additional file types that have no live capture or comparison path.
    fn offline_scene_codecs(&self) -> &'static [SceneFileCodec] {
        &[]
    }

    /// Optional live source for the provider's offline document codec.
    /// The caller cannot choose a network endpoint, a node or a saved slot.
    fn scene_file_capture_available(&self) -> bool {
        false
    }
    async fn capture_scene_file(
        &self,
        _check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<String> {
        anyhow::bail!("Current mix scene export is unavailable")
    }

    fn mix_copy_capabilities(&self) -> Option<openfader_core::mix_copy::Capabilities> {
        None
    }
    async fn mix_copy_preview(
        &self,
        _selection: &openfader_core::mix_copy::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::mix_copy::Plan> {
        anyhow::bail!("Mix copy unavailable for this provider")
    }
    /// Recheck the entire plan before writing, check authorization at
    /// dispatch, and record only fresh, independently verified fields.
    async fn mix_copy_apply(
        &self,
        _selection: &openfader_core::mix_copy::Selection,
        _plan: &openfader_core::mix_copy::Plan,
        _mute_destination: bool,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Mix copy unavailable for this provider")
    }

    /// Opt-in to reading independent input faders and mutes. Connection
    /// and selector revisions are private. A missing revision blocks a row.
    fn mix_draft_connection(&self) -> Option<u64> {
        None
    }
    fn mix_draft_revision(&self, _strip: StripId) -> Option<u64> {
        None
    }
    async fn mix_draft_input(
        &self,
        _strip: StripId,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> Result<openfader_core::layer_action::DraftInput, &'static str> {
        Err("Input unavailable")
    }

    async fn prepare_mix_draft(
        self: Arc<Self>,
        _rows: &[(StripId, openfader_core::layer_action::DraftInput)],
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMixDraft>> {
        anyhow::bail!("Draft apply unavailable")
    }

    /// Reviewed arranger steps target provider-approved strips. The optional step contains
    /// the expected input states, selected index and explicit desired state.
    /// Call check(true) at dispatch and return fresh readback for every row.
    fn layer_actions_available(&self) -> bool {
        false
    }
    /// An arranger never inherits scene support or raw fader ranges.
    fn layer_action_target(&self, _strip: StripId) -> bool {
        false
    }
    fn layer_level_presets(&self, _strip: StripId) -> Vec<openfader_core::layer_action::Number> {
        Vec::new()
    }
    /// Fresh, provider-confirmed independent inputs for the action picker.
    async fn independent_layer_inputs(&self, _strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        anyhow::bail!("Independent inputs unavailable for this provider")
    }
    /// A scene control may only move to another independent input when
    /// the provider can pin its complete live selectors for every step.
    fn layer_remap_available(&self) -> bool {
        false
    }
    async fn layer_remap_scope(
        &self,
        _strip: StripId,
    ) -> anyhow::Result<openfader_core::layer_action::SceneInput> {
        anyhow::bail!("Scene remapping unavailable")
    }
    /// Omit linked inputs whose saved and live policies are incompatible.
    async fn layer_scene_links(
        &self,
        _strips: &[StripId],
        _saved: &openfader_core::link_settings::StereoLinkSettings,
    ) -> anyhow::Result<openfader_core::layer_action::SceneLinks> {
        anyhow::bail!("Scene input links unavailable for this provider")
    }
    /// Accept only scene positions the current provider can review and
    /// reproduce, with its own units and native control resolution.
    fn layer_scene_number(
        &self,
        _field: openfader_core::layer_action::Control,
        _value: f32,
    ) -> Option<openfader_core::layer_action::Number> {
        None
    }
    async fn layer_controls(
        &self,
        _fields: &[openfader_core::layer_action::Control],
        _strips: &[StripId],
        _scene: Option<&[openfader_core::layer_action::SceneInput]>,
        _step: Option<openfader_core::layer_action::Step<'_>>,
        _check: openfader_core::layer_action::Check<'_>,
    ) -> anyhow::Result<Vec<openfader_core::layer_action::Readback>> {
        anyhow::bail!("Layer actions unavailable for this provider")
    }

    /// Internal groups adjust individual sends only. A provider must supply
    /// the exact common relative steps and guard the entire physical scope.
    fn send_tap_batch_capabilities(&self) -> Option<openfader_core::send_tap_batch::Capabilities> {
        None
    }
    async fn send_tap_batch_preview(
        &self,
        _selection: &openfader_core::send_tap_batch::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::send_tap_batch::Review> {
        anyhow::bail!("Batch send taps unavailable for this provider")
    }
    async fn send_tap_batch_apply(
        &self,
        _selection: &openfader_core::send_tap_batch::Selection,
        _review: &openfader_core::send_tap_batch::Review,
        _mute_destination: bool,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Batch send taps unavailable for this provider")
    }
    /// The second element is the provider's explicit off value in dB.
    fn target_mix_capabilities(&self) -> Option<(openfader_core::monitor_group::Capabilities, f32)> {
        None
    }
    /// Physical detents in travel order, including the distinct silent end.
    /// This describes the scale only. Each edit still needs a live capture.
    fn target_mix_grid(&self) -> anyhow::Result<Vec<openfader_core::monitor_group::Target>> {
        anyhow::bail!("Send positions unavailable for this provider")
    }
    async fn prepare_target_mix(
        self: Arc<Self>,
        _selection: &openfader_core::monitor_group::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
        _deadline: std::time::Instant,
    ) -> anyhow::Result<Box<dyn PreparedTargetMix>> {
        anyhow::bail!("Target mix unavailable for this provider")
    }
    fn monitor_group_capabilities(&self) -> Option<openfader_core::monitor_group::Capabilities> {
        None
    }
    async fn monitor_group_capture(
        &self,
        _selection: &openfader_core::monitor_group::Selection,
        _check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::monitor_group::Capture> {
        anyhow::bail!("Monitor groups unavailable for this provider")
    }
    async fn monitor_group_move(
        &self,
        _selection: &openfader_core::monitor_group::Selection,
        _capture: &openfader_core::monitor_group::Capture,
        _step: &openfader_core::monitor_group::Step,
        _check: openfader_core::mix_copy::Check<'_>,
        _progress: &mut openfader_core::mix_copy::Progress,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Monitor groups unavailable for this provider")
    }

    async fn diagnostics(
        &self,
        _offset: usize,
        _limit: usize,
    ) -> anyhow::Result<serde_json::Value> {
        Ok(
            serde_json::json!({"supported": false, "reason": "This provider does not expose raw diagnostics.", "rows": [], "offset": 0, "total": 0}),
        )
    }

    /// Read-only identification, independent of the active mixer session.
    /// New providers implement this and discovery alongside their driver.
    async fn identify(
        &self,
        _ip: IpAddr,
        _budget: std::time::Duration,
    ) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        None
    }
    async fn discover(
        &self,
        _budget: std::time::Duration,
    ) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        Vec::new()
    }
    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String {
        self.display_name(&device.model)
    }
    /// Read-only control-path liveness, independent of cached display values.
    /// Providers with push caches must override this with a bounded wire query.
    async fn control_health(&self) -> anyhow::Result<()> {
        self.get_main_fader().await.map(|_| ())
    }
    // ---- MixerDriver mirror (every provider forwards these) ----
    fn name(&self) -> &'static str;
    fn channel_count(&self) -> usize;
    fn strip_count(&self) -> usize;
    fn topology(&self) -> Vec<StripFamily>;
    fn stereo_pairs(&self) -> Vec<[u16; 2]> {
        Vec::new()
    }
    fn linked_control(&self, _param: &str) -> Option<openfader_core::params::LinkedControl> {
        None
    }
    /// Applicable witnesses required from each participant before an edit.
    fn linked_edit_fields(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    /// Numeric coordinates that may share this gesture and access scope.
    fn linked_edit_group(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    /// Some(empty) guards the live source and destination pairing only.
    /// Other rows also require these per-send leaves on each participant.
    fn send_edit_fields(&self, _param: &str) -> Option<&'static [&'static str]> {
        None
    }
    fn send_assignment(&self, _field: &str, _value: &ParamValue, _expected: Option<&std::collections::BTreeMap<String, ParamValue>>) -> bool {
        false
    }
    fn linked_readbacks(&self, _strip: StripId, _param: &str) -> Vec<(StripId, String)> {
        Vec::new()
    }
    /// All strips affected by a shared linked control. Providers keep
    /// independent input controls local; the engine checks every member
    /// before any write. An unavailable link state must fail closed.
    async fn control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>>;

    fn current_control_members(
        &self,
        _strip: StripId,
        _param: &str,
    ) -> anyhow::Result<Option<Vec<StripId>>> {
        Ok(None)
    }

    async fn set_stereo_link(
        &self,
        source: StripId,
        linked: bool,
    ) -> anyhow::Result<Vec<(StripId, String, ParamValue)>>;
    fn capabilities(&self) -> &'static [&'static str];
    /// Provider-contributed param definitions, merged with the canonical
    /// catalogue at engine boot (see [`RegisteredDriver::param_registry`]);
    /// mirrors [`MixerDriver::param_defs`].
    fn param_defs(&self) -> &'static [ParamDef];
    /// Optional per-channel automix gain parameter used by telemetry.
    fn automix_gain_param(&self) -> Option<&'static str> {
        None
    }
    /// Timeout budget and concurrency policy for initial master readback.
    fn initial_read_timeout(&self) -> std::time::Duration {
        openfader_transport::session::DEFAULT_QUERY_TIMEOUT
    }
    fn concurrent_initial_master_reads(&self) -> bool {
        false
    }
    fn capture_input_links_with_global(&self) -> bool {
        false
    }
    fn guarded_bus_writes(&self) -> bool {
        false
    }
    fn guarded_link_writes(&self) -> bool {
        false
    }
    /// Some opts into whole-mask scene recall for both these assignment
    /// parameters and the provider's separate mute-group membership block.
    fn scene_membership_fields(&self) -> Option<&'static [&'static str]> {
        None
    }
    async fn review_scene_memberships(
        &self,
        _fields: &BTreeMap<(u16, String), bool>,
        _mutes: &BTreeMap<u16, u32>,
        _settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        _inputs: &[([u16; 2], bool)],
    ) -> anyhow::Result<Box<dyn SceneMemberships + '_>> {
        anyhow::bail!("Assignment recall unavailable")
    }
    fn guarded_insert_fields(&self) -> &'static [&'static str] {
        &[]
    }
    async fn review_scene_inserts(
        &self,
        _requested: &BTreeMap<(u16, String), ParamValue>,
        _settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        _inputs: &[([u16; 2], bool)],
        _rack: &[crate::engine::StoredFx],
    ) -> anyhow::Result<SceneInsertReview> {
        anyhow::bail!("Insert recall unavailable")
    }
    fn guarded_scene_fx(&self) -> bool {
        false
    }
    async fn apply_reviewed_scene_fx(
        &self,
        _row: &crate::engine::StoredFx,
        _guard: &openfader_core::destinations::DestinationControl,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("Guarded FX recall unavailable")
    }
    fn guarded_send_writes(&self) -> bool {
        false
    }
    fn send_level_position(&self, db: f32) -> anyhow::Result<f32>;
    fn guarded_preamp_writes(&self) -> bool {
        false
    }
    /// Validate provider-owned approval fields before command-specific
    /// dispatch can consume or discard context. No transport I/O.
    fn validate_live_param_context(
        &self,
        _param: &str,
        _expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// An interactive edit must carry this provider's observed physical
    /// preamp scope and the old value. Scene recalls have their own context.
    fn live_preamp_guard(&self, _param: &str) -> Option<&'static str> {
        None
    }
    /// An independent gain may already have exact evidence under the
    /// provider's route lock. None means refresh normally, never resend.
    async fn write_live_gain(
        &self, strip: StripId, value: ParamValue, expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<(std::time::Instant, ParamValue)>> {
        self.set_param_guarded_checked(strip, "gain", value, expected, check).await?;
        Ok(None)
    }
    /// Parameters whose recall depends on a physical selector. Pin their
    /// current values and account for only the changes planned by this recall.
    fn route_guarded_params(&self) -> &'static [&'static str] {
        &[]
    }
    async fn scene_route_param_context(
        &self,
        _strip: StripId,
        _param: &str,
        _changes: &[SceneRouteChange],
        _desired: Option<&serde_json::Value>,
    ) -> anyhow::Result<BTreeMap<String, ParamValue>> {
        anyhow::bail!("guarded source context unavailable")
    }
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        std::borrow::Cow::Borrowed(field)
    }
    /// An interrupted control stream may hide source or link changes.
    fn expire_preamp_guards(&self) {}
    /// Fields invalidated together by provider preamp updates.
    fn preamp_invalidation_fields(&self, _source: bool) -> &'static [&'static str] {
        &[]
    }
    /// Number of input strips addressed by provider preamp invalidations.
    fn preamp_invalidation_count(&self) -> usize {
        0
    }
    /// Derived metadata remains readable but must not become a recall write.
    fn param_read_only(&self, _param: &str) -> bool {
        false
    }
    /// Read-only identities required to validate a full scene, even where
    /// no writable parameter depends on them for the current source.
    fn scene_strip_context(&self, _kind: StripKind) -> &'static [&'static str] {
        &[]
    }
    /// Stored companion fields that bind a local-scene write to its source.
    fn param_write_context(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    /// Whether a parameter is meaningful for this strip's current source.
    /// Errors reject capture; false omits a genuinely inapplicable value.
    async fn capture_param_applicable(
        &self,
        _strip: StripId,
        _param: &str,
    ) -> anyhow::Result<bool> {
        Ok(true)
    }

    /// A saved setting that has no effect beside the others saved with it.
    /// Recall leaves it alone.
    fn scene_param_inert(
        &self,
        _params: &std::collections::HashMap<String, serde_json::Value>,
        _param: &str,
    ) -> bool {
        false
    }

    /// Fresh capture override for shared/dynamically read-only hardware fields.
    /// None keeps the existing cache/display capture path. An error omits the
    /// value rather than turning unavailable hardware state into a recall write.
    async fn capture_param_override(
        &self,
        _strip: StripId,
        _param: &str,
    ) -> Option<anyhow::Result<ParamValue>> {
        None
    }

    /// Semantic comparison for a structured provider value after a genuine
    /// desk read. None retains the canonical numeric/bool/text comparison.
    fn param_readback_equivalent(
        &self,
        _param: &str,
        _read: &ParamValue,
        _written: &ParamValue,
    ) -> Option<bool> {
        None
    }

    /// Optional local-scene recall group override. Console send numbering and
    /// contributed IDs need not follow the historical bus/FX catalogue split.
    /// Unspecified IDs retain the engine's legacy classification.
    fn param_recall_group(&self, _param: &str) -> Option<&'static str> {
        None
    }

    fn send_destination(&self, _slot: u16) -> Option<SendDestination> {
        None
    }
    /// A mode-dependent send declares its active rack control and value.
    /// Individually scoped sources may also bind a shared assignment revision.
    fn send_mode_control(&self, _slot: u16) -> Option<(&'static str, i32, Option<&'static str>)> {
        None
    }
    /// Compare this view again inside the checked dispatch, after any wait.
    fn interactive_send_context(&self, _strip: StripId, _field: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    /// A provider can share a strip's access scope with a send without
    /// opting into that strip's sends-on-faders workflow.
    fn send_access_master(&self, dest: &SendDestination) -> Option<String> {
        dest.master_key.clone()
    }
    /// Extra source families beyond a parameter's kind-wide scopes. Allows
    /// one named family to opt in without widening a whole shared kind.
    fn extra_param_families(&self, _id: &str) -> &'static [&'static str] {
        &[]
    }
    /// Additional individual sources when a family includes invalid routes.
    fn extra_param_strips(&self, _id: &str) -> Vec<StripId> {
        Vec::new()
    }
    fn param_applies(&self, def: &ParamDef, family: &StripFamily) -> bool {
        openfader_core::params::supports_kind(def, family.kind)
            || self.extra_param_families(def.id).contains(&family.key)
    }
    fn param_applies_at(&self, def: &ParamDef, family: &StripFamily, strip: StripId) -> bool {
        self.param_applies(def, family) || self.extra_param_strips(def.id).contains(&strip)
    }
    fn param_scope_tags(&self, def: &ParamDef) -> Vec<String> {
        let mut tags: Vec<_> = def.scopes.iter().map(|kind| kind.as_str().to_string())
            .chain(self.extra_param_families(def.id).iter().map(|key| format!("family:{key}")))
            .collect();
        let extra = self.extra_param_strips(def.id);
        if !extra.is_empty() {
            let topology = self.topology();
            tags.extend(extra.into_iter().filter_map(|id|
                openfader_core::strip_key_for_index(&topology, usize::from(id.0))
                    .map(|key| format!("strip:{key}"))));
        }
        tags
    }
    fn family_scope_tags(&self, family: &StripFamily) -> Vec<String> {
        let mut tags = vec![family.kind.as_str().to_string()];
        if self.capabilities().iter().any(|id| self.extra_param_families(id).contains(&family.key)) {
            tags.push(format!("family:{}", family.key));
        }
        tags
    }
    /// Driver-specific canonical range overrides, merged into this
    /// provider's [`ParamRegistry`]
    /// at boot (see [`RegisteredDriver::param_registry`]); mirrors
    /// [`MixerDriver::param_range_overrides`].
    fn param_range_overrides(&self) -> &'static [(&'static str, f32, f32)];
    fn legacy_native_processor_required(
        &self,
        field: &str,
        value: &ParamValue,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorDomain>>;
    async fn capture_native_processors(
        &self,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorSnapshot>>;
    fn validate_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
    ) -> anyhow::Result<()>;
    async fn revalidate_captured_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;
    async fn preflight_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;
    async fn recall_native_processors(
        &self,
        snapshot: &openfader_core::native_processor::NativeProcessorSnapshot,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<()>;

    fn param_kind_ranges(&self) -> &'static [openfader_core::params::ParamKindRange];
    /// Optional exact guarded processor targets keyed by processor id.
    fn guarded_processor_targets(
        &self,
    ) -> Option<Vec<openfader_core::input_processors::GuardedProcessorTargets>> {
        None
    }
    /// Optional exact static strip applicability for catalogue parameters.
    fn param_applicable_strips(&self, _param: &str) -> Option<Vec<u16>> {
        None
    }
    fn param_presentations(&self) -> &'static [openfader_core::params::ParamPresentation];
    fn param_label_overrides(&self) -> Vec<(&'static str, String)>;
    fn param_swatches(&self, param: &str) -> &'static [openfader_core::params::ParamSwatch];
    fn param_symbols(&self, param: &str) -> &'static [openfader_core::params::ParamSymbol];
    fn param_text_rules(&self, param: &str) -> Option<openfader_core::params::ParamTextRules>;
    fn param_numeric_display(&self, param: &str) -> Option<(f32, f32, &'static str)>;
    fn swatch_inverted(&self, _param: &str, _value: f32) -> bool {
        false
    }
    /// Optional native reset value for a numeric control on this profile.
    fn param_numeric_default(&self, _param: &str) -> Option<f32> {
        None
    }
    /// Optional uniform increment in native engineering units, starting at min.
    fn param_step(&self, _param: &str) -> Option<f32> {
        None
    }
    /// Number of native intervals and whether spacing is logarithmic.
    /// Grid positions are ordered by increasing engineering value.
    fn param_grid(&self, _param: &str) -> Option<(u16, bool)> {
        None
    }
    /// Steps of the normalized strip levels, where the rounding is known.
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        None
    }
    /// Piecewise uniform native detents, starting at the registered minimum.
    /// Each run supplies its upper endpoint and number of intervals.
    fn param_detents(&self, _param: &str) -> Vec<(f32, u16)> {
        Vec::new()
    }
    fn param_dependents(&self, _param: &str) -> &'static [&'static str] {
        &[]
    }
    async fn get_param_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        self.get_param(strip, param).await
    }
    async fn set_param_guarded(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
    ) -> anyhow::Result<()> {
        for (id, wanted) in expected {
            anyhow::ensure!(
                self.get_param_display(strip, id).await? == *wanted,
                "Setting changed. Reopen the control."
            );
        }
        self.set_param(strip, param, value).await
    }
    /// Recheck authorization immediately before a provider dispatches a
    /// shared control. Providers with shared state invoke this under their
    /// serialization lane with the freshly resolved affected members.
    async fn set_param_guarded_checked(
        &self,
        strip: StripId,
        param: &str,
        value: ParamValue,
        expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        check(&[strip])?;
        self.set_param_guarded(strip, param, value, expected).await
    }
    fn meter_taps(&self) -> &'static [&'static str];
    fn bus_count(&self) -> u8;
    fn subgroup_count(&self) -> u8;
    fn mute_group_count(&self) -> u8;
    fn file_transfer(&self) -> bool;
    fn subscribe_updates(&self) -> Option<tokio::sync::broadcast::Receiver<ParamUpdate>>;
    fn poll_meters(&self) -> MeterFrame;
    fn poll_spectrum(&self) -> Vec<openfader_core::AudioSpectrum>;
    async fn snapshot_history(
        &self,
        cursor: Option<&openfader_core::snapshot_history::SnapshotCursor>,
    ) -> openfader_core::snapshot_history::SnapshotHistoryBatch;
    async fn subscribe_snapshot_history(&self) -> Option<tokio::sync::watch::Receiver<u64>>;
    fn native_library(&self) -> Option<serde_json::Value>;
    /// Unsolicited name invalidations, scoped to the driver's dialled address.
    fn mixer_name_changes(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        None
    }
    async fn mixer_name(
        &self,
        action: &openfader_core::mixer_name::Action,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> openfader_core::mixer_name::Receipt;
    fn lan_capabilities(&self) -> Option<openfader_core::lan::LanCapabilities> {
        None
    }
    async fn read_lan(&self) -> anyhow::Result<openfader_core::lan::LanSnapshot>;
    async fn write_lan(
        &self,
        expected: openfader_core::lan::LanSnapshot,
        desired: openfader_core::lan::LanConfiguration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
        apply_requested: bool,
    ) -> Result<openfader_core::lan::LanWriteResult, openfader_core::lan::LanWriteError>;
    async fn native_library_action(
        &self,
        action: &serde_json::Value,
        expected: &serde_json::Value,
        check: openfader_core::native_library::Check<'_>,
    ) -> anyhow::Result<serde_json::Value>;
    /// Read-only native desk snapshot view (see
    /// [`MixerDriver::native_snapshots`]):
    /// `None` = the driver does not model native slots (honest
    /// `unsupported`, never faked). Sync lock-local read, no I/O.
    fn native_snapshots(&self) -> Option<openfader_core::NativeSnapshots>;
    fn factory_processor_presets(&self) -> Vec<serde_json::Value>;
    /// Fail closed unless the provider serializes writes and fresh independent
    /// readback, checking the entire captured block and observed revisions.
    fn input_processor_guard(&self) -> bool;
    /// A paired preset must explicitly support the complete block and
    /// return independently timestamped measurements for both participants.
    fn paired_preset_field(&self, _field: &str) -> bool {
        false
    }
    /// Combined DSP recall also changes bypass switches and must verify
    /// all processor blocks against one guard for both members.
    fn paired_channel_guard(&self) -> bool {
        false
    }
    async fn paired_input_processor(
        &self,
        _members: [StripId; 2],
        _processor: &str,
        _write: Option<(&str, ParamValue)>,
        _expected: Option<&serde_json::Value>,
        _check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, Vec<openfader_core::ParamUpdate>)> {
        anyhow::bail!("Paired processor presets unavailable on this mixer")
    }
    /// Optional gain-only feedback review. The measured band, native grid
    /// and complete processor snapshot are never provided by a client.
    fn feedback_eq_available(&self) -> bool {
        false
    }
    fn feedback_observation(&self, _writer: &str) -> Option<openfader_core::AudioSpectrum> {
        None
    }
    fn feedback_gain(
        &self,
        _strip: StripId,
        _bounds: [f32; 2],
        _capture: &serde_json::Value,
    ) -> anyhow::Result<openfader_core::input_processors::FeedbackGain> {
        anyhow::bail!("Feedback gain review unavailable")
    }
    async fn feedback_gain_checked(
        &self,
        _strip: StripId,
        _gain: &openfader_core::input_processors::FeedbackGain,
        _restore: bool,
        _expected: &serde_json::Value,
        _check: openfader_core::input_processors::RecallCheck<'_>,
        _dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("Guarded feedback gain change unavailable")
    }
    /// Complete EQ/filter/gate/compressor block, including enable flags.
    /// Identity, preamps, sources, mix levels and assignments are excluded.
    fn channel_processing_guard(&self) -> bool;
    /// Bind a guarded result to its observation, never to the later time
    /// it reaches the engine. A provider without wire timestamps must defer
    /// to any different observation made after it began its operation.
    async fn observed_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, std::time::Instant)> {
        let started = std::time::Instant::now();
        let result = self.input_processor(strip, processor, write, expected, check).await?;
        Ok((result, started))
    }
    async fn input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value>;
    fn destination_controls(&self) -> Vec<openfader_core::destinations::DestinationControl>;
    /// Explicit output relationships; empty means this provider has not opted in.
    fn output_relationships(&self)
        -> Vec<openfader_core::output_relationships::OutputRelationship>;

    /// Link writes require provider-local relationship and session guards.
    async fn set_output_link_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;

    /// Faders retain the core protocol scale; mute uses 0/1.
    /// False means unhandled, permitting the caller's existing legacy path.
    async fn set_output_master_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        relationship: Option<&openfader_core::output_relationships::OutputRelationship>,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<bool>;

    async fn set_destination_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
    fn factory_fx_presets(&self) -> Vec<openfader_core::fx::FxFactoryPreset>;
    /// Targets with a currently witnessed, provider-owned native reset recipe.
    fn fx_reset_targets(&self) -> Vec<String>;
    async fn reset_fx_guarded(
        &self,
        target: &str,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()>;
    async fn apply_fx_preset_guarded(
        &self,
        target: &str,
        values: &openfader_core::fx::FxPresetValues,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()>;
    async fn set_fx_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    async fn set_routing_control_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    /// Fit a scene saved on another model of this family. None means every
    /// saved setting must match the connected mixer.
    async fn fit_scene(
        &self,
        _scene: &crate::engine::StoredScene,
        _scope: Option<&crate::engine::RecallScope>,
        _topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        Ok(None)
    }
    async fn read_link_settings(
        &self,
    ) -> anyhow::Result<Option<openfader_core::link_settings::StereoLinkSettings>>;

    async fn read_automix_settings(&self) -> anyhow::Result<Option<[bool; 4]>>;
    /// Fresh complete per-target GEQ inventory; None means unsupported.
    async fn read_output_geq(
        &self,
        target: &str,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
    async fn read_output_taps(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::routing::OutputTapState>>>;

    /// Fresh complete monitor inventory; None means unsupported, incomplete reads error.
    /// Independent OSC reads cannot form an atomic snapshot during desk edits.
    async fn read_monitor_settings(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;

    /// Fresh complete RTA inventory; None means unsupported.
    async fn read_rta_settings(
        &self,
    ) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;

    /// Source-bound physical tap recall; unsupported providers reject it.
    async fn set_output_tap_guarded(
        &self,
        desired: &openfader_core::routing::OutputTapState,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    async fn set_output_processor_guarded(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
    async fn set_target_solo(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
        snapshot: &[openfader_core::destinations::DestinationControl],
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
    fn guarded_mute_group_writes(&self) -> bool {
        false
    }
    async fn set_guarded_mute_group(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("Guarded mute groups unsupported")
    }
    async fn set_guarded_solo(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _writer: &str,
        _epoch: u64,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("Guarded solo unsupported")
    }
    /// Only an independently confirmed acquisition can provide a release guard.
    async fn owned_key_listen(
        &self,
        _writer: &str,
        _epoch: u64,
    ) -> Option<openfader_core::destinations::DestinationControl> {
        None
    }
    async fn set_key_listen_guarded(
        &self,
        _row: &openfader_core::destinations::DestinationControl,
        _value: f32,
        _writer: &str,
        _epoch: u64,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        anyhow::bail!("key listen unsupported")
    }
    async fn set_destination_control(
        &self,
        target: &str,
        control: &str,
        value: f32,
        expected: f32,
    ) -> anyhow::Result<()>;
    async fn set_spectrum_target(&self, owner: &str, strip: Option<StripId>) -> anyhow::Result<()>;
    async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: openfader_core::rta::SpectrumAction,
        authorize: openfader_core::rta::SpectrumAuthorization,
    ) -> anyhow::Result<Option<openfader_core::rta::SpectrumSelection>> {
        anyhow::ensure!(
            matches!(action, openfader_core::rta::SpectrumAction::Follow) && authorize(),
            "Analyzer unavailable"
        );
        self.set_spectrum_target(owner, strip).await?;
        Ok(None)
    }
    fn feedback_spectrum_eligible(&self, _frame: &openfader_core::AudioSpectrum) -> bool {
        true
    }
    async fn connect(&self, addr: &str) -> anyhow::Result<()>;
    async fn disconnect(&self) -> anyhow::Result<()>;
    async fn refresh_streams(&self) -> anyhow::Result<()>;
    fn telemetry_timestamps(
        &self,
    ) -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)>;
    async fn set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()>;
    async fn get_fader(&self, strip: StripId) -> anyhow::Result<f32>;
    async fn set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()>;
    async fn get_mute(&self, strip: StripId) -> anyhow::Result<bool>;
    async fn set_name(&self, strip: StripId, name: &str) -> anyhow::Result<()>;
    async fn get_name(&self, strip: StripId) -> anyhow::Result<String>;
    async fn set_bus_fader(&self, bus: u8, value: f32) -> anyhow::Result<()>;
    async fn get_bus_fader(&self, bus: u8) -> anyhow::Result<f32>;
    async fn set_bus_mute(&self, bus: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_bus_mute(&self, bus: u8) -> anyhow::Result<bool>;
    async fn set_subgroup_fader(&self, group: u8, value: f32) -> anyhow::Result<()>;
    async fn get_subgroup_fader(&self, group: u8) -> anyhow::Result<f32>;
    async fn set_subgroup_mute(&self, group: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_subgroup_mute(&self, group: u8) -> anyhow::Result<bool>;
    async fn set_subgroup_assign(&self, ch: StripId, group: u8, member: bool)
        -> anyhow::Result<()>;
    async fn get_subgroup_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool>;
    async fn set_mute_group(&self, group: u8, muted: bool) -> anyhow::Result<()>;
    async fn get_mute_group_name(&self, group: u8) -> anyhow::Result<String>;
    async fn get_mute_group(&self, group: u8) -> anyhow::Result<bool>;
    async fn set_mute_group_assign(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
    ) -> anyhow::Result<()>;
    /// Return socket-timestamped membership observations when the provider
    /// can verify the full mask. Other providers retain their existing echo.
    async fn set_mute_group_assign_checked(
        &self,
        ch: StripId,
        group: u8,
        member: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Option<Vec<ParamUpdate>>> {
        check(&[ch])?;
        self.set_mute_group_assign(ch, group, member).await?;
        Ok(None)
    }
    async fn get_mute_group_assign(&self, ch: StripId, group: u8) -> anyhow::Result<bool>;
    async fn download_file(&self, filename: &str) -> anyhow::Result<Vec<u8>>;
    async fn upload_file(&self, filename: &str, data: &[u8], file_type: u32) -> anyhow::Result<()>;
    async fn set_main_fader(&self, value: f32) -> anyhow::Result<()>;
    async fn get_main_fader(&self) -> anyhow::Result<f32>;
    async fn set_main_mute(&self, muted: bool) -> anyhow::Result<()>;
    async fn get_main_mute(&self) -> anyhow::Result<bool>;
    async fn set_solo(&self, strip: StripId, soloed: bool) -> anyhow::Result<()>;
    async fn set_solo_checked(
        &self,
        strip: StripId,
        soloed: bool,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        check(&[strip])?;
        self.set_solo(strip, soloed).await
    }
    async fn get_solo(&self, strip: StripId) -> anyhow::Result<bool>;
    /// Verification/poll read: push-cache providers must withhold own writes.
    async fn get_solo_verified(&self, strip: StripId) -> anyhow::Result<bool> {
        self.get_solo(strip).await
    }
    async fn set_param(&self, strip: StripId, param: &str, value: ParamValue)
        -> anyhow::Result<()>;
    async fn get_param(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue>;
    /// Use confirmed observations for mutation echoes, avoiding a full scan.
    /// Incomplete caches emit no legacy rows; explicit snapshots still read live.
    fn mutation_state_from_observations(&self) -> bool {
        false
    }
    async fn snapshot(&self) -> anyhow::Result<MixerSnapshot>;
    async fn recall(&self, snapshot: &MixerSnapshot) -> anyhow::Result<()>;
    async fn query_info(&self) -> anyhow::Result<MixerInfo>;
    /// Observed console clock rate. None means unknown; shared code must
    /// not infer hardware clocking from the engine's DSP/simulator rate.
    async fn reported_sample_rate(&self) -> Option<u32> {
        None
    }

    async fn subscribe_meters(
        &self,
    ) -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>>;
    async fn get_fx_param(&self, slot: u8, param: u8) -> anyhow::Result<f32>;
    /// Single-query FX param read with an already-known effect index
    /// (xair: skips the per-param type re-query; default: ignores the hint
    /// and pays the two-query cost).
    async fn get_fx_param_with_type(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        let _ = effect;
        self.get_fx_param(slot, param).await
    }
    /// Live solo bank in one query (xair override; default loops
    /// `get_solo`). `channels` entries, index `i` = strip `i` soloed;
    /// unreadable strips read back unsoloed, never fail the snapshot.
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        let mut out = Vec::with_capacity(channels);
        for ch in 0..channels as u16 {
            out.push(self.get_solo(StripId(ch)).await.unwrap_or(false));
        }
        Ok(out)
    }

    /// Sparse solo snapshot, preserving the legacy bank for other drivers.
    async fn solo_states(&self, channels: usize) -> anyhow::Result<Vec<(StripId, bool)>> {
        Ok(self
            .solo_bank(channels)
            .await?
            .into_iter()
            .enumerate()
            .map(|(i, value)| (StripId(i as u16), value))
            .collect())
    }

    // ---- engine extensions (defaults: honestly unsupported) ----

    /// FX rack flavor behind the `FxSetType`/`FxParam`/recall write paths.
    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::None
    }
    /// FX slot count behind `caps.fx` and slot range checks.
    fn fx_slot_count(&self) -> usize {
        0
    }
    /// Explicit slot-to-return associations. Other return strips, such as
    /// stereo aux inputs, cannot be inferred from the strip kind alone.
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        BTreeMap::new()
    }
    /// Explicit association for supplemental controls on a numbered rack.
    fn fx_control_target(&self, _slot: u8) -> Option<String> {
        None
    }
    /// A provider can publish an atomic algorithm, parameter and edit-token
    /// snapshot. Legacy racks continue to use the normal FX cache.
    fn guarded_fx_parameters(&self) -> bool {
        false
    }
    /// Retire rack observations after a connection interruption, even if
    /// the same transport and engine epoch are still in use.
    fn expire_fx_guards(&self) {}
    /// The provider can use this poll to rebuild an incomplete slot.
    /// False keeps the ordinary per-parameter refresh path.
    async fn repair_fx_slot(&self, _slot: u8) -> bool { false }
    fn fx_edit_view(&self, _slot: u8, _epoch: u64) -> Option<openfader_core::fx::edit::View> {
        None
    }
    fn fx_edit_members(&self, _slot: u8) -> Option<Vec<String>> {
        None
    }
    async fn fx_edit(
        &self,
        _edit: &openfader_core::fx::edit::Edit,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        anyhow::bail!("Guarded FX parameters unavailable.")
    }
    /// Preset writes need a dispatch-only stop check, separate from the
    /// access and connection checks that must also hold during readback.
    async fn fx_preset_write(
        &self,
        _edit: &openfader_core::fx::edit::Edit,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        _before_send: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        anyhow::bail!("Guarded FX preset writes unavailable.")
    }
    async fn fx_replace(
        &self,
        _edit: &openfader_core::fx::edit::Replace,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<u64> {
        anyhow::bail!("Guarded FX replacement unavailable.")
    }
    /// Whether numbered snapshots can read and restore a slot insert switch.
    fn fx_insert_supported(&self) -> bool {
        false
    }
    async fn get_fx_insert(&self, _slot: u8) -> anyhow::Result<bool> {
        anyhow::bail!("{}: FX insert unavailable", self.name())
    }
    async fn set_fx_insert(&self, _slot: u8, _enabled: bool) -> anyhow::Result<()> {
        anyhow::bail!("{}: FX insert unavailable", self.name())
    }
    /// Design-rack snapshot behind the FX cache (empty unless Design).
    fn fx_snapshot(&self) -> Vec<FxSlotView> {
        Vec::new()
    }
    /// Design-rack type label (Design only).
    fn fx_get_type(&self, slot: u8) -> anyhow::Result<String> {
        let _ = slot;
        anyhow::bail!("{}: fx type select not supported", self.name())
    }
    /// Design-rack type select (Design only).
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let _ = (slot, fx_type);
        anyhow::bail!("{}: fx type select not supported", self.name())
    }
    /// Design-rack on flag (Design only).
    fn fx_set_on(&self, slot: u8, on: bool) -> anyhow::Result<()> {
        let _ = (slot, on);
        anyhow::bail!("{}: fx on/off not supported", self.name())
    }
    /// Design-rack bypass flag (Design only).
    fn fx_set_bypass(&self, slot: u8, bypass: bool) -> anyhow::Result<()> {
        let _ = (slot, bypass);
        anyhow::bail!("{}: fx bypass not supported", self.name())
    }
    /// Design-rack param read by string id (Design only).
    fn fx_get_param_by_id(&self, slot: u8, id: &str) -> anyhow::Result<f32> {
        let _ = (slot, id);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Design-rack param write by string id (Design only).
    fn fx_set_param_by_id(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let _ = (slot, id, value);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Loaded desk-native effect-type index for one FX slot (Numbered
    /// racks query the desk; Design racks resolve their in-memory type).
    /// `None` = unknown/unreadable (placeholder rows stay honest).
    async fn fx_type_index(&self, _slot: u8) -> Option<u8> {
        None
    }
    /// `FxParam` write by string id: Design writes the design id,
    /// Numbered parses `parNN`, the rest honestly bail.
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        let _ = (slot, id, value);
        anyhow::bail!("{}: fx params not supported", self.name())
    }
    /// Apply one scene FX row (Design mirrors the rack, Numbered writes
    /// the numbered params, the rest honestly bail).
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        on: bool,
        bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        let _ = (slot, fx_type, on, bypass, params);
        anyhow::bail!("{}: fx recall not supported", self.name())
    }
    /// Apply one offline `fx/...` change (per-driver legacy messages).
    async fn fx_push(
        &self,
        strip: u8,
        param: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let _ = (strip, param, value);
        anyhow::bail!("{}: fx push not supported", self.name())
    }
    /// Patch one input strip (returns the desk label); routing-capable
    /// drivers only.
    fn patch_set(&self, strip: StripId, group: &str, index: u8) -> anyhow::Result<String> {
        let _ = (strip, group, index);
        anyhow::bail!("{}: routing patch not supported", self.name())
    }
    /// Clear one input strip's patch; routing-capable drivers only.
    fn patch_clear(&self, strip: StripId) -> anyhow::Result<()> {
        let _ = strip;
        anyhow::bail!("{}: routing patch not supported", self.name())
    }
    /// Routing groups behind `caps.routing` (empty = no routing plane).
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        Vec::new()
    }
    /// Preserve provider-defined legacy target aliases at the write guard.
    fn canonical_routing_target<'a>(&self, target: &'a str) -> &'a str {
        target
    }
    fn routing_control(&self, _target: &str) -> &str {
        "source"
    }
    fn output_route(&self, _id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        anyhow::bail!("Output routing unsupported")
    }
    async fn set_output_route(
        &self,
        _id: &str,
        _source: &str,
        _expected: &openfader_core::routing::RouteState,
        _context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("Output routing unsupported")
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        routing::input_planes(self)
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        if self.routing_groups().is_empty() {
            Vec::new()
        } else {
            vec![RoutingTarget {
                key: "",
                label: "Input",
                clearable: true,
            }]
        }
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        match self.get_param(strip, "source").await? {
            ParamValue::Text(label) => Ok(label),
            _ => anyhow::bail!("routing source is not a label"),
        }
    }
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        Ok(None)
    }

    /// Build a fresh provider-owned soundcheck profile, or None when unsupported.
    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        Ok(None)
    }

    /// A provider may pin the confirmed input state after switching routes,
    /// then revalidate it without network traffic while output is active.
    async fn check_soundcheck_playback(
        &self,
        _driver_state: &mut serde_json::Value,
        _fresh: bool,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// Read a provider-owned soundcheck route using its opaque guard state.
    async fn soundcheck_route_read(
        &self,
        _key: &str,
        _driver_state: &serde_json::Value,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<i32> {
        anyhow::bail!("soundcheck routing unsupported")
    }

    /// Compare and write a route, returning the updated opaque guard state.
    async fn soundcheck_route_write(
        &self,
        _key: &str,
        _driver_state: &serde_json::Value,
        _expected: i32,
        _desired: i32,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("soundcheck routing unsupported")
    }

    /// Fresh provider-owned soundcheck preflight, or None when unsupported.
    async fn soundcheck_readback(&self) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(None)
    }
    /// Whether input patch writes require a current opaque route guard.
    fn input_patch_requires_guard(&self) -> bool {
        false
    }
    /// Validate a displayed row against its captured provider route state.
    fn input_route_guard_matches(
        &self,
        _target: &str,
        _group: &str,
        _index: u8,
        _guard: &serde_json::Value,
    ) -> bool {
        true
    }
    /// Parse provider-owned scene input routes; unsupported drivers return none.
    fn scene_input_routes(
        &self,
        _routing: &[crate::engine::StoredRoute],
        _strips: &[crate::engine::StoredStrip],
        _topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<std::collections::BTreeMap<u16, Vec<SceneRouteChange>>>> {
        Ok(None)
    }
    fn scene_input_route_target(&self, _target: &str) -> bool {
        false
    }
    /// Providers with coupled selectors can restore them as one ordered
    /// plan. Other rows retain the ordinary guarded patch path.
    async fn restore_coupled_inputs(
        &self,
        _routes: &std::collections::BTreeMap<u16, Vec<SceneRouteChange>>,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<u16>> {
        Ok(Vec::new())
    }
    /// Legacy typed selector adapter, available only for providers implementing it.
    fn selector_change(
        &self,
        _expected: crate::engine::selector_session::InputRouteSelectors,
        _desired: crate::engine::selector_session::InputRouteSelectors,
    ) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        anyhow::bail!("input selector unsupported")
    }
    fn selector_pair_valid(&self, _left: u16) -> bool {
        false
    }
    /// Optional provider-owned opaque input-route state for guarded commands.
    async fn input_route_guard(
        &self,
        _strip: StripId,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(None)
    }
    async fn input_routes_bulk(
        &self,
    ) -> Option<std::collections::HashMap<(u16, String), (String, serde_json::Value)>> {
        None
    }
    async fn patch_target_guarded(
        &self,
        strip: StripId,
        target: &str,
        source: Option<(&str, u8)>,
        _guard: Option<&serde_json::Value>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<RoutingPatch> {
        check(&[strip])?;
        match source {
            Some((group, index)) => self.patch_target_set(strip, target, group, index).await,
            None => self.patch_target_clear(strip, target).await,
        }
    }
    async fn patch_target_set(
        &self,
        strip: StripId,
        target: &str,
        group: &str,
        index: u8,
    ) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        self.patch_set(strip, group, index)
            .map(|label| RoutingPatch { label, param: None })
    }
    async fn patch_target_clear(
        &self,
        strip: StripId,
        target: &str,
    ) -> anyhow::Result<RoutingPatch> {
        anyhow::ensure!(target.is_empty(), "unknown routing target {target:?}");
        self.patch_clear(strip).map(|()| RoutingPatch {
            label: "-".to_string(),
            param: None,
        })
    }
    /// Param changes that also invalidate the routing frame.
    fn routing_param_ids(&self) -> &'static [&'static str] {
        &[]
    }
    /// Per-strip meter taps behind the `taps` frames (`None` = synthesize
    /// from `poll_meters`, like hardware does).
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        None
    }
    /// Serves gate/comp GR over the `gate_gr`/`comp_gr` param path.
    fn output_meter_targets(&self) -> Vec<String>;
    fn poll_output_meters(&self) -> Option<openfader_core::OutputMeterSnapshot>;
    fn poll_dynamics_meters(&self) -> Option<Vec<openfader_core::DynamicsMeterFrame>>;
    fn dynamics_meter_channels(&self) -> Option<Vec<u16>>;
    fn connected_inputs(&self) -> Option<usize>;
    fn dyn_gr(&self) -> bool {
        false
    }
    /// Edits survive reconnect in the same in-process editor. This is
    /// permission to verify an existing local value, never to send a write.
    fn retains_offline_edits(&self) -> bool {
        false
    }
    /// Hardware desk (linked-desk verify, latency probe, meter kick).
    /// The sim model is not hardware.
    fn is_hardware(&self) -> bool {
        false
    }
    /// Needs an explicit `subscribe_meters` kick after connect (the meter
    /// blob cache stays silent without it).
    fn wants_meter_subscribe(&self) -> bool {
        false
    }
    /// Probe-table driver for manual add-by-IP (`None` = no probe table,
    /// an honest error).
    fn probe_table(&self) -> Option<&'static str> {
        None
    }
    /// Whether a discovered device row belongs to this driver (id prefix
    /// plus model substrings; the registry checks drivers in order and the
    /// sim fallback never claims).
    fn claims_device(&self, id: &str, _model: &str) -> bool {
        id.starts_with(&format!("{}-", self.name()))
    }
    /// (mute-group assign, subgroup assign) support behind `caps.groups`.
    fn group_assign_caps(&self) -> (bool, bool) {
        (false, false)
    }
    fn group_mute_policy(&self) -> GroupMutePolicy {
        GroupMutePolicy::default()
    }
    /// A provider can opt into atomic whole-mask local snapshot handling.
    fn mute_group_snapshot_supported(&self) -> bool {
        false
    }
    fn mute_group_snapshot_applies(&self, _kind: StripKind) -> bool {
        false
    }
    async fn snapshot_mute_group_mask(&self, _strip: StripId) -> anyhow::Result<u32> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    async fn restore_mute_group_mask(
        &self,
        _strip: StripId,
        _mask: u32,
        _check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    async fn restore_mute_group_master(
        &self,
        _group: u8,
        _muted: bool,
        _check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("{}: mute-group snapshot unsupported", self.name())
    }
    /// Bulk subgroup-assign snapshot: ((strip, group), member) pairs, or
    /// `None` when the driver has no bulk source (the engine falls back to
    /// per-strip `get_subgroup_assign` reads). In-memory drivers serve this
    /// from one lock acquisition instead of ~strips × groups awaits.
    fn sub_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        None
    }
    /// Bulk mute-group-assign snapshot, mirroring
    /// [`sub_assign_bulk`](DynDriver::sub_assign_bulk).
    fn mg_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        None
    }
    /// Bulk solo snapshot: strip -> soloed, or `None` for the per-strip
    /// `get_solo` fallback. Memory-solo drivers serve this from one lock.
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> {
        None
    }
    /// Bulk `source`-param snapshot: strip -> raw text value, or `None`
    /// for the per-strip `get_param` fallback. The engine still applies
    /// the `parse_source` filter, so unpatched strips stay silent.
    fn source_bulk(&self) -> Option<std::collections::HashMap<u16, String>> {
        None
    }
    /// Solos live in the desk: the snapshot re-reads the live solo bank
    /// (cached alongside). Drivers with memory solos serve them from the
    /// membership scan instead.
    fn live_solo_bank(&self) -> bool {
        false
    }
    /// Advertised clear-solo coverage; unknown providers withhold the action.
    fn clear_solo_scope(&self) -> Option<&'static str> {
        None
    }
    /// Desk fire-and-forget clear-solo.
    async fn clear_solo(&self) -> anyhow::Result<()> {
        anyhow::bail!("{}: clear solo not supported", self.name())
    }
    // ---- provider tuning (defaults keep session logic brand-free) ----
    /// Whether this provider's `get_param` reads back genuine desk state
    /// after a write (R2 preset-truth contract).
    ///
    /// `true` (default): the read path is independent of the write path
    /// (live OSC query on X-Air, in-memory model on sim), so a post-write
    /// re-read that agrees with the write is desk evidence and the engine
    /// may cache/broadcast it as `verified`.
    ///
    /// `false`: `get_param` serves the same push cache the writes populate
    /// (DL32S: the desk never echoes own writes and there is no per-param
    /// query, only pushes). Any post-write "agreement" would be our own
    /// optimism, not the desk, so the engine must NOT treat it as
    /// confirmation: `refresh_param` short-circuits to `None` and the write
    /// echo goes out as `accepted` (write ACK, no value proof). Standard
    /// providers keep the default; only push-cache-only drivers override.
    fn readback_confirms_writes(&self) -> bool {
        true
    }
    /// Desk-proven mute-group master for verification paths (`read_param`
    /// `_mute_group`, poll/refresh): withholds own-write-pending values.
    /// Default forwards to the display getter (providers with genuine
    /// readback); push-cache-only drivers override to their verified read.
    /// Display/snapshot/health paths keep using [`get_mute_group`](Self::get_mute_group)
    /// (continuity, no proof claimed).
    async fn get_mute_group_verified(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group(group).await
    }
    /// Desk-proven mute-group assign for verification paths (`read_param`
    /// `_mgN`): withholds own-write-pending words. Same default/override
    /// contract as [`get_mute_group_verified`](Self::get_mute_group_verified).
    async fn get_mute_group_assign_verified(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_assign(ch, group).await
    }
    /// Display name for a discovered device.
    fn display_name(&self, model: &str) -> String {
        format!("{} {model}", self.name())
    }
    /// The link needs an explicit hydration pass after connect.
    fn needs_hydration(&self) -> bool {
        false
    }
    /// Explicit demo visualization, never a provider's audio-frequency feed.
    fn demo_spectrum(&self, _ch: usize) -> Option<Vec<f32>> {
        None
    }
    /// Strip count behind GR broadcast.
    fn gr_channel_count(&self) -> usize {
        self.strip_count()
    }
    /// Max concurrent poller queries for one tick.
    fn poll_inflight(&self) -> usize {
        // Rig-measured 2026-10-19 (XR18, routed LAN): 48 sequential
        // queries in 29 ms (~1600 q/s burst), so 4 sequential reads per
        // 50 ms tick (80 q/s average) runs with ~20x headroom; the
        // adaptive EMA still halves the batch while the desk is
        // saturated, so slow venue wifi backs off on its own.
        4
    }
    /// Focus-lane take cap for one tick (slow links take fewer).
    fn poll_focus_limit(&self, inflight: usize) -> usize {
        inflight
    }
    /// Visible-lane take for the remainder of one tick.
    fn poll_visible_take(&self, rest: usize) -> usize {
        rest
    }
    /// Guaranteed background share of one tick (0 = periodic only).
    fn poll_bg_share(&self, inflight: usize, tick: u64, remaining: usize) -> usize {
        if tick.is_multiple_of(inflight.max(2) as u64) {
            1.min(remaining)
        } else {
            0
        }
    }
    /// The priority lane stays armed across sweeps (slow subscribed links).
    fn prio_always_armed(&self) -> bool {
        false
    }
    /// Extra per-strip ids appended to the essentials/static poll lists.
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        let _ = kind;
        &[]
    }
    /// Static poll rows outside the per-strip plane (group planes, return
    /// switches, ...). Empty when the plane serves none.
    fn static_extra_rows(&self, topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let _ = topo;
        Vec::new()
    }
    /// Strip families served by the existing input patch contracts.
    fn routing_strip_kind(&self, kind: StripKind) -> bool {
        kind == StripKind::In
    }
    /// Scope restrictions applied to this provider's param registry
    /// (`(param id, allowed strip kinds)`; empty = none).
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        Vec::new()
    }
    /// Discovered-device dial address (bare IPs may gain an explicit port
    /// when the desk answers there; other forms pass through untouched).
    fn dial_addr(&self, ip: &str) -> String {
        ip.to_string()
    }
    /// Identify the desk behind strip locks after a successful connect.
    /// Drivers that resolve aliases or sweep ports can return the actual
    /// session peer without a second network request.
    async fn lock_endpoint(&self, addr: &str) -> String {
        if self.is_hardware() {
            self.dial_addr(addr)
        } else {
            String::new()
        }
    }
    /// Desk-native FX type name for an effect index (Numbered racks).
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        let _ = type_index;
        None
    }
    /// Param count for a desk-native effect index (Numbered racks).
    fn fx_type_param_count(&self, type_index: u8) -> Option<usize> {
        let _ = type_index;
        None
    }
    /// Reverse lookup: effect name back to its desk type index (Numbered
    /// racks validate names against the desk table).
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        let _ = fx_type;
        None
    }
    /// Slot-aware reverse lookup: effect name back to its desk type index
    /// for one slot. Rack type tables can differ by slot domain, so the
    /// bare [`fx_type_index_of`](DynDriver::fx_type_index_of) answer is
    /// ambiguous there. Defaults to the slot-independent table;
    /// slot-domained racks override.
    fn fx_type_index_for_slot(&self, slot: u8, fx_type: &str) -> Option<u8> {
        let _ = slot;
        self.fx_type_index_of(fx_type)
    }
    /// Slot-aware desk-native FX type name. Rack type tables can differ by
    /// slot domain (X32 slots 1..4 vs 5..8); the bare
    /// [`fx_type_name`](DynDriver::fx_type_name) index is ambiguous there.
    /// Defaults to the slot-independent table; slot-domained racks override.
    fn fx_type_name_for_slot(&self, slot: u8, type_index: u8) -> Option<&'static str> {
        let _ = slot;
        self.fx_type_name(type_index)
    }
    /// Slot-aware param count for a desk-native effect index. Defaults to
    /// the slot-independent table; slot-domained racks override.
    fn fx_type_param_count_for_slot(&self, slot: u8, type_index: u8) -> Option<usize> {
        let _ = slot;
        self.fx_type_param_count(type_index)
    }
    /// Desk-native FX type catalogue behind `caps.fx` (Numbered racks).
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        Vec::new()
    }
}

/// Implement [`DynDriver`] for one concrete driver: forward the whole
/// [`MixerDriver`] surface (fully-qualified calls dodge inherent-method
/// shadowing, some drivers expose native same-named methods with
/// different signatures) plus the driver-specific `$ext` items. Emitted as
/// a single `#[async_trait]` impl so the attribute sees every `async fn`.
macro_rules! impl_dyn_driver {
    ($t:ty { $($ext:item)* }) => {
        impl_dyn_driver!(@forward $t { $($ext)* } sync {
            name() -> &'static str;
            channel_count() -> usize;
            strip_count() -> usize;
            topology() -> Vec<StripFamily>;
            stereo_pairs() -> Vec<[u16; 2]>;
            send_level_position(db: f32) -> anyhow::Result<f32>;
            lan_capabilities() -> Option<openfader_core::lan::LanCapabilities>;
            capabilities() -> &'static [&'static str];
            param_defs() -> &'static [ParamDef];
            param_range_overrides() -> &'static [(&'static str, f32, f32)];
            legacy_native_processor_required(field: &str, value: &ParamValue) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorDomain>>;
            validate_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot) -> anyhow::Result<()>;
            param_kind_ranges() -> &'static [openfader_core::params::ParamKindRange];
            param_presentations() -> &'static [openfader_core::params::ParamPresentation];
            param_label_overrides() -> Vec<(&'static str, String)>;
            param_swatches(param: &str) -> &'static [openfader_core::params::ParamSwatch];
            param_symbols(param: &str) -> &'static [openfader_core::params::ParamSymbol];
            param_text_rules(param: &str) -> Option<openfader_core::params::ParamTextRules>;
            param_numeric_display(param: &str) -> Option<(f32, f32, &'static str)>;
            output_meter_targets() -> Vec<String>;
            poll_output_meters() -> Option<openfader_core::OutputMeterSnapshot>;
            poll_dynamics_meters() -> Option<Vec<openfader_core::DynamicsMeterFrame>>;
            dynamics_meter_channels() -> Option<Vec<u16>>;
            connected_inputs() -> Option<usize>;
            poll_spectrum() -> Vec<openfader_core::AudioSpectrum>;
            meter_taps() -> &'static [&'static str];
            native_library() -> Option<serde_json::Value>;
            console_controls_capability() -> openfader_core::console_controls::ConsoleControlsCapability;
            native_snapshots() -> Option<openfader_core::NativeSnapshots>;
            factory_processor_presets() -> Vec<serde_json::Value>;
            input_processor_guard() -> bool;
            channel_processing_guard() -> bool;
            output_relationships() -> Vec<openfader_core::output_relationships::OutputRelationship>;
            destination_controls() -> Vec<openfader_core::destinations::DestinationControl>;
            fx_reset_targets() -> Vec<String>;
            factory_fx_presets() -> Vec<openfader_core::fx::FxFactoryPreset>;
            bus_count() -> u8;
            subgroup_count() -> u8;
            mute_group_count() -> u8;
            file_transfer() -> bool;
            subscribe_updates() -> Option<tokio::sync::broadcast::Receiver<ParamUpdate>>;
            poll_meters() -> MeterFrame;
            telemetry_timestamps() -> Option<(Option<std::time::Instant>, Option<std::time::Instant>)>;
        } async {
            control_members(strip: StripId, param: &str) -> anyhow::Result<Vec<StripId>>;
            set_stereo_link(source: StripId, linked: bool) -> anyhow::Result<Vec<(StripId, String, ParamValue)>>;
            capture_native_processors(check: openfader_core::native_library::Check<'_>) -> anyhow::Result<Option<openfader_core::native_processor::NativeProcessorSnapshot>>;
            revalidate_captured_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            preflight_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            recall_native_processors(snapshot: &openfader_core::native_processor::NativeProcessorSnapshot, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<()>;
            set_spectrum_target(owner: &str, strip: Option<StripId>) -> anyhow::Result<()>;
            snapshot_history(cursor: Option<&openfader_core::snapshot_history::SnapshotCursor>) -> openfader_core::snapshot_history::SnapshotHistoryBatch;
            subscribe_snapshot_history() -> Option<tokio::sync::watch::Receiver<u64>>;
            console_controls_node(path: &str) -> anyhow::Result<openfader_core::console_controls::ConsoleControlNode>;
            console_control_write(request: &openfader_core::console_controls::ConsoleControlWrite, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<openfader_core::console_controls::ConsoleControlResult>;
            mixer_name(action: &openfader_core::mixer_name::Action, authorize: &(dyn Fn() -> bool + Send + Sync)) -> openfader_core::mixer_name::Receipt;
            read_lan() -> anyhow::Result<openfader_core::lan::LanSnapshot>;
            write_lan(expected: openfader_core::lan::LanSnapshot, desired: openfader_core::lan::LanConfiguration, authorize: &(dyn Fn() -> bool + Send + Sync), apply_requested: bool) -> Result<openfader_core::lan::LanWriteResult, openfader_core::lan::LanWriteError>;
            native_library_action(action: &serde_json::Value, expected: &serde_json::Value, check: openfader_core::native_library::Check<'_>) -> anyhow::Result<serde_json::Value>;
            input_processor(strip: StripId, processor: &str, write: Option<(&str, ParamValue)>, expected: Option<&serde_json::Value>, check: openfader_core::input_processors::RecallCheck<'_>) -> anyhow::Result<serde_json::Value>;
            set_output_link_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_output_master_guarded(target: &str, control: &str, value: f32, relationship: Option<&openfader_core::output_relationships::OutputRelationship>, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<bool>;
            set_destination_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl]) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
            reset_fx_guarded(target: &str, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()>;
            apply_fx_preset_guarded(target: &str, values: &openfader_core::fx::FxPresetValues, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()>;
            set_fx_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_routing_control_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            read_link_settings() -> anyhow::Result<Option<openfader_core::link_settings::StereoLinkSettings>>;
            read_automix_settings() -> anyhow::Result<Option<[bool; 4]>>;
            read_output_geq(target: &str) -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            read_output_taps() -> anyhow::Result<Option<Vec<openfader_core::routing::OutputTapState>>>;
            read_rta_settings() -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            read_monitor_settings() -> anyhow::Result<Option<Vec<openfader_core::destinations::DestinationControl>>>;
            set_output_tap_guarded(desired: &openfader_core::routing::OutputTapState, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_output_processor_guarded(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<Option<openfader_core::destinations::DestinationControl>>;
            set_target_solo(target: &str, control: &str, value: f32, expected: f32, snapshot: &[openfader_core::destinations::DestinationControl], context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<openfader_core::destinations::DestinationControl>;
            set_destination_control(target: &str, control: &str, value: f32, expected: f32) -> anyhow::Result<()>;
            disconnect() -> anyhow::Result<()>;
            refresh_streams() -> anyhow::Result<()>;
            connect(addr: &str) -> anyhow::Result<()>;
            set_fader(strip: StripId, value: f32) -> anyhow::Result<()>;
            get_fader(strip: StripId) -> anyhow::Result<f32>;
            set_mute(strip: StripId, muted: bool) -> anyhow::Result<()>;
            get_mute(strip: StripId) -> anyhow::Result<bool>;
            set_name(strip: StripId, name: &str) -> anyhow::Result<()>;
            get_name(strip: StripId) -> anyhow::Result<String>;
            set_bus_fader(bus: u8, value: f32) -> anyhow::Result<()>;
            get_bus_fader(bus: u8) -> anyhow::Result<f32>;
            set_bus_mute(bus: u8, muted: bool) -> anyhow::Result<()>;
            get_bus_mute(bus: u8) -> anyhow::Result<bool>;
            set_subgroup_fader(group: u8, value: f32) -> anyhow::Result<()>;
            get_subgroup_fader(group: u8) -> anyhow::Result<f32>;
            set_subgroup_mute(group: u8, muted: bool) -> anyhow::Result<()>;
            get_subgroup_mute(group: u8) -> anyhow::Result<bool>;
            set_subgroup_assign(ch: StripId, group: u8, member: bool) -> anyhow::Result<()>;
            get_subgroup_assign(ch: StripId, group: u8) -> anyhow::Result<bool>;
            set_mute_group(group: u8, muted: bool) -> anyhow::Result<()>;
            get_mute_group_name(group: u8) -> anyhow::Result<String>;
            get_mute_group(group: u8) -> anyhow::Result<bool>;
            set_mute_group_assign(ch: StripId, group: u8, member: bool) -> anyhow::Result<()>;
            get_mute_group_assign(ch: StripId, group: u8) -> anyhow::Result<bool>;
            download_file(filename: &str) -> anyhow::Result<Vec<u8>>;
            upload_file(filename: &str, data: &[u8], file_type: u32) -> anyhow::Result<()>;
            set_main_fader(value: f32) -> anyhow::Result<()>;
            get_main_fader() -> anyhow::Result<f32>;
            set_main_mute(muted: bool) -> anyhow::Result<()>;
            get_main_mute() -> anyhow::Result<bool>;
            set_solo(strip: StripId, soloed: bool) -> anyhow::Result<()>;
            get_solo(strip: StripId) -> anyhow::Result<bool>;
            get_param(strip: StripId, param: &str) -> anyhow::Result<ParamValue>;
            snapshot() -> anyhow::Result<MixerSnapshot>;
            recall(snapshot: &MixerSnapshot) -> anyhow::Result<()>;
            query_info() -> anyhow::Result<MixerInfo>;
            subscribe_meters() -> anyhow::Result<tokio::sync::broadcast::Receiver<MeterFrame>>;
            get_fx_param(slot: u8, param: u8) -> anyhow::Result<f32>;
        });
    };
    (@forward $t:ty { $($ext:item)* }
        sync { $($f:ident($($a:ident: $at:ty),*) -> $r:ty;)* }
        async { $($af:ident($($aa:ident: $aat:ty),*) -> $ar:ty;)* }) => {
        #[async_trait::async_trait]
        impl DynDriver for $t {
            $(fn $f(&self $(, $a: $at)*) -> $r {
                MixerDriver::$f(self $(, $a)*)
            })*
            $(async fn $af(&self $(, $aa: $aat)*) -> $ar {
                MixerDriver::$af(self $(, $aa)*).await
            })*
            async fn set_param(&self, strip: StripId, param: &str, value: ParamValue) -> anyhow::Result<()> {
                anyhow::ensure!(
                    param != "link" || !DynDriver::guarded_link_writes(self),
                    "Review the stereo pair before changing its link"
                );
                MixerDriver::set_param(self, strip, param, value).await
            }
            $($ext)*
        }
    };
}

fn soundcheck_key(key: &str, count: u16) -> anyhow::Result<(u16, usize)> {
    let parts: Vec<_> = key.split('/').collect();
    anyhow::ensure!(
        parts.len() == 3 && parts[0] == "input",
        "invalid routing key"
    );
    let channel: u16 = parts[1].parse()?;
    anyhow::ensure!(channel < count, "invalid input channel");
    let index = match parts[2] {
        "analog" => 0,
        "usb" => 1,
        "bank" => 2,
        _ => anyhow::bail!("invalid selector"),
    };
    Ok((channel, index))
}
fn soundcheck_guard(
    state: &serde_json::Value,
    channel: u16,
    route: [i32; 3],
) -> anyhow::Result<()> {
    if !state.is_null() {
        let expected = &state["expected"][channel.to_string()];
        anyhow::ensure!(
            *expected == route_json(route),
            "routing conflict: input/{channel}"
        );
    }
    Ok(())
}
fn soundcheck_update(
    state: &serde_json::Value,
    channel: u16,
    route: [i32; 3],
) -> serde_json::Value {
    let mut updated = state.clone();
    if !updated.is_null() {
        updated["expected"][channel.to_string()] = route_json(route);
    }
    updated
}

impl_dyn_driver!(openfader_sim::SimDriver {
    fn retains_offline_edits(&self) -> bool { true }
    async fn reported_sample_rate(&self) -> Option<u32> { Some(crate::engine::DESK_SAMPLE_RATE) }
    fn selector_change(&self, expected: crate::engine::selector_session::InputRouteSelectors, desired: crate::engine::selector_session::InputRouteSelectors) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        crate::engine::providers::xair_routes::selector_change(expected, desired)
    }
    fn selector_pair_valid(&self, left: u16) -> bool { left < 16 && left.is_multiple_of(2) }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        let (channel, index) = soundcheck_key(key, 32)?;
        check(&[StripId(channel)])?;
        let route = self.selector_read(channel)?;
        check(&[StripId(channel)])?;
        soundcheck_guard(state, channel, route)?;
        Ok(route[index])
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        let (channel, index) = soundcheck_key(key, 32)?;
        check(&[StripId(channel)])?;
        let route = self.selector_read(channel)?;
        soundcheck_guard(state, channel, route)?;
        anyhow::ensure!(route[index] == expected, "routing conflict");
        let mut next = route; next[index] = desired;
        self.selector_write(channel, route, next, check)?;
        check(&[StripId(channel)])?;
        anyhow::ensure!(self.selector_read(channel)? == next, "selector readback mismatch");
        check(&[StripId(channel)])?;
        Ok(soundcheck_update(state, channel, next))
    }

    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let profile = self.soundcheck_profile().await?.ok_or_else(|| anyhow::anyhow!("simulation profile unavailable"))?;
        let mut names = vec![String::new(); usize::from(profile.capture_channels)];
        for strip in MixerDriver::snapshot(self).await?.strips {
            if strip.id.0 < profile.capture_channels {
                let [analog, _, bank] = self.selector_read(strip.id.0)?;
                if bank == 0 {
                    if let Some(name) = names.get_mut(analog as usize) { *name = strip.name; }
                }
            }
        }
        Ok(Some(RecorderDescriptor {
            // Explicit simulation-only interface labels, including the existing
            // generic multichannel backend fixture; never a hardware fallback.
            interface_names: vec!["OpenFader simulation fixture".into(), "generic".into()],
            capture_asio_driver: None,
            capture_channels: profile.capture_channels,
            output_channels: profile.output_channels,
            capture_sources: profile.capture_sources.clone(),
            channel_names: names,
            capture_strip_ids: Vec::new(),
            input_channel_names: BTreeMap::new(),
        }))
    }

    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let count = openfader_sim::SIM_TOPOLOGY.iter().find(|f| f.kind == StripKind::In)
            .ok_or_else(|| anyhow::anyhow!("missing simulator input topology"))?.count;
        let count = u16::try_from(count)?;
        let mut mask = vec![false; usize::from(count)];
        let mut changes = Vec::new();
        let mut keys = Vec::new();
        let mut expected = serde_json::Map::new();
        for channel in 0..count {
            let [analog, usb, bank] = self.selector_read(channel)?;
            if bank == 0 && (0..i32::from(count)).contains(&analog) {
                mask[analog as usize] = true;
                changes.push((format!("input/{channel}/usb"), analog));
                changes.push((format!("input/{channel}/bank"), 1));
                keys.extend(["analog", "usb", "bank"].map(|key| format!("input/{channel}/{key}")));
                expected.insert(channel.to_string(), route_json([analog, usb, bank]));
            }
        }
        let output_mapping = mask.iter().enumerate().map(|(lane, enabled)| enabled.then_some(lane)).collect();
        let profile = SoundcheckProfile { capture_channels: count, capture_sources: (0..count).map(|lane| format!("sim:physical/{lane}:raw")).collect(), output_mapping, output_channels: count, output_mask: mask, route_changes: changes, snapshot_keys: keys, driver_state: serde_json::json!({"expected": expected, "links": []}) };
        profile.validate()?;
        Ok(Some(profile))
    }

    async fn input_route_guard(&self, strip: StripId) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(Some(route_json(self.selector_read(strip.0)?)))
    }
    async fn patch_target_guarded(&self, strip: StripId, target: &str, source: Option<(&str, u8)>, guard: Option<&serde_json::Value>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<RoutingPatch> {
        let guard = guard.ok_or_else(|| anyhow::anyhow!("missing route guard"))?;
        let field = |name| -> anyhow::Result<i32> { Ok(i32::try_from(guard[name].as_i64().ok_or_else(|| anyhow::anyhow!("invalid route guard"))?)?) };
        let expected = [field("analog")?, field("usb")?, field("bank")?];
        let mut desired = expected;
        let (index, value) = match (target, source) {
            ("analog", None) => (0, 18),
            ("analog", Some(("Mic", n @ 1..=16))) => (0, i32::from(n) - 1),
            ("analog", Some(("Aux", n @ 1..=2))) => (0, i32::from(n) + 15),
            ("usb", Some(("USB", n @ 1..=18))) => (1, i32::from(n) - 1),
            ("bank", Some(("Bank", n @ 1..=2))) => (2, i32::from(n) - 1),
            _ => anyhow::bail!("invalid selector"),
        };
        desired[index] = value;
        self.selector_write(strip.0, expected, desired, check)?;
        Ok(RoutingPatch { label: value.to_string(), param: None })
    }

    fn clear_solo_scope(&self) -> Option<&'static str> { Some("advertised") }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { openfader_sim::strip_schema::scopes() }
    fn routing_strip_kind(&self, kind: StripKind) -> bool { kind == StripKind::In || kind == openfader_sim::strip_schema::RETURN_KIND }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let mut planes = routing::input_planes(self);
        planes.extend(routing::output_planes(openfader_sim::output_routing::planes()));
        planes
    }
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context)
    }

    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        if openfader_sim::strip_schema::bus_send(param) || param.starts_with("aux") {
            return Some("sends_bus");
        }
        if param.starts_with("fx") { return Some("sends_fx"); }
        None
    }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        match slot {
            11 | 12 => send_destinations::legacy_send_destination(slot - 4, 8, 0),
            _ => send_destinations::legacy_send_destination(slot, 6, 4),
        }
    }
    fn send_access_master(&self, dest: &SendDestination) -> Option<String> {
        dest.key.strip_prefix("fx/").map(|index| format!("fxsnd/{index}"))
    }


    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::Design
    }
    fn fx_slot_count(&self) -> usize {
        openfader_sim::SIM_FX_SLOTS
    }
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        let levels = MixerDriver::poll_meters(self).levels;
        let topology = MixerDriver::topology(self);
        (1..=openfader_sim::SIM_FX_SLOTS as u8)
            .filter_map(|slot| {
                // The design rack shares one bank of simulated returns.
                let pair = (usize::from(slot) - 1) % openfader_sim::SIM_RETS + 1;
                let key = openfader_core::strip_key("fxret", pair as u16);
                let index = openfader_core::strip_index_for_key(&topology, &key)?;
                let label = format!("Ret {}/{}", 2 * pair - 1, 2 * pair);
                let level = levels.get(index).copied();
                Some((slot, FxReturnMeter { key, label, level }))
            })
            .collect()
    }
    fn fx_snapshot(&self) -> Vec<FxSlotView> {
        self.fx_slots()
            .into_iter()
            .map(|s| FxSlotView {
                fx_type: s.fx_type,
                on: s.on,
                bypass: s.bypass,
                params: s.params,
            })
            .collect()
    }
    fn fx_get_type(&self, slot: u8) -> anyhow::Result<String> {
        self.get_fx_type(slot)
    }
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        self.set_fx_type(slot, fx_type)
    }
    fn fx_set_on(&self, slot: u8, on: bool) -> anyhow::Result<()> {
        self.set_fx_on(slot, on)
    }
    fn fx_set_bypass(&self, slot: u8, bypass: bool) -> anyhow::Result<()> {
        self.set_fx_bypass(slot, bypass)
    }
    fn fx_get_param_by_id(&self, slot: u8, id: &str) -> anyhow::Result<f32> {
        self.get_fx_param(slot, id)
    }
    fn fx_set_param_by_id(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        self.set_fx_param(slot, id, value)
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        self.set_fx_param(slot, id, value)
    }
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        on: bool,
        bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        // Type first (resets params to defaults), then values.
        let cur = self.get_fx_type(slot).unwrap_or_default();
        if cur != fx_type {
            self.set_fx_type(slot, fx_type)?;
        }
        self.set_fx_on(slot, on)?;
        self.set_fx_bypass(slot, bypass)?;
        let mut ids: Vec<&String> = params.keys().collect();
        ids.sort();
        for id in ids {
            self.set_fx_param(slot, id, params[id])?;
        }
        Ok(())
    }
    async fn fx_push(
        &self,
        strip: u8,
        param: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        match param {
            "type" => {
                let serde_json::Value::String(t) = value else {
                    anyhow::bail!("fx type push value must be a string")
                };
                self.set_fx_type(strip, t)
            }
            "on" => {
                let serde_json::Value::Bool(b) = value else {
                    anyhow::bail!("fx on push value must be a bool")
                };
                self.set_fx_on(strip, *b)
            }
            "bypass" => {
                let serde_json::Value::Bool(b) = value else {
                    anyhow::bail!("fx bypass push value must be a bool")
                };
                self.set_fx_bypass(strip, *b)
            }
            _ => {
                let serde_json::Value::Number(n) = value else {
                    anyhow::bail!("fx push value must be a number")
                };
                self.set_fx_param(strip, param, n.as_f64().unwrap_or(0.0) as f32)
            }
        }
    }
    fn patch_set(&self, strip: StripId, group: &str, index: u8) -> anyhow::Result<String> {
        self.set_patch(strip, group, index)
    }
    fn patch_clear(&self, strip: StripId) -> anyhow::Result<()> {
        self.clear_patch(strip)
    }
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        openfader_sim::SIM_PATCH_GROUPS
            .iter()
            .map(|(key, label, count)| RoutingGroup {
                key,
                label,
                count: *count,
            })
            .collect()
    }
    fn poll_taps(&self) -> Option<Vec<TapLevels>> {
        Some(
            self.poll_taps()
                .into_iter()
                .map(|t| TapLevels {
                    input: t.input,
                    post: t.post,
                    gr_gate_db: t.gr_gate_db,
                    gr_comp_db: t.gr_comp_db,
                })
                .collect(),
        )
    }
    fn probe_table(&self) -> Option<&'static str> {
        // The sim-backed relay has no desks of its own: probe with the
        // xair table, the only broadcast table so far.
        Some("xair")
    }
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, true)
    }
    fn demo_spectrum(&self, ch: usize) -> Option<Vec<f32>> {
        Some(openfader_sim::SimDriver::demo_spectrum(self, ch))
    }
    fn gr_channel_count(&self) -> usize {
        MixerDriver::strip_count(self).min(crate::engine::GR_CHANNELS)
    }
    /// In-memory bulk snapshots behind the engine's attach fast path
    /// (one lock each instead of ~1000 serial awaits; identical content).
    fn sub_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        Some(self.bulk_sub_assign())
    }
    fn mg_assign_bulk(&self) -> Option<std::collections::HashMap<(u16, u8), bool>> {
        Some(self.bulk_mg_assign())
    }
    fn solo_bulk(&self) -> Option<std::collections::HashMap<u16, bool>> {
        Some(self.bulk_solos())
    }
    fn source_bulk(&self) -> Option<std::collections::HashMap<u16, String>> {
        Some(self.bulk_sources())
    }
});

impl_dyn_driver!(openfader_proto_xair::XAirDriver {
    async fn control_health(&self) -> anyhow::Result<()> {
        self.check_control_health().await
    }

    fn mixer_name_changes(&self) -> Option<tokio::sync::watch::Receiver<openfader_core::mixer_name::Change>> {
        Some(self.subscribe_mixer_name_changes())
    }
    fn scene_file_codec(&self) -> Option<SceneFileCodec> {
        use openfader_proto_xair::scene_file as file;
        Some(SceneFileCodec {
            format: file::FORMAT, label: file::LABEL, extensions: file::EXTENSIONS,
            max_bytes: file::MAX_FILE_BYTES, inspect: file::inspect, preview: file::preview,
            transfers: &[SceneFileTransfer {
                source_format: file::channel::FORMAT, preview: file::transfer::to_scene,
            }],
        })
    }
    fn offline_scene_codecs(&self) -> &'static [SceneFileCodec] {
        use openfader_proto_xair::scene_file::{self as file, channel};
        &[SceneFileCodec {
            format: channel::FORMAT, label: channel::LABEL, extensions: channel::EXTENSIONS,
            max_bytes: file::MAX_FILE_BYTES, inspect: channel::inspect, preview: channel::preview,
            transfers: &[SceneFileTransfer {
                source_format: file::FORMAT, preview: file::transfer::to_preset,
            }],
        }]
    }
    fn scene_file_capture_available(&self) -> bool {
        self.can_capture_scene_file()
    }
    async fn capture_scene_file(
        &self, check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<String> {
        self.capture_scene_text(check).await
    }
    fn param_grid(&self, param: &str) -> Option<(u16, bool)> {
        self.processor_grid(param)
    }
    fn fader_grid(&self) -> Option<openfader_core::FaderGrid> {
        openfader_proto_xair::XAirDriver::fader_grid(self)
    }
    fn param_detents(&self, param: &str) -> Vec<(f32, u16)> {
        self.send_detents(param)
    }
    fn swatch_inverted(&self, param: &str, value: f32) -> bool {
        self.strip_swatch_inverted(param, value)
    }
    fn param_numeric_default(&self, param: &str) -> Option<f32> {
        self.dynamics_default(param)
    }
    fn feedback_eq_available(&self) -> bool {
        MixerDriver::input_processor_guard(self)
    }
    async fn select_spectrum(
        &self,
        owner: &str,
        strip: Option<StripId>,
        action: openfader_core::rta::SpectrumAction,
        authorize: openfader_core::rta::SpectrumAuthorization,
    ) -> anyhow::Result<Option<openfader_core::rta::SpectrumSelection>> {
        Self::select_spectrum(self, owner, strip, action, authorize).await
    }
    fn feedback_spectrum_eligible(&self, frame: &openfader_core::AudioSpectrum) -> bool {
        Self::feedback_spectrum_eligible(self, frame)
    }
    fn feedback_observation(&self, writer: &str) -> Option<openfader_core::AudioSpectrum> {
        self.feedback_measurement(writer)
    }
    fn feedback_gain(
        &self, strip: StripId, bounds: [f32; 2], capture: &serde_json::Value,
    ) -> anyhow::Result<openfader_core::input_processors::FeedbackGain> {
        Self::feedback_gain(self, strip, bounds, capture)
    }
    async fn feedback_gain_checked(
        &self,
        strip: StripId,
        gain: &openfader_core::input_processors::FeedbackGain,
        restore: bool,
        expected: &serde_json::Value,
        check: openfader_core::input_processors::RecallCheck<'_>,
        dispatch: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<serde_json::Value> {
        Self::feedback_gain_checked(self, strip, gain, restore, expected, check, dispatch).await
    }
    fn param_step(&self, param: &str) -> Option<f32> {
        use openfader_proto_xair::input::{RETURN_TRIM_ID, RETURN_TRIM_STEP_DB};
        if !self.known_model() {
            return None;
        }
        match param {
            RETURN_TRIM_ID | "trim" => Some(RETURN_TRIM_STEP_DB),
            "gain" => Some(openfader_proto_xair::headamp::GAIN_STEP_DB),
            "automix_weight" => Some(openfader_proto_xair::automix::AUTOMIX_WEIGHT_STEP),
            _ => None,
        }
    }
    fn param_recall_group(&self, param: &str) -> Option<&'static str> {
        (param == openfader_proto_xair::input::RETURN_TRIM_ID).then_some("input")
    }
    fn selector_change(&self, expected: crate::engine::selector_session::InputRouteSelectors, desired: crate::engine::selector_session::InputRouteSelectors) -> anyhow::Result<(&'static str, Option<(&'static str, u8)>)> {
        crate::engine::providers::xair_routes::selector_change(expected, desired)
    }
    fn selector_pair_valid(&self, left: u16) -> bool { left < 16 && left.is_multiple_of(2) }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        if let Some(rest) = key.strip_prefix("usb_send/") {
            let (slot, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("Invalid USB capture key"))?;
            let slot: usize = slot.parse()?;
            check(&[])?;
            let value = self.soundcheck_usb_selector(slot, field).await?;
            if !state.is_null() { anyhow::ensure!(state["sends"][slot][field].as_i64() == Some(i64::from(value)), "USB capture routing changed"); }
            check(&[])?;
            return Ok(value);
        }
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field { "usb_pair" => 0, "bank" => 1, _ => anyhow::bail!("Unknown aux selector") };
            check(&[StripId(35)])?;
            let route = self.soundcheck_aux_route().await?;
            check(&[StripId(35)])?;
            if !state.is_null() { anyhow::ensure!(state["aux"] == serde_json::json!(route), "Aux routing changed"); }
            return Ok(route[index]);
        }
        if key.starts_with("return/") {
            check(&[])?;
            let value = self.soundcheck_return_read(key, state).await?;
            check(&[])?;
            return Ok(value);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(left < 16 && left.is_multiple_of(2), "invalid pair");
            let members = [StripId(left), StripId(left + 1)];
            check(&members)?;
            let linked = matches!(MixerDriver::get_param(self, members[0], "link").await?, ParamValue::Bool(true));
            check(&members)?;
            if !state.is_null() { anyhow::ensure!(state["links"][usize::from(left / 2)].as_bool() == Some(linked), "input link changed"); }
            if field == "link" { return Ok(i32::from(linked)); }
            anyhow::ensure!(field == "bank" && linked, "input pair link changed");
            let a = self.input_route(members[0]).await?; check(&members)?;
            let b = self.input_route(members[1]).await?; check(&members)?;
            soundcheck_guard(state, left, [a.analog,a.usb,a.bank])?;
            soundcheck_guard(state, left + 1, [b.analog,b.usb,b.bank])?;
            anyhow::ensure!(a.bank == b.bank, "unequal pair banks");
            return Ok(a.bank);
        }
        let (channel,index) = soundcheck_key(key, 18)?;
        check(&[StripId(channel)])?;
        let route = self.input_route(StripId(channel)).await?;
        check(&[StripId(channel)])?;
        let route = [route.analog,route.usb,route.bank];
        soundcheck_guard(state, channel, route)?;
        Ok(route[index])
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        check(&[])?;
        self.guard_soundcheck_dependencies(state).await?;
        check(&[])?;
        if let Some(field) = key.strip_prefix("aux/") {
            let index = match field { "usb_pair" => 0, "bank" => 1, _ => anyhow::bail!("Unknown aux selector") };
            check(&[StripId(35)])?;
            let route = self.soundcheck_aux_route().await?;
            anyhow::ensure!((state.is_null() || state["aux"] == serde_json::json!(route)) && route[index] == expected, "Aux routing conflict");
            let actual = self.soundcheck_aux_write(route, index, desired, check).await?;
            let mut next = state.clone();
            if !next.is_null() { next["aux"] = serde_json::json!(actual); }
            return Ok(next);
        }
        if let Some(rest) = key.strip_prefix("input_pair/") {
            let (left, field) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("invalid pair"))?;
            let left: u16 = left.parse()?;
            anyhow::ensure!(field == "bank" && left < 16 && left.is_multiple_of(2), "invalid pair");
            anyhow::ensure!(DynDriver::soundcheck_route_read(self, key, state, check).await? == expected, "routing conflict");
            let members = [StripId(left), StripId(left + 1)];
            let a = self.input_route(members[0]).await?; check(&members)?;
            let b = self.input_route(members[1]).await?; check(&members)?;
            soundcheck_guard(state, left, [a.analog,a.usb,a.bank])?;
            soundcheck_guard(state, left + 1, [b.analog,b.usb,b.bank])?;
            anyhow::ensure!(a.bank == expected && b.bank == expected, "routing conflict");
            let guarded = |ids: &[StripId]| {
                check(ids)?;
                if !state.is_null() && desired == 1 {
                    self.require_soundcheck_isolation(state)?;
                }
                Ok(())
            };
            self.set_linked_input_bank_guarded(members[0], [a,b], desired, &guarded).await?;
            check(&members)?;
            let updated = soundcheck_update(state, left, [a.analog,a.usb,desired]);
            return Ok(soundcheck_update(&updated, left + 1, [b.analog,b.usb,desired]));
        }
        let (channel,index) = soundcheck_key(key, 18)?;
        let member = StripId(channel); check(&[member])?;
        anyhow::ensure!(state.is_null() || state["live"][channel.to_string()].is_null(),
            "Reserved live USB inputs cannot be changed by playback");
        let route = self.input_route(member).await?; check(&[member])?;
        let values = [route.analog,route.usb,route.bank];
        soundcheck_guard(state, channel, values)?;
        anyhow::ensure!(values[index] == expected, "routing conflict");
        let mut next = route;
        match index { 0 => next.analog = desired, 1 => next.usb = desired, _ => next.bank = desired };
        let guarded = |ids: &[StripId]| {
            check(ids)?;
            // Closing playback must remain possible after an observed
            // reversal. Recovery uses the journal's physical values.
            if !state.is_null() && ((index == 2 && desired == 1) || (index == 1 && desired == route.analog)) {
                self.require_soundcheck_isolation(state)?;
            }
            Ok(())
        };
        self.set_input_route_guarded(member, route, next, &guarded).await?;
        check(&[member])?;
        let actual = self.input_route(member).await?; check(&[member])?;
        anyhow::ensure!(actual == next, "selector readback mismatch");
        Ok(soundcheck_update(state, channel, [next.analog,next.usb,next.bank]))
    }

    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let readback = openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?;
        let mut tracks: Vec<Vec<u16>> = vec![Vec::new(); 18];
        for (strip, route) in readback["inputs"].as_array().unwrap().iter().enumerate() {
            if route["bank"] == 0 {
                for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                    if send["source"] == route["analog"] && send["tap"] == 0 { tracks[track].push(strip as u16); }
                }
            }
        }
        if readback["aux_bank"] == 0 {
            for (track, send) in readback["sends"].as_array().unwrap().iter().enumerate() {
                if send["tap"] == 0 && matches!(send["source"].as_i64(), Some(16 | 17)) { tracks[track].push(35); }
            }
        }
        for ids in &mut tracks { ids.sort_unstable(); }
        Ok(Some(RecorderDescriptor {
            // The provider checks the actual reported model before using this layout.
            interface_names: vec![readback["model"].as_str().unwrap().into()],
            capture_asio_driver: None,
            capture_channels: 18,
            output_channels: 18,
            capture_sources: readback["sends"].as_array().unwrap().iter().map(|s| format!("xair/{}/usb-send/source/{}/tap/{}", readback["model"].as_str().unwrap(), s["source"].as_i64().unwrap(), s["tap"].as_i64().unwrap())).collect(),
            channel_names: vec![String::new(); tracks.len()],
            capture_strip_ids: tracks,
            input_channel_names: BTreeMap::new(),
        }))
    }

    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let readback = openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?;
        let (preflight, mut driver_state) = openfader_proto_xair::soundcheck_profile::playback_preflight(&readback)?;
        self.require_soundcheck_isolation(&driver_state)?;
        driver_state["sends"] = readback["sends"].clone();
        driver_state["aux"] = serde_json::json!([readback["aux_usb_pair"], readback["aux_bank"]]);
        let profile = SoundcheckProfile { capture_channels: 18, output_channels: 18,
            capture_sources: readback["sends"].as_array().unwrap().iter().map(|s| format!("xair/{}/usb-send/source/{}/tap/0", readback["model"].as_str().unwrap(), s["source"].as_i64().unwrap())).collect(),
            output_mapping: preflight.output_mapping,
            output_mask: preflight.output_mask.to_vec(), route_changes: preflight.plan, snapshot_keys: preflight.keys, driver_state };
        profile.validate()?;
        Ok(Some(profile))
    }

    async fn check_soundcheck_playback(&self, state: &mut serde_json::Value, fresh: bool) -> anyhow::Result<()> {
        self.verify_soundcheck_playback(state, fresh).await
    }

    async fn set_solo_checked(&self, strip: StripId, soloed: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::set_solo_checked(self, strip, soloed, check).await
    }

    fn guarded_mute_group_writes(&self) -> bool { true }

    async fn set_guarded_mute_group(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        check: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.set_mute_group_checked(row, value, check).await
    }

    async fn set_guarded_solo(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        if row.surface == "exclusive_solo" {
            self.set_exclusive_solo_checked(row, value, writer, epoch, context).await
        } else {
            self.set_manual_solo_checked(row, value, writer, epoch, context).await
        }
    }

    async fn owned_key_listen(&self, writer: &str, epoch: u64) -> Option<openfader_core::destinations::DestinationControl> {
        openfader_proto_xair::XAirDriver::owned_key_listen(self, writer, epoch).await
    }

    async fn set_key_listen_guarded(
        &self,
        row: &openfader_core::destinations::DestinationControl,
        value: f32,
        writer: &str,
        epoch: u64,
        context: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<openfader_core::destinations::DestinationControl> {
        self.set_key_listen_checked(row, value, writer, epoch, context).await
    }

    fn current_control_members(&self, strip: StripId, param: &str) -> anyhow::Result<Option<Vec<StripId>>> {
        self.current_output_control_members(strip, param).map(Some)
    }
    async fn input_routes_bulk(&self) -> Option<std::collections::HashMap<(u16, String), (String, serde_json::Value)>> {
        if self.known_model() {
            let mut out = crate::engine::providers::xair_routes::reviewed_inputs(self).await;
            xair_returns::read_bulk(self, &mut out).await;
            return Some(out);
        }
        let reads = futures::future::join_all((0..16_u16).map(|i| self.input_route(StripId(i)))).await;
        let mut out = std::collections::HashMap::new();
        for (i, result) in reads.into_iter().enumerate() {
            let Ok(route) = result else { continue };
            let guard = xair_route_json(&route);
            let Some(analog) = xair_analog_label(route.analog) else { continue };
            out.insert((i as u16, "analog".into()), (analog, guard.clone()));
            out.insert((i as u16, "usb".into()), (format!("USB {}", route.usb + 1), guard.clone()));
            out.insert((i as u16, "bank".into()), (format!("Bank {}", route.bank + 1), guard));
        }
        xair_returns::read_bulk(self, &mut out).await;
        Some(out)
    }
    async fn soundcheck_readback(&self) -> anyhow::Result<Option<serde_json::Value>> { Ok(Some(openfader_proto_xair::XAirDriver::soundcheck_readback(self).await?)) }
    async fn input_route_guard(&self, strip: StripId) -> anyhow::Result<Option<serde_json::Value>> {
        if xair_returns::is_strip(strip) {
            return Ok(Some(xair_returns::guard(strip, self.return_review(strip).await?)));
        }
        if self.known_model() {
            return Ok(Some(self.input_review(strip).await?.guard("bank")));
        }
        Ok(Some(xair_route_json(&self.input_route(strip).await?)))
    }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        if xair_returns::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::source(self, strip, target).await;
        }
        let route = self.input_route(strip).await?;
        match target {
            "analog" => xair_analog_label(route.analog).ok_or_else(|| anyhow::anyhow!("xair: invalid analog source")),
            "usb" => Ok(format!("USB {}", route.usb + 1)),
            "bank" => Ok(format!("Bank {}", route.bank + 1)),
            _ => anyhow::bail!("xair: invalid input routing target"),
        }
    }
    async fn patch_target_guarded(&self, strip: StripId, target: &str, source: Option<(&str, u8)>, guard: Option<&serde_json::Value>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<RoutingPatch> {
        let guard = guard.ok_or_else(|| anyhow::anyhow!("xair: input routing requires a captured route"))?;
        if xair_returns::is_strip(strip) || xair_returns::is_target(target) {
            return xair_returns::patch(self, strip, target, source, guard, check).await;
        }
        let expected = xair_route_from_json(guard, "xair: invalid captured input route")?;
        let mut desired = expected;
        let label = match (target, source) {
            ("analog", None) => { desired.analog = 18; "-".to_string() },
            ("analog", Some(("Mic", n @ 1..=16))) => { desired.analog = i32::from(n) - 1; format!("Mic {n}") },
            ("analog", Some(("Aux", n @ 1..=2))) => { desired.analog = i32::from(n) + 15; format!("Aux {n}") },
            ("usb", Some(("USB", n @ 1..=18))) => { desired.usb = i32::from(n) - 1; format!("USB {n}") },
            ("bank", Some(("Bank", n @ 1..=2))) => { desired.bank = i32::from(n) - 1; format!("Bank {n}") },
            _ => anyhow::bail!("xair: invalid input route"),
        };
        if self.known_model() {
            self.write_input_review(strip, target, desired, guard, check).await?;
        } else {
            self.set_input_route_guarded(strip, expected, desired, check).await?;
        }
        Ok(RoutingPatch { label, param: None })
    }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        // Keep both dormant banks and the active selector independently
        // addressable. Input rows are enabled only with guarded dispatch.
        use crate::protocol::{RoutingDestinationCaps, RoutingGroupCaps, RoutingPlaneCaps};
        // The group keys are stored in scenes. Only the labels follow the model.
        use openfader_proto_xair::input::source_label;
        let model = self.model_facts();
        let names = |sources: std::ops::Range<i32>| -> Vec<String> {
            sources.map(|n| source_label(model, 0, n)).collect()
        };
        let sockets = model.map_or(16, |m| usize::from(m.inputs));
        let mic = if model.is_some_and(|m| m.mic_preamps < m.inputs) { "Input" } else { "Mic" };
        let aux = if model.is_some_and(|m| !m.aux_input()) { "USB player" } else { "Aux" };
        let mut selectors = vec![("analog", "Analog", true, vec![("Mic", mic, sockets), ("Aux", aux, 2)])];
        if !self.known_model() || self.usb_audio() {
            selectors.push(("usb", "USB return", false, vec![("USB", "USB", 18)]));
            selectors.push(("bank", "Input mode", false, vec![("Bank", "Input mode", 2)]));
        }
        let mut input = Vec::new();
        for (target, label, clearable, groups) in selectors {
            let plane = format!("input/{target}");
            let destinations = (0..16_u16).map(|strip| {
                let key = format!("ch/{:02}", strip + 1);
                RoutingDestinationCaps { output: false, id: format!("{plane}/{key}"), key, strip, label: format!("Channel {}", strip + 1), target: target.into(), clearable,
                    source_groups: groups.iter().map(|(key, label, count)| RoutingGroupCaps { key: (*key).into(), label: (*label).into(), count: *count,
                        options: match *key {
                            "Bank" => vec!["Analog".into(), "USB".into()],
                            "Mic" if model.is_some() => names(0..*count as i32),
                            "Aux" => names(16..18),
                            _ => Vec::new(),
                        },
                        mode: target == "bank",
                    }).collect() }
            }).collect();
            input.push(RoutingPlaneCaps { key: plane, label: label.into(), destinations });
        }
        input.extend(xair_returns::planes(self));
        input.extend(crate::engine::providers::xair_routes::outputs(self));
        input
    }
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context).await
    }
    fn scene_strip_context(&self, kind: StripKind) -> &'static [&'static str] {
        // USB and Off have no physical preamp, but their selector set must
        // still match a separately observed active source during capture.
        if self.known_model() && kind == StripKind::In { &["source"] } else { &[] }
    }
    fn param_write_context(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "gain" | "phantom") { &["source"] } else { &[] }
    }
    async fn capture_param_applicable(&self, strip: StripId, param: &str) -> anyhow::Result<bool> {
        if matches!(param, "gain" | "phantom") { self.preamp_capture_applicable(strip, param).await } else { Ok(true) }
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        anyhow::ensure!(param != "link", "Review the stereo pair before changing its link");
        if matches!(param, "gain" | "phantom") {
            return self.write_active_preamp_guarded(strip, param, value, expected).await;
        }
        xair_expect(self, strip, expected, "Input source changed; reopen the control.").await?;
        MixerDriver::set_param(self, strip, param, value).await
    }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        anyhow::ensure!(param != "link", "Review the stereo pair before changing its link");
        if matches!(param, "gain" | "phantom") {
            return self.write_active_preamp_guarded_checked(strip, param, value, expected, check).await;
        }
        if self.route_guarded_params().contains(&param) {
            return xair_returns::write_trim(self, strip, value, expected, check).await;
        }
        if self.input_stage_guard(param).is_some() {
            return self.write_input_stage_checked(strip, param, value, expected, check).await;
        }
        // A scene has no reviewed view of a bus pair. Its write below still
        // checks every member.
        let recalled = expected.is_empty() && self.current_bus_control_members(strip)?.is_some();
        if !recalled && !self.linked_edit_fields(param).is_empty() {
            return self.write_linked_edit_checked(strip, param, value, expected, check).await;
        }
        if matches!(param, "fader" | "mute") && (self.current_bus_control_members(strip)?.is_some()
            || self.fx_master_slot(strip).is_some()
            || (self.known_model() && strip.0 < openfader_proto_xair::addrs::INPUT_CHANNELS)) {
            for (id, wanted) in expected {
                anyhow::ensure!(MixerDriver::get_param(self, strip, id).await? == *wanted, "Control changed; reopen the control.");
            }
            return self.set_surface_checked(strip, param, value, check).await;
        }
        if self.current_bus_control_members(strip)?.is_some() {
            xair_expect(self, strip, expected, "Control changed; reopen the control.").await?;
            return self.set_bus_param_checked(strip, param, value, check).await;
        }
        if param.starts_with("send") {
            let explicit = self.extra_param_strips(param).contains(&strip);
            if self.known_model() && !explicit {
                let fields = self.send_edit_fields(param);
                anyhow::ensure!(fields.is_some() || !param.ends_with("_grpon"), "No subgroup on this send");
                if fields.is_some_and(|f| !f.is_empty() || expected.contains_key("epoch")
                    || param.ends_with("_pan")) {
                    return self.write_send_edit_checked(strip, param, value, expected, check).await;
                }
            }
            let mut prior = None;
            for (id, wanted) in expected {
                if id == param && explicit {
                    let ParamValue::Float(value) = wanted else {
                        anyhow::bail!("Expected a numeric send value");
                    };
                    prior = Some(*value);
                    continue;
                }
                anyhow::ensure!(MixerDriver::get_param(self, strip, id).await? == *wanted, "Input source changed; reopen the control.");
            }
            return self.set_send_checked_at(strip, param, value, prior, check).await;
        }
        check(&[strip])?;
        self.set_param_guarded(strip, param, value, expected).await
    }
    async fn set_mute_group_assign_checked(&self, ch: StripId, group: u8, member: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<Vec<ParamUpdate>>> {
        if self.known_model() {
            return self.set_verified_mute_membership(ch, group, member, check).await.map(Some);
        }
        openfader_proto_xair::XAirDriver::set_mute_group_assign_checked(self, ch, group, member, check).await?;
        Ok(None)
    }
    fn mute_group_snapshot_supported(&self) -> bool { true }
    fn mute_group_snapshot_applies(&self, kind: StripKind) -> bool {
        matches!(kind, StripKind::In | StripKind::Ret | StripKind::Bus | StripKind::FxSnd)
    }
    async fn snapshot_mute_group_mask(&self, strip: StripId) -> anyhow::Result<u32> {
        openfader_proto_xair::XAirDriver::snapshot_mute_group_mask(self, strip).await
    }
    async fn restore_mute_group_mask(&self, strip: StripId, mask: u32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::restore_mute_group_mask(self, strip, mask, check).await
    }
    async fn restore_mute_group_master(&self, group: u8, muted: bool, check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::restore_mute_group_master(self, group, muted, check).await
    }
    fn fx_control_target(&self, slot: u8) -> Option<String> {
        self.fx_slot_target(slot)
    }
    fn guarded_fx_parameters(&self) -> bool { self.known_model() }
    fn expire_fx_guards(&self) {
        openfader_proto_xair::XAirDriver::expire_fx_guards(self);
    }
    async fn repair_fx_slot(&self, slot: u8) -> bool {
        openfader_proto_xair::XAirDriver::repair_fx_slot(self, slot).await
    }
    fn fx_edit_view(&self, slot: u8, epoch: u64) -> Option<openfader_core::fx::edit::View> {
        self.fx_parameter_view(slot, epoch)
    }
    fn fx_edit_members(&self, slot: u8) -> Option<Vec<String>> {
        self.fx_parameter_members(slot)
    }
    async fn fx_edit(
        &self,
        edit: &openfader_core::fx::edit::Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        self.edit_fx_parameter(edit, check).await
    }
    async fn fx_preset_write(
        &self,
        edit: &openfader_core::fx::edit::Edit,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
        before_send: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<openfader_core::fx::edit::Receipt> {
        self.edit_fx_parameter_checked(edit, check, before_send).await
    }
    async fn fx_replace(
        &self,
        edit: &openfader_core::fx::edit::Replace,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<u64> {
        self.replace_fx_algorithm(edit, check).await
    }
    fn fx_insert_supported(&self) -> bool { self.known_model() }
    async fn get_fx_insert(&self, slot: u8) -> anyhow::Result<bool> {
        openfader_proto_xair::XAirDriver::get_fx_insert(self, slot).await
    }
    async fn set_fx_insert(&self, slot: u8, enabled: bool) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::set_fx_insert(self, slot, enabled).await
    }
    fn paired_preset_field(&self, field: &str) -> bool {
        openfader_proto_xair::XAirDriver::paired_preset_field(self, field)
    }
    fn paired_channel_guard(&self) -> bool {
        MixerDriver::channel_processing_guard(self)
    }
    async fn observed_input_processor(
        &self,
        strip: StripId,
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, std::time::Instant)> {
        self.guarded_processor(strip, processor, write, expected, check, None).await
    }
    async fn paired_input_processor(
        &self,
        members: [StripId; 2],
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&serde_json::Value>,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<(serde_json::Value, Vec<openfader_core::ParamUpdate>)> {
        openfader_proto_xair::XAirDriver::paired_input_processor(self, members, processor, write, expected, check).await
    }
    fn capture_input_links_with_global(&self) -> bool { true }
    fn linked_control(&self, param: &str) -> Option<openfader_core::params::LinkedControl> {
        openfader_proto_xair::XAirDriver::linked_control(self, param)
    }
    fn linked_edit_fields(&self, param: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::linked_edit_fields(self, param)
    }
    fn linked_edit_group(&self, param: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::linked_edit_group(self, param)
    }
    fn send_edit_fields(&self, param: &str) -> Option<&'static [&'static str]> {
        Self::send_edit_fields(self, param)
    }
    fn send_assignment(&self, field: &str, value: &ParamValue, expected: Option<&std::collections::BTreeMap<String, ParamValue>>) -> bool {
        Self::send_assignment(self, field, value, expected)
    }
    fn linked_readbacks(&self, strip: StripId, param: &str) -> Vec<(StripId, String)> {
        openfader_proto_xair::XAirDriver::linked_readbacks(self, strip, param)
    }
    fn mix_copy_capabilities(&self) -> Option<openfader_core::mix_copy::Capabilities> {
        openfader_proto_xair::XAirDriver::mix_copy_capabilities(self)
    }
    async fn mix_copy_preview(&self, selection: &openfader_core::mix_copy::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::mix_copy::Plan> {
        openfader_proto_xair::XAirDriver::mix_copy_preview(self, selection, check).await
    }
    async fn mix_copy_apply(&self, selection: &openfader_core::mix_copy::Selection, plan: &openfader_core::mix_copy::Plan, mute_destination: bool, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::CopyProgress) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::mix_copy_apply(self, selection, plan, mute_destination, check, progress).await
    }
    fn mix_draft_connection(&self) -> Option<u64> {
        openfader_proto_xair::XAirDriver::mix_draft_connection(self)
    }
    fn mix_draft_revision(&self, strip: StripId) -> Option<u64> {
        openfader_proto_xair::XAirDriver::mix_draft_revision(self, strip)
    }
    async fn mix_draft_input(
        &self,
        strip: StripId,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> Result<openfader_core::layer_action::DraftInput, &'static str> {
        openfader_proto_xair::XAirDriver::mix_draft_input(self, strip, check).await
    }
    async fn prepare_mix_draft(
        self: Arc<Self>,
        rows: &[(StripId, openfader_core::layer_action::DraftInput)],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMixDraft>> {
        Ok(Box::new(self.review_mix_draft(rows, check).await?))
    }
    fn layer_actions_available(&self) -> bool {
        openfader_proto_xair::XAirDriver::layer_actions_available(self)
    }
    fn layer_action_target(&self, strip: StripId) -> bool {
        openfader_proto_xair::XAirDriver::layer_action_target(self, strip)
    }
    fn layer_level_presets(&self, strip: StripId) -> Vec<openfader_core::layer_action::Number> {
        openfader_proto_xair::XAirDriver::layer_level_presets(self, strip)
    }
    async fn independent_layer_inputs(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        openfader_proto_xair::XAirDriver::independent_layer_inputs(self, strips).await
    }
    fn layer_scene_number(&self, field: openfader_core::layer_action::Control, value: f32) -> Option<openfader_core::layer_action::Number> {
        openfader_proto_xair::XAirDriver::layer_scene_number(self, field, value)
    }
    fn layer_remap_available(&self) -> bool {
        openfader_proto_xair::XAirDriver::layer_actions_available(self)
    }
    async fn layer_remap_scope(&self, strip: StripId) -> anyhow::Result<openfader_core::layer_action::SceneInput> {
        openfader_proto_xair::XAirDriver::layer_remap_scope(self, strip).await
    }
    async fn layer_scene_links(&self, strips: &[StripId], saved: &openfader_core::link_settings::StereoLinkSettings) -> anyhow::Result<openfader_core::layer_action::SceneLinks> {
        openfader_proto_xair::XAirDriver::layer_scene_links(self, strips, saved).await
    }
    async fn layer_controls(&self, fields: &[openfader_core::layer_action::Control], strips: &[StripId], scene: Option<&[openfader_core::layer_action::SceneInput]>, step: Option<openfader_core::layer_action::Step<'_>>, check: openfader_core::layer_action::Check<'_>) -> anyhow::Result<Vec<openfader_core::layer_action::Readback>> {
        openfader_proto_xair::XAirDriver::layer_controls(self, fields, strips, scene, step, check).await
    }
    fn send_tap_batch_capabilities(&self) -> Option<openfader_core::send_tap_batch::Capabilities> {
        openfader_proto_xair::XAirDriver::send_tap_batch_capabilities(self)
    }
    async fn send_tap_batch_preview(
        &self,
        selection: &openfader_core::send_tap_batch::Selection,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<openfader_core::send_tap_batch::Review> {
        openfader_proto_xair::XAirDriver::send_tap_batch_preview(self, selection, check).await
    }
    async fn send_tap_batch_apply(
        &self,
        selection: &openfader_core::send_tap_batch::Selection,
        review: &openfader_core::send_tap_batch::Review,
        mute_destination: bool,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::mix_copy::CopyProgress,
    ) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::send_tap_batch_apply(self, selection, review, mute_destination, check, progress).await
    }
    fn target_mix_capabilities(&self) -> Option<(openfader_core::monitor_group::Capabilities, f32)> {
        openfader_proto_xair::XAirDriver::target_mix_capabilities(self)
    }
    fn target_mix_grid(&self) -> anyhow::Result<Vec<openfader_core::monitor_group::Target>> {
        openfader_proto_xair::XAirDriver::target_mix_grid(self)
    }
    async fn prepare_target_mix(
        self: Arc<Self>,
        selection: &openfader_core::monitor_group::Selection,
        check: openfader_core::mix_copy::Check<'_>,
        deadline: std::time::Instant,
    ) -> anyhow::Result<Box<dyn PreparedTargetMix>> {
        Ok(Box::new(self.review_target_mix(selection, check, deadline).await?))
    }
    fn monitor_group_capabilities(&self) -> Option<openfader_core::monitor_group::Capabilities> {
        openfader_proto_xair::XAirDriver::monitor_group_capabilities(self)
    }
    async fn monitor_group_capture(&self, selection: &openfader_core::monitor_group::Selection, check: openfader_core::mix_copy::Check<'_>) -> anyhow::Result<openfader_core::monitor_group::Capture> {
        openfader_proto_xair::XAirDriver::monitor_group_capture(self, selection, check).await
    }
    async fn monitor_group_move(&self, selection: &openfader_core::monitor_group::Selection, capture: &openfader_core::monitor_group::Capture, step: &openfader_core::monitor_group::Step, check: openfader_core::mix_copy::Check<'_>, progress: &mut openfader_core::mix_copy::Progress) -> anyhow::Result<()> {
        openfader_proto_xair::XAirDriver::monitor_group_move(self, selection, capture, step, check, progress).await
    }
    fn guarded_bus_writes(&self) -> bool { true }
    fn processor_group_fields(&self) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::processor_group_fields(self)
    }
    async fn prepare_processor_input(
        self: Arc<Self>,
        strip: StripId,
        field: &str,
        check: openfader_core::input_processors::RecallCheck<'_>,
    ) -> anyhow::Result<Box<dyn PreparedProcessorInput>> {
        Ok(Box::new(self.review_processor_input(strip, field, check).await?))
    }
    fn main_level_profile(&self) -> Option<openfader_core::local_group::MainLevelProfile> {
        openfader_proto_xair::XAirDriver::main_level_profile(self)
    }
    async fn prepare_main_level(
        self: Arc<Self>,
        strips: &[StripId],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedMainLevel>> {
        Ok(Box::new(self.review_main_level(strips, check).await?))
    }
    fn local_group_profile(&self) -> Option<openfader_core::local_group::Profile> {
        openfader_proto_xair::XAirDriver::local_group_profile(self)
    }
    async fn local_group_targets(&self, strips: &[StripId]) -> anyhow::Result<Vec<StripId>> {
        openfader_proto_xair::XAirDriver::local_group_targets(self, strips).await
    }
    async fn local_group_pairs(&self, strips: &[StripId]) -> anyhow::Result<Vec<[StripId; 2]>> {
        openfader_proto_xair::XAirDriver::local_group_pairs(self, strips).await
    }
    async fn prepare_paired_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        pairs: &[[StripId; 2]],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(self.review_paired_local_group(strips, pairs, check).await?))
    }
    async fn prepare_local_group(
        self: Arc<Self>,
        strips: &[StripId],
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedLocalGroup>> {
        Ok(Box::new(self.review_local_group(strips, check).await?))
    }
    fn gain_compensation_targets(&self) -> Vec<String> {
        openfader_proto_xair::XAirDriver::gain_compensation_targets(self)
    }
    fn gain_eligibility(&self) -> Option<GainEligibility> {
        Some(GainEligibility {
            field: "trim",
            source_field: "source",
            sources: self.gain_compensation_sources(),
            source_control: self.gain_compensation_control(),
            all_monitors: true,
        })
    }
    fn gain_alternatives(&self) -> Vec<GainEligibility> {
        vec![GainEligibility {
            field: "gain",
            source_field: "source",
            sources: self.gain_compensation_mics(),
            source_control: self.gain_compensation_control(),
            all_monitors: true,
        }]
    }
    async fn prepare_gain_compensation(
        self: Arc<Self>,
        strip: StripId,
        field: Option<&str>,
        all_monitors: bool,
        check: openfader_core::mix_copy::Check<'_>,
    ) -> anyhow::Result<Box<dyn PreparedGainCompensation>> {
        Ok(Box::new(self.review_gain_compensation_field(strip, field, all_monitors, check).await?))
    }
    fn input_link_preview(&self) -> bool { self.supports_input_link_review() }
    async fn prepare_input_link(self: Arc<Self>, strip: StripId, linked: bool, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Box<dyn PreparedInputLink>> {
        Ok(Box::new(self.review_input_link(strip, linked, check).await?))
    }
    fn guarded_link_writes(&self) -> bool { true }
    fn scene_membership_fields(&self) -> Option<&'static [&'static str]> {
        openfader_proto_xair::XAirDriver::scene_membership_fields(self)
    }
    async fn review_scene_memberships(
        &self,
        fields: &BTreeMap<(u16, String), bool>,
        mutes: &BTreeMap<u16, u32>,
        settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
    ) -> anyhow::Result<Box<dyn SceneMemberships + '_>> {
        Ok(Box::new(self.review_memberships(fields, mutes, settings, inputs).await?))
    }
    fn guarded_insert_fields(&self) -> &'static [&'static str] {
        if self.known_model() { &["insert_on", "insert_sel"] } else { &[] }
    }
    async fn review_scene_inserts(
        &self,
        requested: &BTreeMap<(u16, String), ParamValue>,
        settings: Option<openfader_core::link_settings::StereoLinkSettings>,
        inputs: &[([u16; 2], bool)],
        rack: &[crate::engine::StoredFx],
    ) -> anyhow::Result<SceneInsertReview> {
        let mut slots = BTreeMap::new();
        for row in rack {
            let (effect, _) = xair_scene_parameters(self, &row.fx_type, &row.params)?;
            let mode = row.insert.as_ref().filter(|i| i.provider == DynDriver::name(self)).map(|i| i.enabled);
            anyhow::ensure!(slots.insert(row.slot, (effect, mode)).is_none(), "Duplicate FX slot");
        }
        let (strips, rack) = self.review_scene_insert_block(requested, settings, inputs, &slots).await?;
        Ok(SceneInsertReview { strips, rack })
    }
    async fn fit_scene(
        &self,
        scene: &crate::engine::StoredScene,
        scope: Option<&crate::engine::RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> anyhow::Result<Option<FittedScene>> {
        crate::engine::providers::xair_scene_fit::fit(self, DynDriver::name(self), scene, scope, topo).await
    }
    fn guarded_scene_fx(&self) -> bool {
        self.known_model()
    }
    async fn apply_reviewed_scene_fx(
        &self,
        row: &crate::engine::StoredFx,
        guard: &openfader_core::destinations::DestinationControl,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        let (effect, values) = xair_scene_parameters(self, &row.fx_type, &row.params)?;
        let mode = row.insert.as_ref().filter(|i| i.provider == DynDriver::name(self)).map(|i| i.enabled);
        self.apply_scene_fx(row.slot, effect, &values, mode, guard, check).await
    }
    fn guarded_send_writes(&self) -> bool { true }
    fn guarded_preamp_writes(&self) -> bool { true }
    fn validate_live_param_context(&self, param: &str, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.validate_gain_sync(param, expected)
    }
    async fn write_live_gain(&self, strip: StripId, value: ParamValue, expected: &BTreeMap<String, ParamValue>, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<Option<(std::time::Instant, ParamValue)>> {
        Self::write_live_gain(self, strip, value, expected, check).await
    }
    fn live_preamp_guard(&self, param: &str) -> Option<&'static str> {
        if matches!(param, "gain" | "phantom") {
            return self.known_model().then_some("xair:preamp_state");
        }
        if self.route_guarded_params().contains(&param) {
            return Some(xair_returns::TRIM_SCOPE);
        }
        self.input_stage_guard(param)
    }
    fn route_guarded_params(&self) -> &'static [&'static str] {
        if self.usb_audio() {
            &[openfader_proto_xair::input::RETURN_TRIM_ID]
        } else {
            &[]
        }
    }
    async fn scene_route_param_context(
        &self, strip: StripId, param: &str, changes: &[SceneRouteChange],
        desired: Option<&serde_json::Value>,
    ) -> anyhow::Result<BTreeMap<String, ParamValue>> {
        anyhow::ensure!(self.route_guarded_params().contains(&param), "unknown guarded source control");
        if let Some(value) = desired {
            let db = value.as_f64().ok_or_else(|| anyhow::anyhow!("invalid stereo return trim"))?;
            anyhow::ensure!(f64::from(db as f32) == db, "invalid stereo return trim precision");
            openfader_proto_xair::input::return_trim_to_wire(db as f32)?;
        }
        xair_returns::trim_context(self, strip, changes).await
    }
    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        self.canonical_send_param(field)
    }
    fn extra_param_families(&self, id: &str) -> &'static [&'static str] {
        openfader_proto_xair::XAirDriver::extra_param_families(self, id)
    }
    fn extra_param_strips(&self, id: &str) -> Vec<StripId> {
        openfader_proto_xair::XAirDriver::extra_param_strips(self, id)
    }
    fn param_readback_equivalent(&self, id: &str, read: &ParamValue, written: &ParamValue) -> Option<bool> {
        match (read, written) {
            (ParamValue::Float(a), ParamValue::Float(b)) => self.strip_fader_matches(id, *a, *b)
                .or_else(|| self.strip_pan_matches(id, *a, *b))
                .or_else(|| self.send_level_matches(id, *a, *b))
                .or_else(|| self.processor_matches(id, *a, *b)),
            _ => None,
        }
    }
    fn scene_input_routes(&self, routing: &[crate::engine::StoredRoute], strips: &[crate::engine::StoredStrip], topo: &[openfader_core::StripFamily]) -> anyhow::Result<Option<std::collections::BTreeMap<u16, Vec<SceneRouteChange>>>> {
        crate::engine::providers::xair_routes::scene_input_routes(self, routing, strips, topo)
    }
    fn scene_input_route_target(&self, target: &str) -> bool {
        matches!(target, "analog" | "usb" | "bank") || xair_returns::is_target(target)
    }
    async fn restore_coupled_inputs(
        &self,
        routes: &std::collections::BTreeMap<u16, Vec<SceneRouteChange>>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<Vec<u16>> {
        if self.known_model() {
            return crate::engine::providers::xair_routes::restore_inputs(self, routes, check).await;
        }
        Ok(Vec::new())
    }
    fn input_patch_requires_guard(&self) -> bool { true }
    fn input_route_guard_matches(&self, target: &str, group: &str, index: u8, guard: &serde_json::Value) -> bool {
        if xair_returns::is_target(target) {
            return self.usb_audio() && xair_returns::guard_matches(target, group, index, guard);
        }
        let value = match target {
            "analog" => guard.get("analog").and_then(serde_json::Value::as_i64).map(|n| match n {
                0..=15 => ("Mic", n + 1), 16..=17 => ("Aux", n - 15), 18 => ("", 0), _ => ("?", -1),
            }),
            "usb" => guard.get("usb").and_then(serde_json::Value::as_i64).map(|n| ("USB", n + 1)),
            "bank" => guard.get("bank").and_then(serde_json::Value::as_i64).map(|n| ("Bank", n + 1)),
            _ => None,
        };
        value == Some((group, i64::from(index)))
    }
    fn expire_preamp_guards(&self) {
        openfader_proto_xair::XAirDriver::expire_preamp_guards(self);
    }
    fn preamp_invalidation_fields(&self, source: bool) -> &'static [&'static str] {
        if self.known_model() {
            if source {
                return &["source", "xair:preamp_state", "xair:input_stage", "gain", "phantom", "usbreturn"];
            }
            return &["gain", "phantom", "xair:preamp_state"];
        }
        if source { &["source", "xair:preamp_state", "gain", "phantom"] } else { &["gain", "phantom"] }
    }
    fn preamp_invalidation_count(&self) -> usize { 16 }
    fn automix_gain_param(&self) -> Option<&'static str> {
        self.known_model().then_some("xair:automix_gain")
    }
    fn initial_read_timeout(&self) -> std::time::Duration { openfader_transport::session::CONNECT_BURST_TIMEOUT }
    fn concurrent_initial_master_reads(&self) -> bool { true }
    fn param_read_only(&self, param: &str) -> bool {
        // The bool loses the distinction between groups X and Y; snapshots
        // capture and restore the group enum instead. The source label is
        // derived from multiple desk fields and is not a routing write.
        // Older scenes hold USB trims for mixers without USB audio.
        if self.known_model() && !self.usb_audio()
            && matches!(param, "trim" | openfader_proto_xair::input::RETURN_TRIM_ID) {
            return true;
        }
        // FX sends have no subgroup. The desk answers, but there is nothing to restore.
        if self.known_model() && matches!(param, "send7_grpon" | "send8_grpon" | "send9_grpon" | "send10_grpon") {
            return true;
        }
        matches!(param, "automix_on" | "source" | "xair:automix_gain" | "xair:preamp_state" | "xair:input_stage" | "usbreturn")
    }
    fn scene_param_inert(&self, params: &std::collections::HashMap<String, serde_json::Value>, param: &str) -> bool {
        if self.send_pan_inert(param) {
            return true;
        }
        // The subgroup switch works only while the send tap is Sub Group.
        param.strip_suffix("_grpon").is_some_and(|send| {
            params.get(&format!("{send}_tap")).and_then(serde_json::Value::as_f64)
                != Some(f64::from(openfader_proto_xair::mix::TAP_MAX))
        })
    }
    fn send_mode_control(&self, slot: u16) -> Option<(&'static str, i32, Option<&'static str>)> {
        self.fx_send_master_key(slot).map(|_| ("insert_mode", 0, Some("insert_sel")))
    }
    fn interactive_send_context(&self, strip: StripId, field: &str) -> anyhow::Result<Option<String>> {
        openfader_proto_xair::XAirDriver::interactive_send_context(self, strip, field)
    }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        use openfader_proto_xair::mix::{AUX_SENDS, FX_SENDS};
        let buses = u16::from(AUX_SENDS);
        let mut destination = send_destinations::legacy_send_destination(slot, buses, FX_SENDS.into())?;
        if slot <= buses {
            destination.label = format!("Bus {slot}");
        } else {
            destination.master_key = self.fx_send_master_key(slot);
        }
        Some(destination)
    }

    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        use openfader_transport::discovery::{probe_addr, PROBE_TABLE};
        let probes = PROBE_TABLE.iter().filter(|s| s.driver == DynDriver::name(self))
            .map(|s| probe_addr(s, ip, budget));
        // Firmware can answer one of the two questions only. Take the first
        // answer instead of waiting for the other until the budget is gone.
        let mut probes: futures::stream::FuturesUnordered<_> = probes.collect();
        while let Some(reply) = futures::StreamExt::next(&mut probes).await {
            if let Some(device) = reply.ok().and_then(|rows| rows.into_iter().next()) {
                return Some(device);
            }
        }
        None
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        openfader_transport::discovery::discover_xair(budget).await.unwrap_or_default()
    }

    /// Mute-group membership rides the strip `{root}/grp/mute` bitmask
    /// (rig-verified XR18 FW 1.20, 2026-10-20, the driver serves
    /// `get/set_mute_group_assign`, so attach snapshots and the
    /// `MuteGroupAssign` command work). No subgroup leaf exists on X-Air
    /// (subgroups are a DL32S/sim concept), so subgroup assign stays
    /// honestly unsupported.
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, false)
    }

    fn group_mute_policy(&self) -> GroupMutePolicy {
        if !self.known_model() {
            return GroupMutePolicy::default();
        }
        let (mute_groups, dcas) = self.group_mute_overlays();
        GroupMutePolicy {
            mute_groups,
            dcas,
            // Recheck on transitions even if a preference changed in flight.
            refresh_members: &[StripKind::In, StripKind::Ret, StripKind::Bus, StripKind::FxSnd],
        }
    }

    fn fx_flavor(&self) -> FxFlavor {
        FxFlavor::Numbered
    }
    fn fx_slot_count(&self) -> usize {
        usize::from(openfader_proto_xair::fx::SLOT_MAX)
    }
    fn fx_return_meters(&self) -> BTreeMap<u8, FxReturnMeter> {
        let sample = self.fx_return_sample();
        self.fx_return_targets()
            .enumerate()
            .map(|(i, (slot, key))| {
                let label = format!("FX Return {slot}");
                let level = sample.map(|(_, pairs)| pairs[i][0].max(pairs[i][1]));
                (slot, FxReturnMeter { key, label, level })
            })
            .collect()
    }
    fn display_name(&self, model: &str) -> String {
        format!("X-Air {model}")
    }
    fn needs_hydration(&self) -> bool {
        true
    }
    fn poll_focus_limit(&self, inflight: usize) -> usize {
        inflight.saturating_sub(1).min(1)
    }
    fn poll_visible_take(&self, rest: usize) -> usize {
        rest.min(1)
    }
    fn poll_bg_share(&self, inflight: usize, tick: u64, remaining: usize) -> usize {
        if inflight > 1 || tick.is_multiple_of(inflight.max(2) as u64) {
            1.min(remaining)
        } else {
            0
        }
    }
    fn prio_always_armed(&self) -> bool {
        true
    }
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        if matches!(kind, StripKind::In) {
            &["solo"]
        } else {
            &[]
        }
    }
    fn static_extra_rows(&self, topo: &[StripFamily]) -> Vec<(u16, &'static str)> {
        let mut out = Vec::new();
        for group in 0..4 {
            out.push((group, "_mute_group"));
        }
        for fam in topo {
            if matches!(
                fam.kind,
                StripKind::In | StripKind::Ret | StripKind::Bus | StripKind::FxSnd
            ) {
                for strip in fam.first..fam.first + fam.count {
                    for id in ["_mg1", "_mg2", "_mg3", "_mg4"] {
                        out.push((strip as u16, id));
                    }
                }
            }
            if fam.kind == StripKind::In {
                for strip in fam.first..fam.first + fam.count {
                    out.push((strip as u16, "rtnsw"));
                }
            }
        }
        out
    }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> {
        Self::param_scopes()
    }
    fn dial_addr(&self, ip: &str) -> String {
        openfader_transport::session::dial_addr_with_port(ip, openfader_proto_xair::addrs::PORT)
    }
    async fn lock_endpoint(&self, _addr: &str) -> String {
        self.connected_peer().await
    }
    fn fx_type_name(&self, type_index: u8) -> Option<&'static str> {
        openfader_proto_xair::fx::fx_effect_name(type_index)
    }
    fn fx_type_param_count(&self, type_index: u8) -> Option<usize> {
        openfader_proto_xair::fx::fx_param_count(type_index).map(|n| n as usize)
    }
    fn fx_type_index_of(&self, fx_type: &str) -> Option<u8> {
        (0..=openfader_proto_xair::fx::FX_TYPE_MAX).find(|&index| {
            openfader_proto_xair::fx::fx_effect_name(index) == Some(fx_type)
                || openfader_proto_xair::fx::fx_effect_full_name(index) == Some(fx_type)
        })
    }
    fn fx_type_caps(&self) -> Vec<crate::protocol::FxTypeCaps> {
        use openfader_proto_xair::fx as xfx;
        let mut out = Vec::new();
        for index in 0..=xfx::FX_TYPE_MAX {
            let Some(code) = xfx::fx_effect_name(index) else {
                continue;
            };
            let label = xfx::fx_effect_full_name(index).unwrap_or(code);
            let mut params = Vec::new();
            for par in 1..=xfx::PARAM_COUNT as u8 {
                let Some(def) = xfx::fx_param_def(index, par) else {
                    continue;
                };
                let Some(default) = xfx::fx_default_value(index, par) else {
                    continue;
                };
                let position = xfx::fx_position_def(index, par);
                let mut label = position.and_then(|p| p.registered_label).unwrap_or(def.label).to_string();
                if let Some(bank) = def.bank {
                    if position.is_none() || !label.ends_with(bank) {
                        label.push(' ');
                        label.push_str(bank);
                    }
                }
                if def.inferred && position.is_none() {
                    label.push('?');
                }
                let options = def.options.unwrap_or(&[]);
                let choices: Vec<_> = options.iter().enumerate()
                    .map(|(i, label)| crate::protocol::FxChoiceCaps {
                        value: if options.len() > 1 { i as f32 / (options.len() - 1) as f32 } else { 0.0 },
                        label: (*label).to_string(),
                    }).collect();
                params.push(crate::protocol::FxParamCaps {
                    bank: xfx::fx_editor_bank(index, par).map(str::to_owned),
                    choices,
                    position: position.map(|p| crate::protocol::FxPositionCaps {
                        steps: p.steps,
                        curve: if p.logarithmic { crate::protocol::FxPositionCurve::Log } else { crate::protocol::FxPositionCurve::Linear },
                        precision: p.precision,
                        format: p.format.map(str::to_owned),
                    }),
                    id: format!("par{par:02}"),
                    label,
                    unit: position.and_then(|p| p.unit).unwrap_or(def.unit).to_string(),
                    min: position.map_or(0.0, |h| h.min),
                    max: position.map_or(1.0, |h| h.max),
                    default,
                    scale: if position.is_some() { "xair_positions" } else { "normalized" }.to_string(),
                });
            }
            let tap_target = xfx::fx_tap_target(index)
                .map(|target| target.par)
                .or_else(|| self.known_model().then(|| xfx::fx_tap_speed(index)).flatten())
                .map(|par| format!("par{par:02}"))
                .filter(|id| params.iter().any(|p| {
                    p.id == *id && p.choices.is_empty() && p.position.as_ref().is_some_and(|s| s.steps > 0)
                        && p.min.is_finite() && p.max.is_finite() && p.min > 0.0 && p.min < p.max
                }));
            out.push(crate::protocol::FxTypeCaps {
                tap_target,
                    slots: Vec::new(),
                id: code.to_string(),
                label: label.to_string(),
                params,
            });
        }
        out
    }
    /// Live effect-type read (`/fx/N/type`): the desk answers queries
    /// here with an int `0..=60`; unreadable slots stay `None` (honest
    /// placeholders, never guessed).
    async fn fx_type_index(&self, slot: u8) -> Option<u8> {
        self.get_fx_type(slot).await.ok()
    }
    /// Single-query param read with a known effect index (connect burst /
    /// poller fast path): skips the per-param `/fx/N/type` re-query.
    async fn get_fx_param_with_type(
        &self,
        slot: u8,
        param: u8,
        effect: Option<u8>,
    ) -> anyhow::Result<f32> {
        openfader_proto_xair::XAirDriver::get_fx_param_with_type(self, slot, param, effect).await
    }
    /// Live solo bank in one query (connect-burst fan-out): 1 query, not 16.
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        let _ = channels;
        openfader_proto_xair::XAirDriver::solo_bank(self).await
    }
    async fn solo_states(&self, _channels: usize) -> anyhow::Result<Vec<(StripId, bool)>> {
        openfader_proto_xair::XAirDriver::solo_states(self).await
    }
    /// Desk-native type select (`/fx/N/type`, rig-verified 2026-10-19):
    /// resolve the caps-advertised name (short code `id` like `HALL`/`VRM`
    /// or full display `label` like `Hall Reverb`, same `proto-xair`
    /// effect table behind `caps.fx`) to the firmware index, then write
    /// it. Unknown names bail locally, never hitting the desk.
    async fn fx_set_type(&self, slot: u8, fx_type: &str) -> anyhow::Result<()> {
        let index = DynDriver::fx_type_index_of(self, fx_type)
            .ok_or_else(|| anyhow::anyhow!("unknown fx type {fx_type:?}"))?;
        openfader_proto_xair::XAirDriver::set_fx_type(self, slot, index).await
    }
    async fn fx_set_param(&self, slot: u8, id: &str, value: f32) -> anyhow::Result<()> {
        // Numbered pars only (design ids have no verified mapping).
        let idx = parse_par_id(id).ok_or_else(|| {
            anyhow::anyhow!("{id:?} has no xair mapping (use par01..par64; UNVERIFIED-ON-RIG)")
        })?;
        self.set_fx_param_checked(slot, idx, value, None).await
    }
    async fn fx_apply_row(
        &self,
        slot: u8,
        fx_type: &str,
        _on: bool,
        _bypass: bool,
        params: &BTreeMap<String, f32>,
    ) -> anyhow::Result<()> {
        let (effect, values) = xair_scene_parameters(self, fx_type, params)?;
        if self.get_fx_type(slot).await? != effect {
            self.set_fx_type(slot, effect).await?;
            let mut confirmed = false;
            for _ in 0..20 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if self.get_fx_type(slot).await? == effect {
                    confirmed = true;
                    break;
                }
            }
            anyhow::ensure!(confirmed, "xair: FX {slot} type change unconfirmed; parameters were not sent");
        }
        for (idx, value) in values {
            self.set_fx_param_checked(slot, idx, value, Some(effect)).await?;
        }
        Ok(())
    }
    async fn fx_push(
        &self,
        strip: u8,
        param: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let Some(idx) = parse_par_id(param) else {
            anyhow::bail!("fx push id {param:?} has no xair mapping")
        };
        let serde_json::Value::Number(n) = value else {
            anyhow::bail!("fx push value must be a number")
        };
        let value = n.as_f64().ok_or_else(|| anyhow::anyhow!("invalid FX push value"))? as f32;
        self.set_fx_param_checked(strip, idx, value, None).await
    }
    fn patch_set(&self, _strip: StripId, _group: &str, _index: u8) -> anyhow::Result<String> {
        anyhow::bail!("xair: routing patch not supported (insrc is live-silent on FW 1.20)")
    }
    fn patch_clear(&self, _strip: StripId) -> anyhow::Result<()> {
        anyhow::bail!("xair: routing patch not supported (insrc is live-silent on FW 1.20)")
    }
    fn claims_device(&self, id: &str, model: &str) -> bool {
        let m = model.to_lowercase();
        id.starts_with("xair-") || m.contains("x-air")
            || openfader_proto_xair::models::facts(model).is_some()
    }
    fn dyn_gr(&self) -> bool {
        true
    }
    fn live_solo_bank(&self) -> bool {
        true
    }
    fn is_hardware(&self) -> bool {
        true
    }
    fn wants_meter_subscribe(&self) -> bool {
        true
    }
    fn probe_table(&self) -> Option<&'static str> {
        Some("xair")
    }
    // This client path never sends a naked clear or an unchecked strip
    // toggle, even while profile detection or the first bank read is pending.
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("guarded") }
});

impl_dyn_driver!(openfader_proto_dl32s::Dl32sDriver {
    async fn recorder_descriptor(&self) -> anyhow::Result<Option<RecorderDescriptor>> {
        let mapping = self.recorder_capture_mapping().await?;
        Ok(Some(RecorderDescriptor {
            interface_names: vec!["DL32S".into()],
            // Mackie's USB driver v5.70.0 registers this ASIO display name
            // across its supported devices. Require the DL32S layout as well.
            capture_asio_driver: Some("Mackie ASIO Driver"),
            capture_channels: openfader_proto_dl32s::output_routing::USB_SEND_COUNT,
            output_channels: openfader_proto_dl32s::output_routing::USB_SEND_COUNT,
            channel_names: mapping.source_labels,
            capture_sources: mapping.capture_sources,
            capture_strip_ids: mapping.strip_ids,
            input_channel_names: BTreeMap::new(),
        }))
    }
    async fn diagnostics(&self, offset: usize, limit: usize) -> anyhow::Result<serde_json::Value> {
        self.read_diagnostics(offset, limit).await
    }

    async fn soundcheck_profile(&self) -> anyhow::Result<Option<SoundcheckProfile>> {
        let p = openfader_proto_dl32s::Dl32sDriver::soundcheck_profile(self).await?;
        let profile = SoundcheckProfile { capture_channels: 32, output_channels: 32,
            capture_sources: p.capture_sources, output_mapping: p.output_mapping,
            output_mask: p.output_mask, route_changes: p.changes,
            snapshot_keys: p.keys, driver_state: p.state };
        profile.validate()?;
        Ok(Some(profile))
    }
    async fn soundcheck_route_read(&self, key: &str, state: &serde_json::Value, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<i32> {
        self.soundcheck_route_read(key, state, check).await
    }
    async fn soundcheck_route_write(&self, key: &str, state: &serde_json::Value, expected: i32, desired: i32, check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync)) -> anyhow::Result<serde_json::Value> {
        self.soundcheck_route_write(key, state, expected, desired, check).await
    }
    fn routing_strip_kind(&self, kind: StripKind) -> bool { matches!(kind, StripKind::In | StripKind::Ret) }
    fn scope_restrictions(&self) -> Vec<(&'static str, &'static [StripKind])> { openfader_proto_dl32s::strips::scopes() }
    fn routing_planes(&self) -> Vec<crate::protocol::RoutingPlaneCaps> {
        let mut planes = routing::input_planes(self);
        planes.extend(routing::output_planes(openfader_proto_dl32s::output_routing::planes()));
        planes
    }
    fn output_route(&self, id: &str) -> anyhow::Result<openfader_core::routing::RouteState> {
        self.output_route(id)
    }
    async fn set_output_route(&self, id: &str, source: &str, expected: &openfader_core::routing::RouteState, context: &(dyn Fn() -> bool + Send + Sync)) -> anyhow::Result<()> {
        self.set_output_route_guarded(id, source, expected, context).await
    }

    fn canonical_send_field<'a>(&self, field: &'a str) -> std::borrow::Cow<'a, str> {
        // Native capability aliases normalize without changing the original
        // destination; linked right aliases fail closed unless explicitly mapped.
        if let Some((slot, leaf)) = field.strip_prefix("aux").and_then(|s| s.split_once('_')) {
            if slot.parse::<u16>().is_ok_and(|n| (1..=8).contains(&n)) && matches!(leaf, "level" | "mute" | "pan" | "tap") {
                return std::borrow::Cow::Owned(format!("send{slot}_{leaf}"));
            }
        }
        let canonical = self.canonical_output_send_field(field);
        if canonical == field { std::borrow::Cow::Borrowed(field) }
        else { std::borrow::Cow::Owned(canonical) }
    }
    fn guarded_send_writes(&self) -> bool { true }
    async fn set_param_guarded_checked(&self, strip: StripId, param: &str,
        value: ParamValue, expected: &BTreeMap<String, ParamValue>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<()> {
        if param.starts_with("send") || param.strip_prefix("sub").is_some_and(|n| n.parse::<u16>().is_ok()) {
            // Native lane resolves and rechecks the actual source members and
            // stable output authority immediately before socket dispatch.
            for (id, wanted) in expected {
                anyhow::ensure!(self.get_param_display(strip, id).await? == *wanted,
                    "Input source changed; reopen the control");
            }
            self.input_set_param_guarded(strip, param, value, check).await
        } else {
            check(&[strip])?;
            self.set_preamp_guarded(strip, param, value, expected).await
        }
    }
    fn clear_solo_scope(&self) -> Option<&'static str> { Some("advertised") }
    fn send_destination(&self, slot: u16) -> Option<SendDestination> {
        send_destinations::legacy_send_destination(slot, 8, 4)
    }


    fn param_dependents(&self, param: &str) -> &'static [&'static str] {
        if matches!(param, "source_a" | "source_b" | "source_select") { &["gain", "phantom"] } else { &[] }
    }
    async fn get_param_display(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        if matches!(param, "gain" | "phantom") { self.preamp_display(strip, param).await }
        else { MixerDriver::get_param(self, strip, param).await }
    }
    async fn set_param_guarded(&self, strip: StripId, param: &str, value: ParamValue, expected: &BTreeMap<String, ParamValue>) -> anyhow::Result<()> {
        self.set_preamp_guarded(strip, param, value, expected).await
    }
    fn routing_groups(&self) -> Vec<RoutingGroup> {
        vec![RoutingGroup { key: "Mic", label: "Mic Pre", count: 32 },
             RoutingGroup { key: "USB", label: "USB", count: 32 },
             RoutingGroup { key: "Osc", label: "Oscillator", count: 1 }]
    }
    fn routing_targets(&self) -> Vec<RoutingTarget> {
        vec![RoutingTarget { key: "a", label: "A", clearable: true },
             RoutingTarget { key: "b", label: "B", clearable: true }]
    }
    fn routing_control(&self, target: &str) -> &str {
        match target { "a" => "source_a", "b" => "source_b", _ => "source" }
    }
    fn routing_param_ids(&self) -> &'static [&'static str] { &["source_a", "source_b"] }
    async fn routing_source(&self, strip: StripId, target: &str) -> anyhow::Result<String> {
        let raw = self.input_source_display(strip, target).await?;
        let (group, index) = match raw {
            0 => return Ok("-".to_string()),
            17000 => ("Osc", 1),
            v @ 1000..=1031 => ("Mic", v - 999),
            v @ 2000..=2031 => ("USB", v - 1999),
            _ => anyhow::bail!("dl32s: unlabelled source ID {raw}"),
        };
        Ok(format!("{group} {index}"))
    }
    async fn patch_target_set(&self, strip: StripId, target: &str, group: &str, index: u8) -> anyhow::Result<RoutingPatch> {
        let leaf = match target { "a" => "source_a", "b" => "source_b", _ => anyhow::bail!("dl32s: choose routing target A or B") };
        let raw = match (group, index) {
            ("Mic", 1..=32) => 999 + u32::from(index),
            ("USB", 1..=32) => 1999 + u32::from(index),
            ("Osc", 1) => 17000,
            _ => anyhow::bail!("dl32s: invalid source socket {group:?}/{index}"),
        };
        MixerDriver::set_param(self, strip, leaf, ParamValue::Float(raw as f32)).await?;
        Ok(RoutingPatch { label: format!("{group} {index}"), param: Some((leaf, ParamValue::Float(raw as f32))) })
    }
    async fn patch_target_clear(&self, strip: StripId, target: &str) -> anyhow::Result<RoutingPatch> {
        let leaf = match target { "a" => "source_a", "b" => "source_b", _ => anyhow::bail!("dl32s: choose routing target A or B") };
        MixerDriver::set_param(self, strip, leaf, ParamValue::Float(0.0)).await?;
        Ok(RoutingPatch { label: "-".to_string(), param: Some((leaf, ParamValue::Float(0.0))) })
    }
    fn essentials_extra_ids(&self, kind: StripKind) -> &'static [&'static str] {
        if matches!(kind, StripKind::In) { &["solo"] } else { &[] }
    }
    async fn get_solo_verified(&self, strip: StripId) -> anyhow::Result<bool> {
        self.get_solo_verified(strip).await
    }
    fn live_solo_bank(&self) -> bool { true }
    async fn solo_bank(&self, channels: usize) -> anyhow::Result<Vec<bool>> {
        // Never turn a missing/pending word into a confirmed Solo OFF.
        let mut bank = Vec::with_capacity(channels);
        for ch in 0..channels as u16 {
            bank.push(self.get_solo_verified(StripId(ch)).await?);
        }
        Ok(bank)
    }

    async fn control_health(&self) -> anyhow::Result<()> {
        self.check_control_health().await
    }

    fn discovered_name(&self, device: &openfader_transport::discovery::DiscoveredDevice) -> String {
        if device.raw.trim().is_empty() { "Mackie DL mixer".into() } else { device.raw.clone() }
    }

    async fn identify(&self, ip: IpAddr, budget: std::time::Duration) -> Option<openfader_transport::discovery::DiscoveredDevice> {
        let name = openfader_transport::mackie::identify(ip, budget).await.ok()?;
        Some(openfader_transport::discovery::DiscoveredDevice {
            driver: DynDriver::name(self),
            addr: SocketAddr::new(ip, openfader_transport::mackie::DEFAULT_PORT),
            model: "Mackie DL series".into(),
            raw: name,
        })
    }
    async fn discover(&self, budget: std::time::Duration) -> Vec<openfader_transport::discovery::DiscoveredDevice> {
        // No captured DL broadcast protocol yet. Search bounded directly
        // attached subnets with protocol identification, never an OUI guess.
        openfader_transport::discovery::discover_local(budget, |ip, wait| self.identify(ip, wait)).await
    }

    fn claims_device(&self, id: &str, model: &str) -> bool {
        let m = model.to_lowercase();
        id.starts_with("dl32s-") || m.contains("dl32s") || m.contains("dl ")
    }
    /// DL32S `get_param` reads the same push cache its writes populate and
    /// the desk never echoes own writes: no readback can confirm a write.
    /// Post-write echoes stay `accepted` (see
    /// [`DynDriver::readback_confirms_writes`]).
    fn readback_confirms_writes(&self) -> bool {
        false
    }
    /// Desk-proven mute-group master (see [`DynDriver::get_mute_group_verified`]):
    /// withholds own-write-pending masters so `read_param` can never launder
    /// our own write as poll proof. Display paths keep the inclusive getter.
    async fn get_mute_group_verified(&self, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_verified(group as u32 + 1).await
    }
    /// Desk-proven mute-group assign (see [`DynDriver::get_mute_group_assign_verified`]).
    async fn get_mute_group_assign_verified(&self, ch: StripId, group: u8) -> anyhow::Result<bool> {
        self.get_mute_group_assign_verified(ch, group).await
    }
    fn is_hardware(&self) -> bool {
        true
    }
    fn group_assign_caps(&self) -> (bool, bool) {
        (true, true)
    }
    fn poll_inflight(&self) -> usize {
        // Mackie correlated request/response: no concurrency headroom.
        1
    }
});

mod wing;
mod x32;

/// One registered provider: its key, default address, and erased driver.
/// New providers append one row in [`registered_drivers`].
pub struct RegisteredDriver {
    /// Driver key (`sim`/`xair`/`dl32s`), also the `caps.driver` value.
    pub name: &'static str,
    /// Address used when `connect` omits one.
    pub default_addr: &'static str,
    /// The erased driver.
    pub driver: Arc<dyn DynDriver>,
}

impl RegisteredDriver {
    /// Merged param registry for this provider: the canonical catalogue
    /// plus the driver's contributed [`DynDriver::param_defs`] rows
    /// (canonical ids win on collision, see
    /// [`ParamRegistry::register`](openfader_core::params::ParamRegistry::register)),
    /// then the driver's
    /// [`DynDriver::param_range_overrides`] bounds over the canonical rows
    /// (ranges only, kinds, scopes and defaults are untouched, and every
    /// other provider keeps canonical ranges). The engine builds one per
    /// driver at boot and resolves every caps / poll / snapshot / recall
    /// path through it, so a mixer with unique DSP arrives without editing
    /// core.
    pub fn param_registry(&self) -> ParamRegistry {
        let mut reg = ParamRegistry::canonical();
        reg.register(self.driver.param_defs());
        for (id, lo, hi) in self.driver.param_range_overrides() {
            reg.override_range(id, *lo, *hi);
        }
        reg
    }
}

/// Build the registry in connect-device precedence order (sim first as the
/// fallback, then hardware in the historical if/else priority). The engine
/// holds these in a `HashMap<String, RegisteredDriver>`; the `Vec` order
/// is the device-claim and display order.
pub fn registered_drivers(preset: Option<openfader_sim::SimPreset>) -> Vec<RegisteredDriver> {
    let sim = match preset {
        Some(p) => openfader_sim::SimDriver::with_preset(p),
        None => openfader_sim::SimDriver::new(),
    };
    vec![
        RegisteredDriver {
            name: "sim",
            default_addr: "sim://local",
            driver: Arc::new(sim),
        },
        RegisteredDriver {
            name: "xair",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_xair::XAirDriver::new()),
        },
        RegisteredDriver {
            name: "dl32s",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_dl32s::Dl32sDriver::new()),
        },
        RegisteredDriver {
            name: "wing",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_wing::WingDriver::new()),
        },
        RegisteredDriver {
            name: "x32",
            default_addr: "192.168.1.1",
            driver: Arc::new(openfader_proto_x32::X32Driver::new()),
        },
    ]
}

/// Sorted driver keys for `unknown driver` diagnostics.
pub fn driver_names(map: &HashMap<String, RegisteredDriver>) -> Vec<String> {
    let mut names: Vec<String> = map.keys().cloned().collect();
    names.sort();
    names
}

fn xair_scene_parameters(
    driver: &openfader_proto_xair::XAirDriver,
    fx_type: &str,
    params: &BTreeMap<String, f32>,
) -> anyhow::Result<(u8, Vec<(u8, f32)>)> {
    let effect = DynDriver::fx_type_index_of(driver, fx_type)
        .ok_or_else(|| anyhow::anyhow!("xair: unknown FX type {fx_type:?}"))?;
    let mut values = BTreeMap::new();
    for (id, value) in params {
        let idx =
            parse_par_id(id).ok_or_else(|| anyhow::anyhow!("xair: invalid FX parameter {id:?}"))?;
        openfader_proto_xair::fx::check_value(*value)?;
        anyhow::ensure!(
            openfader_proto_xair::fx::fx_param_def(effect, idx + 1).is_some(),
            "xair: {id} unavailable for {fx_type}"
        );
        anyhow::ensure!(
            values.insert(idx, *value).is_none(),
            "Duplicate FX parameter"
        );
    }
    Ok((effect, values.into_iter().collect()))
}

/// Parse an xair numbered-param id (`par01`..`par64`, 1-based wire) into
/// the 0-based trait index. Design ids (`mix`, `rate`, …) have no verified
/// xair mapping and return `None`.
pub(crate) fn parse_par_id(id: &str) -> Option<u8> {
    let rest = id.strip_prefix("par")?;
    let n: u8 = rest.parse().ok()?;
    if (1..=64).contains(&n) {
        Some(n - 1)
    } else {
        None
    }
}

/// Captured guard and soundcheck expectation for one input selector triple.
fn route_json([analog, usb, bank]: [i32; 3]) -> serde_json::Value {
    serde_json::json!({"analog": analog, "usb": usb, "bank": bank})
}

fn xair_route_json(route: &openfader_proto_xair::input_routing::InputRoute) -> serde_json::Value {
    route_json([route.analog, route.usb, route.bank])
}

fn xair_route_from_json(
    value: &serde_json::Value,
    error: &str,
) -> anyhow::Result<openfader_proto_xair::input_routing::InputRoute> {
    let field = |key: &str| -> anyhow::Result<i32> {
        Ok(i32::try_from(
            value[key]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("{error}"))?,
        )?)
    };
    Ok(openfader_proto_xair::input_routing::InputRoute {
        analog: field("analog")?,
        usb: field("usb")?,
        bank: field("bank")?,
    })
}

/// X-Air analog selector label (`0..=15` mic, `16..=17` aux, `18` off).
fn xair_analog_label(analog: i32) -> Option<String> {
    match analog {
        0..=15 => Some(format!("Mic {}", analog + 1)),
        16..=17 => Some(format!("Aux {}", analog - 15)),
        18 => Some("-".to_string()),
        _ => None,
    }
}

/// Reject a write when any stored companion field no longer matches the desk.
async fn xair_expect(
    driver: &openfader_proto_xair::XAirDriver,
    strip: StripId,
    expected: &BTreeMap<String, ParamValue>,
    message: &str,
) -> anyhow::Result<()> {
    for (id, wanted) in expected {
        anyhow::ensure!(
            MixerDriver::get_param(driver, strip, id).await? == *wanted,
            "{message}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod soundcheck_profile_tests {
    use super::*;

    #[test]
    fn validates_channel_counts_and_masks() {
        for count in [18, 32] {
            let mut profile = SoundcheckProfile {
                capture_channels: count,
                capture_sources: (0..count).map(|lane| format!("fixture:{lane}")).collect(),
                output_mapping: (0..usize::from(count)).map(Some).collect(),
                output_channels: count,
                output_mask: vec![true; count as usize],
                route_changes: vec![],
                snapshot_keys: vec![],
                driver_state: serde_json::Value::Null,
            };
            assert!(profile.validate().is_ok());
            profile.output_mask.pop();
            assert!(profile.validate().is_err());
            profile.output_mask.push(true);
            profile.capture_channels = 0;
            assert!(profile.validate().is_err());
            profile.capture_channels = 65;
            assert!(profile.validate().is_err());
        }
    }

    #[tokio::test]
    async fn mackie_soundcheck_requires_live_routing_readback() {
        let driver = openfader_proto_dl32s::Dl32sDriver::new();
        let error = DynDriver::soundcheck_profile(&driver).await.unwrap_err();
        assert!(error.to_string().contains("not connected"));
    }
}

#[cfg(test)]
mod soundcheck_driver_tests {
    use super::*;

    #[tokio::test]
    async fn sim_channel_31_transaction_rejects_stale_state() {
        let sim = openfader_sim::SimDriver::new();
        let driver: &dyn DynDriver = &sim;
        let check = |_: &[StripId]| Ok(());
        let profile = driver.soundcheck_profile().await.unwrap().unwrap();
        assert_eq!(profile.capture_channels, 32);
        assert_eq!(
            driver
                .soundcheck_route_read("input/31/usb", &profile.driver_state, &check)
                .await
                .unwrap(),
            31
        );
        let state = driver
            .soundcheck_route_write("input/31/usb", &profile.driver_state, 31, 5, &check)
            .await
            .unwrap();
        assert!(driver
            .soundcheck_route_write("input/31/bank", &profile.driver_state, 0, 1, &check)
            .await
            .is_err());
        let state = driver
            .soundcheck_route_write("input/31/bank", &state, 0, 1, &check)
            .await
            .unwrap();
        assert_eq!(
            driver
                .soundcheck_route_read("input/31/bank", &state, &check)
                .await
                .unwrap(),
            1
        );
        assert!(driver
            .soundcheck_route_write("input/31/usb", &serde_json::Value::Null, 31, 0, &check)
            .await
            .is_err());
    }
}
