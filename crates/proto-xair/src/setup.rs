//! Reviewed setup actions of the connected console.
use super::*;
use anyhow::{bail, Result};
use openfader_core::setup_action::*;
use std::sync::Arc;

fn action(id: &str, group: &str, label: &str, editable: bool) -> SetupAction {
    SetupAction {
        id: id.into(),
        group: group.into(),
        label: label.into(),
        editable,
        unavailable: None,
    }
}

impl XAirDriver {
    pub fn setup_actions(&self) -> Vec<SetupAction> {
        let mut actions = Vec::new();
        // Other firmware keeps the plain link switch.
        if self.supports_bus_link_review() {
            actions.push(action("bus_link", "Bus links", "Link buses", false));
        }
        actions
    }

    pub async fn read_setup(&self, action: &str) -> Result<Vec<SetupField>> {
        bail!("Nothing to read for {action}")
    }

    pub async fn prepare_setup(
        self: Arc<Self>,
        action: &str,
        values: &Values,
        check: Check<'_>,
    ) -> Result<Box<dyn PreparedSetup>> {
        Ok(match action {
            "bus_link" => Box::new(self.review_bus_link(values, check).await?),
            _ => bail!("Setup action unavailable"),
        })
    }
}
