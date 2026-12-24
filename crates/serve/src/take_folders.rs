//! Where the takes are. The settings, locks and journals of the recorder always
//! stay in its data folder. New takes go to one folder, which can be on another
//! disk. The folders that were used before are remembered, so that the takes in
//! them are still found; nothing is moved.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Names the folder for new takes. The app cannot change it then.
pub const VARIABLE: &str = "OPENFADER_RECORDINGS_DIR";
const PREFERENCE: &str = "recordings-folder";
/// The takes that were seen in the chosen folders.
const SEEN: &str = "recordings-seen";
/// What the list shows of a take.
const SHOWN: [&str; 6] = [
    "name",
    "frames",
    "sample_rate",
    "channels",
    "complete",
    "capture_sample_format",
];
/// A file in each folder that was chosen. Where a disk is not connected, an
/// empty folder on the system disk can have the same path.
const MARK: &str = ".openfader-recordings";
const UNREADABLE: &str =
    "The recordings folder is not known. Choose it again in the setup of the recorder.";
const NOT_ABSOLUTE: &str = "The recordings folder needs its full path.";
const ON_NETWORK: &str =
    "This folder is on the network. Choose one on a disk of the recorder computer.";

/// A copy of the choice. It is read from the disk each time, so that every part
/// of the host always has the same one.
#[derive(Clone)]
pub(crate) struct TakeFolders {
    /// The first is for new takes.
    all: Vec<PathBuf>,
    /// Those used before whose disk does not answer. Nothing asks it again
    /// until it does.
    hung: Vec<PathBuf>,
    /// The data folder of the recorder, which is used until one is chosen.
    data: PathBuf,
    /// Comes from [`VARIABLE`].
    fixed: bool,
    unreadable: bool,
}

struct Saved {
    chosen: Option<PathBuf>,
    known: Vec<PathBuf>,
}

fn saved(data: &Path) -> Option<Saved> {
    let bytes = match crate::recorder::read_preference(
        &data.join(format!("{PREFERENCE}.json")),
        262_144,
        "Cannot read the recordings folder",
        "The list of recordings folders is too large",
    ) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Some(Saved {
                chosen: None,
                known: Vec::new(),
            })
        }
        Err(e) => {
            eprintln!("{e}");
            return None;
        }
    };
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let chosen = match &value["chosen"] {
        Value::Null => None,
        value => Some(folder(value)?),
    };
    let known = value["known"].as_array()?.iter().map(folder);
    Some(Saved {
        chosen,
        known: known.collect::<Option<_>>()?,
    })
}
fn folder(value: &Value) -> Option<PathBuf> {
    let folder = PathBuf::from(value.as_str()?);
    folder.is_absolute().then_some(folder)
}
fn named() -> Option<PathBuf> {
    std::env::var_os(VARIABLE)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The folders that are being read, and since when.
static ASKED: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());
/// How long the others wait for the disk of one folder.
const PAUSE: Duration = Duration::from_millis(700);

fn asked() -> MutexGuard<'static, Vec<(PathBuf, Instant)>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}
fn is_hung(folder: &Path) -> bool {
    asked()
        .iter()
        .any(|(asked, since)| asked == folder && since.elapsed() >= PAUSE)
}

/// Reads a folder on a thread of its own, or nothing while an earlier one has
/// no answer yet.
fn ask<T: Send + 'static>(
    folder: &Path,
    read: impl FnOnce(&Path) -> T + Send + 'static,
) -> Option<mpsc::Receiver<T>> {
    let mut all = asked();
    if all.iter().any(|(asked, _)| asked == folder) {
        return None;
    }
    all.push((folder.to_owned(), Instant::now()));
    drop(all);
    let folder = folder.to_owned();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let found = read(&folder);
        asked().retain(|(asked, _)| *asked != folder);
        let _ = tx.send(found);
    });
    Some(rx)
}

