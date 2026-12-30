//! Durable multichannel take storage and desktop recorder service.

pub mod annotations;
pub mod capture_mapping;
pub mod mix_player;
pub use capture_mapping::{
    resolve_playback_mapping, save_playback_sources, take_capture_sources, take_playback_sources,
    validate_capture_sources,
};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod monitor;
pub mod process_supervisor;
pub mod transfer;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub input_channels: u16,
    pub output_channels: u16,
    pub sample_rate: u32,
}

/// How much more can be stored where `path` is.
#[cfg(unix)]
pub fn available_storage_bytes(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: path is NUL terminated and info points to valid writable storage.
    if unsafe { libc::statvfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs initialized info on the successful call above.
    let info = unsafe { info.assume_init() };
    Ok(u64::try_from(u128::from(info.f_bavail) * u128::from(info.f_frsize)).unwrap_or(u64::MAX))
}
/// How much more can be stored where `path` is.
#[cfg(windows)]
pub fn available_storage_bytes(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    // SAFETY: path is NUL terminated; available is writable, other outputs optional.
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}
/// How much more can be stored where `path` is.
#[cfg(not(any(unix, windows)))]
pub fn available_storage_bytes(_: &Path) -> io::Result<u64> {
    Err(io::Error::other(
        "Available storage is unsupported on this platform",
    ))
}

// An explicit 18-channel storage fixture; production layouts come from the device.
#[cfg(test)]
const CHANNELS: usize = 18;
/// Said when the folder for new takes cannot be used.
pub const FOLDER_GONE: &str =
    "The recordings folder is not there. Connect its disk or choose another folder.";
pub const FOLDER_READ_ONLY: &str = "OpenFader may not write to the recordings folder.";

/// The first of `folders` that holds the take `id`. Without one the first of
/// all, where new takes go.
pub fn folder_of<'a>(folders: &'a [std::path::PathBuf], id: &str) -> &'a Path {
    folders
        .iter()
        .find(|folder| folder.join(id).symlink_metadata().is_ok())
        .or(folders.first())
        .map_or(Path::new(""), |folder| folder.as_path())
}

/// The takes in all `folders` that can be looked into.
pub fn takes_in(folders: &[std::path::PathBuf]) -> io::Result<Vec<(String, TakeManifest)>> {
    let mut out: Vec<(String, TakeManifest)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let (mut read, mut failed) = (false, None);
    for folder in folders {
        // A folder on a disk that is not connected does not hide the others.
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) => {
                failed = Some(e);
                continue;
            }
        };
        read = true;
        for e in entries {
            // One that is just being removed does not hide the others.
            let Ok(e) = e else { continue };
            if e.file_type().is_ok_and(|kind| kind.is_dir()) {
                let id = e.file_name().to_string_lossy().into_owned();
                // Of two with one name, the one in the first folder is used.
                if !seen.insert(id.clone()) {
                    continue;
                }
                if let Ok(m) = read_manifest(e.path()) {
                    out.push((id, m));
                }
            }
        }
    }
    match failed {
        Some(e) if !read => Err(e),
        _ => Ok(out),
    }
}

/// Normalize an optional output mask against the selected device layout.
pub fn playback_output_mask(mask: Option<Vec<bool>>, channels: u16) -> std::io::Result<Vec<bool>> {
    ChannelLayout::new(channels)?;
    let mask = mask.unwrap_or_default();
    if mask.is_empty() {
        return Ok(vec![true; usize::from(channels)]);
    }
    if mask.len() != usize::from(channels) {
        return Err(std::io::Error::other(
            "output mask length differs from device outputs",
        ));
    }
    Ok(mask)
}

/// Hold while a playback helper can open or emit audio. A recovering host must
/// acquire this same per-recorder lock before treating old output as stopped.
pub fn playback_guard(root: &std::path::Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("playback.lock"))?;
    file.try_lock().map_err(std::io::Error::other)?;
    Ok(file)
}

