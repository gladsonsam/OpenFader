//! Looks at the folders of the takes beside the recorder. A disk that does not
//! answer can hold up whoever asks it for a minute, and the recorder has to
//! take Stop meanwhile.

use crate::take_folders::TakeFolders;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::oneshot;

/// Between two looks.
const EVERY: Duration = Duration::from_secs(2);
/// How long the recorder waits for a disk, which mostly answers at once.
const SOON: Duration = Duration::from_millis(250);
/// After this time without an answer nothing more is asked of the disk.
const SILENT_AFTER: Duration = Duration::from_secs(2);
/// For what cannot go on without the disk.
const PATIENCE: Duration = Duration::from_secs(5);
pub(crate) const SILENT: &str =
    "The recordings disk does not answer. Check it or choose another folder.";

/// Runs `work` where it holds up nothing else.
pub(crate) fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

/// What the folders of the takes were like a moment ago.
pub(crate) struct DiskLook {
    pub(crate) folders: TakeFolders,
    /// Why the folder that the environment names is not used.
    pub(crate) folder_error: Option<String>,
    /// For the app.
    pub(crate) recordings: Value,
    pub(crate) transfers: PathBuf,
    pub(crate) free: Result<u64, String>,
    /// The take in use and its size.
    pub(crate) take: Option<(String, Result<u64, String>)>,
    pub(crate) revision: Option<String>,
    /// The revision that was kept for the time when a disk is away.
    pub(crate) noted: Option<String>,
    note: bool,
}
impl DiskLook {
    /// `retry` takes the folder up that the environment names.
    pub(crate) fn at(
        data: &Path,
        mut folders: TakeFolders,
        mut folder_error: Option<String>,
        retry: bool,
        take: Option<String>,
        growing: bool,
        noted: Option<String>,
    ) -> Self {
        if retry {
            (folders, folder_error) = TakeFolders::begin(data);
        }
        let settled_but = take.clone().filter(|_| growing);
        let (folders, listed) = folders.look(move |folder| listing(folder, settled_but.as_deref()));
        let recordings = folders.to_json(folder_error.as_deref());
        let transfers = folders.transfers();
        // Where its disk is away, another one can be at the same path.
        let free = match recordings["problem"].as_str() {
            Some(problem) => Err(problem.to_owned()),
            None => openfader_audio::available_storage_bytes(folders.current())
                .map_err(|e| e.to_string()),
        };
        let revision = revision_of(listed.into_iter().flatten());
        let note = !growing && revision != noted;
        let take = take.map(|id| {
            let bytes = take_storage_bytes(folders.of(&id), &id).map_err(|e| e.to_string());
            (id, bytes)
        });
        Self {
            folders,
            folder_error,
            recordings,
            transfers,
            free,
            take,
            noted: if note { revision.clone() } else { noted },
            revision,
            note,
        }
    }
}

/// One look at a time. The next waits for one that got no answer.
#[derive(Default)]
pub(crate) struct DiskWatch {
    running: Option<oneshot::Receiver<DiskLook>>,
    started: Option<Instant>,
}
impl DiskWatch {
    /// The look that ended since the last question.
    pub(crate) fn fetch(&mut self) -> Option<DiskLook> {
        let ended = self.running.as_mut()?.try_recv();
        if matches!(ended, Err(oneshot::error::TryRecvError::Empty)) {
            return None;
        }
        self.running = None;
        ended.ok()
    }
    pub(crate) fn due(&self) -> bool {
        self.running.is_none() && self.started.is_none_or(|at| at.elapsed() >= EVERY)
    }
    /// Starts a look. A disk that answers at once is not waited for later.
    pub(crate) async fn start(
        &mut self,
        look: impl FnOnce() -> DiskLook + Send + 'static,
    ) -> Option<DiskLook> {
        self.started = Some(Instant::now());
        let (tx, rx) = oneshot::channel();
        std::thread::spawn(move || {
            let look = look();
            let folders = look.note.then(|| look.folders.clone());
            let _ = tx.send(look);
            // Reads every take, so the recorder does not wait for it.
            if let Some(folders) = folders {
                folders.note_takes();
            }
        });
        let running = self.running.insert(rx);
        let ended = tokio::time::timeout(SOON, running).await.ok()?;
        self.running = None;
        ended.ok()
    }
    /// Whether the disk leaves the recorder waiting.
    pub(crate) fn silent(&self) -> bool {
        self.running.is_some() && self.started.is_some_and(|at| at.elapsed() >= SILENT_AFTER)
    }
}

