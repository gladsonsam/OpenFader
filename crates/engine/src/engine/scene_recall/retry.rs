//! Start a recall again when the network spoiled one attempt. Every write
//! of a recall is an absolute value, so a second attempt is safe as long as
//! the links still hold and nobody pulled a source down in the meantime.
use super::*;
use openfader_core::link_settings::SceneLinkState;

const ATTEMPTS: usize = 6;
/// How long to wait for a mixer that stopped answering.
const PATIENCE: Duration = Duration::from_secs(8);
const PAUSE: Duration = Duration::from_millis(250);

pub(super) struct Attempt<'a> {
    pub(super) progress: Option<&'a RecallProgress<'a>>,
    /// Strips that this recall leaves as they are.
    pub(super) protected: &'a Protected,
    /// Set before the first source opens. The recall must not start again
    /// after that.
    pub(super) released: AtomicBool,
    /// The driver confirms links and lost writes for this recall.
    pub(super) repeatable: bool,
    /// Leave the levels to a fade that follows this recall.
    pub(super) glide: bool,
}

struct Level {
    strip: u16,
    fader: f32,
    muted: bool,
    target: f32,
}

struct Start {
    links: SceneLinkState,
    levels: Vec<Level>,
}

impl Engine {
    pub(in crate::engine) async fn recall_transaction(
        &self,
        scene: &StoredScene,
        fade_ms: u64,
        protected: &Protected,
        access: &SceneRecallAccess<'_>,
        out: &mut Vec<Event>,
        progress: Option<&RecallProgress<'_>>,
    ) -> anyhow::Result<Recalled> {
        let scope = protected.scope();
        let check = || {
            self.check_scene_recall(access)?;
            anyhow::ensure!(progress.is_none_or(|p| (p.active)()), "Recall stopped");
            Ok::<_, anyhow::Error>(())
        };
        check()?;
        // Levels that still move from another recall go on when this one is
        // refused, and end when it begins to write.
        let _still = self.pause_glide().await;
        let drv = self.drv(&access.driver);
        // A long fade needs somebody to follow it, and a mixer that tells when
        // a hand takes a fader.
        let glide = fade_ms > DEFAULT_FADE_MS && progress.is_some() && drv.follows_hands();
        let fade_ms = match progress {
            Some(_) => fade_ms.min(DEFAULT_FADE_MS),
            None => fade_ms,
        };
        let mut state = Attempt {
            progress,
            protected,
            released: AtomicBool::new(false),
            repeatable: false,
            glide,
        };
        self.group_starts(drv.as_ref(), scene).await;
        let Some(links) = patiently(&check, || drv.scene_link_state()).await? else {
            if let Ok(levels) = self
                .scene_levels(drv.as_ref(), scene, scope, &access.driver)
                .await
            {
                self.note_starts(&levels);
            }
            return Box::pin(self.recall_pass(scene, fade_ms, scope, access, out, &state)).await;
        };
        let levels = patiently(&check, || {
            self.scene_levels(drv.as_ref(), scene, scope, &access.driver)
        })
        .await?;
        self.note_starts(&levels);
        let start = Start { links, levels };
        state.repeatable = true;
        let events = out.len();
        let mut last = String::new();
        let mut same_refusal = 0;
        let mut attempt = 1;
        drv.log_scene_writes(true).await?;
        let result = loop {
            // Writes stay held after an outage until the mixer is confirmed.
            self.confirm_mixer().await;
            // On the heap: this future is too large for a worker's stack.
            let pass = Box::pin(self.recall_pass(scene, fade_ms, scope, access, out, &state));
            let error = match pass.await {
                Ok(done) => break check().map(|()| done),
                Err(error) => error,
            };
            // The same refusal three times will not change by asking again. A
            // reply that got lost is no refusal.
            let message = error.to_string();
            same_refusal = if is_timeout_error(&error) {
                0
            } else if message == last {
                same_refusal + 1
            } else {
                1
            };
            if attempt == ATTEMPTS
                || same_refusal == 3
                || error.is::<providers::Unfit>()
                || state.released.load(Ordering::Acquire)
                || check().is_err()
            {
                break Err(error);
            }
            let same = patiently(&check, || async {
                self.unchanged_since(&start, drv.as_ref(), scene, access)
                    .await
            })
            .await;
            if !matches!(same, Ok(true)) {
                break Err(error);
            }
            openfader_core::diagnostic!("scene recall attempt {attempt} failed: {message}");
            out.truncate(events);
            last = message;
            attempt += 1;
        };
        // The session may be gone by now, and its log with it.
        let _ = drv.log_scene_writes(false).await;
        result
    }

    /// What somebody does from now on differs from these.
    fn note_starts(&self, levels: &[Level]) {
        let presses = self.recall_presses();
        for row in levels {
            presses.look(row.strip, row.muted);
            presses.levels.starts(row.strip, row.fader);
        }
    }

    /// Which mute groups are open now, where the scene sets them.
    async fn group_starts(&self, drv: &dyn DynDriver, scene: &StoredScene) {
        let Some(groups) = &scene.mute_groups else {
            return;
        };
        let count = groups.masters.len().min(usize::from(drv.mute_group_count()));
        let reads = (0..count).map(|group| drv.get_mute_group(group as u8));
        let masters = futures::future::join_all(reads).await;
        let presses = self.recall_presses();
        for (group, muted) in masters.into_iter().enumerate() {
            if let Ok(muted) = muted {
                presses.group_starts(group as u16, muted);
            }
        }
    }