impl TakeFolders {
    pub(crate) fn read(data: &Path) -> Self {
        let named = named();
        let saved = saved(data);
        let fixed = named.is_some();
        let unreadable = saved.is_none() && !fixed;
        let (chosen, known) = saved.map_or((None, Vec::new()), |s| (s.chosen, s.known));
        let first = named.or(chosen).unwrap_or_else(|| data.to_owned());
        let mut all = vec![first];
        for folder in std::iter::once(data.to_owned()).chain(known) {
            if !all.contains(&folder) {
                all.push(folder);
            }
        }
        Self {
            all,
            hung: Vec::new(),
            data: data.to_owned(),
            fixed,
            unreadable,
        }
        .without_hung()
    }
    /// The folder for new takes always stays.
    fn without_hung(mut self) -> Self {
        let known: Vec<_> = self.all.drain(..).chain(self.hung.drain(..)).collect();
        for (at, folder) in known.into_iter().enumerate() {
            if at > 0 && is_hung(&folder) {
                self.hung.push(folder);
            } else {
                self.all.push(folder);
            }
        }
        self
    }
    /// What `read` finds in each folder. This waits for the one for new takes,
    /// and leaves out others that do not answer.
    pub(crate) fn look<T: Send + 'static>(
        mut self,
        read: impl Fn(&Path) -> T + Clone + Send + 'static,
    ) -> (Self, Vec<T>) {
        // One that answers again is found again.
        self.all.append(&mut self.hung);
        let mut found = Vec::new();
        for (at, folder) in self.all.iter().enumerate() {
            loop {
                if let Some(answer) = ask(folder, read.clone()) {
                    found.extend(if at == 0 {
                        answer.recv().ok()
                    } else {
                        answer.recv_timeout(PAUSE).ok()
                    });
                    break;
                }
                if at > 0 && is_hung(folder) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        (self.without_hung(), found)
    }
    /// For the start of the recorder. A folder that [`VARIABLE`] names for the
    /// first time is taken into use, so that it is known later without it. Says
    /// why that failed.
    pub(crate) fn begin(data: &Path) -> (Self, Option<String>) {
        let folders = Self::read(data);
        if !folders.fixed || folders.current() == data {
            return (folders, None);
        }
        let taken_up = match saved(data) {
            Some(saved) if !saved.known.iter().any(|known| known == folders.current()) => {
                let folder = folders.current().to_owned();
                take_up(data, &folder)
                    .and_then(|()| remember(data, saved.chosen, saved.known, folder))
            }
            Some(_) => Ok(()),
            // Writing it now would lose what it holds.
            None => Err("The list of recordings folders could not be read.".into()),
        };
        (folders, taken_up.err())
    }
    /// Where new takes go.
    pub(crate) fn current(&self) -> &Path {
        &self.all[0]
    }
    pub(crate) fn all(&self) -> &[PathBuf] {
        &self.all
    }
    /// The folder that holds a take, or the one for new takes without it.
    pub(crate) fn of(&self, take: &str) -> &Path {
        openfader_audio::folder_of(&self.all, take)
    }
    /// Why no take can be made now, for the user.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        if self.unreadable {
            Some(UNREADABLE)
        } else if !self.current().is_absolute() {
            Some(NOT_ABSOLUTE)
        } else if !self.there(self.current()) {
            Some(openfader_audio::FOLDER_GONE)
        } else {
            None
        }
    }
    /// Whether every folder can be looked into. Otherwise a take that is not
    /// found is not gone.
    pub(crate) fn complete(&self) -> bool {
        !self.unreadable
            && self.hung.is_empty()
            && self.all.iter().all(|folder| self.there(folder))
    }
    fn there(&self, folder: &Path) -> bool {
        folder == self.data
            || !self.hung.iter().any(|hung| hung == folder) && folder.join(MARK).is_file()
    }
    /// Where exports and imports wait. They need as much room as the takes. A
    /// take can still be exported while the disk for new ones is away.
    pub(crate) fn transfers(&self) -> PathBuf {
        let folder = if self.problem().is_none() {
            self.current()
        } else {
            self.data.as_path()
        };
        folder.join("transfers")
    }
    pub(crate) fn is_fixed(&self) -> bool {
        self.fixed
    }
    /// What the app shows. `error` says more than the folder does.
    pub(crate) fn to_json(&self, error: Option<&str>) -> Value {
        json!({
            "folder": self.current().to_string_lossy(),
            "default": self.current() == self.data,
            "fixed": self.fixed,
            "problem": self.problem().map(|problem| error.unwrap_or(problem)),
        })
    }
    /// Keeps what the list shows of the takes in the chosen folders, for the
    /// time when their disk is away.
    pub(crate) fn note_takes(&self) {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock();
        let before = seen(&self.data);
        let mut now = Map::new();
        let known = self.all.iter().chain(&self.hung);
        for folder in known.filter(|folder| **folder != self.data) {
            let Some(name) = folder.to_str() else {
                continue;
            };
            let listed = self
                .there(folder)
                .then(|| openfader_audio::takes_in(std::slice::from_ref(folder)))
                .and_then(Result::ok)
                // The disk can go while it is read.
                .filter(|_| self.there(folder));
            let takes = match listed {
                Some(mut takes) => {
                    takes.sort_by(|a, b| a.0.cmp(&b.0));
                    Some(takes.into_iter().map(shown).collect())
                }
                None => before.get(name).cloned(),
            };
            if let Some(takes) = takes {
                now.insert(name.to_owned(), takes);
            }
        }
        if now == before {
            return;
        }
        if let Err(e) = crate::recorder::write_preference(
            &self.data,
            SEEN,
            &Value::Object(now),
            "Cannot save the list of takes on other disks",
        ) {
            eprintln!("{e}");
        }
    }
    /// The takes that were seen in the folders that are not there now, without
    /// those that `known` finds elsewhere.
    pub(crate) fn takes_away(&self, known: impl Fn(&str) -> bool) -> Vec<Value> {
        let away: Vec<_> = self
            .all
            .iter()
            .filter(|folder| !self.there(folder))
            .chain(&self.hung)
            .filter_map(|folder| folder.to_str())
            .collect();
        if away.is_empty() {
            return Vec::new();
        }
        let mut seen = seen(&self.data);
        let mut takes = Vec::new();
        for folder in away {
            if let Some(Value::Array(listed)) = seen.remove(folder) {
                takes.extend(listed);
            }
        }
        takes.retain(|take| take["id"].as_str().is_some_and(|id| !known(id)));
        takes
    }
    /// Whether `folder` can be chosen. Everything here waits for its disk.
    pub(crate) fn check(data: &Path, folder: &Path) -> Result<(), String> {
        if folder == data {
            return Ok(());
        }
        if on_network(folder) {
            return Err(ON_NETWORK.into());
        }
        take_up(data, folder)?;
        // A link can lead to one.
        if folder.canonicalize().is_ok_and(|place| on_network(&place)) {
            return Err(ON_NETWORK.into());
        }
        Ok(())
    }
    /// Use `folder` for new takes, or the data folder without one. It was
    /// checked before.
    pub(crate) fn choose(data: &Path, folder: Option<PathBuf>) -> Result<Self, String> {
        if named().is_some() {
            return Err(format!(
                "The recordings folder is set with {VARIABLE} on the recorder computer."
            ));
        }
        let folder = folder.filter(|folder| folder != data);
        let known = match saved(data) {
            Some(saved) => saved.known,
            None => {
                keep_unreadable(data)?;
                Vec::new()
            }
        };
        match folder {
            None => write(data, None, &known)?,
            Some(folder) => remember(data, Some(folder.clone()), known, folder)?,
        }
        Ok(Self::read(data))
    }
}

