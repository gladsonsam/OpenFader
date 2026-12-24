//! Durable bridge from native ingress observations to the capture sample clock.
use crate::{recorder::Recorder, take_folders::TakeFolders};
use openfader_audio::annotations::{
    self, Annotation, AnnotationChange, AnnotationEdit, AnnotationKind, Journal, RecordingClock,
};
use openfader_engine::{Engine, SceneLoad};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn checked_dir(root: &Path, id: &str) -> io::Result<PathBuf> {
    if id.is_empty()
        || id.len() > 255
        || id == "."
        || id == ".."
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(invalid("Invalid take ID"));
    }
    let dir = TakeFolders::read(root).of(id).join(id);
    if std::fs::symlink_metadata(&dir)?.file_type().is_symlink() {
        return Err(invalid("Take directory must not be a symlink"));
    }
    Ok(dir)
}
fn sync_dir(_dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(_dir)?.sync_all()?;
    Ok(())
}
fn digest(value: &Value) -> io::Result<String> {
    Ok(Sha256::digest(serde_json::to_vec(value)?)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
fn reject_link(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            Err(invalid("Annotation paths must not be symlinks"))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn channel_indices(value: &Value, name: &str, allow_empty: bool) -> io::Result<Vec<usize>> {
    let channels = value
        .as_array()
        .ok_or_else(|| {
            invalid(format!(
                "{name} must be an explicit zero-based channel array"
            ))
        })?
        .iter()
        .map(|v| {
            v.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| invalid(format!("{name} must contain zero-based integers")))
        })
        .collect::<io::Result<Vec<_>>>()?;
    if (!allow_empty && channels.is_empty())
        || channels.iter().copied().collect::<BTreeSet<_>>().len() != channels.len()
    {
        return Err(invalid(format!(
            "{name} must have unique channel indices{}",
            if allow_empty {
                ""
            } else {
                " and cannot be empty"
            }
        )));
    }
    Ok(channels)
}
fn analysis_threshold(value: &Value) -> io::Result<f64> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && *n <= 0.0)
        .ok_or_else(|| invalid("An explicit finite threshold_dbfs at or below 0 is required"))
}
struct ExportSelection {
    tracks: Option<Vec<usize>>,
    mix: Vec<usize>,
    threshold: Option<f64>,
}
fn export_selection(args: &Value) -> io::Result<ExportSelection> {
    let tracks = args
        .get("channels")
        .map(|v| channel_indices(v, "channels", false))
        .transpose()?;
    let mix = args
        .get("mix_channels")
        .map(|v| channel_indices(v, "mix_channels", false))
        .transpose()?;
    if let Some(tracks) = tracks {
        if args.get("active_threshold_dbfs").is_some() {
            return Err(invalid("Use channels for explicit selection or active_threshold_dbfs for sampled selection"));
        }
        return Ok(ExportSelection {
            mix: mix.unwrap_or_else(|| tracks.clone()),
            tracks: Some(tracks),
            threshold: None,
        });
    }
    let threshold = analysis_threshold(&args["active_threshold_dbfs"])?;
    let mix =
        mix.ok_or_else(|| invalid("Sampled channel selection requires explicit mix_channels"))?;
    Ok(ExportSelection {
        tracks: None,
        mix,
        threshold: Some(threshold),
    })
}
fn sample_options(
    sample_rate: u32,
    threshold_dbfs: f64,
    always_include: Vec<usize>,
) -> io::Result<openfader_audio::transfer::ActiveChannelAnalysisOptions> {
    if sample_rate == 0 {
        return Err(invalid("Take sample rate is unavailable"));
    }
    Ok(openfader_audio::transfer::ActiveChannelAnalysisOptions {
        threshold_dbfs,
        window_frames: u64::from(sample_rate),
        stride_frames: u64::from(sample_rate) * 20,
        always_include,
    })
}

/// How long a finished take still takes an event that comes in late. A scene is
/// told only after its fade, which can take a minute.
const LATE: Duration = Duration::from_secs(120);
/// How long an event that fits no take is held, as a take that just starts is
/// not known yet.
const UNPLACED: Duration = Duration::from_secs(5);
/// Later repeats of a marker request are found in the take itself.
const MANUAL_KEPT: usize = 128;
const GAPS_PER_TAKE: usize = 32;
/// The service journal is written anew without settled rows above this size.
const JOURNAL_LIMIT: u64 = 64 * 1024;
const JOURNAL: &str = "annotations-service.jsonl";

/// How often the markers of each take have changed. It has a lock of its own, so
/// that reading it waits for no disk.
#[derive(Clone, Default)]
struct Marks {
    known: Arc<Mutex<BTreeMap<String, u64>>>,
    /// What a take counts for lines that could not be read, and a name for the
    /// last time that this happened. Under no name for the service journal.
    lost: Arc<Mutex<BTreeMap<String, (u64, String)>>>,
}
impl Marks {
    /// Let markers be added again to a take whose journal has damaged lines.
    fn mend(&self, take: &str, dir: &Path) -> io::Result<()> {
        if !Journal::read(dir)?.damaged {
            return Ok(());
        }
        let lines = annotations::set_damage_aside(dir)? as u64;
        let mut lost = self.lost.lock().unwrap();
        let row = lost.entry(take.into()).or_default();
        *row = (row.0 + 2 * lines + 1, unique()?);
        Ok(())
    }
    /// The names of the damage that somebody who looks at this take should hear
    /// of. The app says each once.
    fn damage(&self, take: &str) -> Vec<String> {
        let lost = self.lost.lock().unwrap();
        let rows = ["", take].into_iter().filter_map(|key| lost.get(key));
        rows.map(|(_, name)| name.clone()).collect()
    }
    /// The revision never falls.
    fn raise(&self, take: &str, revision: u64) -> u64 {
        let lost = self.lost.lock().unwrap().get(take).map_or(0, |row| row.0);
        let revision = revision + lost;
        if revision == 0 {
            return 0;
        }
        let mut marks = self.known.lock().unwrap();
        let known = marks.entry(take.into()).or_default();
        *known = revision.max(*known);
        *known
    }
}

/// The markers of a take before their edits, with those that still wait.
fn all_markers(journal: &Journal, waiting: Vec<Annotation>) -> (Vec<Annotation>, u64) {
    let mut markers = journal.annotations.clone();
    for marker in waiting {
        if !markers
            .iter()
            .any(|known| known.event_id == marker.event_id)
        {
            markers.push(marker);
        }
    }
    // Two for each edit, as one that drops a waiting marker also takes one off.
    let revision = markers.len() as u64 + 2 * journal.edits.len() as u64;
    (markers, revision)
}

struct Store {
    root: PathBuf,
    _owner: Option<File>,
    cursor: Option<Value>,
    source_status: Value,
    batch_key: Value,
    pending: BTreeMap<String, Value>,
    /// The pending events that the service journal holds. The others are only
    /// in memory, so that nothing is written while nothing is recorded.
    stored: BTreeSet<String>,
    completed: BTreeSet<String>,
    dispositions: BTreeMap<String, Value>,
    manual: BTreeMap<String, Value>,
    manual_order: VecDeque<String>,
    takes: BTreeSet<String>,
    closed_takes: BTreeSet<String>,
    closed_at: BTreeMap<String, Instant>,
    native_takes: BTreeSet<String>,
    take_sources: BTreeMap<String, BTreeSet<String>>,
    gaps: BTreeMap<String, Vec<Value>>,
    /// Takes with a gap that their folder does not hold yet.
    unwritten_gaps: BTreeSet<String>,
    scene_source: String,
    scene_sequence: u64,
    size: u64,
    /// Its size after the last rewrite.
    compacted: u64,
    marks: Marks,
    last_error: Option<String>,
    fatal: Option<String>,
}
/// A child process that is just starting holds a copy of the previous owner's
/// lock until it runs, so a restart must allow for a short overlap.
fn lock_soon(file: &File) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result.map_err(io::Error::other),
        }
    }
}
fn text<'a>(row: &'a Value, key: &str) -> io::Result<&'a str> {
    row[key]
        .as_str()
        .ok_or_else(|| invalid(format!("Annotation journal row without {key}")))
}
fn journal_row(line: &[u8]) -> io::Result<Value> {
    let mut row: Value = serde_json::from_slice(line)?;
    if row["checksum"].as_str() != Some(digest(&row["record"])?.as_str()) {
        return Err(invalid("Annotation source journal checksum mismatch"));
    }
    Ok(row["record"].take())
}
fn journal_line(record: &Value) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(&json!({"checksum":digest(record)?,"record":record}))?;
    line.push(b'\n');
    Ok(line)
}
/// Where an event of the mixer or of a scene goes in a take.
fn source_annotation(
    event_id: &str,
    event: &Value,
    clock: &RecordingClock,
    frame: u64,
) -> io::Result<Annotation> {
    // Something else than a snapshot, such as a cue, has no snapshot slot.
    let item = event["item"].as_str();
    let name = event["name"].as_str().map(str::to_owned);
    let mut observed = json!({"unix_ns":event["observed_at"]["unix_ns"],"name_unavailable_reason":event["name_unavailable_reason"]});
    if let Some(item) = item {
        observed[item] = event["slot"].clone();
    }
    Ok(Annotation {
        event_id: event_id.into(),
        take_id: clock.take_id.clone(),
        frame,
        label: name
            .or_else(|| item.map(|item| item[..1].to_uppercase() + &item[1..]))
            .unwrap_or_default(),
        snapshot_slot: event["slot"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|_| item.is_none()),
        source: event["cursor"]["source_id"]
            .as_str()
            .unwrap_or("unknown native source")
            .into(),
        observed_source_timestamp: observed.to_string(),
        observed_source_monotonic_ns: event["observed_at"]["monotonic_ns"].as_u64(),
        clock_authority: format!(
            "{}; {}",
            event["observed_at"]["clock_authority"]
                .as_str()
                .unwrap_or("source clock unavailable"),
            clock.clock_authority
        ),
        kind: if event["scene"] == true {
            AnnotationKind::Scene
        } else {
            AnnotationKind::SnapshotChange
        },
    })
}
/// One tracked take as it is on the disk.
struct Tracked {
    id: String,
    dir: PathBuf,
    manifest: openfader_audio::TakeManifest,
    clock: RecordingClock,
}