    /// Settings that already hold the saved value. A preamp or a send would
    /// take many reads to review, one after the other.
    pub(super) async fn scene_params_in_place(
        &self,
        drv: &dyn DynDriver,
        strips: &[(&StoredStrip, u16)],
        scope: Option<&RecallScope>,
        skip: &(dyn Fn(u16, &str) -> bool + Send + Sync),
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<HashSet<(u16, String)>> {
        check()?;
        let mut reads = Vec::new();
        for (saved, strip) in strips {
            for (id, value) in &saved.params {
                let reviewed = (drv.scene_reads_first() && !drv.param_read_only(id))
                    || matches!(id.as_str(), "gain" | "phantom")
                    || drv.send_edit_fields(id).is_some();
                if !reviewed || skip(*strip, id) || scope.is_some_and(|s| !s.allows_param_for(drv, id)) {
                    continue;
                }
                let Ok(wanted) = json_to_param_value(value) else {
                    continue;
                };
                reads.push(async move {
                    // An unreadable one takes the full review instead.
                    let now = drv.get_param(StripId(*strip), id).await.ok()?;
                    Some(((*strip, id.clone()), now == wanted))
                });
            }
        }
        let read: HashMap<_, _> = futures::future::join_all(reads)
            .await
            .into_iter()
            .flatten()
            .collect();
        check()?;
        // A gain that is right on the preamp in use says nothing about the
        // one that this recall selects.
        let moves = |strip: u16, id: &str| {
            drv.param_write_context(id)
                .iter()
                .any(|field| read.get(&(strip, (*field).to_string())) == Some(&false))
        };
        Ok(read
            .iter()
            .filter(|((strip, id), right)| **right && !moves(*strip, id))
            .map(|(key, _)| key.clone())
            .collect())
    }

    async fn scene_levels(
        &self,
        drv: &dyn DynDriver,
        scene: &StoredScene,
        scope: Option<&RecallScope>,
        driver: &str,
    ) -> anyhow::Result<Vec<Level>> {
        let topo = self.driver_topology(driver);
        let known: usize = topo.iter().map(|family| family.count).sum();
        let mut reads = Vec::new();
        for saved in &scene.strips {
            let strip = saved
                .key
                .as_deref()
                .and_then(|key| openfader_core::strip_index_for_key(&topo, key))
                .map_or(saved.strip, |index| index as u16);
            // A scene from a larger model names strips this one lacks.
            if usize::from(strip) >= known || !scope.is_none_or(|s| s.matches_strip(strip, &topo)) {
                continue;
            }
            reads.push(async move {
                let (fader, muted) = futures::try_join!(
                    drv.get_fader(StripId(strip)),
                    drv.get_mute(StripId(strip))
                )?;
                Ok::<_, anyhow::Error>(Level {
                    strip,
                    fader,
                    muted,
                    target: saved.fader,
                })
            });
        }
        futures::future::try_join_all(reads).await
    }

    /// False when a link moved to something this scene did not ask for, or
    /// when someone pulled down a strip while the recall ran. A strip that
    /// someone muted stays muted and stops nothing.
    async fn unchanged_since(
        &self,
        start: &Start,
        drv: &dyn DynDriver,
        scene: &StoredScene,
        access: &SceneRecallAccess<'_>,
    ) -> anyhow::Result<bool> {
        let links = drv
            .scene_link_state()
            .await?
            .ok_or_else(|| anyhow::anyhow!("Scene links unavailable"))?;
        let wanted = scene.link_settings.as_ref().map(|saved| &saved.settings);
        let ours = |now: bool, before: bool, saved: Option<bool>| now == before || saved == Some(now);
        let (now, before) = (&links.settings, &start.links.settings);
        let settings = (0..now.bus_links.len()).all(|i| {
            ours(now.bus_links[i], before.bus_links[i], wanted.map(|w| w.bus_links[i]))
        }) && (0..now.policies.len())
            .all(|i| ours(now.policies[i], before.policies[i], wanted.map(|w| w.policies[i])));
        let topo = self.driver_topology(&access.driver);
        let saved_link = |pair: usize| {
            let left = *drv.stereo_pairs().get(pair)?.first()?;
            let key = openfader_core::strip_key_for_index(&topo, usize::from(left))?;
            let strip = scene.strips.iter().find(|s| s.key.as_ref() == Some(&key))?;
            strip.params.get("link")?.as_bool()
        };
        let inputs = links.inputs.len() == start.links.inputs.len()
            && (0..links.inputs.len())
                .all(|i| ours(links.inputs[i], start.links.inputs[i], saved_link(i)));
        if !settings || !inputs {
            return Ok(false);
        }
        let levels = self.scene_levels(drv, scene, None, &access.driver).await?;
        let presses = self.recall_presses();
        Ok(start.levels.iter().all(|before| {
            if presses.levels.taken(before.strip) {
                // Somebody wanted that, and the recall goes on around it.
                return true;
            }
            let Some(now) = levels.iter().find(|now| now.strip == before.strip) else {
                return false;
            };
            // A fade only moves between the two levels.
            now.fader >= before.fader.min(before.target) - 0.01
        }))
    }
}

/// Repeat a read while the mixer is silent for a moment.
async fn patiently<T, F>(
    check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    mut read: impl FnMut() -> F,
) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let started = Instant::now();
    loop {
        check()?;
        match read().await {
            Err(_) if started.elapsed() < PATIENCE => tokio::time::sleep(PAUSE).await,
            result => return result,
        }
    }
}