/// See that takes can be made in `folder`, and mark it.
fn take_up(data: &Path, folder: &Path) -> Result<(), String> {
    use std::io::{ErrorKind, Write};
    if !folder.is_absolute() {
        return Err(NOT_ABSOLUTE.into());
    }
    if folder.to_str().is_none() {
        return Err("The name of this folder cannot be used.".into());
    }
    let said = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => openfader_audio::FOLDER_GONE.to_owned(),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            openfader_audio::FOLDER_READ_ONLY.to_owned()
        }
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "This disk is full.".to_owned(),
        _ => format!("This folder cannot be used: {e}"),
    };
    let place = folder.canonicalize().map_err(said)?;
    if data
        .canonicalize()
        .is_ok_and(|data| place.starts_with(data))
    {
        return Err("Choose a folder outside the one that OpenFader uses itself.".into());
    }
    if place.join("manifest.json").exists() {
        return Err("This folder is a take. Choose the folder that it is in.".into());
    }
    // Written each time, which shows whether it can be.
    let mut mark = std::fs::File::create(place.join(MARK)).map_err(said)?;
    mark.write_all(b"OpenFader records here. Keep this file.\n")
        .and_then(|()| mark.sync_all())
        .map_err(said)
}

/// The takes by folder. Without this list they are only missing from the app
/// while their disk is away.
fn seen(data: &Path) -> Map<String, Value> {
    let read = crate::recorder::read_preference(
        &data.join(format!("{SEEN}.json")),
        16 * 1024 * 1024,
        "Cannot read the list of takes on other disks",
        "The list of takes on other disks is too large",
    );
    match read {
        Ok(Some(bytes)) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Ok(None) => Map::new(),
        Err(e) => {
            eprintln!("{e}");
            Map::new()
        }
    }
}
fn shown((id, manifest): (String, openfader_audio::TakeManifest)) -> Value {
    let mut manifest = json!(manifest);
    if let Some(manifest) = manifest.as_object_mut() {
        manifest.retain(|key, _| SHOWN.contains(&key.as_str()));
    }
    json!({"id":id,"manifest":manifest})
}

