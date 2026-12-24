//! Shows prepared for a mixer that is not here. The work on each model is
//! kept in a file of its own, apart from the scenes.
use super::*;
use crate::drivers::{OfflineDesk, OfflineEffect, OfflineModel, OfflineValues, OfflineWork};
use openfader_core::StripFamily;

mod files;
mod send;
mod transfer;
pub(super) use transfer::{Review, Undo};

/// How long to collect edits before they are written to the file.
const SAVE_AFTER: Duration = Duration::from_secs(2);
/// How often a comparison looks whether somebody still waits for it.
const LOOK: Duration = Duration::from_millis(50);
const LEFT: &str = "Stopped. Nothing was changed";

/// What belongs to the prepared shows, beside the desk that is open.
#[derive(Default)]
pub(super) struct Prepared {
    /// Work of this run, and the only copy where nothing is kept on disk.
    works: std::sync::Mutex<HashMap<Model, SavedWork>>,
    /// Work that is not in its file yet, because writing it failed.
    unsaved: std::sync::Mutex<HashSet<Model>>,
    /// Files that could not be used, and the names they are kept under.
    aside: std::sync::Mutex<HashMap<Model, String>>,
    sequence: AtomicU64,
    /// The last comparison of each client.
    pub(super) reviews: std::sync::Mutex<HashMap<String, Arc<Review>>>,
    pub(super) undo: std::sync::Mutex<Option<Arc<Undo>>>,
    /// How many commands wait to change the connection.
    waiting: tokio::sync::watch::Sender<usize>,
}

/// A driver, and one of its models.
type Model = (String, String);

/// As long as this is held, work on the mixer ends early.
pub(super) struct Leaving<'a>(&'a tokio::sync::watch::Sender<usize>);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

impl Prepared {
    /// Somebody wants another connection, or none.
    pub(super) fn leave(&self) -> Leaving<'_> {
        self.waiting.send_modify(|count| *count += 1);
        Leaving(&self.waiting)
    }

    fn keep_review(&self, client: &str, review: Arc<Review>) {
        let mut reviews = self.reviews.lock().unwrap();
        reviews.insert(client.to_string(), review);
    }

    /// This client left, and nobody else sends what it compared.
    pub(super) fn revoke(&self, client: &str) {
        self.reviews.lock().unwrap().remove(client);
    }

    /// A recall replaces what was sent, so taking that back makes no sense.
    pub(super) fn forget_undo(&self) {
        *self.undo.lock().unwrap() = None;
    }

    fn leaving(&self) -> bool {
        *self.waiting.borrow() > 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct SavedValues {
    /// Settings by strip key, so that they survive a change of the strip order.
    #[serde(default)]
    strips: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default)]
    effects: BTreeMap<u8, OfflineEffect>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct SavedWork {
    version: u8,
    #[serde(default)]
    taken: SavedValues,
    #[serde(default)]
    edited: SavedValues,
}

const VERSION: u8 = 1;

impl SavedWork {
    fn is_empty(&self) -> bool {
        self.taken.count() == 0 && self.edited.count() == 0
    }

    fn same(&self, other: &Self) -> bool {
        self.taken == other.taken && self.edited == other.edited
    }
}

fn saved_values(values: &OfflineValues, topology: &[StripFamily]) -> SavedValues {
    let mut strips = BTreeMap::<_, BTreeMap<_, _>>::new();
    for ((strip, id), value) in &values.params {
        if let Some(key) = openfader_core::strip_key_for_index(topology, usize::from(*strip)) {
            strips
                .entry(key)
                .or_default()
                .insert(id.clone(), param_value_json(value));
        }
    }
    SavedValues {
        strips,
        effects: values.effects.clone(),
    }
}

fn loaded_values(saved: SavedValues, topology: &[StripFamily]) -> OfflineValues {
    let mut params = BTreeMap::new();
    for (key, values) in saved.strips {
        let Some(strip) = openfader_core::strip_index_for_key(topology, &key) else {
            continue;
        };
        for (id, value) in values {
            if let Ok(value) = json_to_param_value(&value) {
                params.insert((strip as u16, id), value);
            }
        }
    }
    OfflineValues {
        params,
        effects: saved.effects,
    }
}

