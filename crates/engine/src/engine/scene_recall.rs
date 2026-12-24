//! Scene recall operations.

use super::*;
mod capture;
mod direction;
mod glide;
mod hands;
mod inserts;
mod mute_groups;
mod order;
mod output_taps;
mod presses;
mod protected;
mod retry;
mod settings;
mod surface;
use capture::{ask, moved, not_saved, unread};
use direction::Part;
pub(super) use glide::Glide;
use hands::Levels;
use mute_groups::{selected_mute_members, validate_mute_group_snapshot};
use output_taps::validate_scene_output_taps;
use presses::Muted;
pub(super) use order::{Ordered, RecallOrders};
pub(super) use presses::Presses;
pub(super) use protected::Protected;
pub(super) use settings::snapshot_control_allows;
use settings::{
    stored_monitor_from_controls, stored_rta_from_controls, validate_monitor_recall,
    validate_rta_recall,
};

// The request enters before either routing or library serialization.
// Revoking and regranting a role cannot resume an in-flight recall.
pub(super) struct SceneRecallAccess<'a> {
    pub(super) writer: &'a str,
    pub(super) policy_revision: u64,
    pub(super) generation: u64,
    pub(super) driver: String,
}

/// Locks overridden and settings left out by a completed recall.
#[derive(Default)]
pub(super) struct Recalled {
    pub(super) locks: Vec<u16>,
    pub(super) skipped: Vec<String>,
    /// Levels that still have to go their way.
    pub(super) glides: BTreeMap<u16, glide::Row>,
    /// Level and mute that each strip has to have now.
    pub(super) levels: Vec<(u16, f32, bool)>,
    /// Strips that the mixer reports at another level or mute.
    pub(super) missed: Vec<u16>,
    /// The mixer did not answer when it was asked for them.
    pub(super) unchecked: bool,
    /// Other settings that the mixer has at another value.
    pub(super) wrong: Vec<crate::protocol::SettingLeft>,
}

/// Checked by the same guard that protects each stage of the scene plan,
/// including waits between level changes and provider-owned writes.
pub(super) struct RecallProgress<'a> {
    pub(super) active: &'a (dyn Fn() -> bool + Send + Sync),
    pub(super) dispatch: AtomicBool,
}

impl Engine {
    /// Sim reads prove the applied model value. Hardware recalls remain write-ACK
    /// only: discard pre-recall proof without adding thousands of wire queries.
    async fn reconcile_scene_write(&self, strip: StripId, id: &str, value: &Value) {
        if self.active_drv().is_hardware() {
            self.evict_param_unless_fresh(strip, id, Instant::now());
        } else {
            self.refresh_param(strip, id, value).await;
        }
    }