#[cfg(test)]
mod mask_defaults_tests {
    use super::playback_output_mask;
    #[test]
    fn masks_follow_actual_output_layout() {
        for channels in [16, 18, 32] {
            let expected = vec![true; usize::from(channels)];
            assert_eq!(playback_output_mask(None, channels).unwrap(), expected);
            assert_eq!(
                playback_output_mask(Some(vec![]), channels).unwrap(),
                expected
            );
            let supplied = vec![false; usize::from(channels)];
            assert_eq!(
                playback_output_mask(Some(supplied.clone()), channels).unwrap(),
                supplied
            );
            assert!(playback_output_mask(Some(vec![true; 3]), channels).is_err());
        }
        assert!(playback_output_mask(None, 0).is_err());
    }
}
#[cfg(test)]
const FRAME_BYTES: u64 = CHANNELS as u64 * 3;
pub const MAX_CHANNELS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelLayout(u16);
impl ChannelLayout {
    pub fn new(channels: u16) -> io::Result<Self> {
        if channels == 0 || channels as usize > MAX_CHANNELS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid channel count",
            ));
        }
        Ok(Self(channels))
    }
    pub fn channels(self) -> u16 {
        self.0
    }
    fn frame_bytes(self) -> u64 {
        u64::from(self.0) * 3
    }
    /// Largest segment that keeps a 44-byte RIFF header within 32-bit sizes.
    fn max_segment_frames(self) -> u64 {
        (u64::from(u32::MAX) - 36) / self.frame_bytes()
    }
}
const HEADER_BYTES: u64 = 44;

/// Sign-extend one little-endian 24-bit PCM sample.
#[inline]
fn pcm24_sample(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 0x80 != 0 { 0xff } else { 0 }])
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Segment {
    pub file: String,
    pub start_frame: u64,
    pub frames: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TakeManifest {
    pub version: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub complete: bool,
    pub segments: Vec<Segment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channel_names: Vec<String>,
    #[serde(flatten)]
    pub metadata: std::collections::BTreeMap<String, serde_json::Value>,
}

/// Validate and normalize an optional user-facing take name.
pub fn validate_take_name(name: &str) -> io::Result<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 512
        || name.chars().count() > 120
        || name.chars().any(char::is_control)
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "take name must contain 1 to 120 characters and at most 512 bytes, without control characters"));
    }
    Ok(name)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn header(
    file: &mut (impl Write + Seek),
    rate: u32,
    frames: u64,
    layout: ChannelLayout,
) -> io::Result<()> {
    let size = frames
        .checked_mul(layout.frame_bytes())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| invalid("WAV segment too large"))?;
    let riff = size
        .checked_add(36)
        .ok_or_else(|| invalid("WAV segment too large"))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(b"RIFF")?;
    file.write_all(&riff.to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&layout.channels().to_le_bytes())?;
    file.write_all(&rate.to_le_bytes())?;
    let byte_rate = rate
        .checked_mul(layout.frame_bytes() as u32)
        .ok_or_else(|| invalid("sample rate too large"))?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&(layout.frame_bytes() as u16).to_le_bytes())?;
    file.write_all(&24u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&size.to_le_bytes())?;
    Ok(())
}
/// Puts a finished file or folder in its place, over an older file. A virus
/// scanner can hold either for a moment, and Windows refuses it meanwhile.
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    for _ in 0..40 {
        // Access denied, sharing violation and lock violation.
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            done => return done,
        }
    }
    fs::rename(from, to)
}
fn publish(dir: &Path, manifest: &TakeManifest) -> io::Result<()> {
    let tmp = dir.join("manifest.tmp");
    let mut f = File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut f, manifest).map_err(io::Error::other)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    drop(f);
    replace_file(&tmp, &dir.join("manifest.json"))?;
    // Directory sync is available on Unix; Windows does not permit opening a directory as a File.
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}
/// Held by the process that writes a take, until its last file is closed. The
/// host can end earlier, and nothing else may change the take meanwhile.
pub(crate) struct RecordingLock {
    path: PathBuf,
    _file: File,
}
impl Drop for RecordingLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
const RECORDING_LOCK: &str = "recording.lock";
pub(crate) fn lock_recording(dir: &Path) -> io::Result<RecordingLock> {
    let path = dir.join(RECORDING_LOCK);
    transfer::reject_existing_link(&path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "This take is still being saved. Try again in a moment.",
        ),
        fs::TryLockError::Error(e) => e,
    })?;
    Ok(RecordingLock { path, _file: file })
}

