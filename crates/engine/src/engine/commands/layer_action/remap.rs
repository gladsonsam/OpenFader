//! Single-control, per-recall remapping between independent inputs.
//! Only the saved source supplies a target value. Active input selectors
//! are observed by the provider and never taken from a public label.
use super::*;
use crate::protocol::LayerScene;

#[derive(Clone)]
pub(super) struct Origin {
    pub key: String,
    pub name: String,
    pub source: String,
}

/// Source-only members remain under the same access, ownership, link and
/// live-change guards as destinations. They never become executable rows.
#[derive(Clone)]
pub(super) struct Watch {
    pub key: String,
    pub strip: StripId,
    pub before: State,
}

#[derive(Default)]
pub(super) struct Selection {
    pub origins: BTreeMap<String, Origin>,
    pub watch: Vec<String>,
}

pub(super) fn validate(req: &Request) -> Result<()> {
    if let Some(mapping) = &req.remap {
        ensure!(
            req.operation == "prepare"
                && req.scene.is_some()
                && req.field.is_some()
                && req.actions.is_none()
                && req.strips.is_none()
                && (1..=MAX_STEPS).contains(&mapping.len())
                && mapping.iter().all(|r| !r.from.is_empty()
                    && r.from.len() <= 128
                    && !r.to.is_empty()
                    && r.to.len() <= 128
                    && r.name.len() <= 128
                    && !r.source.trim().is_empty()
                    && r.source.len() <= 256
                    && !r.name.chars().chain(r.source.chars()).any(char::is_control)),
            "Invalid scene mapping"
        );
    }

    Ok(())
}

// Validate both halves of every provider-defined pair. A missing or
// conflicting peer cannot establish that the saved input was independent.
pub(super) fn saved_independent(
    strip: StripId,
    pairs: &[[u16; 2]],
    scene: &[crate::engine::StoredStrip],
    topology: &[openfader_core::StripFamily],
) -> bool {
    for pair in pairs.iter().filter(|p| p.contains(&strip.0)) {
        for &id in pair {
            let Some(key) = strip_key_for_index(topology, usize::from(id)) else {
                return false;
            };
            let mut rows = scene
                .iter()
                .filter(|s| s.strip == id || s.key.as_ref() == Some(&key));
            let Some(row) = rows.next() else {
                return false;
            };
            if rows.next().is_some()
                || row.strip != id
                || row.key.as_ref() != Some(&key)
                || row.params.get("link").and_then(Value::as_bool) != Some(false)
            {
                return false;
            }
        }
    }
    true
}

fn independent(row: &scene::Saved) -> bool {
    row.partner.is_none() && row.shared.is_empty() && row.scope.pair.is_none()
}

fn choose<'a>(saved: &'a BTreeMap<String, scene::Saved>, key: &str) -> Result<&'a scene::Saved> {
    saved
        .get(key)
        .filter(|row| independent(row))
        .ok_or_else(|| anyhow!("Choose independent, available inputs"))
}

impl Selection {
    pub fn resolve(
        &mut self,
        req: &Request,
        saved: &BTreeMap<String, scene::Saved>,
    ) -> Result<Vec<Action>> {
        let field = req
            .field
            .ok_or_else(|| anyhow!("Choose one scene control"))?;
        let mapping = req.remap.as_deref().unwrap_or_default();
        let mut actions = Vec::with_capacity(mapping.len());
        let mut sources = HashSet::new();
        for pair in mapping {
            let source = choose(saved, &pair.from)?;
            choose(saved, &pair.to)?;
            ensure!(
                sources.insert(&pair.from) && !self.origins.contains_key(&pair.to),
                "Select distinct sources and distinct destinations"
            );
            let desired = match field {
                Control::Mute => source.muted.map(Setting::Mute),
                Control::Fader => source.fader.clone().map(Setting::Fader),
                Control::Pan => source.pan.clone().map(Setting::Pan),
            }
            .ok_or_else(|| anyhow!("Saved control unavailable"))?;
            self.origins.insert(
                pair.to.clone(),
                Origin {
                    key: pair.from.clone(),
                    name: source.name.clone(),
                    source: source.source.clone(),
                },
            );
            actions.push(Action {
                strip: pair.to.clone(),
                desired,
            });
        }
        for pair in mapping {
            if !self.origins.contains_key(&pair.from) {
                self.watch.push(pair.from.clone());
            }
        }
        // A swap uses the immutable saved values, never the previous
        // step's live result. Stable order keeps all mutes before opens.
        actions.sort_by_key(|a| matches!(a.desired, Setting::Mute(false)));
        Ok(actions)
    }