impl Store {
    fn empty(root: PathBuf) -> Self {
        Self {
            root,
            _owner: None,
            cursor: None,
            source_status: Value::Null,
            batch_key: Value::Null,
            pending: BTreeMap::new(),
            stored: BTreeSet::new(),
            completed: BTreeSet::new(),
            dispositions: BTreeMap::new(),
            manual: BTreeMap::new(),
            manual_order: VecDeque::new(),
            takes: BTreeSet::new(),
            closed_takes: BTreeSet::new(),
            closed_at: BTreeMap::new(),
            native_takes: BTreeSet::new(),
            take_sources: BTreeMap::new(),
            gaps: BTreeMap::new(),
            unwritten_gaps: BTreeSet::new(),
            scene_source: String::new(),
            scene_sequence: 0,
            size: 0,
            compacted: 0,
            marks: Marks::default(),
            last_error: None,
            fatal: None,
        }
    }
    fn open(root: PathBuf) -> Self {
        let mut store = Self::empty(root);
        if let Err(e) = store.load() {
            store.fatal = Some(e.to_string());
            store.last_error = store.fatal.clone();
        }
        store
    }
    fn load(&mut self) -> io::Result<()> {
        // Another run of the host counts its scenes from the start again.
        self.scene_source = format!("openfader-scenes:{}", unique()?);
        std::fs::create_dir_all(&self.root)?;
        reject_link(&self.root)?;
        let lock = self.root.join("annotations-service.lock");
        reject_link(&lock)?;
        let owner = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)?;
        lock_soon(&owner)?;
        self._owner = Some(owner);
        let path = self.root.join(JOURNAL);
        reject_link(&path)?;
        let mut bytes = Vec::new();
        match File::open(&path) {
            Ok(mut f) => {
                f.read_to_end(&mut bytes)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        let valid = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut readable = Vec::with_capacity(valid);
        let mut damaged = false;
        for line in bytes[..valid]
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
        {
            if let Err(e) = journal_row(line).and_then(|record| self.apply(&record)) {
                eprintln!("openfader-serve: a line about markers could not be read: {e}");
                damaged = true;
                continue;
            }
            readable.extend_from_slice(line);
            readable.push(b'\n');
        }
        let mut valid = valid;
        if damaged {
            // New markers of a recording matter more than one old line. The
            // whole file is kept, and the other lines go on in a new one.
            let name = unique()?;
            let aside = format!("annotations-service.damaged-{name}.jsonl");
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.root.join(aside))?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            self.replace_journal(&readable)?;
            sync_dir(&self.root)?;
            valid = readable.len();
            let mut lost = self.marks.lost.lock().unwrap();
            lost.insert(String::new(), (0, name));
        } else if valid < bytes.len() {
            // Preserve all torn bytes durably before trimming the uncommitted tail.
            let backup = self
                .root
                .join(format!("annotations-service.torn-{}.bin", unique()?));
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup)?;
            f.write_all(&bytes[valid..])?;
            f.sync_all()?;
            sync_dir(&self.root)?;
            let f = OpenOptions::new().write(true).open(&path)?;
            f.set_len(valid as u64)?;
            f.sync_all()?;
            sync_dir(&self.root)?;
        }
        self.size = valid as u64;
        self.stored = self.pending.keys().cloned().collect();
        self.unwritten_gaps = self.gaps.keys().cloned().collect();
        self.write_gaps();
        // What an earlier run finished gets no more events.
        for id in self.closed_takes.clone() {
            if self.waits_for(&id) {
                self.closed_at.insert(id, Instant::now());
            } else {
                self.forget_take(&id);
            }
        }
        self.compact_if_large();
        Ok(())
    }
    fn append(&mut self, record: Value) -> io::Result<()> {
        if let Some(e) = &self.fatal {
            return Err(invalid(e.clone()));
        }
        let path = self.root.join(JOURNAL);
        reject_link(&path)?;
        let line = journal_line(&record)?;
        let result = (|| {
            let mut f = OpenOptions::new().append(true).create(true).open(&path)?;
            f.write_all(&line)?;
            f.sync_all()?;
            sync_dir(&self.root)
        })();
        if let Err(e) = result {
            // Take the half row off again, so that a full disk does not end this
            // for good.
            let repaired = match OpenOptions::new().write(true).open(&path) {
                Ok(f) => f.set_len(self.size).and_then(|()| f.sync_all()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
            if repaired.is_err() {
                self.fatal = Some(format!(
                    "Source journal write failed; restart required for safe tail recovery: {e}"
                ));
            }
            return Err(e);
        }
        self.size += line.len() as u64;
        self.apply(&record)
    }
    fn apply(&mut self, row: &Value) -> io::Result<()> {
        match row["op"].as_str() {
            Some("batch") => {
                self.take_batch(&row["batch"], &row["key"])?;
                for event in row["batch"]["events"].as_array().into_iter().flatten() {
                    let id = native_id(event)?;
                    if self.pending.contains_key(&id) {
                        self.stored.insert(id);
                    }
                }
            }
            Some("manual") => {
                let id = text(row, "event_id")?.to_owned();
                if self.manual.insert(id.clone(), row.clone()).is_none() {
                    self.manual_order.push_back(id.clone());
                }
                if !self.completed.contains(&id) {
                    self.stored.insert(id.clone());
                    self.pending
                        .insert(id, json!({"annotation":row["annotation"]}));
                }
            }
            Some("bind") => {
                let id = text(row, "event_id")?;
                if !self.completed.contains(id) && row.get("native").is_some() {
                    self.pending
                        .entry(id.into())
                        .or_insert_with(|| json!({"native":row["native"]}));
                }
                if let Some(raw) = self.pending.get_mut(id) {
                    for key in [
                        "take_id",
                        "recorded_frames_at_admission",
                        "capture_failed",
                        "marker",
                    ] {
                        raw[key] = row[key].clone();
                    }
                    self.stored.insert(id.into());
                }
            }
            Some("done") => {
                let id = text(row, "event_id")?.to_owned();
                self.pending.remove(&id);
                self.stored.remove(&id);
                if row.get("disposition").is_some() {
                    self.dispositions.insert(id.clone(), row.clone());
                }
                self.completed.insert(id);
            }
            Some("take") => {
                self.takes.insert(text(row, "take_id")?.into());
            }
            Some("closed_take") => {
                let id = text(row, "take_id")?;
                self.closed_takes.insert(id.into());
                self.closed_at.insert(id.into(), Instant::now());
            }
            Some(op @ ("native_take" | "source")) => {
                let id = text(row, "take_id")?;
                if let Some(source) = row["source_id"].as_str() {
                    self.take_sources
                        .entry(id.into())
                        .or_default()
                        .insert(source.into());
                }
                if op == "native_take" {
                    self.native_takes.insert(id.into());
                }
            }
            Some("gap") => {
                self.gaps
                    .entry(text(row, "take_id")?.into())
                    .or_default()
                    .push(row["gap"].clone());
            }
            _ => return Err(invalid("Unknown annotation journal record")),
        }
        Ok(())
    }
    fn take_batch(&mut self, batch: &Value, key: &Value) -> io::Result<()> {
        let known = self.cursor.take();
        for event in batch["events"].as_array().into_iter().flatten() {
            let id = native_id(event)?;
            let read = known.as_ref().is_some_and(|known| {
                known["source_id"] == event["cursor"]["source_id"]
                    && event["cursor"]["sequence"].as_u64() <= known["sequence"].as_u64()
            });
            if !read && !self.completed.contains(&id) {
                self.pending.entry(id).or_insert(json!({"native":event}));
            }
        }
        self.cursor = batch
            .get("cursor")
            .filter(|v| !v.is_null())
            .cloned()
            .or(known);
        self.source_status = batch.clone();
        self.batch_key = key.clone();
        Ok(())
    }
    /// Whether an event of this take still waits for its audio.
    fn waits_for(&self, take: &str) -> bool {
        self.pending.values().any(|raw| {
            raw["take_id"].as_str() == Some(take)
                || raw["annotation"]["take_id"].as_str() == Some(take)
        })
    }
    /// The markers of a take that wait for their audio to be written.
    fn waiting(&self, take: &str) -> Vec<Annotation> {
        self.pending
            .values()
            .filter_map(|raw| {
                let marker = raw.get("annotation").or_else(|| raw.get("marker"))?;
                (marker["take_id"].as_str() == Some(take))
                    .then(|| serde_json::from_value(marker.clone()).ok())?
            })
            .collect()
    }
    /// Count the markers of this take again after a change.
    fn mark(&self, take: &str) -> u64 {
        let journal = checked_dir(&self.root, take).and_then(|dir| Journal::read(&dir));
        let revision = journal.map_or(0, |journal| all_markers(&journal, self.waiting(take)).1);
        self.marks.raise(take, revision)
    }
    /// Whether no folder that can be looked into holds the take.
    fn gone(&self, id: &str) -> bool {
        !TakeFolders::read(&self.root).of(id).join(id).exists()
    }
    fn forget_take(&mut self, id: &str) {
        self.takes.remove(id);
        self.closed_takes.remove(id);
        self.closed_at.remove(id);
        self.native_takes.remove(id);
        self.take_sources.remove(id);
        self.gaps.remove(id);
        self.unwritten_gaps.remove(id);
        let lost: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, raw)| {
                raw["take_id"].as_str() == Some(id)
                    || raw["annotation"]["take_id"].as_str() == Some(id)
            })
            .map(|(event, _)| event.clone())
            .collect();
        for event in lost {
            let _ = self.finish(&event, json!({"disposition":"take_unavailable"}));
        }
    }
    /// Settle an event. Only one that the journal holds needs a row there.
    fn finish(&mut self, event_id: &str, mut row: Value) -> io::Result<()> {
        if self.stored.contains(event_id) {
            row["op"] = json!("done");
            row["event_id"] = json!(event_id);
            return self.append(row);
        }
        self.pending.remove(event_id);
        Ok(())
    }
    /// Settle a marker that was already shown but lies outside the audio.
    fn drop_marker(&mut self, take: &str, event_id: &str, row: Value) -> io::Result<()> {
        annotations::append_edit(
            &checked_dir(&self.root, take)?,
            AnnotationEdit {
                request_id: outside_audio(event_id),
                event_id: event_id.into(),
                change: AnnotationChange::Delete,
            },
        )?;
        self.finish(event_id, row)?;
        self.mark(take);
        Ok(())
    }
    fn remember_take(&mut self, id: &str) -> io::Result<()> {
        checked_dir(&self.root, id)?;
        if !self.takes.contains(id) {
            self.append(json!({"op":"take","take_id":id}))?;
        }
        Ok(())
    }
    fn gap(&mut self, id: &str, gap: Value) -> io::Result<()> {
        let known = self.gaps.get(id);
        if !known.is_some_and(|rows| rows.len() >= GAPS_PER_TAKE || rows.contains(&gap)) {
            self.append(json!({"op":"gap","take_id":id,"gap":gap}))?;
            self.unwritten_gaps.insert(id.into());
        }
        Ok(())
    }
    fn write_gaps(&mut self) {
        for id in self.unwritten_gaps.clone() {
            match self.write_gaps_of(&id) {
                Ok(()) => {
                    self.unwritten_gaps.remove(&id);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    self.unwritten_gaps.remove(&id);
                }
                Err(e) => self.last_error = Some(e.to_string()),
            }
        }
    }
    fn write_gaps_of(&self, id: &str) -> io::Result<()> {
        let dir = checked_dir(&self.root, id)?;
        let path = dir.join("annotations-source-gaps.jsonl");
        reject_link(&path)?;
        // Never remove damaged bytes. A nonempty sidecar blocks complete exports.
        let existing = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e),
        };
        let mut missing = Vec::new();
        for gap in self.gaps.get(id).into_iter().flatten() {
            let mut line = serde_json::to_vec(gap)?;
            line.push(b'\n');
            if !existing.windows(line.len()).any(|part| part == line) {
                missing.extend(line);
            }
        }
        if !missing.is_empty() {
            let mut f = OpenOptions::new().append(true).create(true).open(&path)?;
            if !existing.is_empty() && !existing.ends_with(b"\n") {
                f.write_all(b"\n")?;
            }
            f.write_all(&missing)?;
            f.sync_all()?;
            sync_dir(&dir)?;
        }
        Ok(())
    }
    fn batch(&mut self, batch: Value) -> io::Result<()> {
        let key = json!({"cursor":batch["cursor"],"status":batch["status"],"reason":batch["unavailable_reason"],"gaps":batch["gaps"],"baseline_slot":batch["baseline_slot"],"baseline_observed_at":batch["baseline_observed_at"],"source_started_at":batch["source_started_at"]});
        if key == self.batch_key {
            return Ok(());
        }
        let events = batch["events"].as_array().is_some_and(|e| !e.is_empty());
        // For a take that is over, the memory is enough.
        let open = self.takes.iter().any(|id| !self.closed_takes.contains(id));
        if events && open {
            let kept = self.append(json!({"op":"batch","batch":batch,"key":key}));
            if let Err(e) = kept {
                // The event can still reach the take while this process runs.
                self.last_error = Some(e.to_string());
                return self.take_batch(&batch, &key);
            }
            return Ok(());
        }
        self.take_batch(&batch, &key)
    }
    fn scenes(&mut self, loads: Vec<SceneLoad>) -> io::Result<()> {
        for load in loads {
            self.scene_sequence = load.sequence;
            let event = json!({
                "cursor":{"source_id":self.scene_source,"sequence":load.sequence},
                "scene":true,
                "name":load.name,
                "observed_at":load.started_at,
            });
            self.pending
                .insert(native_id(&event)?, json!({"native":event}));
        }
        Ok(())
    }
    /// Write down which sources this active take can have events from.
    fn note_sources(&mut self, id: &str) -> io::Result<()> {
        let native = self.source_status["cursor"]["source_id"]
            .as_str()
            .filter(|_| self.source_status["status"] == "available")
            .map(|source| ("native_take", source.to_owned()));
        let scenes = Some(("source", self.scene_source.clone()));
        for (op, source) in native.into_iter().chain(scenes) {
            let sources = self.take_sources.get(id);
            if !sources.is_some_and(|sources| sources.contains(&source)) {
                self.append(json!({"op":op,"take_id":id,"source_id":source}))?;
            }
        }
        Ok(())
    }
    /// Note what the source of this take cannot say.
    fn note_source_gaps(&mut self, id: &str, active: bool) -> io::Result<()> {
        if self.source_status["status"] == "available" {
            if active || self.native_takes.contains(id) {
                let gaps = self.source_status["gaps"].as_array().cloned();
                for gap in gaps.unwrap_or_default() {
                    self.gap(id, gap)?;
                }
            }
        } else if self.native_takes.contains(id) {
            self.gap(id,json!({"reason":self.source_status["unavailable_reason"],"kind":"source_unavailable","cursor":self.cursor}))?;
        }
        Ok(())
    }
    /// Read a take. `None` when its audio has no clock yet or it is gone.
    fn tracked(&self, id: &str, live: Option<&RecordingClock>) -> io::Result<Option<Tracked>> {
        let dir = checked_dir(&self.root, id)?;
        let manifest = openfader_audio::read_manifest(&dir)?;
        let mut clock = match annotations::read_recording_clock(&dir) {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if let Some(live) = live {
            if live.take_id == clock.take_id
                && live.sample0_monotonic_ns == clock.sample0_monotonic_ns
            {
                clock.committed_frames = live.committed_frames;
                clock.recorded_frames = live.recorded_frames;
                clock.failed |= live.failed;
            }
        }
        Ok(Some(Tracked {
            id: id.into(),
            dir,
            manifest,
            clock,
        }))
    }
    fn note_clock_gaps(&mut self, take: &Tracked, active: bool) -> io::Result<()> {
        let (id, clock) = (&take.id, &take.clock);
        if clock.failed {
            self.gap(id,json!({"reason":"Capture integrity is uncertain or failed; independent audio evidence prevents complete segmentation","kind":"capture_integrity"}))?;
        }
        if !active {
            return Ok(());
        }
        if self.source_status["status"] == "available" {
            // A mixer that says it has no current snapshot is a known start too.
            let baseline = self.source_status["baseline_observed_at"]["monotonic_ns"].as_u64();
            if !baseline
                .zip(clock.sample0_monotonic_ns)
                .is_some_and(|(baseline, origin)| baseline <= origin)
            {
                self.gap(id,json!({"kind":"initial_baseline_unknown","reason":"Native snapshot baseline was not verified before capture began; an initial later report is not a historical change","source_id":self.source_status["cursor"]["source_id"]}))?;
            }
        }
        if let (Some(origin), Some(source_start)) = (
            clock.sample0_monotonic_ns,
            self.source_status["source_started_at"]["monotonic_ns"].as_u64(),
        ) {
            if source_start > origin {
                self.gap(id,json!({"reason":"Native source connected after capture began; earlier snapshot observations unavailable","source_id":self.source_status["cursor"]["source_id"]}))?;
            }
        }
        Ok(())
    }
    /// Bring every event to the take it belongs to. Trouble with one take or
    /// event does not keep the others from it. The first error is returned.
    fn reconcile(&mut self, recorder: &Value, target: Option<&str>) -> io::Result<()> {
        let mut trouble = Ok(());
        let mut note = |result: io::Result<()>| {
            if trouble.is_ok() {
                trouble = result;
            }
        };
        let live = recorder["transport"] == "recording";
        let active = recorder["selected_take_id"].as_str().filter(|_| live);
        let live_clock = active.and_then(|_| {
            serde_json::from_value::<RecordingClock>(recorder["recording_clock"].clone()).ok()
        });
        for id in active.into_iter().chain(target) {
            note(self.remember_take(id));
        }
        if let Some(id) = active {
            note(self.note_sources(id));
        }
        if let Some(id) = active.or(target.filter(|id| !self.closed_takes.contains(*id))) {
            note(self.note_source_gaps(id, active == Some(id)));
        }
        let mut takes = Vec::new();
        let mut awaiting_clock = false;
        for id in self.takes.clone() {
            let id = id.as_str();
            // A finished take is only read again for an event that may be its own.
            if self.closed_takes.contains(id) && target != Some(id) && self.pending.is_empty() {
                continue;
            }
            match self.tracked(id, live_clock.as_ref().filter(|_| active == Some(id))) {
                Ok(Some(take)) => takes.push(take),
                Ok(None) => awaiting_clock |= active == Some(id),
                // It comes back with its disk, and what waits is kept for it.
                Err(_) if self.gone(id) => {
                    if TakeFolders::read(&self.root).complete() {
                        self.forget_take(id);
                    }
                }
                Err(e) => note(Err(e)),
            }
        }
        for take in &takes {
            note(self.note_clock_gaps(take, active == Some(take.id.as_str())));
        }
        for (event_id, raw) in self.pending.clone() {
            note(match raw.get("annotation") {
                Some(value) => self.place_manual(&event_id, value, &takes, active),
                None => self.place_event(&event_id, &raw, &takes, active, target, awaiting_clock),
            });
        }
        self.write_gaps();
        if let Some(id) = target.filter(|id| !self.closed_takes.contains(*id)) {
            if takes.iter().any(|t| t.id == id && t.manifest.complete) {
                note(self.append(json!({"op":"closed_take","take_id":id})));
            }
        }
        self.last_error = trouble.as_ref().err().map(ToString::to_string);
        trouble
    }
    fn place_manual(
        &mut self,
        event_id: &str,
        value: &Value,
        takes: &[Tracked],
        active: Option<&str>,
    ) -> io::Result<()> {
        let annotation: Annotation = serde_json::from_value(value.clone())?;
        let Some(take) = takes.iter().find(|take| take.id == annotation.take_id) else {
            return Ok(());
        };
        let is_live = active == Some(take.id.as_str());
        if annotation.frame >= take.clock.committed_frames {
            if take.manifest.complete {
                return self.drop_marker(&take.id, event_id, json!({"disposition":"rejected_out_of_range","reason":"Manual marker action admitted while recording but observation lies outside finalized audio; original admission preserved","candidate_frame":annotation.frame,"finalized_frames":take.manifest.frames}));
            }
            return Ok(());
        }
        if !take.manifest.complete && !is_live {
            return Ok(());
        }
        let frames = take.clock.committed_frames;
        self.marks.mend(&take.id, &take.dir)?;
        annotations::append_annotation(&take.dir, annotation, frames, &[], is_live)?;
        self.finish(event_id, json!({}))?;
        self.mark(&take.id);
        Ok(())
    }
    fn place_event(
        &mut self,
        event_id: &str,
        raw: &Value,
        takes: &[Tracked],
        active: Option<&str>,
        target: Option<&str>,
        awaiting_clock: bool,
    ) -> io::Result<()> {
        let event = &raw["native"];
        let Some(ns) = event["observed_at"]["monotonic_ns"].as_u64() else {
            if let Some(id) = active.or(target) {
                self.gap(id,json!({"reason":"Native observation has no shared monotonic clock; cannot align","event_id":event_id}))?;
            }
            return self.finish(event_id, json!({"disposition":"unalignable"}));
        };
        let bound = raw["take_id"].as_str();
        let mut deferred =
            awaiting_clock || bound.is_some_and(|bound| !takes.iter().any(|take| take.id == bound));
        let mut placed = false;
        for Tracked {
            id,
            dir,
            manifest,
            clock,
        } in takes
        {
            let known_source = || {
                let sources = self.take_sources.get(id);
                let source = event["cursor"]["source_id"].as_str();
                sources.is_some_and(|sources| source.is_some_and(|s| sources.contains(s)))
            };
            if !bound.map_or_else(known_source, |bound| bound == id) {
                continue;
            }
            let Ok(frame) = clock.frame_at_monotonic_ns(ns) else {
                continue;
            };
            if manifest.complete && frame >= manifest.frames {
                if bound.is_none() {
                    continue;
                }
                let recorded = raw["recorded_frames_at_admission"].as_u64();
                if raw["capture_failed"] == true || recorded.is_some_and(|all| frame < all) {
                    self.gap(id,json!({"reason":"Native observation maps to callback frames missing from finalized audio; source event retained","event_id":event_id,"candidate_frame":frame,"finalized_frames":manifest.frames}))?;
                }
                return self.drop_marker(id, event_id, json!({"disposition":"out_of_audio_window","candidate_frame":frame,"finalized_frames":manifest.frames}));
            }
            let is_live = active == Some(id.as_str());
            if !manifest.complete && !is_live {
                deferred |= frame < clock.recorded_frames;
                continue;
            }
            let annotation = source_annotation(event_id, event, clock, frame)?;
            if frame >= clock.committed_frames {
                if bound.is_none() && is_live {
                    self.append(json!({"op":"bind","event_id":event_id,"take_id":id,"native":event,"marker":annotation,"recorded_frames_at_admission":clock.recorded_frames,"capture_failed":clock.failed}))?;
                    self.mark(id);
                    return Ok(());
                }
                deferred = true;
                continue;
            }
            if clock.failed {
                self.gap(id,json!({"reason":"Capture clock reports failed recording; alignment completeness unavailable","event_id":event_id}))?;
            }
            let frames = clock.committed_frames;
            self.marks.mend(id, dir)?;
            annotations::append_annotation(dir, annotation, frames, &[], !manifest.complete)?;
            self.mark(id);
            placed = true;
        }
        if bound.is_none() && !placed {
            let age = annotations::host_monotonic_ns()
                .and_then(|now| now.checked_sub(ns))
                .map_or(Duration::MAX, Duration::from_nanos);
            deferred = (deferred && age < LATE) || (target.is_none() && age < UNPLACED);
        }
        if deferred {
            return Ok(());
        }
        let disposition = if placed {
            "committed"
        } else {
            "outside_tracked_audio_window"
        };
        self.finish(event_id, json!({"disposition":disposition}))
    }
    /// Finished takes that nobody asked about yet, and housekeeping. Only while
    /// nothing is recorded.
    fn settle(&mut self, recorder: &Value) -> io::Result<()> {
        let mut trouble = Ok(());
        for id in self.takes.clone() {
            let complete = !self.closed_takes.contains(&id)
                && checked_dir(&self.root, &id)
                    .and_then(|dir| openfader_audio::read_manifest(&dir))
                    .is_ok_and(|manifest| manifest.complete);
            if complete {
                trouble = trouble.and(self.reconcile(recorder, Some(&id)));
            }
        }
        let late = |at: &Instant| at.elapsed() > LATE;
        let old: Vec<_> = self
            .closed_at
            .iter()
            .filter(|(_, at)| late(at))
            .map(|(id, _)| id.clone())
            .collect();
        for id in old {
            self.forget_take(&id);
        }
        self.compact_if_large();
        trouble
    }
    fn compact_if_large(&mut self) {
        if self.fatal.is_none() && self.size > JOURNAL_LIMIT.max(2 * self.compacted) {
            if let Err(e) = self.compact() {
                self.last_error = Some(e.to_string());
            }
            // Also after trouble, so that this is not repeated all the time.
            self.compacted = self.size;
        }
    }
    fn replace_journal(&self, bytes: &[u8]) -> io::Result<()> {
        let staged = self.root.join("annotations-service.tmp");
        reject_link(&staged)?;
        let mut f = File::create(&staged)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        openfader_audio::replace_file(&staged, &self.root.join(JOURNAL))
    }
    /// Write the service journal anew with only what is still needed. The takes
    /// hold their markers themselves.
    fn compact(&mut self) -> io::Result<()> {
        let mut rows = Vec::new();
        let unbound: Vec<_> = self
            .pending
            .iter()
            .filter(|(id, raw)| {
                self.stored.contains(*id) && raw.get("native").is_some() && raw["take_id"].is_null()
            })
            .map(|(_, raw)| raw["native"].clone())
            .collect();
        if !unbound.is_empty() {
            rows.push(json!({"op":"batch","batch":{"events":unbound},"key":null}));
        }
        for id in &self.takes {
            rows.push(json!({"op":"take","take_id":id}));
            for source in self.take_sources.get(id).into_iter().flatten() {
                let native =
                    self.native_takes.contains(id) && !source.starts_with("openfader-scenes:");
                let op = if native { "native_take" } else { "source" };
                rows.push(json!({"op":op,"take_id":id,"source_id":source}));
            }
            for gap in self.gaps.get(id).into_iter().flatten() {
                rows.push(json!({"op":"gap","take_id":id,"gap":gap}));
            }
            if self.closed_takes.contains(id) {
                rows.push(json!({"op":"closed_take","take_id":id}));
            }
        }
        let old = self.manual_order.len().saturating_sub(MANUAL_KEPT);
        let mut kept = BTreeSet::new();
        for (place, id) in self.manual_order.iter().enumerate() {
            if place < old && !self.pending.contains_key(id) {
                continue;
            }
            kept.insert(id.clone());
            rows.push(self.manual[id].clone());
            if self.completed.contains(id) {
                let done = self.dispositions.get(id).cloned();
                rows.push(done.unwrap_or_else(|| json!({"op":"done","event_id":id})));
            }
        }
        for (id, raw) in &self.pending {
            if self.stored.contains(id) && !raw["take_id"].is_null() {
                let mut row = raw.clone();
                row["op"] = json!("bind");
                row["event_id"] = json!(id);
                rows.push(row);
            }
        }
        let mut bytes = Vec::new();
        for row in &rows {
            bytes.extend(journal_line(row)?);
        }
        self.replace_journal(&bytes)?;
        self.size = bytes.len() as u64;
        self.manual.retain(|id, _| kept.contains(id));
        self.manual_order.retain(|id| kept.contains(id));
        self.completed.retain(|id| kept.contains(id));
        self.dispositions.retain(|id, _| kept.contains(id));
        sync_dir(&self.root)
    }
    fn status(&self) -> Value {
        json!({"ready":self.fatal.is_none()&&self.last_error.is_none(),"native_source":self.source_status["status"],"native_unavailable_reason":self.source_status["unavailable_reason"],"cursor":self.cursor,"pending":self.pending.len(),"gaps":self.gaps,"last_error":self.last_error.as_ref().or(self.fatal.as_ref()),"journal":JOURNAL,"source_bindings":self.take_sources,"event_dispositions":self.dispositions})
    }
}
fn native_id(event: &Value) -> io::Result<String> {
    Ok(format!(
        "{}:{}",
        event["cursor"]["source_id"]
            .as_str()
            .ok_or_else(|| invalid("Native source ID missing"))?,
        event["cursor"]["sequence"]
            .as_u64()
            .ok_or_else(|| invalid("Native sequence missing"))?
    ))
}
fn unique() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The folder of a take that exists.
fn take_dir(root: &Path, take: &str) -> io::Result<PathBuf> {
    match checked_dir(root, take) {
        Ok(dir) if dir.join("manifest.json").is_file() => Ok(dir),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Err(invalid("This take was not found")),
    }
}
impl Inner {
    /// The answer to a live marker request that came before.
    fn known_manual(&self, id: &str, args: &Value) -> io::Result<Option<Value>> {
        let event_id = format!("manual:{id}");
        let store = self.store.lock().unwrap();
        let Some(old) = store.manual.get(&event_id) else {
            return Ok(None);
        };
        if old["args"] != *args {
            return Err(invalid("Request ID already used with different annotation"));
        }
        let disposition = store.dispositions.get(&event_id);
        let ok = disposition.is_none_or(|r| r["disposition"] != "rejected_out_of_range");
        let error = (!ok).then_some("The marker lies after the end of the recording");
        Ok(Some(
            json!({"ok":ok,"request_id":id,"error":error,"id":event_id,"event_id":event_id,"annotation":old["annotation"],"pending":store.pending.contains_key(&event_id),"duplicate":true,"disposition":disposition,"applied":store.completed.contains(&event_id)&&ok}),
        ))
    }
    fn mark_live(
        &self,
        id: &str,
        take: &str,
        args: &Value,
        annotation: Annotation,
    ) -> io::Result<Value> {
        let event_id = annotation.event_id.clone();
        let mut store = self.store.lock().unwrap();
        if !store.manual.contains_key(&event_id) {
            store.remember_take(take)?;
            store.append(
                json!({"op":"manual","event_id":event_id,"args":args,"annotation":annotation}),
            )?;
        }
        let revision = store.mark(take);
        drop(store);
        let mut reply = self
            .known_manual(id, args)?
            .ok_or_else(|| invalid("The marker was not kept"))?;
        reply["duplicate"] = json!(false);
        reply["durable"] = json!(true);
        reply["take_id"] = json!(take);
        reply["revision"] = json!(revision);
        Ok(reply)
    }
    fn mark_finished(&self, id: &str, take: &str, mut annotation: Annotation) -> io::Result<Value> {
        let dir = take_dir(&self.root, take)?;
        let manifest = openfader_audio::read_manifest(&dir)?;
        if !manifest.complete {
            return Err(invalid("This take is not finished"));
        }
        if annotation.frame >= manifest.frames {
            return Err(invalid("The marker lies after the end of the take"));
        }
        self.marks.mend(take, &dir)?;
        annotation.take_id = annotations::take_identity(&dir)?;
        let event_id = annotation.event_id.clone();
        // It has the lock of the journal only for a moment.
        let deadline = Instant::now() + Duration::from_secs(2);
        let added = loop {
            match annotations::append_annotation(&dir, annotation.clone(), 0, &[], false) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                added => break added?,
            }
        };
        let revision = self.store.lock().unwrap().mark(take);
        Ok(
            json!({"ok":true,"request_id":id,"error":null,"take_id":take,"id":event_id,"event_id":event_id,"revision":revision,"annotation":added.annotation,"pending":false,"duplicate":added.duplicate,"durable":true}),
        )
    }
    /// The waiting markers first, so that one that is placed meanwhile is not
    /// missed.
    fn read_markers(&self, take: &str) -> io::Result<(PathBuf, Journal, Vec<Annotation>, u64)> {
        let dir = take_dir(&self.root, take)?;
        let waiting = self.store.lock().unwrap().waiting(take);
        if let Err(e) = self.marks.mend(take, &dir) {
            // Those that can be read are still of use.
            eprintln!("openfader-serve: damaged markers of a take stay in place: {e}");
        }
        let journal = Journal::read(&dir)?;
        let (markers, revision) = all_markers(&journal, waiting);
        Ok((dir, journal, markers, revision))
    }
    fn list_markers(&self, take: &str) -> io::Result<Value> {
        let (_, journal, markers, revision) = self.read_markers(take)?;
        let revision = self.marks.raise(take, revision);
        let mut markers = annotations::edited(markers, &journal.edits);
        markers.sort_by_key(|marker| marker.frame);
        let markers: Vec<_> = markers
            .into_iter()
            .map(|marker| {
                let kind = match marker.kind {
                    AnnotationKind::Manual => "manual",
                    AnnotationKind::SnapshotChange => "snapshot",
                    AnnotationKind::Scene => "scene",
                };
                json!({"id":marker.event_id,"frame":marker.frame,"label":marker.label,"kind":kind,"slot":marker.snapshot_slot})
            })
            .collect();
        Ok(
            json!({"ok":true,"error":null,"take_id":take,"revision":revision,"markers":markers,"damage":self.marks.damage(take)}),
        )
    }
    fn change_marker(
        &self,
        id: &str,
        take: &str,
        event_id: String,
        change: AnnotationChange,
    ) -> io::Result<Value> {
        let (dir, journal, markers, revision) = self.read_markers(take)?;
        if let AnnotationChange::Move(frame) = change {
            let manifest = openfader_audio::read_manifest(&dir)?;
            if !manifest.complete {
                return Err(invalid("This take is not finished"));
            }
            if frame >= manifest.frames {
                return Err(invalid("The marker lies after the end of the take"));
            }
        }
        let edit = AnnotationEdit {
            request_id: id.into(),
            event_id: event_id.clone(),
            change,
        };
        let again = journal.edits.iter().any(|old| old.request_id == id);
        let known = markers.iter().any(|marker| marker.event_id == event_id);
        let there = annotations::edited(markers, &journal.edits)
            .iter()
            .any(|marker| marker.event_id == event_id);
        // One that lies outside the audio was not deleted by anyone.
        let outside = outside_audio(&event_id);
        let back = edit.change == AnnotationChange::Restore
            && known
            && !there
            && !journal.edits.iter().any(|old| old.request_id == outside);
        let done = match edit.change {
            AnnotationChange::Delete => known && !there,
            AnnotationChange::Restore => there,
            _ => false,
        };
        if !again && !there && !done && !back {
            return Err(invalid("This marker was not found"));
        }
        let revision = if again || !done {
            annotations::append_edit(&dir, edit)?;
            self.store.lock().unwrap().mark(take)
        } else {
            self.marks.raise(take, revision)
        };
        Ok(
            json!({"ok":true,"request_id":id,"error":null,"take_id":take,"id":event_id,"revision":revision}),
        )
    }
}