/// What a take can hold before its first audio frame.
const WITHOUT_AUDIO: [&str; 7] = [
    RECORDING_LOCK,
    "manifest.tmp",
    "annotations.lock",
    "capture-integrity.jsonl",
    "annotations-source-gaps.jsonl",
    "annotations-edits.jsonl",
    // Last, so that a folder that cannot be emptied still shows as a take.
    "manifest.json",
];
/// Remove the folder of a take that could not start. Only for a folder that
/// the caller has just made. It stays as it is when it holds audio, a link or
/// anything else that a start does not write.
pub fn discard_unstarted(dir: &Path) -> io::Result<()> {
    transfer::reject_link(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let known =
            live_waveform::owns(&name) || WITHOUT_AUDIO.iter().any(|expected| name == *expected);
        if !known || !entry.file_type()?.is_file() {
            return Err(invalid("the take holds more than an unstarted recording"));
        }
        transfer::reject_link(&entry.path())?;
    }
    live_waveform::discard(dir);
    for name in WITHOUT_AUDIO {
        match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // Fails when something was added meanwhile.
    fs::remove_dir(dir)
}
pub fn read_manifest(dir: impl AsRef<Path>) -> io::Result<TakeManifest> {
    let file = File::open(dir.as_ref().join("manifest.json"))?;
    let manifest: TakeManifest =
        serde_json::from_reader(io::BufReader::new(file)).map_err(io::Error::other)?;
    validate(&manifest)?;
    Ok(manifest)
}
fn validate(m: &TakeManifest) -> io::Result<()> {
    if m.version != 1 || ChannelLayout::new(m.channels).is_err() || m.sample_rate == 0 {
        return Err(invalid("unsupported take manifest"));
    }
    if !m.channel_names.is_empty() && m.channel_names.len() != usize::from(m.channels) {
        return Err(invalid("invalid channel names"));
    }
    let mut frame = 0u64;
    for (i, s) in m.segments.iter().enumerate() {
        if s.file != format!("segment-{i:06}.wav")
            || s.start_frame != frame
            || s.frames == 0
            || s.frames > ChannelLayout(m.channels).max_segment_frames()
        {
            return Err(invalid("invalid segment"));
        }
        frame = frame
            .checked_add(s.frames)
            .ok_or_else(|| invalid("frame overflow"))?;
    }
    if frame != m.frames {
        return Err(invalid("invalid frame count"));
    }
    Ok(())
}
pub struct TakeWriter {
    dir: PathBuf,
    manifest: TakeManifest,
    limit: u64,
    file: Option<BufWriter<File>>,
}
/// Validate explicit user-provided labels for the selected input layout.
pub fn validate_channel_names(names: Option<&[String]>, channels: u16) -> io::Result<Vec<String>> {
    let Some(names) = names else {
        return Ok(Vec::new());
    };
    if names.len() != usize::from(channels) {
        return Err(invalid(
            "channel_names length must match the selected input count",
        ));
    }
    names
        .iter()
        .map(|name| validate_take_name(name).map(str::to_owned))
        .collect()
}

impl TakeWriter {
    /// Create a take with the caller's explicit device or imported channel layout.
    ///
    /// # Errors
    /// Returns an error for an invalid rate or segment size, an existing take,
    /// or a failure to create and durably publish its initial manifest.
    pub fn create(
        dir: impl AsRef<Path>,
        sample_rate: u32,
        segment_frames: u64,
        layout: ChannelLayout,
    ) -> io::Result<Self> {
        Self::create_with_layout(dir, sample_rate, segment_frames, layout)
    }
    pub fn create_with_layout(
        dir: impl AsRef<Path>,
        sample_rate: u32,
        segment_frames: u64,
        layout: ChannelLayout,
    ) -> io::Result<Self> {
        Self::create_with_layout_name_and_channels(
            dir,
            sample_rate,
            segment_frames,
            layout,
            None,
            None,
        )
    }
    pub fn create_with_layout_name_and_channels(
        dir: impl AsRef<Path>,
        sample_rate: u32,
        segment_frames: u64,
        layout: ChannelLayout,
        name: Option<&str>,
        channel_names: Option<&[String]>,
    ) -> io::Result<Self> {
        let channel_names = validate_channel_names(channel_names, layout.channels())?;
        let name = name.map(validate_take_name).transpose()?;
        if sample_rate == 0
            || sample_rate
                .checked_mul(layout.frame_bytes() as u32)
                .is_none()
            || segment_frames == 0
            || segment_frames > layout.max_segment_frames()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid rate or segment size",
            ));
        }
        let dir = dir.as_ref().to_owned();
        fs::create_dir(&dir)?;
        let manifest = TakeManifest {
            version: 1,
            sample_rate,
            channels: layout.channels(),
            frames: 0,
            complete: false,
            segments: vec![],
            channel_names,
            metadata: name
                .map(|name| {
                    [(
                        "name".to_owned(),
                        serde_json::Value::String(name.to_owned()),
                    )]
                    .into_iter()
                    .collect()
                })
                .unwrap_or_default(),
        };
        if let Err(e) = publish(&dir, &manifest) {
            let _ = discard_unstarted(&dir);
            return Err(e);
        }
        Ok(Self {
            dir,
            manifest,
            limit: segment_frames,
            file: None,
        })
    }
    pub fn append_interleaved(&mut self, samples: &[i32]) -> io::Result<()> {
        let channels = self.manifest.channels as usize;
        if !samples.len().is_multiple_of(channels)
            || samples
                .iter()
                .any(|&v| !(-8_388_608..=8_388_607).contains(&v))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected complete 24-bit frames",
            ));
        }
        for frame in samples.chunks_exact(channels) {
            if self.file.is_none() {
                let name = format!("segment-{:06}.wav", self.manifest.segments.len());
                let mut f = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(self.dir.join(&name))?;
                header(
                    &mut f,
                    self.manifest.sample_rate,
                    0,
                    ChannelLayout(self.manifest.channels),
                )?;
                self.manifest.segments.push(Segment {
                    file: name,
                    start_frame: self.manifest.frames,
                    frames: 0,
                });
                self.file = Some(BufWriter::with_capacity(64 * 1024, f));
            }
            let f = self.file.as_mut().unwrap();
            let mut bytes = [0u8; MAX_CHANNELS * 3];
            for (sample, out) in frame.iter().zip(bytes.as_chunks_mut::<3>().0.iter_mut()) {
                out.copy_from_slice(&sample.to_le_bytes()[..3]);
            }
            f.write_all(&bytes[..channels * 3])?;
            let seg = self.manifest.segments.last_mut().unwrap();
            seg.frames += 1;
            self.manifest.frames += 1;
            if seg.frames == self.limit {
                self.checkpoint()?;
                self.file = None;
            }
        }
        Ok(())
    }
    /// Flush and atomically publish the current complete frames.
    pub fn checkpoint(&mut self) -> io::Result<()> {
        if let Some(f) = &mut self.file {
            let frames = self.manifest.segments.last().unwrap().frames;
            header(
                f,
                self.manifest.sample_rate,
                frames,
                ChannelLayout(self.manifest.channels),
            )?;
            f.flush()?;
            f.get_ref().sync_all()?;
            f.seek(SeekFrom::End(0))?;
        }
        publish(&self.dir, &self.manifest)
    }
    /// What the interface delivered. The file is 24-bit whatever that was.
    /// Written with the next publish of the manifest.
    pub fn note_capture_format(&mut self, format: &str) {
        self.manifest
            .metadata
            .insert("capture_sample_format".into(), format.into());
    }
    /// Persist capture provenance before the first audio frame is committed.
    pub fn set_capture_sources(&mut self, sources: &[String]) -> io::Result<()> {
        validate_capture_sources(sources, self.manifest.channels)?;
        if sources.is_empty() {
            self.manifest.metadata.remove("capture_sources");
        } else {
            self.manifest
                .metadata
                .insert("capture_sources".into(), serde_json::to_value(sources)?);
        }
        publish(&self.dir, &self.manifest)
    }
    pub fn finish(mut self) -> io::Result<TakeManifest> {
        self.checkpoint()?;
        self.manifest.complete = true;
        publish(&self.dir, &self.manifest)?;
        Ok(self.manifest)
    }
}
/// Save every take that was cut short, because the program or the computer
/// ended. Returns how many were saved, and whether some are left: one that is
/// still being written is not touched. `root` holds the lock of the playback.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub fn save_interrupted(
    root: &Path,
    folders: Vec<std::path::PathBuf>,
) -> io::Result<(usize, bool)> {
    let mut service = RecorderService::new(root)?;
    service.set_take_folders(folders)?;
    let (mut saved, mut left) = (0, false);
    for (id, manifest) in service.takes()? {
        if manifest.complete || manifest.frames == 0 || id.starts_with('.') {
            continue;
        }
        match service.recover_take(&id) {
            Ok(_) => saved += 1,
            Err(e) => {
                left = true;
                eprintln!("take {id} was not saved by itself: {e}");
            }
        }
    }
    Ok((saved, left))
}
/// Restore only bytes committed in the manifest; never invent missing samples.
pub fn recover(dir: impl AsRef<Path>) -> io::Result<TakeManifest> {
    let dir = dir.as_ref();
    let mut m = read_manifest(dir)?;
    if m.complete {
        return Ok(m);
    }
    if m.frames == 0 {
        // An interruption before the first checkpoint can leave a real
        // segment on disk. Never remove it to finalize an empty recording.
        return Err(invalid(
            "No checkpointed audio. Original files left intact.",
        ));
    }
    // Write terminal uncertainty before changing any checkpointed audio. A
    // recovered take is playable/exportable, but cannot certify full coverage.
    annotations::record_capture_failure(dir,"Interrupted take recovered from durable checkpoint; prior callback/annotation coverage cannot be certified",m.frames)?;
    // Preflight every file before truncating any. A crash can leave RIFF
    // and data lengths ahead of the manifest, but the PCM layout and rate
    // must still be those of the original recording.
    let layout = ChannelLayout(m.channels);
    let mut canonical = io::Cursor::new([0_u8; HEADER_BYTES as usize]);
    header(&mut canonical, m.sample_rate, 0, layout)?;
    let canonical = canonical.into_inner();
    let checked = |s: &Segment| -> io::Result<(File, u64)> {
        let path = dir.join(&s.file);
        transfer::reject_link(&path)?;
        let mut f = OpenOptions::new().read(true).write(true).open(path)?;
        let metadata = f.metadata()?;
        let expected = HEADER_BYTES + s.frames * layout.frame_bytes();
        if !metadata.is_file() || metadata.len() < expected {
            return Err(invalid("segment shorter than checkpoint"));
        }
        let mut actual = [0_u8; HEADER_BYTES as usize];
        f.read_exact(&mut actual)?;
        if actual[..4] != canonical[..4] || actual[8..40] != canonical[8..40] {
            return Err(invalid("WAV layout differs from checkpoint"));
        }
        Ok((f, expected))
    };
    for s in &m.segments {
        checked(s)?;
    }
    // Recheck the handle actually being repaired without holding every
    // segment of a long recording open at once.
    for s in &m.segments {
        let (mut f, expected) = checked(s)?;
        f.set_len(expected)?;
        header(&mut f, m.sample_rate, s.frames, layout)?;
        f.sync_all()?;
    }
    // Remove only segment files generated by this crate beyond the checkpoint.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(n) = name
            .strip_prefix("segment-")
            .and_then(|x| x.strip_suffix(".wav"))
        {
            if n.len() == 6
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.parse::<usize>().is_ok_and(|i| i >= m.segments.len())
            {
                fs::remove_file(entry.path())?;
            }
        }
    }
    m.complete = false;
    publish(dir, &m)?;
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    fn path() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "openfader-audio-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }
    #[test]
    fn variable_layout_storage_and_recovery() {
        for channels in [16u16, 18, 32] {
            let root = path();
            fs::create_dir(&root).unwrap();
            let dir = root.join("take");
            let layout = ChannelLayout::new(channels).unwrap();
            let mut w = TakeWriter::create_with_layout(&dir, 48_000, 3, layout).unwrap();
            assert!(w
                .append_interleaved(&vec![0; channels as usize - 1])
                .is_err());
            w.append_interleaved(&vec![123; channels as usize * 2])
                .unwrap();
            w.checkpoint().unwrap();
            drop(w);
            assert_eq!(recover(&dir).unwrap().frames, 2);
            let mut manifest = read_manifest(&dir).unwrap();
            manifest.complete = true;
            publish(&dir, &manifest).unwrap();
            assert_eq!(
                inspect_take(&root, "take").unwrap()["channels"]
                    .as_array()
                    .unwrap()
                    .len(),
                channels as usize
            );
            assert_eq!(
                waveform_peaks(&root, "take", 0, 2, 1).unwrap().len(),
                channels as usize
            );
            fs::remove_dir_all(root).unwrap();
        }
        assert!(ChannelLayout::new(0).is_err());
        assert!(ChannelLayout::new(65).is_err());
    }
    #[test]
    fn segments_keep_channel_frames_together() {
        let dir = path();
        let mut w = TakeWriter::create(
            &dir,
            48_000,
            2,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        let samples: Vec<i32> = (0..CHANNELS * 5).map(|i| i as i32 - 45).collect();
        w.append_interleaved(&samples).unwrap();
        let m = w.finish().unwrap();
        assert_eq!(
            m.segments
                .iter()
                .map(|s| (s.start_frame, s.frames))
                .collect::<Vec<_>>(),
            vec![(0, 2), (2, 2), (4, 1)]
        );
        let data = fs::read(dir.join(&m.segments[0].file)).unwrap();
        assert_eq!(data.len(), 44 + 2 * CHANNELS * 3);
        assert_eq!(&data[44..47], &(-45i32).to_le_bytes()[..3]);
        assert_eq!(read_manifest(&dir).unwrap(), m);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn recovery_discards_uncheckpointed_frames_and_segments() {
        let dir = path();
        let mut w = TakeWriter::create(
            &dir,
            48_000,
            3,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        w.append_interleaved(&[1; CHANNELS * 2]).unwrap();
        w.checkpoint().unwrap();
        w.append_interleaved(&[2; CHANNELS * 2]).unwrap();
        drop(w);
        let m = recover(&dir).unwrap();
        // Filling the first segment automatically checkpoints three frames.
        assert_eq!(m.frames, 3);
        assert!(!m.complete);
        assert_eq!(
            fs::metadata(dir.join("segment-000000.wav")).unwrap().len(),
            44 + 3 * FRAME_BYTES
        );
        assert!(!dir.join("segment-000001.wav").exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_incomplete_or_out_of_range_frames() {
        let dir = path();
        let mut w = TakeWriter::create(
            &dir,
            48_000,
            5,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        assert!(w.append_interleaved(&[0]).is_err());
        assert!(w.append_interleaved(&[8_388_608; CHANNELS]).is_err());
        assert_eq!(w.finish().unwrap().frames, 0);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod insert_guard;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod live_insert;
#[cfg(target_os = "macos")]
mod macos_devices;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[doc(hidden)]
pub use live_insert::{BareInput, BareInsert, BareOutput};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use live_insert::{InsertRequest, InsertReturn, InsertStatus, InsertSwitch};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod plugin_links;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod plugin_playback;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[doc(hidden)]
pub use plugin_playback::BarePlayback;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod service;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[doc(hidden)]
pub use service::BareCapture;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use service::{CaptureWarning, RecorderService, RecorderStatus};

fn check_take_id(id: &str) -> io::Result<()> {
    // On Windows a colon can name another disk.
    let elsewhere = id.contains(['/', '\\']) || (cfg!(windows) && id.contains(':'));
    if id.is_empty() || id == "." || id == ".." || elsewhere {
        return Err(invalid("invalid take ID"));
    }
    Ok(())
}
/// The most audio that one request reads.
const MAX_PCM_FRAMES: u64 = 1_000_000;

/// Validate a waveform request and return its frame length.
fn waveform_range(id: &str, start: u64, end: u64, buckets: usize) -> io::Result<u64> {
    check_take_id(id)?;
    let length = end
        .checked_sub(start)
        .ok_or_else(|| invalid("invalid range"))?;
    if length == 0 || buckets == 0 || buckets > 2048 || buckets as u64 > length {
        return Err(invalid("invalid waveform range or resolution"));
    }
    Ok(length)
}

/// Read a bounded interval of a completed take and aggregate real PCM extrema.
pub fn waveform_peaks(
    root: &Path,
    id: &str,
    start: u64,
    end: u64,
    buckets: usize,
) -> io::Result<Vec<Vec<[f32; 2]>>> {
    if waveform_range(id, start, end, buckets)? > MAX_PCM_FRAMES {
        return Err(invalid("invalid waveform range or resolution"));
    }
    let dir = root.join(id);
    let manifest = read_manifest(&dir)?;
    if !manifest.complete || end > manifest.frames {
        return Err(invalid("take incomplete or waveform range exceeds take"));
    }
    let mut result = vec![vec![[1.0f32, -1.0f32]; buckets]; manifest.channels as usize];
    fold_pcm(&dir, &manifest, (start, end), (start, end), &mut result)?;
    Ok(result)
}

/// Add the audio of `part` to the buckets that divide `range`.
fn fold_pcm(
    dir: &Path,
    manifest: &TakeManifest,
    part: (u64, u64),
    range: (u64, u64),
    result: &mut [Vec<[f32; 2]>],
) -> io::Result<()> {
    let (start, length) = (range.0, range.1 - range.0);
    let buckets = result.first().map_or(0, Vec::len) as u64;
    let channels = manifest.channels as usize;
    let frame_bytes = channels as u64 * 3;
    for segment in &manifest.segments {
        let lo = part.0.max(segment.start_frame);
        let hi = part.1.min(segment.start_frame + segment.frames);
        if lo >= hi {
            continue;
        }
        let mut file =
            io::BufReader::with_capacity(64 * 1024, File::open(dir.join(&segment.file))?);
        file.seek(SeekFrom::Start(
            HEADER_BYTES + (lo - segment.start_frame) * frame_bytes,
        ))?;
        let mut bytes = vec![0u8; channels * 3];
        for frame in lo..hi {
            file.read_exact(&mut bytes)?;
            // The inverse of floor(bucket * length / buckets).
            let bucket = (((frame - start + 1) * buckets - 1) / length) as usize;
            for (channel, sample) in bytes.as_chunks::<3>().0.iter().enumerate() {
                let value = pcm24_sample(sample) as f32 / 8_388_608.0;
                result[channel][bucket][0] = result[channel][bucket][0].min(value);
                result[channel][bucket][1] = result[channel][bucket][1].max(value);
            }
        }
    }
    Ok(())
}

mod live_waveform;

pub struct WaveformPreview {
    pub start_frame: u64,
    pub end_frame: u64,
    pub buckets: usize,
    pub complete: bool,
    pub channels: Vec<Vec<[f32; 2]>>,
}

/// The extrema of a take. Wide ranges come from the small files beside it and
/// narrow ones from its audio. While a take is recorded, or while the extrema
/// of an older one are made, the end is the last published full bin and
/// `complete` is false: never fabricated future audio.
pub fn waveform_preview(
    root: &Path,
    id: &str,
    start: u64,
    end: u64,
    buckets: usize,
) -> io::Result<WaveformPreview> {
    waveform_range(id, start, end, buckets)?;
    let manifest = read_manifest(root.join(id))?;
    if !manifest.complete {
        return live_waveform::read(&root.join(id), &manifest, start, end, buckets);
    }
    if end > manifest.frames {
        return Err(invalid("take incomplete or waveform range exceeds take"));
    }
    let dir = root.join(id);
    let wide =
        live_waveform::finished(&dir, &manifest, (start, end), buckets, |from, to, sums| {
            fold_pcm(&dir, &manifest, (from, to), (start, end), sums)
        })?;
    if let Some(preview) = wide {
        return Ok(preview);
    }
    Ok(WaveformPreview {
        start_frame: start,
        end_frame: end,
        buckets,
        complete: true,
        channels: waveform_peaks(root, id, start, end, buckets)?,
    })
}

/// Inspect WAV headers and a bounded initial interval without exposing samples.
pub fn inspect_take(root: &Path, id: &str) -> io::Result<serde_json::Value> {
    use std::io::BufReader;
    check_take_id(id)?;
    let dir = root.join(id);
    let manifest = read_manifest(&dir)?;
    if !manifest.complete || manifest.frames == 0 {
        return Err(invalid("take incomplete or empty"));
    }
    let end = manifest.frames.min(1_000_000);
    let mut headers = Vec::new();
    let channels = manifest.channels as usize;
    let frame_bytes = channels as u64 * 3;
    let mut min = vec![1.0f64; channels];
    let mut max = vec![-1.0f64; channels];
    let mut squares = vec![0.0f64; channels];
    for segment in &manifest.segments {
        let mut f = BufReader::new(File::open(dir.join(&segment.file))?);
        let mut h = [0u8; 44];
        f.read_exact(&mut h)?;
        if &h[0..4] != b"RIFF" || &h[8..16] != b"WAVEfmt " || &h[36..40] != b"data" {
            return Err(invalid("unsupported WAV header"));
        }
        let channels = u16::from_le_bytes([h[22], h[23]]);
        let bits = u16::from_le_bytes([h[34], h[35]]);
        let size = u32::from_le_bytes(h[40..44].try_into().unwrap()) as u64;
        let rate = u32::from_le_bytes(h[24..28].try_into().unwrap());
        if u16::from_le_bytes([h[20], h[21]]) != 1
            || channels != manifest.channels
            || bits != 24
            || rate != manifest.sample_rate
            || !size.is_multiple_of(frame_bytes)
            || size / frame_bytes != segment.frames
            || u16::from_le_bytes([h[32], h[33]]) as u64 != frame_bytes
        {
            return Err(invalid("unsupported WAV format"));
        }
        headers.push(serde_json::json!({"file":segment.file,"channels":channels,"bits_per_sample":bits,"sample_rate":rate,"frames":size / frame_bytes}));
        let count = end.saturating_sub(segment.start_frame).min(segment.frames);
        let mut bytes = vec![0u8; manifest.channels as usize * 3];
        for _ in 0..count {
            f.read_exact(&mut bytes)?;
            for (ch, sample) in bytes.as_chunks::<3>().0.iter().enumerate() {
                let value = pcm24_sample(sample) as f64 / 8_388_608.0;
                min[ch] = min[ch].min(value);
                max[ch] = max[ch].max(value);
                squares[ch] += value * value;
            }
        }
    }
    let channels: Vec<_> = (0..channels).map(|i| serde_json::json!({"channel":i+1,"min":min[i],"max":max[i],"rms":(squares[i] / end as f64).sqrt()})).collect();
    Ok(
        serde_json::json!({"manifest":manifest,"wav_headers":headers,"start_frame":0,"end_frame":end,"channels":channels}),
    )
}

#[cfg(test)]
mod waveform_tests {
    use super::*;
    #[test]
    fn extrema_follow_channels_and_segment_boundaries() {
        let root = std::env::temp_dir().join(format!(
            "openfader-peaks-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let mut writer = TakeWriter::create(
            root.join("take"),
            48000,
            2,
            ChannelLayout::new(CHANNELS as u16).unwrap(),
        )
        .unwrap();
        let mut data = vec![0; CHANNELS * 4];
        for (frame, sample) in [-8_388_608, 4_194_304, -4_194_304, 8_388_607]
            .into_iter()
            .enumerate()
        {
            data[frame * CHANNELS] = sample;
        }
        writer.append_interleaved(&data).unwrap();
        writer.finish().unwrap();
        let peaks = waveform_peaks(&root, "take", 0, 4, 2).unwrap();
        assert_eq!(peaks[0][0], [-1.0, 0.5]);
        assert_eq!(peaks[0][1], [-0.5, 8_388_607.0 / 8_388_608.0]);
        assert_eq!(peaks[1], vec![[0.0, 0.0]; 2]);
        assert!(waveform_peaks(&root, "../take", 0, 4, 2).is_err());
        assert!(waveform_peaks(&root, "take", 0, 5, 2).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

pub mod take_check;
pub mod take_eq;
pub mod take_gain;
pub mod take_mix;
pub mod take_report;
