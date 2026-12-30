//! One private, explicit EQ review per operator. The analyzer supplies the
//! band, the driver supplies the exact gain change, and only a verified
//! post-change processor block can authorize restoration. No timer writes.

use super::*;
use crate::protocol::FeedbackEqCommand;
use openfader_core::{input_processors::FeedbackGain, AudioSpectrum, StripKind};

const REVIEW_LIMIT: Duration = Duration::from_secs(15);

fn token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Cannot issue EQ review"))?;
    Ok(STANDARD.encode(bytes))
}

struct Observation {
    generation: u64,
    id: String,
    strip: StripId,
    peak: tasks::feedback::Candidate,
    epoch: u64,
    source: String,
    position: String,
    edges: Vec<f32>,
    received: Instant,
}

impl Observation {
    fn same(&self, generation: u64, frame: &AudioSpectrum, bin: u16) -> bool {
        self.generation == generation
            && Some(self.strip) == frame.strip
            && self.peak.bin == bin
            && self.epoch == frame.epoch
            && self.source == frame.source
            && self.position == frame.position
            && self.edges == frame.band_edges_hz
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Preview,
    Applied,
    Uncertain,
    Stale,
}

#[derive(Clone)]
struct Review {
    driver: String,
    epoch: u64,
    key: String,
    ch: u16,
    members: Vec<u16>,
    held: Vec<u16>,
    context: Arc<Value>,
    valid: Arc<AtomicBool>,
    observation: String,
    bounds: [f32; 2],
    gain: FeedbackGain,
    expected: Arc<Value>,
    created: Instant,
    phase: Phase,
    token: String,
}

impl Review {
    fn response(&self, status: &str, message: Option<String>) -> Value {
        json!({
            "status":status, "message":message, "key":self.key,
            "band":self.gain.band, "frequency_hz":self.gain.frequency_hz,
            "before_db":self.gain.before_db, "after_db":self.gain.after_db,
            "range_hz":self.bounds, "driver":self.driver, "epoch":self.epoch,
            "token":self.token,
        })
    }
}

#[derive(Default)]
pub(crate) struct FeedbackEq {
    current: Option<Observation>,
    reviews: HashMap<String, Review>,
}

impl FeedbackEq {
    pub(in crate::engine) fn clear_signal(&mut self) {
        self.current = None;
    }

    pub(in crate::engine) fn observe(
        &mut self,
        generation: u64,
        frame: &AudioSpectrum,
        candidate: Option<tasks::feedback::Candidate>,
    ) -> Option<String> {
        let previous = self.current.take();
        let peak = candidate?;
        let mut current = match previous.filter(|old| old.same(generation, frame, peak.bin)) {
            Some(old) => old,
            None => Observation {
                generation,
                id: token().ok()?,
                strip: frame.strip?,
                peak,
                epoch: frame.epoch,
                source: frame.source.clone(),
                position: frame.position.clone(),
                edges: frame.band_edges_hz.clone(),
                received: frame.received_at,
            },
        };
        current.peak = peak;
        current.received = frame.received_at;
        let id = current.id.clone();
        self.current = Some(current);
        Some(id)
    }

    pub(in crate::engine) fn ownership_changed(&mut self, ch: u16) {
        for review in self.reviews.values().filter(|p| p.members.contains(&ch)) {
            review.valid.store(false, Ordering::Release);
        }
    }

    pub(in crate::engine) fn revoke(&mut self, writer: &str, detach: bool) {
        if let Some(review) = self.reviews.get(writer) {
            review.valid.store(false, Ordering::Release);
        }
        if detach {
            self.reviews.remove(writer);
        }
    }
}

impl Engine {
    fn feedback_signal(
        &self,
        writer: &str,
        epoch: u64,
        ch: u16,
        id: &str,
    ) -> anyhow::Result<[f32; 2]> {
        let frame = self
            .active_drv()
            .feedback_observation(writer)
            .ok_or_else(|| anyhow::anyhow!("A live analyzer owned by this operator is required"))?;
        let state = self.feedback_eq.lock().unwrap();
        let live = state
            .current
            .as_ref()
            .filter(|live| {
                live.id == id
                    && live.strip.0 == ch
                    && live.same(epoch, &frame, live.peak.bin)
                    && tasks::feedback::still_present(&frame, live.received, live.peak)
            })
            .ok_or_else(|| anyhow::anyhow!("Measured tone changed. Review the live spectrum."))?;
        let i = usize::from(live.peak.bin);
        Ok([live.edges[i], live.edges[i + 1]])
    }

