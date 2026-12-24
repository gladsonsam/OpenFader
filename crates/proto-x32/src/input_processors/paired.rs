//! Presets on a linked pair. Which settings the mixer copies to the other side
//! depends on its link preferences, so each side is read, and written when it
//! did not follow.
use super::*;
use openfader_core::ParamUpdate;

fn row<'a>(side: &'a Value, id: &str) -> anyhow::Result<&'a Value> {
    side["rows"]
        .as_array()
        .context("Missing processor rows")?
        .iter()
        .find(|row| row["id"] == id)
        .map(|row| &row["value"])
        .context("Missing processor readback")
}

/// One snapshot of both sides. A pair that differs has no single value to
/// review.
fn compose(sides: &[Value; 2]) -> anyhow::Result<Value> {
    let [selected, peer] = sides;
    let ids = selected["rows"]
        .as_array()
        .context("Missing processor rows")?
        .iter()
        .map(|row| row["id"].as_str().context("Invalid processor row"))
        .collect::<anyhow::Result<Vec<_>>>()?;
    for id in &ids {
        ensure!(
            row(selected, id)? == row(peer, id)?,
            "The linked channels have different settings. Check both."
        );
    }
    let mut snapshot = selected.clone();
    snapshot["pair"] = json!({
        "ch": peer["ch"],
        "rows": peer["rows"],
        "shared": ids,
        "identity": {"links": peer["links"]},
    });
    Ok(snapshot)
}

impl X32Driver {
    pub fn paired_preset_field(&self, id: &str) -> bool {
        member("channel_processing", id)
            && !matches!(id, "gate_gr" | "comp_gr")
            && presentation::capabilities().contains(&id)
    }

    async fn processor_pair(
        &self,
        session: &Arc<OscSession>,
        generation: u64,
        members: [StripId; 2],
        processor: &str,
    ) -> anyhow::Result<[Value; 2]> {
        let (selected, peer) = tokio::try_join!(
            self.processor_snapshot(session, generation, members[0], processor, true),
            self.processor_snapshot(session, generation, members[1], processor, true),
        )?;
        ensure!(
            selected["links"] == peer["links"] && selected["domain"] == peer["domain"],
            "Input pair changed during capture"
        );
        // The first side can have changed while the second one was read.
        snapshot_still_observed(&selected, generation)?;
        Ok([selected, peer])
    }

    /// Set one setting on both sides of a linked pair and read both back.
    pub async fn paired_input_processor(
        &self,
        members: [StripId; 2],
        processor: &str,
        write: Option<(&str, ParamValue)>,
        expected: Option<&Value>,
        check: RecallCheck<'_>,
    ) -> anyhow::Result<(Value, Vec<ParamUpdate>)> {
        ensure!(
            crate::stereo_link::STEREO_PAIRS
                .iter()
                .any(|pair| members[0] != members[1]
                    && members.iter().all(|member| pair.contains(&member.0))),
            "Select both members of one input pair"
        );
        let session = self.session()?;
        let generation = crate::routing::generation_for_session(&session)?;
        // A capture alone takes no turn, so that no fader waits for its many
        // answers. A change meanwhile shows in it.
        let _lane = if write.is_some() {
            Some(self.writes.write().await)
        } else {
            None
        };
        self.ensure_current(&session)?;
        check()?;
        let capture = || self.processor_pair(&session, generation, members, processor);
        let before = capture().await?;
        let snapshot = compose(&before)?;
        if let Some(expected) = expected {
            ensure!(
                openfader_core::input_processors::same_capture(expected, &snapshot),
                "Processor or input pair changed. Review again."
            );
        } else {
            ensure!(
                capture().await? == before,
                "Input processor changed during capture"
            );
        }
        check()?;
        let Some((id, desired)) = write else {
            return Ok((snapshot, vec![]));
        };
        ensure!(
            expected.is_some()
                && writable(processor, id)
                && fields(members[0], processor)?.contains(&id),
            "Input setting cannot be recalled"
        );
        let wanted = value(&desired);
        let mappings = [mapping(members[0], id)?, mapping(members[1], id)?];
        let mut latest = before.clone();
        let mut attempted = false;
        let result = async {
            for (side, m) in mappings.iter().enumerate() {
                if side == 1 && *row(&latest[1], id)? == wanted {
                    // The mixer took this side along.
                    break;
                }
                let arg = m.encode(desired.clone())?;
                self.ensure_current(&session)?;
                check()?;
                for reviewed in &latest {
                    snapshot_still_observed(reviewed, generation)?;
                }
                attempted = true;
                session.send(&m.path, vec![arg]).await?;
                let mut after = capture().await?;
                if *row(&after[side], id)? != wanted {
                    // The answers can be faster than the change.
                    tokio::time::sleep(SETTLE).await;
                    after = capture().await?;
                }
                ensure!(
                    *only_changed(&before[side], &after[side], id)? == wanted,
                    "Input readback differs"
                );
                let peer = only_changed(&before[1 - side], &after[1 - side], id)?;
                ensure!(
                    *peer == wanted || side == 0 && peer == row(&before[1], id)?,
                    "The other side of the pair changed"
                );
                latest = after;
            }
            let mut reads = Vec::with_capacity(2);
            for (strip, m) in members.into_iter().zip(&mappings) {
                let (received_at, reply) = session
                    .query_received_timeout(&m.path, QUERY_TIMEOUT)
                    .await?;
                let read = m.decode(&reply)?;
                observe(generation, &reply)?;
                ensure!(value(&read) == wanted, "Input readback differs");
                reads.push(ParamUpdate {
                    strip,
                    param: id.to_owned(),
                    value: read,
                    received_at,
                });
            }
            self.ensure_current(&session)?;
            check()?;
            for confirmed in &latest {
                snapshot_still_observed(confirmed, generation)?;
            }
            Ok::<_, anyhow::Error>((compose(&latest)?, reads))
        }
        .await;
        result.map_err(|error| {
            if attempted {
                anyhow::anyhow!("Check both inputs. {error}; result uncertain")
            } else {
                error
            }
        })
    }
}
