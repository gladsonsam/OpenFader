//! Library command arms.

use super::*;

enum LibraryFrames {
    Shows,
    Scenes,
}

/// Report only a recall that overrode a lock or left a setting out.
fn recalled_message(done: scene_recall::Recalled) -> Option<Event> {
    (!done.locks.is_empty() || !done.skipped.is_empty()).then_some(Event::Recalled {
        overrode_locks: done.locks,
        skipped: done.skipped,
    })
}

impl Engine {
    /// The caller holds lib_lock through scene lookup and recall. Older
    /// named captures carry strip settings only.
    pub(super) fn named_recall_scene(&self, show: &str, name: &str) -> anyhow::Result<StoredScene> {
        let scene = {
            let shows = self.shows.read().unwrap();
            shows
                .iter()
                .find(|s| s.name == show)
                .and_then(|s| s.get(name))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unknown scene {name:?} in show {show:?}"))?
        };
        Ok(if let Some(full) = scene.full() {
            full.clone()
        } else {
            let scene = scene.into_legacy()?;
            StoredScene {
                number: 0,
                name: scene.name,
                saved_at: 0,
                main_fader: scene.main_fader,
                strips: scene
                    .strips
                    .into_iter()
                    .map(|s| StoredStrip {
                        strip: s.strip.0,
                        key: None,
                        name: s.name,
                        fader: s.fader,
                        mute: s.mute,
                        params: s
                            .params
                            .into_iter()
                            .map(|(id, v)| (id, param_value_json(&v)))
                            .collect(),
                    })
                    .collect(),
                fx: Vec::new(),
                routing: Vec::new(),
                mute_groups: None,
                automix: None,
                output_taps: None,
                monitor: None,
                rta: None,
                output_eq: None,
                link_settings: None,
                native_processors: None,
            }
        })
    }

    async fn apply_legacy_library_action(
        &self,
        writer: &str,
        action: &LibraryAction,
        frames: LibraryFrames,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Option<Event>> {
        match self.library_apply_action(writer, action).await {
            Ok(CommitDisposition::Committed { .. }) => {
                out.push(match frames {
                    LibraryFrames::Shows => self.shows_message(),
                    LibraryFrames::Scenes => self.scenes_message(),
                });
                out.push(self.local_library_status_message());
                Ok(None)
            }
            Ok(CommitDisposition::Uncertain { error, .. }) => {
                out.push(self.local_library_status_message());
                anyhow::bail!("local library uncertain: {error}")
            }
            Err(e) => Err(e),
        }
    }

    pub(super) async fn apply_library(
        &self,
        cmd: Cmd,
        writer: &str,
        out: &mut Vec<Event>,
        policy: &Policy,
        policy_revision: u64,
        generation: u64,
    ) -> anyhow::Result<Option<Event>> {
        let recall_access = || scene_recall::SceneRecallAccess {
            writer,
            policy_revision,
            generation,
            driver: self.active_driver(),
        };
        match cmd {
            // Server-side show library: scenes survive UI reloads and
            // driver switches with no localStorage round-trip.
            Cmd::ListShows => Ok(Some(self.shows_message())),
            Cmd::CaptureScene { show, name } => {
                // Named capture through the SAME serialized candidate
                // commit as the durable API: same tags, same rendered
                // collection frames, plus the status frame.
                let action = LibraryAction::Capture { show, name };
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Shows, out)
                    .await
            }
            Cmd::RecallScene {
                show,
                name,
                fade_ms,
            } => {
                policy.allow_recall()?;
                let show = clean_name(&show, "show")?;
                let name = clean_name(&name, "name")?;
                let fade_ms = fade_ms.unwrap_or(DEFAULT_FADE_MS);
                anyhow::ensure!(fade_ms <= 60_000, "Scene fade must not exceed 60000 ms");
                let access = recall_access();
                let _lib_guard = self.lib_lock.lock().await;
                self.policy_of(writer).allow_shared_change()?;
                self.check_scene_recall(&access)?;
                let stored = self.named_recall_scene(&show, &name)?;
                let protected = self.protected_by_show(&show, &access.driver).await?;
                let started = scene_loads::now();
                let result = self
                    .recall_protected(&stored, fade_ms, &protected, &access, out)
                    .await;
                self.check_scene_recall(&access)?;
                let done = result?;
                self.scene_loaded(&stored.name, started);
                self.note_writer_activity(writer);
                self.push_state_with_by(writer, out).await;
                Ok(recalled_message(done))
            }
            Cmd::DeleteScene { show, name } => {
                let action = LibraryAction::DeleteNamed { show, name };
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Shows, out)
                    .await
            }
            Cmd::SceneSave { n, name } => {
                // Numbered save through the SAME serialized candidate
                // commit: capture, validate, durably commit, then swap.
                let action = LibraryAction::Save { n, name };
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Scenes, out)
                    .await
            }
            Cmd::SceneRecall { n, fade_ms, scope } => {
                policy.allow_recall()?;
                let n = validate_scene_n(n)?;
                let fade_ms = fade_ms.unwrap_or(DEFAULT_FADE_MS);
                anyhow::ensure!(fade_ms <= 60_000, "Scene fade must not exceed 60000 ms");
                // r58 P2(1): the numbered recall holds the existing async
                // `lib_lock` from the slot clone through the current-marker
                // publication, so a racing Clear/Delete/Reset (which commit
                // under the same lock) cannot interleave between the clone
                // and the marker and resurrect `current` on a deleted slot.
                // The fade itself runs under the lock — mutations waiting
                // out a recall fade is the accepted serialization (no new
                // audio controls). No `std` lock is held across `.await`;
                // write provenance and audio-echo ordering below are exact.
                let access = recall_access();
                let _lib_guard = self.lib_lock.lock().await;
                self.policy_of(writer).allow_shared_change()?;
                self.check_scene_recall(&access)?;
                let scene = {
                    self.scenes_lib
                        .read()
                        .unwrap()
                        .get(&n)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("unknown scene {n:03}"))?
                };
                let started = scene_loads::now();
                let result = self
                    .recall_authorized(&scene, fade_ms, scope.as_ref(), &access, out)
                    .await;
                self.check_scene_recall(&access)?;
                let done = result?;
                self.scene_loaded(&scene.name, started);
                self.note_writer_activity(writer);
                *self.scenes_current.write().unwrap() = Some(n);
                self.push_state_with_by(writer, out).await;
                out.push(self.scenes_message());
                Ok(recalled_message(done))
            }
            Cmd::SceneRename { n, name } => {
                let action = LibraryAction::Rename { n, name };
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Scenes, out)
                    .await
            }
            Cmd::SceneDelete { n } => {
                let action = LibraryAction::Delete { n };
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Scenes, out)
                    .await
            }
            Cmd::SceneClear => {
                let action = LibraryAction::ClearNumbered;
                self.apply_legacy_library_action(writer, &action, LibraryFrames::Scenes, out)
                    .await
            }
            Cmd::LocalLibraryStatus => Ok(Some(self.local_library_status_message())),
            Cmd::LocalLibraryDocument { request_id } => {
                Ok(Some(self.local_library_document(request_id).await))
            }
            Cmd::LocalLibraryMutate {
                request_id,
                expected_revision,
                action,
            } => {
                self.library_mutate(request_id, expected_revision, action, writer, out)
                    .await;
                Ok(None)
            }

            _ => unreachable!("command routed to the wrong family"),
        }
    }
}
