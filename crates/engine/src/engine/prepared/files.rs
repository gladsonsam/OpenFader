//! The files of the prepared shows. A file is only removed when somebody
//! deletes the show or starts over. One that cannot be used is kept under
//! another name. One of a newer version stays where that version finds it.
use super::*;
use anyhow::{ensure, Context};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

/// More than any mixer has.
const MOST_BYTES: usize = 8 * 1024 * 1024;

/// What is in the place of a show.
enum Found {
    Nothing,
    Work(Box<SavedWork>),
    /// Not a show, with the word for its new name.
    Odd(&'static str),
    /// Only a newer version can read it.
    Newer,
}

fn read_work(file: &Path) -> anyhow::Result<Found> {
    let opened = match std::fs::File::open(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Found::Nothing),
        opened => opened?,
    };
    let mut raw = Vec::new();
    opened.take(MOST_BYTES as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > MOST_BYTES {
        return Ok(Found::Odd("too-large"));
    }
    let Ok(saved) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(Found::Odd("damaged"));
    };
    match saved["version"].as_u64() {
        Some(version) if version > u64::from(VERSION) => return Ok(Found::Newer),
        Some(version) if version == u64::from(VERSION) => {}
        _ => return Ok(Found::Odd("damaged")),
    }
    Ok(match serde_json::from_value(saved) {
        Ok(work) => Found::Work(Box::new(work)),
        Err(_) => Found::Odd("damaged"),
    })
}

/// Give a file a name that no other one has.
fn set_aside(file: &Path, word: &str) -> anyhow::Result<String> {
    let stem = file.file_stem().and_then(|name| name.to_str());
    let stem = stem.context("The show has no file name")?;
    for number in 1..1000 {
        let name = format!("{stem}.{word}-{number}.json");
        let target = file.with_file_name(&name);
        // Claims the name, so that an older one is never replaced.
        let claimed = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target);
        match claimed {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            claimed => drop(claimed?),
        }
        if let Err(error) = std::fs::rename(file, &target) {
            // Only the empty file that was made just now.
            let _ = std::fs::remove_file(&target);
            return Err(error.into());
        }
        return Ok(name);
    }
    anyhow::bail!("There are too many damaged files of this show")
}

fn write_work(file: &Path, raw: &[u8]) -> anyhow::Result<()> {
    let dir = file.parent().context("The show has no folder")?;
    std::fs::create_dir_all(dir)?;
    let part = file.with_extension("part");
    let mut written = std::fs::File::create(&part)?;
    written.write_all(raw)?;
    written.sync_all()?;
    drop(written);
    std::fs::rename(&part, file)?;
    sync_desks_dir(dir)?;
    Ok(())
}

pub(super) fn ensure_size(work: &SavedWork) -> anyhow::Result<()> {
    let raw = serde_json::to_vec(work)?;
    ensure!(raw.len() <= MOST_BYTES, "The show is too large");
    Ok(())
}

impl Engine {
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

    /// The work on one model. Fails when there is a file that cannot be read
    /// now or that a newer version made. Nothing is written over it.
    pub(super) fn saved_work(&self, driver: &str, model: &str) -> anyhow::Result<SavedWork> {
        let mut works = self.prepared.works.lock().unwrap();
        self.load_work(&mut works, driver, model)
    }

    fn load_work(
        &self,
        works: &mut HashMap<Model, SavedWork>,
        driver: &str,
        model: &str,
    ) -> anyhow::Result<SavedWork> {
        let key = (driver.to_string(), model.to_string());
        if let Some(work) = works.get(&key) {
            return Ok(work.clone());
        }
        let found = match self.prepared_file(driver, model) {
            Some(file) => read_work(&file)
                .and_then(|found| {
                    if let Found::Odd(word) = found {
                        let name = set_aside(&file, word)?;
                        let mut aside = self.prepared.aside.lock().unwrap();
                        aside.insert(key.clone(), name);
                    }
                    Ok(found)
                })
                .context("The saved show cannot be read")?,
            None => Found::Nothing,
        };
        let work = match found {
            Found::Work(work) => *work,
            Found::Newer => anyhow::bail!("This show was made by a newer OpenFader"),
            Found::Nothing | Found::Odd(_) => SavedWork::default(),
        };
        works.insert(key, work.clone());
        Ok(work)
    }

    fn store_work(
        &self,
        works: &mut HashMap<Model, SavedWork>,
        key: &Model,
        saved: SavedWork,
    ) -> anyhow::Result<()> {
        let (driver, model) = key;
        // What is there is looked at first, and not written over.
        let before = self.load_work(works, driver, model)?;
        let same = before.taken == saved.taken && before.edited == saved.edited;
        if same && !self.prepared.unsaved.lock().unwrap().contains(key) {
            return Ok(());
        }
        let raw = serde_json::to_vec(&saved)?;
        works.insert(key.clone(), saved);
        ensure!(raw.len() <= MOST_BYTES, "The show is too large");
        match self.prepared_file(driver, model) {
            Some(file) => write_work(&file, &raw),
            None => Ok(()),
        }
    }

    /// Store the work on one model.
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
        let key = (driver.to_string(), model.to_string());
        // The lock also keeps an older save from landing after a newer one.
        let mut works = self.prepared.works.lock().unwrap();
        let stored = self.store_work(&mut works, &key, saved);
        let mut unsaved = self.prepared.unsaved.lock().unwrap();
        match stored {
            Ok(()) => unsaved.remove(&key),
            Err(_) => unsaved.insert(key),
        };
        stored
    }

    /// Put a show from a backup in its place. One that is there stays, unless
    /// somebody chose to `replace` it. Its file is then kept under another name.
    pub(super) fn restore_work(
        &self,
        driver: &str,
        model: &str,
        show: SavedWork,
        replace: bool,
    ) -> anyhow::Result<()> {
        let key = (driver.to_string(), model.to_string());
        let mut works = self.prepared.works.lock().unwrap();
        let before = self.load_work(&mut works, driver, model)?;
        if before.same(&show) || !(before.is_empty() || replace) {
            return Ok(());
        }
        let file = self.prepared_file(driver, model);
        let file = file.filter(|file| !before.is_empty() && file.exists());
        let aside = match &file {
            Some(file) => Some((file, set_aside(file, "replaced")?)),
            None => None,
        };
        let stored = self.store_work(&mut works, &key, show);
        if stored.is_err() {
            if let Some((file, name)) = aside {
                let _ = std::fs::rename(file.with_file_name(name), file);
            }
            works.insert(key, before);
            return stored;
        }
        self.prepared.unsaved.lock().unwrap().remove(&key);
        self.prepared.aside.lock().unwrap().remove(&key);
        Ok(())
    }

    /// Remove what was prepared for a model, because somebody asked for it.
    pub(super) fn forget_work(&self, driver: &str, model: &str) -> anyhow::Result<()> {
        let mut works = self.prepared.works.lock().unwrap();
        if let Some(file) = self.prepared_file(driver, model) {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        let key = (driver.to_string(), model.to_string());
        self.prepared.unsaved.lock().unwrap().remove(&key);
        self.prepared.aside.lock().unwrap().remove(&key);
        works.insert(key, SavedWork::default());
        Ok(())
    }
}
