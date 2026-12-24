//! Guarded live scene transitions. Keep a muted source closed while the
//! rest of the snapshot is restored. A refusal never starts a rollback.
use super::*;
use anyhow::{ensure, Result};
use openfader_core::{
    layer_action::{Control, SceneLinks},
    link_settings::StereoLinkSettings,
    validate_fader,
};
use std::collections::BTreeSet;

pub(super) struct InputLinks {
    strips: Vec<StripId>,
    settings: StereoLinkSettings,
    pairs: SceneLinks,
}

pub(super) struct Position {
    pub(super) start: f32,
    level: f32,
    muted: bool,
    target_mute: bool,
    contexts: BTreeMap<&'static str, String>,
    pub(super) faders: Vec<StripId>,
    mutes: Vec<StripId>,
}

impl Position {
    fn matches_level(&self, driver: &dyn DynDriver, observed: f32) -> bool {
        driver
            .param_readback_equivalent(
                "fader",
                &ParamValue::Float(observed),
                &ParamValue::Float(self.level),
            )
            .unwrap_or_else(|| {
                observed == self.level || observed.to_bits().abs_diff(self.level.to_bits()) == 1
            })
    }

    pub(super) fn check(
        &self,
        driver: &dyn DynDriver,
        strip: StripId,
        field: &str,
        members: &[StripId],
    ) -> Result<()> {
        ensure!(
            self.contexts.get(field) == driver.interactive_send_context(strip, field)?.as_ref(),
            "Scene send mode or effect changed"
        );
        let pinned = if field == "mute" {
            &self.mutes
        } else {
            &self.faders
        };
        ensure!(
            pinned.len() == members.len() && pinned.iter().all(|s| members.contains(s)),
            "Scene control links changed"
        );
        Ok(())
    }
}

