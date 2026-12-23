//! Shows prepared for a mixer that is not here. The work on each model is
//! kept in a file of its own, apart from the scenes.
use super::*;
use crate::drivers::{OfflineDesk, OfflineEffect, OfflineModel, OfflineValues, OfflineWork};
use openfader_core::StripFamily;

mod transfer;
pub(super) use transfer::{Review, Undo};

/// How long to collect edits before they are written to the file.
const SAVE_AFTER: Duration = Duration::from_millis(300);

/// What belongs to the prepared shows, beside the desk that is open.
#[derive(Default)]
pub(super) struct Prepared {
    /// Work of this run, and the only copy where nothing is kept on disk.
    works: std::sync::Mutex<HashMap<(String, String), SavedWork>>,
    sequence: AtomicU64,
    pub(super) review: std::sync::Mutex<Option<Arc<Review>>>,
    pub(super) undo: std::sync::Mutex<Option<Arc<Undo>>>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct SavedValues {
    /// Settings by strip key, so that they survive a change of the strip order.
    #[serde(default)]
    strips: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default)]
    effects: BTreeMap<u8, OfflineEffect>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct SavedWork {
    version: u8,
    #[serde(default)]
    taken: SavedValues,
    #[serde(default)]
    edited: SavedValues,
}

const VERSION: u8 = 1;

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

    fn prepared_file(&self, driver: &str, model: &str) -> Option<PathBuf> {
        let plain = |name: &str| {
            name.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
        };
        let dir = self.data_dir.as_ref()?.join("prepared");
        Some(dir.join(format!("{}_{}.json", plain(driver), plain(model))))
    }

    fn saved_work(&self, driver: &str, model: &str) -> SavedWork {
        let key = (driver.to_string(), model.to_string());
        let mut works = self.prepared.works.lock().unwrap();
        if let Some(work) = works.get(&key) {
            return work.clone();
        }
        let raw = self
            .prepared_file(driver, model)
            .and_then(|file| std::fs::read(file).ok());
        let work = raw
            .and_then(|raw| serde_json::from_slice::<SavedWork>(&raw).ok())
            .filter(|work| work.version == VERSION)
            .unwrap_or_default();
        works.insert(key, work.clone());
        work
    }

    fn prepared_work(&self, driver: &str, model: &str, topology: &[StripFamily]) -> OfflineWork {
        let open = self.offline_desk();
        if let Some(desk) = open.filter(|desk| desk.name() == driver && desk.model.id == model) {
            return desk.work();
        }
        let saved = self.saved_work(driver, model);
        OfflineWork {
            taken: loaded_values(saved.taken, topology),
            edited: loaded_values(saved.edited, topology),
        }
    }

    /// Store the work on one model. An empty one removes the file.
    pub(super) fn keep_work(
        &self,
        driver: &str,
        model: &str,
        work: &OfflineWork,
        topology: &[StripFamily],
    ) -> anyhow::Result<()> {
        let saved = SavedWork {
            version: VERSION,
            taken: saved_values(&work.taken, topology),
            edited: saved_values(&work.edited, topology),
        };
        // The lock also keeps an older save from landing after a newer one.
        let mut works = self.prepared.works.lock().unwrap();
        let empty = *work == OfflineWork::default();
        let raw = serde_json::to_vec_pretty(&saved)?;
        works.insert((driver.to_string(), model.to_string()), saved);
        let Some(file) = self.prepared_file(driver, model) else {
            return Ok(());
        };
        if empty {
            return match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            };
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = file.with_extension("part");
        std::fs::write(&part, raw)?;
        std::fs::rename(&part, &file)?;
        Ok(())
    }

    pub(super) fn keep_desk(&self, desk: &OfflineDesk) {
        let kept = self.keep_work(
            desk.name(),
            &desk.model.id,
            &desk.work(),
            &desk.plan().topology(),
        );
        if let Err(error) = kept {
            openfader_core::diagnostic!("engine: a prepared show was not saved: {error}");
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
            self.prepared_work(driver, &model.id, &topology)
        };
        let target = format!("offline://{}", model.id);
        let id = model.id.clone();
        let desk = Arc::new(OfflineDesk::new(model, plan, work.clone()).await?);
        self.select_desk(
            driver,
            Some(&target),
            session::LinkTarget::Manual,
            Some(desk.clone()),
        )
        .await?;
        if fresh {
            // After the switch, which stores what was open before.
            self.keep_work(driver, &id, &work, &topology)?;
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
                        engine.keep_desk(&desk);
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
                let saved = self.saved_work(driver, &id);
                rows.push(json!({
                    "driver": driver, "model": id, "label": label,
                    "edits": saved.edited.count(), "taken": saved.taken.count() > 0,
                    "open": open.is_some(),
                }));
            }
        }
        json!({"ok": true, "models": rows})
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
                PrepareAction::Discard { driver, model } => {
                    anyhow::ensure!(self.known(&driver), "This mixer is not known");
                    let (model, plan) = self
                        .real_drv(&driver)
                        .offline_model(&model)
                        .ok_or_else(|| anyhow::anyhow!("This mixer is not known"))?;
                    let open = self.offline_desk();
                    anyhow::ensure!(
                        !open
                            .is_some_and(|desk| desk.name() == driver && desk.model.id == model.id),
                        "Close this show first"
                    );
                    let none = OfflineWork::default();
                    self.keep_work(&driver, &model.id, &none, &plan.topology())?;
                    Ok(self.prepared_models())
                }
                PrepareAction::Take { epoch, replace } => {
                    self.take_from_mixer(&ask, epoch, replace).await
                }
                PrepareAction::Compare {
                    epoch,
                    model,
                    whole,
                } => self.compare_prepared(&ask, epoch, &model, whole).await,
                PrepareAction::Put {
                    epoch,
                    review,
                    parts,
                    strips,
                } => {
                    self.put_prepared(&ask, epoch, review, &parts, strips.as_deref(), out)
                        .await
                }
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