impl SavedValues {
    /// Whether every number is one that a mixer can have. A larger one would
    /// become endless here.
    fn finite(&self) -> bool {
        let mut strips = self
            .strips
            .values()
            .flat_map(|values| values.values())
            .filter_map(Value::as_f64);
        let mut effects = self.effects.values().flat_map(|fx| fx.params.values());
        strips.all(|value| (value as f32).is_finite()) && effects.all(|value| value.is_finite())
    }

    fn count(&self) -> usize {
        self.strips.values().map(BTreeMap::len).sum::<usize>() + self.effects.len()
    }
}

impl Engine {
    /// The driver of a real mixer, also while a prepared show is open.
    pub(super) fn real_drv(&self, name: &str) -> Arc<dyn DynDriver> {
        self.drivers
            .get(name)
            .expect("driver names are validated against the registry before dispatch")
            .driver
            .clone()
    }

    pub(super) fn offline_desk(&self) -> Option<Arc<OfflineDesk>> {
        self.offline_desk.read().unwrap().clone()
    }

    fn prepared_work(&self, driver: &str, model: &str, topology: &[StripFamily]) -> OfflineWork {
        let open = self.offline_desk();
        if let Some(desk) = open.filter(|desk| desk.name() == driver && desk.model.id == model) {
            return desk.work();
        }
        // A file that cannot be read now is told where the shows are listed,
        // and nothing is written over it.
        let saved = self.saved_work(driver, model).unwrap_or_default();
        OfflineWork {
            taken: loaded_values(saved.taken, topology),
            edited: loaded_values(saved.edited, topology),
        }
    }

    /// Keep what was done on the open model, before the program ends.
    pub fn save_prepared(&self) {
        if let Some(desk) = self.offline_desk() {
            self.keep_desk(&desk);
        }
    }

    pub(super) fn keep_desk(&self, desk: &OfflineDesk) {
        let topology = desk.plan().topology();
        self.keep_or_tell(desk.name(), &desk.model.id, &desk.work(), &topology);
    }

    /// Store the work, and tell who can change it once when that fails.
    fn keep_or_tell(
        &self,
        driver: &str,
        model: &str,
        work: &OfflineWork,
        topology: &[StripFamily],
    ) {
        let key = (driver.to_string(), model.to_string());
        let known = self.prepared.unsaved.lock().unwrap().contains(&key);
        if let Err(error) = self.keep_work(driver, model, work, topology) {
            openfader_core::diagnostic!("engine: a prepared show was not saved: {error}");
            if !known {
                let clients: Vec<_> = self.clients.read().unwrap().keys().cloned().collect();
                for client in clients {
                    if self.policy_of(&client).allow_shared_change().is_ok() {
                        self.unicast(
                            &client,
                            Event::Error {
                                message: format!("The prepared show was not saved: {error}"),
                                locked_by: None,
                                ch: None,
                                request_id: None,
                            },
                        );
                    }
                }
            }
        }
    }

