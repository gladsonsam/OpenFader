//! One reviewed full recall. A delayed command cannot select a replacement
//! scene by number or name. Completion is unicast to the requesting client.

use super::*;
use crate::protocol::{LayerScene, LocalRecallCommand, LocalRecallStatus};
use anyhow::{anyhow, ensure, Context, Result};
use scene_recall::{RecallProgress, Recalled, SceneRecallAccess};

impl Engine {
    /// The caller retains lib_lock through publication of the current slot.
    fn reviewed_scene(
        &self,
        target: &LayerScene,
        driver: &str,
    ) -> Result<(StoredScene, HashSet<usize>)> {
        self.ensure_library_writable(false)?;
        ensure!(
            target.revision == self.lib_revision.load(Ordering::Acquire),
            "Scene library changed. Review again."
        );
        ensure!(
            clean_name(&target.name, "scene")? == target.name,
            "Invalid scene name"
        );
        let saved = match (target.number, target.show.as_deref()) {
            (Some(number), None) => self
                .scenes_lib
                .read()
                .unwrap()
                .get(&validate_scene_n(number)?)
                .filter(|s| s.number == number && s.name == target.name)
                .cloned()
                .ok_or_else(|| anyhow!("Snapshot changed. Review again."))?,
            (None, Some(show)) if clean_name(show, "show")? == show => {
                self.named_recall_scene(show, &target.name)?
            }
            _ => anyhow::bail!("Choose one snapshot or named scene"),
        };

        // Full recall must not silently omit provider-owned blocks or
        // retarget an unrecognised stable key to its old numeric position.
        let providers = [
            saved.mute_groups.as_ref().map(|b| &b.provider),
            saved.automix.as_ref().map(|b| &b.provider),
            saved.output_taps.as_ref().map(|b| &b.provider),
            saved.monitor.as_ref().map(|b| &b.provider),
            saved.rta.as_ref().map(|b| &b.provider),
            saved.output_eq.as_ref().map(|b| &b.provider),
            saved.link_settings.as_ref().map(|b| &b.provider),
        ];
        ensure!(
            providers.into_iter().flatten().all(|p| p == driver),
            "Scene belongs to a different mixer profile"
        );
        let topology = self.driver_topology(driver);
        let count = self.driver_strips(driver);
        let resolve = |key: Option<&str>, position: u16| -> Result<usize> {
            let index = match key {
                Some(key) => openfader_core::strip_index_for_key(&topology, key)
                    .ok_or_else(|| anyhow!("Saved strip unavailable"))?,
                None => usize::from(position),
            };
            ensure!(index < count, "Saved strip out of range");
            Ok(index)
        };
        let mut seen = HashSet::new();
        for strip in &saved.strips {
            ensure!(
                seen.insert(resolve(strip.key.as_deref(), strip.strip)?),
                "Duplicate scene strip"
            );
        }
        let planes = self.drv(driver).routing_planes();
        ensure!(
            saved.routing.is_empty() || !planes.is_empty(),
            "Scene routing unavailable"
        );
        for row in &saved.routing {
            if !planes
                .iter()
                .flat_map(|p| &p.destinations)
                .any(|d| d.output && d.id == row.target)
            {
                ensure!(
                    !row.target.starts_with("output/"),
                    "Saved output unavailable"
                );
                resolve(row.key.as_deref(), row.strip)?;
            }
        }
        if saved.main_fader.is_some() {
            seen.extend(
                topology
                    .iter()
                    .filter(|family| family.kind == openfader_core::StripKind::Main)
                    .map(|family| family.first),
            );
        }
        Ok((saved, seen))
    }

    /// A stopped fade may have moved levels without reaching its final
    /// per-strip echo. Retire pre-fade proof even for clients attaching now,
    /// then promote the affected levels ahead of the strip-major repair.
    fn repair_interrupted_fade(
        &self,
        req: &LocalRecallCommand,
        strips: &HashSet<usize>,
        out: &mut Vec<Event>,
    ) {
        let keys = self
            .core_poll_list(&req.driver)
            .into_iter()
            .filter(|(ch, field)| {
                strips.contains(&usize::from(*ch)) && matches!(*field, "fader" | "mute")
            })
            .collect::<Vec<_>>();
        let mut sync = self.sync_state.lock().unwrap();
        if req.epoch != self.connection_gen.load(Ordering::Acquire) {
            return;
        }
        let mut invalidated = BTreeMap::<u16, Vec<String>>::new();
        let barrier = Instant::now();
        {
            let mut cache = self.param_cache.write().unwrap();
            for &(ch, field) in &keys {
                sync.revision += 1;
                let revision = sync.revision;
                sync.received
                    .insert((ch, field.to_owned()), (barrier, revision));
                if let Some(row) = cache.get_mut(&ch) {
                    row.remove(field);
                }
                invalidated.entry(ch).or_default().push(field.to_owned());
            }
        }
        // Reuse the ordinary provider query budget. A late pre-stop read
        // cannot reassert a cached value across the barrier above.
        {
            let mut queue = self.focus_queue.write().unwrap();
            queue.retain(|(driver, ch, field, _)| {
                *driver != req.driver
                    || !invalidated
                        .get(ch)
                        .is_some_and(|fields| fields.contains(field))
            });
            for &(ch, field) in keys.iter().rev() {
                queue.push_front((req.driver.clone(), ch, field.to_owned(), String::new()));
            }
        }
        out.retain(|event| {
            !matches!(event,
                Event::Param { ch, field, .. }
                    if invalidated.get(ch).is_some_and(|fields| fields.contains(field))
            )
        });
        for (ch, fields) in invalidated {
            self.broadcast(Event::ParamInvalidated { ch, fields });
        }
        self.repair_dirty.store(true, Ordering::Release);
    }

