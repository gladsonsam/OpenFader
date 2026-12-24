//! Selective local recall shares the reviewed, readback-verified input
//! path. It cannot invoke full recall, override locks or mark a whole scene
//! current. A missing identity never falls back to a positional channel.
use super::*;
use crate::protocol::{LayerScene, LayerStep};
use openfader_core::layer_action::Number;

#[derive(Clone, serde::Serialize)]
pub(super) struct Saved {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fader: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<Number>,
    pub name: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partner: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<Control>,
    #[serde(skip)]
    pub scope: SceneInput,
}

/// A linked selection always exposes both physical strips for review and
/// authorization. A shared control consumes the adjacent pair in one send.
pub(super) fn plan(actions: &[Action], saved: &BTreeMap<String, Saved>) -> Result<Vec<SceneInput>> {
    let mut plan = Vec::with_capacity(actions.len());
    for (index, action) in actions.iter().enumerate() {
        let row = saved
            .get(&action.strip)
            .ok_or_else(|| anyhow!("Scene input unavailable"))?;
        if let Some(partner) = &row.partner {
            let peer = actions
                .iter()
                .position(|a| a.strip == *partner)
                .ok_or_else(|| anyhow!("Select both linked inputs"))?;
            if row.scope.shared(action.desired.control()) {
                ensure!(
                    index.abs_diff(peer) == 1 && action.desired == actions[peer].desired,
                    "Linked targets must match in adjacent rows"
                );
            }
        }
        plan.push(row.scope.clone());
    }
    Ok(plan)
}

/// A shortcut preset cannot substitute a scene value.
pub(super) fn resolve(req: &Request, saved: &BTreeMap<String, Saved>) -> Result<Vec<Action>> {
    let mut actions = match (&req.actions, req.field, &req.strips) {
        (Some(rows), None, None) if (1..=MAX_STEPS).contains(&rows.len()) => rows
            .iter()
            .map(|row| {
                let LayerStep::Mute { strip, muted } = row else {
                    anyhow::bail!("Choose a saved scene control");
                };
                ensure!(
                    saved.get(strip).is_some_and(|s| s.muted == Some(*muted)),
                    "Selected mutes no longer match the scene"
                );
                Ok(Action {
                    strip: strip.clone(),
                    desired: Setting::Mute(*muted),
                })
            })
            .collect::<Result<Vec<_>>>()?,
        (None, Some(field), Some(keys)) if (1..=MAX_STEPS).contains(&keys.len()) => keys
            .iter()
            .map(|key| {
                let row = saved
                    .get(key)
                    .ok_or_else(|| anyhow!("Scene input unavailable"))?;
                let desired = match field {
                    Control::Mute => None,
                    Control::Fader => row.fader.clone().map(Setting::Fader),
                    Control::Pan => row.pan.clone().map(Setting::Pan),
                }
                .ok_or_else(|| anyhow!("Scene control unavailable"))?;
                Ok(Action {
                    strip: key.clone(),
                    desired,
                })
            })
            .collect::<Result<Vec<_>>>()?,
        _ => anyhow::bail!("Choose a single input control"),
    };
    let mut seen = HashSet::new();
    ensure!(
        actions.iter().all(|a| seen.insert(&a.strip)),
        "Choose distinct inputs"
    );
    // Confirm all mutes before opening any microphones. Keep scene levels
    // and pan in the reviewed order.
    actions.sort_by_key(|a| matches!(a.desired, Setting::Mute(false)));
    Ok(actions)
}

/// What a scene has for one input. None without its source.
fn saved_row(
    provider: &dyn crate::drivers::DynDriver,
    policy: &Policy,
    strip: StripId,
    saved: &StoredStrip,
    scope: SceneInput,
) -> Option<Saved> {
    let source = saved.params.get("source").and_then(Value::as_str);
    let pan = saved.params.get("pan").and_then(Value::as_f64);
    Some(Saved {
        name: saved.name.clone(),
        source: source.filter(|v| !v.is_empty())?.to_owned(),
        muted: Some(saved.mute),
        partner: None,
        shared: scope
            .pair
            .as_ref()
            .map(|pair| pair.shared.clone())
            .unwrap_or_default(),
        scope,
        fader: provider
            .layer_scene_number(Control::Fader, saved.fader)
            .filter(|v| policy.allow_fader(strip, v.value).is_ok()),
        pan: pan
            .and_then(|v| provider.layer_scene_number(Control::Pan, v as f32))
            .filter(|_| policy.allow_strip(strip).is_ok()),
    })
}

