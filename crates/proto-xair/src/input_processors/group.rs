//! Single-use temporary dynamics group. Reuse the complete independent
//! input capture, including its raw link, routing and revision witnesses.
mod signal;
use super::*;
use anyhow::{ensure, Context, Result};
use std::sync::Arc;

pub struct GroupInput {
    driver: Arc<XAirDriver>,
    generation: u64,
    layout: Layout<'static>,
    index: usize,
    capture: Capture,
    signal: Option<signal::Signal>,
}

impl XAirDriver {
    pub fn processor_group_fields(&self) -> &'static [&'static str] {
        if self.known_model() && self.channel_processing_guard() {
            &["comp_thr", "gate_thr"]
        } else {
            &[]
        }
    }

    pub async fn review_processor_input(
        self: Arc<Self>,
        strip: StripId,
        field: &str,
        check: RecallCheck<'_>,
    ) -> Result<GroupInput> {
        ensure!(
            self.processor_group_fields().contains(&field)
                && strip_root(strip.0)?.0 == StripKind::In,
            "Unsupported input setting"
        );
        let generation = self.connection_generation.load(Ordering::Acquire);
        let layout = Layout::new(&self, strip, "channel_processing", false)?;
        let index = layout
            .fields
            .iter()
            .position(|(id, _)| *id == field)
            .context("Processor setting unavailable")?;
        let (capture, _) = self
            .guarded_capture(strip, layout.processor, None, None, check, None)
            .await?;
        let source = capture.active_input.as_ref().context("No input source")?;
        let signal = signal::Signal::capture(&self, generation, strip, source).await?;
        check()?;
        let input = GroupInput {
            driver: self,
            generation,
            layout,
            index,
            capture,
            signal,
        };
        input.current()?;
        Ok(input)
    }
}

impl GroupInput {
    fn signal_current(&self) -> Result<()> {
        match &self.signal {
            Some(signal) => signal.current(&self.driver, self.generation),
            None => Ok(()),
        }
    }

    async fn signal_recheck(&self) -> Result<()> {
        match &self.signal {
            Some(signal) => signal.recheck(&self.driver, self.generation).await,
            None => Ok(()),
        }
    }

    /// Also used inside the socket guard for a different member. This only
    /// drains ordered observations, never starts another mixer operation.
    pub fn current(&self) -> Result<f32> {
        let field = self.layout.fields[self.index].0;
        self.signal_current()?;
        ensure!(
            self.generation == self.driver.connection_generation.load(Ordering::Acquire)
                && self.driver.processor_group_fields().contains(&field)
                && self
                    .driver
                    .processor_stamp(self.generation, &self.layout, None)?
                    == self.capture.stamp,
            "Input processor or source changed"
        );
        let ParamValue::Float(db) = self.capture.values[self.index] else {
            anyhow::bail!("Missing threshold")
        };
        ensure!(
            processor_steps::scale(field)
                .and_then(|grid| grid.exact_wire(field, db))
                .is_some(),
            "Invalid threshold step"
        );
        Ok(db)
    }

    pub async fn recheck(&self, check: RecallCheck<'_>) -> Result<()> {
        self.current()?;
        check()?;
        self.signal_recheck().await?;
        self.driver
            .guarded_capture(
                self.layout.strip,
                self.layout.processor,
                None,
                Some(&self.capture.snapshot),
                check,
                None,
            )
            .await?;
        self.current()?;
        Ok(())
    }

    pub async fn move_to(
        &mut self,
        db: f32,
        check: RecallCheck<'_>,
        before_dispatch: RecallCheck<'_>,
    ) -> Result<Instant> {
        let field = self.layout.fields[self.index].0;
        let before = self.current()?;
        ensure!(
            self.driver.processor_matches(field, before, db) == Some(false),
            "Choose a different threshold step"
        );
        check()?;
        self.signal_recheck().await?;
        let admit = || {
            self.signal_current()?;
            before_dispatch()
        };
        let (after, observed) = self
            .driver
            .guarded_capture(
                self.layout.strip,
                self.layout.processor,
                Some((field, ParamValue::Float(db))),
                Some(&self.capture.snapshot),
                check,
                Some(&admit),
            )
            .await?;
        self.capture = after;
        self.signal_recheck().await?;
        self.current()?;
        Ok(observed)
    }
}
