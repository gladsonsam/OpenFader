//! Absolute Main faders for a pinned strip. Current mix selection is never
//! changed. A capture has one physical writer and one or two mandatory legs.
use super::*;
use crate::drivers::PreparedMainLevel;
use anyhow::{ensure, Context, Result};
use openfader_core::{
    layer_action::{Control, Number},
    local_group::{MainLevelProfile as Profile, Member},
    strip_index_for_key, strip_key_for_index,
};
use std::sync::OnceLock;

const EXPIRED: &str = "Main changed. Review again.";
const UNAVAILABLE: &str = "Main level unavailable";
type Mailbox = mpsc::WeakUnboundedSender<SharedEvent>;

pub(super) struct Permit {
    id: String,
    epoch: u64,
    driver: String,
    keys: Vec<String>,
    started: Instant,
    interrupted: bool,
    ready: Option<(Scope, Box<dyn PreparedMainLevel>)>,
}

impl Permit {
    fn matches(&self, req: &MonitorGroupCommand) -> bool {
        req.capture_id.as_ref() == Some(&self.id)
            && self.epoch == req.epoch
            && self.driver == req.driver
    }

    pub(super) fn fresh(&self, epoch: u64) -> bool {
        self.epoch == epoch && self.started.elapsed() < target::LIFETIME
    }
}

impl MonitorGroups {
    // A read-ahead Stop precedes the ordered cancel. Drop the prepared
    // provider now, retaining a tombstone for that acknowledgement.
    pub(super) fn stop_main(&mut self, writer: &str, req: &MonitorGroupCommand) {
        if let Some(p) = self
            .levels
            .get_mut(writer)
            .and_then(|list| list.iter_mut().find(|p| p.matches(req)))
        {
            p.interrupted = true;
            p.ready = None;
        }
    }

    pub(super) fn cancel_main(&mut self, writer: &str, req: &MonitorGroupCommand) -> bool {
        let Some(active) = self.levels.get_mut(writer) else {
            return false;
        };
        let Some(index) = active.iter().position(|p| p.matches(req)) else {
            return false;
        };
        active.swap_remove(index);
        true
    }

    fn main(&mut self, client: &Client<'_>) -> Result<&mut Permit> {
        self.levels
            .get_mut(client.writer)
            .and_then(|active| active.iter_mut().find(|p| p.matches(client.req)))
            .filter(|p| !p.interrupted && p.fresh(client.req.epoch))
            .context(EXPIRED)
    }
}

struct Client<'a> {
    engine: &'a Engine,
    req: &'a MonitorGroupCommand,
    writer: &'a str,
    policy: u64,
    mailbox: Mailbox,
}

struct Scope {
    started: Instant,
    owner: Mailbox,
    policy: u64,
    profile: Profile,
    max_tick: u16,
    strips: Vec<StripId>,
    locks: ReviewedLocks,
    stamps: Vec<u64>,
}

fn number(driver: &dyn DynDriver, intervals: u16, tick: u16) -> Result<Number> {
    ensure!(tick <= intervals, "Choose a Main position");
    let value = f32::from(tick) / f32::from(intervals);
    driver
        .layer_scene_number(Control::Fader, value)
        .filter(|n| n.value == value && !n.label.is_empty())
        .context(UNAVAILABLE)
}

impl Scope {
    fn report(&self, members: &[Member]) -> Value {
        json!({"destination":self.profile.destination,"intervals":self.profile.intervals,
            "max_tick":self.max_tick,"members":members})
    }
}