    pub(super) fn check_scene_recall(&self, access: &SceneRecallAccess<'_>) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.session_live(&access.driver, access.generation),
            "snapshot recall interrupted: desk session changed; mixer may be partly changed"
        );
        anyhow::ensure!(
            self.policy_of(access.writer).allow_shared_change().is_ok()
                && self.recall_revision(access.writer) == Some(access.policy_revision),
            "snapshot recall interrupted: access changed; mixer may be partly changed"
        );
        anyhow::ensure!(
            !self.drv(&access.driver).scene_links_moved(),
            "A stereo link changed during the recall. Review it, then recall again"
        );
        Ok(())
    }

    fn ensure_capture_session(&self, generation: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.connection_gen.load(Ordering::Acquire) == generation
                && !self.reads_suspended.load(Ordering::Acquire),
            "desk changed during snapshot capture"
        );
        Ok(())
    }

    /// Pinned full-plane capture (r58 P2(2)): every driver read binds to
    /// `pin_driver` + `generation` — strips, routing and main alike — so a
    /// mid-capture connect cannot commit a mixed document. Per-strip
    /// fail-fast plus the commit-time barrier re-validation (see
    /// [`Engine::commit_with_capture_guard`]).
    pub(super) async fn capture_full_on(
        &self,
        number: u16,
        name: &str,
        pin_driver: &str,
        generation: u64,
    ) -> anyhow::Result<StoredScene> {
        anyhow::ensure!(
            self.glide.lock().unwrap().is_none(),
            "The levels are still moving. Save when the recall is complete"
        );
        self.capture_plane(number, name, pin_driver, generation)
            .await
            .map_err(not_saved)
    }

    async fn capture_plane(
        &self,
        number: u16,
        name: &str,
        pin_driver: &str,
        generation: u64,
    ) -> anyhow::Result<StoredScene> {
        let driver = pin_driver.to_string();
        let native_generation = self.native_control_generation.load(Ordering::Acquire);
        let native_processors =
            ask(|| self.capture_scene_native_processors(&driver, generation)).await?;
        let capture_links = ask(|| self.begin_scene_link_capture(&driver, generation)).await?;
        let topo = self.driver_topology(&driver);
        let caps = self.driver_capabilities(&driver);
        let reg = self.registry(&driver);
        let drv = self.drv(&driver);
        let desk = drv.as_ref();
        let missing = |strip: StripId, id: &str, error: anyhow::Error| {
            unread(&self.setting_name(&driver, strip, id), &error)
        };
        let mut strips = Vec::new();
        let mut routed_values = Vec::new();
        for fam in &topo {
            for s in fam.first..fam.first + fam.count {
                let strip = StripId(s as u16);
                let mut params = HashMap::new();
                let mut captured_context = std::collections::BTreeSet::new();
                // Pin provider-required identities before sampling this strip.
                // The ordinary context re-read below verifies them even if
                // no writable control was applicable to the observed source.
                for &context in drv.scene_strip_context(fam.kind) {
                    anyhow::ensure!(
                        caps.contains(&context) && drv.param_read_only(context),
                        "snapshot capture incomplete: invalid strip context {context}"
                    );
                    let value = self
                        .capture_read_param(&driver, strip, context)
                        .await
                        .map_err(|error| missing(strip, context, error))?;
                    params.insert(context.to_string(), param_value_json(&value));
                    captured_context.insert(context);
                }
                // Capture reads (see `capture_read_param`): verified proof
                // first, honest display continuity for fader/mute/name right
                // after local moves. An unreadable advertised value rejects
                // the candidate instead of committing a partial snapshot.
                let fader = self
                    .capture_read_param(&driver, strip, "fader")
                    .await
                    .map_err(|error| missing(strip, "fader", error))?;
                let mute = self
                    .capture_read_param(&driver, strip, "mute")
                    .await
                    .map_err(|error| missing(strip, "mute", error))?;
                let name_v = self
                    .capture_read_param(&driver, strip, "name")
                    .await
                    .map_err(|error| missing(strip, "name", error))?;
                anyhow::ensure!(
                    matches!(fader, ParamValue::Float(_))
                        && matches!(mute, ParamValue::Bool(_))
                        && matches!(name_v, ParamValue::Text(_)),
                    "snapshot capture incomplete: strip {s} level, mute or name unavailable"
                );
                for id in &caps {
                    if *id == "fader" || *id == "mute" || *id == "name" || drv.param_read_only(id) {
                        continue;
                    }
                    if native_processors.as_ref().is_some_and(|snapshot| {
                        openfader_core::strip_key_for_index(&topo, s).is_some_and(|key| {
                            providers::native_processors::covers(snapshot, &key, id)
                        })
                    }) {
                        continue;
                    }
                    let scoped = reg
                        .find(id)
                        .map(|def| drv.param_applies_at(def, fam, strip))
                        .unwrap_or(true);
                    if !scoped {
                        continue;
                    }
                    // Inapplicable fields must not trigger source-context reads.
                    let applies = ask(|| desk.capture_param_applicable(strip, id)).await;
                    if !applies.map_err(|error| missing(strip, id, error))? {
                        continue;
                    }
                    for context in drv.param_write_context(id) {
                        captured_context.insert(*context);
                        if !params.contains_key(*context) {
                            let value = self
                                .capture_read_param(&driver, strip, context)
                                .await
                                .map_err(|error| missing(strip, context, error))?;
                            params.insert(context.to_string(), param_value_json(&value));
                        }
                    }
                    // Pin the source and the value together. Keep this
                    // transient identity out of the saved library document.
                    if drv.route_guarded_params().contains(id) {
                        let context = ask(|| desk.scene_route_param_context(strip, id, &[], None))
                            .await
                            .map_err(|error| missing(strip, id, error))?;
                        let value = context.get(*id).ok_or_else(|| {
                            anyhow::anyhow!("snapshot capture incomplete: strip {s} {id} unavailable")
                        })?;
                        params.insert(id.to_string(), param_value_json(value));
                        routed_values.push((strip, *id, context));
                        continue;
                    }
                    let captured = match desk.capture_param_override(strip, id).await {
                        Some(Ok(value)) => Ok(value),
                        Some(Err(_)) => {
                            ask(|| async move {
                                let value = desk.capture_param_override(strip, id).await;
                                value.unwrap_or_else(|| Err(anyhow::anyhow!("setting unavailable")))
                            })
                            .await
                        }
                        None => self.capture_read_param(&driver, strip, id).await,
                    };
                    let pv = captured.map_err(|error| missing(strip, id, error))?;
                    params.insert(id.to_string(), param_value_json(&pv));
                }
                for context in captured_context {
                    let current = self
                        .capture_read_param(&driver, strip, context)
                        .await
                        .map_err(|error| missing(strip, context, error))?;
                    if params.get(context) != Some(&param_value_json(&current)) {
                        return Err(moved(&self.setting_name(&driver, strip, context)));
                    }
                }
                // Legacy documents use an empty name to mean no name capture.
                // An explicit parameter preserves a deliberately blank name.
                if matches!(&name_v, ParamValue::Text(name) if name.is_empty()) {
                    params.insert("name".to_string(), json!(""));
                }
                strips.push(StoredStrip {
                    strip: s as u16,
                    key: openfader_core::strip_key_for_index(&topo, s),
                    name: match name_v {
                        ParamValue::Text(n) => n,
                        _ => format!("{}{}", fam.name_prefix, s - fam.first + 1),
                    },
                    fader: match fader {
                        ParamValue::Float(v) => v,
                        _ => 0.0,
                    },
                    mute: matches!(mute, ParamValue::Bool(true)),
                    params,
                });
                // r58: fail fast when the desk changes mid-capture (the
                // commit barrier re-validates before publish in any case).
                anyhow::ensure!(
                    self.connection_gen.load(Ordering::Acquire) == generation,
                    "desk changed during scene capture"
                );
                anyhow::ensure!(
                    !self.reads_suspended.load(Ordering::Acquire),
                    "desk session changed during scene capture (reads suspended)"
                );
            }
        }
        // Capture from the pinned provider, never the asynchronous display cache.
        let fx = match drv.fx_flavor() {
            FxFlavor::Design => drv
                .fx_snapshot()
                .iter()
                .enumerate()
                .map(|(i, row)| StoredFx {
                    slot: (i + 1) as u8,
                    fx_type: row.fx_type.clone(),
                    on: row.on,
                    bypass: row.bypass,
                    params: fx::param_vec_to_map(&row.fx_type, &row.params),
                    insert: None,
                })
                .collect(),
            FxFlavor::Numbered => {
                let mut rows = Vec::new();
                for slot in 1..=drv.fx_slot_count() as u8 {
                    // The driver does not say why it has no answer.
                    let read_type = || async move {
                        let effect = desk.fx_type_index(slot).await;
                        effect.ok_or_else(|| anyhow::anyhow!("effect type timed out"))
                    };
                    let lost = |error| unread(&format!("effect {slot}"), &error);
                    let effect = ask(read_type).await.map_err(lost)?;
                    let fx_type = drv
                        .fx_type_name_for_slot(slot, effect)
                        .ok_or_else(|| {
                            anyhow::anyhow!("snapshot capture incomplete: FX {slot} unknown type")
                        })?
                        .to_string();
                    let count =
                        drv.fx_type_param_count_for_slot(slot, effect)
                            .ok_or_else(|| {
                                anyhow::anyhow!(
                            "snapshot capture incomplete: FX {slot} parameter count unavailable"
                        )
                            })?;
                    let mut params = BTreeMap::new();
                    for index in 0..count {
                        let read = || desk.get_fx_param_with_type(slot, index as u8, Some(effect));
                        let value = ask(read).await.map_err(|error| {
                            unread(&format!("effect {slot}, setting {}", index + 1), &error)
                        })?;
                        params.insert(format!("par{:02}", index + 1), value);
                    }
                    self.ensure_capture_session(generation)?;
                    let insert = if drv.fx_insert_supported() {
                        let enabled = ask(|| desk.get_fx_insert(slot)).await.map_err(lost)?;
                        self.ensure_capture_session(generation)?;
                        Some(StoredFxInsert {
                            provider: driver.clone(),
                            enabled,
                        })
                    } else {
                        None
                    };
                    if ask(read_type).await.map_err(lost)? != effect {
                        return Err(moved(&format!("effect {slot}")));
                    }
                    self.ensure_capture_session(generation)?;
                    // Numbered racks advertise type/params, with no on/bypass controls.
                    rows.push(StoredFx {
                        slot,
                        fx_type,
                        on: true,
                        bypass: false,
                        params,
                        insert,
                    });
                }
                rows
            }
            _ => Vec::new(),
        };
        let output_taps = ask(|| desk.read_output_taps()).await?;
        self.ensure_capture_session(generation)?;
        let routing = ask(|| self.capture_routing_on(&driver))
            .await
            .map_err(|error| unread("the routing", &error))?;
        self.ensure_capture_session(generation)?;
        if let Some(values) = &output_taps {
            validate_scene_output_taps(values, values, &routing, drv.as_ref())?;
        }
        let output_taps = output_taps.map(|values| StoredOutputTaps {
            provider: driver.clone(),
            values,
        });
        let input_routes = drv.scene_input_routes(&routing, &strips, &topo)?;
        // The captured routing must require no change to the physical
        // source that supplied each value, including its revision.
        for (strip, id, before) in routed_values {
            let changes = input_routes.as_ref()
                .and_then(|routes| routes.get(&strip.0))
                .map_or(&[][..], Vec::as_slice);
            let now = ask(|| desk.scene_route_param_context(strip, id, changes, None))
                .await
                .map_err(|error| missing(strip, id, error))?;
            if now != before {
                return Err(moved(&self.setting_name(&driver, strip, id)));
            }
        }
        let mute_groups = if drv.mute_group_snapshot_supported() {
            let mut masters = Vec::new();
            for group in 0..drv.mute_group_count() {
                let muted = ask(|| desk.get_mute_group_verified(group))
                    .await
                    .map_err(|error| unread(&format!("mute group {}", group + 1), &error))?;
                self.ensure_capture_session(generation)?;
                masters.push(muted);
            }
            let mut memberships = Vec::new();
            for family in &topo {
                if !drv.mute_group_snapshot_applies(family.kind) {
                    continue;
                }
                for index in family.first..family.first + family.count {
                    let strip = StripId(index as u16);
                    let mask = ask(|| desk.snapshot_mute_group_mask(strip))
                        .await
                        .map_err(|error| missing(strip, "mute groups", error))?;
                    self.ensure_capture_session(generation)?;
                    let key =
                        openfader_core::strip_key_for_index(&topo, index).ok_or_else(|| {
                            anyhow::anyhow!(
                                "snapshot capture incomplete: strip {index} has no stable key"
                            )
                        })?;
                    memberships.push(StoredMuteGroupMembership {
                        strip: strip.0,
                        key,
                        mask,
                    });
                }
            }
            Some(StoredMuteGroups {
                provider: driver.clone(),
                masters,
                memberships,
            })
        } else {
            None
        };
        let rta = ask(|| desk.read_rta_settings())
            .await?
            .map(|block| stored_rta_from_controls(&driver, &block))
            .transpose()?;
        let monitor = ask(|| desk.read_monitor_settings())
            .await?
            .map(|block| stored_monitor_from_controls(&driver, &block))
            .transpose()?;
        let output_eq = ask(|| self.capture_scene_output_eq(&driver, generation)).await?;
        let automix = ask(|| desk.read_automix_settings())
            .await?
            .map(|values| StoredAutomix {
                provider: driver.clone(),
                values,
            });
        self.ensure_capture_session(generation)?;
        let has_main = topo.iter().any(|family| family.kind == StripKind::Main);
        let main_fader = match ask(|| desk.get_main_fader()).await {
            Ok(level) => Some(level),
            Err(error) if has_main => return Err(unread("the main level", &error)),
            Err(_) => None,
        };
        let finish = || self.finish_scene_link_capture(&capture_links, &strips, &driver, generation);
        let link_settings = ask(finish).await?;
        if let Some(snapshot) = &native_processors {
            ask(|| {
                self.revalidate_scene_native_processors(
                    &driver,
                    generation,
                    native_generation,
                    snapshot,
                )
            })
            .await?;
        }
        Ok(StoredScene {
            number,
            name: name.to_string(),
            saved_at: now_unix(),
            main_fader,
            strips,
            fx,
            routing,
            mute_groups,
            automix,
            output_taps,
            monitor,
            rta,
            output_eq,
            link_settings,
            native_processors,
        })
    }

    #[cfg(test)]
    pub(super) async fn recall_full(
        &self,
        scene: &StoredScene,
        fade_ms: u64,
        scope: Option<&RecallScope>,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Vec<u16>> {
        let access = SceneRecallAccess {
            writer,
            policy_revision: self
                .client_policy_revision(writer)
                .ok_or_else(|| anyhow::anyhow!("Mixer client disconnected"))?,
            generation: self.connection_gen.load(Ordering::Acquire),
            driver: self.active_driver(),
        };
        self.recall_authorized(scene, fade_ms, scope, &access, out)
            .await
            .map(|done| done.locks)
    }

    /// Recall a full-plane scene: faders ride the shared fade
    /// ([`openfader_core::show::fade_strips`], same as named shows), every
    /// other param goes through `set_param` in [`safe_order_key`] order, then
    /// FX + routing + main. Locks are bypassed (show control) and reported
    /// via the returned `overrode_locks` (existing error semantics for
    /// direct writes are untouched).
    /// Scoped recall: `scope` restricts the recall to strips / param
    /// groups / globals (`None` = full plane, the historical behavior).
    /// Axes outside the scope receive no writes. Faders use the shared fade
    /// only when included; a mute-only recall applies mutes directly, and
    /// excluded mutes are suppressed in the fade adapter. Other excluded
    /// params are skipped; FX/routing/main apply only under their global.
    pub(super) async fn recall_authorized(
        &self,
        scene: &StoredScene,
        fade_ms: u64,
        scope: Option<&RecallScope>,
        access: &SceneRecallAccess<'_>,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Recalled> {
        self.recall_protected(scene, fade_ms, &Protected::within(scope), access, out)
            .await
    }

    /// The same with the strips and limits of `protected`.
    pub(super) async fn recall_protected(
        &self,
        scene: &StoredScene,
        fade_ms: u64,
        protected: &Protected,
        access: &SceneRecallAccess<'_>,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Recalled> {
        self.begin_presses();
        self.prepared.forget_undo();
        let result = self
            .recall_transaction(scene, fade_ms, protected, access, out, None)
            .await;
        if result.is_err() {
            // Some writes may have left without a confirmation.
            self.repair_dirty.store(true, Ordering::Release);
        }
        result
    }

    /// One attempt at the whole recall.
    async fn recall_pass(
        &self,
        scene: &StoredScene,
        fade_ms: u64,
        scope: Option<&RecallScope>,
        access: &SceneRecallAccess<'_>,
        out: &mut Vec<Event>,
        attempt: &retry::Attempt<'_>,
    ) -> anyhow::Result<Recalled> {
        let progress = attempt.progress;
        let protected = attempt.protected;
        let writer = access.writer;
        let driver = access.driver.clone();
        let generation = access.generation;
        let check = || {
            self.check_scene_recall(access)?;
            anyhow::ensure!(progress.is_none_or(|p| (p.active)()), "Recall stopped");
            Ok::<_, anyhow::Error>(())
        };
        check()?;
        let drv = self.drv(&driver);
        let topo = self.driver_topology(&driver);
        self.recall_presses().levels.follow(drv.follows_hands());
        let kept = match protected.any() {
            true => Some(
                self.without_protected_routes(scene, protected, drv.as_ref(), &topo)
                    .await,
            ),
            false => None,
        };
        check()?;
        // Input banks that stay can leave a gain without its preamp.
        let banks = kept.as_ref().is_some_and(|(_, banks)| *banks);
        let bank_scope = scope.filter(|_| banks).map(|scope| {
            let mut scope = scope.clone();
            scope.globals.iter_mut().for_each(|all| all.retain(|id| id != "routing"));
            scope
        });
        let scene = kept.as_ref().map_or(scene, |(kept, _)| kept);
        let fitted = drv
            .fit_scene(scene, bank_scope.as_ref().or(scope), &topo)
            .await?;
        check()?;
        let (scene, mut skipped, fitted) = match &fitted {
            Some(fit) => (&fit.scene, fit.skipped.clone(), true),
            None => (scene, Vec::new(), false),
        };
        if banks {
            skipped.push("Input banks of protected channels".to_string());
        }
        // A fitted scene may name fewer outputs than this model has. The
        // others keep their routing.
        let saved_outputs = |mut live: Vec<openfader_core::routing::OutputTapState>,
                             saved: &[openfader_core::routing::OutputTapState]| {
            if fitted {
                live.retain(|row| saved.iter().any(|s| s.target == row.target));
            }
            live
        };
        let native_processors = self
            .prepare_scene_native_processors(scene, scope, &driver, generation, writer, &topo)
            .await?;
        let mut link_settings = self
            .prepare_scene_link_settings(scene.link_settings.as_ref(), scope, &driver, &check)
            .await?;
        if let Some(settings) = &mut link_settings {
            for pair in protected.bus_pairs(&topo) {
                settings.keep_bus_pair(pair);
            }
        }
        let mut output_eq = self
            .prepare_scene_output_eq(scene.output_eq.as_ref(), scope, &driver, &check)
            .await?;
        let rta = scene
            .rta
            .as_ref()
            .filter(|r| r.provider == driver)
            .filter(|_| scope.is_none_or(|sc| sc.names_global("rta")));
        if let Some(saved) = rta {
            check()?;
            let block = drv
                .read_rta_settings()
                .await?
                .ok_or_else(|| anyhow::anyhow!("snapshot RTA settings unavailable"))?;
            check()?;
            validate_rta_recall(saved, &block)?;
        }
        let monitor = scene
            .monitor
            .as_ref()
            .filter(|m| m.provider == driver)
            .filter(|_| scope.is_none_or(|sc| sc.names_global("monitor")));
        if let Some(saved) = monitor {
            check()?;
            let block = drv
                .read_monitor_settings()
                .await?
                .ok_or_else(|| anyhow::anyhow!("snapshot monitor settings unavailable"))?;
            check()?;
            validate_monitor_recall(saved, &block)?;
        }
        let output_taps = scene
            .output_taps
            .as_ref()
            .filter(|t| t.provider == driver)
            .filter(|_| scope.is_none_or(|sc| sc.allows_global("routing")));
        if let Some(taps) = output_taps {
            check()?;
            let live = drv
                .read_output_taps()
                .await?
                .ok_or_else(|| anyhow::anyhow!("snapshot output taps unavailable"))?;
            check()?;
            let live = saved_outputs(live, &taps.values);
            validate_scene_output_taps(&taps.values, &live, &scene.routing, drv.as_ref())?;
        }
        let mut input_routes = drv.scene_input_routes(&scene.routing, &scene.strips, &topo)?;
        for (strip, changes) in input_routes.iter_mut().flatten() {
            if !protected.has(*strip) {
                continue;
            }
            let live = drv.input_route_guard(StripId(*strip)).await?;
            for change in changes {
                change.desired = live
                    .as_ref()
                    .and_then(|live| live.get(change.target)?.as_i64())
                    .and_then(|value| i32::try_from(value).ok())
                    .ok_or_else(|| anyhow::anyhow!("snapshot input route unavailable"))?;
            }
            check()?;
        }
        if let Some(groups) = scene
            .mute_groups
            .as_ref()
            .filter(|groups| groups.provider == driver)
        {
            if scope.is_none_or(|sc| sc.allows_global("mute_groups") || sc.allows_group("config")) {
                validate_mute_group_snapshot(groups, &topo, drv.as_ref())?;
            }
        }
        let resolve = |s: &StoredStrip| -> u16 {
            s.key
                .as_deref()
                .and_then(|k| openfader_core::strip_index_for_key(&topo, k))
                .map(|i| i as u16)
                .unwrap_or(s.strip)
        };
        // Strips whose key resolves on this desk recall at the resolved
        // index (desk-switch survival); key-less rows and unresolvable keys
        // fall back to the positional strip (back-compat). Scope matching
        // runs on the resolved index (`strip_keys` name the same strips).
        //
        // Recall-path provenance: no per-param readback on this path
        // (best-effort fan-out on hardware), so hardware echoes are
        // `accepted` (write ACK, no value proof). The sim model applies
        // writes to real in-memory state, so its echoes are `verified`.
        let proven = !self.active_drv().is_hardware();
        let authority = || Some(if proven { "verified" } else { "accepted" }.to_string());
        let strips: Vec<(&StoredStrip, u16)> = scene
            .strips
            .iter()
            .map(|s| (s, resolve(s)))
            .filter(|(_, r)| scope.is_none_or(|sc| sc.matches_strip(*r, &topo)))
            .collect();
        let input_links = if drv.guarded_link_writes() {
            self.prepare_scene_input_links(&driver, scene, scope, &topo, &check)
                .await?
        } else {
            Vec::new()
        };
        let membership_fields = drv.scene_membership_fields();
        let mut assignments = BTreeMap::new();
        let mut mute_masks = BTreeMap::new();
        if let Some(fields) = membership_fields {
            for (saved, index) in &strips {
                for &id in fields {
                    if scope.is_some_and(|s| !s.allows_param_for(drv.as_ref(), id)) {
                        continue;
                    }
                    if let Some(value) = saved.params.get(id) {
                        let member = value.as_bool().ok_or_else(|| anyhow::anyhow!("Invalid saved {id}"))?;
                        anyhow::ensure!(
                            assignments.insert((*index, id.to_owned()), member).is_none(),
                            "Duplicate saved assignment"
                        );
                    }
                }
            }
            if let Some(groups) = scene.mute_groups.as_ref().filter(|g| g.provider == driver) {
                for (index, member) in selected_mute_members(groups, scope, &topo)? {
                    mute_masks.insert(index, member.mask);
                }
            }
        }
        let pairs: Vec<_> = input_links.iter().map(|l| (l.pair, l.wanted)).collect();
        let memberships = if membership_fields.is_none()
            || (assignments.is_empty() && mute_masks.is_empty() && link_settings.is_none())
        {
            None
        } else {
            check()?;
            let plan = drv.review_scene_memberships(
                &assignments, &mute_masks, link_settings.as_ref().map(|s| s.wanted), &pairs,
            ).await?;
            check()?;
            Some(plan)
        };
        // Resolve bus companions before any recall writes, including scoped
        // recalls whose linked partner lies outside the selected scope.
        let mut affected_bus = std::collections::BTreeSet::new();
        let insert_fields = drv.guarded_insert_fields();
        let mut insert_values = BTreeMap::new();
        for (saved, index) in &strips {
            for &id in insert_fields {
                if scope.is_some_and(|s| !s.allows_param_for(drv.as_ref(), id)) {
                    continue;
                }
                if let Some(value) = saved.params.get(id) {
                    anyhow::ensure!(
                        insert_values.insert((*index, id.to_owned()), json_to_param_value(value)?).is_none(),
                        "Duplicate insert assignment"
                    );
                }
            }
        }
        let fx_rows = if scope.is_none_or(|sc| sc.allows_global("fx")) {
            scene.fx.as_slice()
        } else {
            &[]
        };
        Self::validate_scene_fx(fx_rows, drv.as_ref())?;
        let guarded_fx = if drv.guarded_scene_fx() { fx_rows } else { &[] };
        let inserts = if insert_values.is_empty() && guarded_fx.is_empty() {
            crate::drivers::SceneInsertReview::default()
        } else {
            check()?;
            let review = drv
                .review_scene_inserts(
                    &insert_values,
                    link_settings.as_ref().map(|s| s.wanted),
                    &pairs,
                    guarded_fx,
                )
                .await?;
            check()?;
            for (row, _) in &review.strips {
                affected_bus.extend(self.check_insert_members(row, writer)?);
            }
            review
        };
        let mut fx_members = std::collections::BTreeSet::new();
        for saved in guarded_fx {
            let guard = inserts
                .rack
                .get(&saved.slot)
                .ok_or_else(|| anyhow::anyhow!("FX scene review incomplete"))?;
            anyhow::ensure!(
                drv.fx_control_target(saved.slot).as_ref() == Some(&guard.target)
                    && !guard.members.is_empty(),
                "Invalid FX scene scope"
            );
            fx_members.insert(guard.target.clone());
            fx_members.extend(guard.members.iter().cloned());
        }
        let fx_members: Vec<_> = fx_members.into_iter().collect();
        let check_fx = || {
            check()?;
            if !fx_members.is_empty() {
                self.policy_of(writer).allow_master()?;
                self.check_solo_scope(&fx_members, writer)?;
            }
            Ok::<_, anyhow::Error>(())
        };
        check_fx()?;
        let mut bus_members = Vec::new();
        for (scene_strip, strip) in &strips {
            let is_bus = strip_is_kind(&topo, StripKind::Bus, usize::from(*strip));
            let writes = scope.is_none_or(|sc| sc.allows_param("fader") || sc.allows_param("mute"))
                || scene_strip
                    .params
                    .keys()
                    .any(|id| scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id)));
            if is_bus && writes {
                bus_members.push(drv.control_members(StripId(*strip), "fader"));
            }
        }
        // The master of a send depends on the send alone, not on the strip.
        let sends: std::collections::BTreeSet<_> = strips
            .iter()
            .flat_map(|(saved, _)| saved.params.keys())
            .filter(|id| scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id)))
            .map(|id| drv.canonical_send_field(id))
            .collect();
        let send_members = sends.iter().map(|id| self.send_master_members(&driver, id));
        let (bus_members, send_members) = futures::try_join!(
            futures::future::try_join_all(bus_members),
            futures::future::try_join_all(send_members)
        )?;
        affected_bus.extend(bus_members.iter().chain(&send_members).flatten().map(|m| m.0));
        check()?;
        // Bind send authority before any recall mutation; output link state itself
        // is not persisted by the legacy scene payload.
        let mut send_witnesses = BTreeMap::new();
        for (scene_strip, _) in &strips {
            for id in scene_strip.params.keys() {
                if scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id)) {
                    let witness = self.send_output_scope(&driver, id)?;
                    self.check_send_output_scope(&driver, &witness, writer)?;
                    send_witnesses.insert(id.clone(), witness);
                }
            }
        }
        // A gain belongs to its preamp. If this recall leaves the input as it is,
        // it must be the saved one; find out before anything is written.
        for (saved, strip) in &strips {
            let mut inputs = std::collections::BTreeSet::new();
            for id in saved.params.keys() {
                if scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id)) {
                    inputs.extend(drv.param_write_context(id).iter().copied());
                }
            }
            for &field in &inputs {
                let kept = scope.is_some_and(|sc| !sc.allows_param_for(drv.as_ref(), field));
                let Some(wanted) = saved.params.get(field).filter(|_| kept) else {
                    continue;
                };
                if drv.param_read_only(field) {
                    continue;
                }
                let now = drv.get_param(StripId(*strip), field).await?;
                if now != json_to_param_value(wanted)? {
                    return Err(super::providers::Unfit(format!(
                        "Strip {} has another input than in the scene. Recall the input source too",
                        strip + 1
                    ))
                    .into());
                }
            }
        }
        check()?;
        // Pin the value and physical source before any write. Scoped recalls
        // without routing must retain the current selector, not the saved one.
        let mut route_contexts = BTreeMap::<_, BTreeMap<_, _>>::new();
        let mut contexts = Vec::new();
        for (saved, strip) in &strips {
            for &id in drv.route_guarded_params() {
                let Some(desired) = saved.params.get(id) else { continue };
                if scope.is_some_and(|sc| !sc.allows_param_for(drv.as_ref(), id)) {
                    continue;
                }
                let changes = input_routes.as_ref()
                    .filter(|_| scope.is_none_or(|sc| sc.allows_global("routing")))
                    .and_then(|routes| routes.get(strip))
                    .map_or(&[][..], Vec::as_slice);
                let drv = &drv;
                contexts.push(async move {
                    let context = drv
                        .scene_route_param_context(StripId(*strip), id, changes, Some(desired))
                        .await?;
                    Ok::<_, anyhow::Error>((*strip, id, context))
                });
            }
        }
        check()?;
        for (strip, id, context) in futures::future::try_join_all(contexts).await? {
            anyhow::ensure!(
                !context.is_empty() && route_contexts.entry(strip).or_default().insert(id, context).is_none(),
                "Missing or duplicate source context"
            );
        }
        check()?;
        // Confirm route endpoint availability before any coupling mutation.
        // Re-read guards at each write because linking or external edits can
        // invalidate the current source context.
        if scope.is_none_or(|sc| sc.allows_global("routing")) {
            if let Some(routes) = &input_routes {
                check()?;
                let guards = futures::future::try_join_all(
                    routes.keys().map(|strip| drv.input_route_guard(StripId(*strip))),
                )
                .await?;
                check()?;
                for (changes, guard) in routes.values().zip(guards) {
                    let guard = guard
                        .ok_or_else(|| anyhow::anyhow!("snapshot input route unavailable"))?;
                    for change in changes {
                        let field = change.target;
                        let max = change.max;
                        anyhow::ensure!(
                            guard
                                .get(field)
                                .and_then(Value::as_i64)
                                .is_some_and(|v| (0..=max).contains(&v)),
                            "snapshot input route guard invalid: {field}"
                        );
                    }
                }
            }
        }
        // XR18 preamp writes affect every channel sharing that physical
        // input, including channels outside the selected recall scope.
        // Resolve affected members before the first write so lock overrides
        // are reported for the complete preamp target.
        let mut affected_preamp = std::collections::BTreeSet::new();
        let late_affected_preamp = std::sync::Mutex::new(std::collections::BTreeSet::new());
        check_fx()?;
        // Nobody can lock what the recall has begun to change. It names the
        // locks that it went over.
        affected_bus.extend(
            fx_members
                .iter()
                .filter_map(|key| openfader_core::strip_index_for_key(&topo, key))
                .map(|index| index as u16),
        );
        let same_output = |witness: &Option<(String, Option<_>, String)>| match witness {
            Some((target, relationship, family)) => {
                self.check_output_relationship_witness(&driver, target, family, relationship)
            }
            None => Ok(()),
        };
        self.end_glide().await;
        // The first provider call that may write follows. A later failure
        // cannot prove that the mixer stayed unchanged, even with no echo.
        if let Some(progress) = progress {
            progress.dispatch.store(true, Ordering::Release);
        }
        self.restore_scene_link_settings(
            link_settings.as_ref(),
            &driver,
            &check,
            &late_affected_preamp,
        )
        .await?;
        let presses = self.recall_presses();
        // Two linked buses take over the mute of one of them.
        let buses = topo.iter().find(|family| family.kind == StripKind::Bus);
        presses.copies(
            late_affected_preamp
                .lock()
                .unwrap()
                .iter()
                .copied()
                .filter(|strip| buses.is_some_and(|family| family.contains((*strip).into()))),
        );
        check()?;
        self.bind_scene_output_eq(&mut output_eq, &driver, link_settings.is_some())?;
        self.restore_scene_input_links(
            (&driver, writer),
            &input_links,
            &check,
            &topo,
            out,
        )
        .await?;
        if !drv.guarded_link_writes() {
            // Undo a stereo link before the levels and mutes. The mixer can
            // copy one side to the other when the link ends.
            for pair in drv.stereo_pairs() {
                let ends = strips.iter().any(|(saved, strip)| {
                    pair.contains(strip)
                        && saved.params.get("link").and_then(Value::as_bool) == Some(false)
                }) && scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), "link"))
                    && !pair.iter().any(|strip| protected.has(*strip));
                let left = StripId(pair[0]);
                if !ends
                    || matches!(
                        drv.get_param(left, "link").await,
                        Ok(ParamValue::Bool(false))
                    )
                {
                    continue;
                }
                check()?;
                drv.set_param(left, "link", ParamValue::Bool(false)).await?;
                late_affected_preamp.lock().unwrap().extend(pair);
            }
            check()?;
        }
        self.restore_scene_inserts(&driver, writer, &inserts.strips, &check)
            .await?;
        if scope.is_none_or(|sc| sc.allows_global("routing")) {
            if let Some(routes) = &input_routes {
                let handled = drv.restore_coupled_inputs(routes, &|members| {
                    check()?;
                    late_affected_preamp.lock().unwrap().extend(members.iter().map(|m| m.0));
                    Ok(())
                }).await?;
                for (strip, wanted) in routes {
                    if handled.contains(strip) || protected.has(*strip) {
                        continue;
                    }
                    for change in wanted {
                        let target = change.target;
                        let desired = change.desired;
                        check()?;
                        let guard = drv
                            .input_route_guard(StripId(*strip))
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("snapshot input route unavailable"))?;
                        let current = guard
                            .get(target)
                            .and_then(Value::as_i64)
                            .ok_or_else(|| anyhow::anyhow!("snapshot input route unavailable"))?;
                        if current == i64::from(desired) {
                            continue;
                        }
                        let source = change.source;
                        drv.patch_target_guarded(
                            StripId(*strip),
                            target,
                            source,
                            Some(&guard),
                            &|members| {
                                check()?;
                                late_affected_preamp
                                    .lock()
                                    .unwrap()
                                    .extend(members.iter().map(|m| m.0));
                                Ok(())
                            },
                        )
                        .await?;
                        self.apply_inbound(*strip, "_preamp_routes_dirty", &ParamValue::Bool(true));
                    }
                }
            }
        }
        let (feeds, other_routes): (Vec<_>, Vec<_>) = scene
            .routing
            .iter()
            .filter(|r| !drv.scene_input_route_target(&r.target))
            .cloned()
            .partition(|r| drv.scene_route_feeds_preamp(&r.target));
        if !feeds.is_empty() && scope.is_none_or(|sc| sc.allows_global("routing")) {
            self.recall_routing(&feeds, writer, out, &check).await?;
            check()?;
        }
        if drv.guarded_preamp_writes() {
            let mut owners = Vec::new();
            for (scene_strip, strip) in &strips {
                let has_preamp = ["gain", "phantom"].iter().any(|id| {
                    scene_strip.params.contains_key(*id)
                        && scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id))
                });
                if has_preamp {
                    owners.push(drv.control_members(StripId(*strip), "gain"));
                }
            }
            check()?;
            let owners = futures::future::try_join_all(owners).await?;
            affected_preamp.extend(owners.iter().flatten().map(|member| member.0));
        }
        // Keep the shared ramp. Guarded surfaces close first, then defer
        // opening a source until all other settings have succeeded.
        let want_fader = scope.is_none_or(|sc| sc.allows_param("fader"));
        let want_mute = scope.is_none_or(|sc| sc.allows_param("mute"));
        // A later setting can expose a strip whose earlier restore failed.
        // Keep the already accepted echoes, but never advance past a refusal.
        let setting_error = |index: u16, field: &str, error: anyhow::Error| {
            if proven {
                return error;
            }
            let key = openfader_core::strip_key_for_index(&topo, usize::from(index))
                .unwrap_or_else(|| index.to_string());
            anyhow::anyhow!(
                "Snapshot recall incomplete: 1 setting(s) failed: {key} {field}: {error}; mixer may be partly changed"
            )
        };
        let covered = |strip: u16, id: &str| {
            native_processors.as_ref().is_some_and(|snapshot| {
                openfader_core::strip_key_for_index(&topo, usize::from(strip))
                    .is_some_and(|key| providers::native_processors::covers(snapshot, &key, id))
            })
        };
        let compared = (driver.as_str(), scope, attempt.repeatable);
        let mut directions = self
            .scene_directions(drv.as_ref(), &strips, compared, &covered, &check)
            .await?;
        let louder_strips = std::mem::take(&mut directions.louder_strips);
        // The processors as the mixer has them after the recall set them.
        let live_processors =
            std::sync::OnceLock::<Option<openfader_core::native_processor::NativeProcessorSnapshot>>::new();
        // Strips that play the same preamp share its gain. The last one sets
        // it, whatever the order in which the strips finish.
        let mut preamp_owners = BTreeMap::<(i64, &str), u16>::new();
        for (s, r) in &strips {
            let Some(preamp) = drv.scene_shared_preamp(&s.params) else { continue };
            for id in ["gain", "phantom"] {
                if s.params.contains_key(id)
                    && scope.is_none_or(|sc| sc.allows_param_for(drv.as_ref(), id))
                {
                    preamp_owners.insert((preamp, id), *r);
                }
            }
        }
        // The inputs are routed now, so what plays the same one is known.
        let saved_sources: Vec<_> = scene
            .strips
            .iter()
            .map(|s| (resolve(s), s.params.contains_key("source")))
            .collect();
        let protected_sources = self
            .protected_sources(protected, &saved_sources, drv.as_ref())
            .await?;
        // After a failure the writes under way still get their confirmation,
        // and no new one starts.
        let failure = std::sync::Mutex::new(None);
        let sharers = std::sync::Mutex::new(std::collections::BTreeSet::new());
        let late_affected_bus = std::sync::Mutex::new(Vec::new());
        let echoes: Vec<_> = strips.iter().map(|_| std::sync::Mutex::new(Vec::new())).collect();
        // The two of a stereo pair stay in order. Other strips do not depend on
        // each other.
        let mut pairs = Vec::<(u16, Vec<_>)>::new();
        for ((s, r), echoes) in strips.iter().zip(&echoes) {
            let contexts = route_contexts.remove(r).unwrap_or_default();
            let row = (s, *r, contexts, echoes);
            match pairs.iter_mut().find(|(pair, _)| *pair == r / 2) {
                Some((_, rows)) => rows.push(row),
                None => pairs.push((r / 2, vec![row])),
            }
        }
        let hands = self.recall_presses();
        use futures::stream::StreamExt;
        // The params in safe order, and among them what gets louder last. Names
        // ride along unless the scope excludes them.
        let set_params = |part: Part| async {
            let part = part;
            let mut work = Vec::<futures::future::BoxFuture<'_, ()>>::new();
            for (_, pair) in &pairs {
                let pair: Vec<_> = pair.iter().collect();
                work.push(Box::pin(async {
                    let restore = async {
                        for (s, r, contexts, echoes) in pair {
                            let r = *r;
                            let preamp = drv.scene_shared_preamp(&s.params);
                            let mut ids: Vec<&String> = s.params.keys().collect();
                            ids.sort_by_key(|id| safe_order_key(id));
                            let mut ids: Vec<_> = ids.into_iter().enumerate().collect();
                            ids.sort_by_key(|(_, id)| directions.louder(r, id));
                            for (place, id) in ids {
                                if directions.part(r, id) != part {
                                    continue;
                                }
                                let key = openfader_core::strip_key_for_index(&topo, r as usize);
                                let block_in = |snapshot: &Option<openfader_core::native_processor::NativeProcessorSnapshot>| {
                                    providers::native_processors::block_of(snapshot.as_ref()?, key.as_deref()?, id)
                                        .cloned()
                                };
                                let block = block_in(&native_processors);
                                let covered = block.is_some();
                                if covered && !drv.reports_changes() {
                                    // The processor was set as a whole. Show its
                                    // settings, or read what someone changed since.
                                    if live_processors.get().is_some_and(|live| block == block_in(live)) {
                                        echoes.lock().unwrap().push((place, Event::Param {
                                            ch: r,
                                            field: id.clone(),
                                            value: s.params[id].clone(),
                                            by: Some(writer.to_string()),
                                            key: key.clone(),
                                            authority: authority(),
                                        }));
                                    } else {
                                        self.settle_read(r, id);
                                    }
                                }
                                if covered || insert_fields.contains(&id.as_str())
                                    || membership_fields.is_some_and(|ids| ids.contains(&id.as_str()))
                                {
                                    continue;
                                }
                                if drv.guarded_link_writes()
                                    && id == "link"
                                    && drv.stereo_pairs().iter().any(|pair| pair.contains(&r))
                                {
                                    continue;
                                }
                                // A scene captured on another provider (or before a field
                                // became derived/read-only) may still carry this identifier.
                                if drv.param_read_only(id) || drv.scene_param_inert(&s.params, id) {
                                    continue;
                                }
                                if scope.is_some_and(|sc| !sc.allows_param_for(self.drv(&driver).as_ref(), id)) {
                                    continue;
                                }
                                if failure.lock().unwrap().is_some() {
                                    return Ok(());
                                }
                                if preamp
                                    .and_then(|preamp| preamp_owners.get(&(preamp, id.as_str())))
                                    .is_some_and(|owner| *owner != r)
                                {
                                    sharers.lock().unwrap().insert(r);
                                    continue;
                                }
                                // An earlier attempt set it, and somebody changed it since.
                                if attempt.repeatable && drv.scene_setting_taken(StripId(r), id).await {
                                    continue;
                                }
                                let value = s.params.get(id).expect("key just listed");
                                let send_witness = send_witnesses.get(id).cloned().flatten();
                                same_output(&send_witness)?;
                                if let Some((target, Some(relationship), family)) = &send_witness {
                                    // A dormant peer record is not an alternate value for the
                                    // active canonical send. Recall only the authoritative record.
                                    if relationship.canonical_target(target, family) != Some(target.as_str()) {
                                        continue;
                                    }
                                    // Nor does a setting that the mix takes from the main mix now.
                                    if relationship.unavailable_sends.contains_key(&*drv.canonical_send_field(id)) {
                                        continue;
                                    }
                                }
                                let id = drv.canonical_send_field(id).into_owned();
                                let pv = json_to_param_value(value)?;
                                check()?;
                                let route_context = contexts.get(id.as_str()).cloned();
                                let routed = route_context.is_some();
                                let expected: BTreeMap<_, _> = route_context.unwrap_or_else(|| drv
                                    .param_write_context(&id)
                                    .iter()
                                    .filter_map(|field| {
                                        s.params
                                            .get(*field)
                                            .and_then(|v| json_to_param_value(v).ok())
                                            .map(|v| ((*field).to_string(), v))
                                    })
                                    .collect());
                                // A setting that is already right needs no review.
                                let settled = directions.settled.contains(&(r, id.clone()));
                                let send_members = if settled {
                                    Vec::new()
                                } else {
                                    self.send_master_members(&driver, &id).await?
                                };
                                // The level into a protected mix belongs to that mix.
                                let into_protected = send_members.iter().any(|member| {
                                    protected.has(member.0)
                                        && !strip_is_kind(&topo, StripKind::Main, usize::from(member.0))
                                });
                                if into_protected
                                    || (!settled
                                        && self
                                            .reaches_protected(protected, &protected_sources, s, r, &id, drv.as_ref())
                                            .await
                                            .map_err(|error| setting_error(r, &id, error))?)
                                {
                                    continue;
                                }
                                check()?;
                                same_output(&send_witness)?;
                                let stable_send = send_witness.as_ref().is_some_and(|(_, r, _)| r.is_some());
                                anyhow::ensure!(
                                    !stable_send || drv.guarded_send_writes(),
                                    "Guarded scene send dispatch unavailable"
                                );
                                // A destination can have neither a strip nor a link.
                                let has_send_master = !send_members.is_empty()
                                    || send_witness
                                        .as_ref()
                                        .is_some_and(|(_, r, family)| r.is_some() || family != "assignment");
                                let bus_param = strip_is_kind(&topo, StripKind::Bus, usize::from(r));
                                late_affected_bus.lock().unwrap().extend(send_members.into_iter().map(|m| m.0));
                                let number = match pv {
                                    ParamValue::Float(value) => Some(value),
                                    _ => None,
                                };
                                let write = async {
                                    if routed || (drv.guarded_preamp_writes()
                                        && matches!(id.as_str(), "gain" | "phantom")
                                        && !expected.is_empty())
                                        || (drv.guarded_send_writes() && has_send_master)
                                        || (drv.guarded_bus_writes() && bus_param)
                                    {
                                        drv.recall_param_guarded_checked(StripId(r), &id, pv, &expected, &|members| {
                                            check()?;
                                            same_output(&send_witness)?;
                                            for member in members.iter().chain(std::iter::once(&StripId(r))) {
                                                if send_witness
                                                    .as_ref()
                                                    .is_some_and(|(_, _, family)| family == "assignment")
                                                {
                                                    self.policy_of(writer).allow_assign(*member)?;
                                                } else {
                                                    self.policy_of(writer).allow_strip(*member)?;
                                                }
                                            }
                                            late_affected_preamp
                                                .lock()
                                                .unwrap()
                                                .extend(members.iter().map(|m| m.0));
                                            Ok(())
                                        })
                                        .await
                                    } else if expected.is_empty() {
                                        drv.set_param(StripId(r), &id, pv).await
                                    } else {
                                        drv.set_param_guarded(StripId(r), &id, pv, &expected).await
                                    }
                                };
                                // A number that somebody moves with this app stays.
                                let set = match number {
                                    Some(_) if settled => Ok(!hands.moved(&id, &[r])),
                                    Some(value) => {
                                        hands.set_unless_moved(&id, StripId(r), &[r], value, write).await
                                    }
                                    None if settled => Ok(true),
                                    None => write.await.map(|()| true),
                                };
                                if !set.map_err(|error| setting_error(r, &id, error))? {
                                    continue;
                                }
                                check()?;
                                self.reconcile_scene_write(StripId(r), &id, value).await;
                                // Somebody may move it again before the recall ends.
                                if !settled && !drv.reports_changes() {
                                    self.settle_read(r, &id);
                                }
                                // Recall-path echo: provenance per the `proven` flag above
                                // (no readback on this path).
                                echoes.lock().unwrap().push((place, Event::Param {
                                    ch: r,
                                    field: id.clone(),
                                    value: value.clone(),
                                    by: Some(writer.to_string()),
                                    key: openfader_core::strip_key_for_index(&topo, r as usize),
                                    authority: authority(),
                                }));
                            }
                            if failure.lock().unwrap().is_some() {
                                return Ok(());
                            }
                            if part == Part::Quieter
                                || s.params.contains_key("name")
                                || s.name.is_empty()
                                || scope.is_some_and(|sc| !sc.allows_param("name"))
                                || (attempt.repeatable
                                    && drv.scene_setting_taken(StripId(r), "name").await)
                            {
                                continue;
                            }
                            check()?;
                            drv.set_param(StripId(r), "name", ParamValue::Text(s.name.clone()))
                                .await
                                .map_err(|error| setting_error(r, "name", error))?;
                            check()?;
                            self.reconcile_scene_write(StripId(r), "name", &json!(s.name))
                                .await;
                            // The mixer may show another name than the stored one.
                            if !drv.reports_changes() {
                                self.settle_read(r, "name");
                            }
                            echoes.lock().unwrap().push((usize::MAX, Event::Param {
                                ch: r,
                                field: "name".to_string(),
                                value: json!(s.name),
                                by: Some(writer.to_string()),
                                key: self.active_strip_key(r),
                                authority: authority(),
                            }));
                        }
                        Ok::<_, anyhow::Error>(())
                    };
                    if let Err(error) = restore.await {
                        failure.lock().unwrap().get_or_insert(error);
                    }
                }));
            }
            futures::stream::iter(work)
                .buffer_unordered(drv.scene_strips_at_once())
                .collect::<()>()
                .await;
        };
        // In the order of the params, whatever left first.
        let collect_echoes = |out: &mut Vec<Event>| {
            for echoes in &echoes {
                let mut echoes = std::mem::take(&mut *echoes.lock().unwrap());
                echoes.sort_by_key(|(place, _)| *place);
                out.extend(echoes.into_iter().map(|(_, event)| event));
            }
        };
        let mut fade = ScopedSceneFade {
            engine: self,
            positions: BTreeMap::new(),
            input_links: None,
            recall_mutes: want_mute,
            before: BTreeMap::new(),
            driver: drv.clone(),
            check: &check,
            checked_buses: topo
                .iter()
                .filter(|family| {
                    drv.guarded_bus_writes() && family.kind == openfader_core::StripKind::Bus
                })
                .flat_map(|family| family.first..family.first + family.count)
                .map(|index| index as u16)
                .collect(),
            affected: &late_affected_preamp,
            released: &attempt.released,
            glide: attempt.glide,
            louder: louder_strips,
            glides: BTreeMap::new(),
            presses,
        };
        fade.prepare(&strips, want_fader, want_mute, scope, &topo)
            .await
            .map_err(surface::incomplete)?;
        if attempt.glide && want_fader && fade.positions.is_empty() {
            fade.choose_glides(&strips, want_mute)
                .await
                .map_err(surface::incomplete)?;
        }
        if fade.positions.is_empty() && !drv.reports_changes() {
            fade.before = fade.read_before(&strips).await?;
        }
        fade.close().await.map_err(surface::incomplete)?;
        fade.presses.copied();
        let waiting = fade.waiting(&strips).await.map_err(surface::incomplete)?;
        Box::pin(set_params(Part::Quieter)).await;
        // The clients hear of these also when the rest of the recall fails.
        collect_echoes(out);
        let refused = failure.lock().unwrap().take();
        if let Some(error) = refused {
            return Err(error);
        }
        // A main level that does not fade with the strips is set at the end.
        // One that goes down does so now.
        let lowered = scene.main_fader.filter(|_| {
            let fades = |family: &openfader_core::StripFamily| {
                family.kind == StripKind::Main
                    && strips.iter().any(|(_, index)| usize::from(*index) == family.first)
            };
            drv.reports_changes()
                && scope.is_none_or(|sc| sc.allows_global("main"))
                && !(want_fader && topo.iter().any(fades))
        });
        if let Some(level) = lowered {
            if drv.get_main_fader().await.is_ok_and(|now| level < now) {
                check()?;
                let main = topo.iter().find(|family| family.kind == StripKind::Main);
                fade.set_main(main.map(|family| family.first as u16), level)
                    .await?;
            }
        }
        if want_fader && !strips.is_empty() {
            let targets: Vec<_> = strips
                .iter()
                .map(|(s, r)| (StripId(*r), s.fader, s.mute))
                .collect();
            openfader_core::show::fade_strips(&fade, &targets, fade_ms)
                .await
                .map_err(surface::incomplete)?;
            fade.after_levels().await.map_err(surface::incomplete)?;
            fade.leave_to_hands().await.map_err(surface::incomplete)?;
        } else if fade.recall_mutes {
            for (_, r) in strips.iter().filter(|(s, _)| s.mute) {
                check()?;
                fade.write(StripId(*r), "mute", ParamValue::Bool(true))
                    .await?;
            }
        }
        if !drv.reports_changes() {
            let sent: Vec<_> = strips
                .iter()
                .map(|(s, r)| {
                    let closes = (want_mute && s.mute).then_some(true);
                    (*r, want_fader.then_some(s.fader), closes)
                })
                .collect();
            fade.confirm_sent(&sent).await.map_err(surface::incomplete)?;
        }
        // Preserve ordinary scene event order. Guarded unmute echoes must
        // wait for the corresponding physical release and final readback.
        let mut release_echoes = Vec::new();
        for (s, r) in &strips {
            let key = openfader_core::strip_key_for_index(&topo, *r as usize);
            let want_fader = want_fader && !fade.glides.contains_key(r) && !fade.by_hand(*r);
            // Somebody muted this one, or its open is not confirmed. Clients
            // keep what they show.
            let opens_last = waiting.contains(r) || (!s.mute && !fade.positions.is_empty());
            let want_mute = want_mute && (s.mute || opens_last || !fade.presses.shut(*r));
            if want_fader {
                check()?;
                self.reconcile_scene_write(StripId(*r), "fader", &json!(s.fader))
                    .await;
            }
            if want_mute && !waiting.contains(r) {
                check()?;
                self.reconcile_scene_write(StripId(*r), "mute", &json!(s.mute))
                    .await;
            }
            if want_fader {
                // Keep the normal scene provenance. Only a subset of the
                // hardware surface has the stronger final readback check.
                out.push(Event::Param {
                    ch: *r,
                    field: "fader".to_string(),
                    value: json!(s.fader),
                    by: Some(writer.to_string()),
                    key: key.clone(),
                    authority: authority(),
                });
            }
            if want_mute {
                let event = Event::Param {
                    ch: *r,
                    field: "mute".to_string(),
                    value: json!(s.mute),
                    by: Some(writer.to_string()),
                    key,
                    authority: authority(),
                };
                if opens_last {
                    release_echoes.push(event);
                } else {
                    out.push(event);
                }
            }
        }
        if let Some(snapshot) = &native_processors {
            // A recall from the library holds this lane from its start.
            let _lane = match attempt.progress {
                Some(_) => None,
                None => Some(self.native_lane.lock().await),
            };
            self.restore_scene_native_processors(snapshot, &driver, generation, writer, &topo)
                .await?;
        }
        if let Some(plan) = memberships.as_deref() {
            let updates = plan.restore_memberships(false, &|members| {
                check()?;
                late_affected_preamp.lock().unwrap().extend(members.iter().map(|m| m.0));
                Ok(())
            }).await?;
            check()?;
            for update in updates {
                if assignments.contains_key(&(update.strip.0, update.param.clone())) {
                    out.push(Event::Param {
                        ch: update.strip.0,
                        field: update.param,
                        value: param_value_json(&update.value),
                        by: Some(writer.to_string()),
                        key: self.active_strip_key(update.strip.0),
                        authority: Some("verified".into()),
                    });
                }
            }
        }
        // Somebody may have changed a processor since the recall set it.
        if native_processors.is_some() && !drv.reports_changes() {
            let live = drv.capture_native_processors(&|| check().is_ok()).await?;
            let _ = live_processors.set(live);
        }
        Box::pin(set_params(Part::Rest)).await;
        collect_echoes(out);
        affected_bus.extend(late_affected_bus.into_inner().unwrap());
        for strip in sharers.into_inner().unwrap() {
            self.apply_inbound(strip, "_preamp_dirty", &ParamValue::Bool(true));
        }
        if let Some(error) = failure.into_inner().unwrap() {
            return Err(error);
        }
        if let Some(automix) = scene.automix.as_ref().filter(|a| a.provider == driver) {
            if scope.is_none_or(|sc| sc.allows_global("automix") || sc.allows_group("config")) {
                check()?;
                let current = drv
                    .read_automix_settings()
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Automix snapshot unavailable on this mixer"))?;
                for (index, id) in ["enable_x", "enable_y", "lock_x", "lock_y"]
                    .iter()
                    .enumerate()
                {
                    if current[index] == automix.values[index] {
                        continue;
                    }
                    check()?;
                    let block: Vec<_> = drv
                        .destination_controls()
                        .into_iter()
                        .filter(|r| r.surface == "automix_settings" && r.target == "automix")
                        .collect();
                    anyhow::ensure!(
                        block.len() == 4
                            && block.iter().all(|row| !row.read_only)
                            && block[index].current.as_ref().is_some_and(|v| v.verified),
                        "Automix snapshot readback unavailable"
                    );
                    let expected = block[index].current.as_ref().unwrap().value;
                    let context = || check().is_ok();
                    drv.set_output_processor_guarded(
                        "automix",
                        id,
                        if automix.values[index] { 1.0 } else { 0.0 },
                        expected,
                        &block,
                        &context,
                    )
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Automix recall unconfirmed"))?;
                }
                check()?;
                anyhow::ensure!(
                    drv.read_automix_settings().await? == Some(automix.values),
                    "Automix recall readback changed; result uncertain"
                );
            }
        }
        // FX + routing snapshots report write failures on every provider,
        // gated on their globals; Main LR on its own global.
        if !fx_rows.is_empty() {
            self.recall_fx(fx_rows, drv.as_ref(), &inserts, &check)
                .await?;
        }
        if scope.is_none_or(|sc| sc.allows_global("routing")) {
            check()?;
            self.recall_routing(&other_routes, writer, out, &check).await?;
            check()?;
            if let Some(taps) = output_taps {
                let live = drv.read_output_taps().await?.ok_or_else(|| {
                    anyhow::anyhow!("snapshot output taps unavailable after routing recall")
                })?;
                check()?;
                let live = saved_outputs(live, &taps.values);
                validate_scene_output_taps(&taps.values, &live, &scene.routing, drv.as_ref())?;
                for saved in &taps.values {
                    let current = live.iter().find(|v| v.target == saved.target).unwrap();
                    anyhow::ensure!(
                        current.source == saved.source,
                        "snapshot output source changed for {}; mixer may be partly changed",
                        saved.target
                    );
                }
                for saved in &taps.values {
                    check()?;
                    let row = live.iter().find(|v| v.target == saved.target).unwrap();
                    let route = match drv.output_route(&saved.target) {
                        Ok(route) => route,
                        Err(_) => drv.read_output_route(&saved.target).await?,
                    };
                    anyhow::ensure!(
                        route.source == saved.source,
                        "snapshot output source changed for {}; mixer may be partly changed",
                        saved.target
                    );
                    if row.tap == saved.tap {
                        continue;
                    }
                    let descriptors: Vec<_> = drv
                        .destination_controls()
                        .into_iter()
                        .filter(|d| {
                            d.surface == "routing" && d.id == "tap" && d.target == saved.target
                        })
                        .collect();
                    anyhow::ensure!(
                        descriptors.len() == 1
                            && !descriptors[0].read_only
                            && descriptors[0]
                                .current
                                .as_ref()
                                .is_some_and(|v| v.verified && v.value == f32::from(row.tap)),
                        "snapshot output tap descriptor unavailable for {}",
                        saved.target
                    );
                    drv.set_output_tap_guarded(saved, f32::from(row.tap), &descriptors, &|| {
                        check().is_ok()
                    })
                    .await?;
                    check()?;
                }
                // Each changed target is independently checked/read back by its
                // native write. Confirm the complete final state once, including
                // targets that did not need a write.
                let confirmed = drv.read_output_taps().await?.ok_or_else(|| {
                    anyhow::anyhow!(
                        "snapshot output tap readback unavailable; mixer may be partly changed"
                    )
                })?;
                check()?;
                let confirmed = saved_outputs(confirmed, &taps.values);
                validate_scene_output_taps(&taps.values, &confirmed, &scene.routing, drv.as_ref())?;
                anyhow::ensure!(
                    taps.values.iter().all(|saved| confirmed.contains(saved)),
                    "snapshot output tap recall unconfirmed; mixer may be partly changed"
                );
            }
        }
        self.recall_scene_output_eq(&output_eq, &driver, &check, &late_affected_preamp)
            .await
            .map_err(|error| {
                anyhow::anyhow!(
                    "Snapshot output EQ recall incomplete; mixer may be partly changed: {error}"
                )
            })?;
        if let Some(saved) = rta {
            let wanted = [
                ("detector", f32::from(saved.detector)),
                ("decay", saved.decay),
            ];
            recall_output_settings(drv.as_ref(), "rta", "Analyzer", &wanted, &check, &|block| {
                validate_rta_recall(saved, block).map(drop)
            })
            .await?;
        }
        if let Some(saved) = monitor {
            let wanted: Vec<_> = saved
                .values
                .iter()
                .map(|row| (row.id.as_str(), row.value))
                .collect();
            recall_output_settings(
                drv.as_ref(),
                "monitor",
                "monitor",
                &wanted,
                &check,
                &|block| validate_monitor_recall(saved, block),
            )
            .await?;
        }
        if let Some(groups) = scene
            .mute_groups
            .as_ref()
            .filter(|groups| groups.provider == driver)
        {
            self.recall_mute_groups(
                groups,
                scope,
                &topo,
                (drv.as_ref(), memberships.as_deref()),
                &|members| {
                    check()?;
                    late_affected_preamp
                        .lock()
                        .unwrap()
                        .extend(members.iter().map(|m: &StripId| m.0));
                    Ok(())
                },
                out,
            )
            .await?;
        }
        if scope.is_none_or(|sc| sc.allows_global("main")) {
            let glides = topo.iter().any(|family| {
                let first = family.first as u16;
                family.kind == openfader_core::StripKind::Main
                    && (fade.glides.contains_key(&first) || fade.by_hand(first))
            });
            // Without reports nobody knows of a hand that came after the fade,
            // so a level that the fade has set and confirmed is not set again.
            let set = |level: f32| {
                want_fader
                    && !drv.reports_changes()
                    && strips.iter().any(|(saved, index)| {
                        hands::same(saved.fader, level)
                            && topo.iter().any(|family| {
                                family.kind == StripKind::Main && family.first == usize::from(*index)
                            })
                    })
            };
            if let Some(m) = scene.main_fader.filter(|level| !glides && !set(*level)) {
                check()?;
                let main = topo
                    .iter()
                    .find(|f| f.kind == openfader_core::StripKind::Main);
                fade.set_main(main.map(|fam| fam.first as u16), m).await?;
                if let Some(fam) = main.filter(|fam| !fade.by_hand(fam.first as u16)) {
                    check()?;
                    if !drv.reports_changes() {
                        fade.confirm_sent(&[(fam.first as u16, Some(m), None)])
                            .await
                            .map_err(surface::incomplete)?;
                    }
                    check()?;
                    self.reconcile_scene_write(StripId(fam.first as u16), "fader", &json!(m))
                        .await;
                }
            }
        }
        check()?;
        self.verify_scene_input_links(&driver, &input_links, &check)
            .await?;
        self.verify_scene_link_settings(link_settings.as_ref(), &driver, &check)
            .await?;
        let wrong = drv.confirm_scene_writes(&check).await?;
        // The main fader can have crossed a hand as well.
        fade.leave_to_hands().await.map_err(surface::incomplete)?;
        fade.finish().await.map_err(surface::incomplete)?;
        let main_level = scene
            .main_fader
            .filter(|_| scope.is_none_or(|sc| sc.allows_global("main")))
            .and_then(|level| {
                let main = topo.iter().find(|family| family.kind == StripKind::Main)?;
                Some((main.first as u16, level))
            });
        fade.open_last(&strips, &waiting, want_fader, main_level)
            .await
            .map_err(surface::incomplete)?;
        for strip in &waiting {
            if !fade.presses.shut(*strip) {
                self.reconcile_scene_write(StripId(*strip), "mute", &json!(false))
                    .await;
            }
        }
        // Clients keep the level of a hand that came after the fade.
        out.retain(|event| {
            !matches!(event, Event::Param { ch, field, .. } if field == "fader" && fade.by_hand(*ch))
        });
        let glides = std::mem::take(&mut fade.glides);
        release_echoes
            .retain(|event| !matches!(event, Event::Param { ch, .. } if fade.presses.shut(*ch)));
        out.extend(release_echoes);
        self.refresh_fx_cache().await;
        check()?;
        out.push(self.fx_message_cached());
        let mut overrode: Vec<u16> = Vec::new();
        for (_, r) in &strips {
            if let Some(holder) = self.lock_holder(*r) {
                if holder != writer && !overrode.contains(r) {
                    overrode.push(*r);
                }
            }
        }
        affected_preamp.extend(affected_bus);
        affected_preamp.extend(late_affected_preamp.into_inner().unwrap());
        affected_preamp.retain(|strip| !protected.has(*strip));
        for r in affected_preamp {
            if self.lock_holder(r).is_some_and(|holder| holder != writer) && !overrode.contains(&r)
            {
                overrode.push(r);
            }
        }
        overrode.sort_unstable();
        let mut levels: Vec<_> = strips
            .iter()
            .filter(|_| want_fader && want_mute)
            .map(|(s, r)| (*r, s.fader, s.mute))
            .collect();
        // The main level of a scene is set last.
        let main = topo
            .iter()
            .find(|family| family.kind == StripKind::Main)
            .map(|family| family.first as u16);
        if let Some(level) = scene
            .main_fader
            .filter(|_| scope.is_none_or(|sc| sc.allows_global("main")))
        {
            for row in levels.iter_mut().filter(|row| Some(row.0) == main) {
                row.1 = level;
            }
        }
        Ok(Recalled {
            locks: overrode,
            skipped,
            glides,
            levels,
            wrong: wrong
                .into_iter()
                .map(|(strip, field)| crate::protocol::SettingLeft {
                    ch: strip.map(|strip| strip.0),
                    field,
                })
                .collect(),
            ..Default::default()
        })
    }

    async fn recall_mute_groups(
        &self,
        groups: &StoredMuteGroups,
        scope: Option<&RecallScope>,
        topo: &[openfader_core::StripFamily],
        (drv, plan): (&dyn DynDriver, Option<&dyn crate::drivers::SceneMemberships>),
        check: &(dyn for<'a> Fn(&'a [StripId]) -> anyhow::Result<()> + Send + Sync),
        out: &mut Vec<Event>,
    ) -> anyhow::Result<()> {
        if scope.is_some_and(|sc| !sc.allows_global("mute_groups") && !sc.allows_group("config")) {
            return Ok(());
        }
        // Validation covers the count, masks, keys and per-family support.
        validate_mute_group_snapshot(groups, topo, drv)?;
        let count = usize::from(drv.mute_group_count());
        let members = if let Some(plan) = plan {
            for update in plan.restore_memberships(true, check).await? {
                if let Some(event) = self.group_update_event(update.strip.0, &update.param, &update.value) {
                    out.push(event);
                }
            }
            Vec::new()
        } else {
            selected_mute_members(groups, scope, topo)?
        };
        for (index, member) in members {
            check(&[])?;
            let started = Instant::now();
            drv.restore_mute_group_mask(StripId(index), member.mask, check)
                .await
                .map_err(|error| anyhow::anyhow!("snapshot recall incomplete: mute-group membership for {}: {error}; mixer may be partly changed", member.key))?;
            check(&[])?;
            for group in 0..count {
                self.retire_group_observation(index, &format!("_mg{}", group + 1), started);
                out.push(Event::MuteGroupAssign {
                    ch: index,
                    group: group as u8,
                    member: member.mask & (1 << group) != 0,
                    key: Some(member.key.clone()),
                });
            }
        }
        if scope.is_none_or(|sc| sc.allows_global("mute_groups")) {
            let presses = self.recall_presses();
            let releases = groups.masters.iter().any(|muted| !muted);
            if releases {
                for strip in presses.begin_hold() {
                    if drv.get_mute(StripId(strip)).await? {
                        presses.hold(strip);
                    }
                }
            }
            for (group, &muted) in groups.masters.iter().enumerate() {
                check(&[])?;
                // A group that somebody muted during the recall stays muted.
                let turn = match muted {
                    true => None,
                    false => match presses.turn(&[Muted::Group(group as u16)]).await {
                        None => continue,
                        turn => turn,
                    },
                };
                let started = Instant::now();
                let still = || check(&[]);
                let write = drv.restore_mute_group_master(group as u8, muted, &still);
                let written = match &turn {
                    None => Some(write.await),
                    Some(turn) => turn.run(write, presses::sends_packets(drv)).await,
                };
                drop(turn);
                // Somebody pressed it meanwhile, and that comes after this.
                let Some(written) = written else { continue };
                written.map_err(|error| {
                    anyhow::anyhow!("snapshot recall incomplete: mute group {}: {error}; mixer may be partly changed", group + 1)
                })?;
                check(&[])?;
                self.retire_group_observation(group as u16, "_mute_group", started);
                out.push(Event::MuteGroup {
                    group: group as u8,
                    muted,
                    key: Some(format!("mgroup/{:02}", group + 1)),
                });
            }
            if releases {
                self.mute_held_again(drv, check, out).await?;
            }
        }
        Ok(())
    }
}