    /// Open one model without a connection, with the work done on it so far.
    pub(super) async fn open_prepared(
        &self,
        driver: &str,
        model: &str,
        fresh: bool,
    ) -> anyhow::Result<()> {
        let (model, plan) = self
            .real_drv(driver)
            .offline_model(model)
            .ok_or_else(|| anyhow::anyhow!("This mixer cannot be prepared offline"))?;
        let topology = plan.topology();
        let work = if fresh {
            OfflineWork::default()
        } else {
            self.saved_work(driver, &model.id)?;
            self.prepared_work(driver, &model.id, &topology)
        };
        let target = format!("offline://{}", model.id);
        let id = model.id.clone();
        let desk = Arc::new(OfflineDesk::new(model, plan, work).await?);
        self.select_desk(
            driver,
            Some(&target),
            session::LinkTarget::Manual,
            Some(desk.clone()),
        )
        .await?;
        if fresh {
            // After the switch, which stores what was open before.
            self.forget_work(driver, &id)?;
        }
        let mut edits = desk.edits();
        let desk = Arc::downgrade(&desk);
        if let Some(engine) = self.me.get().cloned() {
            tokio::spawn(async move {
                // Ends with the desk.
                while edits.changed().await.is_ok() {
                    tokio::time::sleep(SAVE_AFTER).await;
                    edits.borrow_and_update();
                    let (Some(engine), Some(desk)) = (engine.upgrade(), desk.upgrade()) else {
                        return;
                    };
                    // A desk that was closed is stored already.
                    if engine
                        .offline_desk()
                        .is_some_and(|open| Arc::ptr_eq(&open, &desk))
                    {
                        // Writing can take a while on a slow disk.
                        let saved = tokio::task::spawn_blocking(move || engine.keep_desk(&desk));
                        let _ = saved.await;
                    }
                }
            });
        }
        Ok(())
    }

    /// Every model a show can be prepared for, and what was done so far.
    fn prepared_models(&self) -> Value {
        let open = self.offline_desk();
        let mut rows = Vec::new();
        for driver in &self.driver_order {
            for OfflineModel { id, label } in self.real_drv(driver).offline_models() {
                let open = open
                    .as_ref()
                    .filter(|desk| desk.name() == driver && desk.model.id == id);
                if let Some(desk) = open {
                    self.keep_desk(desk);
                }
                let (saved, problem) = match self.saved_work(driver, &id) {
                    Ok(saved) => (saved, None),
                    Err(error) => (SavedWork::default(), Some(error.to_string())),
                };
                let key = (driver.clone(), id.clone());
                let aside = self.prepared.aside.lock().unwrap().get(&key).cloned();
                let unsaved = self.prepared.unsaved.lock().unwrap().contains(&key);
                rows.push(json!({
                    "driver": driver, "model": id, "label": label,
                    "edits": saved.edited.count(), "taken": saved.taken.count() > 0,
                    "open": open.is_some(), "problem": problem, "aside": aside,
                    "unsaved": unsaved,
                }));
            }
        }
        // Still there for somebody who lost the answer to a send.
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let undo = self.prepared.undo.lock().unwrap();
        let undo = undo.as_ref().filter(|undo| undo.epoch() == epoch);
        json!({"ok": true, "models": rows, "undo": undo.map(|undo| undo.id())})
    }

    /// The list of the models, with every show that has something in it.
    fn read_prepared(&self) -> anyhow::Result<Value> {
        // Keeps the open show first.
        let mut all = self.prepared_models();
        let mut shows = Vec::new();
        for driver in &self.driver_order {
            for OfflineModel { id, label } in self.real_drv(driver).offline_models() {
                let work = self
                    .saved_work(driver, &id)
                    .map_err(|error| anyhow::anyhow!("{label}: {error}"))?;
                if !work.is_empty() {
                    shows.push(json!({
                        "driver": driver, "model": id, "label": label,
                        "edits": work.edited.count(), "show": work,
                    }));
                }
            }
        }
        all["shows"] = json!(shows);
        Ok(all)
    }

    fn restore_prepared(&self, shows: Vec<crate::protocol::PreparedCopy>) -> anyhow::Result<Value> {
        self.save_prepared();
        let open = self.offline_desk();
        let mut fitting = Vec::new();
        for copy in shows {
            anyhow::ensure!(self.known(&copy.driver), "This mixer is not known");
            let (model, _) = self
                .real_drv(&copy.driver)
                .offline_model(&copy.model)
                .ok_or_else(|| anyhow::anyhow!("This mixer is not known"))?;
            let label = model.label;
            let version = copy.show["version"].as_u64();
            anyhow::ensure!(
                version.is_none_or(|version| version <= u64::from(VERSION)),
                "{label}: this show was made by a newer OpenFader"
            );
            let mut show: SavedWork = serde_json::from_value(copy.show)
                .map_err(|_| anyhow::anyhow!("{label}: this show is damaged"))?;
            anyhow::ensure!(
                show.taken.finite() && show.edited.finite(),
                "{label}: this show is damaged"
            );
            show.version = VERSION;
            files::ensure_size(&show).map_err(|error| anyhow::anyhow!("{label}: {error}"))?;
            let here = self
                .saved_work(&copy.driver, &model.id)
                .map_err(|error| anyhow::anyhow!("{label}: {error}"))?;
            if here.same(&show) || !(here.is_empty() || copy.replace) {
                continue;
            }
            anyhow::ensure!(
                !open
                    .as_ref()
                    .is_some_and(|desk| desk.name() == copy.driver && desk.model.id == model.id),
                "{label}: close this prepared show first"
            );
            fitting.push((copy.driver, model.id, show, copy.replace));
        }
        for (driver, model, show, replace) in fitting {
            self.restore_work(&driver, &model, show, replace)?;
        }
        Ok(self.prepared_models())
    }

