//! Capture the gain of the active signal only. Shared physical sources are
//! read once and retained in the same ordered observation as the channel.
//! Line inputs and the USB player have no gain to capture.
use super::*;
use anyhow::{Context, Result};
use input_link::sample::Sample;
use std::sync::Arc;

pub(crate) async fn pin(
    model: Option<&ModelFacts>,
    session: &Arc<OscSession>,
    sample: &mut Sample,
    strips: &[StripId],
) -> Result<()> {
    let mut heads = BTreeMap::new();
    for &strip in strips {
        let ch = addrs::channel_in(strip.0, addrs::INPUT_CHANNELS)?;
        let root = format!("/ch/{ch:02}");
        let mode = sample.int(&format!("{root}/preamp/rtnsw"))?;
        if mode == 1 {
            let path = input::preamp_rtntrim(ch);
            let Some(OscType::Float(value)) = sample.values.get(&path) else {
                anyhow::bail!("Missing USB trim");
            };
            input::return_trim_db(*value)?;
            continue;
        }
        let index = sample.int(&format!("{root}/config/insrc"))?;
        if let Some(target) = (ActiveSource { mode, index }).optional_preamp(model)? {
            heads.insert(headamp::headamp_gain(target.headamp), target);
        }
    }
    let rows = heads
        .iter()
        .map(|(path, target)| {
            if target.phantom {
                // Keep both the gain and 48 V for a microphone preamp.
                (
                    input_link::sample::head(i32::from(target.headamp) - 1),
                    "fb",
                )
            } else {
                // Aux L/R have a gain leaf and no phantom power.
                (path.clone(), "f")
            }
        })
        .collect();
    sample.query(session, rows).await?;
    for (address, target) in heads {
        let value = sample.values.get(&address).context("Missing input gain")?;
        let OscType::Float(wire) = value else {
            anyhow::bail!("Invalid input gain");
        };
        native_gain_db(*wire, target.max_db)?;
    }
    Ok(())
}

/// Exact direct leaf used by one reviewed processor input. A shared
/// headamp still has one physical address regardless of the strip number.
pub(crate) struct Level {
    pub(crate) path: String,
    physical: Option<PreampTarget>,
}

impl Level {
    /// `None` when the source has no gain that this driver can read.
    pub(crate) fn new(
        model: Option<&ModelFacts>,
        strip: StripId,
        source: &ActiveSource,
    ) -> Result<Option<Self>> {
        let ch = addrs::channel_in(strip.0, addrs::INPUT_CHANNELS)?;
        let (path, physical) = if source.mode == 1 {
            (input::preamp_rtntrim(ch), None)
        } else {
            let Some(target) = source.optional_preamp(model)? else {
                return Ok(None);
            };
            (headamp::headamp_gain(target.headamp), Some(target))
        };
        Ok(Some(Self { path, physical }))
    }

    pub(crate) async fn read(&self, driver: &XAirDriver) -> Result<OscType> {
        let session = driver
            .session()
            .await?
            .as_ref()
            .context("Input disconnected")?
            .clone();
        let msg = session
            .query_timeout(&self.path, std::time::Duration::from_millis(350))
            .await?;
        anyhow::ensure!(msg.addr == self.path, "Unexpected gain reply");
        if let Some(target) = self.physical {
            target.native_value("gain", &msg)?;
        } else {
            input::return_trim_from_msg(&msg)?;
        }
        Ok(msg.args[0].clone())
    }
}