    fn feedback_access(
        &self,
        writer: &str,
        driver: &str,
        epoch: u64,
        ch: u16,
        key: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.has_client(writer)
                && driver == self.active_driver()
                && self.active_strip_key(ch).as_deref() == Some(key)
                && !self.offline.read().unwrap().active
                && self.hydrating.load(Ordering::Acquire) == 0
                && self.active_drv().feedback_eq_available(),
            "Feedback EQ session changed or unavailable"
        );
        self.input_processor_access(ch, epoch, writer)?;
        let kind = self
            .active_drv()
            .topology()
            .into_iter()
            .find(|f| f.contains(usize::from(ch)))
            .map(|f| f.kind);
        match kind {
            Some(StripKind::In | StripKind::Ret) => Ok(()),
            Some(StripKind::Bus | StripKind::Main) => self.policy_of(writer).allow_master(),
            _ => anyhow::bail!("This source has no guarded parametric EQ"),
        }
    }

    fn feedback_context(&self, writer: &str, review: &Review) -> anyhow::Result<()> {
        self.feedback_access(writer, &review.driver, review.epoch, review.ch, &review.key)?;
        anyhow::ensure!(
            review.valid.load(Ordering::Acquire)
                && review
                    .held
                    .iter()
                    .all(|&ch| self.lock_holder(ch).as_deref() == Some(writer))
                && *review.context
                    == self.input_processor_context(review.ch, "eq", review.epoch)?,
            "EQ ownership or descriptor changed"
        );
        Ok(())
    }

    fn save_feedback_review(&self, writer: &str, review: Review) -> anyhow::Result<()> {
        // The only nested order is client then review, matching detach.
        let clients = self.clients.read().unwrap();
        anyhow::ensure!(clients.contains_key(writer), "Operator disconnected");
        self.feedback_eq
            .lock()
            .unwrap()
            .reviews
            .insert(writer.into(), review);
        Ok(())
    }

    async fn preview_feedback(
        &self,
        writer: &str,
        req: &FeedbackEqCommand,
        key: &str,
        observation: &str,
    ) -> anyhow::Result<Value> {
        let ch = self.resolve_strip(0, Some(key))?;
        let admit = || self.feedback_access(writer, &req.driver, req.epoch, ch, key);
        admit()?;
        let bounds = self.feedback_signal(writer, req.epoch, ch, observation)?;
        let context = self.input_processor_context(ch, "eq", req.epoch)?;
        let driver = self.active_drv();
        let members = driver
            .stereo_pairs()
            .into_iter()
            .find(|pair| pair.contains(&ch))
            .map(Vec::from)
            .unwrap_or_else(|| vec![ch]);
        anyhow::ensure!(
            !self.feedback_eq.lock().unwrap().reviews.values().any(|p| {
                p.driver == req.driver
                    && p.epoch == req.epoch
                    && matches!(p.phase, Phase::Applied | Phase::Uncertain)
                    && p.members.iter().any(|member| members.contains(member))
            }),
            "Another operator has a pending EQ change here"
        );
        let capture = driver
            .input_processor(StripId(ch), "eq", None, None, &admit)
            .await?;
        let gain = driver.feedback_gain(StripId(ch), bounds, &capture)?;
        anyhow::ensure!(
            gain.frequency_hz >= bounds[0]
                && gain.frequency_hz < bounds[1]
                && gain.before_db.is_finite()
                && gain.after_db.is_finite()
                && gain.before_db > gain.after_db
                && gain.before_db - gain.after_db <= 1.00001
                && driver.param_grid(&gain.field).is_some()
                && openfader_core::input_processors::writable("eq", &gain.field)
                && capture.to_string().len() <= 65536,
            "Invalid provider gain proposal"
        );
        let review = Review {
            driver: req.driver.clone(),
            epoch: req.epoch,
            key: key.into(),
            ch,
            held: members
                .iter()
                .copied()
                .filter(|&ch| self.lock_holder(ch).is_some())
                .collect(),
            members,
            context: Arc::new(context),
            valid: Arc::new(AtomicBool::new(true)),
            observation: observation.into(),
            bounds,
            gain,
            expected: Arc::new(capture),
            created: Instant::now(),
            phase: Phase::Preview,
            token: token()?,
        };
        self.feedback_context(writer, &review)?;
        self.feedback_signal(writer, req.epoch, ch, observation)?;
        let result = review.response("preview", None);
        self.save_feedback_review(writer, review)?;
        Ok(result)
    }