    pub fn matches(&self, req: &Request, key: &str, state: &State, saved: &scene::Saved) -> bool {
        if let Some(mapping) = &req.remap {
            let Some(pair) = mapping.iter().find(|p| p.to == key) else {
                return false;
            };
            if pair.name != state.name || pair.source != state.source {
                return false;
            }
            if !self.same_strip(key) {
                return true;
            }
        }
        saved.source == state.source && saved.name == state.name
    }

    pub fn same_strip(&self, key: &str) -> bool {
        self.origins
            .get(key)
            .is_some_and(|origin| origin.key == key)
    }
}

impl Engine {
    pub(super) async fn inspect_layer_remap(
        &self,
        req: &Request,
        writer: &str,
        scene: &LayerScene,
    ) -> Result<Value> {
        ensure!(
            self.active_driver() == req.driver
                && self.connection_gen.load(Ordering::Acquire) == req.epoch,
            "Layer session changed"
        );
        let driver = self.drv(&req.driver);
        if !driver.layer_remap_available() {
            return Ok(json!({"status":"unsupported","message":"Scene remapping unavailable"}));
        }
        let revision = self.client_policy_revision(writer);
        let inputs = self.layer_inputs(writer, req, true)?;
        let _lane = crate::engine::turn(&self.native_lane)
            .await
            .map_err(|_| anyhow!("Mixer busy"))?;
        let _routing = crate::engine::turn(&self.routing_mutation)
            .await
            .map_err(|_| anyhow!("Routing busy"))?;
        let _library = self
            .lib_lock
            .try_lock()
            .map_err(|_| anyhow!("Scene library busy"))?;
        let mut saved = self.saved_inputs(writer, req, scene, &inputs).await?;
        let mut excluded = BTreeMap::new();
        for key in inputs.keys() {
            match saved.get(key) {
                Some(row) if independent(row) => continue,
                Some(_) => excluded.insert(key, "linked"),
                None => excluded.insert(key, "unavailable"),
            };
        }
        saved.retain(|_, row| independent(row));
        let check = |dispatch: bool| {
            ensure!(!dispatch, "Inspection is read-only");
            self.layer_scene_access(writer, scene)?;
            ensure!(
                revision.is_some()
                    && self.client_policy_revision(writer) == revision
                    && self.layer_inputs(writer, req, true)? == inputs,
                "Input access changed"
            );
            Ok(())
        };
        check(false)?;
        let mut destinations = BTreeMap::new();
        let keys = saved.keys().collect::<Vec<_>>();
        for chunk in keys.chunks(MAX_STEPS) {
            let ids = chunk.iter().map(|k| inputs[*k]).collect::<Vec<_>>();
            // Independent controls have their own fresh link, name and
            // route observations. Do not expose the private selector state.
            let live = driver
                .layer_controls(&vec![Control::Mute; ids.len()], &ids, None, None, &check)
                .await?;
            ensure!(live.len() == chunk.len(), "Incomplete input inspection");
            for (key, row) in chunk.iter().zip(live) {
                destinations.insert(
                    key,
                    json!({"name":row.state.name, "source":row.state.source}),
                );
            }
        }
        check(false)?;
        Ok(json!({
            "status":"available","scene":scene,"max_steps":MAX_STEPS.min(saved.len()),
            "saved":saved, "destinations":destinations, "excluded":excluded
        }))
    }
}