impl Engine {
    /// The unlinked inputs of a scene from this kind of mixer. The review
    /// compares the saved name and source with what the mixer has now.
    async fn named_inputs(
        &self,
        provider: &dyn crate::drivers::DynDriver,
        driver: &str,
        scene: &StoredScene,
        allowed: &BTreeMap<String, StripId>,
        policy: &Policy,
    ) -> Result<BTreeMap<String, Saved>> {
        let topo = provider.topology();
        let here = |saved: &StoredStrip| {
            let key = saved.key.as_deref();
            key.and_then(|key| openfader_core::strip_index_for_key(&topo, key))
                == Some(usize::from(saved.strip))
        };
        let elsewhere = scene
            .link_settings
            .as_ref()
            .is_some_and(|links| links.provider != driver);
        ensure!(
            !elsewhere && scene.strips.iter().all(here),
            "This scene was saved on another kind of mixer"
        );
        if allowed.is_empty() {
            return Ok(BTreeMap::new());
        }
        let inputs = |strip: &&StoredStrip| allowed.values().any(|id| id.0 == strip.strip);
        ensure!(
            scene
                .strips
                .iter()
                .filter(inputs)
                .any(|strip| strip.params.contains_key("source")),
            "This scene is from an older version. Save it again to use this"
        );
        let strips: Vec<_> = allowed.values().copied().collect();
        let unlinked = provider.independent_layer_inputs(&strips).await?;
        let pairs = provider.stereo_pairs();
        let mut choices = BTreeMap::new();
        for (key, &strip) in allowed {
            let mut rows = scene.strips.iter().filter(|row| row.strip == strip.0);
            let (Some(saved), None) = (rows.next(), rows.next()) else {
                continue;
            };
            if !unlinked.contains(&strip)
                || !remap::saved_independent(strip, &pairs, &scene.strips, &topo)
            {
                continue;
            }
            let scope = provider.layer_remap_scope(strip).await?;
            if let Some(row) = saved_row(provider, policy, strip, saved, scope) {
                choices.insert(key.clone(), row);
            }
        }
        Ok(choices)
    }

    pub(super) fn layer_scene_access(&self, writer: &str, scene: &LayerScene) -> Result<()> {
        self.policy_of(writer).allow_recall()?;
        ensure!(
            self.lib_revision.load(Ordering::Acquire) == scene.revision
                && self.lib_health.read().unwrap().state == LibraryStatus::Ready,
            "Scene library changed or unavailable"
        );
        Ok(())
    }

