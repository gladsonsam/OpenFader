//! A reviewed sequence of explicit input controls. No server-side loop
//! can advance a plan. Every step consumes its own operator's current token.
use super::*;
use crate::protocol::LayerActionCommand as Request;
use anyhow::{anyhow, ensure, Result};
use openfader_core::layer_action::{Control, SceneInput, Setting, State, Step};
use openfader_core::{strip_key_for_index, StripKind};

mod custom;
mod remap;
mod scene;

const MAX_STEPS: usize = 8;
const LIFETIME: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct LayerActions {
    plans: HashMap<String, Review>,
    revisions: HashMap<StripId, u64>,
}

impl LayerActions {
    // A peer can acquire and release a lock, or run and reverse another
    // action, while the operator is reviewing the original plan.
    pub(in crate::engine) fn ownership_changed(&mut self, ch: u16) {
        let rev = self.revisions.entry(StripId(ch)).or_default();
        *rev = rev.wrapping_add(1);
    }

    pub(super) fn stamp(&self, strips: &[StripId]) -> Vec<u64> {
        strips
            .iter()
            .map(|s| self.revisions.get(s).copied().unwrap_or_default())
            .collect()
    }

    pub(super) fn verify(&self, strips: &[StripId], stamp: &[u64]) -> Result<()> {
        ensure!(
            strips.len() == stamp.len()
                && strips.iter().zip(stamp).all(|(s, expected)| self
                    .revisions
                    .get(s)
                    .copied()
                    .unwrap_or_default()
                    == *expected),
            "Strip ownership changed. Review again."
        );
        Ok(())
    }
}

#[derive(Clone)]
struct Action {
    strip: String,
    desired: Setting,
}

impl Action {
    fn authorize(&self, policy: &Policy, strip: StripId) -> Result<()> {
        match &self.desired {
            Setting::Mute(_) => policy.allow_mute(strip),
            Setting::Fader(level) => policy.allow_fader(strip, level.value),
            Setting::Pan(_) => {
                policy.allow_strip(strip)?;
                policy.allow_channel()
            }
        }
    }
}

#[derive(Clone)]
struct Row {
    action: Action,
    strip: StripId,
    before: State,
}

#[derive(Clone)]
struct Review {
    created: Instant,
    driver: String,
    epoch: u64,
    policy_revision: u64,
    revisions: Vec<u64>,
    token: String,
    scene: Option<crate::protocol::LayerScene>,
    inputs: Option<Vec<SceneInput>>,
    rows: Vec<Row>,
    origins: BTreeMap<String, remap::Origin>,
    watch: Vec<remap::Watch>,
    next: usize,
    claimed: bool,
    sent: Arc<AtomicBool>,
}

fn token() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("Cannot issue layer action permit"))?;
    Ok(STANDARD.encode(bytes))
}

impl Review {
    fn matches(&self, req: &Request) -> bool {
        self.driver == req.driver
            && self.epoch == req.epoch
            && req.token.as_ref() == Some(&self.token)
    }

    fn width(&self, index: usize) -> usize {
        if self
            .inputs
            .as_ref()
            .is_some_and(|inputs| inputs[index].shared(self.rows[index].action.desired.control()))
        {
            2
        } else {
            1
        }
    }

