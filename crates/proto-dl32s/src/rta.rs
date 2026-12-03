//! Shared analyzer ownership. Native readback revisions witness every change.
use crate::Dl32sDriver;
use openfader_core::{destinations::DestinationControl, StripId};
use std::sync::atomic::Ordering;

pub(crate) struct Lease {
    owner: String,
    generation: u64,
    original: Vec<DestinationControl>,
    selected: Vec<DestinationControl>,
}

impl Dl32sDriver {
    fn analyzer_rows(&self) -> anyhow::Result<Vec<DestinationControl>> {
        let generation = self.generation.load(Ordering::Acquire);
        let native = self
            .native
            .lock()
            .map_err(|_| anyhow::anyhow!("Analyzer cache unavailable"))?;
        anyhow::ensure!(
            native.generation == generation && native.view.connected,
            "Analyzer connection unavailable"
        );
        let rows: Vec<_> = native
            .globals
            .controls(generation)
            .into_iter()
            .filter(|row| row.target == "rta")
            .collect();
        anyhow::ensure!(
            rows.len() == 2
                && rows
                    .iter()
                    .all(|row| row.current.as_ref().is_some_and(|value| value.verified)),
            "Waiting for verified analyzer state"
        );
        Ok(rows)
    }

    async fn analyzer_write(
        &self,
        rows: &mut [DestinationControl],
        id: &str,
        value: f32,
    ) -> anyhow::Result<()> {
        let index = rows
            .iter()
            .position(|row| row.id == id)
            .ok_or_else(|| anyhow::anyhow!("Analyzer setting unavailable"))?;
        let expected = rows[index]
            .current
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Analyzer readback unavailable"))?
            .value;
        if expected == value {
            return Ok(());
        }
        let receipt = self
            .write_global_control("rta", id, value, expected, Some(rows))
            .await?
            .ok_or_else(|| anyhow::anyhow!("Analyzer write has no receipt"))?;
        rows[index] = receipt;
        Ok(())
    }

    pub(crate) async fn analyzer_target(
        &self,
        owner: &str,
        strip: Option<StripId>,
    ) -> anyhow::Result<()> {
        let mut lease = self.rta_lease.lock().await;
        let generation = self.generation.load(Ordering::Acquire);
        if lease
            .as_ref()
            .is_some_and(|old| old.generation != generation)
        {
            *lease = None;
        }
        if strip.is_none() && lease.is_none() {
            return Ok(());
        }
        if let Some(old) = lease.as_ref() {
            if !owner.is_empty() && owner != old.owner {
                anyhow::ensure!(
                    strip.is_none(),
                    "Analyzer is in use by another OpenFader client"
                );
                return Ok(());
            }
        }
        let mut rows = match self.analyzer_rows() {
            Ok(rows) => rows,
            Err(error) => {
                *lease = None;
                return Err(error);
            }
        };
        // Peer/ABA changes relinquish ownership. Never restore across them.
        if lease.as_ref().is_some_and(|old| old.selected != rows) {
            *lease = None;
        }
        let selector = match strip {
            Some(StripId(index @ 0..=31)) => Some(4000.0 + f32::from(index)),
            Some(StripId(32..=33)) => Some(5000.0),
            _ => None,
        };
        if selector.is_none() {
            if let Some(old) = lease.take() {
                // Restore enable first, then source, guarded at each step.
                for id in ["enable", "source"] {
                    let value = old
                        .original
                        .iter()
                        .find(|row| row.id == id)
                        .and_then(|row| row.current.as_ref())
                        .expect("verified original")
                        .value;
                    self.analyzer_write(&mut rows, id, value).await?;
                }
            }
            anyhow::ensure!(
                strip.is_none(),
                "Analyzer source is unavailable for this strip"
            );
            return Ok(());
        }
        anyhow::ensure!(
            !owner.is_empty(),
            "Analyzer acquisition requires a client owner"
        );
        let original = lease
            .as_ref()
            .map_or_else(|| rows.clone(), |old| old.original.clone());
        *lease = None;
        // A failed/uncertain write must not grant restoration ownership.
        self.analyzer_write(&mut rows, "source", selector.expect("checked"))
            .await?;
        self.analyzer_write(&mut rows, "enable", 1.0).await?;
        *lease = Some(Lease {
            owner: owner.into(),
            generation,
            original,
            selected: rows,
        });
        Ok(())
    }
}
