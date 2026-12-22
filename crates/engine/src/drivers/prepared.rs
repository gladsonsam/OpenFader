//! Reviewed operations a driver prepares and the engine applies once.
use super::*;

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
pub trait PreparedLocalGroup: Send + Sync {
    fn capture(&self) -> &openfader_core::local_group::Capture;
    async fn apply(
        &mut self,
        action: openfader_core::local_group::Action<'_>,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::local_group::Progress,
    ) -> anyhow::Result<Vec<openfader_core::local_group::Member>>;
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
pub trait PreparedGainCompensation: Send + Sync {
    fn preview(&self) -> &openfader_core::gain_compensation::Preview;
    async fn apply(
        self: Box<Self>,
        delta_db: f32,
        check: openfader_core::mix_copy::Check<'_>,
        progress: &mut openfader_core::gain_compensation::Progress,
    ) -> anyhow::Result<()>;
}