    fn reply(&self, status: &str, error: Option<String>) -> Value {
        let authorized = matches!(status, "prepared" | "progress");
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let outcome = if index < self.next {
                    if row.before.setting == row.action.desired {
                        "unchanged"
                    } else {
                        "verified"
                    }
                } else if self.sent.load(Ordering::Acquire)
                    && index < self.next + self.width(self.next)
                {
                    "uncertain"
                } else {
                    "untouched"
                };
                let mut result = json!({
                    "strip":row.action.strip, "name":row.before.name, "source":row.before.source,
                    "before":row.before.setting, "outcome":outcome
                });
                if let Some(origin) = self.origins.get(&row.action.strip) {
                    result["from"] = json!(origin.key);
                    result["saved_name"] = json!(origin.name);
                    result["saved_source"] = json!(origin.source);
                }
                if self.scene.is_none() {
                    result["companion"] = json!(row.before.companion);
                }
                if let Some(pair) = self
                    .inputs
                    .as_ref()
                    .and_then(|inputs| inputs[index].pair.as_ref())
                {
                    if let Some(peer) = self.rows.iter().find(|r| r.strip == pair.partner) {
                        result["partner"] = json!(peer.action.strip);
                        result["shared"] = json!(self.width(index) == 2);
                    }
                }
                match &row.action.desired {
                    Setting::Mute(value) => result["muted"] = json!(value),
                    setting => {
                        result["field"] = json!(setting.control());
                        result["target"] = json!(setting);
                    }
                }
                result
            })
            .collect();
        let mut reply = json!({"status":status, "message":error, "rows":rows,
            "next_index":authorized.then_some(self.next), "token":authorized.then_some(&self.token)});
        if let Some(scene) = &self.scene {
            reply["scene"] = json!(scene);
        }
        reply
    }
}

impl Engine {
    /// Only the input strips whose mute or fader the writer may change. Being
    /// allowed to edit one channel never grants its stereo partner.
    fn layer_inputs(
        &self,
        writer: &str,
        req: &Request,
        scene: bool,
    ) -> Result<BTreeMap<String, StripId>> {
        ensure!(
            self.has_client(writer)
                && self.active_driver() == req.driver
                && self.connection_gen.load(Ordering::Acquire) == req.epoch
                && !self.reads_suspended.load(Ordering::Acquire)
                && self.hydrating.load(Ordering::Acquire) == 0
                && !self.offline.read().unwrap().active
                && self.link.read().unwrap().state == "connected"
                && self.drv(&req.driver).layer_actions_available(),
            "Layer action session changed or unavailable"
        );
        let policy = self.policy_of(writer);
        let topology = self.driver_topology(&req.driver);
        let mut inputs = BTreeMap::new();
        let provider = self.drv(&req.driver);
        for family in topology
            .iter()
            .filter(|f| !scene || f.kind == StripKind::In)
        {
            for index in family.first..family.first + family.count {
                let strip = StripId(u16::try_from(index)?);
                if (scene || provider.layer_action_target(strip))
                    && policy.allow_main_mix(strip, || topology.clone()).is_ok()
                    && self
                        .lock_holder(strip.0)
                        .is_none_or(|holder| holder == writer)
                {
                    let key = strip_key_for_index(&topology, index)
                        .ok_or_else(|| anyhow!("Missing input identity"))?;
                    inputs.insert(key, strip);
                }
            }
        }
        Ok(inputs)
    }

