//! One fader that takes its time to a level. It moves like the levels of a
//! recall, and ends for the same hands.

use super::*;
use crate::protocol::{LevelFadeCommand, LevelFadeStatus};
use anyhow::{anyhow, ensure, Result};
use scene_recall::{Glide, Ordered};

/// The same as the longest fade of a recall.
const LONGEST: u64 = 60_000;

struct Fading {
    engine: Arc<Engine>,
    glide: Arc<Glide>,
    req: LevelFadeCommand,
    writer: String,
    policy_revision: u64,
    members: Vec<StripId>,
    ordered: Ordered,
}

fn result(req: LevelFadeCommand, status: LevelFadeStatus, message: Option<String>) -> Event {
    Event::LevelFadeResult {
        request_id: req.request_id,
        driver: req.driver,
        epoch: req.epoch,
        key: req.key,
        status,
        message,
    }
}

impl Engine {
    /// `None` when the fader is on its way. The result follows.
    pub(super) async fn apply_level_fade(
        &self,
        req: LevelFadeCommand,
        writer: &str,
        (policy, policy_revision): (&Policy, u64),
        out: &mut Vec<Event>,
    ) -> Option<Event> {
        // The fade goes on when the device that asked for it is gone.
        let ordered = self.recall_orders.begin(writer);
        let begun = self
            .begin_level_fade(&req, writer, (policy, policy_revision), out)
            .await;
        match begun {
            Ok((Some(glide), members)) => {
                let engine = self.me.get().and_then(Weak::upgrade)?;
                let writer = writer.to_owned();
                tokio::spawn(Self::follow_level_fade(Fading {
                    engine,
                    glide,
                    req,
                    writer,
                    policy_revision,
                    members,
                    ordered,
                }));
                None
            }
            Ok((None, _)) if req.level.is_some() => {
                Some(result(req, LevelFadeStatus::Arrived, None))
            }
            Ok((None, _)) => Some(result(req, LevelFadeStatus::Taken, None)),
            Err(error) => {
                let message = Some(error.to_string());
                Some(result(req, LevelFadeStatus::Refused, message))
            }
        }
    }

    /// Nothing is on its way when the fader already is where it goes, or when
    /// the command only ends a fade.
    async fn begin_level_fade(
        &self,
        req: &LevelFadeCommand,
        writer: &str,
        (policy, policy_revision): (&Policy, u64),
        out: &mut Vec<Event>,
    ) -> Result<(Option<Arc<Glide>>, Vec<StripId>)> {
        let level = req.level.map(openfader_core::validate_fader).transpose()?;
        ensure!(
            req.fade_ms <= LONGEST,
            "The fade can take 60 seconds at most"
        );
        ensure!(
            self.session_live(&req.driver, req.epoch),
            "The mixer connection changed. Try again"
        );
        ensure!(
            !self.offline.read().unwrap().active,
            "Levels cannot fade while you work offline"
        );
        let drv = self.drv(&req.driver);
        ensure!(drv.follows_hands(), "This mixer cannot fade a level");
        let strip = self.resolve_strip(0, Some(&req.key))?;
        ensure!(
            self.output_relationship_witness(&req.driver, &req.key, "master")?
                .is_none()
                && drv
                    .interactive_send_context(StripId(strip), "fader")?
                    .is_none(),
            "This fader cannot fade"
        );
        let allow = |strip: StripId| {
            policy.allow_source(strip, || self.driver_topology(&req.driver))?;
            policy.allow_fader(strip, level.unwrap_or(0.0))?;
            self.ensure_unlocked(strip.0, writer)
                .map_err(|_| anyhow!("The channel is locked"))
        };
        allow(StripId(strip))?;
        let mut members = drv.control_members(StripId(strip), "fader").await?;
        if !members.contains(&StripId(strip)) {
            members.push(StripId(strip));
        }
        for &member in &members {
            allow(member)?;
        }
        let guarded = self.guarded_input_control(&req.driver, strip, "fader")
            || self.guarded_bus_master(&req.driver, strip);
        ensure!(
            self.reserve_native_request(writer, req.epoch, &req.request_id),
            "This fade was already sent"
        );
        // Another fade of this fader ends here.
        self.take_levels(&members).await;
        self.forget_moves(&members);
        let start = drv.get_fader(StripId(strip)).await?;
        ensure!(
            self.session_live(&req.driver, req.epoch)
                && self.client_policy_revision(writer) == Some(policy_revision),
            "The mixer or your access changed. Try again"
        );
        let Some(level) = level.filter(|level| *level != start) else {
            self.show_level(&req.driver, req.epoch, strip, start, writer, out)
                .await?;
            return Ok((None, members));
        };
        self.note_writer_activity(writer);
        let glide = self.begin_fade(strip, (start, level), &members, guarded);
        Ok((Some(glide), members))
    }

    /// Clients saw the fader on its way. Tell them where it is.
    async fn show_level(
        &self,
        driver: &str,
        epoch: u64,
        strip: u16,
        level: f32,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Result<()> {
        let level = json!(level);
        let read = self
            .refresh_input_control((driver, epoch), strip, "fader", &level)
            .await?;
        let authority = if read.is_some() { "verified" } else { "accepted" };
        out.push(Event::Param {
            ch: strip,
            field: "fader".to_string(),
            value: read.unwrap_or(level),
            by: Some(writer.to_string()),
            key: self.active_strip_key(strip),
            authority: Some(authority.to_string()),
        });
        Ok(())
    }

    /// Nothing waits for this: it holds no lock and is not a command.
    async fn follow_level_fade(job: Fading) {
        let Fading {
            engine,
            glide,
            req,
            writer,
            policy_revision,
            members,
            ordered: _ordered,
        } = job;
        let check = || {
            ensure!(!glide.replaced(), "A scene was recalled");
            ensure!(
                engine.session_live(&req.driver, req.epoch),
                "The mixer connection changed"
            );
            ensure!(
                engine.recall_revision(&writer) == Some(policy_revision),
                "Your access changed"
            );
            for member in &members {
                engine
                    .ensure_unlocked(member.0, &writer)
                    .map_err(|_| anyhow!("The channel was locked"))?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let moved = engine
            .run_glide(&glide, req.fade_ms.max(1), &req.driver, &check)
            .await;
        engine.finish_glide(&glide);
        let (status, message) = match moved {
            Ok(()) if glide.kept() > 0 => (LevelFadeStatus::Taken, None),
            Ok(()) => {
                engine.publish_glide(&glide, &writer).await;
                engine.touch_holder_locks(&writer);
                (LevelFadeStatus::Arrived, None)
            }
            Err(error) => {
                let session = (req.driver.as_str(), req.epoch);
                engine.repair_interrupted_fade(session, &glide.strips(), &mut Vec::new());
                (LevelFadeStatus::Stopped, Some(error.to_string()))
            }
        };
        engine.unicast(&writer, result(req, status, message));
    }
}