impl ScopedSceneFade<'_> {
    /// Direct gestures can use recent link evidence, but a scene must
    /// also catch a newly linked peer whose notification was lost.
    async fn pin_inputs(&mut self, selected: &[(&StoredStrip, u16)]) -> Result<()> {
        let strips = self
            .driver
            .stereo_pairs()
            .into_iter()
            .filter(|pair| selected.iter().any(|(_, index)| pair.contains(index)))
            .flatten()
            .map(StripId)
            .collect::<Vec<_>>();
        if strips.is_empty() {
            return Ok(());
        }
        (self.check)()?;
        let settings = self
            .driver
            .read_link_settings()
            .await?
            .ok_or_else(|| anyhow::anyhow!("Scene link settings unavailable"))?;
        (self.check)()?;
        let mut pairs = self.driver.layer_scene_links(&strips, &settings).await?;
        // Link restoration immediately precedes this phase. Allow a
        // settling pair one more read, with no additional link write.
        if strips.iter().any(|s| !pairs.contains_key(s)) {
            tokio::time::sleep(Duration::from_millis(550)).await;
            (self.check)()?;
            pairs = self.driver.layer_scene_links(&strips, &settings).await?;
        }
        ensure!(
            strips.iter().all(|s| pairs.contains_key(s)),
            "Scene input links unavailable"
        );
        self.input_links = Some(InputLinks {
            strips,
            settings,
            pairs,
        });
        Ok(())
    }

    async fn verify_inputs(&self) -> Result<()> {
        if let Some(links) = &self.input_links {
            (self.check)()?;
            ensure!(
                self.driver
                    .layer_scene_links(&links.strips, &links.settings)
                    .await?
                    == links.pairs,
                "Scene input links changed"
            );
        }
        Ok(())
    }

    fn shared_peer(&self, strip: StripId, field: Control) -> Option<StripId> {
        let pair = self.input_links.as_ref()?.pairs.get(&strip)?.as_ref()?;
        pair.shared.contains(&field).then_some(pair.partner)
    }

    pub(super) fn skip_level_write(&self, strip: StripId) -> bool {
        self.glides.contains_key(&strip.0)
            || self
                .positions
                .get(&strip.0)
                .is_some_and(|p| p.start == p.level)
            || self
                .shared_peer(strip, Control::Fader)
                .is_some_and(|peer| peer.0 < strip.0 && self.positions.contains_key(&peer.0))
    }

    /// A fade on a checked physical surface must start from the desk. The
    /// shared fade helper otherwise turns an unreadable start into a jump.
    pub(super) async fn prepare(
        &mut self,
        strips: &[(&StoredStrip, u16)],
        want_fader: bool,
        want_mute: bool,
        scope: Option<&RecallScope>,
        topo: &[openfader_core::StripFamily],
    ) -> Result<()> {
        if !(want_fader || want_mute) || !checks_strips(self.driver.as_ref()) {
            return Ok(());
        }
        ensure!(
            self.driver.readback_confirms_writes(),
            "Scene readback unavailable"
        );
        self.recall_mutes = false;
        self.pin_inputs(strips).await?;
        let levels = self.levels(strips.iter().map(|(_, index)| *index)).await?;
        self.presses.copied();
        let driver = self.driver.clone();
        let mut looks = Vec::new();
        for (_, index) in strips {
            for (field, enabled) in [("fader", want_fader), ("mute", want_mute)] {
                if enabled {
                    looks.push(driver.control_members(StripId(*index), field));
                }
            }
        }
        let mut groups = futures::future::try_join_all(looks).await?.into_iter();
        for (&(saved, index), (start, muted)) in strips.iter().zip(levels) {
            let strip = StripId(index);
            (self.check)()?;
            let mut members = [Vec::new(), Vec::new()];
            for ((control, enabled), group) in
                [(Control::Fader, want_fader), (Control::Mute, want_mute)]
                    .into_iter()
                    .zip(&mut members)
            {
                if !enabled {
                    continue;
                }
                let field = control.field();
                *group = groups.next().unwrap_or_default();
                if self
                    .input_links
                    .as_ref()
                    .is_some_and(|links| links.pairs.contains_key(&strip))
                {
                    ensure!(
                        match self.shared_peer(strip, control) {
                            Some(peer) =>
                                group.len() == 2
                                    && group.contains(&peer)
                                    && strips.iter().any(|(_, i)| *i == peer.0),
                            None => group.len() == 1,
                        },
                        "Select the current linked inputs together"
                    );
                }
                ensure!(
                    group.contains(&strip)
                        && group
                            .iter()
                            .all(|member| scope.is_none_or(|sc| sc.matches_strip(member.0, topo))),
                    "Scene {field} affects another strip. Select both linked inputs or buses"
                );
            }
            let [faders, mutes] = members;
            ensure!(
                !self.positions.contains_key(&index),
                "Duplicate scene strip"
            );
            let level = if want_fader {
                validate_fader(saved.fader)?
            } else {
                start
            };
            if want_fader && self.driver.layer_action_target(strip) {
                ensure!(
                    self.driver
                        .layer_scene_number(Control::Fader, level)
                        .is_some(),
                    "Scene level unavailable on this mixer"
                );
            }
            // A mode-dependent master must be writable before starting
            // the fade. An unchanged, inactive one needs no dispatch.
            let target_mute = if want_mute { saved.mute } else { muted };
            let mut contexts = BTreeMap::new();
            for (field, changed) in [("fader", start != level), ("mute", muted != target_mute)] {
                if !changed {
                    continue;
                }
                if let Some(context) = self.driver.interactive_send_context(strip, field)? {
                    contexts.insert(field, context);
                }
            }
            self.positions.insert(
                index,
                Position {
                    start,
                    level,
                    muted,
                    target_mute,
                    contexts,
                    faders,
                    mutes,
                },
            );
        }
        if self.glide && want_fader {
            self.glide_positions()?;
        }
        for (&index, row) in &self.positions {
            for control in [Control::Fader, Control::Mute] {
                if let Some(member) = self.shared_peer(StripId(index), control) {
                    ensure!(
                        self.positions
                            .get(&member.0)
                            .is_some_and(|peer| match control {
                                Control::Fader => row.start == peer.start || self.by_hand(index),
                                _ => row.muted == peer.muted,
                            }),
                        "Linked scene controls disagree"
                    );
                }
            }
            for member in &row.faders {
                if let Some(peer) = self.positions.get(&member.0) {
                    ensure!(row.level == peer.level, "Conflicting linked scene levels");
                }
            }
            for member in &row.mutes {
                if let Some(peer) = self.positions.get(&member.0) {
                    ensure!(
                        row.target_mute == peer.target_mute,
                        "Conflicting linked scene mutes"
                    );
                }
            }
        }
        self.verify_inputs().await
    }

    /// Leave the levels that move later where they are now.
    fn glide_positions(&mut self) -> Result<()> {
        let chosen = {
            let rows: BTreeMap<u16, glide::Candidate<'_>> = self
                .positions
                .iter()
                .map(|(&index, row)| {
                    let row = glide::Candidate {
                        start: row.start,
                        target: row.level,
                        muted: row.muted,
                        target_mute: row.target_mute,
                        louder: self.louder.contains(&index),
                        members: &row.faders,
                    };
                    (index, row)
                })
                .collect();
            glide::choose(&rows)
        };
        for index in chosen {
            let strip = StripId(index);
            let follows = self
                .shared_peer(strip, Control::Fader)
                .is_some_and(|peer| peer.0 < index);
            let row = &self.positions[&index];
            let moves = glide::Row::new(
                index,
                (row.start, row.level),
                &row.faders,
                true,
                row.contexts.get("fader").cloned(),
                follows,
            );
            self.glides.insert(index, moves);
        }
        for index in self.glides.keys() {
            if let Some(row) = self.positions.get_mut(index) {
                row.level = row.start;
            }
        }
        Ok(())
    }

    /// Read the level and mute of several strips at the same time.
    pub(super) async fn levels(
        &self,
        strips: impl Iterator<Item = u16>,
    ) -> Result<Vec<(f32, bool)>> {
        (self.check)()?;
        let mut reads = Vec::new();
        for index in strips {
            reads.push(async move {
                let (level, muted) = futures::try_join!(
                    self.driver.get_fader(StripId(index)),
                    self.driver.get_mute(StripId(index))
                )?;
                self.presses.look(index, muted);
                Ok::<_, anyhow::Error>((validate_fader(level)?, muted))
            });
        }
        let levels = futures::future::try_join_all(reads).await?;
        (self.check)()?;
        Ok(levels)
    }

    /// Whether a strip that the scene opens may be muted now: it waits for
    /// its release, or somebody muted it.
    fn may_be_muted(&self, strip: u16, row: &Position, released: bool) -> bool {
        (!released && row.muted) || self.presses.stays(strip)
    }

    /// The levels are where they belong and the muted strips are closed. A
    /// strip that somebody muted meanwhile stays closed and stops nothing.
    async fn verify(&self, released: bool) -> Result<()> {
        // Reads and reports of a hand cross, so this looks at the hands last.
        // An echo of an earlier fade step can still be on its way and look
        // like the reply. A real change is still there on the third read.
        let mut levels = Vec::new();
        for wait in [0, 100, 200] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            levels = self.levels(self.positions.keys().copied()).await?;
            let settled = self.positions.iter().zip(&levels).all(|((&strip, row), now)| {
                (self.by_hand(strip) || row.matches_level(self.driver.as_ref(), now.0))
                    && match now.1 {
                        true => row.target_mute || self.may_be_muted(strip, row, released),
                        false => !row.target_mute,
                    }
            });
            if settled {
                break;
            }
        }
        if !released {
            // Refuse a changed send scope before opening any earlier
            // source. The same check runs again at actual dispatch.
            let opens: Vec<_> = self
                .positions
                .iter()
                .filter(|(_, row)| row.muted && !row.target_mute)
                .collect();
            let members = opens
                .iter()
                .map(|(index, _)| self.driver.control_members(StripId(**index), "mute"));
            let members = futures::future::try_join_all(members).await?;
            for ((index, row), members) in opens.into_iter().zip(members) {
                row.check(self.driver.as_ref(), StripId(*index), "mute", &members)?;
            }
        }
        for ((&index, row), (level, muted)) in self.positions.iter().zip(levels) {
            ensure!(
                (self.by_hand(index) || row.matches_level(self.driver.as_ref(), level))
                    && (muted || !row.target_mute),
                "Strip {} level or mute changed during scene recall",
                usize::from(index) + 1
            );
            if muted && !row.target_mute && !self.may_be_muted(index, row, released) {
                self.presses.leave(index);
            }
        }
        self.verify_inputs().await
    }

    /// Close the strips that the scene mutes. A linked switch can change two
    /// physical strips. Check each leg independently and never repeat a write
    /// to repair a missing reply.
    pub(super) async fn close(&self) -> Result<()> {
        let mut changed = BTreeSet::new();
        for (&index, row) in &self.positions {
            if !row.target_mute || row.muted {
                continue;
            }
            (self.check)()?;
            let strip = StripId(index);
            // Somebody may have been faster.
            if self.driver.get_mute(strip).await? {
                continue;
            }
            if changed.contains(&index) {
                // A peer advertised as physically shared is an independent
                // witness. It cannot be used as a second write attempt.
                ensure!(
                    self.shared_peer(strip, Control::Mute).is_none(),
                    "Linked scene mute unconfirmed"
                );
            }
            self.write(strip, "mute", ParamValue::Bool(true)).await?;
            ensure!(
                self.settles(strip, true).await?,
                "Scene mute unconfirmed on strip {}",
                usize::from(index) + 1
            );
            changed.extend(row.mutes.iter().map(|s| s.0));
        }
        Ok(())
    }

    /// Whether a mute that was just written is there. Some desks briefly
    /// return the old state after dispatch, so it looks twice.
    pub(super) async fn settles(&self, strip: StripId, muted: bool) -> Result<bool> {
        for wait in [0, 20] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            (self.check)()?;
            let now = self.driver.get_mute(strip).await?;
            self.presses.look(strip.0, now);
            if now == muted {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Open the strips that waited for the rest of the scene, one after the
    /// other. One that somebody muted meanwhile stays closed, and so does one
    /// that is still muted after its open. The others go on.
    async fn release(&self) -> Result<()> {
        let mut opened = BTreeSet::new();
        for (&index, row) in &self.positions {
            if row.target_mute || !row.muted {
                continue;
            }
            (self.check)()?;
            let strip = StripId(index);
            let muted = self.driver.get_mute(strip).await?;
            self.presses.look(index, muted);
            if !muted {
                continue;
            }
            if opened.contains(&index) {
                if self.settles(strip, false).await? {
                    continue;
                }
                // A peer advertised as physically shared is an independent
                // witness. It cannot be used as a second write attempt.
                if self.shared_peer(strip, Control::Mute).is_some() {
                    self.presses.leave(index);
                }
            }
            if self.presses.stays(index) {
                continue;
            }
            let mut moving = false;
            for member in &row.mutes {
                if let Some(row) = self.positions.get(&member.0) {
                    moving |= !self.level_known(member.0, row).await?;
                }
            }
            if moving {
                // Somebody still moves one of the levels that this open lets
                // through. They stay closed, and they are named.
                for member in &row.mutes {
                    self.presses.leave(member.0);
                }
                continue;
            }
            (self.check)()?;
            // An open that got lost goes out again, and one that stays without
            // effect leaves the strip muted. See `send_open`.
            while self.send_open(strip, &row.mutes).await? {
                opened.extend(row.mutes.iter().map(|s| s.0));
                if self.settles(strip, false).await? {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether this strip has the level of the scene, or the one where a hand
    /// left it.
    async fn level_known(&self, index: u16, row: &Position) -> Result<bool> {
        // The report of a hand can come after the level it explains.
        for wait in [0, 100, 200] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            (self.check)()?;
            if self.by_hand(index) {
                return Ok(self.hand_level(index).await?.is_some());
            }
            let level = validate_fader(self.driver.get_fader(StripId(index)).await?)?;
            if row.matches_level(self.driver.as_ref(), level) && !self.by_hand(index) {
                return Ok(true);
            }
        }
        anyhow::bail!("Scene level changed on strip {}", usize::from(index) + 1)
    }

    /// Set the levels and close what the scene mutes, as many strips at the same
    /// time as the mixer takes. Without a fade the mutes come first, so that no
    /// strip gets louder before it closes. With one they come at its end.
    pub(super) async fn set_levels(
        &self,
        targets: &[(StripId, f32, bool)],
        fade_ms: u64,
    ) -> Result<()> {
        use openfader_core::show::FadeDriver;
        if fade_ms == 0 {
            self.together(targets, Some, true).await?;
        } else {
            let starts = targets.iter().map(|row| self.fade_get_fader(row.0));
            // One that does not answer jumps.
            let starts: BTreeMap<u16, f32> = targets
                .iter()
                .zip(futures::future::join_all(starts).await)
                .map(|(row, start)| (row.0 .0, start.unwrap_or(row.1)))
                .collect();
            let fade = Duration::from_millis(fade_ms);
            let pause = (fade / 20).min(Duration::from_millis(50));
            let started = Instant::now();
            loop {
                // A slow network takes fewer steps in the same time.
                let way = (started.elapsed() + pause).as_secs_f32() / fade.as_secs_f32();
                if way >= 1.0 {
                    break;
                }
                let step = |row: (StripId, f32, bool)| {
                    let start = starts[&row.0 .0];
                    let level = openfader_core::clamp_fader(start + (row.1 - start) * way);
                    // One that stays is only set at the end.
                    (start != row.1).then_some((row.0, level, row.2))
                };
                self.together(targets, step, false).await?;
                tokio::time::sleep(pause).await;
            }
        }
        self.together(targets, Some, false).await?;
        if fade_ms > 0 {
            self.together(targets, Some, true).await?;
        }
        Ok(())
    }

    /// Set one level, or close one mute, of each of these strips. The two of a
    /// stereo pair stay in order.
    pub(super) async fn together(
        &self,
        targets: &[(StripId, f32, bool)],
        now: impl Fn((StripId, f32, bool)) -> Option<(StripId, f32, bool)>,
        closes: bool,
    ) -> Result<()> {
        use futures::stream::{StreamExt, TryStreamExt};
        use openfader_core::show::FadeDriver;
        let mut pairs = BTreeMap::<u16, Vec<(StripId, f32, bool)>>::new();
        for row in targets.iter().filter_map(|row| now(*row)) {
            if !closes || row.2 {
                pairs.entry(row.0 .0 / 2).or_default().push(row);
            }
        }
        let mut work = Vec::<futures::future::BoxFuture<'_, Result<()>>>::new();
        for rows in pairs.into_values() {
            work.push(Box::pin(async move {
                for (strip, level, _) in rows {
                    if closes {
                        self.fade_set_mute(strip, true).await?;
                    } else {
                        self.fade_set_fader(strip, level).await?;
                    }
                }
                Ok(())
            }));
        }
        // A long fade moves as many.
        let at_once = match self.driver.fades_scene_levels() {
            true => self.driver.scene_strips_at_once().max(glide::AT_ONCE),
            false => 1,
        };
        futures::stream::iter(work)
            .buffer_unordered(at_once)
            .try_collect::<()>()
            .await
    }

    pub(super) async fn after_levels(&self) -> Result<()> {
        if !self.positions.is_empty() {
            // A delayed fader ACK is not proof that a level was applied.
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.resend_lost_levels().await?;
            self.verify(false).await?;
        }
        Ok(())
    }

    /// A fader that stopped on the way to its level missed a packet. The
    /// level is absolute, so it can go out again. Anything outside that way
    /// was moved by someone else and is left to `verify`.
    async fn resend_lost_levels(&self) -> Result<()> {
        for _ in 0..5 {
            let mut lost = self.short_of_level().await?;
            if lost.is_empty() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            let still = self.short_of_level().await?;
            lost.retain(|strip| still.contains(strip));
            for strip in lost {
                let level = self.positions[&strip].level;
                self.write(StripId(strip), "fader", ParamValue::Float(level))
                    .await?;
            }
        }
        Ok(())
    }

    /// For a mixer that reports no changes: read the levels and mutes that
    /// were just sent and send the lost ones again. A fader outside the way to
    /// its level was moved by someone else and stays there. An open is not
    /// sent again here: a strip that is muted now may have been muted by
    /// someone since `open_last` looked.
    pub(super) async fn confirm_sent(&self, sent: &[(u16, Option<f32>, Option<bool>)]) -> Result<()> {
        // Fader positions the mixer cannot tell apart, and the coarsest step
        // it may round a level to.
        const SAME: f32 = 0.0005;
        const ROUNDED: f32 = 0.01;
        for round in 0..=5 {
            let levels = self.levels(sent.iter().map(|row| row.0)).await?;
            let mut lost = Vec::new();
            for (&(strip, level, muted), now) in sent.iter().zip(levels) {
                let before = self.before.get(&strip);
                let level = level.filter(|level| {
                    if self.presses.levels.taken(strip) {
                        return false;
                    }
                    let start = before.map_or(now.0, |b| b.0);
                    let way = start.min(*level)..=start.max(*level);
                    let near = if round == 5 { ROUNDED } else { SAME };
                    start != *level && way.contains(&now.0) && (now.0 - level).abs() > near
                });
                if muted == Some(false) && now.1 {
                    self.presses.leave(strip);
                }
                let muted = muted.filter(|muted| *muted && !now.1 && before.is_none_or(|b| !b.1));
                if level.is_some() || muted.is_some() {
                    lost.push((StripId(strip), level, muted));
                }
            }
            let Some((first, level, _)) = lost.first() else {
                return Ok(());
            };
            ensure!(
                round < 5,
                "The {} of strip {} did not reach the mixer ({} strips)",
                if level.is_some() { "level" } else { "mute" },
                usize::from(first.0) + 1,
                lost.len()
            );
            for (strip, level, muted) in lost {
                if let Some(level) = level {
                    self.write(strip, "fader", ParamValue::Float(level)).await?;
                }
                if let Some(muted) = muted {
                    self.write(strip, "mute", ParamValue::Bool(muted)).await?;
                }
            }
        }
        Ok(())
    }

    async fn short_of_level(&self) -> Result<Vec<u16>> {
        let levels = self.levels(self.positions.keys().copied()).await?;
        Ok(self
            .positions
            .iter()
            .zip(levels)
            .filter(|((strip, _), _)| !self.by_hand(**strip))
            .filter(|((_, row), (now, _))| {
                let way = row.start.min(row.level)..=row.start.max(row.level);
                !row.matches_level(self.driver.as_ref(), *now) && way.contains(now)
            })
            .map(|((&strip, _), _)| strip)
            .collect())
    }

    pub(super) async fn finish(&self) -> Result<()> {
        // A lost level write or a later external edit must never be
        // followed by an unmute at a different gain.
        self.verify(false).await?;
        if self
            .positions
            .values()
            .any(|row| row.muted && !row.target_mute)
        {
            self.released.store(true, Ordering::Release);
            self.release().await?;
            self.verify(true).await?;
        }
        Ok(())
    }
}

/// Whether each strip of this mixer is checked and closed before the recall.
pub(super) fn checks_strips(driver: &dyn DynDriver) -> bool {
    driver.is_hardware()
        && driver.guarded_link_writes()
        && driver.linked_control("fader").is_some()
        && driver.linked_control("mute").is_some()
}

pub(super) fn incomplete(error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("Snapshot recall incomplete: {error}; mixer may be partly changed")
}