    async fn prepare_layer_action(&self, req: &Request, writer: &str) -> Result<Value> {
        ensure!(
            req.token.is_none() && req.index.is_none(),
            "Invalid review request"
        );
        let policy_revision = self
            .client_policy_revision(writer)
            .ok_or_else(|| anyhow!("Layer action client unavailable"))?;
        let _lane = crate::engine::turn(&self.native_lane)
            .await
            .map_err(|_| anyhow!("Mixer busy"))?;
        let _routing = crate::engine::turn(&self.routing_mutation)
            .await
            .map_err(|_| anyhow!("Routing busy"))?;
        let inputs = self.layer_inputs(writer, req, req.scene.is_some())?;
        if req.remap.is_some() {
            ensure!(
                self.drv(&req.driver).layer_remap_available(),
                "Scene remapping unavailable"
            );
        }
        let _library = req
            .scene
            .as_ref()
            .map(|_| self.lib_lock.try_lock())
            .transpose()
            .map_err(|_| anyhow!("Scene library busy"))?;
        let saved = if let Some(target) = req.scene.as_ref() {
            Some(self.saved_inputs(writer, req, target, &inputs).await?)
        } else {
            None
        };
        let mut mapping = remap::Selection::default();
        let actions = match &saved {
            Some(saved) if req.remap.is_some() => mapping.resolve(req, saved)?,
            Some(saved) => scene::resolve(req, saved)?,
            None => self.layer_plan(req, &inputs, &self.policy_of(writer))?,
        };
        let mut fields: Vec<_> = actions.iter().map(|a| a.desired.control()).collect();
        if let Some(field) = req.field {
            fields.resize(actions.len() + mapping.watch.len(), field);
        }
        let keys: Vec<_> = actions
            .iter()
            .map(|a| &a.strip)
            .chain(&mapping.watch)
            .collect();
        let strips = keys
            .iter()
            .map(|key| {
                inputs
                    .get(*key)
                    .copied()
                    .ok_or_else(|| anyhow!("Input unavailable or locked"))
            })
            .collect::<Result<Vec<_>>>()?;
        let revisions = self.layer_actions.lock().unwrap().stamp(&strips);
        let check = |dispatch: bool| {
            self.layer_actions
                .lock()
                .unwrap()
                .verify(&strips, &revisions)?;
            ensure!(!dispatch, "Review is read-only");
            ensure!(
                self.client_policy_revision(writer) == Some(policy_revision),
                "Input access changed. Review again."
            );
            if let Some(scene) = &req.scene {
                self.layer_scene_access(writer, scene)?;
            }
            let inputs = self.layer_inputs(writer, req, req.scene.is_some())?;
            let policy = self.policy_of(writer);
            for (&key, &strip) in keys.iter().zip(&strips) {
                ensure!(inputs.get(key) == Some(&strip), "Input access changed");
            }
            for (action, &strip) in actions.iter().zip(&strips) {
                action.authorize(&policy, strip)?;
            }
            Ok(())
        };
        {
            let mut reviews = self.layer_actions.lock().unwrap();
            reviews.plans.retain(|client, review| {
                client != writer && review.epoch == req.epoch && review.created.elapsed() < LIFETIME
            });
        }
        check(false)?;
        let scene_inputs = if let (Some(rows), Some(_)) = (&saved, &req.remap) {
            let driver = self.drv(&req.driver);
            let mut scopes = Vec::with_capacity(strips.len());
            for (&key, &strip) in keys.iter().zip(&strips) {
                check(false)?;
                let scope = if mapping.same_strip(key) {
                    rows[key].scope.clone()
                } else {
                    driver.layer_remap_scope(strip).await?
                };
                ensure!(
                    scope.pair.is_none()
                        && (driver.scene_controls_by_name() || !scope.selectors.is_empty()),
                    "Independent input unavailable"
                );
                scopes.push(scope);
            }
            Some(scopes)
        } else {
            saved
                .as_ref()
                .map(|rows| scene::plan(&actions, rows))
                .transpose()?
        };
        check(false)?;
        let levels: Vec<_> = strips
            .iter()
            .zip(&fields)
            .filter(|(_, field)| **field == Control::Fader)
            .map(|(strip, _)| *strip)
            .collect();
        self.levels_rest(&levels)?;
        let mut before = self
            .drv(&req.driver)
            .layer_controls(&fields, &strips, scene_inputs.as_deref(), None, &check)
            .await?;
        check(false)?;
        ensure!(
            before.len() == strips.len()
                && before.iter().zip(&fields).all(|(r, &field)| {
                    r.state.setting.control() == field
                        && (saved.is_some() && req.remap.is_none()
                            || matches!(
                                (field, &r.state.companion),
                                (Control::Mute, Some(Setting::Fader(_)))
                                    | (Control::Fader | Control::Pan, Some(Setting::Mute(_)))
                            ))
                }),
            "Incomplete input review"
        );
        if let Some(saved) = &saved {
            for (action, current) in actions.iter().zip(&before) {
                ensure!(
                    saved.get(&action.strip).is_some_and(|s| mapping.matches(
                        req,
                        &action.strip,
                        &current.state,
                        s
                    )),
                    "Name or source changed on {}. Choose another input.",
                    action.strip
                );
            }
        }
        let watch = mapping
            .watch
            .into_iter()
            .zip(&strips[actions.len()..])
            .zip(before.split_off(actions.len()))
            .map(|((key, &strip), observed)| remap::Watch {
                key,
                strip,
                before: observed.state,
            })
            .collect();
        let rows = actions
            .into_iter()
            .zip(strips.iter().copied())
            .zip(before)
            .map(|((action, strip), before)| Row {
                action,
                strip,
                before: before.state,
            })
            .collect();
        let review = Review {
            created: Instant::now(),
            driver: req.driver.clone(),
            epoch: req.epoch,
            policy_revision,
            revisions,
            token: token()?,
            scene: req.scene.clone(),
            inputs: scene_inputs,
            origins: mapping.origins,
            watch,
            rows,
            next: 0,
            claimed: false,
            sent: Arc::new(AtomicBool::new(false)),
        };
        let response = review.reply("prepared", None);
        let mut reviews = self.layer_actions.lock().unwrap();
        reviews.verify(&strips, &review.revisions)?;
        reviews.plans.insert(writer.into(), review);
        Ok(response)
    }

