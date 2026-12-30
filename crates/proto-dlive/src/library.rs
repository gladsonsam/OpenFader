//! The scenes of the MixRack, recalled by number.

use crate::link::Live;
use crate::models::DLIVE;
use crate::DliveDriver;
use anyhow::{bail, ensure, Context};
use openfader_core::native_library::{receipt, Check};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{sleep, Instant};

const ANSWER_LIMIT: Duration = Duration::from_secs(3);

impl DliveDriver {
    /// The scene the mixer named last, and how often it named one.
    fn scene(&self) -> Option<(Option<u16>, u64)> {
        let guard = self.session.read();
        let live = guard.as_ref().filter(|live| live.has_scenes())?;
        let state = live.state();
        (!state.ended).then_some(state.scene)
    }

    pub(crate) fn library_inventory(&self) -> Value {
        let scene = self.scene();
        let slots = 1..=scene.map_or(0, |_| DLIVE.scenes);
        json!({
            "authority": "mixer",
            "label": "Scenes",
            "connected": scene.is_some(),
            "generation": self.session.generation(),
            "revision": scene.map_or(0, |(_, count)| count),
            "complete": scene.is_some(),
            "capacity": DLIVE.scenes,
            "operations": ["inspect", "refresh", "recall"],
            "read_only_refresh": true,
            "slots": slots.map(|slot| json!({"slot": slot, "name": format!("Scene {slot}")})).collect::<Vec<_>>(),
            "current": scene.and_then(|(current, _)| current),
            "limitations": "Recall only. The mixer does not send scene names.",
        })
    }

    pub(crate) async fn library_action(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let answer = |status, text| Ok(receipt(status, text, self.library_inventory()));
        if action["op"] == "inspect" {
            return answer("confirmed", "");
        }
        ensure!(
            check() && self.library_inventory() == *expected,
            "The scenes changed. Look at the list and try again."
        );
        match action["op"].as_str() {
            Some("refresh") => return answer("confirmed", "The scene list is numbered by the mixer."),
            Some("recall") => {}
            _ => bail!("dlive: unknown scene operation"),
        }
        let slot = action["slot"].as_u64().and_then(|slot| u16::try_from(slot).ok());
        let slot = slot.filter(|slot| (1..=DLIVE.scenes).contains(slot)).context("That scene is not in the list")?;
        let (_, before) = self.scene().context("dlive: not connected")?;
        self.session.live(|live: &Live| live.recall(slot))?;
        let limit = Instant::now() + ANSWER_LIMIT;
        while Instant::now() < limit {
            sleep(Duration::from_millis(20)).await;
            match self.scene() {
                Some((current, count)) if count > before && current == Some(slot) => {
                    return answer("confirmed", "Scene recalled.");
                }
                Some(_) => {}
                None => break,
            }
        }
        answer("uncertain", "The mixer did not confirm the scene recall.")
    }
}