/// Write each wanted RTA/monitor value through its guarded output processor,
/// then confirm the complete final readback.
async fn recall_output_settings(
    drv: &dyn DynDriver,
    target: &str,
    label: &str,
    wanted: &[(&str, f32)],
    check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    validate: &(dyn Fn(&[openfader_core::destinations::DestinationControl]) -> anyhow::Result<()>
          + Send
          + Sync),
) -> anyhow::Result<()> {
    let read = || async {
        if target == "rta" {
            drv.read_rta_settings().await
        } else {
            drv.read_monitor_settings().await
        }
    };
    let settled = |c: &openfader_core::destinations::DestinationControl, desired: f32| {
        c.current
            .as_ref()
            .is_some_and(|v| v.verified && (v.value - desired).abs() <= 0.00001)
    };
    for &(id, desired) in wanted {
        check()?;
        let block = read().await?.ok_or_else(|| {
            anyhow::anyhow!("snapshot {label} readback unavailable; mixer may be partly changed")
        })?;
        check()?;
        validate(&block)?;
        let current = block
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .current
            .as_ref()
            .unwrap()
            .value;
        if (current - desired).abs() <= 0.00001 {
            continue;
        }
        let receipt = drv
            .set_output_processor_guarded(target, id, desired, current, &block, &|| check().is_ok())
            .await?
            .ok_or_else(|| {
                anyhow::anyhow!("snapshot {label} recall unconfirmed; mixer may be partly changed")
            })?;
        check()?;
        anyhow::ensure!(
            receipt.target == target && receipt.id == id && settled(&receipt, desired),
            "snapshot {label} recall unconfirmed; mixer may be partly changed"
        );
    }
    let confirmed = read().await?.ok_or_else(|| {
        anyhow::anyhow!("snapshot {label} final readback unavailable; mixer may be partly changed")
    })?;
    check()?;
    validate(&confirmed)?;
    anyhow::ensure!(
        wanted
            .iter()
            .all(|&(id, desired)| confirmed.iter().any(|c| c.id == id && settled(c, desired))),
        "snapshot {label} final readback changed; mixer may be partly changed"
    );
    Ok(())
}