impl Client<'_> {
    fn active(&self, entry: &ClientEntry, owner: &Mailbox) -> bool {
        owner
            .upgrade()
            .is_some_and(|m| !m.is_closed() && m.same_channel(&entry.mailbox))
            && self
                .engine
                .policy_revisions
                .read()
                .unwrap()
                .get(self.writer)
                == Some(&self.policy)
            && self.engine.connection_generation() == self.req.epoch
            && self.engine.active_driver() == self.req.driver
            && self.engine.link.read().unwrap().state == "connected"
    }

    fn check(&self, scope: &Scope, level: Option<&Number>) -> Result<()> {
        let e = self.engine;
        e.monitor_session(self.req, self.writer)?;
        let driver = e.active_drv();
        ensure!(
            scope.started.elapsed() < target::LIFETIME
                && self.policy == scope.policy
                && e.sync_state
                    .lock()
                    .unwrap()
                    .master_recovery
                    .as_ref()
                    .is_none_or(|r| scope.started >= r.since)
                && e.main_level_profile(driver.as_ref()).as_ref() == Some(&scope.profile),
            EXPIRED
        );
        e.layer_actions
            .lock()
            .unwrap()
            .verify(&scope.strips, &scope.stamps)?;
        let clients = e.clients.read().unwrap();
        let client = clients.get(self.writer).context(EXPIRED)?;
        ensure!(self.active(client, &scope.owner), EXPIRED);
        let keys = self.req.strips.as_ref().context(EXPIRED)?;
        for (key, &strip) in keys.iter().zip(&scope.strips) {
            ensure!(e.active_strip_key(strip.0).as_ref() == Some(key), EXPIRED);
            scope.locks.check(e, self.writer, strip, key)?;
            client.policy.allow_source(strip, || driver.topology())?;
            if let Some(n) = level {
                client.policy.allow_fader(strip, n.value)?;
            }
        }
        if level.is_some() {
            ensure!(
                e.monitor_groups.lock().unwrap().main(self)?.ready.is_none(),
                EXPIRED
            );
        }
        Ok(())
    }

    async fn capture(&self, keys: &[String]) -> Result<Value> {
        let e = self.engine;
        let driver = e.active_drv();
        let profile = e.main_level_profile(driver.as_ref()).context(UNAVAILABLE)?;
        ensure!(
            self.req.destination.as_ref() == Some(&profile.destination)
                && (keys.len() == 1
                    || (profile.shared_levels && keys.len() == 2 && keys[0] != keys[1])),
            "Choose one input or linked pair"
        );
        let strips = keys
            .iter()
            .map(|key| {
                ensure!(profile.strips.contains(key), UNAVAILABLE);
                Ok(StripId(e.resolve_strip(0, Some(key))?))
            })
            .collect::<Result<Vec<_>>>()?;
        let policy = e.policy_of(self.writer);
        for &strip in &strips {
            policy.allow_fader(strip, 0.0)?;
        }
        let limit = policy
            .max_fader
            .context("This mixer has no known level scale")?;
        openfader_core::validate_fader(limit)?;
        let mut max_tick = (limit * f32::from(profile.intervals)).round() as u16;
        if f32::from(max_tick) / f32::from(profile.intervals) > limit {
            max_tick -= 1;
        }
        let stamps = e.layer_actions.lock().unwrap().stamp(&strips);
        let scope = Scope {
            started: Instant::now(),
            owner: self.mailbox.clone(),
            policy: self.policy,
            profile,
            strips,
            max_tick,
            stamps,
            locks: ReviewedLocks::capture(e),
        };
        let check = || self.check(&scope, None);
        check()?;
        e.levels_rest(&scope.strips)?;
        {
            let mut groups = e.monitor_groups.lock().unwrap();
            groups.expire(self.req.epoch);
            if let Some(list) = groups.levels.get_mut(self.writer) {
                list.retain(|p| !p.keys.iter().any(|key| keys.contains(key)));
            }
        }
        let review = driver
            .clone()
            .prepare_main_level(&scope.strips, &check)
            .await
            .context(if keys.len() == 1 {
                UNAVAILABLE
            } else {
                "Linked Main level unavailable"
            })?;
        let members = review.members();
        let first = members.first().context(UNAVAILABLE)?;
        let tick = (first.fader.value * f32::from(scope.profile.intervals)).round() as u16;
        ensure!(
            members.iter().map(|m| &m.key).eq(keys)
                && first.fader == number(driver.as_ref(), scope.profile.intervals, tick)?
                && members.iter().all(|m| !m.source.is_empty()
                    && m.fader == first.fader
                    && m.muted == first.muted
                    && m.silent == (tick == 0))
                && (max_tick != 0 || tick != 0),
            "Main level changed or unavailable"
        );
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!(UNAVAILABLE))?;
        let id = STANDARD.encode(bytes);
        check()?;
        let clients = e.clients.read().unwrap();
        ensure!(
            clients
                .get(self.writer)
                .is_some_and(|c| self.active(c, &scope.owner)),
            EXPIRED
        );
        let remaining = target::LIFETIME
            .saturating_sub(scope.started.elapsed())
            .as_millis();
        ensure!(remaining > 0, EXPIRED);
        let result = json!({"status":"captured","capture_id":id,"valid_for_ms":remaining,
            "main":scope.report(members)});
        e.monitor_groups
            .lock()
            .unwrap()
            .levels
            .entry(self.writer.into())
            .or_default()
            .push(Permit {
                id,
                epoch: self.req.epoch,
                driver: self.req.driver.clone(),
                keys: keys.to_vec(),
                started: scope.started,
                interrupted: false,
                ready: Some((scope, review)),
            });
        Ok(result)
    }

    async fn apply(&self, keys: &[String], tick: u16, sent: &OnceLock<Instant>) -> Result<Value> {
        let e = self.engine;
        let (scope, review) = {
            let mut groups = e.monitor_groups.lock().unwrap();
            let permit = groups.main(self)?;
            let ready = permit.ready.take().context(EXPIRED)?;
            ensure!(permit.keys == keys, EXPIRED);
            ready
        };
        ensure!(
            self.req.destination.as_ref() == Some(&scope.profile.destination)
                && tick <= scope.max_tick,
            "Choose a permitted Main position"
        );
        let level = number(e.active_drv().as_ref(), scope.profile.intervals, tick)?;
        let mut members = review.members().to_vec();
        ensure!(
            members.iter().all(|m| m.fader != level),
            "Choose a different Main position"
        );
        let expected = Expected::main_level(keys, level.value)?;
        let check = |dispatch| {
            self.check(&scope, Some(&level))?;
            if dispatch {
                ensure!(sent.set(Instant::now()).is_ok(), "Main level already sent");
            }
            Ok(())
        };
        check(false)?;
        e.levels_rest(&scope.strips)?;
        let result = async {
            let reads = review.set(&level, &check).await.context(EXPIRED)?;
            let progress = Progress {
                attempted: 1,
                confirmed: 1,
                pending: None,
                readbacks: reads,
            };
            expected.validate_sends(&progress, *sent.get().context(EXPIRED)?, true)?;
            check(false)?;
            e.publish_sends(&progress, &[], None)?;
            check(false)?;
            for member in &mut members {
                member.fader = level.clone();
                member.silent = tick == 0;
            }
            Ok(json!({"status":"verified","progress":progress,"main":scope.report(&members)}))
        }
        .await;
        if result.is_err() && sent.get().is_some() && e.connection_generation() == self.req.epoch {
            e.repair_batch(&self.req.driver, &[], &expected);
        }
        result
    }

    async fn run(&self, sent: &OnceLock<Instant>) -> Result<Value> {
        let req = self.req;
        req.validate()?;
        self.engine.monitor_session(req, self.writer)?;
        let keys = req.strips.as_deref().context("Choose an input")?;
        ensure!(
            req.offset_db.is_none()
                && (1..=2).contains(&keys.len())
                && keys.iter().all(|key| !key.is_empty() && key.len() <= 128),
            "Invalid Main selection"
        );
        let _lane = crate::engine::turn(&self.engine.native_lane).await.context("Mixer busy")?;
        let _routing = crate::engine::turn(&self.engine.routing_mutation)
            .await
            .context("Routing busy")?;
        match (req.operation.as_str(), req.tick, &req.capture_id) {
            ("main_capture", None, None) => self.capture(keys).await,
            ("move", Some(tick), Some(_)) => self.apply(keys, tick, sent).await,
            _ => anyhow::bail!("Invalid Main action"),
        }
    }
}

