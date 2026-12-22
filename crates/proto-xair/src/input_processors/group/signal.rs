//! Reuse the processor history's ordered receive cursor. Each member
//! holds only the gain or trim of its own active source. Without either, the
//! caller's own check of the source selectors is enough.
use super::*;
use preamp::signal::Level;

pub(super) struct Signal {
    level: Level,
    value: OscType,
    revision: u64,
}

fn revision(
    driver: &XAirDriver,
    generation: u64,
    path: &str,
    expected: Option<&OscType>,
) -> Result<u64> {
    let mut state = driver.processor_history.lock().unwrap();
    let history = state
        .as_mut()
        .filter(|h| h.generation == generation)
        .context("Input disconnected")?;
    history.drain()?;
    if expected.is_none() {
        let (root, _) = path.rsplit_once('/').context("Unknown input gain")?;
        history.groups.insert(root.into());
        history.strict_groups.insert(root.into());
        history.paths.entry(path.into()).or_default();
    }
    let cell = history.paths.get(path).context("Missing input gain")?;
    if expected.is_some() {
        ensure!(cell.raw.as_ref() == expected, "Input gain changed");
    }
    Ok(cell.revision)
}

impl Signal {
    pub(super) async fn capture(
        driver: &XAirDriver,
        generation: u64,
        strip: StripId,
        source: &preamp::ActiveSource,
    ) -> Result<Option<Self>> {
        let Some(level) = Level::new(driver.model_facts(), strip, source)? else {
            return Ok(None);
        };
        let before = revision(driver, generation, &level.path, None)?;
        let value = level.read(driver).await?;
        let revision = revision(driver, generation, &level.path, Some(&value))?;
        ensure!(revision.wrapping_sub(before) <= 1, "Input gain changed");
        Ok(Some(Self {
            level,
            value,
            revision,
        }))
    }

    pub(super) fn current(&self, driver: &XAirDriver, generation: u64) -> Result<()> {
        ensure!(
            revision(driver, generation, &self.level.path, Some(&self.value))? == self.revision,
            "Input gain changed"
        );
        Ok(())
    }

    pub(super) async fn recheck(&self, driver: &XAirDriver, generation: u64) -> Result<()> {
        ensure!(
            self.level.read(driver).await? == self.value,
            "Input gain changed"
        );
        self.current(driver, generation)
    }
}

impl XAirDriver {
    /// A pull can be the first use of this driver's ordered processor
    /// history. Keep the active gain revision private to the live capture.
    /// `None` when the source has no gain or trim.
    pub(crate) async fn reviewed_input_level(
        &self,
        session: &OscSession,
        generation: u64,
        strip: StripId,
        source: &preamp::ActiveSource,
    ) -> Result<Option<(String, u64, u32)>> {
        {
            let mut state = self.processor_history.lock().unwrap();
            ensure!(
                self.connection_generation.load(Ordering::Acquire) == generation,
                "Mixer changed"
            );
            if state.as_ref().is_none_or(|h| h.generation != generation) {
                *state = Some(History::new(session, generation));
            }
        }
        let Some(signal) = Signal::capture(self, generation, strip, source).await? else {
            return Ok(None);
        };
        let OscType::Float(raw) = signal.value else {
            anyhow::bail!("Missing input level");
        };
        Ok(Some((signal.level.path, signal.revision, raw.to_bits())))
    }
}