/// Write-through [`openfader_core::show::FadeDriver`]: numbered-scene recall
/// shares the single [`openfader_core::show::fade_strips`] implementation with
/// named-show recall (which fades through the driver blanket impl).
impl openfader_core::show::FadeDriver for Engine {
    async fn fade_set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.drv_set_mute(strip, muted).await
    }

    async fn fade_get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        // Inclusive display getter (continuity: own writes included, no proof
        // claimed), never the stale pre-write cache entry, which would
        // start a named-show fade from the wrong pre-move state.
        self.drv_get_fader(strip).await
    }

    async fn fade_set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.drv_set_fader(strip, value).await
    }

    async fn fade_may_be_muted(&self, strip: StripId) -> bool {
        self.active_drv().get_mute(strip).await.unwrap_or(true)
    }
}

/// Keep the shared fader law while suppressing excluded mute writes entirely.
/// Rewriting a sampled mute could race a console-side edit during a fade.
struct ScopedSceneFade<'a> {
    engine: &'a Engine,
    positions: BTreeMap<u16, surface::Position>,
    input_links: Option<surface::InputLinks>,
    recall_mutes: bool,
    /// Levels and mutes before the recall, of a mixer that reports no changes.
    before: BTreeMap<u16, (f32, bool)>,
    driver: Arc<dyn DynDriver>,
    check: &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync),
    checked_buses: std::collections::BTreeSet<u16>,
    affected: &'a std::sync::Mutex<std::collections::BTreeSet<u16>>,
    released: &'a AtomicBool,
    /// The levels take longer than the rest of the recall.
    glide: bool,
    /// Strips that get louder in the rest of the recall.
    louder: std::collections::BTreeSet<u16>,
    glides: BTreeMap<u16, glide::Row>,
    /// Mutes that somebody pressed since the recall began.
    presses: Arc<Presses>,
}
impl ScopedSceneFade<'_> {
    /// Whether somebody moved this fader, and the recall leaves it there.
    fn by_hand(&self, strip: u16) -> bool {
        if let Some(row) = self.positions.get(&strip) {
            self.presses.levels.share(&row.faders);
        }
        self.presses.levels.taken(strip)
    }

    async fn set_main(&self, strip: Option<u16>, level: f32) -> anyhow::Result<()> {
        let mut turn = None;
        if let Some(strip) = strip {
            turn = self.presses.levels.turn(strip, level).await;
            if turn.is_none() {
                return Ok(());
            }
        }
        let written = self.driver.set_main_fader(level).await;
        drop(turn);
        written
    }

    async fn read_before(
        &self,
        strips: &[(&StoredStrip, u16)],
    ) -> anyhow::Result<BTreeMap<u16, (f32, bool)>> {
        let reads: Vec<_> = strips
            .iter()
            .map(|(_, strip)| async move {
                let level = self.driver.get_fader(StripId(*strip));
                let muted = self.driver.get_mute(StripId(*strip));
                let (level, muted) = futures::try_join!(level, muted)?;
                self.presses.look(*strip, muted);
                Ok::<_, anyhow::Error>((*strip, (level, muted)))
            })
            .collect();
        Ok(futures::future::try_join_all(reads).await?.into_iter().collect())
    }

    async fn write(&self, strip: StripId, field: &str, value: ParamValue) -> anyhow::Result<()> {
        (self.check)()?;
        let position = self.positions.get(&strip.0);
        let level = match value {
            ParamValue::Float(level) => Some(level),
            _ => None,
        };
        if let (Some(level), Some(row)) = (level, position) {
            self.presses
                .levels
                .follow_step(&row.faders, row.start, level);
        }
        let turn = match level {
            Some(_) if self.by_hand(strip.0) => None,
            Some(level) => self.presses.levels.turn(strip.0, level).await,
            None => None,
        };
        if level.is_some() && turn.is_none() {
            // Somebody has this fader.
            return Ok(());
        }
        if self.positions.is_empty() && matches!(value, ParamValue::Bool(true)) {
            // Its linked half goes with it, and that is no hand.
            if let Some(partner) = self.engine.linked_partner(strip.0) {
                self.presses.follow(partner);
            }
        }
        let taken = || level.is_some() && self.by_hand(strip.0);
        if position.is_some() || self.checked_buses.contains(&strip.0) {
            let written = self
                .driver
                .set_param_guarded_checked(strip, field, value, &BTreeMap::new(), &|members| {
                    (self.check)()?;
                    anyhow::ensure!(!taken(), "Fader taken");
                    if let Some(row) = position {
                        row.check(self.driver.as_ref(), strip, field, members)?;
                        // A later failure can prevent final reconciliation.
                        // Never publish the pre-write value as current proof.
                        let started = Instant::now();
                        for &member in members {
                            self.engine.evict_param_unless_fresh(member, field, started);
                        }
                    }
                    self.affected
                        .lock()
                        .unwrap()
                        .extend(members.iter().map(|member| member.0));
                    Ok(())
                })
                .await;
            return if taken() { Ok(()) } else { written };
        }
        match value {
            ParamValue::Float(value) => self.driver.set_fader(strip, value).await,
            ParamValue::Bool(muted) => self.driver.set_mute(strip, muted).await,
            _ => anyhow::bail!("unsupported fade control"),
        }
    }
}
impl openfader_core::show::FadeDriver for ScopedSceneFade<'_> {
    async fn fade_set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        (self.check)()?;
        // `open_last` and `release` open the strips.
        if muted && self.recall_mutes && self.before.get(&strip.0).is_none_or(|b| !b.1) {
            self.write(strip, "mute", ParamValue::Bool(true)).await
        } else {
            Ok(())
        }
    }
    async fn fade_get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        (self.check)()?;
        if let Some(row) = self.positions.get(&strip.0) {
            return Ok(row.start);
        }
        if let Some((level, _)) = self.before.get(&strip.0) {
            return Ok(*level);
        }
        self.driver.get_fader(strip).await
    }
    async fn fade_set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        (self.check)()?;
        if self.skip_level_write(strip)
            || self.before.get(&strip.0).is_some_and(|b| b.0 == value)
        {
            return Ok(());
        }
        self.write(strip, "fader", ParamValue::Float(value)).await
    }
}
