//! The rack's files: racks, plugin states, presets, scan results and the list
//! of audio links. Whatever is read from disk is checked before it is used.
use super::rack::{valid_slot, Rack, RackFile, SlotFile};
use openfader_plugins::{link::LinkInfo, model::MAX_SLOTS, scan::ScanCache};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const VERSION: u64 = 1;
const LARGEST_RACK: u64 = 16 << 20;
const LARGEST_SCAN: u64 = 128 << 20;
const LARGEST_STATE: u64 = 256 << 20;
const MOST_PRESETS: usize = 10_000;
/// Start of the names of states that have not been taken in yet.
const INCOMING: &str = "incoming-";

/// What a rack belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Live,
    Take(String),
}

impl Scope {
    /// `"live"` or `{"take":"<id>"}`.
    pub fn read(value: &Value) -> Result<Self, String> {
        if value == "live" {
            return Ok(Self::Live);
        }
        match value["take"].as_str() {
            Some(id) if valid_take(id) => Ok(Self::Take(id.to_owned())),
            _ => Err("This recording is not known.".into()),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Self::Live => json!("live"),
            Self::Take(id) => json!({ "take": id }),
        }
    }
}

/// The recorder's rule for take names, and nothing a file name cannot hold.
pub fn valid_take(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && !id.starts_with('.')
        && !id.contains(['/', '\\', ':'])
        && !id.chars().any(char::is_control)
        && !id.eq_ignore_ascii_case("transfers")
        && !id.eq_ignore_ascii_case("plugins")
}

pub fn valid_state(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresetKind {
    Plugin,
    Chain,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    pub version: u64,
    /// Also the file's name.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub kind: PresetKind,
    /// The places' own names mean nothing here.
    pub plugins: Vec<SlotFile>,
}

impl Preset {
    pub fn new(name: String, kind: PresetKind, plugins: Vec<SlotFile>) -> Result<Self, String> {
        let id = getrandom::u64().map_err(|e| format!("The preset could not be saved: {e}"))?;
        Ok(Self {
            version: VERSION,
            id: format!("{id:016x}"),
            name,
            kind,
            plugins,
        })
    }

    fn valid(&self) -> bool {
        let count = match self.kind {
            PresetKind::Plugin => 1..=1,
            PresetKind::Chain => 1..=MAX_SLOTS,
        };
        valid_name(&self.name).is_ok()
            && count.contains(&self.plugins.len())
            && self.plugins.iter().all(valid_slot)
    }
}

pub fn valid_name(name: &str) -> Result<&str, String> {
    openfader_audio::validate_take_name(name)
        .map_err(|_| "A name has 1 to 120 characters.".to_string())
}

/// One chain for the audio side.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Linked {
    pub id: String,
    pub channels: Vec<u16>,
    pub link: LinkInfo,
}

/// How reading a rack went.
pub enum Found {
    Rack(Rack),
    /// Set aside; the second is what the user is told.
    Damaged(String),
    /// It is there and has to stay as it is.
    Unusable(String),
}

pub struct Store {
    root: PathBuf,
    folder: PathBuf,
    next_incoming: u64,
    /// States first seen since the start. One of them that nothing names any
    /// more is removed; older ones only at the next start.
    fresh: HashSet<String>,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self, String> {
        let folder = root.join("plugins");
        if folder.to_str().is_none() {
            return Err("Plugins do not work with the name of the recordings folder.".into());
        }
        for part in ["racks", "state", "presets"] {
            fs::create_dir_all(folder.join(part))
                .map_err(|e| format!("The folder for plugins could not be made: {e}"))?;
        }
        let store = Self::at(root);
        store.remove_links();
        store.remove_unused();
        Ok(store)
    }

