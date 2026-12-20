//! An explicit mate is consent for one provider-reviewed input processor
//! or its combined DSP block. Routing, gain and outputs stay out of scope.
use super::*;
use anyhow::{ensure, Context, Result};
use openfader_core::ParamUpdate;

impl Engine {
    pub(super) fn processor_pair(
        &self,
        ch: u16,
        partner: &str,
        processor: &str,
    ) -> Result<[StripId; 2]> {
        let provider = self.active_drv();
        ensure!(
            matches!(processor, "eq" | "gate" | "compressor")
                || processor == "channel_processing" && provider.paired_channel_guard(),
            "Paired processor unavailable"
        );
        let mate = provider
            .stereo_pairs()
            .into_iter()
            .find(|pair| pair.contains(&ch))
            .and_then(|pair| pair.into_iter().find(|member| *member != ch))
            .context("Missing input pair")?;
        ensure!(
            self.active_strip_key(mate).as_deref() == Some(partner),
            "Stereo partner changed"
        );
        Ok([StripId(ch), StripId(mate)])
    }

    pub(super) fn processor_ownership(
        &self,
        members: &[u16],
        writer: &str,
        paired: bool,
    ) -> Result<Value> {
        // Lock acquisition updates the revision while holding locks.write().
        // Refreshing an existing hold cannot open the pair for recall.
        let locks = self.locks.read().unwrap();
        let revisions = self.lock_acquisitions.read().unwrap();
        let now = Instant::now();
        let mut state = json!({
            "writer":writer,
            "members":members,
            "locks":members.iter().map(|m| revisions.get(m).copied().unwrap_or_default()).collect::<Vec<_>>(),
        });
        let mut held = Vec::new();
        for member in members {
            if let Some(lock) = locks.get(member).filter(|l| now < l.expires_at) {
                ensure!(
                    !paired && lock.holder == writer,
                    "Unlock the inputs before recalling presets."
                );
                held.push(*member);
            }
        }
        if !held.is_empty() {
            state["held"] = json!(held);
        }
        Ok(state)
    }

    pub(super) fn processor_value<'a>(block: &'a Value, field: &str) -> Result<&'a Value> {
        let mut rows = block["rows"]
            .as_array()
            .context("Missing processor rows")?
            .iter()
            .filter(|row| row["id"] == field);
        let value = rows.next().context("Missing processor readback")?;
        ensure!(rows.next().is_none(), "Duplicate processor readback");
        value.get("value").context("Missing processor value")
    }

    pub(super) fn processor_agrees(
        &self,
        field: &str,
        actual: &ParamValue,
        requested: &Value,
    ) -> Result<bool> {
        let expected = json_to_param_value(requested)?;
        Ok(self
            .active_drv()
            .param_readback_equivalent(field, actual, &expected)
            .unwrap_or(actual == &expected))
    }

    pub(super) fn confirm_processor_pair(
        &self,
        members: [StripId; 2],
        snapshot: &Value,
        field: &str,
        requested: &Value,
        reads: Vec<ParamUpdate>,
        guard: &Value,
    ) -> Result<()> {
        ensure!(
            guard["pair"]["shared"] == snapshot["pair"]["shared"],
            "Processor sharing changed"
        );
        let shared = snapshot["pair"]["shared"]
            .as_array()
            .context("Missing shared fields")?
            .iter()
            .any(|id| id == field);
        ensure!(reads.len() == 2, "Incomplete processor readback");
        for (i, read) in reads.iter().enumerate() {
            let block = if i == 0 { snapshot } else { &snapshot["pair"] };
            let raw = param_value_json(&read.value);
            let desired = if i == 1 && !shared {
                Self::processor_value(&guard["pair"], field)?
            } else {
                requested
            };
            ensure!(
                read.strip == members[i]
                    && read.param == field
                    && block["ch"] == members[i].0
                    && Self::processor_value(block, field)? == &raw
                    && self.processor_agrees(field, &read.value, desired)?,
                "Unconfirmed processor pair. Check both inputs."
            );
        }
        self.publish_processor_values(
            field,
            &[
                (members[0].0, &reads[0].value, reads[0].received_at),
                (members[1].0, &reads[1].value, reads[1].received_at),
            ],
        )
    }

    /// A newer desk observation wins, including when it invalidates a field.
    /// Never let a stale result advance the next step of a reviewed recall.
    pub(super) fn publish_processor_values(
        &self,
        field: &str,
        reads: &[(u16, &ParamValue, Instant)],
    ) -> Result<()> {
        for &(ch, value, observed) in reads {
            self.apply_received(ch, field, value, observed, None);
        }
        let sync = self.sync_state.lock().unwrap();
        let cache = self.param_cache.read().unwrap();
        ensure!(
            reads.iter().all(|&(ch, value, observed)| {
                observed >= sync.epoch
                    && sync
                        .received
                        .get(&(ch, field.to_owned()))
                        .is_some_and(|(time, _)| *time >= observed)
                    && cache.get(&ch).and_then(|row| row.get(field))
                        == Some(&param_value_json(value))
            }),
            "Processor changed during confirmation. Check the mixer."
        );
        Ok(())
    }
}