    async fn step_layer_action(
        &self,
        req: &Request,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Result<Value> {
        let mut review = {
            let mut reviews = self.layer_actions.lock().unwrap();
            let review = reviews
                .plans
                .get_mut(writer)
                .filter(|p| p.matches(req) && !p.claimed && req.index == Some(p.next))
                .ok_or_else(|| anyhow!("No matching layer action step"))?;
            review.claimed = true;
            review.clone()
        };
        let index = review.next;
        let row = &review.rows[index];
        let end = index + review.width(index);
        let changed = row.before.setting != row.action.desired;
        let strips: Vec<_> = review
            .rows
            .iter()
            .map(|r| r.strip)
            .chain(review.watch.iter().map(|r| r.strip))
            .collect();
        let fields: Vec<_> = review
            .rows
            .iter()
            .map(|r| r.action.desired.control())
            .chain(review.watch.iter().map(|r| r.before.setting.control()))
            .collect();
        let mut expected: Vec<_> = review
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut state = r.before.clone();
                if i < index {
                    state.setting = r.action.desired.clone();
                }
                state
            })
            .chain(review.watch.iter().map(|r| r.before.clone()))
            .collect();
        let check = |dispatch: bool| {
            ensure!(review.created.elapsed() < LIFETIME, "Layer action expired");
            ensure!(
                self.client_policy_revision(writer) == Some(review.policy_revision),
                "Input access changed. Review again."
            );
            if let Some(scene) = &review.scene {
                self.layer_scene_access(writer, scene)?;
            }
            let inputs = self.layer_inputs(writer, req, review.scene.is_some())?;
            let policy = self.policy_of(writer);
            for origin in &review.watch {
                ensure!(
                    inputs.get(&origin.key) == Some(&origin.strip),
                    "Source access changed"
                );
            }
            for r in &review.rows {
                ensure!(
                    inputs.get(&r.action.strip) == Some(&r.strip),
                    "Input access changed"
                );
                r.action.authorize(&policy, r.strip)?;
            }
            let reviews = self.layer_actions.lock().unwrap();
            reviews.verify(&strips, &review.revisions)?;
            ensure!(
                reviews
                    .plans
                    .get(writer)
                    .is_some_and(|r| r.matches(req) && r.claimed),
                "Layer action cancelled"
            );
            if dispatch {
                ensure!(changed, "Unexpected input write");
                review.sent.store(true, Ordering::Release);
            }
            Ok(())
        };
        let lane = crate::engine::turn(&self.native_lane).await;
        let routing = crate::engine::turn(&self.routing_mutation).await;
        let library = review.scene.as_ref().map(|_| self.lib_lock.try_lock());
        let result: Result<(String, Vec<Instant>)> = async {
            ensure!(
                library.as_ref().is_none_or(Result::is_ok),
                "Scene library busy"
            );
            ensure!(lane.is_ok() && routing.is_ok(), "Mixer busy");
            check(false)?;
            if row.action.desired.control() == Control::Fader {
                self.levels_rest(&strips[index..end])?;
            }
            let next_token = token()?;
            let observed = self
                .drv(&req.driver)
                .layer_controls(
                    &fields,
                    &strips,
                    review.inputs.as_deref(),
                    Some(Step {
                        expected: &expected,
                        index,
                        desired: &row.action.desired,
                    }),
                    &check,
                )
                .await?;
            check(false)?;
            for state in &mut expected[index..end] {
                state.setting = row.action.desired.clone();
            }
            ensure!(
                observed.iter().map(|v| &v.state).eq(&expected)
                    && review.sent.load(Ordering::Acquire) == changed,
                "Input readback incomplete"
            );
            Ok((
                next_token,
                observed[index..end].iter().map(|v| v.received).collect(),
            ))
        }
        .await;

