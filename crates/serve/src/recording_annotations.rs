//! Durable bridge from native ingress observations to the capture sample clock.
use crate::recorder::Recorder;
use openfader_audio::annotations::{self, Annotation, AnnotationKind, RecordingClock};
use openfader_engine::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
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
    let dir = root.join(id);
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

struct Store {
    root: PathBuf,
    _owner: Option<File>,
    cursor: Option<Value>,
    source_status: Value,
    batch_key: Value,
    pending: BTreeMap<String, Value>,
    completed: BTreeSet<String>,
    dispositions: BTreeMap<String, Value>,
    manual: BTreeMap<String, Value>,
    takes: BTreeSet<String>,
    closed_takes: BTreeSet<String>,
    native_takes: BTreeSet<String>,
    take_sources: BTreeMap<String, BTreeSet<String>>,
    gaps: BTreeMap<String, Vec<Value>>,
    last_error: Option<String>,
    fatal: Option<String>,
}
/// A child process that is just starting holds a copy of the previous owner's
/// lock until it runs, so a restart must allow for a short overlap.
fn lock_soon(file: &File) -> io::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result.map_err(io::Error::other),
        }
    }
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
            completed: BTreeSet::new(),
            dispositions: BTreeMap::new(),
            manual: BTreeMap::new(),
            takes: BTreeSet::new(),
            closed_takes: BTreeSet::new(),
            native_takes: BTreeSet::new(),
            take_sources: BTreeMap::new(),
            gaps: BTreeMap::new(),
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
        let path = self.root.join("annotations-service.jsonl");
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
        for line in bytes[..valid]
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
        {
            let row: Value = serde_json::from_slice(line)?;
            if row["checksum"].as_str() != Some(digest(&row["record"])?.as_str()) {
                return Err(invalid(
                    "Annotation source journal checksum mismatch; original journal preserved",
                ));
            }
            self.apply(&row["record"])?;
        }
        if valid < bytes.len() {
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
        self.restore_gap_sidecars()?;
        Ok(())
    }
    fn append(&mut self, record: Value) -> io::Result<()> {
        if let Some(e) = &self.fatal {
            return Err(invalid(e.clone()));
        }
        let path = self.root.join("annotations-service.jsonl");
        reject_link(&path)?;
        let row = json!({"checksum":digest(&record)?,"record":record});
        let result = (|| {
            let mut f = OpenOptions::new().append(true).create(true).open(path)?;
            f.write_all(&serde_json::to_vec(&row)?)?;
            f.write_all(b"\n")?;
            f.sync_all()?;
            sync_dir(&self.root)
        })();
        if let Err(e) = result {
            self.fatal = Some(format!(
                "Source journal write failed; restart required for safe tail recovery: {e}"
            ));
            return Err(e);
        }
        self.apply(&row["record"])
    }
    fn apply(&mut self, row: &Value) -> io::Result<()> {
        match row["op"].as_str() {
            Some("batch") => {
                self.cursor = row["batch"]
                    .get("cursor")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .or(self.cursor.clone());
                self.source_status = row["batch"].clone();
                self.batch_key = row["key"].clone();
                for event in row["batch"]["events"].as_array().into_iter().flatten() {
                    let id = native_id(event)?;
                    if !self.completed.contains(&id) {
                        self.pending.entry(id).or_insert(json!({"native":event}));
                    }
                }
            }
            Some("manual") => {
                let id = row["event_id"]
                    .as_str()
                    .ok_or_else(|| invalid("Manual event ID missing"))?
                    .to_owned();
                self.manual.insert(id.clone(), row.clone());
                if !self.completed.contains(&id) {
                    self.pending
                        .insert(id, json!({"annotation":row["annotation"]}));
                }
            }
            Some("bind") => {
                let id = row["event_id"]
                    .as_str()
                    .ok_or_else(|| invalid("Bound event ID missing"))?;
                if let Some(raw) = self.pending.get_mut(id) {
                    raw["take_id"] = row["take_id"].clone();
                    raw["recorded_frames_at_admission"] =
                        row["recorded_frames_at_admission"].clone();
                    raw["capture_failed"] = row["capture_failed"].clone();
                }
            }
            Some("done") => {
                let id = row["event_id"]
                    .as_str()
                    .ok_or_else(|| invalid("Completion event ID missing"))?
                    .to_owned();
                self.pending.remove(&id);
                if row.get("disposition").is_some() {
                    self.dispositions.insert(id.clone(), row.clone());
                }
                self.completed.insert(id);
            }
            Some("take") => {
                self.takes.insert(
                    row["take_id"]
                        .as_str()
                        .ok_or_else(|| invalid("Take ID missing"))?
                        .into(),
                );
            }
            Some("closed_take") => {
                self.closed_takes.insert(
                    row["take_id"]
                        .as_str()
                        .ok_or_else(|| invalid("Closed take ID missing"))?
                        .into(),
                );
            }
            Some("native_take") => {
                if let (Some(take), Some(source)) =
                    (row["take_id"].as_str(), row["source_id"].as_str())
                {
                    self.take_sources
                        .entry(take.into())
                        .or_default()
                        .insert(source.into());
                }
                self.native_takes.insert(
                    row["take_id"]
                        .as_str()
                        .ok_or_else(|| invalid("Take ID missing"))?
                        .into(),
                );
            }
            Some("gap") => {
                self.gaps
                    .entry(
                        row["take_id"]
                            .as_str()
                            .ok_or_else(|| invalid("Gap take ID missing"))?
                            .into(),
                    )
                    .or_default()
                    .push(row["gap"].clone());
            }
            _ => return Err(invalid("Unknown annotation journal record")),
        }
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
        if !self.gaps.get(id).is_some_and(|rows| rows.contains(&gap)) {
            self.append(json!({"op":"gap","take_id":id,"gap":gap}))?;
        }
        self.restore_gap_sidecars()
    }
    fn restore_gap_sidecars(&self) -> io::Result<()> {
        for (id, gaps) in &self.gaps {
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
            for gap in gaps {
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
        }
        Ok(())
    }
    fn batch(&mut self, batch: Value) -> io::Result<()> {
        let key = json!({"cursor":batch["cursor"],"status":batch["status"],"reason":batch["unavailable_reason"],"gaps":batch["gaps"],"baseline_slot":batch["baseline_slot"],"baseline_observed_at":batch["baseline_observed_at"],"source_started_at":batch["source_started_at"]});
        if key != self.batch_key {
            self.append(json!({"op":"batch","batch":batch,"key":key}))?;
        }
        Ok(())
    }
    fn reconcile(&mut self, recorder: &Value, target: Option<&str>) -> io::Result<()> {
        let live = recorder["transport"] == "recording";
        let active = recorder["selected_take_id"].as_str().filter(|_| live);
        if let Some(id) = active {
            self.remember_take(id)?;
        }
        if let Some(id) = target {
            self.remember_take(id)?;
        }
        if let Some(id) = active.or(target.filter(|id| !self.closed_takes.contains(*id))) {
            if self.source_status["status"] == "available" {
                if active == Some(id) {
                    if let Some(source) = self.source_status["cursor"]["source_id"]
                        .as_str()
                        .map(str::to_owned)
                    {
                        if !self
                            .take_sources
                            .get(id)
                            .is_some_and(|sources| sources.contains(&source))
                        {
                            self.append(
                                json!({"op":"native_take","take_id":id,"source_id":source}),
                            )?;
                        }
                    }
                }
                let gaps = self.source_status["gaps"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if active == Some(id) || self.native_takes.contains(id) {
                    for gap in gaps {
                        self.gap(id, gap)?;
                    }
                }
            } else if self.native_takes.contains(id) {
                self.gap(id,json!({"reason":self.source_status["unavailable_reason"],"kind":"source_unavailable","cursor":self.cursor}))?;
            }
        }
        let mut clocks = Vec::new();
        let mut awaiting_clock = false;
        for id in &self.takes {
            let dir = checked_dir(&self.root, id)?;
            let manifest = openfader_audio::read_manifest(&dir)?;
            let mut clock = match annotations::read_recording_clock(&dir) {
                Ok(c) => c,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if active == Some(id.as_str()) {
                        awaiting_clock = true;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            if active == Some(id.as_str()) {
                if let Ok(live_clock) =
                    serde_json::from_value::<RecordingClock>(recorder["recording_clock"].clone())
                {
                    if live_clock.take_id == clock.take_id
                        && live_clock.sample0_monotonic_ns == clock.sample0_monotonic_ns
                    {
                        clock.committed_frames = live_clock.committed_frames;
                        clock.recorded_frames = live_clock.recorded_frames;
                        clock.failed |= live_clock.failed;
                    }
                }
            }
            clocks.push((id.clone(), dir, manifest, clock));
        }
        for (id, _, _, clock) in &clocks {
            if clock.failed {
                self.gap(id,json!({"reason":"Capture integrity is uncertain or failed; independent audio evidence prevents complete segmentation","kind":"capture_integrity"}))?;
            }
            if active == Some(id.as_str()) {
                if self.source_status["status"] == "available" {
                    let baseline =
                        self.source_status["baseline_observed_at"]["monotonic_ns"].as_u64();
                    if self.source_status["baseline_slot"].is_null()
                        || !baseline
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
            }
        }
        'events: for (event_id, raw) in self.pending.clone() {
            if let Some(value) = raw.get("annotation") {
                let annotation: Annotation = serde_json::from_value(value.clone())?;
                let Some((_, dir, manifest, clock)) = clocks
                    .iter()
                    .find(|(id, _, _, _)| id == &annotation.take_id)
                else {
                    continue;
                };
                let is_live = active == Some(annotation.take_id.as_str());
                if annotation.frame >= clock.committed_frames {
                    if manifest.complete {
                        self.append(json!({"op":"done","event_id":event_id,"disposition":"rejected_out_of_range","reason":"Manual marker action admitted while recording but observation lies outside finalized audio; original admission preserved","candidate_frame":annotation.frame,"finalized_frames":manifest.frames}))?;
                    }
                    continue;
                }
                if !manifest.complete && !is_live {
                    continue;
                }
                annotations::append_annotation(
                    dir,
                    annotation,
                    clock.committed_frames,
                    &[],
                    is_live,
                )?;
                self.append(json!({"op":"done","event_id":event_id}))?;
                continue;
            }
            let event = &raw["native"];
            let Some(ns) = event["observed_at"]["monotonic_ns"].as_u64() else {
                if let Some(id) = active.or(target) {
                    self.gap(id,json!({"reason":"Native observation has no shared monotonic clock; cannot align","event_id":event_id}))?;
                }
                self.append(json!({"op":"done","event_id":event_id,"disposition":"unalignable"}))?;
                continue;
            };
            let mut deferred = awaiting_clock
                || raw["take_id"]
                    .as_str()
                    .is_some_and(|bound| !clocks.iter().any(|(id, _, _, _)| id == bound));
            let bound = raw["take_id"].as_str();
            let mut placed = false;
            for (id, dir, manifest, clock) in &clocks {
                if bound.is_some_and(|b| b != id) {
                    continue;
                }
                if bound.is_none() {
                    let source = event["cursor"]["source_id"].as_str();
                    if !source.is_some_and(|source| {
                        self.take_sources
                            .get(id)
                            .is_some_and(|sources| sources.contains(source))
                    }) {
                        continue;
                    }
                }
                let Ok(frame) = clock.frame_at_monotonic_ns(ns) else {
                    continue;
                };
                if manifest.complete && frame >= manifest.frames {
                    if bound == Some(id.as_str()) {
                        if raw["capture_failed"] == true
                            || raw["recorded_frames_at_admission"]
                                .as_u64()
                                .is_some_and(|recorded| frame < recorded)
                        {
                            self.gap(id,json!({"reason":"Native observation maps to callback frames missing from finalized audio; source event retained","event_id":event_id,"candidate_frame":frame,"finalized_frames":manifest.frames}))?;
                        }
                        self.append(json!({"op":"done","event_id":event_id,"disposition":"out_of_audio_window","candidate_frame":frame,"finalized_frames":manifest.frames}))?;
                        continue 'events;
                    }
                    continue;
                }
                if !manifest.complete && active != Some(id.as_str()) {
                    if frame < clock.recorded_frames {
                        deferred = true;
                    }
                    continue;
                }
                if frame >= clock.committed_frames {
                    if bound.is_none() && active == Some(id.as_str()) {
                        self.append(json!({"op":"bind","event_id":event_id,"take_id":id,"recorded_frames_at_admission":clock.recorded_frames,"capture_failed":clock.failed}))?;
                    }
                    deferred = true;
                    continue;
                }
                let annotation = Annotation {
                    event_id: event_id.clone(),
                    take_id: clock.take_id.clone(),
                    frame,
                    label: event["name"].as_str().unwrap_or("").into(),
                    snapshot_slot: event["slot"].as_u64().and_then(|n| u32::try_from(n).ok()),
                    source: event["cursor"]["source_id"]
                        .as_str()
                        .unwrap_or("unknown native source")
                        .into(),
                    observed_source_timestamp: serde_json::to_string(
                        &json!({"unix_ns":event["observed_at"]["unix_ns"],"name_unavailable_reason":event["name_unavailable_reason"]}),
                    )?,
                    observed_source_monotonic_ns: Some(ns),
                    clock_authority: format!(
                        "{}; {}",
                        event["observed_at"]["clock_authority"]
                            .as_str()
                            .unwrap_or("source clock unavailable"),
                        clock.clock_authority
                    ),
                    kind: AnnotationKind::SnapshotChange,
                };
                if clock.failed {
                    self.gap(id,json!({"reason":"Capture clock reports failed recording; alignment completeness unavailable","event_id":event_id}))?;
                }
                annotations::append_annotation(
                    dir,
                    annotation,
                    clock.committed_frames,
                    &[],
                    !manifest.complete,
                )?;
                placed = true;
            }
            if !deferred {
                self.append(json!({"op":"done","event_id":event_id,"disposition":if placed {"committed"} else {"outside_tracked_audio_window"}}))?;
            }
        }
        self.restore_gap_sidecars()?;
        if let Some(id) = target {
            if clocks
                .iter()
                .any(|(take, _, manifest, _)| take == id && manifest.complete)
                && !self.closed_takes.contains(id)
            {
                self.append(json!({"op":"closed_take","take_id":id}))?;
            }
        }
        self.last_error = None;
        Ok(())
    }
    fn status(&self) -> Value {
        json!({"ready":self.fatal.is_none()&&self.last_error.is_none(),"native_source":self.source_status["status"],"native_unavailable_reason":self.source_status["unavailable_reason"],"cursor":self.cursor,"pending":self.pending.len(),"gaps":self.gaps,"last_error":self.last_error.as_ref().or(self.fatal.as_ref()),"journal":"annotations-service.jsonl","source_bindings":self.take_sources,"event_dispositions":self.dispositions})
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

struct Inner {
    engine: Arc<Engine>,
    recorder: Recorder,
    store: Mutex<Store>,
    cycle_gate: tokio::sync::Mutex<()>,
}
#[derive(Clone)]
pub struct AnnotationService {
    inner: Arc<Inner>,
}
impl AnnotationService {
    pub fn start(engine: Arc<Engine>, recorder: Recorder, root: PathBuf) -> Self {
        let service = Self {
            inner: Arc::new(Inner {
                engine,
                recorder,
                store: Mutex::new(Store::open(root)),
                cycle_gate: tokio::sync::Mutex::new(()),
            }),
        };
        let weak = Arc::downgrade(&service.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let service = Self { inner };
                let _ = service.cycle(None).await;
                let mut hint = service.inner.engine.subscribe_snapshot_history().await;
                drop(service);
                if let Some(ref mut rx) = hint {
                    tokio::select! {_=tokio::time::sleep(Duration::from_millis(250))=>{},_=rx.changed()=>{}}
                } else {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        });
        service
    }
    async fn cycle(&self, target: Option<String>) -> io::Result<()> {
        let _cycle = self.inner.cycle_gate.lock().await;
        let value = self.inner.store.lock().unwrap().cursor.clone();
        let cursor = value.map(serde_json::from_value).transpose()?;
        let batch =
            serde_json::to_value(self.inner.engine.snapshot_history(cursor.as_ref()).await)?;
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || inner.store.lock().unwrap().batch(batch))
            .await
            .map_err(io::Error::other)??;
        let state = self.inner.recorder.request(json!({"op":"state"})).await;
        let inner = self.inner.clone();
        let result = tokio::task::spawn_blocking(move || -> io::Result<()> {
            let mut store = inner.store.lock().unwrap();
            store.reconcile(&state, target.as_deref())?;
            if target.is_none() && state["transport"] != "recording" {
                let candidates = store
                    .takes
                    .iter()
                    .filter(|id| !store.closed_takes.contains(*id))
                    .cloned()
                    .collect::<Vec<_>>();
                for id in candidates {
                    if openfader_audio::read_manifest(checked_dir(&store.root, &id)?)
                        .is_ok_and(|m| m.complete)
                    {
                        store.reconcile(&state, Some(&id))?;
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(io::Error::other)?;
        if let Err(e) = &result {
            self.inner.store.lock().unwrap().last_error = Some(e.to_string());
        }
        result
    }
    /// Register active capture/source identity immediately after Start ACK.
    pub async fn reconcile(&self) -> Value {
        match self.cycle(None).await {
            Ok(()) => json!({"ok":true,"annotations":self.status().await}),
            Err(e) => json!({"ok":false,"error":e.to_string(),"annotations":self.status().await}),
        }
    }
    pub async fn status(&self) -> Value {
        self.inner.store.lock().unwrap().status()
    }
    /// Call after capture Stop acknowledges finalization, before reporting the
    /// outer operation complete. Pending observations remain durable on failure.
    pub async fn flush(&self, take_id: &str) -> Value {
        let result = self.cycle(Some(take_id.into())).await;
        let store = self.inner.store.lock().unwrap();
        let pending = store
            .pending
            .values()
            .filter(|raw| {
                raw["take_id"].as_str() == Some(take_id)
                    || raw["annotation"]["take_id"].as_str() == Some(take_id)
                    || (raw.get("native").is_some() && raw.get("take_id").is_none())
            })
            .count();
        let gap = store.gaps.get(take_id).is_some_and(|g| !g.is_empty());
        let durable = result.is_ok() && pending == 0 && store.fatal.is_none();
        json!({"ok":durable&&!gap,"durable":durable,"segmentation_complete":durable&&!gap,"take_id":take_id,"pending":pending,"gaps":store.gaps.get(take_id),"error":result.err().map(|e|e.to_string()).or_else(||(!durable||gap).then(||"Annotation reconciliation is incomplete; source evidence retained".into())),"annotations":store.status()})
    }
    /// Durability gate for host shutdown. Persisted source gaps are reported
    /// separately so they do not prevent closing a safely finalized recording.
    pub async fn flush_all(&self) -> Value {
        let result = self.cycle(None).await;
        let store = self.inner.store.lock().unwrap();
        let durable = result.is_ok() && store.pending.is_empty() && store.fatal.is_none();
        let complete = durable && store.gaps.values().all(|rows| rows.is_empty());
        json!({"ok":durable,"durable":durable,"segmentation_complete":complete,"pending":store.pending.len(),"gaps":store.gaps,"error":result.err().map(|e|e.to_string()).or_else(||(!durable).then(||"Pending annotation reconciliation prevents safe shutdown".into())),"annotations":store.status()})
    }
    pub async fn request(&self, id: &str, action: &str, args: &Value) -> Value {
        let admitted = annotations::host_monotonic_ns();
        let result = self.request_inner(id, action, args, admitted).await;
        match result {
            Ok(value) => value,
            Err(e) => json!({"ok":false,"request_id":id,"error":e.to_string()}),
        }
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
            "annotate" => &["label", "source", "take_id"],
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
            let event_id = format!("manual:{id}");
            {
                let store = self.inner.store.lock().unwrap();
                if let Some(old) = store.manual.get(&event_id) {
                    if old["args"] != *args {
                        return Err(invalid("Request ID already used with different annotation"));
                    }
                    return Ok(
                        json!({"ok":store.dispositions.get(&event_id).is_none_or(|r|r["disposition"]!="rejected_out_of_range"),"request_id":id,"event_id":event_id,"annotation":old["annotation"],"pending":store.pending.contains_key(&event_id),"duplicate":true,"disposition":store.dispositions.get(&event_id),"applied":store.completed.contains(&event_id)&&store.dispositions.get(&event_id).is_none_or(|r|r["disposition"]!="rejected_out_of_range")}),
                    );
                }
            }
            let state = self.inner.recorder.request(json!({"op":"state"})).await;
            if state["transport"] != "recording" {
                return Err(invalid("Manual markers require an active recording"));
            }
            let take = state["selected_take_id"]
                .as_str()
                .ok_or_else(|| invalid("Active take identity unavailable"))?
                .to_owned();
            if args
                .get("take_id")
                .is_some_and(|v| v.as_str() != Some(&take))
            {
                return Err(invalid("Requested take is not the active recording"));
            }
            let label = args["label"]
                .as_str()
                .ok_or_else(|| invalid("Marker label required"))?;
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
            if label.len() > 65536 {
                return Err(invalid("Marker label too long"));
            }
            let ns = admitted.ok_or_else(|| invalid("Host monotonic clock unavailable"))?;
            let clock: RecordingClock = serde_json::from_value(state["recording_clock"].clone())
                .map_err(|_| invalid("Recording sample-zero clock unavailable"))?;
            let frame = clock.frame_at_monotonic_ns(ns)?;
            let annotation = Annotation {
                event_id: event_id.clone(),
                take_id: clock.take_id,
                frame,
                label: label.into(),
                snapshot_slot: None,
                source: args["source"]
                    .as_str()
                    .unwrap_or("host manual marker")
                    .into(),
                observed_source_timestamp: format!("host action admission monotonic_ns={ns}"),
                observed_source_monotonic_ns: Some(ns),
                clock_authority: format!(
                    "host action admission OS monotonic; {}",
                    clock.clock_authority
                ),
                kind: AnnotationKind::Manual,
            };
            let value = serde_json::to_value(&annotation)?;
            let inner = self.inner.clone();
            let args = args.clone();
            let event = event_id.clone();
            let take_clone = take.clone();
            let persisted = value.clone();
            tokio::task::spawn_blocking(move || {
                let mut store = inner.store.lock().unwrap();
                store.remember_take(&take_clone)?;
                if let Some(old) = store.manual.get(&event) {
                    if old["args"] != args {
                        return Err(invalid("Request ID already used with different annotation"));
                    }
                    return Ok(());
                }
                store.append(
                    json!({"op":"manual","event_id":event,"args":args,"annotation":persisted}),
                )
            })
            .await
            .map_err(io::Error::other)??;
            let _ = self.cycle(None).await;
            let store = self.inner.store.lock().unwrap();
            return Ok(
                json!({"ok":true,"request_id":id,"event_id":event_id,"annotation":store.manual[&event_id]["annotation"],"pending":store.pending.contains_key(&event_id),"durable":true,"annotations":store.status()}),
            );
        }
        let take = args["take_id"]
            .as_str()
            .ok_or_else(|| invalid("take_id required"))?
            .to_owned();
        let root = self.inner.store.lock().unwrap().root.clone();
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
        let transfers = root.join("transfers");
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
    fn torn_wal_is_preserved_and_checksum_corruption_stays_blocked() {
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
            assert!(store.fatal.is_some());
        }
        assert_eq!(std::fs::read(path).unwrap(), prior);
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
        let service = AnnotationService {
            inner: Arc::new(Inner {
                engine: Engine::new(openfader_engine::EngineConfig::default()),
                recorder: Recorder::with_test_mailbox(tx),
                store: Mutex::new(Store::open(root.clone())),
                cycle_gate: tokio::sync::Mutex::new(()),
            }),
        };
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
        let service = AnnotationService {
            inner: Arc::new(Inner {
                engine: Engine::new(openfader_engine::EngineConfig::default()),
                recorder: Recorder::with_test_mailbox(tx),
                store: Mutex::new(store),
                cycle_gate: tokio::sync::Mutex::new(()),
            }),
        };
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
        let service = AnnotationService {
            inner: Arc::new(Inner {
                engine: Engine::new(openfader_engine::EngineConfig::default()),
                recorder: Recorder::with_test_mailbox(tx),
                store: Mutex::new(Store::open(root.clone())),
                cycle_gate: tokio::sync::Mutex::new(()),
            }),
        };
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
