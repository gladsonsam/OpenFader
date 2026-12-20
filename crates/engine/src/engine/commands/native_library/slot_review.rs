//! Private authority for a restricted provider slot. The public inventory
//! is shared, so its revision alone cannot identify who reviewed the slot.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(60);

#[derive(PartialEq)]
pub(super) struct Selection {
    writer: String,
    driver: String,
    epoch: u64,
    policy_revision: u64,
    slot: u64,
    generation: u64,
    revision: u64,
    last_slot: Option<u64>,
}

pub(super) struct Permit {
    selection: Selection,
    issued: Instant,
}

impl Selection {
    pub(super) fn restricted(
        writer: &str,
        driver: &str,
        epoch: u64,
        policy_revision: u64,
        action: &Value,
        inventory: &Value,
    ) -> Result<Option<Self>> {
        let Some(slot) = action["slot"].as_u64().filter(|slot| {
            inventory["restricted_slots"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["slot"] == *slot))
        }) else {
            ensure!(action["op"] != "review_slot", "Choose a protected slot");
            return Ok(None);
        };
        Ok(Some(Self {
            writer: writer.to_owned(),
            driver: driver.to_owned(),
            epoch,
            policy_revision,
            slot,
            generation: inventory["generation"]
                .as_u64()
                .context("Missing snapshot session")?,
            revision: inventory["revision"]
                .as_u64()
                .context("Missing snapshot revision")?,
            last_slot: inventory["last_slot"].as_u64(),
        }))
    }

    pub(super) fn issue(mut self, receipt: &mut Value) -> Result<Permit> {
        let inventory = &receipt["inventory"];
        let revision = inventory["revision"]
            .as_u64()
            .context("Missing snapshot revision")?;
        ensure!(
            receipt["slot_review"]["slot"] == self.slot
                && receipt["slot_review"].get("name").is_none()
                && inventory["generation"] == self.generation
                && inventory["last_slot"].as_u64() == self.last_slot
                && revision > self.revision,
            "Snapshot selection changed during review"
        );
        self.revision = revision;
        receipt["slot_review"]["valid_for_ms"] = Value::from(LIFETIME.as_millis() as u64);
        Ok(Permit {
            selection: self,
            issued: Instant::now(),
        })
    }

    pub(super) fn claim(self, active: &mut Option<Permit>) -> Result<Permit> {
        // Never let a second client consume another operator's review.
        let permit = active
            .take_if(|permit| permit.selection == self)
            .context("Review this protected slot first")?;
        ensure!(permit.current(), "Slot review expired. Review again.");
        Ok(permit)
    }
}

impl Permit {
    pub(super) fn current(&self) -> bool {
        self.issued.elapsed() < LIFETIME
    }
}