        if review.sent.load(Ordering::Acquire) {
            self.note_write(writer);
            self.touch_holder_locks(writer);
        }
        let mut reviews = self.layer_actions.lock().unwrap();
        let result = result.and_then(|receipt| {
            reviews.verify(&strips, &review.revisions)?;
            Ok(receipt)
        });
        if review.sent.load(Ordering::Acquire) {
            for strip in &strips[index..end] {
                reviews.ownership_changed(strip.0);
            }
            review.revisions = reviews.stamp(&strips);
        }
        if !reviews.plans.get(writer).is_some_and(|p| p.matches(req)) {
            return Ok(review.reply("cancelled", None));
        }
        reviews.plans.remove(writer);
        let (next_token, received) = match result {
            Ok(token) => token,
            Err(error) => {
                let status = if review.sent.load(Ordering::Acquire) {
                    "uncertain"
                } else if index == 0 {
                    "rejected"
                } else {
                    "stopped"
                };
                return Ok(review.reply(status, Some(error.to_string())));
            }
        };
        let field = row.action.desired.control().field();
        let value = row.action.desired.parameter();
        let verified = review.rows[index..end]
            .iter()
            .map(|r| (r.strip, r.action.strip.clone()))
            .collect::<Vec<_>>();
        review.next = end;
        review.token = next_token;
        review.sent = Arc::new(AtomicBool::new(false));
        review.claimed = false;
        let response = if review.next == review.rows.len() {
            review.reply("verified", None)
        } else {
            let reply = review.reply("progress", None);
            reviews.plans.insert(writer.into(), review);
            reply
        };
        drop(reviews);
        for ((strip, key), received) in verified.into_iter().zip(received) {
            self.apply_received(strip.0, field, &value, received, None);
            out.push(Event::Param {
                ch: strip.0,
                field: field.into(),
                value: param_value_json(&value),
                key: Some(key),
                by: Some(writer.into()),
                authority: Some("verified".into()),
            });
        }
        Ok(response)
    }

    async fn run_layer_action(
        &self,
        req: &Request,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Result<Value> {
        ensure!(
            !req.request_id.is_empty()
                && req.request_id.len() <= 128
                && !req.driver.is_empty()
                && req.driver.len() <= 128
                && req.operation.len() <= 16
                && (req.operation == "prepare" || (req.strips.is_none() && req.field.is_none()))
                && req
                    .token
                    .as_ref()
                    .is_none_or(|id| !id.is_empty() && id.len() <= 128),
            "Invalid layer action request"
        );
        if req.operation == "inspect_remap" || req.operation == "prepare" && req.remap.is_some() {
            // A failed re-selection cannot leave a previous mapping armed.
            // In-flight steps keep their own terminal receipt.
            let mut reviews = self.layer_actions.lock().unwrap();
            if reviews.plans.get(writer).is_some_and(|r| {
                !r.claimed
                    && !r.origins.is_empty()
                    && r.driver == req.driver
                    && r.epoch == req.epoch
            }) {
                reviews.plans.remove(writer);
            }
        }
        remap::validate(req)?;
        match req.operation.as_str() {
            "inspect_remap"
                if req.actions.is_none() && req.token.is_none() && req.index.is_none() =>
            {
                let scene = req
                    .scene
                    .as_ref()
                    .ok_or_else(|| anyhow!("Choose a scene"))?;
                self.inspect_layer_remap(req, writer, scene).await
            }
            "cancel" if req.actions.is_none() && req.index.is_none() && req.scene.is_none() => {
                let mut reviews = self.layer_actions.lock().unwrap();
                ensure!(
                    reviews.plans.get(writer).is_some_and(|r| r.matches(req)),
                    "No matching layer review"
                );
                Ok(reviews
                    .plans
                    .remove(writer)
                    .unwrap()
                    .reply("cancelled", None))
            }
            "step" if req.actions.is_none() && req.scene.is_none() => {
                self.step_layer_action(req, writer, out).await
            }
            "inspect" if req.actions.is_none() && req.token.is_none() && req.index.is_none() => {
                ensure!(
                    self.active_driver() == req.driver
                        && self.connection_gen.load(Ordering::Acquire) == req.epoch,
                    "Layer session changed"
                );
                if !self.drv(&req.driver).layer_actions_available() {
                    return Ok(
                        json!({"status":"unsupported","message":"Layer actions unavailable on this mixer"}),
                    );
                }
                let mut inputs = self.layer_inputs(writer, req, req.scene.is_some())?;
                if req.scene.is_none() && !inputs.is_empty() {
                    let strips: Vec<_> = inputs.values().copied().collect();
                    let independent = self
                        .drv(&req.driver)
                        .independent_layer_inputs(&strips)
                        .await?;
                    let current = self.layer_inputs(writer, req, req.scene.is_some())?;
                    inputs.retain(|key, strip| {
                        current.get(key) == Some(strip) && independent.contains(strip)
                    });
                }
                if let Some(target) = &req.scene {
                    let _library = self
                        .lib_lock
                        .try_lock()
                        .map_err(|_| anyhow!("Scene library busy"))?;
                    let saved = self.saved_inputs(writer, req, target, &inputs).await?;
                    ensure!(
                        self.layer_inputs(writer, req, req.scene.is_some())? == inputs,
                        "Input access changed"
                    );
                    let mut reply = json!({"status":"available", "scene":target,
                        "max_steps":MAX_STEPS.min(saved.len()), "saved":saved});
                    if self.drv(&req.driver).layer_remap_available() {
                        reply["can_remap"] = json!(true);
                    }
                    return Ok(reply);
                }
                let policy = self.policy_of(writer);
                let levels: BTreeMap<_, _> = inputs
                    .iter()
                    .filter_map(|(key, &strip)| {
                        let rows = self.layer_levels(&req.driver, strip, &policy);
                        (!rows.is_empty()).then_some((key, rows))
                    })
                    .collect();
                let strips: Vec<_> = inputs.keys().collect();
                Ok(
                    json!({"status":"available","max_steps":MAX_STEPS.min(strips.len()),
                    "strips":strips,"levels":levels}),
                )
            }
            "prepare" => self.prepare_layer_action(req, writer).await,
            _ => anyhow::bail!("Invalid layer action operation"),
        }
    }

    pub(super) async fn apply_layer_action(
        &self,
        req: Request,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Event {
        let result = self
            .run_layer_action(&req, writer, out)
            .await
            .unwrap_or_else(|error| json!({"status":"rejected", "message":error.to_string()}));
        Event::LayerActionResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