    fn at(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            folder: root.join("plugins"),
            next_incoming: 0,
            fresh: HashSet::new(),
        }
    }

    // Racks

    fn rack_file(&self, scope: &Scope) -> PathBuf {
        let name = match scope {
            Scope::Live => "live.json".into(),
            Scope::Take(id) => format!("take-{id}.json"),
        };
        self.folder.join("racks").join(name)
    }

    /// Rate and track count of a recording.
    pub fn take(&self, id: &str) -> Result<(u32, u16), String> {
        let manifest = openfader_audio::read_manifest(self.root.join(id))
            .map_err(|_| "This recording could not be read.".to_string())?;
        Ok((manifest.sample_rate, manifest.channels))
    }

    pub fn read_rack(&self, scope: &Scope) -> Found {
        let path = self.rack_file(scope);
        let bytes = match read(&path, LARGEST_RACK) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Found::Rack(Rack::default()),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return self.set_aside(&path),
            Err(e) => return Found::Unusable(format!("The saved plugins could not be read: {e}")),
        };
        let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        if value["version"].as_u64().is_some_and(|v| v > VERSION) {
            return Found::Unusable(
                "These plugins were saved by a newer version of OpenFader.".into(),
            );
        }
        let rack = serde_json::from_value::<RackFile>(value).ok();
        match rack.and_then(Rack::from_file) {
            Some(rack) => Found::Rack(rack),
            None => self.set_aside(&path),
        }
    }

    fn set_aside(&self, path: &Path) -> Found {
        let free = (1..1000)
            .map(|n| match n {
                1 => path.with_extension("json.damaged"),
                n => path.with_extension(format!("json.damaged-{n}")),
            })
            .find(|path| fs::symlink_metadata(path).is_err());
        match free.map(|free| fs::rename(path, free)) {
            Some(Ok(())) => Found::Damaged(
                "The saved plugins were damaged. The file was kept and an empty rack opened."
                    .into(),
            ),
            _ => Found::Unusable("The saved plugins are damaged.".into()),
        }
    }

    pub fn write_rack(&self, scope: &Scope, rack: &Rack) -> io::Result<()> {
        write(&self.rack_file(scope), &rack.to_file(VERSION), true)
    }

    pub fn delete_rack(&self, scope: &Scope) -> io::Result<()> {
        match fs::remove_file(self.rack_file(scope)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    // States

    /// `None` when `sha` is no name of a state.
    pub fn state_file(&self, sha: &str) -> Option<String> {
        let path = self.folder.join("state").join(sha);
        valid_state(sha).then(|| path.to_string_lossy().into_owned())
    }

    /// Where the plugin host puts a state.
    pub fn incoming(&mut self) -> String {
        self.next_incoming += 1;
        let name = format!("{INCOMING}{}", self.next_incoming);
        let path = self.folder.join("state").join(name);
        path.to_string_lossy().into_owned()
    }

    pub fn arrived(&mut self, taken: &Taken) {
        if let Some(sha) = taken.sha.as_ref().filter(|_| taken.new) {
            self.fresh.insert(sha.clone());
        }
    }

    /// Remove states made since the start that are no longer `used`. Only
    /// after all racks were written: until then a file may still name them.
    pub fn sweep(&mut self, used: &HashSet<&str>) {
        let folder = self.folder.join("state");
        self.fresh.retain(|sha| {
            let keep = used.contains(sha.as_str());
            if !keep {
                let _ = fs::remove_file(folder.join(sha));
            }
            keep
        });
    }

    /// At the start: states that no file names, also none that was set aside
    /// or that a newer version wrote.
    fn remove_unused(&self) {
        let mut named = HashSet::new();
        for part in ["racks", "presets"] {
            let Ok(entries) = fs::read_dir(self.folder.join(part)) else {
                return;
            };
            for entry in entries {
                let bytes = entry.and_then(|entry| read(&entry.path(), LARGEST_RACK));
                // In doubt everything stays.
                let Ok(Some(bytes)) = bytes else {
                    return;
                };
                let words = bytes.split(|b| !b.is_ascii_hexdigit());
                let words = words.filter_map(|word| std::str::from_utf8(word).ok());
                named.extend(words.filter(|word| valid_state(word)).map(str::to_owned));
            }
        }
        let Ok(entries) = fs::read_dir(self.folder.join("state")) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let unused = valid_state(&name) && !named.contains(&*name);
            if unused || name.starts_with(INCOMING) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    // Presets

    /// Files that are not understood are left alone.
    pub fn read_presets(&self) -> Vec<Preset> {
        let mut presets = Vec::new();
        let entries = fs::read_dir(self.folder.join("presets"));
        for entry in entries.into_iter().flatten().flatten() {
            let path = entry.path();
            let id = path.file_stem().and_then(|name| name.to_str());
            let Some(id) = id.filter(|_| path.extension().is_some_and(|x| x == "json")) else {
                continue;
            };
            let Some(mut preset) = read_json::<Preset>(&path, LARGEST_RACK) else {
                continue;
            };
            if preset.version == VERSION && preset.valid() && presets.len() < MOST_PRESETS {
                preset.id = id.to_owned();
                presets.push(preset);
            }
        }
        presets
    }

    fn preset_file(&self, preset: &Preset) -> PathBuf {
        let name = format!("{}.json", preset.id);
        self.folder.join("presets").join(name)
    }

    pub fn write_preset(&self, preset: &Preset) -> Result<(), String> {
        write(&self.preset_file(preset), preset, true)
            .map_err(|e| format!("The preset could not be saved: {e}"))
    }

    pub fn delete_preset(&self, preset: &Preset) -> Result<(), String> {
        fs::remove_file(self.preset_file(preset))
            .map_err(|e| format!("The preset could not be deleted: {e}"))
    }

    // Scan results

    /// A cache that is not understood is made again by the next scan.
    pub fn read_scan(&self) -> ScanCache {
        read_json(&self.folder.join("scan.json"), LARGEST_SCAN).unwrap_or_default()
    }

    pub fn write_scan(&self, cache: &ScanCache) -> io::Result<()> {
        write(&self.folder.join("scan.json"), cache, true)
    }

    // Links

    pub fn write_links(&self, scope: &Scope, revision: u64, chains: &[Linked]) -> io::Result<()> {
        let value = json!({
            "version": VERSION,
            "scope": scope.json(),
            "revision": revision,
            "chains": chains,
        });
        write(&self.folder.join("links.json"), &value, false)
    }

    pub fn remove_links(&self) {
        let _ = fs::remove_file(self.folder.join("links.json"));
    }
}

/// Whether a take has plugins or marks, which no sound file can hold.
pub fn more_than_sound(root: &Path, take: &str) -> bool {
    if !valid_take(take) {
        return false;
    }
    let marks = fs::symlink_metadata(root.join(take).join("annotations.jsonl"));
    let rack = Store::at(root).rack_file(&Scope::Take(take.into()));
    marks.is_ok_and(|meta| meta.len() > 0)
        || read_json::<RackFile>(&rack, LARGEST_RACK).is_some_and(|rack| !rack.chains.is_empty())
}

/// Put the plugins of a take and their settings into its exported folder.
/// Not for the service thread, and only after everything was saved.
pub fn pack(root: &Path, take: &str, transfer: &str) -> Result<(), String> {
    let store = Store::at(root);
    let failed = |e: io::Error| format!("the plugins of a take were not exported: {e}");
    if !valid_take(take) || !valid_take(transfer) {
        return Err(failed(io::ErrorKind::InvalidInput.into()));
    }
    let bytes = read(&store.rack_file(&Scope::Take(take.into())), LARGEST_RACK);
    let Some(bytes) = bytes.map_err(failed)? else {
        return Ok(());
    };
    let file = rack_of(&bytes).ok_or_else(|| failed(io::ErrorKind::InvalidData.into()))?;
    if file.chains.is_empty() {
        return Ok(());
    }
    let folder = root.join("transfers").join(transfer).join("plugins");
    let packed = || -> io::Result<()> {
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("state"))?;
        for sha in states(&file) {
            let copied = fs::copy(
                store.folder.join("state").join(sha),
                folder.join("state").join(sha),
            );
            match copied {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        write(&folder.join("rack.json"), &file, true)
    };
    packed().map_err(failed)
}

/// Take in what [`pack`] put into the folder an imported take came from. The
/// plugins themselves may not be on this computer; their settings are kept.
pub fn unpack(root: &Path, take: &str, transfer: &str) -> Result<(), String> {
    let store = Store::at(root);
    let failed = |e: io::Error| format!("the plugins of a take were not imported: {e}");
    if !valid_take(take) || !valid_take(transfer) {
        return Err(failed(io::ErrorKind::InvalidInput.into()));
    }
    let folder = root.join("transfers").join(transfer).join("plugins");
    if fs::symlink_metadata(&folder).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok(());
    }
    let scope = Scope::Take(take.into());
    let unpacked = || -> io::Result<()> {
        let (from, to) = (folder.join("state"), store.folder.join("state"));
        for path in [&folder, &folder.join("rack.json"), &from] {
            openfader_audio::transfer::reject_link(path)?;
        }
        let bytes = read(&folder.join("rack.json"), LARGEST_RACK)?.unwrap_or_default();
        let file = rack_of(&bytes).ok_or(io::ErrorKind::InvalidData)?;
        let named: Vec<String> = states(&file).map(str::to_owned).collect();
        let rack = Rack::from_file(file).ok_or(io::ErrorKind::InvalidData)?;
        if fs::symlink_metadata(store.rack_file(&scope)).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::create_dir_all(&to)?;
        fs::create_dir_all(store.folder.join("racks"))?;
        for sha in named {
            let old = from.join(&sha);
            let size = match fs::symlink_metadata(&old) {
                // It was not there at the export either.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                meta => meta?.len(),
            };
            if size > LARGEST_STATE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            openfader_audio::transfer::reject_link(&old)?;
            let new = to.join(format!("{INCOMING}{sha}"));
            fs::copy(&old, &new)?;
            let taken = take_in(&new).map_err(io::Error::other)?;
            if taken.sha.as_ref() != Some(&sha) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        store.write_rack(&scope, &rack)
    };
    unpacked().map_err(failed)
}

fn rack_of(bytes: &[u8]) -> Option<RackFile> {
    let file: RackFile = serde_json::from_slice(bytes).ok()?;
    let mut slots = file.chains.iter().flat_map(|chain| &chain.slots);
    (file.version == VERSION && slots.all(valid_slot)).then_some(file)
}

fn states(file: &RackFile) -> impl Iterator<Item = &str> {
    let slots = file.chains.iter().flat_map(|chain| &chain.slots);
    slots.filter_map(|slot| slot.state.as_deref())
}

/// A state the plugin host has written.
pub struct Taken {
    /// `None`: the plugin has nothing to save.
    pub sha: Option<String>,
    /// There was no such state before.
    pub new: bool,
}

/// Give a state its lasting name. Reads the whole file; not for the service
/// thread.
pub fn take_in(path: &Path) -> Result<Taken, String> {
    let taken = rename_by_content(path);
    if taken.is_err() {
        let _ = fs::remove_file(path);
    }
    taken.map_err(|e| format!("The settings could not be saved: {e}"))
}

fn rename_by_content(path: &Path) -> io::Result<Taken> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > LARGEST_STATE {
        return Err(io::Error::other("they are too large"));
    }
    if size == 0 {
        drop(file);
        fs::remove_file(path)?;
        return Ok(Taken {
            sha: None,
            new: false,
        });
    }
    let mut sum = Sha256::new();
    let mut part = vec![0; 1 << 16];
    loop {
        match file.read(&mut part)? {
            0 => break,
            n => sum.update(&part[..n]),
        }
    }
    drop(file);
    let sha: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let lasting = path.with_file_name(&sha);
    let new = !fs::metadata(&lasting).is_ok_and(|meta| meta.is_file() && meta.len() == size);
    if new {
        fs::rename(path, &lasting)?;
        sync_folder(&lasting)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(Taken {
        sha: Some(sha),
        new,
    })
}

/// `None` when there is no such file, `InvalidData` when it is too large.
fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

fn read_json<T: DeserializeOwned>(path: &Path, limit: u64) -> Option<T> {
    serde_json::from_slice(&read(path, limit).ok()??).ok()
}

/// Whole or not at all: the old file stays until the new one is complete.
fn write(path: &Path, value: &impl Serialize, lasting: bool) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    let written = File::create(&new).and_then(|mut file| {
        file.write_all(&bytes)?;
        if lasting {
            file.sync_all()?;
        }
        Ok(())
    });
    if let Err(e) = written.and_then(|()| fs::rename(&new, path)) {
        let _ = fs::remove_file(&new);
        return Err(e);
    }
    if lasting {
        sync_folder(path)?;
    }
    Ok(())
}

fn sync_folder(file: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(folder) = file.parent() {
        File::open(folder)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}