impl Engine {
    pub(super) fn main_level_profile(&self, driver: &dyn DynDriver) -> Option<Profile> {
        let profile = driver.main_level_profile()?;
        let topology = driver.topology();
        let kind = |key: &str| {
            let i = strip_index_for_key(&topology, key)?;
            (strip_key_for_index(&topology, i)?.as_str() == key)
                .then(|| topology.iter().find(|f| f.contains(i)).map(|f| f.kind))
                .flatten()
        };
        let mut seen = HashSet::new();
        let driver_id = self.active_driver();
        let dropped = self.param_dropped.read().unwrap();
        (kind(&profile.destination) == Some(StripKind::Main)
            && profile.intervals > 0
            && driver.fader_grid()?.intervals == profile.intervals
            && (1..=MAX_STRIPS).contains(&profile.strips.len())
            && profile
                .strips
                .iter()
                .all(|k| seen.insert(k) && kind(k) == Some(StripKind::In))
            && ["fader", "mute", "pan"].iter().all(|field| {
                driver.capabilities().contains(field)
                    && !dropped.contains(&(driver_id.clone(), (*field).into()))
            }))
        .then_some(profile)
    }

    pub(in super::super) async fn apply_main_level(
        &self,
        req: MonitorGroupCommand,
        writer: &str,
        policy: u64,
    ) {
        let Some(mailbox) = self
            .clients
            .read()
            .unwrap()
            .get(writer)
            .map(|c| c.mailbox.downgrade())
        else {
            return;
        };
        let actor = Client {
            engine: self,
            req: &req,
            writer,
            policy,
            mailbox,
        };
        let sent = OnceLock::new();
        let result = actor.run(&sent).await;
        let attempted = sent.get().is_some();
        // The requester may have detached and been replaced under the same
        // display name. Bind both acknowledgement and activity to its mailbox.
        let _sync = self.sync_state.lock().unwrap();
        let mut clients = self.clients.write().unwrap();
        let Some(client) = clients.get_mut(writer) else {
            return;
        };
        if actor
            .mailbox
            .upgrade()
            .is_none_or(|c| !c.same_channel(&client.mailbox))
        {
            return;
        }
        let current = actor.active(client, &actor.mailbox)
            && !self.reads_suspended.load(Ordering::Acquire)
            && self.hydrating.load(Ordering::Acquire) == 0
            && !self.offline.read().unwrap().active;
        if attempted && current {
            client.last_write = Some(Instant::now());
            self.touch_holder_locks(writer);
        }
        let result = result
            .and_then(|value| {
                ensure!(current, EXPIRED);
                Ok(value)
            })
            .unwrap_or_else(|err| {
                // Match the other monitor_group paths. Only a dispatched
                // write can be uncertain. Never count a lost readback.
                let mut progress = Progress::default();
                let (status, message) = if attempted {
                    progress.attempted = 1;
                    progress.pending = req
                        .strips
                        .as_ref()
                        .and_then(|keys| keys.first())
                        .map(|key| (key.clone(), "fader".to_owned()));
                    ("uncertain", "Check Main level".to_owned())
                } else {
                    ("rejected", err.to_string())
                };
                json!({"status":status,"message":message,"progress":progress})
            });
        Self::push_to(
            client,
            SharedEvent::new(Event::MonitorGroupResult {
                request_id: req.request_id,
                driver: req.driver,
                epoch: req.epoch,
                operation: req.operation,
                result,
            }),
        );
        self.notify.notify_one();
    }
}