    /// Read from the mixer until somebody stops it or wants another
    /// connection. Only for work that writes nothing to the mixer.
    async fn while_wanted(
        &self,
        ask: &transfer::Ask<'_>,
        epoch: u64,
        work: impl Future<Output = anyhow::Result<Value>>,
    ) -> anyhow::Result<Value> {
        let driver = self.active_driver();
        let stopped = async {
            while !self.prepared.leaving()
                && self.native_access(ask.writer, &driver, epoch, ask.request_id, false)
            {
                tokio::time::sleep(LOOK).await;
            }
        };
        tokio::select! {
            biased;
            done = work => done,
            () = stopped => Err(anyhow::anyhow!(LEFT)),
        }
    }

    pub(super) async fn apply_prepare(
        &self,
        request_id: String,
        action: crate::protocol::PrepareAction,
        writer: &str,
        policy_revision: u64,
        out: &mut Vec<Event>,
    ) -> Event {
        use crate::protocol::PrepareAction;
        let result = async {
            anyhow::ensure!(
                !request_id.is_empty() && request_id.len() <= 128,
                "Invalid request"
            );
            self.policy_of(writer).allow_shared_change()?;
            let ask = transfer::Ask {
                writer,
                policy_revision,
                request_id: &request_id,
            };
            match action {
                PrepareAction::Models => Ok(self.prepared_models()),
                PrepareAction::Read => self.read_prepared(),
                PrepareAction::Restore { shows } => self.restore_prepared(shows),
                PrepareAction::Discard { driver, model } => {
                    anyhow::ensure!(self.known(&driver), "This mixer is not known");
                    let (model, _) = self
                        .real_drv(&driver)
                        .offline_model(&model)
                        .ok_or_else(|| anyhow::anyhow!("This mixer is not known"))?;
                    let open = self.offline_desk();
                    anyhow::ensure!(
                        !open
                            .is_some_and(|desk| desk.name() == driver && desk.model.id == model.id),
                        "Close this prepared show first"
                    );
                    self.forget_work(&driver, &model.id)?;
                    Ok(self.prepared_models())
                }
                PrepareAction::Take { epoch, replace } => {
                    let taken = self.take_from_mixer(&ask, epoch, replace);
                    self.while_wanted(&ask, epoch, taken).await
                }
                PrepareAction::Compare {
                    epoch,
                    model,
                    whole,
                    protected,
                } => {
                    let compared = self.compare_prepared(&ask, epoch, &model, whole, &protected);
                    self.while_wanted(&ask, epoch, compared).await
                }
                PrepareAction::Put {
                    epoch,
                    review,
                    rows,
                    effects,
                    protected,
                } => {
                    self.put_prepared(&ask, epoch, review, (&rows, &effects), &protected, out)
                        .await
                }
                PrepareAction::Undoable { epoch } => self.undoable(epoch).await,
                PrepareAction::Undo { epoch, review } => {
                    self.undo_prepared(&ask, epoch, review, out).await
                }
            }
        }
        .await;
        Event::PrepareResult {
            request_id,
            result: result
                .unwrap_or_else(|error| json!({"ok": false, "message": error.to_string()})),
        }
    }
}