    pub(super) async fn apply_local_recall(
        &self,
        req: LocalRecallCommand,
        writer: &str,
        policy_revision: u64,
        out: &mut Vec<Event>,
    ) -> Event {
        let access = SceneRecallAccess {
            writer,
            policy_revision,
            generation: req.epoch,
            driver: req.driver.clone(),
        };
        let active = || self.native_access(writer, &req.driver, req.epoch, &req.request_id, false);
        let progress = RecallProgress {
            active: &active,
            dispatch: AtomicBool::new(false),
        };
        let mut revision = self.lib_revision.load(Ordering::Acquire);
        let result: Result<Recalled> = async {
            self.policy_of(writer).allow_recall()?;
            self.check_scene_recall(&access)
                .context("Mixer or access changed. Review again.")?;
            ensure!(
                self.reserve_native_request(writer, req.epoch, &req.request_id),
                "Duplicate or unavailable recall request. Check the mixer."
            );
            ensure!(active(), "Recall stopped");
            // Same non-queuing order as selective recall. Decline while a
            // copy, soundcheck or library mutation owns a required lane.
            let _native = self
                .native_lane
                .try_lock()
                .map_err(|_| anyhow!("Mixer busy"))?;
            let _routing = self
                .routing_mutation
                .try_lock()
                .map_err(|_| anyhow!("Routing busy"))?;
            let _library = self
                .lib_lock
                .try_lock()
                .map_err(|_| anyhow!("Scene library busy"))?;
            revision = self.lib_revision.load(Ordering::Acquire);
            let (scene, strips) = self.reviewed_scene(&req.scene, &req.driver)?;
            let applied: Result<Recalled> = async {
                let locks = self
                    .recall_transaction(
                        &scene,
                        DEFAULT_FADE_MS,
                        None,
                        &access,
                        out,
                        Some(&progress),
                    )
                    .await?;
                self.check_scene_recall(&access)?;
                ensure!(active(), "Recall stopped");
                self.push_state_with_by(writer, out).await;
                self.check_scene_recall(&access)?;
                ensure!(active(), "Recall stopped");
                Ok(locks)
            }
            .await;
            if progress.dispatch.load(Ordering::Acquire)
                && req.epoch == self.connection_gen.load(Ordering::Acquire)
            {
                // A failed attempt or a named scene cannot certify the
                // previous numbered snapshot as current.
                let next = req.scene.number.filter(|_| applied.is_ok());
                let previous = std::mem::replace(&mut *self.scenes_current.write().unwrap(), next);
                if next.is_some() || previous.is_some() {
                    out.push(self.scenes_message());
                }
                self.note_write(writer);
                if applied.is_err() {
                    self.repair_interrupted_fade(&req, &strips, out);
                    if !scene.routing.is_empty() {
                        self.routing_dirty.store(true, Ordering::Release);
                    }
                    // Local drivers can supply a fresh snapshot immediately.
                    // Hardware follows its usual bounded readback lane.
                    if !self.drv(&req.driver).is_hardware()
                        && self.check_scene_recall(&access).is_ok()
                    {
                        self.push_state_with_by(writer, out).await;
                    }
                }
            }
            let locks = applied?;
            self.touch_holder_locks(writer);
            Ok(locks)
        }
        .await;
        let (status, done, message) = match result {
            Ok(done) => (LocalRecallStatus::Success, done, None),
            Err(error) => {
                let status = if progress.dispatch.load(Ordering::Acquire) {
                    LocalRecallStatus::Partial
                } else {
                    LocalRecallStatus::Refused
                };
                (status, Recalled::default(), Some(error.to_string()))
            }
        };
        Event::LocalLibraryRecallResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            scene: req.scene,
            revision,
            status,
            overrode_locks: done.locks,
            skipped: done.skipped,
            message,
        }
    }
}