/// Answers with the takes. The recorder goes on where the disk is slow, and
/// gets the revision where it is not.
pub(crate) async fn answer_takes(
    folders: TakeFolders,
    growing: Option<String>,
    reply: oneshot::Sender<Value>,
) -> Option<String> {
    let mut listed = aside(move || {
        // Before the list, so that a change meanwhile is asked for again.
        let revision = takes_revision(&folders, growing.as_deref());
        let value = match openfader_audio::takes_in(folders.all()) {
            Ok(takes) => {
                let away = folders.takes_away(|id| takes.iter().any(|(take, _)| take == id));
                let takes = takes
                    .into_iter()
                    .map(|(id, manifest)| json!({"id":id,"manifest":manifest}));
                json!({"takes":takes.collect::<Vec<_>>(),"away":away,"revision":&revision})
            }
            Err(e) => json!({"takes":[],"error":e.to_string()}),
        };
        (value, revision)
    });
    let failed = || json!({"error":"The takes could not be listed. Try again."});
    match tokio::time::timeout(SOON, &mut listed).await {
        Ok(Ok((value, revision))) => {
            let _ = reply.send(value);
            revision
        }
        Ok(Err(_)) => {
            let _ = reply.send(failed());
            None
        }
        Err(_) => {
            tokio::spawn(async move {
                let value = listed.await.map_or_else(|_| failed(), |list| list.0);
                let _ = reply.send(value);
            });
            None
        }
    }
}

/// Uses `folder` for new takes, or the data folder without one.
pub(crate) async fn choose_folder(
    data: &Path,
    folder: Option<PathBuf>,
) -> Result<TakeFolders, String> {
    if let Some(folder) = folder.clone() {
        let data = data.to_owned();
        let checked = aside(move || TakeFolders::check(&data, &folder));
        tokio::time::timeout(PATIENCE, checked)
            .await
            .map_err(|_| "This disk does not answer. Choose another folder.".to_owned())?
            .map_err(|_| "This folder cannot be used.".to_owned())??;
    }
    TakeFolders::choose(data, folder)
}

/// Changes when a take is added, changed or removed, so that the list of takes
/// is asked for only then. `growing` is the one being recorded: its manifest is
/// written every few seconds.
fn takes_revision(folders: &TakeFolders, growing: Option<&str>) -> Option<String> {
    revision_of(
        folders
            .all()
            .iter()
            .filter_map(|folder| listing(folder, growing)),
    )
}

/// The name of a take, and when its manifest was written and how long it is.
type Listed = (OsString, Option<(Option<SystemTime>, u64)>);

/// The takes in one folder, or nothing where it cannot be read.
fn listing(folder: &Path, growing: Option<&str>) -> Option<Vec<Listed>> {
    let takes = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let manifest = std::fs::metadata(entry.path().join("manifest.json")).ok()?;
            let name = entry.file_name();
            let settled = growing.is_none_or(|take| name != take);
            let state = settled.then(|| (manifest.modified().ok(), manifest.len()));
            Some((name, state))
        })
        .collect();
    Some(takes)
}

fn revision_of(folders: impl Iterator<Item = Vec<Listed>>) -> Option<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let there: Vec<_> = folders.collect();
    if there.is_empty() {
        return None;
    }
    let mut takes: Vec<Listed> = there.into_iter().flatten().collect();
    takes.sort();
    let mut hash = DefaultHasher::new();
    takes.hash(&mut hash);
    Some(format!("{:016x}", hash.finish()))
}

/// A symlink, or on Windows any reparse point.
fn is_linked(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.file_type().is_symlink();
    linked
}

fn take_storage_bytes(root: &Path, id: &str) -> std::io::Result<u64> {
    let mut components = Path::new(id).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(std::io::Error::other("Invalid take identity"));
    }
    if is_linked(&std::fs::symlink_metadata(root.join(id))?) {
        return Err(std::io::Error::other("Take storage must not be linked"));
    }
    let base = root.canonicalize()?;
    let take = root.join(id).canonicalize()?;
    if take == base || !take.starts_with(&base) {
        return Err(std::io::Error::other("Take is outside recorder storage"));
    }
    let mut pending = vec![take];
    let (mut size, mut entries) = (0u64, 0usize);
    while let Some(path) = pending.pop() {
        entries += 1;
        if entries > 100_000 {
            return Err(std::io::Error::other("Take metadata scan limit reached"));
        }
        let meta = std::fs::symlink_metadata(&path)?;
        if is_linked(&meta) {
            return Err(std::io::Error::other(
                "Take metadata contains a linked path",
            ));
        }
        if meta.is_dir() {
            for entry in std::fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else if meta.is_file() {
            size = size
                .checked_add(meta.len())
                .ok_or_else(|| std::io::Error::other("Take size overflow"))?;
        }
    }
    Ok(size)
}