/// The request that deletes a marker outside the audio.
fn outside_audio(event_id: &str) -> String {
    format!("outside-audio:{event_id}")
}

/// The active recording, with the take ID.
type Live = (String, RecordingClock);
/// `Some(None)` is a recorder that does not record.
fn live_take(state: &Value) -> Option<Option<Live>> {
    let transport = state["transport"].as_str()?;
    if transport != "recording" {
        return Some(None);
    }
    let take = state["selected_take_id"].as_str()?;
    let clock = serde_json::from_value(state["recording_clock"].clone()).ok()?;
    Some(Some((take.to_owned(), clock)))
}

struct Inner {
    engine: Arc<Engine>,
    recorder: Recorder,
    store: Mutex<Store>,
    root: PathBuf,
    marks: Marks,
    /// The recording that the last cycle saw.
    live: Mutex<Option<Live>>,
    /// What the recorder last said about its list of takes.
    takes: Mutex<Option<Value>>,
    cycle_gate: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
}
#[derive(Clone)]
pub struct AnnotationService {
    inner: Arc<Inner>,
}
impl AnnotationService {
    fn new(engine: Arc<Engine>, recorder: Recorder, store: Store) -> Self {
        Self {
            inner: Arc::new(Inner {
                engine,
                recorder,
                root: store.root.clone(),
                marks: store.marks.clone(),
                store: Mutex::new(store),
                live: Mutex::default(),
                takes: Mutex::default(),
                cycle_gate: tokio::sync::Mutex::new(()),
                wake: tokio::sync::Notify::new(),
            }),
        }
    }
    pub fn start(engine: Arc<Engine>, recorder: Recorder, root: PathBuf) -> Self {
        let service = Self::new(engine, recorder, Store::open(root));
        let weak = Arc::downgrade(&service.inner);
        tokio::spawn(async move {
            let mut counted = None;
            loop {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let service = Self { inner };
                let _ = service.cycle(None).await;
                service.count_again(&mut counted).await;
                let inner = service.inner;
                let busy = inner.live.lock().unwrap().is_some()
                    || !inner.store.lock().unwrap().pending.is_empty();
                let period = Duration::from_millis(if busy { 250 } else { 1000 });
                let mut mixer = inner.engine.subscribe_snapshot_history().await;
                let mut scenes = inner.engine.subscribe_scene_loads();
                let told = async {
                    match &mut mixer {
                        Some(news) => {
                            // A closed connection is looked at in the next cycle.
                            if news.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = tokio::time::sleep(period) => {}
                    () = told => {}
                    _ = scenes.changed() => {}
                    () = inner.wake.notified() => {}
                }
            }
        });
        service
    }
    /// What the recorder says. Null when it does not answer soon.
    async fn recorder_state(&self) -> Value {
        let state = self.inner.recorder.request(json!({"op":"state"}));
        let state = tokio::time::timeout(Duration::from_secs(2), state).await;
        state.unwrap_or(Value::Null)
    }
    async fn cycle(&self, target: Option<String>) -> io::Result<()> {
        let _cycle = self.inner.cycle_gate.lock().await;
        let (value, sequence) = {
            let store = self.inner.store.lock().unwrap();
            (store.cursor.clone(), store.scene_sequence)
        };
        let cursor = value.map(serde_json::from_value).transpose()?;
        let batch =
            serde_json::to_value(self.inner.engine.snapshot_history(cursor.as_ref()).await)?;
        let scenes = self.inner.engine.scene_loads_after(sequence);
        // Read after the events, so that it knows the take they belong to.
        let state = self.recorder_state().await;
        let live = live_take(&state);
        if let Some(live) = live {
            *self.inner.live.lock().unwrap() = live;
            *self.inner.takes.lock().unwrap() = Some(state["takes_revision"].clone());
        }
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || -> io::Result<()> {
            let mut store = inner.store.lock().unwrap();
            let read = store.batch(batch).and_then(|()| store.scenes(scenes));
            if state["transport"].is_null() {
                return Err(invalid("The recorder did not answer"));
            }
            let mut result = read.and(store.reconcile(&state, target.as_deref()));
            if target.is_none() && state["transport"] != "recording" {
                result = result.and(store.settle(&state));
            }
            if let Err(e) = &result {
                store.last_error = Some(e.to_string());
            }
            result
        })
        .await
        .map_err(io::Error::other)?
    }
    /// Count the markers of takes that came, changed or went without this
    /// service, such as a copy.
    async fn count_again(&self, counted: &mut Option<Value>) {
        let takes = self.inner.takes.lock().unwrap().clone();
        if takes == *counted {
            return;
        }
        *counted = takes;
        let inner = self.inner.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let folders = TakeFolders::read(&inner.root);
            let mut there = BTreeSet::new();
            let entries = folders.all().iter().filter_map(|f| std::fs::read_dir(f).ok());
            for entry in entries.flatten().flatten() {
                let Ok(id) = entry.file_name().into_string() else {
                    continue;
                };
                if !entry.path().join("manifest.json").is_file() {
                    continue;
                }
                let journal = checked_dir(&inner.root, &id).and_then(|dir| Journal::read(&dir));
                if let Ok(journal) = journal {
                    let waiting = inner.store.lock().unwrap().waiting(&id);
                    inner.marks.raise(&id, all_markers(&journal, waiting).1);
                }
                there.insert(id);
            }
            if !folders.complete() {
                return;
            }
            let mut marks = inner.marks.known.lock().unwrap();
            marks.retain(|id, _| there.contains(id) || folders.of(id).join(id).exists());
        })
        .await;
    }
    /// How often the markers of each take have changed, for takes that have or
    /// had any. This reads no file.
    pub fn markers(&self) -> Value {
        json!(*self.inner.marks.known.lock().unwrap())
    }
    /// A recording has started or ended. Nobody waits for what follows.
    pub fn wake(&self) {
        self.inner.wake.notify_one();
    }
    /// Bring what is known to the takes before the host ends, but do not hold it
    /// up. What is left stays in the service journal for the next start.
    pub async fn finish(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.cycle(None)).await;
    }
    pub async fn status(&self) -> Value {
        self.inner.store.lock().unwrap().status()
    }
    /// Place what waits for this take, before its sections are read.
    async fn flush(&self, take_id: &str) -> Value {
        let known = self.inner.store.lock().unwrap().takes.contains(take_id);
        // Nothing can wait for a take that is no longer followed.
        let result = if known {
            self.cycle(Some(take_id.into())).await
        } else {
            Ok(())
        };
        let store = self.inner.store.lock().unwrap();
        let pending = store
            .pending
            .values()
            .filter(|raw| {
                raw["take_id"].as_str() == Some(take_id)
                    || raw["annotation"]["take_id"].as_str() == Some(take_id)
                    || (known && raw.get("native").is_some() && raw["take_id"].is_null())
            })
            .count();
        let gap = store.gaps.get(take_id).is_some_and(|g| !g.is_empty())
            || std::fs::metadata(
                TakeFolders::read(&store.root)
                    .of(take_id)
                    .join(take_id)
                    .join("annotations-source-gaps.jsonl"),
            )
            .is_ok_and(|gaps| gaps.len() > 0);
        let durable = result.is_ok() && pending == 0;
        json!({"ok":durable&&!gap,"durable":durable,"segmentation_complete":durable&&!gap,"take_id":take_id,"pending":pending,"gaps":store.gaps.get(take_id),"error":result.err().map(|e|e.to_string()).or_else(||(!durable||gap).then(||"Annotation reconciliation is incomplete; source evidence retained".into())),"annotations":store.status()})
    }
    pub fn is_marker_action(action: &str) -> bool {
        matches!(
            action,
            "annotate"
                | "list_markers"
                | "rename_marker"
                | "move_marker"
                | "delete_marker"
                | "restore_marker"
        )
    }
    /// Whether this service answers this recorder action.
    pub fn answers(action: &str) -> bool {
        Self::is_marker_action(action)
            || matches!(
                action,
                "list_annotations" | "export_sections" | "analyze_channels"
            )
    }
    pub async fn request(&self, id: &str, action: &str, args: &Value) -> Value {
        let admitted = annotations::host_monotonic_ns();
        let result = self.request_inner(id, action, args, admitted).await;
        match result {
            Ok(value) => value,
            Err(e) => json!({"ok":false,"request_id":id,"error":e.to_string()}),
        }
    }
    /// Work with the files of a take away from the async tasks.
    async fn on_disk(
        &self,
        work: impl FnOnce(&Inner) -> io::Result<Value> + Send + 'static,
    ) -> io::Result<Value> {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || work(&inner))
            .await
            .map_err(io::Error::other)?
    }
    async fn annotate(&self, id: &str, args: &Value, admitted: Option<u64>) -> io::Result<Value> {
        let label = args["label"]
            .as_str()
            .ok_or_else(|| invalid("Marker label required"))?;
        if label.len() > 65536 {
            return Err(invalid("Marker label too long"));
        }
        if let Some(source) = args.get("source") {
            if !source
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 512)
            {
                return Err(invalid(
                    "Marker source must be a nonempty string of at most 512 bytes",
                ));
            }
        }
        let mut annotation = Annotation {
            event_id: format!("manual:{id}"),
            take_id: String::new(),
            frame: 0,
            label: label.into(),
            snapshot_slot: None,
            source: args["source"]
                .as_str()
                .unwrap_or("host manual marker")
                .into(),
            observed_source_timestamp: "place chosen in the take".into(),
            observed_source_monotonic_ns: None,
            clock_authority: "explicit frame".into(),
            kind: AnnotationKind::Manual,
        };
        let id = id.to_owned();
        if let Some(frame) = args.get("frame").filter(|frame| !frame.is_null()) {
            annotation.frame = frame
                .as_u64()
                .ok_or_else(|| invalid("The place of a marker must be a whole frame number"))?;
            let take = args["take_id"]
                .as_str()
                .ok_or_else(|| invalid("take_id required"))?
                .to_owned();
            return self
                .on_disk(move |inner| inner.mark_finished(&id, &take, annotation))
                .await;
        }
        let live = match live_take(&self.recorder_state().await) {
            Some(live) => live,
            None => self.inner.live.lock().unwrap().clone(),
        };
        let (take, clock) =
            live.ok_or_else(|| invalid("Markers without a place need an active recording"))?;
        if args
            .get("take_id")
            .is_some_and(|v| v.as_str() != Some(&take))
        {
            return Err(invalid("This take is not being recorded"));
        }
        let ns = admitted.ok_or_else(|| invalid("Host monotonic clock unavailable"))?;
        annotation.frame = clock.frame_at_monotonic_ns(ns)?;
        annotation.take_id = clock.take_id;
        annotation.observed_source_timestamp = format!("host action admission monotonic_ns={ns}");
        annotation.observed_source_monotonic_ns = Some(ns);
        annotation.clock_authority = format!(
            "host action admission OS monotonic; {}",
            clock.clock_authority
        );
        let args = args.clone();
        let reply = self
            .on_disk(move |inner| inner.mark_live(&id, &take, &args, annotation))
            .await?;
        self.wake();
        Ok(reply)
    }
    async fn request_inner(
        &self,
        id: &str,
        action: &str,
        args: &Value,
        admitted: Option<u64>,
    ) -> io::Result<Value> {
        if id.is_empty() || id.len() > 128 {
            return Err(invalid(
                "A stable request ID of at most 128 bytes is required",
            ));
        }
        let allowed: &[&str] = match action {
            "annotate" => &["label", "source", "take_id", "frame"],
            "list_markers" => &["take_id"],
            "rename_marker" => &["take_id", "id", "label"],
            "move_marker" => &["take_id", "id", "frame"],
            "delete_marker" | "restore_marker" => &["take_id", "id"],
            "list_annotations" => &["take_id"],
            "export_sections" => &[
                "take_id",
                "channels",
                "mix_channels",
                "active_threshold_dbfs",
                "output_dir",
            ],
            "analyze_channels" => &["take_id", "threshold_dbfs", "always_include"],
            _ => return Err(invalid("Unsupported annotation action")),
        };
        let object = args
            .as_object()
            .ok_or_else(|| invalid("Annotation arguments must be an object"))?;
        if object.keys().any(|k| !allowed.contains(&k.as_str())) {
            return Err(invalid("Unsupported annotation argument"));
        }
        if action == "annotate" {
            if let Some(reply) = self.inner.known_manual(id, args)? {
                return Ok(reply);
            }
            return self.annotate(id, args, admitted).await;
        }
        let take = args["take_id"]
            .as_str()
            .ok_or_else(|| invalid("take_id required"))?
            .to_owned();
        let root = self.inner.root.clone();
        if action == "list_markers" {
            return self.on_disk(move |inner| inner.list_markers(&take)).await;
        }
        if Self::is_marker_action(action) {
            let marker = args["id"]
                .as_str()
                .ok_or_else(|| invalid("Marker id required"))?
                .to_owned();
            let change = if action == "delete_marker" {
                AnnotationChange::Delete
            } else if action == "restore_marker" {
                AnnotationChange::Restore
            } else if action == "move_marker" {
                AnnotationChange::Move(args["frame"].as_u64().ok_or_else(|| {
                    invalid("The place of a marker must be a whole frame number")
                })?)
            } else {
                let label = args["label"].as_str();
                AnnotationChange::Rename(
                    label
                        .filter(|label| label.len() <= 65536)
                        .ok_or_else(|| invalid("Marker label required"))?
                        .into(),
                )
            };
            let id = id.to_owned();
            return self
                .on_disk(move |inner| inner.change_marker(&id, &take, marker, change))
                .await;
        }
        let dir = checked_dir(&root, &take)?;
        if action == "analyze_channels" {
            let threshold = analysis_threshold(&args["threshold_dbfs"])?;
            let always_include = channel_indices(&args["always_include"], "always_include", true)?;
            let transport = self.inner.recorder.request(json!({"op":"state"})).await;
            if transport["transport"] != "stopped" {
                return Err(invalid("Stop recorder transport before analyzing channels"));
            }
            let analysis = tokio::task::spawn_blocking(move || {
                let manifest = openfader_audio::read_manifest(&dir)?;
                let options = sample_options(manifest.sample_rate, threshold, always_include)?;
                openfader_audio::transfer::analyze_active_channels(&dir, &options)
            })
            .await
            .map_err(io::Error::other)??;
            return Ok(
                json!({"ok":true,"take_id":take,"analysis":analysis,"channel_index_base":0,"selection_basis":"sampled PCM activity; activity outside sampled windows may be missed"}),
            );
        }
        let flush = self.flush(&take).await;
        if action == "list_annotations" {
            let events = tokio::task::spawn_blocking(move || annotations::read_annotations(&dir))
                .await
                .map_err(io::Error::other)??;
            return Ok(
                json!({"ok":true,"take_id":take,"annotations":events,"reconciliation":flush}),
            );
        }
        let transport = self.inner.recorder.request(json!({"op":"state"})).await;
        if transport["transport"] != "stopped" {
            return Err(invalid("Stop recorder transport before exporting sections"));
        }
        if flush["ok"] != true {
            return Err(invalid("Annotation reconciliation has pending events or source gaps; complete segmentation export unavailable"));
        }
        let selection = export_selection(args)?;
        let transfers = TakeFolders::read(&root).transfers();
        std::fs::create_dir_all(&transfers)?;
        reject_link(&transfers)?;
        let destination = if let Some(name) = args.get("output_dir") {
            let name = name.as_str().ok_or_else(|| {
                invalid("output_dir must be a single new directory name under transfers")
            })?;
            if name.is_empty()
                || name == "."
                || name == ".."
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err(invalid(
                    "output_dir must be a single safe directory name under transfers",
                ));
            }
            transfers.join(name)
        } else {
            transfers.join(format!("sections-{}", unique()?))
        };
        let output = destination.clone();
        let (sections, tracks, mix, analysis) =
            tokio::task::spawn_blocking(move || -> io::Result<_> {
                let mix = selection.mix;
                let (tracks, analysis) = if let Some(tracks) = selection.tracks {
                    (tracks, None)
                } else {
                    let manifest = openfader_audio::read_manifest(&dir)?;
                    let options = sample_options(
                        manifest.sample_rate,
                        selection
                            .threshold
                            .ok_or_else(|| invalid("Sampled selection threshold unavailable"))?,
                        mix.clone(),
                    )?;
                    let analysis =
                        openfader_audio::transfer::analyze_active_channels(&dir, &options)?;
                    (analysis.channels.clone(), Some(analysis))
                };
                let sections = openfader_audio::transfer::export_sections_with_options(
                    &dir, &output, &tracks, &mix,
                )?;
                Ok((sections, tracks, mix, analysis))
            })
            .await
            .map_err(io::Error::other)??;
        Ok(
            json!({"ok":true,"take_id":take,"path":destination,"sections":sections,"channels":tracks,"mix_channels":mix,"analysis":analysis,"channel_index_base":0,"track_selection":if analysis.is_some(){"sampled PCM activity plus explicit mix channels"}else{"explicit channels"},"mp3_mix":"mono sum of explicit mix_channels at fixed 1/N gain; no inferred main LR mapping"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "openfader-annotation-service-{}",
            unique().unwrap()
        ));
        std::fs::create_dir(&root).unwrap();
        let dir = root.join("take");
        let mut writer = openfader_audio::TakeWriter::create_with_layout(
            &dir,
            48000,
            100,
            openfader_audio::ChannelLayout::new(2).unwrap(),
        )
        .unwrap();
        writer.append_interleaved(&[1; 20]).unwrap();
        writer.finish().unwrap();
        let clock = RecordingClock {
            take_id: "take".into(),
            sample_rate: 48000,
            sample0_monotonic_ns: Some(1_000_000_000),
            sample0_unix_ns: Some(2_000_000_000),
            clock_authority: "fixture shared monotonic callback observation".into(),
            recorded_frames: 10,
            committed_frames: 10,
            failed: false,
        };
        std::fs::write(
            dir.join("recording-clock.json"),
            serde_json::to_vec(&clock).unwrap(),
        )
        .unwrap();
        root
    }
    pub(super) fn batch(sequence: u64, frame: u64, name: Value) -> Value {
        json!({"status":"available","baseline_slot":7,"baseline_observed_at":{"monotonic_ns":999_999_999},"cursor":{"source_id":"native-fixture","sequence":sequence},"events":[{"cursor":{"source_id":"native-fixture","sequence":sequence},"previous_slot":7,"slot":900+sequence,"name":name,"name_unavailable_reason":"No verified name observed","observed_at":{"monotonic_ns":1_000_000_000+frame*1_000_000_000/48000+1,"unix_ns":2_000_000_000,"clock_authority":"fixture transport ingress"}}],"gaps":[]})
    }
    #[test]
    fn durable_source_replay_dedup_and_unknown_boundary_preserve_ingress() {
        let root = fixture();
        {
            let mut store = Store::open(root.clone());
            store.remember_take("take").unwrap();
            store
                .append(json!({"op":"native_take","take_id":"take","source_id":"native-fixture"}))
                .unwrap();
            store.batch(batch(1, 2, Value::Null)).unwrap();
        }
        {
            let mut store = Store::open(root.clone());
            assert_eq!(store.pending.len(), 1);
            assert_eq!(store.cursor.as_ref().unwrap()["sequence"], 1);
            store
                .reconcile(&json!({"transport":"stopped"}), Some("take"))
                .unwrap();
            assert!(store.pending.is_empty());
            let rows = annotations::read_annotations(&root.join("take")).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].frame, 2);
            assert_eq!(rows[0].label, "");
            assert!(rows[0]
                .observed_source_timestamp
                .contains("No verified name"));
            store.batch(batch(1, 2, Value::Null)).unwrap();
            store
                .reconcile(&json!({"transport":"stopped"}), Some("take"))
                .unwrap();
            assert_eq!(
                annotations::read_annotations(&root.join("take"))
                    .unwrap()
                    .len(),
                1
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn pending_writer_lag_survives_restart_and_never_truncates_final_tail() {
        let root = fixture();
        let dir = root.join("take");
        let mut manifest = openfader_audio::read_manifest(&dir).unwrap();
        manifest.complete = false;
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let mut clock = annotations::read_recording_clock(&dir).unwrap();
        clock.recorded_frames = 30;
        clock.committed_frames = 10;
        {
            let mut store = Store::open(root.clone());
            store.batch(batch(1, 20, json!("Off"))).unwrap();
            store.reconcile(&json!({"transport":"recording","selected_take_id":"take","recording_clock":clock}),None).unwrap();
            assert_eq!(store.pending.len(), 1);
            assert_eq!(store.pending.values().next().unwrap()["take_id"], "take");
        }
        manifest.complete = true;
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        {
            let mut store = Store::open(root.clone());
            store
                .reconcile(&json!({"transport":"stopped"}), Some("take"))
                .unwrap();
            assert!(store.pending.is_empty());
            assert!(!store.gaps["take"].is_empty());
            assert!(annotations::sections(&dir).is_err());
            assert!(annotations::read_annotations(&dir).unwrap().is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn torn_wal_and_damaged_lines_are_preserved_and_the_rest_goes_on() {
        let root = fixture();
        {
            let mut store = Store::open(root.clone());
            store.remember_take("take").unwrap();
        }
        let path = root.join("annotations-service.jsonl");
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{partial")
            .unwrap();
        {
            let store = Store::open(root.clone());
            assert!(store.fatal.is_none());
            assert!(store.takes.contains("take"));
        }
        assert!(std::fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e
                .file_name()
                .to_string_lossy()
                .starts_with("annotations-service.torn-")));
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"record\":{},\"checksum\":\"invalid\"}\n")
            .unwrap();
        let prior = std::fs::read(&path).unwrap();
        {
            let store = Store::open(root.clone());
            assert!(store.fatal.is_none());
            assert!(store.takes.contains("take"));
        }
        assert!(std::fs::read(path).unwrap().len() < prior.len());
        let aside = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| {
                let name = e.file_name();
                name.to_string_lossy()
                    .starts_with("annotations-service.damaged-")
            })
            .unwrap();
        assert_eq!(std::fs::read(aside.path()).unwrap(), prior);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn offline_and_pre_or_post_take_observations_do_not_create_annotations() {
        let root = fixture();
        let mut store = Store::open(root.clone());
        store.remember_take("take").unwrap();
        let mut before = batch(1, 0, json!("Before"));
        before["events"][0]["observed_at"]["monotonic_ns"] = json!(999_999_999);
        store.batch(before).unwrap();
        store.batch(batch(2, 11, json!("After"))).unwrap();
        store
            .reconcile(&json!({"transport":"stopped"}), Some("take"))
            .unwrap();
        assert!(store.pending.is_empty());
        assert!(annotations::read_annotations(&root.join("take"))
            .unwrap()
            .is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    #[tokio::test]
    async fn manual_retry_after_service_restart_keeps_original_timestamp_without_live_recorder() {
        let root =
            std::env::temp_dir().join(format!("openfader-marker-retry-{}", unique().unwrap()));
        std::fs::create_dir(&root).unwrap();
        let args = json!({"label":"Marker"});
        let original = json!({"event_id":"manual:stable","take_id":"old","frame":2,"label":"Marker","source":"host manual marker","observed_source_timestamp":"original admission","observed_source_monotonic_ns":1234,"clock_authority":"fixture","kind":"manual"});
        {
            let mut store = Store::open(root.clone());
            store.append(json!({"op":"manual","event_id":"manual:stable","args":args,"annotation":original})).unwrap();
        }
        {
            let mut store = Store::open(root.clone());
            let mut rejected = original.clone();
            rejected["event_id"] = json!("manual:rejected");
            store.append(json!({"op":"manual","event_id":"manual:rejected","args":args,"annotation":rejected})).unwrap();
            store.append(json!({"op":"done","event_id":"manual:rejected","disposition":"rejected_out_of_range"})).unwrap();
        }
        let (tx, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let service = AnnotationService::new(
            Engine::new(openfader_engine::EngineConfig::default()),
            Recorder::with_test_mailbox(tx),
            Store::open(root.clone()),
        );
        let reply = tokio::time::timeout(
            Duration::from_secs(1),
            service.request("stable", "annotate", &args),
        )
        .await
        .unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["duplicate"], true);
        assert_eq!(reply["annotation"], original);
        assert!(receiver.try_recv().is_err());
        let rejected = service.request("rejected", "annotate", &args).await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["applied"], false);
        assert_eq!(
            rejected["disposition"]["disposition"],
            "rejected_out_of_range"
        );
        assert!(receiver.try_recv().is_err());
        let conflict = service
            .request("stable", "annotate", &json!({"label":"Different"}))
            .await;
        assert_eq!(conflict["ok"], false);
        assert!(receiver.try_recv().is_err());
        drop(service);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod integrity_tests {
    use super::tests::{batch, fixture};
    use super::*;
    #[test]
    fn optional_unsupported_history_leaves_standalone_section_export_available() {
        let root = fixture();
        let dir = root.join("take");
        let clock = annotations::read_recording_clock(&dir).unwrap();
        let mut store = Store::open(root.clone());
        store.batch(json!({"status":"unavailable","unavailable_reason":"Provider native snapshot history unsupported","events":[],"gaps":[]})).unwrap();
        store
            .reconcile(
                &json!({"transport":"recording","selected_take_id":"take","recording_clock":clock}),
                None,
            )
            .unwrap();
        assert!(store.gaps.is_empty());
        assert!(store.native_takes.is_empty());
        assert_eq!(annotations::sections(&dir).unwrap().len(), 1);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn late_native_connection_discloses_earlier_missing_coverage_without_fake_change() {
        let root = fixture();
        let clock = annotations::read_recording_clock(&root.join("take")).unwrap();
        let mut store = Store::open(root.clone());
        store.batch(json!({"status":"available","cursor":{"source_id":"late-source","sequence":0},"source_started_at":{"monotonic_ns":1_000_000_001},"events":[],"gaps":[]})).unwrap();
        store
            .reconcile(
                &json!({"transport":"recording","selected_take_id":"take","recording_clock":clock}),
                None,
            )
            .unwrap();
        assert!(!store.gaps["take"].is_empty());
        assert!(store.gaps["take"]
            .iter()
            .any(|gap| gap["kind"] == "initial_baseline_unknown"));
        assert!(annotations::read_annotations(&root.join("take"))
            .unwrap()
            .is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn new_stream_after_reboot_cannot_annotate_old_take_at_reused_monotonic_time() {
        let root = fixture();
        let mut store = Store::open(root.clone());
        store.batch(json!({"status":"available","cursor":{"source_id":"native-fixture","sequence":0},"events":[],"gaps":[]})).unwrap();
        store.remember_take("take").unwrap();
        store
            .append(json!({"op":"native_take","take_id":"take","source_id":"native-fixture"}))
            .unwrap();
        store
            .reconcile(&json!({"transport":"stopped"}), Some("take"))
            .unwrap();
        let mut event = batch(1, 2, json!("Wrong reboot"));
        event["cursor"]["source_id"] = json!("another-boot");
        event["events"][0]["cursor"]["source_id"] = json!("another-boot");
        store.batch(event).unwrap();
        store
            .reconcile(&json!({"transport":"stopped"}), Some("take"))
            .unwrap();
        assert!(store.pending.is_empty());
        assert!(annotations::read_annotations(&root.join("take"))
            .unwrap()
            .is_empty());
        assert!(store.gaps.is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn post_take_ingress_is_durably_disposed_without_stranding_shutdown() {
        let root = fixture();
        let dir = root.join("take");
        let mut manifest = openfader_audio::read_manifest(&dir).unwrap();
        manifest.complete = false;
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let clock = annotations::read_recording_clock(&dir).unwrap();
        let mut store = Store::open(root.clone());
        store.batch(batch(1, 20, json!("Post take"))).unwrap();
        store
            .reconcile(
                &json!({"transport":"recording","selected_take_id":"take","recording_clock":clock}),
                None,
            )
            .unwrap();
        assert_eq!(store.pending.len(), 1);
        manifest.complete = true;
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        store
            .reconcile(&json!({"transport":"stopped"}), Some("take"))
            .unwrap();
        assert!(store.pending.is_empty());
        assert_eq!(
            store.dispositions["native-fixture:1"]["disposition"],
            "out_of_audio_window"
        );
        assert!(store.gaps.is_empty());
        assert!(annotations::read_annotations(&dir).unwrap().is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod stop_replay_tests {
    use super::tests::{batch, fixture};
    use super::*;
    #[tokio::test]
    async fn stopped_cycle_places_late_valid_source_event_even_after_take_closed() {
        let root = fixture();
        let mut store = Store::open(root.clone());
        store.remember_take("take").unwrap();
        store
            .append(json!({"op":"native_take","take_id":"take","source_id":"native-fixture"}))
            .unwrap();
        store
            .append(json!({"op":"closed_take","take_id":"take"}))
            .unwrap();
        store.batch(batch(1, 2, json!("Late valid"))).unwrap();
        let (tx, mut rx) =
            tokio::sync::mpsc::unbounded_channel::<(Value, tokio::sync::oneshot::Sender<Value>)>();
        let worker = tokio::spawn(async move {
            while let Some((_, reply)) = rx.recv().await {
                let _: Result<_, _> = reply.send(json!({"transport":"stopped"}));
            }
        });
        let service = AnnotationService::new(
            Engine::new(openfader_engine::EngineConfig::default()),
            Recorder::with_test_mailbox(tx),
            store,
        );
        service.cycle(None).await.unwrap();
        let rows = annotations::read_annotations(&root.join("take")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Late valid");
        assert_eq!(rows[0].frame, 2);
        assert_eq!(service.status().await["pending"], 0);
        drop(service);
        worker.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn persisted_capture_failure_gaps_even_without_any_snapshot_event() {
        let root = fixture();
        let path = root.join("take/recording-clock.json");
        let mut clock: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        clock["failed"] = json!(true);
        std::fs::write(path, serde_json::to_vec(&clock).unwrap()).unwrap();
        let mut store = Store::open(root.clone());
        store.remember_take("take").unwrap();
        store
            .reconcile(&json!({"transport":"stopped"}), Some("take"))
            .unwrap();
        assert!(!store.gaps["take"].is_empty());
        assert!(annotations::read_annotations(&root.join("take"))
            .unwrap()
            .is_empty());
        assert!(annotations::sections(&root.join("take")).is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod baseline_tests {
    use super::*;
    #[test]
    fn baseline_only_sequence_zero_updates_before_capture_but_late_baseline_never_invents_change() {
        for before_capture in [true, false] {
            let root = super::tests::fixture();
            let clock = annotations::read_recording_clock(&root.join("take")).unwrap();
            let active =
                json!({"transport":"recording","selected_take_id":"take","recording_clock":clock});
            let mut store = Store::open(root.clone());
            let mut report = json!({"status":"available","cursor":{"source_id":"baseline-fixture","sequence":0},"source_started_at":{"monotonic_ns":999_000_000},"baseline_slot":null,"baseline_observed_at":null,"events":[],"gaps":[]});
            store.batch(report.clone()).unwrap();
            if !before_capture {
                store.reconcile(&active, None).unwrap();
            }
            report["baseline_slot"] = json!(1);
            report["baseline_observed_at"] =
                json!({"monotonic_ns":if before_capture{999_999_999u64}else{1_000_000_001u64}});
            store.batch(report).unwrap();
            assert_eq!(store.source_status["baseline_slot"], 1);
            store.reconcile(&active, None).unwrap();
            assert_eq!(
                store.gaps.get("take").is_none_or(Vec::is_empty),
                before_capture
            );
            assert_eq!(store.cursor.as_ref().unwrap()["sequence"], 0);
            assert!(annotations::read_annotations(&root.join("take"))
                .unwrap()
                .is_empty());
            drop(store);
            if !before_capture {
                let reopened = Store::open(root.clone());
                assert!(reopened.gaps["take"]
                    .iter()
                    .any(|gap| gap["kind"] == "initial_baseline_unknown"));
                drop(reopened);
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[cfg(test)]
mod export_selection_tests {
    use super::*;
    #[test]
    fn independent_mix_and_explicit_sampled_selection_never_infer_channel_roles() {
        let separate = export_selection(&json!({"channels":[0,2],"mix_channels":[4,5]})).unwrap();
        assert_eq!(separate.tracks, Some(vec![0, 2]));
        assert_eq!(separate.mix, vec![4, 5]);
        assert!(separate.threshold.is_none());
        let compatible = export_selection(&json!({"channels":[1,3]})).unwrap();
        assert_eq!(compatible.mix, vec![1, 3]);
        assert!(export_selection(&json!({"mix_channels":[4,5]})).is_err());
        assert!(export_selection(&json!({"active_threshold_dbfs":-40})).is_err());
        assert!(export_selection(&json!({"channels":[0],"active_threshold_dbfs":-40})).is_err());
        assert!(export_selection(&json!({"channels":[0,0]})).is_err());
        let sampled =
            export_selection(&json!({"active_threshold_dbfs":-40,"mix_channels":[4,5]})).unwrap();
        assert!(sampled.tracks.is_none());
        assert_eq!(sampled.mix, vec![4, 5]);
        assert_eq!(sampled.threshold, Some(-40.0));
        for rate in [44100, 96000] {
            let options = sample_options(rate, -40.0, vec![0]).unwrap();
            assert_eq!(options.window_frames, u64::from(rate));
            assert_eq!(options.stride_frames, u64::from(rate) * 20);
            assert_eq!(options.always_include, vec![0]);
        }
    }
    #[tokio::test]
    async fn analysis_request_returns_actual_sampling_and_forced_channels_without_annotation_writes(
    ) {
        let root = super::tests::fixture();
        let (tx, mut rx) =
            tokio::sync::mpsc::unbounded_channel::<(Value, tokio::sync::oneshot::Sender<Value>)>();
        let worker = tokio::spawn(async move {
            while let Some((_, reply)) = rx.recv().await {
                let _ = reply.send(json!({"transport":"stopped"}));
            }
        });
        let service = AnnotationService::new(
            Engine::new(openfader_engine::EngineConfig::default()),
            Recorder::with_test_mailbox(tx),
            Store::open(root.clone()),
        );
        let reply = service
            .request(
                "analyze-fixture",
                "analyze_channels",
                &json!({"take_id":"take","threshold_dbfs":-40,"always_include":[1]}),
            )
            .await;
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["analysis"]["channels"], json!([1]));
        assert_eq!(reply["analysis"]["sampled_frames"], 10);
        assert_eq!(reply["analysis"]["window_frames"], 48000);
        assert_eq!(reply["analysis"]["stride_frames"], 960000);
        assert_eq!(reply["analysis"]["channel_count"], 2);
        assert!(!root.join("annotations-service.jsonl").exists());
        assert!(!root.join("take/annotations.jsonl").exists());
        drop(service);
        worker.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