    async fn change_feedback(
        &self,
        writer: &str,
        mut review: Review,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Value> {
        let restore = review.phase == Phase::Applied;
        // Retire the submitted token before any await. If the task is dropped,
        // status reports an uncertain change and no action can replay it.
        review.phase = Phase::Uncertain;
        review.token = token()?;
        self.save_feedback_review(writer, review.clone())?;
        let dispatched = AtomicBool::new(false);
        let check = || self.feedback_context(writer, &review);
        let dispatch = || {
            if !restore {
                anyhow::ensure!(review.created.elapsed() < REVIEW_LIMIT, "EQ review expired");
                self.feedback_signal(writer, review.epoch, review.ch, &review.observation)?;
            }
            anyhow::ensure!(review.valid.load(Ordering::Acquire), "EQ ownership changed");
            dispatched.store(true, Ordering::Release);
            Ok(())
        };
        let result: anyhow::Result<(Value, Value)> = async {
            check()?;
            let capture = self
                .active_drv()
                .feedback_gain_checked(
                    StripId(review.ch),
                    &review.gain,
                    restore,
                    &review.expected,
                    &check,
                    &dispatch,
                )
                .await?;
            check()?;
            let expected = if restore {
                review.gain.before_db
            } else {
                review.gain.after_db
            };
            let read = capture["rows"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == review.gain.field))
                .map(|row| row["value"].clone())
                .ok_or_else(|| anyhow::anyhow!("Missing EQ gain confirmation"))?;
            anyhow::ensure!(
                dispatched.load(Ordering::Acquire)
                    && read.as_f64().map(|v| v as f32) == Some(expected),
                "EQ gain confirmation differs from the reviewed step"
            );
            Ok((capture, read))
        }
        .await;
        let (capture, read) = match result {
            Ok(pair) => pair,
            Err(error) if !dispatched.load(Ordering::Acquire) && !restore => {
                self.feedback_eq.lock().unwrap().reviews.remove(writer);
                return Err(error);
            }
            Err(error) => {
                if !dispatched.load(Ordering::Acquire) {
                    review.phase = Phase::Stale;
                    self.save_feedback_review(writer, review.clone())?;
                    return Ok(review.response("stale", Some(format!("Restore blocked. {error}"))));
                }
                return Ok(review.response(
                    "uncertain",
                    Some(format!("EQ change unconfirmed. Check the mixer. {error}")),
                ));
            }
        };
        self.apply_inbound(review.ch, &review.gain.field, &json_to_param_value(&read)?);
        out.push(Event::Param {
            ch: review.ch,
            field: review.gain.field.clone(),
            value: read,
            by: Some(writer.into()),
            key: Some(review.key.clone()),
            authority: Some("verified".into()),
        });
        self.note_write(writer);
        self.touch_holder_locks(writer);
        if restore {
            self.feedback_eq.lock().unwrap().reviews.remove(writer);
            return Ok(
                json!({"status":"restored","key":review.key,"gain_db":review.gain.before_db}),
            );
        }
        review.phase = Phase::Applied;
        review.expected = Arc::new(capture);
        let result = review.response("applied", None);
        self.save_feedback_review(writer, review)?;
        Ok(result)
    }

