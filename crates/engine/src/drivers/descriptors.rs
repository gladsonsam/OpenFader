//! Neutral descriptors a driver hands to the engine and the apps.
use super::*;

/// Neutral FX slot view: the sim design rack projected off the sim type so
/// session logic never names a provider type.
#[derive(Clone, Debug, Default)]
pub struct FxSlotView {
    pub fx_type: String,
    pub on: bool,
    pub bypass: bool,
    pub params: Vec<f32>,
}

/// The strips whose complete processing blocks can be read and set with a guard.
pub(super) fn guarded_processors(
    driver: &impl MixerDriver,
    applies: impl Fn(StripId, &str) -> bool,
) -> Vec<openfader_core::input_processors::GuardedProcessorTargets> {
    let topology = driver.topology();
    ["eq", "gate", "compressor", "channel_processing"]
        .into_iter()
        .map(|processor| openfader_core::input_processors::GuardedProcessorTargets {
            processor: processor.into(),
            strip_keys: (0..driver.strip_count())
                .filter(|index| applies(StripId(*index as u16), processor))
                .filter_map(|index| openfader_core::strip_key_for_index(&topology, index))
                .collect(),
        })
        .collect()
}

/// The strip metering a rack slot and its current peak, when sampled.
pub struct FxReturnMeter {
    pub key: String,
    pub label: String,
    pub level: Option<f32>,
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

/// Neutral meter taps behind the `taps` frames (sim `poll_taps` projected
/// off the sim type).
#[derive(Clone, Debug)]
pub struct TapLevels {
    pub input: f32,
    pub post: f32,
    /// `None` while the provider has no reading for this strip.
    pub gr_gate_db: Option<f32>,
    pub gr_comp_db: Option<f32>,
}

/// Group masters that can independently hold a strip muted. A provider
/// can also change member switches directly, requiring fresh observations.
#[derive(Clone, Copy, Default)]
pub struct GroupMutePolicy {
    pub mute_groups: bool,
    pub dcas: bool,
    pub refresh_members: &'static [StripKind],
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
    /// Channel gains between each recorded signal and the dynamics of its
    /// channel; None when it is recorded at an unknown place.
    pub capture_gains: Vec<Option<Vec<&'static str>>>,
    pub input_channel_names: BTreeMap<u16, String>,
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

/// The channels that hear one captured input, sent to a USB return instead.
/// The keys and the state are those of the soundcheck routes.
#[derive(Clone, Debug, PartialEq)]
pub struct InsertRoute {
    /// The output of the interface that belongs to the return, from zero.
    pub output: usize,
    /// In the order to write them. The last one switches the channel.
    pub changes: Vec<(String, i32)>,
    pub driver_state: serde_json::Value,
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