    /// The caller holds lib_lock through collection and, when preparing,
    /// through validation of the independent live observations.
    pub(super) async fn saved_inputs(
        &self,
        writer: &str,
        request: &Request,
        target: &LayerScene,
        allowed: &BTreeMap<String, StripId>,
    ) -> Result<BTreeMap<String, Saved>> {
        self.layer_scene_access(writer, target)?;
        let driver = request.driver.as_str();
        ensure!(
            clean_name(&target.name, "scene")? == target.name,
            "Invalid scene name"
        );
        let scene = match (target.number, target.show.as_ref()) {
            (Some(number), None) => self
                .scenes_lib
                .read()
                .unwrap()
                .get(&validate_scene_n(number)?)
                .filter(|s| s.number == number && s.name == target.name)
                .map(KeptScene::to_scene),
            (None, Some(show)) if clean_name(show, "show")? == *show => self
                .shows
                .read()
                .unwrap()
                .iter()
                .find(|s| &s.name == show)
                .and_then(|s| s.get(&target.name))
                .and_then(|s| s.full())
                .cloned(),
            _ => None,
        }
        .ok_or_else(|| anyhow!("Choose a current, full OpenFader scene"))?;
        let provider = self.drv(driver);
        let policy_of = || self.policy_of(writer);
        if provider.scene_controls_by_name() {
            let rows = self
                .named_inputs(provider.as_ref(), driver, &scene, allowed, &policy_of())
                .await?;
            self.layer_scene_access(writer, target)?;
            return Ok(rows);
        }
        let settings = scene
            .link_settings
            .as_ref()
            .filter(|s| s.provider == driver)
            .ok_or_else(|| anyhow!("Scene lacks matching mixer and link information"))?;
        let topo = provider.topology();
        // Require the provider to validate its own scene routing and the
        // corresponding active source identities before listing any inputs.
        let routes = provider
            .scene_input_routes(&scene.routing, &scene.strips, &topo)?
            .ok_or_else(|| anyhow!("Scene input sources unavailable"))?;
        if allowed.is_empty() {
            return Ok(BTreeMap::new());
        }
        // A displayed source can hide a changed, inactive selector. The
        // picker needs the provider's complete guarded routes. Preparation
        // and dispatch still take their own independent samples.
        let observed = if request.operation == "inspect" {
            ensure!(
                provider.input_patch_requires_guard(),
                "Scene input checks unavailable"
            );
            Some(
                provider
                    .input_routes_bulk()
                    .await
                    .ok_or_else(|| anyhow!("Scene input patch unavailable"))?,
            )
        } else {
            None
        };
        let remapping = request.operation == "inspect_remap" || request.remap.is_some();
        let pairs = remapping.then(|| provider.stereo_pairs());
        let strips = allowed.values().copied().collect::<Vec<_>>();
        let links = provider
            .layer_scene_links(&strips, &settings.settings)
            .await?;
        self.layer_scene_access(writer, target)?;
        let policy = policy_of();
        let mut choices = BTreeMap::new();
        for (key, strip) in allowed {
            let Some(pair) = links.get(strip) else {
                continue;
            };
            let partner = if let Some(pair) = pair {
                let Some((peer, _)) = allowed
                    .iter()
                    .find(|(_, id)| **id == pair.partner && **id != *strip)
                else {
                    continue;
                };
                Some(peer.clone())
            } else {
                None
            };
            let mut rows = scene
                .strips
                .iter()
                .filter(|s| s.strip == strip.0 || s.key.as_ref() == Some(key));
            let Some(saved) = rows.next() else {
                continue;
            };
            if saved.strip != strip.0
                || saved.key.as_ref() != Some(key)
                || rows.next().is_some()
                || !routes.contains_key(&strip.0)
                || saved.params.get("link").and_then(Value::as_bool) != Some(pair.is_some())
            {
                continue;
            }
            if pair.is_none()
                && pairs.as_ref().is_some_and(|pairs| {
                    !remap::saved_independent(*strip, pairs, &scene.strips, &topo)
                })
            {
                continue;
            }
            if scene.routing.iter().any(|r| {
                provider.scene_input_route_target(&r.target)
                    && (r.strip == strip.0 || r.key.as_ref() == Some(key))
                    && (r.strip != strip.0
                        || r.key.as_ref() != Some(key)
                        || observed.as_ref().is_some_and(|patch| {
                            !patch
                                .get(&(r.strip, r.target.clone()))
                                .is_some_and(|(_, guard)| {
                                    provider.input_route_guard_matches(
                                        &r.target, &r.group, r.index, guard,
                                    )
                                })
                        }))
            }) {
                continue;
            }
            let scope = SceneInput {
                pair: pair.clone(),
                selectors: routes[&strip.0]
                    .iter()
                    .map(|route| (route.target, route.desired))
                    .collect(),
            };
            let row = saved_row(provider.as_ref(), &policy, *strip, saved, scope);
            if let Some(row) = row {
                choices.insert(key.clone(), Saved { partner, ..row });
            }
        }
        // Keep each field only if its complete physical scope is eligible.
        // Unlike paired pan, a shared fader or mute must have one target.
        let inspected = choices.clone();
        choices.retain(|key, row| {
            let Some(partner) = &row.partner else {
                return true;
            };
            let Some(peer) = inspected.get(partner) else {
                return false;
            };
            if peer.partner.as_ref() != Some(key) || row.shared != peer.shared {
                return false;
            }
            if row.scope.shared(Control::Mute) && row.muted != peer.muted {
                row.muted = None;
            }
            if peer.fader.is_none() || row.scope.shared(Control::Fader) && row.fader != peer.fader {
                row.fader = None;
            }
            if peer.pan.is_none() || row.scope.shared(Control::Pan) && row.pan != peer.pan {
                row.pan = None;
            }
            row.muted.is_some() || row.fader.is_some() || row.pan.is_some()
        });
        Ok(choices)
    }
}
