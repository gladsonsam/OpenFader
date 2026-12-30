//! Client-owned groups of input strips. Membership is never saved on the
//! desk. Each mutation and its optional inverse consume different reviews.
use super::{mix_copy::ReviewedLocks, *};
use crate::{drivers::PreparedLocalGroup, protocol::LocalGroupCommand as Request};
use anyhow::{ensure, Context, Result};
use openfader_core::{
    local_group::{Action, Capture, Profile, Progress},
    strip_key_for_index, StripKind,
};

const LIFETIME: Duration = Duration::from_secs(45);

#[derive(Default)]
pub(crate) struct LocalGroups {
    pending: std::sync::Mutex<HashMap<String, Pending>>,
    menus: std::sync::Mutex<HashMap<String, PairMenu>>,
}

/// A menu identifies which pairs the operator actually saw. Its token
/// grants no write and cannot substitute for a fresh one-use capture.
struct PairMenu {
    token: String,
    epoch: u64,
    revision: u64,
    driver: String,
    singles: Vec<String>,
    pairs: Vec<[String; 2]>,
}

impl PairMenu {
    fn selection(&self, keys: &[String]) -> Result<Vec<usize>> {
        let mut selected = Vec::new();
        let mut index = 0;
        while index < keys.len() {
            if self.singles.contains(&keys[index]) {
                index += 1;
            } else {
                ensure!(
                    self.pairs.iter().any(|p| keys[index..].starts_with(p)),
                    "Select both linked inputs"
                );
                selected.push(index);
                index += 2;
            }
        }
        ensure!(!selected.is_empty(), "Select a linked pair");
        Ok(selected)
    }
}

struct Pending {
    driver: String,
    epoch: u64,
    revision: u64,
    created: Instant,
    token: String,
    scope: Scope,
    group: Capture,
    prepared: Option<Box<dyn PreparedLocalGroup>>,
    restore: Option<Vec<String>>,
    interrupted: bool,
}

#[derive(Clone)]
struct Scope {
    strips: Vec<StripId>,
    keys: Vec<String>,
    stamps: Vec<u64>,
    locks: ReviewedLocks,
}

impl Request {
    pub fn writes(&self) -> bool {
        matches!(self.operation.as_str(), "move" | "mute" | "restore")
    }

    pub fn cancels(&self, active: &Self) -> bool {
        self.operation == "cancel"
            && active.writes()
            && self.driver == active.driver
            && self.epoch == active.epoch
            && self.token.is_some()
            && self.token == active.token
            && self.destination.is_none()
            && self.strips.is_none()
            && self.choice.is_none()
            && !self.request_id.is_empty()
            && self.request_id.len() <= 128
    }

    fn validate(&self) -> Result<()> {
        let short = |s: &String| !s.is_empty() && s.len() <= 128;
        let shape = match self.operation.as_str() {
            "inspect" | "inspect_pairs" => {
                self.token.is_none() && self.destination.is_none() && self.strips.is_none()
            }
            "capture" | "capture_pairs" => {
                (if self.operation == "capture_pairs" {
                    self.token.as_ref().is_some_and(short)
                } else {
                    self.token.is_none()
                }) && self.destination.as_ref().is_some_and(short)
                    && self.strips.as_ref().is_some_and(|v| v.iter().all(short))
            }
            "move" | "mute" | "restore" | "cancel" | "keep" => {
                self.token.as_ref().is_some_and(short)
                    && self.destination.is_none()
                    && self.strips.is_none()
            }
            _ => false,
        };
        ensure!(
            shape
                && short(&self.request_id)
                && short(&self.driver)
                && self.choice.is_some() == (self.operation == "move"),
            "Invalid group request"
        );
        Ok(())
    }
}

impl Pending {
    fn matches(&self, req: &Request) -> bool {
        req.token.as_ref() == Some(&self.token)
            && self.driver == req.driver
            && self.epoch == req.epoch
    }

    fn valid(&self, revision: u64) -> bool {
        self.revision == revision && !self.interrupted && self.created.elapsed() < LIFETIME
    }
}

