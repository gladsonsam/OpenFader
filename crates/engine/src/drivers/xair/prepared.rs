//! X Air reviews behind the engine's prepared operations.
use super::*;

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