    async fn feedback_operation(
        &self,
        writer: &str,
        req: &FeedbackEqCommand,
        out: &mut Vec<Event>,
    ) -> anyhow::Result<Value> {
        anyhow::ensure!(
            !req.request_id.is_empty()
                && req.request_id.len() <= 128
                && !req.driver.is_empty()
                && req.driver.len() <= 128,
            "Invalid EQ request"
        );
        let _lane = crate::engine::turn(&self.native_lane)
            .await
            .map_err(|_| anyhow::anyhow!("Another mixer operation is active"))?;
        let pending = self
            .feedback_eq
            .lock()
            .unwrap()
            .reviews
            .get(writer)
            .cloned();
        let op = req.operation.as_str();
        if op == "status" {
            anyhow::ensure!(
                req.key.is_none() && req.token.is_none(),
                "Unexpected EQ status parameters"
            );
            let Some(mut review) = pending else {
                return Ok(json!({"status":"idle"}));
            };
            if review.phase == Phase::Preview {
                if self.feedback_context(writer, &review).is_err()
                    || review.created.elapsed() >= REVIEW_LIMIT
                    || self
                        .feedback_signal(writer, review.epoch, review.ch, &review.observation)
                        .is_err()
                {
                    self.feedback_eq.lock().unwrap().reviews.remove(writer);
                    return Ok(json!({"status":"expired","message":"EQ preview expired"}));
                }
                return Ok(review.response("preview", None));
            }
            if review.phase == Phase::Applied {
                let check = || self.feedback_context(writer, &review);
                if check().is_ok() {
                    // Status is explicit, never polled. A transient read failure
                    // must not consume a pending restore. A confirmed edit does.
                    let capture = self
                        .active_drv()
                        .input_processor(StripId(review.ch), "eq", None, None, &check)
                        .await?;
                    if check().is_ok() && capture == *review.expected {
                        return Ok(review.response("applied", None));
                    }
                }
                review.phase = Phase::Stale;
                review.token = token()?;
                self.save_feedback_review(writer, review.clone())?;
            }
            return Ok(if review.phase == Phase::Stale {
                review.response(
                    "stale",
                    Some("Restore blocked. Check the original mixer.".into()),
                )
            } else {
                review.response(
                    "uncertain",
                    Some("EQ change unconfirmed. Check the original mixer.".into()),
                )
            });
        }
        let (Some(key), Some(id)) = (req.key.as_deref(), req.token.as_deref()) else {
            anyhow::bail!("EQ target and review token required")
        };
        anyhow::ensure!(
            !key.is_empty() && key.len() <= 128 && id.len() == 24,
            "Invalid EQ target or token"
        );
        if op == "preview" {
            anyhow::ensure!(
                pending.is_none_or(|p| p.phase == Phase::Preview),
                "Resolve the previous EQ change first"
            );
            self.feedback_eq.lock().unwrap().reviews.remove(writer);
            return self.preview_feedback(writer, req, key, id).await;
        }
        let review = pending
            .filter(|p| {
                p.key == key && p.token == id && p.driver == req.driver && p.epoch == req.epoch
            })
            .ok_or_else(|| anyhow::anyhow!("EQ review changed or already used"))?;
        match (op, review.phase) {
            ("apply", Phase::Preview) | ("restore", Phase::Applied) => {
                self.change_feedback(writer, review, out).await
            }
            ("keep", Phase::Applied)
            | ("cancel", Phase::Preview)
            | ("dismiss", Phase::Stale | Phase::Uncertain) => {
                if op != "dismiss" {
                    self.feedback_context(writer, &review)?;
                }
                self.feedback_eq.lock().unwrap().reviews.remove(writer);
                Ok(json!({"status":match op {"keep"=>"kept","cancel"=>"cancelled",_=>"dismissed"}}))
            }
            _ => anyhow::bail!("Invalid operation for this EQ review"),
        }
    }

    pub(super) async fn apply_feedback_eq(
        &self,
        req: FeedbackEqCommand,
        writer: &str,
        out: &mut Vec<Event>,
    ) -> Event {
        let result = self
            .feedback_operation(writer, &req, out)
            .await
            .unwrap_or_else(|error| json!({"status":"rejected","message":error.to_string()}));
        Event::FeedbackEqResult {
            request_id: req.request_id,
            driver: req.driver,
            epoch: req.epoch,
            operation: req.operation,
            result,
        }
    }
}
