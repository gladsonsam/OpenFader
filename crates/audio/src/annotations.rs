//! Take-scoped durable annotations. Callers supply source time; this module never
//! substitutes poll receipt time or claims a device timestamp from a host clock.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Manual,
    SnapshotChange,
    /// An OpenFader scene was recalled.
    Scene,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    pub event_id: String,
    pub take_id: String,
    pub frame: u64,
    /// Stored verbatim, including empty names and repeated labels.
    pub label: String,
    pub snapshot_slot: Option<u32>,
    pub source: String,
    pub observed_source_timestamp: String,
    #[serde(default)]
    pub observed_source_monotonic_ns: Option<u64>,
    pub clock_authority: String,
    pub kind: AnnotationKind,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrameGap {
    pub start: u64,
    pub end: u64,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct AppendOutcome {
    pub annotation: Annotation,
    pub duplicate: bool,
    pub preserved_torn_tail: Option<PathBuf>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Section {
    pub index: usize,
    pub start_frame: u64,
    pub end_frame: u64,
    pub label: String,
    pub snapshot_slot: Option<u32>,
    pub event_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Record {
    annotation: Annotation,
    checksum: u64,
}
/// A later change of a marker. The marker itself stays in the journal as it was
/// observed, and this is applied when it is read.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnotationEdit {
    pub request_id: String,
    pub event_id: String,
    pub change: AnnotationChange,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationChange {
    Rename(String),
    /// To this frame.
    Move(u64),
    Delete,
    /// Takes the deletion back.
    Restore,
}
#[derive(Serialize, Deserialize)]
struct EditRecord {
    edit: AnnotationEdit,
    checksum: u64,
}
const JOURNAL: &str = "annotations.jsonl";
const EDITS: &str = "annotations-edits.jsonl";
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |a, b| {
        (a ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
struct JournalGuard(File);
impl Drop for JournalGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn lock(dir: &Path) -> io::Result<JournalGuard> {
    journal_lock(dir, false)
}
fn journal_lock(dir: &Path, wait: bool) -> io::Result<JournalGuard> {
    crate::transfer::reject_link(dir)?;
    let path = dir.join("annotations.lock");
    if path.exists() {
        crate::transfer::reject_link(&path)?;
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if wait {
        f.lock()?;
    } else {
        f.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "annotation journal is busy; retry identical event",
            ),
            std::fs::TryLockError::Error(error) => error,
        })?;
    }
    Ok(JournalGuard(f))
}
/// The bytes of a journal, and how many of them are whole lines.
fn read_lines(path: &Path) -> io::Result<(Vec<u8>, usize)> {
    let mut bytes = Vec::new();
    crate::transfer::reject_existing_link(path)?;
    match File::open(path) {
        Ok(mut f) => {
            crate::transfer::reject_link(path)?;
            f.read_to_end(&mut bytes)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let valid_len = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    Ok((bytes, valid_len))
}
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty())
}
fn annotation_of(line: &[u8]) -> io::Result<Annotation> {
    let rec: Record = serde_json::from_slice(line)
        .map_err(|_| invalid("annotation journal corruption; preserve journal and investigate"))?;
    if checksum(&serde_json::to_vec(&rec.annotation)?) != rec.checksum {
        return Err(invalid(
            "annotation checksum mismatch; journal not modified",
        ));
    }
    Ok(rec.annotation)
}
fn edit_of(line: &[u8]) -> io::Result<AnnotationEdit> {
    let row: EditRecord = serde_json::from_slice(line)
        .map_err(|_| invalid("the marker changes of this take are damaged"))?;
    if checksum(&serde_json::to_vec(&row.edit)?) != row.checksum {
        return Err(invalid("the marker changes of this take are damaged"));
    }
    Ok(row.edit)
}
fn load(dir: &Path) -> io::Result<(Vec<Annotation>, Vec<u8>, u64)> {
    let (bytes, valid_len) = read_lines(&dir.join(JOURNAL))?;
    let mut result: Vec<Annotation> = Vec::new();
    for line in lines(&bytes[..valid_len]) {
        let annotation = annotation_of(line)?;
        if result.iter().any(|a| a.event_id == annotation.event_id) {
            return Err(invalid("duplicate event in annotation journal"));
        }
        result.push(annotation);
    }
    Ok((result, bytes[valid_len..].to_vec(), valid_len as u64))
}
fn load_edits(dir: &Path) -> io::Result<(Vec<AnnotationEdit>, Vec<u8>, u64)> {
    let (bytes, valid_len) = read_lines(&dir.join(EDITS))?;
    let mut edits = Vec::new();
    for line in lines(&bytes[..valid_len]) {
        edits.push(edit_of(line)?);
    }
    Ok((edits, bytes[valid_len..].to_vec(), valid_len as u64))
}
/// Add a change once per request. Returns whether it is new.
pub fn append_edit(dir: &Path, edit: AnnotationEdit) -> io::Result<bool> {
    if edit.request_id.is_empty()
        || edit.request_id.len() > 1024
        || edit.event_id.is_empty()
        || edit.event_id.len() > 512
        || matches!(&edit.change, AnnotationChange::Rename(label) if label.len() > 65536)
    {
        return Err(invalid("marker change is not valid"));
    }
    let _guard = journal_lock(dir, true)?;
    let (edits, tail, len) = load_edits(dir)?;
    if let Some(old) = edits.iter().find(|old| old.request_id == edit.request_id) {
        if old != &edit {
            return Err(invalid("request ID already used for another marker change"));
        }
        return Ok(false);
    }
    recover_tail_locked(dir, EDITS, &tail, len)?;
    let row = EditRecord {
        checksum: checksum(&serde_json::to_vec(&edit)?),
        edit,
    };
    append_line(dir, EDITS, &row)?;
    Ok(true)
}
fn append_line(dir: &Path, name: &str, row: &impl Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(row)?;
    bytes.push(b'\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    sync_dir(dir)
}
/// What a take holds about its markers. A line that is not written completely
/// is left out, so this also works while the take is recorded.
pub struct Journal {
    pub annotations: Vec<Annotation>,
    pub edits: Vec<AnnotationEdit>,
    /// Some lines cannot be read and are left out. See [`set_damage_aside`].
    pub damaged: bool,
}
impl Journal {
    pub fn read(dir: &Path) -> io::Result<Self> {
        let mut journal = Self {
            annotations: Vec::new(),
            edits: Vec::new(),
            damaged: false,
        };
        let (bytes, whole) = read_lines(&dir.join(JOURNAL))?;
        for line in lines(&bytes[..whole]) {
            match annotation_of(line) {
                Ok(new) if !journal.holds(&new.event_id) => journal.annotations.push(new),
                _ => journal.damaged = true,
            }
        }
        let (bytes, whole) = read_lines(&dir.join(EDITS))?;
        for line in lines(&bytes[..whole]) {
            match edit_of(line) {
                Ok(edit) => journal.edits.push(edit),
                Err(_) => journal.damaged = true,
            }
        }
        Ok(journal)
    }
    fn holds(&self, event_id: &str) -> bool {
        self.annotations.iter().any(|a| a.event_id == event_id)
    }
}
/// Take the lines that cannot be read out of the journals, so that markers can
/// be added again. The damaged file is kept whole beside them, and the take says
/// that its history has a gap. Returns the number of these lines.
pub fn set_damage_aside(dir: &Path) -> io::Result<usize> {
    let _guard = journal_lock(dir, true)?;
    let mut seen = BTreeSet::new();
    let markers = keep_readable(dir, JOURNAL, |line| {
        annotation_of(line).is_ok_and(|a| seen.insert(a.event_id))
    })?;
    Ok(markers + keep_readable(dir, EDITS, |line| edit_of(line).is_ok())?)
}
fn keep_readable(
    dir: &Path,
    name: &str,
    mut readable: impl FnMut(&[u8]) -> bool,
) -> io::Result<usize> {
    let path = dir.join(name);
    let (bytes, whole) = read_lines(&path)?;
    let mut kept = Vec::with_capacity(bytes.len());
    let mut damaged = 0;
    for line in lines(&bytes[..whole]) {
        if readable(line) {
            kept.extend_from_slice(line);
            kept.push(b'\n');
        } else {
            damaged += 1;
        }
    }
    if damaged == 0 {
        return Ok(0);
    }
    // A half line at the end is looked after when the next one is written.
    kept.extend_from_slice(&bytes[whole..]);
    let mut n = 0u64;
    let mut backup = loop {
        let aside = dir.join(format!("annotations.damaged-{n}.jsonl"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(aside)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    backup.write_all(&bytes)?;
    backup.sync_all()?;
    let gaps = "annotations-source-gaps.jsonl";
    crate::transfer::reject_existing_link(&dir.join(gaps))?;
    let gap = serde_json::json!({"kind":"damaged_markers","reason":"Lines of the marker journal could not be read and were set aside","file":name,"lines":damaged});
    append_line(dir, gaps, &gap)?;
    let staged = dir.join(format!("{name}.tmp"));
    crate::transfer::reject_existing_link(&staged)?;
    let mut file = File::create(&staged)?;
    file.write_all(&kept)?;
    file.sync_all()?;
    drop(file);
    crate::replace_file(&staged, &path)?;
    sync_dir(dir)?;
    Ok(damaged)
}
/// The markers as they are after these changes, in their first order.
pub fn edited(mut annotations: Vec<Annotation>, edits: &[AnnotationEdit]) -> Vec<Annotation> {
    let mut deleted = BTreeSet::new();
    for edit in edits {
        match &edit.change {
            AnnotationChange::Rename(label) => annotations
                .iter_mut()
                .filter(|marker| marker.event_id == edit.event_id)
                .for_each(|marker| marker.label.clone_from(label)),
            AnnotationChange::Move(frame) => annotations
                .iter_mut()
                .filter(|marker| marker.event_id == edit.event_id)
                .for_each(|marker| marker.frame = *frame),
            AnnotationChange::Delete => {
                deleted.insert(edit.event_id.as_str());
            }
            AnnotationChange::Restore => {
                deleted.remove(edit.event_id.as_str());
            }
        }
    }
    annotations.retain(|marker| !deleted.contains(marker.event_id.as_str()));
    annotations
}
/// The take that the markers of this folder name. A copy keeps the first name.
pub fn take_identity(dir: &Path) -> io::Result<String> {
    match read_recording_clock(dir) {
        Ok(clock) => return Ok(clock.take_id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let first = load(dir)?.0.into_iter().next().map(|first| first.take_id);
    first
        .or_else(|| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .ok_or_else(|| invalid("take identity unavailable"))
}
/// The markers with their later changes. A torn tail is reported and stays
/// untouched.
pub fn read_annotations(dir: &Path) -> io::Result<Vec<Annotation>> {
    let _guard = lock(dir)?;
    let (events, tail, _) = load(dir)?;
    if !tail.is_empty() {
        return Err(invalid(
            "torn annotation tail; recover_annotation_tail before reading",
        ));
    }
    Ok(edited(events, &load_edits(dir)?.0))
}
fn recover_tail_locked(
    dir: &Path,
    name: &str,
    tail: &[u8],
    valid_len: u64,
) -> io::Result<Option<PathBuf>> {
    if tail.is_empty() {
        return Ok(None);
    }
    // Never discard bytes. Preserve and fsync an exclusive backup before repair.
    let mut n = 0u64;
    let (path, mut backup) = loop {
        let path = dir.join(format!("annotations.torn-{n}.bin"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => break (path, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    backup.write_all(tail)?;
    backup.sync_all()?;
    sync_dir(dir)?;
    let f = OpenOptions::new().write(true).open(dir.join(name))?;
    f.set_len(valid_len)?;
    f.sync_all()?;
    sync_dir(dir)?;
    Ok(Some(path))
}
pub fn recover_annotation_tail(dir: &Path) -> io::Result<Option<PathBuf>> {
    let _guard = lock(dir)?;
    let (_, tail, len) = load(dir)?;
    recover_tail_locked(dir, JOURNAL, &tail, len)
}
/// Set aside what a crash left half written, of the markers and their changes.
pub(crate) fn recover_tails(dir: &Path) -> io::Result<()> {
    let _guard = journal_lock(dir, true)?;
    let (_, tail, len) = load(dir)?;
    recover_tail_locked(dir, JOURNAL, &tail, len)?;
    let (_, tail, len) = load_edits(dir)?;
    recover_tail_locked(dir, EDITS, &tail, len)?;
    Ok(())
}
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}
/// Append with durable request/event-ID deduplication across host restarts.
/// `recorded_frames` must be confirmed by the recorder, never estimated from a
/// wall clock. Standalone use requires a finalized take. Live use requires the
/// active recorder to hold ownership and pass its current frame count.
pub fn append_annotation(
    dir: &Path,
    annotation: Annotation,
    recorded_frames: u64,
    gaps: &[FrameGap],
    live_recording: bool,
) -> io::Result<AppendOutcome> {
    let _guard = lock(dir)?;
    let manifest = crate::read_manifest(dir)?;
    let (events, tail, len) = load(dir)?;
    if let Some(existing) = events.iter().find(|e| e.event_id == annotation.event_id) {
        if existing != &annotation {
            return Err(invalid("event_id already used with different annotation"));
        }
        if !tail.is_empty() {
            return Err(invalid(
                "torn annotation tail; recover_annotation_tail before retry",
            ));
        }
        return Ok(AppendOutcome {
            annotation,
            duplicate: true,
            preserved_torn_tail: None,
        });
    }
    if annotation.event_id.is_empty()
        || annotation.event_id.len() > 512
        || annotation.source.is_empty()
        || annotation.clock_authority.is_empty()
        || annotation.observed_source_timestamp.is_empty()
        || annotation.label.len() > 65536
    {
        return Err(invalid("annotation requires stable event ID, source, observed source timestamp and clock authority"));
    }
    let persisted_clock = match read_recording_clock(dir) {
        Ok(c) => Some(c),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let identity = persisted_clock
        .as_ref()
        .map(|c| c.take_id.as_str())
        .or_else(|| events.first().map(|e| e.take_id.as_str()))
        .or_else(|| dir.file_name().and_then(|n| n.to_str()));
    if identity != Some(annotation.take_id.as_str()) {
        return Err(invalid("annotation take identity mismatch"));
    }
    if annotation.kind != AnnotationKind::Manual {
        let ns = annotation.observed_source_monotonic_ns.ok_or_else(|| {
            invalid("snapshot event has no source monotonic observation; cannot align to audio")
        })?;
        let clock = persisted_clock
            .ok_or_else(|| invalid("take has no capture clock; cannot align source event"))?;
        if clock.frame_at_monotonic_ns(ns)? != annotation.frame {
            return Err(invalid(
                "source event frame does not match persisted recording clock",
            ));
        }
    }
    if !live_recording && !manifest.complete {
        return Err(invalid(
            "take is not finalized and no active recorder owns this annotation",
        ));
    }
    let limit = if live_recording {
        recorded_frames
    } else {
        manifest.frames
    };
    if annotation.frame >= limit
        || gaps
            .iter()
            .any(|g| annotation.frame >= g.start && annotation.frame < g.end)
    {
        return Err(invalid(
            "annotation outside captured audio or inside an audio gap",
        ));
    }
    let preserved_torn_tail = recover_tail_locked(dir, JOURNAL, &tail, len)?;
    let rec = Record {
        checksum: checksum(&serde_json::to_vec(&annotation)?),
        annotation: annotation.clone(),
    };
    append_line(dir, JOURNAL, &rec)?;
    Ok(AppendOutcome {
        annotation,
        duplicate: false,
        preserved_torn_tail,
    })
}
/// Snapshot changes and scenes always form boundaries: Off/unnamed and repeated
/// labels are retained. A renamed one names its section, a deleted one forms no
/// boundary. Manual annotations do not split sections. Equal-frame changes are
/// ordered by journal order; zero-length sections are omitted.
pub fn sections(dir: &Path) -> io::Result<Vec<Section>> {
    if capture_coverage_uncertain(dir)? {
        return Err(invalid("capture was interrupted or recovered; complete section coverage is unknown; review capture-integrity.jsonl"));
    }
    let gaps = dir.join("annotations-source-gaps.jsonl");
    match std::fs::symlink_metadata(&gaps) {
        Ok(metadata) => {
            crate::transfer::reject_link(&gaps)?;
            if metadata.len() > 0 {
                return Err(invalid("snapshot source history has recorded gaps; complete section segmentation is unavailable; review annotations-source-gaps.jsonl"));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let manifest = crate::read_manifest(dir)?;
    if !manifest.complete {
        return Err(invalid("section export requires a finalized take"));
    }
    let mut events: Vec<_> = read_annotations(dir)?
        .into_iter()
        .filter(|e| e.kind != AnnotationKind::Manual)
        .collect();
    if events.iter().any(|e| e.frame >= manifest.frames) {
        return Err(invalid(
            "annotation exceeds recovered take; section boundaries require review",
        ));
    }
    events.sort_by_key(|e| e.frame);
    let mut result = Vec::new();
    let mut current = Section {
        index: 0,
        start_frame: 0,
        end_frame: manifest.frames,
        label: String::new(),
        snapshot_slot: None,
        event_id: None,
    };
    for event in events {
        if event.frame > current.start_frame {
            current.end_frame = event.frame;
            current.index = result.len();
            result.push(current);
        }
        current = Section {
            index: result.len(),
            start_frame: event.frame,
            end_frame: manifest.frames,
            label: event.label,
            snapshot_slot: event.snapshot_slot,
            event_id: Some(event.event_id),
        };
    }
    if current.start_frame < manifest.frames {
        current.index = result.len();
        result.push(current);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "annotations-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let dir = root.join("take");
        let mut w = crate::TakeWriter::create_with_layout(
            &dir,
            48000,
            3,
            crate::ChannelLayout::new(2).unwrap(),
        )
        .unwrap();
        w.append_interleaved(&[1; 20]).unwrap();
        w.finish().unwrap();
        save_recording_clock(
            &dir,
            &RecordingClock {
                take_id: "take".into(),
                sample_rate: 48000,
                sample0_monotonic_ns: Some(1_000_000_000),
                sample0_unix_ns: Some(2_000_000_000),
                clock_authority: "fixture".into(),
                recorded_frames: 10,
                committed_frames: 10,
                failed: false,
            },
        )
        .unwrap();
        dir
    }
    fn event(id: &str, frame: u64, label: &str) -> Annotation {
        Annotation {
            event_id: id.into(),
            take_id: "take".into(),
            frame,
            label: label.into(),
            snapshot_slot: None,
            source: "manual".into(),
            observed_source_timestamp: "source:123".into(),
            observed_source_monotonic_ns: Some(
                1_000_000_000 + (frame * 1_000_000_000).div_ceil(48000),
            ),
            clock_authority: "explicit_frame".into(),
            kind: AnnotationKind::SnapshotChange,
        }
    }
    #[test]
    fn durable_dedupe_sections_and_torn_tail() {
        let dir = fixture();
        let a = event("a", 2, " Song ");
        assert!(
            !append_annotation(&dir, a.clone(), 0, &[], false)
                .unwrap()
                .duplicate
        );
        assert!(
            append_annotation(&dir, a.clone(), 0, &[], false)
                .unwrap()
                .duplicate
        );
        assert!(append_annotation(&dir, event("a", 3, "changed"), 0, &[], false).is_err());
        append_annotation(&dir, event("b", 5, " Song "), 0, &[], false).unwrap();
        append_annotation(&dir, event("c", 8, ""), 0, &[], false).unwrap();
        let s = sections(&dir).unwrap();
        assert_eq!(
            s.iter()
                .map(|s| (s.start_frame, s.end_frame, s.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, 2, ""), (2, 5, " Song "), (5, 8, " Song "), (8, 10, "")]
        );
        let mut f = OpenOptions::new()
            .append(true)
            .open(dir.join("annotations.jsonl"))
            .unwrap();
        f.write_all(b"{torn").unwrap();
        f.sync_all().unwrap();
        assert!(read_annotations(&dir).is_err());
        let preserved = recover_annotation_tail(&dir).unwrap().unwrap();
        assert_eq!(fs::read(preserved).unwrap(), b"{torn");
        assert_eq!(read_annotations(&dir).unwrap().len(), 3);
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
    #[test]
    fn refuses_gaps_ranges_identity_and_corruption() {
        let dir = fixture();
        assert!(append_annotation(&dir, event("a", 10, "x"), 0, &[], false).is_err());
        assert!(append_annotation(
            &dir,
            event("a", 3, "x"),
            10,
            &[FrameGap { start: 2, end: 4 }],
            true
        )
        .is_err());
        let mut a = event("a", 1, "x");
        a.take_id = "other".into();
        assert!(append_annotation(&dir, a, 0, &[], false).is_err());
        fs::write(dir.join("annotations.jsonl"), b"garbage\n").unwrap();
        assert!(recover_annotation_tail(&dir).is_err());
        assert_eq!(
            fs::read(dir.join("annotations.jsonl")).unwrap(),
            b"garbage\n"
        );
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
    #[test]
    fn explicit_frames_source_clock_and_native_copy_preserve_identity() {
        let dir = fixture();
        let clock = read_recording_clock(&dir).unwrap();
        assert_eq!(clock.committed_frames, 10);
        assert!(clock.frame_at_monotonic_ns(999_999_999).is_err());
        let mut wrong = event("wrong", 2, "x");
        wrong.observed_source_monotonic_ns = Some(1_000_000_000);
        assert!(append_annotation(&dir, wrong, 0, &[], false).is_err());
        let a = event("copy", 2, "Keep / verbatim");
        append_annotation(&dir, a.clone(), 0, &[], false).unwrap();
        let copy = dir.parent().unwrap().join("copied");
        crate::transfer::copy_take(&dir, &copy).unwrap();
        assert_eq!(read_annotations(&copy).unwrap(), vec![a.clone()]);
        assert_eq!(read_recording_clock(&copy).unwrap().take_id, "take");
        assert!(
            append_annotation(&copy, a, 0, &[], false)
                .unwrap()
                .duplicate
        );
        let mut manual = event("manual", 4, "marker");
        manual.kind = AnnotationKind::Manual;
        manual.observed_source_monotonic_ns = None;
        append_annotation(&copy, manual, 0, &[], false).unwrap();
        assert_eq!(sections(&copy).unwrap().len(), 2);
        std::fs::write(
            dir.join("annotations-source-gaps.jsonl"),
            b"{\"reason\":\"disconnected\"}\n",
        )
        .unwrap();
        assert!(sections(&dir).is_err());
        record_capture_failure(&dir, "Interrupted callback fixture", 10).unwrap();
        assert!(read_recording_clock(&dir).unwrap().failed);
        let persisted: RecordingClock =
            serde_json::from_reader(File::open(dir.join("recording-clock.json")).unwrap()).unwrap();
        assert!(persisted.failed);
        assert_eq!(persisted.sample0_monotonic_ns, Some(1_000_000_000));
        let gap_copy = dir.parent().unwrap().join("gap-copy");
        crate::transfer::copy_take(&dir, &gap_copy).unwrap();
        assert!(capture_coverage_uncertain(&gap_copy).unwrap());
        assert!(read_recording_clock(&gap_copy).unwrap().failed);
        crate::transfer::export_range_wav(
            &gap_copy,
            &dir.parent().unwrap().join("recovered-audio.wav"),
            0,
            10,
            &[0],
        )
        .unwrap();
        assert!(sections(&gap_copy).is_err());
        assert!(gap_copy.join("annotations-source-gaps.jsonl").exists());
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}

pub fn host_monotonic_ns() -> Option<u64> {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: ts is a writable timespec and CLOCK_MONOTONIC is an OS clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } != 0 {
            return None;
        }
        u64::try_from(ts.tv_sec)
            .ok()?
            .checked_mul(1_000_000_000)?
            .checked_add(u64::try_from(ts.tv_nsec).ok()?)
    }
    #[cfg(windows)]
    {
        #[link(name = "Kernel32")]
        unsafe extern "system" {
            fn QueryPerformanceCounter(value: *mut i64) -> i32;
            fn QueryPerformanceFrequency(value: *mut i64) -> i32;
        }
        let (mut count, mut frequency) = (0i64, 0i64);
        // SAFETY: both functions write into valid i64 pointers.
        if unsafe { QueryPerformanceCounter(&mut count) } == 0
            || unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
            || frequency <= 0
        {
            return None;
        }
        u64::try_from((u128::try_from(count).ok()? * 1_000_000_000) / frequency as u128).ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Host observation of the callback delivering take frame zero. This is not a
/// physical ADC sample timestamp: driver buffering and callback scheduling add
/// unknown latency. Mapping source ingress times shares that explicit limit.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordingClock {
    pub take_id: String,
    pub sample_rate: u32,
    pub sample0_monotonic_ns: Option<u64>,
    pub sample0_unix_ns: Option<u64>,
    pub clock_authority: String,
    pub recorded_frames: u64,
    #[serde(default)]
    pub committed_frames: u64,
    pub failed: bool,
}
impl RecordingClock {
    pub fn with_committed_frames(mut self, frames: u64) -> Self {
        self.committed_frames = frames;
        self
    }
    /// Map an OS monotonic observation to a candidate frame. Does not clamp to
    /// writer progress; caller must retain a future frame until audio is written.
    pub fn frame_at_monotonic_ns(&self, observed_ns: u64) -> io::Result<u64> {
        let origin = self
            .sample0_monotonic_ns
            .ok_or_else(|| invalid("sample-zero clock unavailable"))?;
        let elapsed = observed_ns
            .checked_sub(origin)
            .ok_or_else(|| invalid("event predates recording sample zero"))?;
        u64::try_from(u128::from(elapsed) * u128::from(self.sample_rate) / 1_000_000_000)
            .map_err(|_| invalid("frame clock overflow"))
    }
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[derive(Default)]
pub(crate) struct SampleClock {
    monotonic_ns: std::sync::atomic::AtomicU64,
    unix_ns: std::sync::atomic::AtomicU64,
    ready: std::sync::atomic::AtomicBool,
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl SampleClock {
    pub(crate) fn observe_first_frame(&self) {
        use std::sync::atomic::Ordering;
        if self.ready.load(Ordering::Relaxed) {
            return;
        }
        let monotonic = host_monotonic_ns().unwrap_or(0);
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        self.monotonic_ns.store(monotonic, Ordering::Relaxed);
        self.unix_ns.store(unix, Ordering::Relaxed);
        self.ready.store(true, Ordering::Release);
    }
    pub(crate) fn snapshot(
        &self,
        take_id: String,
        sample_rate: u32,
        recorded_frames: u64,
        failed: bool,
    ) -> RecordingClock {
        use std::sync::atomic::Ordering;
        let ready = self.ready.load(Ordering::Acquire);
        RecordingClock { take_id,sample_rate,recorded_frames,committed_frames:0,failed,
            sample0_monotonic_ns: ready.then(||self.monotonic_ns.load(Ordering::Relaxed)).filter(|n|*n!=0),
            sample0_unix_ns: ready.then(||self.unix_ns.load(Ordering::Relaxed)).filter(|n|*n!=0),
            clock_authority:"host_capture_callback_first_recorded_frame_observation; OS monotonic and host UTC; not device sample time; driver buffering latency unknown".into() }
    }
}
/// Persist the callback clock once. Failure is reported rather than silently
/// presenting an unanchored take as synchronized.
pub(crate) fn save_recording_clock(dir: &Path, clock: &RecordingClock) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("recording-clock.json"))?;
    serde_json::to_writer_pretty(&mut f, clock)?;
    f.sync_all()?;
    sync_dir(dir)
}
pub fn read_recording_clock(dir: &Path) -> io::Result<RecordingClock> {
    let path = dir.join("recording-clock.json");
    crate::transfer::reject_link(&path)?;
    let mut clock: RecordingClock = serde_json::from_reader(File::open(path)?)?;
    clock.failed |= capture_coverage_uncertain(dir)?;
    let manifest = crate::read_manifest(dir)?;
    if clock.sample_rate != manifest.sample_rate {
        return Err(invalid("capture clock sample rate differs from take"));
    }
    if manifest.complete {
        clock.recorded_frames = manifest.frames;
        clock.committed_frames = manifest.frames;
    }
    Ok(clock)
}

/// Native take copies preserve the original annotation identity and recovery
/// evidence. A corrupt/torn journal blocks copy rather than silently losing it.
pub(crate) fn copy_sidecars(source: &Path, destination: &Path) -> io::Result<()> {
    let _guard = lock(source)?;
    let (_, tail, _) = load(source)?;
    if !tail.is_empty() {
        return Err(invalid(
            "torn annotation journal requires recovery before copy",
        ));
    }
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == JOURNAL
            || name == EDITS
            || name == "annotations-source-gaps.jsonl"
            || name == "capture-integrity.jsonl"
            || name == "recording-clock.json"
            || (name.starts_with("annotations.torn-") && name.ends_with(".bin"))
            || (name.starts_with("annotations.damaged-") && name.ends_with(".jsonl"))
        {
            crate::transfer::reject_link(&entry.path())?;
            let target = destination.join(name);
            let mut input = File::open(entry.path())?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
        }
    }
    sync_dir(destination)
}

/// Any terminal failure or recovery evidence makes source segmentation
/// uncertain, even if no native snapshot event was observed during the failure.
pub fn capture_coverage_uncertain(dir: &Path) -> io::Result<bool> {
    let path = dir.join("capture-integrity.jsonl");
    match std::fs::symlink_metadata(&path) {
        Ok(m) => {
            crate::transfer::reject_link(&path)?;
            Ok(m.len() > 0)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
/// Persist terminal capture/recovery uncertainty without changing raw audio or
/// preventing explicit WAV/native export. The sample-zero anchor remains
/// intact; its failed flag is atomically updated after the terminal journal is
/// durable. read_recording_clock also merges that journal after a torn update.
pub fn record_capture_failure(
    dir: &Path,
    reason: &str,
    known_complete_frames: u64,
) -> io::Result<()> {
    let _guard = journal_lock(dir, true)?;
    let row = serde_json::json!({"schema":1,"kind":"capture_interrupted_or_recovered","reason":reason,"known_complete_frames":known_complete_frames,"coverage":"unknown beyond durable captured audio; complete source segmentation unavailable"});
    let mut bytes = serde_json::to_vec(&row)?;
    bytes.push(b'\n');
    for name in ["capture-integrity.jsonl", "annotations-source-gaps.jsonl"] {
        let path = dir.join(name);
        crate::transfer::reject_existing_link(&path)?;
        let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    sync_dir(dir)?;
    let clock_path = dir.join("recording-clock.json");
    if clock_path.symlink_metadata().is_ok() {
        crate::transfer::reject_link(&clock_path)?;
        let mut clock: RecordingClock = serde_json::from_reader(File::open(&clock_path)?)?;
        if !clock.failed {
            clock.failed = true;
            static NEXT_FAILURE: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let staged = loop {
                let candidate = dir.join(format!(
                    "recording-clock.failure-{}-{}.tmp",
                    std::process::id(),
                    NEXT_FAILURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                ));
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&candidate)
                {
                    Ok(mut f) => {
                        serde_json::to_writer_pretty(&mut f, &clock)?;
                        f.sync_all()?;
                        break candidate;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            };
            crate::replace_file(&staged, &clock_path)?;
            sync_dir(dir)?;
        }
    }
    Ok(())
}
