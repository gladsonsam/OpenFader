//! One private, expiring review per writer. Offsets are intersections of
//! integer detents, never per-strip rounding or clipping of the user's delta.
use super::*;

#[derive(Default)]
pub(crate) struct ProcessorGroups(pub(super) std::sync::Mutex<HashMap<String, Pending>>);

pub(super) struct Pending {
    pub driver: String,
    pub epoch: u64,
    pub revision: u64,
    pub token: String,
    pub started: Instant,
    pub stop: Arc<AtomicBool>,
    pub plan: Option<Plan>,
}

pub(super) struct Plan {
    pub scope: Scope,
    pub steps: Vec<i32>,
    pub inputs: Vec<Input>,
}
pub(super) struct Input {
    pub before: f64,
    pub review: Box<dyn PreparedProcessorInput>,
}
pub(super) struct Scope {
    pub strips: Vec<StripId>,
    pub keys: Vec<String>,
    pub stamps: Vec<u64>,
    pub field: Field,
    pub started: Instant,
    pub locks: ReviewedLocks,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(super) struct Field {
    pub id: &'static str,
    min_db: f64,
    max_db: f64,
    step_db: f64,
    /// The mixer takes any value, so each input keeps its place between steps.
    free: bool,
    #[serde(skip)]
    intervals: i32,
}

impl Client<'_> {
    pub(super) fn field(&self, id: &str) -> Option<Field> {
        let d = self.e.drv(&self.req.driver);
        let p = self.e.registry(&self.req.driver).find(id)?;
        let free = d.processor_group_step(id);
        let intervals = match (free, d.param_grid(id)) {
            (Some(step), _) if step > 0. => ((p.max - p.min) / step).round() as u16,
            (None, Some((intervals, false))) => intervals,
            _ => return None,
        };
        if !d.channel_processing_guard()
            || !d.input_processor_guard()
            || !d.processor_group_fields().contains(&id)
            || !d.capabilities().contains(&id)
            || self
                .e
                .param_dropped
                .read()
                .unwrap()
                .contains(&(self.req.driver.clone(), id.into()))
            || p.kind != ParamKind::Float
            || p.unit != "dB"
            || intervals == 0
            || !p.min.is_finite()
            || !p.max.is_finite()
            || p.min >= p.max
        {
            return None;
        }
        let (min_db, max_db) = (f64::from(p.min), f64::from(p.max));
        Some(Field {
            id: p.id,
            min_db,
            max_db,
            step_db: (max_db - min_db) / f64::from(intervals),
            free: free.is_some(),
            intervals: i32::from(intervals),
        })
    }
}

impl Field {
    pub(super) fn offset(self, step: i32) -> f64 {
        f64::from(step) * self.step_db
    }
    fn db(self, position: i32) -> f64 {
        self.min_db + self.offset(position)
    }
    fn position(self, e: &Engine, value: f32) -> Result<i32> {
        let n = ((f64::from(value) - self.min_db) / self.step_db).round() as i32;
        ensure!(
            value.is_finite()
                && (0..=self.intervals).contains(&n)
                && e.active_drv().param_readback_equivalent(
                    self.id,
                    &ParamValue::Float(value),
                    &ParamValue::Float(self.db(n) as f32)
                ) == Some(true),
            "Invalid threshold reading"
        );
        Ok(n)
    }
    /// A reading as it is shown and moved from.
    pub(super) fn reading(self, e: &Engine, value: f32) -> Result<f64> {
        if !self.free {
            return Ok(self.db(self.position(e, value)?));
        }
        let shown = (f64::from(value) * 100.).round() / 100.;
        ensure!(
            shown.is_finite() && shown >= self.min_db - 0.01 && shown <= self.max_db + 0.01,
            "Invalid threshold reading"
        );
        Ok(shown.clamp(self.min_db, self.max_db))
    }
    /// Whether a reading confirms what was written.
    pub(super) fn confirms(self, e: &Engine, value: f32, desired: f64) -> Result<bool> {
        let now = self.reading(e, value)?;
        let near = if self.free {
            0.05
        } else {
            self.step_db / 1000.
        };
        Ok((now - desired).abs() <= near)
    }
    pub(super) fn common_steps(self, inputs: &[Input]) -> Vec<i32> {
        let mut steps = -self.intervals..=self.intervals;
        steps
            .by_ref()
            .filter(|&delta| {
                delta != 0
                    && inputs.iter().all(|i| {
                        (self.min_db..=self.max_db).contains(&(i.before + self.offset(delta)))
                    })
            })
            .collect()
    }
}

impl Request {
    pub fn cancels(&self, active: &Self) -> bool {
        self.operation == "cancel"
            && self.validate().is_ok()
            && active.operation == "apply"
            && self.epoch == active.epoch
            && self.driver == active.driver
            && self.token == active.token
    }
    pub(super) fn validate(&self) -> Result<()> {
        let short = |s: &String| !s.is_empty() && s.len() <= 128;
        ensure!(
            short(&self.request_id)
                && short(&self.driver)
                && matches!(
                    self.operation.as_str(),
                    "inspect" | "capture" | "apply" | "cancel"
                )
                && self.token.is_some() == matches!(self.operation.as_str(), "apply" | "cancel")
                && self.token.as_ref().is_none_or(short)
                && self.delta_db.is_some() == (self.operation == "apply")
                && self.field.is_some() == (self.operation == "capture")
                && self.field.as_ref().is_none_or(short)
                && self.strips.is_some() == (self.operation == "capture")
                && self.strips.as_ref().is_none_or(|v| v.iter().all(short)),
            "Invalid processor group request"
        );
        Ok(())
    }
}

impl Pending {
    fn matches(&self, req: &Request) -> bool {
        req.token.as_ref() == Some(&self.token)
            && self.epoch == req.epoch
            && self.driver == req.driver
    }
}

impl ProcessorGroups {
    pub(crate) fn revoke(&self, writer: &str) {
        if let Some(p) = self.0.lock().unwrap().remove(writer) {
            p.stop.store(true, Ordering::Release);
        }
    }
    pub(crate) fn expire(&self, epoch: u64) {
        self.0
            .lock()
            .unwrap()
            .retain(|_, p| p.epoch == epoch && p.started.elapsed() < LIFETIME);
    }
    pub(crate) fn interrupt(&self, writer: &str, req: &Request) {
        if let Some(p) = self
            .0
            .lock()
            .unwrap()
            .get(writer)
            .filter(|p| p.matches(req))
        {
            p.stop.store(true, Ordering::Release);
        }
    }
    pub(super) fn cancel(&self, writer: &str, req: &Request) -> Result<Value> {
        let mut map = self.0.lock().unwrap();
        let p = map
            .get(writer)
            .filter(|p| p.matches(req))
            .context("No matching group")?;
        p.stop.store(true, Ordering::Release);
        map.remove(writer);
        Ok(json!({"status":"revoked"}))
    }
    pub(super) fn take(&self, c: &Client<'_>) -> Result<(Plan, Arc<AtomicBool>)> {
        let mut map = self.0.lock().unwrap();
        let p = map
            .get_mut(c.writer)
            .filter(|p| p.matches(c.req))
            .context("No matching group")?;
        let plan = p.plan.take().context("Review already used")?;
        ensure!(p.revision == c.revision, "Group access changed");
        Ok((plan, p.stop.clone()))
    }
}
