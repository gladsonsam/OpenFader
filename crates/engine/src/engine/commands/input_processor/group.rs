//! Temporary, independent input processor edits. An operator chooses one
//! common native offset. No member is silently clamped, skipped or retried.
use super::{super::mix_copy::ReviewedLocks, *};
use crate::{drivers::PreparedProcessorInput, protocol::ProcessorGroupCommand as Request};
use anyhow::{ensure, Context, Result};
use openfader_core::{params::ParamKind, strip_key_for_index, StripKind};
mod review;
pub(crate) use review::ProcessorGroups;
use review::*;

const LIFETIME: Duration = Duration::from_secs(45);

struct Client<'a> {
    e: &'a Engine,
    writer: &'a str,
    req: &'a Request,
    revision: u64,
}

#[derive(Default)]
struct Progress {
    receipts: Vec<Value>,
    pending: Option<String>,
}

impl Client<'_> {
    fn session(&self, started: Instant) -> Result<()> {
        let e = self.e;
        ensure!(
            e.client_policy_revision(self.writer) == Some(self.revision)
                && e.active_driver() == self.req.driver
                && e.connection_gen.load(Ordering::Acquire) == self.req.epoch
                && !e.reads_suspended.load(Ordering::Acquire)
                && e.hydrating.load(Ordering::Acquire) == 0
                && !e.offline.read().unwrap().active
                && started.elapsed() < LIFETIME,
            "Session or access changed"
        );
        let sync = e.sync_state.lock().unwrap();
        ensure!(
            e.link.read().unwrap().state == "connected"
                && sync
                    .master_recovery
                    .as_ref()
                    .is_none_or(|r| started >= r.since),
            "Input connection changed"
        );
        Ok(())
    }

    fn check(&self, scope: &Scope) -> Result<()> {
        self.session(scope.started)?;
        let e = self.e;
        let driver = e.drv(&self.req.driver);
        let topology = driver.topology();
        let policy = e.policy_of(self.writer);
        let field = &scope.field;
        ensure!(
            self.field(field.id).as_ref() == Some(field),
            "Setting unavailable"
        );
        let def = e
            .registry(&self.req.driver)
            .find(field.id)
            .context("Missing setting")?;
        e.layer_actions
            .lock()
            .unwrap()
            .verify(&scope.strips, &scope.stamps)?;
        for (&strip, key) in scope.strips.iter().zip(&scope.keys) {
            ensure!(
                e.active_strip_key(strip.0).as_ref() == Some(key)
                    && topology.iter().any(|f| f.kind == StripKind::In
                        && f.contains(strip.0.into())
                        && driver.param_applies_at(def, f, strip)),
                "Setting unavailable on {key}"
            );
            policy.allow_direct_edit(strip, || topology.clone())?;
            scope.locks.check(e, self.writer, strip, key)?;
        }
        Ok(())
    }

    async fn inspect(&self, started: Instant) -> Result<Value> {
        let driver = self.e.drv(&self.req.driver);
        let fields = driver
            .processor_group_fields()
            .iter()
            .filter_map(|id| self.field(id))
            .collect::<Vec<_>>();
        if fields.is_empty() {
            return Ok(
                json!({"status":"unsupported","message":"No grouped input settings available"}),
            );
        }
        let topology = driver.topology();
        let policy = self.e.policy_of(self.writer);
        let mut inputs = Vec::new();
        for family in topology.iter().filter(|f| f.kind == StripKind::In) {
            for index in family.first..family.first + family.count {
                let strip = StripId(u16::try_from(index)?);
                if policy.allow_direct_edit(strip, || topology.clone()).is_ok()
                    && self.e.lock_holder(strip.0).is_none_or(|w| w == self.writer)
                    && fields.iter().any(|field| {
                        self.e
                            .registry(&self.req.driver)
                            .find(field.id)
                            .is_some_and(|def| driver.param_applies_at(def, family, strip))
                    })
                {
                    inputs.push(strip);
                }
            }
        }
        let available = driver.independent_layer_inputs(&inputs).await?;
        self.session(started)?;
        let keys: Vec<_> = inputs
            .into_iter()
            .filter(|s| available.contains(s))
            .filter_map(|s| strip_key_for_index(&topology, s.0.into()))
            .collect();
        Ok(json!({"status":"available","fields":fields,"strips":keys}))
    }

    async fn capture(&self, started: Instant) -> Result<Value> {
        self.e.processor_groups.revoke(self.writer);
        let field = self
            .field(self.req.field.as_deref().context("Select a setting")?)
            .context("Setting unavailable for groups")?;
        let keys = self.req.strips.clone().context("Select inputs")?;
        let strips = keys
            .iter()
            .map(|key| self.e.resolve_strip(0, Some(key)).map(StripId))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            strips.len() >= 2 && strips.iter().collect::<HashSet<_>>().len() == strips.len(),
            "Select different inputs"
        );
        let stamps = self.e.layer_actions.lock().unwrap().stamp(&strips);
        let scope = Scope {
            keys,
            strips,
            stamps,
            started,
            field,
            locks: ReviewedLocks::capture(self.e),
        };
        let check = || self.check(&scope);
        check()?;
        let driver = self.e.drv(&self.req.driver);
        ensure!(
            driver.independent_layer_inputs(&scope.strips).await? == scope.strips,
            "Select independent inputs"
        );
        let mut inputs = Vec::new();
        let mut members = Vec::new();
        for (key, &strip) in scope.keys.iter().zip(&scope.strips) {
            let review = driver
                .clone()
                .prepare_processor_input(strip, field.id, &check)
                .await
                .map_err(|e| anyhow::anyhow!("{key}: {e}"))?;
            let position = field.position(self.e, review.current()?)?;
            members.push(json!({"key":key,"before_db":field.db(position)}));
            inputs.push(Input { review, position });
        }
        for input in &inputs {
            input.review.current()?;
        }
        check()?;
        let steps = field.common_steps(&inputs);
        ensure!(!steps.is_empty(), "No common threshold change");
        let deltas: Vec<_> = steps.iter().map(|&step| field.offset(step)).collect();
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Cannot issue group review"))?;
        let token = STANDARD.encode(bytes);
        let valid = LIFETIME
            .checked_sub(started.elapsed())
            .context("Review expired")?;
        self.e.processor_groups.0.lock().unwrap().insert(
            self.writer.into(),
            Pending {
                driver: self.req.driver.clone(),
                epoch: self.req.epoch,
                revision: self.revision,
                token: token.clone(),
                started,
                stop: Arc::default(),
                plan: Some(Plan {
                    scope,
                    steps,
                    inputs,
                }),
            },
        );
        Ok(
            json!({"status":"captured","token":token,"field":field.id,"members":members,
            "deltas_db":deltas,"valid_for_ms":valid.as_millis()}),
        )
    }

    async fn apply(&self, progress: &mut Progress) -> Result<Value> {
        let (
            Plan {
                scope,
                steps,
                mut inputs,
            },
            stop,
        ) = self.e.processor_groups.take(self)?;
        let field = scope.field;
        let delta = steps
            .into_iter()
            .find(|&s| Some(field.offset(s)) == self.req.delta_db)
            .context("Choose a reviewed threshold change")?;
        let ready = || {
            ensure!(!stop.load(Ordering::Acquire), "Group stopped");
            self.check(&scope)
        };
        ready()?;
        ensure!(
            self.e
                .drv(&self.req.driver)
                .independent_layer_inputs(&scope.strips)
                .await?
                == scope.strips,
            "Input links changed"
        );
        // Reread every member before the first write, including inputs that
        // did not send a change notification while the sheet was open.
        for input in &inputs {
            input.review.recheck(&ready).await?;
        }
        for (i, (key, strip)) in scope.keys.iter().zip(&scope.strips).enumerate() {
            let (earlier, rest) = inputs.split_at_mut(i);
            let (input, later) = rest.split_first_mut().context("Missing member")?;
            let attempted = AtomicBool::new(false);
            let check = || {
                // Stop blocks further dispatch but a member in flight still
                // gets its complete readback when access remains valid.
                if attempted.load(Ordering::Acquire) {
                    self.check(&scope)
                } else {
                    ready()
                }
            };
            let before_dispatch = || {
                for other in earlier.iter().chain(later.iter()) {
                    other.review.current()?;
                }
                ready()?;
                attempted.store(true, Ordering::Release);
                Ok(())
            };
            let desired = input.position + delta;
            let started = Instant::now();
            let result = input
                .review
                .move_to(field.db(desired) as f32, &check, &before_dispatch)
                .await;
            if attempted.load(Ordering::Acquire) {
                progress.pending = Some(key.clone());
            }
            let observed = result.map_err(|e| anyhow::anyhow!("{key}: {e}"))?;
            let actual = input.review.current()?;
            self.check(&scope)?;
            ensure!(
                progress.pending.is_some()
                    && observed >= started
                    && field.position(self.e, actual)? == desired,
                "Unconfirmed input {key}"
            );
            self.e.publish_processor_values(
                field.id,
                &[(strip.0, &ParamValue::Float(actual), observed)],
            )?;
            progress.receipts.push(json!({"key":key,"field":field.id,
                "before_db":field.db(input.position),"after_db":field.db(desired)}));
            progress.pending = None;
        }
        self.check(&scope)?;
        for input in &inputs {
            input.review.current()?;
        }
        Ok(json!({"status":"verified","receipts":progress.receipts}))
    }

    async fn execute(&self, progress: &mut Progress) -> Result<Value> {
        self.req.validate()?;
        if self.req.operation == "cancel" {
            return self.e.processor_groups.cancel(self.writer, self.req);
        }
        let started = Instant::now();
        self.session(started)?;
        let _lane = self.e.native_lane.try_lock().context("Mixer busy")?;
        let _routing = self.e.routing_mutation.try_lock().context("Routing busy")?;
        match self.req.operation.as_str() {
            "inspect" => self.inspect(started).await,
            "capture" => self.capture(started).await,
            "apply" => self.apply(progress).await,
            _ => anyhow::bail!("Invalid processor group operation"),
        }
    }
}

impl Engine {
    pub(in super::super) async fn apply_processor_group(
        &self,
        req: Request,
        writer: &str,
        revision: u64,
    ) -> Event {
        let mut progress = Progress::default();
        let result = Client {
            e: self,
            req: &req,
            writer,
            revision,
        }
        .execute(&mut progress)
        .await;
        if !progress.receipts.is_empty() || progress.pending.is_some() {
            self.note_write(writer);
            self.touch_holder_locks(writer);
        }
        let result=result.unwrap_or_else(|error|{
            let status=if progress.pending.is_some(){"uncertain"}
                else if !progress.receipts.is_empty(){"partial"}else{"rejected"};
            json!({"status":status,"message":error.to_string(),"receipts":progress.receipts,"pending":progress.pending})
        });
        Event::ProcessorGroupResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
