//! One reviewed full recall. A delayed command cannot select a replacement
//! scene by number or name. Completion is unicast to the requesting client. The
//! others hear of a recall that ended because its client may not go on.

use super::*;
use crate::protocol::{LayerScene, LocalRecallCommand, LocalRecallStatus};
use anyhow::{anyhow, ensure, Context, Result};
use providers::Unfit;
use scene_recall::{Glide, Ordered, Protected, RecallProgress, Recalled, SceneRecallAccess};

const NO_ROUTING: &str =
    "This scene has routing that this mixer does not have. Capture a new one here";
const BUSY: &str = "The mixer is busy with another change. Try again in a moment";

/// The end of a recall whose levels are still on their way.
struct Glided {
    engine: Arc<Engine>,
    glide: Arc<Glide>,
    req: LocalRecallCommand,
    writer: String,
    policy_revision: u64,
    fade_ms: u64,
    revision: u64,
    done: Recalled,
    started: openfader_core::snapshot_history::ObservedAt,
    ordered: Ordered,
}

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
            "The scenes changed. Choose the scene again"
        );
        ensure!(
            clean_name(&target.name, "scene")? == target.name,
            "This scene was not found. Choose it again"
        );
        let saved = match (target.number, target.show.as_deref()) {
            (Some(number), None) => self
                .scenes_lib
                .read()
                .unwrap()
                .get(&validate_scene_n(number)?)
                .filter(|s| s.number == number && s.name == target.name)
                .map(KeptScene::to_scene)
                .ok_or_else(|| anyhow!("This snapshot changed. Choose it again"))?,
            (None, Some(show)) if clean_name(show, "show")? == show => self
                .named_recall_scene(show, &target.name)
                .map_err(|_| anyhow!("This scene is no longer in the show"))?,
            _ => anyhow::bail!("This scene was not found. Choose it again"),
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
            "This scene was saved on another kind of mixer. Recall it there, or capture a new one here"
        );
        let topology = self.driver_topology(driver);
        let count = self.driver_strips(driver);
        let resolve = |key: Option<&str>, position: u16| -> Option<usize> {
            let index = match key {
                Some(key) => openfader_core::strip_index_for_key(&topology, key)?,
                None => usize::from(position),
            };
            (index < count).then_some(index)
        };
        let mut seen = HashSet::new();
        let mut missing = 0;
        for strip in &saved.strips {
            match resolve(strip.key.as_deref(), strip.strip) {
                Some(index) => ensure!(
                    seen.insert(index),
                    "This scene is damaged. It has one channel twice"
                ),
                None => missing += 1,
            }
        }
        ensure!(
            missing == 0,
            "This scene was saved on another mixer. This one does not have {missing} of its {} \
             channels and mixes. Recall it there, or capture a new one here",
            saved.strips.len()
        );
        let planes = self.drv(driver).routing_planes();
        ensure!(saved.routing.is_empty() || !planes.is_empty(), NO_ROUTING);
        for row in &saved.routing {
            if !planes
                .iter()
                .flat_map(|p| &p.destinations)
                .any(|d| d.output && d.id == row.target)
            {
                ensure!(!row.target.starts_with("output/"), NO_ROUTING);
                ensure!(resolve(row.key.as_deref(), row.strip).is_some(), NO_ROUTING);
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

    /// Why a recall stopped before its first change, in plain words.
    fn plain_refusal(&self, access: &SceneRecallAccess<'_>, error: anyhow::Error) -> anyhow::Error {
        openfader_core::diagnostic!("recall refused: {error}");
        let current = self.check_scene_recall(access).is_ok();
        if let Some(reason) = error.downcast_ref::<Unfit>().filter(|_| current) {
            let reason = reason.0.trim_end_matches('.');
            return anyhow!("{reason}. Nothing was changed");
        }
        anyhow!(if !current {
            "The mixer or your access changed. Nothing was changed. Try again"
        } else if is_timeout_error(&error) {
            "The mixer did not answer. Nothing was changed. Try again"
        } else {
            "This scene does not fit the mixer as it is set up now. Nothing was changed"
        })
    }

    fn recall_result(
        req: LocalRecallCommand,
        revision: u64,
        result: (LocalRecallStatus, Recalled, Option<String>),
        kept: Option<u16>,
    ) -> Event {
        let (status, done, message) = result;
        Event::LocalLibraryRecallResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            scene: req.scene,
            revision,
            status,
            overrode_locks: done.locks,
            skipped: done.skipped,
            kept_levels: kept,
            missed: done.missed,
            unchecked: done.unchecked,
            wrong: done.wrong,
            message,
        }
    }

    /// Tell the others about a recall that ended half way when the client that
    /// asked for it is gone or may not recall any more. Nobody else would look
    /// at the channels that it left muted.
    fn tell_others(&self, writer: &str, policy_revision: u64, result: &Event) {
        let half = matches!(
            result,
            Event::LocalLibraryRecallResult { status: LocalRecallStatus::Partial, .. }
        );
        if half && self.client_policy_revision(writer) != Some(policy_revision) {
            self.broadcast_except(result.clone(), writer);
        }
    }

    /// Follow the levels of a recall to their places and report the result.
    /// Nothing waits for this: it holds no lock and is not a command.
    async fn follow_glide(job: Glided) {
        let Glided {
            engine,
            glide,
            req,
            writer,
            policy_revision,
            fade_ms,
            revision,
            done,
            started,
            ordered: _ordered,
        } = job;
        let access = SceneRecallAccess {
            writer: &writer,
            policy_revision,
            generation: req.epoch,
            driver: req.driver.clone(),
        };
        let check = || {
            ensure!(!glide.replaced(), "Another recall started");
            engine.check_scene_recall(&access)?;
            ensure!(
                engine.request_live(&writer, &req.driver, req.epoch, &req.request_id),
                "Recall stopped"
            );
            Ok::<_, anyhow::Error>(())
        };
        let result = engine.run_glide(&glide, fade_ms, &req.driver, &check).await;
        {
            let mut running = engine.glide.lock().unwrap();
            if running.as_ref().is_some_and(|now| Arc::ptr_eq(now, &glide)) {
                *running = None;
            }
        }
        let kept = Some(glide.kept()).filter(|kept| *kept > 0);
        let mut done = done;
        let (status, message) = match result {
            Ok(()) => {
                engine.publish_glide(&glide, &writer).await;
                let moved: Vec<_> = std::mem::take(&mut done.levels)
                    .into_iter()
                    .filter(|row| glide.arrived(row.0))
                    // Who muted one meanwhile wanted that.
                    .map(|(strip, level, _)| (strip, Some(level), None))
                    .collect();
                let (missed, unchecked) = engine.missed_levels(&req.driver, &moved).await;
                done.missed.extend(missed);
                done.missed.sort_unstable();
                done.missed.dedup();
                done.unchecked |= unchecked;
                engine.touch_holder_locks(&writer);
                engine.scene_loaded(&req.scene.name, started);
                (LocalRecallStatus::Success, None)
            }
            Err(error) => {
                if !glide.replaced() && req.epoch == engine.connection_gen.load(Ordering::Acquire) {
                    if req.scene.number.is_some() {
                        *engine.scenes_current.write().unwrap() = None;
                        engine.broadcast(engine.scenes_message());
                    }
                    engine.repair_interrupted_fade(&req, &glide.strips(), &mut Vec::new());
                }
                (LocalRecallStatus::Partial, Some(error.to_string()))
            }
        };
        let done = match status {
            LocalRecallStatus::Success => done,
            _ => Recalled::default(),
        };
        let event = Self::recall_result(req, revision, (status, done, message), kept);
        if !glide.replaced() {
            engine.tell_others(&writer, policy_revision, &event);
        }
        engine.unicast(&writer, event);
    }

    /// `None` when the levels are still on their way. The result follows.
    pub(super) async fn apply_local_recall(
        &self,
        req: LocalRecallCommand,
        writer: &str,
        policy_revision: u64,
        out: &mut Vec<Event>,
    ) -> Option<Event> {
        let access = SceneRecallAccess {
            writer,
            policy_revision,
            generation: req.epoch,
            driver: req.driver.clone(),
        };
        // The recall goes on when the device that asked for it is gone.
        let ordered = self.recall_orders.begin(writer);
        let active = || self.request_live(writer, &req.driver, req.epoch, &req.request_id);
        let progress = RecallProgress {
            active: &active,
            dispatch: AtomicBool::new(false),
        };
        let mut revision = self.lib_revision.load(Ordering::Acquire);
        let mut glide = None;
        let mut started = scene_loads::now();
        let mut left_muted = Vec::new();
        let result: Result<Recalled> = async {
            self.policy_of(writer).allow_recall()?;
            let fade_ms = req.fade_ms.unwrap_or(DEFAULT_FADE_MS);
            ensure!(fade_ms <= 60_000, "The fade can take 60 seconds at most");
            self.check_scene_recall(&access)
                .context("The mixer or your access changed. Try again")?;
            ensure!(
                self.reserve_native_request(writer, req.epoch, &req.request_id),
                "This recall was already sent. Check the mixer"
            );
            ensure!(active(), "Recall stopped");
            // Same non-queuing order as selective recall. Decline while a
            // copy, soundcheck or library mutation owns a required lane.
            let _native = self.native_lane.try_lock().map_err(|_| anyhow!(BUSY))?;
            let _routing = self
                .routing_mutation
                .try_lock()
                .map_err(|_| anyhow!(BUSY))?;
            let _library = self.lib_lock.try_lock().map_err(|_| anyhow!(BUSY))?;
            self.begin_presses();
            revision = self.lib_revision.load(Ordering::Acquire);
            let (scene, strips) = self.reviewed_scene(&req.scene, &req.driver)?;
            let protected = match &req.scene.show {
                Some(show) => self
                    .protected_by_show(show, &req.driver)
                    .await
                    .map_err(|error| self.plain_refusal(&access, error))?,
                None => Protected::default(),
            };
            self.prepared.forget_undo();
            started = scene_loads::now();
            let applied: Result<Recalled> = async {
                let mut done = self
                    .recall_transaction(&scene, fade_ms, &protected, &access, out, Some(&progress))
                    .await?;
                self.check_scene_recall(&access)?;
                ensure!(active(), "Recall stopped");
                self.push_state_with_by(writer, out).await;
                self.check_scene_recall(&access)?;
                ensure!(active(), "Recall stopped");
                let there: Vec<_> = done
                    .levels
                    .iter()
                    .map(|&(strip, level, muted)| {
                        let there = !done.glides.contains_key(&strip);
                        (strip, there.then_some(level), Some(muted))
                    })
                    .collect();
                (done.missed, done.unchecked) = self.missed_levels(&req.driver, &there).await;
                Ok(done)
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
                    left_muted = self.left_muted(&scene, &protected, &access).await;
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
            let mut done = applied.map_err(|error| {
                if progress.dispatch.load(Ordering::Acquire) || !active() {
                    return error;
                }
                self.plain_refusal(&access, error)
            })?;
            self.touch_holder_locks(writer);
            let glides = std::mem::take(&mut done.glides);
            if !glides.is_empty() {
                // Known before the lanes open for the next command.
                glide = Some(self.begin_glide(glides));
            }
            Ok(done)
        }
        .await;
        let result = match (result, glide) {
            (Ok(done), Some(glide)) => {
                let engine = self.me.get().and_then(Weak::upgrade)?;
                let writer = writer.to_owned();
                tokio::spawn(Self::follow_glide(Glided {
                    engine,
                    glide,
                    fade_ms: req.fade_ms.unwrap_or(DEFAULT_FADE_MS),
                    req,
                    writer,
                    policy_revision,
                    revision,
                    done,
                    started,
                    ordered,
                }));
                return None;
            }
            (result, _) => result,
        };
        let result = match result {
            Ok(done) => {
                self.scene_loaded(&req.scene.name, started);
                (LocalRecallStatus::Success, done, None)
            }
            Err(error) => {
                let status = if progress.dispatch.load(Ordering::Acquire) {
                    LocalRecallStatus::Partial
                } else {
                    LocalRecallStatus::Refused
                };
                let done = Recalled {
                    missed: left_muted,
                    ..Recalled::default()
                };
                (status, done, Some(error.to_string()))
            }
        };
        let event = Self::recall_result(req, revision, result, None);
        self.tell_others(writer, policy_revision, &event);
        Some(event)
    }
}
