use super::*;
use crate::protocol::InputLinkChange;
use openfader_proto_xair::input_link::Review;

#[async_trait::async_trait]
impl PreparedInputLink for Review {
    fn members(&self) -> &[StripId] {
        &self.members
    }
    fn changes(&self) -> Vec<InputLinkChange> {
        self.changes
            .iter()
            .map(|change| InputLinkChange {
                key: change.key.clone(),
                field: change.field.clone(),
                label: change.label.clone(),
                before: change.before.clone(),
                after: change.after.clone(),
            })
            .collect()
    }
    async fn apply(
        self: Box<Self>,
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
        attempted: &mut bool,
    ) -> anyhow::Result<Vec<ParamUpdate>> {
        self.commit(check, attempted).await
    }
}
