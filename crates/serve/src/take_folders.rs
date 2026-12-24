//! Where the takes are. The settings, locks and journals of the recorder always
//! stay in its data folder. New takes go to one folder, which can be on another
//! disk. The folders that were used before are remembered, so that the takes in
//! them are still found; nothing is moved.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Names the folder for new takes. The app cannot change it then.
pub const VARIABLE: &str = "OPENFADER_RECORDINGS_DIR";
const PREFERENCE: &str = "recordings-folder";
/// A file in each folder that was chosen. Where a disk is not connected, an
/// empty folder on the system disk can have the same path.
const MARK: &str = ".openfader-recordings";
const UNREADABLE: &str =
    "The recordings folder is not known. Choose it again in the setup of the recorder.";
const NOT_ABSOLUTE: &str = "The recordings folder needs its full path.";

/// A copy of the choice. It is read from the disk each time, so that every part
/// of the host always has the same one.
#[derive(Clone)]
pub(crate) struct TakeFolders {
    /// The first is for new takes.
    all: Vec<PathBuf>,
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
            data: data.to_owned(),
            fixed,
            unreadable,
        }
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
        !self.unreadable && self.all.iter().all(|folder| self.there(folder))
    }
    fn there(&self, folder: &Path) -> bool {
        folder == self.data || folder.join(MARK).is_file()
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
    /// Use `folder` for new takes, or the data folder without one.
    pub(crate) fn choose(data: &Path, folder: Option<PathBuf>) -> Result<Self, String> {
        if named().is_some() {
            return Err(format!(
                "The recordings folder is set with {VARIABLE} on the recorder computer."
            ));
        }
        let folder = folder.filter(|folder| folder != data);
        let known = saved(data).map_or_else(Vec::new, |saved| saved.known);
        match folder {
            None => write(data, None, &known)?,
            Some(folder) => {
                take_up(data, &folder)?;
                remember(data, Some(folder.clone()), known, folder)?;
            }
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
fn write(data: &Path, chosen: Option<&Path>, known: &[PathBuf]) -> Result<(), String> {
    crate::recorder::write_preference(
        data,
        PREFERENCE,
        &json!({"chosen":chosen,"known":known}),
        "Cannot save the recordings folder",
    )
}