/// Whether the system says that `folder` is on another computer. Such a folder
/// can stop answering in the middle of a recording. It is not asked itself.
#[cfg(target_os = "linux")]
pub(crate) fn on_network(folder: &Path) -> bool {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    let kind = mounts
        .lines()
        .filter_map(|line| {
            let (mount, source) = line.split_once(" - ")?;
            let point = mount.split(' ').nth(4)?.replace("\\040", " ");
            let depth = Path::new(&point).components().count();
            folder
                .starts_with(&point)
                .then(|| (depth, source.split(' ').next().unwrap_or("")))
        })
        // Of two in one place, the later one is seen.
        .max_by_key(|(depth, _)| *depth)
        .map_or("", |(_, kind)| kind);
    matches!(
        kind,
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "afs"
            | "ceph"
            | "davfs"
            | "fuse.sshfs"
            | "fuse.rclone"
            | "fuse.davfs"
            | "fuse.glusterfs"
            | "fuse.gvfsd-fuse"
            | "fuse.kio-fuse"
    )
}
#[cfg(target_os = "macos")]
pub(crate) fn on_network(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: path is NUL terminated and info points to valid writable storage.
    if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: statfs initialized info on the successful call above.
    let info = unsafe { info.assume_init() };
    info.f_flags & (libc::MNT_LOCAL as u32) == 0
}
#[cfg(windows)]
pub(crate) fn on_network(folder: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = folder.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            const DRIVE_REMOTE: u32 = 4;
            let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: root is NUL terminated.
            let kind =
                unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
            kind == DRIVE_REMOTE
        }
        _ => false,
    }
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn on_network(_: &Path) -> bool {
    false
}

fn remember(
    data: &Path,
    chosen: Option<PathBuf>,
    mut known: Vec<PathBuf>,
    folder: PathBuf,
) -> Result<(), String> {
    if !known.contains(&folder) {
        known.push(folder);
    }
    write(data, chosen.as_deref(), &known)
}
/// The list that cannot be read stays in the data folder under another name, so
/// that the folders in it can still be found.
fn keep_unreadable(data: &Path) -> Result<(), String> {
    let list = data.join(format!("{PREFERENCE}.json"));
    for number in 1..1000 {
        let kept = data.join(format!("{PREFERENCE}.damaged-{number}.json"));
        // Claims the name, so that an older one is never replaced.
        let claimed = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&kept);
        let moved = match claimed {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => Err(e),
            Ok(_) => std::fs::rename(&list, &kept).inspect_err(|_| {
                // Only the empty file that was made just now.
                let _ = std::fs::remove_file(&kept);
            }),
        };
        return moved
            .map_err(|e| format!("Cannot keep the old list of recordings folders: {e}"));
    }
    Err("There are too many damaged lists of recordings folders.".into())
}
fn write(data: &Path, chosen: Option<&Path>, known: &[PathBuf]) -> Result<(), String> {
    crate::recorder::write_preference(
        data,
        PREFERENCE,
        &json!({"chosen":chosen,"known":known}),
        "Cannot save the recordings folder",
    )
}