impl LocalGroups {
    pub(crate) fn revoke(&self, writer: &str) {
        self.menus.lock().unwrap().remove(writer);
        self.pending.lock().unwrap().remove(writer);
    }

    pub(crate) fn expire(&self, epoch: u64) {
        self.menus
            .lock()
            .unwrap()
            .retain(|_, menu| menu.epoch == epoch);
        self.pending
            .lock()
            .unwrap()
            .retain(|_, p| p.epoch == epoch && p.created.elapsed() < LIFETIME);
    }

    pub(super) fn interrupt(&self, writer: &str, req: &Request) {
        if let Some(p) = self
            .pending
            .lock()
            .unwrap()
            .get_mut(writer)
            .filter(|p| p.matches(req))
        {
            p.interrupted = true;
        }
    }
}

fn token() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Cannot issue group review"))?;
    Ok(STANDARD.encode(bytes))
}

struct Client<'a> {
    engine: &'a Engine,
    writer: &'a str,
    request: &'a Request,
    revision: u64,
    policy: Policy,
}

impl Client<'_> {
    fn session(&self) -> Result<()> {
        let e = self.engine;
        ensure!(
            e.client_policy_revision(self.writer) == Some(self.revision)
                && e.active_driver() == self.request.driver
                && e.connection_gen.load(Ordering::Acquire) == self.request.epoch
                && !e.reads_suspended.load(Ordering::Acquire)
                && e.hydrating.load(Ordering::Acquire) == 0
                && !e.offline.read().unwrap().active
                && e.link.read().unwrap().state == "connected",
            "Session or access changed"
        );
        Ok(())
    }

    fn check(&self, scope: &Scope) -> Result<()> {
        self.session()?;
        let e = self.engine;
        scope
            .locks
            .monitor_link(e)
            .context("Input connection changed. Review again.")?;
        e.layer_actions
            .lock()
            .unwrap()
            .verify(&scope.strips, &scope.stamps)?;
        for (&strip, key) in scope.strips.iter().zip(&scope.keys) {
            ensure!(
                e.active_strip_key(strip.0).as_ref() == Some(key),
                "Input changed"
            );
            self.policy
                .allow_main_mix(strip, || e.driver_topology(&self.request.driver))?;
            scope.locks.check(e, self.writer, strip, key)?;
        }
        Ok(())
    }

    async fn inspect(&self, profile: Profile) -> Result<Value> {
        let e = self.engine;
        let driver = e.drv(&self.request.driver);
        let topology = driver.topology();
        let mut inputs = Vec::new();
        for family in topology.iter().filter(|f| f.kind == StripKind::In) {
            for index in family.first..family.first + family.count {
                let strip = StripId(u16::try_from(index)?);
                if self
                    .policy
                    .allow_main_mix(strip, || topology.clone())
                    .is_ok()
                    && e.lock_holder(strip.0)
                        .is_none_or(|holder| holder == self.writer)
                {
                    inputs.push(strip);
                }
            }
        }
        let eligible = driver.local_group_targets(&inputs).await?;
        let paired = self.request.operation == "inspect_pairs";
        let candidates = if paired {
            // The optional paired path failing must not disable verified
            // independent inputs. No pair is inferred on an unknown reply.
            driver.local_group_pairs(&inputs).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        self.session()?;
        let key = |s: StripId| strip_key_for_index(&topology, usize::from(s.0));
        let targets = inputs
            .iter()
            .copied()
            .filter(|s| eligible.contains(s))
            .filter_map(key)
            .collect::<Vec<_>>();
        if paired {
            let mut known: HashSet<_> = eligible.iter().copied().collect();
            let mut pairs = Vec::new();
            for [a, b] in candidates {
                ensure!(
                    inputs.contains(&a)
                        && inputs.contains(&b)
                        && known.insert(a)
                        && known.insert(b),
                    "Group links changed. Reopen groups"
                );
                pairs.push([
                    key(a).context("Input unavailable")?,
                    key(b).context("Input unavailable")?,
                ]);
            }
            let mut menus = e.local_groups.menus.lock().unwrap();
            self.session()?;
            menus.remove(self.writer);
            if !pairs.is_empty() {
                let token = token()?;
                let response = json!({"status":"available","profile":profile,"targets":targets,
                    "pairs":pairs,"token":token});
                menus.insert(
                    self.writer.into(),
                    PairMenu {
                        token,
                        epoch: self.request.epoch,
                        revision: self.revision,
                        driver: self.request.driver.clone(),
                        singles: targets,
                        pairs,
                    },
                );
                return Ok(response);
            }
        }
        if targets.len() < 2 {
            return Ok(
                json!({"status":"unavailable","message":"Choose two independent inputs","targets":targets}),
            );
        }
        Ok(json!({"status":"available","profile":profile,"targets":targets}))
    }

    async fn capture(&self, profile: Profile) -> Result<Value> {
        let e = self.engine;
        let req = self.request;
        let keys = req.strips.as_ref().context("Select inputs")?;
        let mut unique = HashSet::new();
        ensure!(
            req.destination.as_ref() == Some(&profile.destination)
                && (2..=profile.max_members).contains(&keys.len())
                && keys.iter().all(|k| unique.insert(k)),
            "Select distinct group inputs"
        );
        let driver = e.drv(&req.driver);
        let topology = driver.topology();
        let strips = keys
            .iter()
            .map(|key| {
                let index = e.resolve_strip(0, Some(key))?;
                ensure!(
                    topology
                        .iter()
                        .any(|f| f.kind == StripKind::In && f.contains(usize::from(index))),
                    "Select inputs"
                );
                Ok(StripId(index))
            })
            .collect::<Result<Vec<_>>>()?;
        // Lock acquisition stamps both histories. Never take the strip
        // lock table while holding the action revision mutex.
        let stamps = e.layer_actions.lock().unwrap().stamp(&strips);
        let scope = Scope {
            stamps,
            locks: ReviewedLocks::capture(e),
            keys: keys.clone(),
            strips,
        };
        let created = Instant::now();
        let check = || self.check(&scope);
        check()?;
        e.levels_rest(&scope.strips)?;
        let paired = if req.operation == "capture_pairs" {
            e.local_groups
                .menus
                .lock()
                .unwrap()
                .get(self.writer)
                .filter(|m| {
                    m.epoch == req.epoch
                        && m.revision == self.revision
                        && m.driver == req.driver
                        && req.token.as_ref() == Some(&m.token)
                })
                .context("Reopen groups")?
                .selection(keys)?
        } else {
            Vec::new()
        };
        let prepared = if paired.is_empty() {
            driver.prepare_local_group(&scope.strips, &check).await?
        } else {
            let pairs = paired
                .iter()
                .map(|&i| [scope.strips[i], scope.strips[i + 1]])
                .collect::<Vec<_>>();
            driver
                .prepare_paired_local_group(&scope.strips, &pairs, &check)
                .await?
        };
        let mut group = prepared.capture().clone();
        check()?;
        ensure!(
            group.members.iter().map(|m| &m.key).eq(keys)
                && group.members.iter().all(|m| !m.source.is_empty()
                    && !m.fader.label.is_empty()
                    && openfader_core::validate_fader(m.fader.value).is_ok()),
            "Incomplete group readback"
        );
        for &i in &paired {
            let (left, right) = (&group.members[i], &group.members[i + 1]);
            ensure!(
                left.fader == right.fader
                    && left.muted == right.muted
                    && left.silent == right.silent,
                "Linked controls disagree"
            );
        }
        for (member, &strip) in group.members.iter().zip(&scope.strips) {
            // A restore can expose or write this level. Do not exceed the
            // operator's cap in either direction.
            if self.policy.allow_mute(strip).is_ok() {
                self.policy.allow_unmute_at(strip, member.fader.value)?;
            } else {
                self.policy.allow_fader(strip, member.fader.value)?;
                group.can_mute = false;
            }
        }
        group.can_mute &= group.members.iter().any(|m| !m.muted);
        group.moves.retain(|m| {
            m.offset_db.is_finite()
                && m.offset_db != 0.0
                && m.levels.len() == scope.strips.len()
                && paired.iter().all(|&i| m.levels[i] == m.levels[i + 1])
                && m.levels.iter().zip(&scope.strips).zip(&group.members).all(
                    |((v, &s), member)| {
                        !v.label.is_empty()
                            && openfader_core::validate_fader(v.value).is_ok()
                            && self.policy.allow_fader(s, v.value).is_ok()
                            && if member.silent {
                                v == &member.fader
                            } else if m.offset_db > 0.0 {
                                v.value > member.fader.value
                            } else {
                                v.value < member.fader.value
                            }
                    },
                )
                && group.members.iter().any(|m| !m.silent)
        });
        ensure!(
            group.can_mute || !group.moves.is_empty(),
            "No group move available"
        );
        let token = token()?;
        let remaining = LIFETIME
            .checked_sub(created.elapsed())
            .context("Review expired")?;
        let mut response = json!({"status":"captured","token":token,"valid_for_ms":remaining.as_millis(),"group":group});
        if !paired.is_empty() {
            let rows = paired
                .iter()
                .map(|&i| [&keys[i], &keys[i + 1]])
                .collect::<Vec<_>>();
            response["pairs"] = json!(rows);
        }
        let mut pending = e.local_groups.pending.lock().unwrap();
        self.session()?;
        ensure!(
            !pending
                .get(self.writer)
                .is_some_and(|p| p.epoch == req.epoch
                    && p.revision == self.revision
                    && p.created.elapsed() < LIFETIME
                    && (p.restore.is_some() || p.prepared.is_none())),
            "Finish the previous group first"
        );
        pending.insert(
            self.writer.into(),
            Pending {
                driver: req.driver.clone(),
                epoch: req.epoch,
                revision: self.revision,
                created,
                token,
                scope,
                group,
                prepared: Some(prepared),
                restore: None,
                interrupted: false,
            },
        );
        Ok(response)
    }

    fn release(&self) -> Result<Value> {
        let mut pending = self.engine.local_groups.pending.lock().unwrap();
        let p = pending
            .get(self.writer)
            .filter(|p| p.matches(self.request))
            .context("Group review expired")?;
        let keep = self.request.operation == "keep";
        // A native Stop may arrive before its restore task starts. Retire
        // the exact owner's token even if that task has not claimed it yet.
        ensure!(
            !keep || (p.restore.is_some() && p.prepared.is_some() && !p.interrupted),
            "Finish the current group"
        );
        pending.remove(self.writer);
        Ok(json!({"status":if keep {"kept"} else {"cancelled"}}))
    }

    async fn write(&self, progress: &mut Progress) -> Result<Value> {
        let e = self.engine;
        let req = self.request;
        let restore = req.operation == "restore";
        let next = token()?;
        let (mut scope, group, mut prepared, inverse) = {
            let mut pending = e.local_groups.pending.lock().unwrap();
            let p = pending
                .get_mut(self.writer)
                .filter(|p| {
                    p.matches(req) && p.valid(self.revision) && p.restore.is_some() == restore
                })
                .context("Group review expired or interrupted")?;
            ensure!(
                req.choice.is_none_or(|i| i < p.group.moves.len())
                    && (req.operation != "mute" || p.group.can_mute),
                "Choose a reviewed action"
            );
            let prepared = p.prepared.take().context("Group busy")?;
            (
                p.scope.clone(),
                p.group.clone(),
                prepared,
                p.restore.clone(),
            )
        };
        let action = if restore {
            Action::Restore
        } else if let Some(choice) = req.choice {
            Action::Move(&group.moves[choice])
        } else {
            Action::Mute
        };
        let mut expected = group.members.clone();
        let changed = if let Some(keys) = inverse {
            keys
        } else {
            for (i, m) in expected.iter_mut().enumerate() {
                match action {
                    Action::Move(v) => m.fader = v.levels[i].clone(),
                    Action::Mute => m.muted = true,
                    Action::Restore => unreachable!(),
                }
            }
            expected
                .iter()
                .zip(&group.members)
                .filter(|(after, before)| after != before)
                .map(|(m, _)| m.key.clone())
                .collect()
        };
        let check = || -> Result<()> {
            self.check(&scope)?;
            ensure!(
                e.local_groups
                    .pending
                    .lock()
                    .unwrap()
                    .get(self.writer)
                    .is_some_and(|p| p.matches(req)
                        && p.valid(self.revision)
                        && p.prepared.is_none()),
                "Group operation interrupted"
            );
            Ok(())
        };
        let outcome = async {
            check()?;
            e.levels_rest(&scope.strips)?;
            let observed = prepared.apply(action, &check, progress).await?;
            check()?;
            ensure!(
                !changed.is_empty()
                    && progress.attempted == changed
                    && observed == expected
                    && progress.pending.is_none()
                    && progress.attempted == progress.confirmed,
                "Incomplete group readback"
            );
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if !progress.attempted.is_empty() {
            e.note_write(self.writer);
            e.touch_holder_locks(self.writer);
            if e.connection_gen.load(Ordering::Acquire) == req.epoch {
                for (key, strip) in scope.keys.iter().zip(&scope.strips) {
                    if progress.attempted.contains(key) {
                        e.queue_strip_repair(strip.0);
                    }
                }
            }
        }
        // Invalidate overlapping shortcuts and group reviews on a possible
        // dispatch, even if a readback or cancellation left it uncertain.
        let ownership = {
            let mut actions = e.layer_actions.lock().unwrap();
            let verified = actions.verify(&scope.strips, &scope.stamps);
            for (key, strip) in scope.keys.iter().zip(&scope.strips) {
                if progress.attempted.contains(key) {
                    actions.ownership_changed(strip.0);
                }
            }
            scope.stamps = actions.stamp(&scope.strips);
            verified
        };
        let mut pending = e.local_groups.pending.lock().unwrap();
        let p = pending
            .get_mut(self.writer)
            .filter(|p| p.matches(req))
            .context("Group interrupted")?;
        if p.interrupted {
            // Preserve a read-ahead Stop until its ordered acknowledgement.
            anyhow::bail!("Group operation interrupted");
        }
        if let Err(err) = outcome.and(ownership).and_then(|_| self.session()) {
            pending.remove(self.writer);
            return Err(err);
        }
        ensure!(p.valid(self.revision), "Group review expired");
        if restore {
            pending.remove(self.writer);
            return Ok(json!({"status":"restored","progress":progress,"members":expected}));
        }
        p.created = Instant::now();
        p.restore = Some(progress.confirmed.clone());
        p.scope = scope;
        p.prepared = Some(prepared);
        p.token = next;
        Ok(
            json!({"status":"verified","choice":req.choice,"progress":progress,"members":expected,
            "token":p.token,"valid_for_ms":LIFETIME.as_millis()}),
        )
    }

    async fn execute(&self, progress: &mut Progress) -> Result<Value> {
        let req = self.request;
        req.validate()?;
        if matches!(req.operation.as_str(), "cancel" | "keep") {
            return self.release();
        }
        self.session()?;
        let driver = self.engine.drv(&req.driver);
        let Some(profile) = driver.local_group_profile() else {
            return Ok(json!({"status":"unavailable","message":"Input groups unavailable"}));
        };
        let _lane = crate::engine::turn(&self.engine.native_lane).await.context("Mixer busy")?;
        let _routing = crate::engine::turn(&self.engine.routing_mutation)
            .await
            .context("Routing busy")?;
        match req.operation.as_str() {
            "inspect" | "inspect_pairs" => self.inspect(profile).await,
            "capture" | "capture_pairs" => self.capture(profile).await,
            _ => self.write(progress).await,
        }
    }
}

impl Engine {
    pub(super) async fn apply_local_group(
        &self,
        request: Request,
        writer: &str,
        revision: u64,
    ) -> Event {
        let client = Client {
            engine: self,
            writer,
            request: &request,
            revision,
            policy: self.policy_of(writer),
        };
        let mut progress = Progress::default();
        let result = client.execute(&mut progress).await.unwrap_or_else(|error| {
            let status = if progress.pending.is_some() {
                "uncertain"
            } else if progress.attempted.is_empty() {
                "refused"
            } else {
                "interrupted"
            };
            json!({"status":status,"message":error.to_string(),"progress":progress})
        });
        Event::LocalGroupResult {
            request_id: request.request_id,
            driver: request.driver,
            epoch: request.epoch,
            operation: request.operation,
            result,
        }
    }
}
