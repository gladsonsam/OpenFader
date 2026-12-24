//! Local filesystem transfer of complete takes. Callers must enforce access control.
use crate::{header, invalid, publish, read_manifest, ChannelLayout, TakeManifest, TakeWriter};
use std::{
    cell::RefCell,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

/// How far a transfer is, and what it is told meanwhile. A long take is tens
/// of gigabytes, so whoever starts one keeps this and asks.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    hold: AtomicBool,
    stop: AtomicBool,
}
impl Progress {
    /// Bytes handled, and how many there are. Both are 0 before it begins.
    pub fn bytes(&self) -> (u64, u64) {
        let total = self.total.load(Ordering::Relaxed);
        (self.done.load(Ordering::Relaxed).min(total), total)
    }
    /// Leaves the disk to a recording or to playback for as long as it is set.
    pub fn hold(&self, on: bool) {
        self.hold.store(on, Ordering::Relaxed);
    }
    pub fn held(&self) -> bool {
        self.hold.load(Ordering::Relaxed)
    }
    /// Ends the transfer. What it wrote so far is removed.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    fn advance(&self, bytes: u64) -> io::Result<()> {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(io::Error::other("transfer cancelled"));
            }
            if !self.held() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

thread_local! {
    static PROGRESS: RefCell<Option<Arc<Progress>>> = const { RefCell::new(None) };
}

/// Runs `transfer` on this thread and reports how far it is in `progress`.
pub fn with_progress<T>(progress: &Arc<Progress>, transfer: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            PROGRESS.with(|slot| slot.borrow_mut().take());
        }
    }
    PROGRESS.with(|slot| *slot.borrow_mut() = Some(progress.clone()));
    let _clear = Clear;
    transfer()
}
fn begin(total: u64) {
    PROGRESS.with(|slot| {
        if let Some(progress) = slot.borrow().as_ref() {
            progress.total.store(total, Ordering::Relaxed);
        }
    });
}
fn advance(bytes: u64) -> io::Result<()> {
    PROGRESS.with(|slot| match slot.borrow().as_ref() {
        Some(progress) => progress.advance(bytes),
        None => Ok(()),
    })
}
/// Says at once that the disk is too full, not after an hour of writing.
fn room(destination: &Path, bytes: u64) -> io::Result<()> {
    let free = destination.parent().map(crate::available_storage_bytes);
    match free {
        Some(Ok(free)) if free < bytes => Err(io::Error::new(
            io::ErrorKind::StorageFull,
            format!("no space left on device: {bytes} bytes needed, {free} available"),
        )),
        _ => Ok(()),
    }
}

// Keep the original error kind while exposing the operation and exact path.
// An OS error alone cannot distinguish encoder I/O from publication failures.
trait ExportIo<T> {
    fn export_at(self, operation: &str, path: &Path) -> io::Result<T>;
}
impl<T> ExportIo<T> for io::Result<T> {
    fn export_at(self, operation: &str, path: &Path) -> io::Result<T> {
        self.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{operation} '{}': {error}", path.display()),
            )
        })
    }
}

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}
/// Create a fresh staging directory beside `destination`.
fn stage(destination: &Path) -> io::Result<Stage> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| invalid("destination needs a parent"))?;
    loop {
        let path = parent.join(format!(
            ".openfader-transfer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(Stage(path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).export_at("create export staging directory", &path),
        }
    }
}
/// Whether a program with this process ID runs. In doubt it does.
#[cfg(unix)]
fn runs(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}
#[cfg(windows)]
fn runs(pid: u32) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    // SAFETY: the call takes no pointers, and a returned handle is closed once.
    unsafe {
        let handle = OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER);
        }
        CloseHandle(handle);
    }
    true
}
#[cfg(not(any(unix, windows)))]
fn runs(_: u32) -> bool {
    true
}
/// The process that made a staging directory of this name.
fn stage_owner(name: &str) -> Option<u32> {
    let (pid, number) = name.strip_prefix(".openfader-transfer-")?.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    (digits(pid) && digits(number))
        .then(|| pid.parse().ok())
        .flatten()
}
/// Remove half copies in `directory` that a program left when it was ended.
/// Only a staging directory whose program no longer runs is touched.
pub fn clear_leftovers(directory: &Path) -> io::Result<()> {
    reject_link(directory)?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Some(pid) = entry.file_name().to_str().and_then(stage_owner) else {
            continue;
        };
        if !entry.file_type()?.is_dir() || reject_link(&entry.path()).is_err() || runs(pid) {
            continue;
        }
        fs::remove_dir_all(entry.path())?;
    }
    Ok(())
}
/// Reject symbolic links and Windows reparse points at a transfer boundary.
pub fn reject_link(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if metadata.file_type().is_symlink() || reparse {
        Err(invalid("symbolic links and reparse points are not allowed"))
    } else {
        Ok(())
    }
}
/// Apply [`reject_link`] only when something exists at `path`.
pub(crate) fn reject_existing_link(path: &Path) -> io::Result<()> {
    if path.symlink_metadata().is_ok() {
        reject_link(path)?;
    }
    Ok(())
}
fn no_target(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ))
        .export_at("refuse overwrite of export destination", path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).export_at("inspect export destination", path),
    }
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn commit_dir(stage: &Path, dest: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(stage.as_os_str().as_bytes()).map_err(|_| invalid("invalid path"))?;
    let dst = CString::new(dest.as_os_str().as_bytes()).map_err(|_| invalid("invalid path"))?;
    // SAFETY: both C strings own their NUL-terminated paths for the call; the
    // operation retains no pointers and the flags use the platform's constants.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            src.as_ptr(),
            libc::AT_FDCWD,
            dst.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    // SAFETY: src and dst remain valid NUL-terminated strings throughout renamex_np.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // Not every disk can refuse to replace something in the same step.
    let error = match error.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) => {
            no_target(dest)?;
            match fs::rename(stage, dest) {
                Ok(()) => return Ok(()),
                Err(error) => error,
            }
        }
        _ => error,
    };
    Err(error).export_at(
        &format!("publish export directory from '{}'", stage.display()),
        dest,
    )
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn commit_dir(stage: &Path, dest: &Path) -> io::Result<()> {
    no_target(dest)?;
    crate::replace_file(stage, dest).export_at(
        &format!("publish export directory from '{}'", stage.display()),
        dest,
    )
}
fn commit_file(stage: &Path, dest: &Path) -> io::Result<()> {
    if let Err(error) = fs::hard_link(stage, dest) {
        // Many external disks know no links. This also refuses what exists.
        no_target(dest)?;
        return fs::rename(stage, dest)
            .map_err(|_| error)
            .export_at(
                &format!("publish export file from '{}'", stage.display()),
                dest,
            );
    }
    fs::remove_file(stage).export_at("remove published export staging link", stage)
}

struct Wav {
    rate: u32,
    channels: u16,
    bits: u16,
    frames: u64,
    offset: u64,
    names: Vec<String>,
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

// Transfer files use standard RIFF when they fit, RF64 otherwise (EBU Tech 3306).
// Capture segments keep their existing fixed 44-byte header and size limits.
fn export_header(
    out: &mut (impl Write + Seek),
    rate: u32,
    frames: u64,
    layout: ChannelLayout,
    extra: u64,
) -> io::Result<()> {
    let data = frames
        .checked_mul(layout.frame_bytes())
        .ok_or_else(|| invalid("audio size overflow"))?;
    let riff = data
        .checked_add(36 + data % 2)
        .and_then(|n| n.checked_add(extra))
        .ok_or_else(|| invalid("audio size overflow"))?;
    if riff <= u64::from(u32::MAX) {
        header(out, rate, frames, layout)?;
        out.seek(SeekFrom::Start(4))?;
        out.write_all(&(riff as u32).to_le_bytes())?;
        out.seek(SeekFrom::Start(44))?;
    } else {
        out.write_all(b"RF64")?;
        out.write_all(&u32::MAX.to_le_bytes())?;
        out.write_all(b"WAVEds64")?;
        out.write_all(&28u32.to_le_bytes())?;
        out.write_all(
            &riff
                .checked_add(36)
                .ok_or_else(|| invalid("audio size overflow"))?
                .to_le_bytes(),
        )?;
        out.write_all(&data.to_le_bytes())?;
        out.write_all(&frames.to_le_bytes())?;
        out.write_all(&0u32.to_le_bytes())?;
        let mut fmt = io::Cursor::new(Vec::new());
        header(&mut fmt, rate, 0, layout)?;
        out.write_all(&fmt.into_inner()[12..40])?;
        out.write_all(&u32::MAX.to_le_bytes())?;
    }
    Ok(())
}
fn parse(f: &mut File) -> io::Result<Wav> {
    let len = f.metadata()?.len();
    let mut head = [0; 12];
    f.read_exact(&mut head)?;
    let rf64 = &head[..4] == b"RF64";
    if (!rf64 && &head[..4] != b"RIFF")
        || &head[8..] != b"WAVE"
        || (!rf64 && u64::from(u32le(&head[4..8])) + 8 != len)
        || (rf64 && u32le(&head[4..8]) != u32::MAX)
    {
        return Err(invalid("invalid or incomplete RIFF/WAVE"));
    }
    let mut extended = None;
    if rf64 {
        let mut ds = [0; 36];
        f.read_exact(&mut ds)?;
        if &ds[..4] != b"ds64"
            || u32le(&ds[4..8]) != 28
            || u64le(&ds[8..16]).checked_add(8) != Some(len)
            || u32le(&ds[32..]) != 0
        {
            return Err(invalid("unsupported or incomplete RF64 sizes"));
        }
        extended = Some((u64le(&ds[16..24]), u64le(&ds[24..32])));
    }
    let mut format = None;
    let mut data = None;
    let mut names = Vec::new();
    while f.stream_position()? < len {
        let mut ch = [0; 8];
        f.read_exact(&mut ch)?;
        let size = if &ch[..4] == b"data" && u32le(&ch[4..]) == u32::MAX {
            extended.ok_or_else(|| invalid("missing RF64 sizes"))?.0
        } else {
            u64::from(u32le(&ch[4..]))
        };
        let start = f.stream_position()?;
        let end = start
            .checked_add(size)
            .and_then(|x| {
                if x == len {
                    Some(x)
                } else {
                    x.checked_add(size % 2)
                }
            })
            .filter(|&x| x <= len)
            .ok_or_else(|| invalid("invalid WAV chunk length"))?;
        match &ch[..4] {
            b"fmt " => {
                if format.is_some() || !(16..=4096).contains(&size) {
                    return Err(invalid("invalid WAV format chunk"));
                }
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b)?;
                let tag = u16le(&b);
                let channels = u16le(&b[2..]);
                let rate = u32le(&b[4..]);
                let align = u16le(&b[12..]);
                let bits = u16le(&b[14..]);
                let pcm = tag == 1
                    || (tag == 0xfffe
                        && size >= 40
                        && u16le(&b[16..]) >= 22
                        && b[24..40] == [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
                        && u16le(&b[18..]) == bits);
                ChannelLayout::new(channels)?;
                if !pcm
                    || ![16, 24, 32].contains(&bits)
                    || !RATES.contains(&rate)
                    || align != channels * (bits / 8)
                    || rate.checked_mul(u32::from(align)) != Some(u32le(&b[8..]))
                {
                    return Err(invalid("unsupported WAV PCM format"));
                }
                format = Some((rate, channels, bits, align));
            }
            b"data" => {
                if data.replace((start, size)).is_some() {
                    return Err(invalid("duplicate WAV data"));
                }
            }
            b"ofnm" => {
                if size > 65536 || !names.is_empty() {
                    return Err(invalid("invalid channel names"));
                }
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b)?;
                names = serde_json::from_slice(&b).map_err(|_| invalid("invalid channel names"))?;
            }
            _ => {}
        }
        f.seek(SeekFrom::Start(end))?;
    }
    let (rate, channels, bits, align) = format.ok_or_else(|| invalid("missing WAV format"))?;
    let (offset, size) = data.ok_or_else(|| invalid("missing WAV data"))?;
    if size == 0
        || size % u64::from(align) != 0
        || extended.is_some_and(|(_, frames)| frames != 0 && frames != size / u64::from(align))
        || (!names.is_empty() && names.len() != channels as usize)
    {
        return Err(invalid("invalid WAV frames or channel names"));
    }
    Ok(Wav {
        rate,
        channels,
        bits,
        frames: size / u64::from(align),
        offset,
        names,
    })
}
/// Convert one 16/24/32-bit little-endian integer sample to 24-bit PCM.
fn pcm_to_24(b: &[u8]) -> i32 {
    match b.len() {
        2 => i32::from(i16::from_le_bytes([b[0], b[1]])) << 8,
        3 => crate::pcm24_sample(b),
        _ => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 8,
    }
}
// An existing empty recording may be selected for deletion. Playback
// and transfer require a nonempty take as well as a valid container.
pub(crate) fn validate_recording(dir: &Path) -> io::Result<TakeManifest> {
    reject_link(dir)?;
    reject_link(&dir.join("manifest.json"))?;
    let m = read_manifest(dir)?;
    if !m.complete {
        return Err(invalid("take requires recovery"));
    }
    for s in &m.segments {
        reject_link(&dir.join(&s.file))?;
        let mut f = File::open(dir.join(&s.file))?;
        let w = parse(&mut f)?;
        if w.rate != m.sample_rate
            || w.channels != m.channels
            || w.bits != 24
            || w.frames != s.frames
            || w.offset != 44
        {
            return Err(invalid("segment does not match manifest"));
        }
    }
    Ok(m)
}
pub(crate) fn validate_take(dir: &Path) -> io::Result<TakeManifest> {
    let manifest = validate_recording(dir)?;
    if manifest.frames == 0 {
        return Err(invalid("take is empty"));
    }
    Ok(manifest)
}
/// Import 16/24/32-bit integer PCM WAV into a new native take directory.
pub fn import_wav(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    no_target(destination)?;
    reject_link(source)?;
    let mut input = File::open(source)?;
    let wav = parse(&mut input)?;
    input.seek(SeekFrom::Start(wav.offset))?;
    let layout = ChannelLayout::new(wav.channels)?;
    room(destination, wav.frames.saturating_mul(layout.frame_bytes()))?;
    begin(wav.frames * u64::from(wav.channels) * u64::from(wav.bits / 8));
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    let mut writer =
        TakeWriter::create_with_layout(&staged, wav.rate, layout.max_segment_frames(), layout)?;
    let bytes = usize::from(wav.bits / 8);
    let samples_per_block = usize::from(wav.channels) * 1024;
    let mut raw = vec![0u8; samples_per_block * bytes];
    let mut left = wav.frames;
    while left > 0 {
        let frames = left.min(1024) as usize;
        let n = frames * usize::from(wav.channels) * bytes;
        input.read_exact(&mut raw[..n])?;
        let samples: Vec<i32> = raw[..n].chunks_exact(bytes).map(pcm_to_24).collect();
        writer.append_interleaved(&samples)?;
        left -= frames as u64;
        advance(n as u64)?;
    }
    let mut m = writer.finish()?;
    m.channel_names = wav.names;
    publish(&staged, &m)?;
    commit_dir(&staged, destination)?;
    Ok(m)
}
/// Copy a validated native take to a new directory.
pub fn copy_take(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source)?;
    let mut total = 0;
    for s in &m.segments {
        total += fs::metadata(source.join(&s.file))?.len();
    }
    room(destination, total)?;
    begin(total);
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    fs::create_dir(&staged)?;
    // In blocks, so that a recording gets the disk and a cancel is heard
    // within a part of a second. One segment can hold some gigabytes.
    let mut block = vec![0u8; 1 << 20];
    for s in &m.segments {
        let mut input = File::open(source.join(&s.file))?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(staged.join(&s.file))?;
        loop {
            let n = input.read(&mut block)?;
            if n == 0 {
                break;
            }
            output.write_all(&block[..n])?;
            advance(n as u64)?;
        }
        output.sync_all()?;
    }
    crate::annotations::copy_sidecars(source, &staged)?;
    publish(&staged, &m)?;
    validate_take(&staged)?;
    commit_dir(&staged, destination)?;
    Ok(m)
}
// Keep identities on individual track entries so they follow the audio and
// name when an exported folder is intentionally reordered and renumbered.
fn track_sources(
    entries: &[serde_json::Value],
    key: &str,
    channels: u16,
) -> io::Result<Option<Vec<String>>> {
    if !entries.iter().any(|entry| entry.get(key).is_some()) {
        return Ok(None);
    }
    let sources = entries
        .iter()
        .map(|entry| match entry.get(key) {
            None | Some(serde_json::Value::Null) => Ok(String::new()),
            Some(serde_json::Value::String(source)) => Ok(source.clone()),
            _ => Err(invalid("invalid track source identity")),
        })
        .collect::<io::Result<Vec<_>>>()?;
    crate::validate_capture_sources(&sources, channels)?;
    Ok(Some(sources))
}

/// The file of one exported track: its number, so that equal names stay apart
/// and in order, and its name as far as every system can have it in a file.
fn track_file(number: u16, name: Option<&str>) -> String {
    let safe = safe_name(name.unwrap_or_default());
    if safe.is_empty() {
        format!("track-{number:02}.wav")
    } else {
        format!("{number:02} {safe}.wav")
    }
}
/// A name as far as every system can have it in a file. May be empty.
fn safe_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(50)
        .collect();
    safe.trim_end_matches(['.', ' ']).to_owned()
}
/// Whether a listing may name this file: one in the folder itself.
fn listed_track_file(file: &str) -> bool {
    file.ends_with(".wav")
        && !file.starts_with('.')
        && !file
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
}

/// Import an OpenFader numbered mono-track folder into a new take. The listing
/// names the file of each track.
pub fn import_tracks(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    no_target(destination)?;
    reject_link(source)?;
    reject_link(&source.join("manifest.json"))?;
    let listing: serde_json::Value =
        serde_json::from_reader(File::open(source.join("manifest.json"))?)
            .map_err(|_| invalid("invalid tracks manifest"))?;
    if listing["version"].as_u64() != Some(1) {
        return Err(invalid("unsupported tracks manifest"));
    }
    let entries = listing["tracks"]
        .as_array()
        .ok_or_else(|| invalid("missing tracks"))?;
    let channels = u16::try_from(entries.len()).map_err(|_| invalid("invalid track count"))?;
    let layout = ChannelLayout::new(channels)?;
    let capture_sources = track_sources(entries, "capture_source", channels)?;
    let playback_sources = track_sources(entries, "playback_source", channels)?;
    let rate = listing["sample_rate"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| invalid("invalid sample rate"))?;
    let frames = listing["frames"]
        .as_u64()
        .filter(|&v| v > 0)
        .ok_or_else(|| invalid("invalid frame count"))?;
    let mut inputs = Vec::new();
    let mut names = Vec::new();
    let mut has_names = false;
    let mut files = std::collections::HashSet::new();
    for (index, entry) in entries.iter().enumerate() {
        let filename = entry["file"]
            .as_str()
            .filter(|file| listed_track_file(file) && files.insert(file.to_lowercase()))
            .ok_or_else(|| invalid("invalid track order or filename"))?;
        if entry["channel"].as_u64() != Some(index as u64 + 1) {
            return Err(invalid("invalid track order or filename"));
        }
        let name = match &entry["name"] {
            serde_json::Value::Null => String::new(),
            serde_json::Value::String(v) => {
                has_names = true;
                v.clone()
            }
            _ => return Err(invalid("invalid track name")),
        };
        let path = source.join(filename);
        reject_link(&path)?;
        let mut file = File::open(path)?;
        let wav = parse(&mut file)?;
        if wav.channels != 1 || wav.rate != rate || wav.frames != frames {
            return Err(invalid("track rate or length differs"));
        }
        file.seek(SeekFrom::Start(wav.offset))?;
        inputs.push((file, usize::from(wav.bits / 8)));
        names.push(name);
    }
    room(destination, frames.saturating_mul(layout.frame_bytes()))?;
    begin(frames * inputs.iter().map(|(_, bytes)| *bytes as u64).sum::<u64>());
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    let mut writer =
        TakeWriter::create_with_layout(&staged, rate, layout.max_segment_frames(), layout)?;
    let mut remaining = frames;
    let mut raw = vec![0u8; 4096];
    while remaining > 0 {
        let count = remaining.min(1024) as usize;
        let mut samples = vec![0i32; count * usize::from(channels)];
        for (channel, (file, bytes)) in inputs.iter_mut().enumerate() {
            file.read_exact(&mut raw[..count * *bytes])?;
            for (frame, b) in raw[..count * *bytes].chunks_exact(*bytes).enumerate() {
                samples[frame * usize::from(channels) + channel] = pcm_to_24(b);
            }
        }
        writer.append_interleaved(&samples)?;
        remaining -= count as u64;
        advance(
            inputs
                .iter()
                .map(|(_, bytes)| (count * *bytes) as u64)
                .sum(),
        )?;
    }
    let mut manifest = writer.finish()?;
    if has_names {
        manifest.channel_names = names;
    }
    if let Some(sources) = capture_sources {
        manifest
            .metadata
            .insert("capture_sources".into(), serde_json::to_value(sources)?);
    }
    if let Some(sources) = playback_sources {
        manifest
            .metadata
            .insert("playback_sources".into(), serde_json::to_value(sources)?);
    }
    publish(&staged, &manifest)?;
    commit_dir(&staged, destination)?;
    Ok(manifest)
}

/// Export numbered mono PCM WAV tracks and an ordered manifest in a new folder.
pub fn export_tracks(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    export_tracks_between(source, destination, None)
}

/// The same for the frames from the first up to the second of `range`.
pub fn export_tracks_between(
    source: &Path,
    destination: &Path,
    range: Option<(u64, u64)>,
) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source)?;
    let range = part(&m, range)?;
    let bytes = (range.1 - range.0) * u64::from(m.channels) * 3;
    room(destination, bytes)?;
    begin(bytes);
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    write_tracks(source, &m, range, &staged)?;
    commit_dir(&staged, destination)?;
    Ok(m)
}

/// Writes the frames of a range as one mono file per track into a new folder.
fn write_tracks(
    source: &Path,
    m: &TakeManifest,
    (start, end): (u64, u64),
    staged: &Path,
) -> io::Result<()> {
    let length = end - start;
    let audio_gain = crate::take_gain::linear(m)?;
    let capture_sources = crate::take_capture_sources(m)?;
    let playback_sources = if m.metadata.contains_key("playback_sources") {
        Some(crate::take_playback_sources(m)?)
    } else {
        None
    };
    let mono = ChannelLayout::new(1)?;
    fs::create_dir(staged)?;
    let mut outputs = Vec::new();
    let mut entries = Vec::new();
    for index in 0..m.channels {
        let name = m.channel_names.get(usize::from(index));
        let filename = track_file(index + 1, name.map(String::as_str));
        let mut file = BufWriter::with_capacity(
            256 * 1024,
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(staged.join(&filename))?,
        );
        export_header(&mut file, m.sample_rate, length, mono, 0)?;
        let mut entry = serde_json::json!({"channel":index + 1,"name":name,"file":filename});
        if !capture_sources.is_empty() {
            entry["capture_source"] = serde_json::to_value(&capture_sources[index as usize])?;
        }
        if let Some(sources) = &playback_sources {
            // A null identity explicitly retains an unknown playback override,
            // preventing fallback to the original capture routing on import.
            entry["playback_source"] = serde_json::to_value(sources.get(index as usize))?;
        }
        entries.push(entry);
        outputs.push(file);
    }
    let channels = usize::from(m.channels);
    let mut track = vec![0u8; 3 * BLOCK_FRAMES];
    visit_blocks(source, m, start, end, |block| {
        crate::take_gain::block(block, audio_gain);
        let frames = block.len() / (channels * 3);
        for (channel, output) in outputs.iter_mut().enumerate() {
            for frame in 0..frames {
                let offset = (frame * channels + channel) * 3;
                track[frame * 3..frame * 3 + 3].copy_from_slice(&block[offset..offset + 3]);
            }
            output.write_all(&track[..frames * 3])?;
        }
        Ok(())
    })?;
    for mut file in outputs {
        if length % 2 != 0 {
            file.write_all(&[0])?;
        }
        file.flush()?;
        file.get_ref().sync_all()?;
    }
    let manifest = serde_json::json!({"version":1,"sample_rate":m.sample_rate,"frames":length,"tracks":entries});
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staged.join("manifest.json"))?;
    serde_json::to_writer_pretty(&mut file, &manifest).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    // Windows cannot rename the staging directory while its manifest is open,
    // so it is closed here.
    Ok(())
}

/// Export a complete take as 24-bit interleaved PCM WAV, preserving names in an optional OpenFader chunk.
pub fn export_wav(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source)?;
    let audio_gain = crate::take_gain::linear(&m)?;
    let layout = ChannelLayout::new(m.channels)?;
    let data = m
        .frames
        .checked_mul(layout.frame_bytes())
        .ok_or_else(|| invalid("audio size overflow"))?;
    let names = if m.channel_names.is_empty() {
        Vec::new()
    } else {
        serde_json::to_vec(&m.channel_names).map_err(io::Error::other)?
    };
    let extra = if names.is_empty() {
        0
    } else {
        8 + names.len() + (names.len() % 2)
    };
    let pad = (data % 2) as usize;
    room(destination, data)?;
    begin(data);
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)?;
    export_header(&mut out, m.sample_rate, m.frames, layout, extra as u64)?;
    for s in &m.segments {
        let mut f = File::open(source.join(&s.file))?;
        f.seek(SeekFrom::Start(44))?;
        let mut remaining = s.frames * layout.frame_bytes();
        let mut block = vec![0u8; 3 * 8192];
        while remaining > 0 {
            let count = remaining.min(block.len() as u64) as usize;
            f.read_exact(&mut block[..count])?;
            crate::take_gain::block(&mut block[..count], audio_gain);
            out.write_all(&block[..count])?;
            remaining -= count as u64;
            advance(count as u64)?;
        }
    }
    if pad != 0 {
        out.write_all(&[0])?;
    }
    if !names.is_empty() {
        out.write_all(b"ofnm")?;
        out.write_all(&(names.len() as u32).to_le_bytes())?;
        out.write_all(&names)?;
        if names.len() % 2 != 0 {
            out.write_all(&[0])?;
        }
    }
    out.sync_all()?;
    drop(out);
    commit_file(&staged, destination)?;
    Ok(m)
}

/// The sample rates that a file can have. Buffers are as long as a part of a
/// second, so a number from a damaged file must not set their size.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=1_000_000;
const BLOCK_FRAMES: usize = 8192;

/// The frames of `range`, or all of them.
fn part(m: &TakeManifest, range: Option<(u64, u64)>) -> io::Result<(u64, u64)> {
    let (start, end) = range.unwrap_or((0, m.frames));
    if range.is_some() && start >= end || end > m.frames {
        return Err(invalid("the part is not within the take"));
    }
    Ok((start, end))
}

// Read bounded PCM blocks across the segments; no mixer or audio device needed.
fn visit_blocks(
    source: &Path,
    m: &TakeManifest,
    start: u64,
    end: u64,
    mut visit: impl FnMut(&mut [u8]) -> io::Result<()>,
) -> io::Result<()> {
    let frame_bytes = usize::from(m.channels) * 3;
    let mut block = vec![0u8; frame_bytes * BLOCK_FRAMES];
    for segment in &m.segments {
        let from = start.max(segment.start_frame);
        let to = end.min(segment.start_frame + segment.frames);
        if from >= to {
            continue;
        }
        let mut input = File::open(source.join(&segment.file))?;
        input.seek(SeekFrom::Start(
            44 + (from - segment.start_frame) * frame_bytes as u64,
        ))?;
        let mut remaining = to - from;
        while remaining > 0 {
            let frames = remaining.min(BLOCK_FRAMES as u64) as usize;
            let bytes = &mut block[..frames * frame_bytes];
            input.read_exact(bytes)?;
            visit(bytes)?;
            remaining -= frames as u64;
            advance((frames * frame_bytes) as u64)?;
        }
    }
    Ok(())
}

/// Visits the sum of the tracks that are `heard`.
fn visit_mix(
    source: &Path,
    m: &TakeManifest,
    (start, end): (u64, u64),
    heard: &[bool],
    mut visit: impl FnMut(i64) -> io::Result<()>,
) -> io::Result<()> {
    let frame_bytes = usize::from(m.channels) * 3;
    visit_blocks(source, m, start, end, |block| {
        for frame in block.chunks_exact(frame_bytes) {
            let sum = frame
                .as_chunks::<3>()
                .0
                .iter()
                .zip(heard)
                .filter(|(_, heard)| **heard)
                .map(|(b, _)| i64::from(crate::pcm24_sample(b)))
                .sum();
            visit(sum)?;
        }
        Ok(())
    })
}

/// Equal-level, centered stereo mix of the recorded tracks. Attenuate the whole
/// take only when its summed peak would clip; preserve dynamics across segments.
pub fn export_mix(source: &Path, destination: &Path) -> io::Result<TakeManifest> {
    export_mix_of(source, destination, None, None)
}

/// The same for the frames from the first up to the second of `range`, and only
/// of `tracks`, counted from zero.
pub fn export_mix_of(
    source: &Path,
    destination: &Path,
    range: Option<(u64, u64)>,
    tracks: Option<&[usize]>,
) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source)?;
    let range = part(&m, range)?;
    let length = range.1 - range.0;
    let heard = heard_tracks(&m, tracks)?;
    room(destination, length.saturating_mul(6))?;
    // Once for the peak, once for the mix.
    begin(length * u64::from(m.channels) * 3 * 2);
    let divisor = mix_divisor(source, &m, range, &heard)?;
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    write_mix(source, &m, range, &heard, divisor, &staged)?;
    commit_file(&staged, destination)?;
    Ok(m)
}

fn heard_tracks(m: &TakeManifest, tracks: Option<&[usize]>) -> io::Result<Vec<bool>> {
    let mut heard = vec![tracks.is_none(); usize::from(m.channels)];
    for track in tracks.unwrap_or_default() {
        *heard
            .get_mut(*track)
            .ok_or_else(|| invalid("the take has no such track"))? = true;
    }
    if !heard.contains(&true) {
        return Err(invalid("a mix needs at least one track"));
    }
    Ok(heard)
}

/// What the sum is divided by so that its loudest sample fits.
fn mix_divisor(
    source: &Path,
    m: &TakeManifest,
    range: (u64, u64),
    heard: &[bool],
) -> io::Result<i64> {
    let mut peak = 0i64;
    visit_mix(source, m, range, heard, |sum| {
        peak = peak.max(sum.abs());
        Ok(())
    })?;
    Ok(peak.max(8_388_607))
}

/// Writes the stereo mix of a range as a new file.
fn write_mix(
    source: &Path,
    m: &TakeManifest,
    range: (u64, u64),
    heard: &[bool],
    divisor: i64,
    staged: &Path,
) -> io::Result<()> {
    let audio_gain = crate::take_gain::linear(m)?;
    let length = range.1 - range.0;
    let mut out = BufWriter::with_capacity(
        256 * 1024,
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(staged)?,
    );
    export_header(&mut out, m.sample_rate, length, ChannelLayout::new(2)?, 0)?;
    visit_mix(source, m, range, heard, |sum| {
        let sample =
            crate::take_gain::pcm24((sum * 8_388_607 / divisor) as i32, audio_gain).to_le_bytes();
        out.write_all(&sample[..3])?;
        out.write_all(&sample[..3])
    })?;
    out.flush()?;
    out.get_ref().sync_all()
}

/// The parts of a take between its markers, each with the name for its file.
/// The number is the one that the marker has in the take. What was recorded
/// before the first marker is part 0, so nothing is left out.
fn marked_parts(source: &Path, m: &TakeManifest) -> io::Result<Vec<(String, (u64, u64))>> {
    let mut markers = crate::annotations::read_annotations(source)?;
    markers.retain(|marker| marker.frame < m.frames);
    markers.sort_by_key(|marker| marker.frame);
    let Some(first) = markers.first() else {
        return Err(invalid("the take has no markers"));
    };
    let mut parts = Vec::new();
    if first.frame > 0 {
        parts.push(("00 Start".to_owned(), (0, first.frame)));
    }
    let mut at_same_place = None;
    for (index, marker) in markers.iter().enumerate() {
        let end = markers.get(index + 1).map_or(m.frames, |next| next.frame);
        let name = Some(safe_name(&marker.label)).filter(|name| !name.is_empty());
        if marker.frame == end {
            // Nothing lies between this one and the next, which gets its name
            // if it has none.
            at_same_place = name.or(at_same_place);
            continue;
        }
        let number = index + 1;
        let name = match name.or(at_same_place.take()) {
            Some(name) => format!("{number:02} {name}"),
            None => format!("{number:02}"),
        };
        parts.push((name, (marker.frame, end)));
    }
    Ok(parts)
}

/// Exports each part between the markers as a stereo mix, or as a folder of
/// tracks that can be imported by itself. All mixes have the same level.
pub fn export_marked(
    source: &Path,
    destination: &Path,
    mix: bool,
    tracks: Option<&[usize]>,
) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source)?;
    let parts = marked_parts(source, &m)?;
    let heard = heard_tracks(&m, tracks)?;
    let bytes = m.frames * u64::from(m.channels) * 3;
    if mix {
        room(destination, m.frames.saturating_mul(6))?;
        begin(bytes * 2);
    } else {
        room(destination, bytes)?;
        begin(bytes);
    }
    let divisor = if mix {
        mix_divisor(source, &m, (0, m.frames), &heard)?
    } else {
        1
    };
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    fs::create_dir(&staged)?;
    for (name, range) in parts {
        if mix {
            let file = staged.join(format!("{name}.wav"));
            write_mix(source, &m, range, &heard, divisor, &file)?;
        } else {
            write_tracks(source, &m, range, &staged.join(name))?;
        }
    }
    commit_dir(&staged, destination)?;
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn waveform_bytes(dir: &Path, m: &TakeManifest) -> Vec<u8> {
        m.segments
            .iter()
            .flat_map(|s| fs::read(dir.join(&s.file)).unwrap().into_iter().skip(44))
            .collect()
    }
    fn fixture() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "openfader-transfer-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn saved_audio_gain_affects_exports_without_rewriting_raw_pcm() {
        let root = fixture();
        let source = root.join("source");
        let mut writer =
            TakeWriter::create_with_layout(&source, 48000, 2, ChannelLayout::new(1).unwrap())
                .unwrap();
        writer
            .append_interleaved(&[100_000, -100_000, 8_000_000])
            .unwrap();
        let mut manifest = writer.finish().unwrap();
        let original = waveform_bytes(&source, &manifest);
        manifest
            .metadata
            .insert("audio_gain_db".into(), serde_json::json!(6.020599913279624));
        publish(&source, &manifest).unwrap();
        let wav = root.join("boosted.wav");
        export_wav(&source, &wav).unwrap();
        let tracks = root.join("tracks");
        export_tracks(&source, &tracks).unwrap();
        let mix = root.join("mix.wav");
        export_mix(&source, &mix).unwrap();
        for file in [&wav, &tracks.join("track-01.wav"), &mix] {
            let mut input = File::open(file).unwrap();
            let info = parse(&mut input).unwrap();
            input.seek(SeekFrom::Start(info.offset)).unwrap();
            let mut bytes = [0u8; 3];
            input.read_exact(&mut bytes).unwrap();
            assert_eq!(
                i32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]),
                200_000
            );
        }
        let copied = root.join("native");
        copy_take(&source, &copied).unwrap();
        assert_eq!(waveform_bytes(&source, &manifest), original);
        assert_eq!(
            waveform_bytes(&copied, &read_manifest(&copied).unwrap()),
            original
        );
        assert!(
            (crate::take_gain::linear(&read_manifest(&copied).unwrap()).unwrap() - 2.0).abs()
                < 1e-6
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn export_headers_cross_riff_limit_without_allocating_audio() {
        let root = fixture();
        for channels in [1, 2, 3, 16, 64] {
            let layout = ChannelLayout::new(channels).unwrap();
            let limit = (u64::from(u32::MAX) - 37) / layout.frame_bytes();
            for frames in [1, 3, limit, limit + 2] {
                let file_path = root.join(format!("{channels}-{frames}.wav"));
                let mut file = File::create(&file_path).unwrap();
                export_header(&mut file, 96000, frames, layout, 0).unwrap();
                let offset = file.stream_position().unwrap();
                let data = frames * layout.frame_bytes();
                // Sparse files exercise actual 64-bit offsets with no multi-GB writes.
                file.set_len(offset + data + data % 2).unwrap();
                drop(file);
                let mut file = File::open(&file_path).unwrap();
                let wav = parse(&mut file).unwrap();
                assert_eq!(
                    (wav.channels, wav.frames, wav.rate),
                    (channels, frames, 96000)
                );
                assert_eq!(wav.offset, offset);
                assert_eq!(offset, if frames > limit { 80 } else { 44 });
                fs::remove_file(file_path).unwrap();
            }
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn stereo_mix_preserves_timing_and_scales_clipping_across_segments() {
        let root = fixture();
        for channels in [1, 3, 32, 64] {
            let source = root.join(format!("source-{channels}"));
            let mut w = TakeWriter::create_with_layout(
                &source,
                48000,
                2,
                ChannelLayout::new(channels).unwrap(),
            )
            .unwrap();
            let samples: Vec<_> = [4_000_000, -4_000_000, 1_000_000, 0, 2_000_000]
                .into_iter()
                .flat_map(|s| std::iter::repeat_n(s, usize::from(channels)))
                .collect();
            w.append_interleaved(&samples).unwrap();
            let manifest = w.finish().unwrap();
            let destination = root.join(format!("mix-{channels}.wav"));
            export_mix(&source, &destination).unwrap();
            let mut file = File::open(&destination).unwrap();
            let wav = parse(&mut file).unwrap();
            assert_eq!((wav.channels, wav.frames, wav.rate), (2, 5, 48000));
            file.seek(SeekFrom::Start(wav.offset)).unwrap();
            let mut pcm = vec![0; 30];
            file.read_exact(&mut pcm).unwrap();
            let divisor = (4_000_000i64 * i64::from(channels)).max(8_388_607);
            for (index, frame) in pcm.as_chunks::<6>().0.iter().enumerate() {
                let actual = i32::from_le_bytes([0, frame[0], frame[1], frame[2]]) >> 8;
                let expected = (i64::from(samples[index * usize::from(channels)])
                    * i64::from(channels)
                    * 8_388_607
                    / divisor) as i32;
                assert_eq!(actual, expected);
                assert_eq!(&frame[..3], &frame[3..]);
            }
            assert_eq!(read_manifest(&source).unwrap(), manifest);
            assert!(export_mix(&source, &destination).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rf64_import_preserves_pcm_and_rejects_bad_sizes() {
        let root = fixture();
        let wav_path = root.join("rf64.wav");
        let mut wav = io::Cursor::new(Vec::new());
        export_header(
            &mut wav,
            44100,
            u64::from(u32::MAX),
            ChannelLayout::new(1).unwrap(),
            0,
        )
        .unwrap();
        // A small RF64 fixture exercises import without processing gigabytes.
        let mut bytes = wav.into_inner();
        bytes[20..28].copy_from_slice(&82u64.to_le_bytes());
        bytes[28..36].copy_from_slice(&9u64.to_le_bytes());
        bytes[36..44].copy_from_slice(&3u64.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 0, 255, 255, 255, 0, 0, 128, 0]);
        fs::write(&wav_path, &bytes).unwrap();
        let dest = root.join("imported");
        let m = import_wav(&wav_path, &dest).unwrap();
        assert_eq!((m.frames, m.channels, m.sample_rate), (3, 1, 44100));
        assert_eq!(waveform_bytes(&dest, &m), bytes[80..89]);
        bytes[36..44].copy_from_slice(&4u64.to_le_bytes());
        fs::write(&wav_path, &bytes).unwrap();
        assert!(import_wav(&wav_path, &root.join("bad-frames")).is_err());
        bytes.pop();
        fs::write(&wav_path, &bytes).unwrap();
        assert!(import_wav(&wav_path, &root.join("truncated")).is_err());
        assert!(!root.join("bad-frames").exists());
        assert!(!root.join("truncated").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn track_folder_provenance_follows_reordered_audio_and_names() {
        let root = fixture();
        let source = root.join("source");
        let mut writer =
            TakeWriter::create_with_layout(&source, 48_000, 8, ChannelLayout::new(3).unwrap())
                .unwrap();
        writer
            .set_capture_sources(&["input:a".into(), "input:b".into(), "input:c".into()])
            .unwrap();
        writer
            .append_interleaved(&[100, 200, 300, 400, 500, 600])
            .unwrap();
        let mut manifest = writer.finish().unwrap();
        manifest.channel_names = vec!["A".into(), "B".into(), "C".into()];
        publish(&source, &manifest).unwrap();
        crate::save_playback_sources(
            &source,
            &["return:a".into(), "return:b".into(), "return:c".into()],
        )
        .unwrap();
        let tracks = root.join("tracks");
        export_tracks(&source, &tracks).unwrap();
        let listing_path = tracks.join("manifest.json");
        let mut listing: serde_json::Value =
            serde_json::from_reader(File::open(&listing_path).unwrap()).unwrap();
        let original_entries = listing["tracks"].as_array().unwrap().clone();
        for (index, name) in ["A", "B", "C"].into_iter().enumerate() {
            fs::rename(
                tracks.join(format!("{:02} {name}.wav", index + 1)),
                tracks.join(format!("original-{index}.wav")),
            )
            .unwrap();
        }
        for (index, original) in [2, 0, 1].into_iter().enumerate() {
            fs::rename(
                tracks.join(format!("original-{original}.wav")),
                tracks.join(format!("track-{:02}.wav", index + 1)),
            )
            .unwrap();
            listing["tracks"][index] = original_entries[original].clone();
            listing["tracks"][index]["channel"] = (index + 1).into();
            listing["tracks"][index]["file"] = format!("track-{:02}.wav", index + 1).into();
        }
        serde_json::to_writer(File::create(&listing_path).unwrap(), &listing).unwrap();
        let imported = root.join("imported");
        let manifest = import_tracks(&tracks, &imported).unwrap();
        assert_eq!(manifest.channel_names, ["C", "A", "B"]);
        assert_eq!(
            crate::take_capture_sources(&manifest).unwrap(),
            ["input:c", "input:a", "input:b"]
        );
        assert_eq!(
            crate::take_playback_sources(&manifest).unwrap(),
            ["return:c", "return:a", "return:b"]
        );
        let expected: Vec<u8> = [300i32, 100, 200, 600, 400, 500]
            .into_iter()
            .flat_map(|sample| sample.to_le_bytes()[..3].to_vec())
            .collect();
        assert_eq!(waveform_bytes(&imported, &manifest), expected);
        // User-confirmed unknown mappings must stay unknown after export/import.
        crate::save_playback_sources(&source, &[]).unwrap();
        let unknown_tracks = root.join("unknown-tracks");
        export_tracks(&source, &unknown_tracks).unwrap();
        let unknown = import_tracks(&unknown_tracks, &root.join("unknown")).unwrap();
        assert!(crate::take_playback_sources(&unknown)
            .unwrap()
            .iter()
            .all(String::is_empty));
        assert!(!crate::take_capture_sources(&unknown).unwrap().is_empty());
        // Reject malformed identities before publishing an imported take.
        listing["tracks"][0]["capture_source"] = "bad\nidentity".into();
        serde_json::to_writer(File::create(&listing_path).unwrap(), &listing).unwrap();
        assert!(import_tracks(&tracks, &root.join("bad-source")).is_err());
        assert!(!root.join("bad-source").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wav_and_native_roundtrip_preserve_pcm_and_names() {
        let root = fixture();
        let source = root.join("source");
        let mut w =
            TakeWriter::create_with_layout(&source, 44100, 2, ChannelLayout::new(3).unwrap())
                .unwrap();
        w.append_interleaved(&[1, -2, 8388607, -8388608, 500, -100, 42, 43, 44])
            .unwrap();
        let mut m = w.finish().unwrap();
        m.channel_names = vec!["Kick".into(), "Vox".into(), "Synth".into()];
        publish(&source, &m).unwrap();
        let tracks = root.join("tracks");
        export_tracks(&source, &tracks).unwrap();
        let listing: serde_json::Value =
            serde_json::from_reader(File::open(tracks.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(listing["tracks"][1]["name"], "Vox");
        let tracks_import = root.join("tracks-import");
        let track_manifest = import_tracks(&tracks, &tracks_import).unwrap();
        assert_eq!(track_manifest.channel_names, m.channel_names);
        let listing_path = tracks.join("manifest.json");
        let mut bad_listing: serde_json::Value =
            serde_json::from_reader(File::open(&listing_path).unwrap()).unwrap();
        bad_listing["frames"] = 4.into();
        serde_json::to_writer(File::create(&listing_path).unwrap(), &bad_listing).unwrap();
        assert!(import_tracks(&tracks, &root.join("mismatched")).is_err());
        assert!(!root.join("mismatched").exists());

        assert_eq!(
            waveform_bytes(&tracks_import, &track_manifest),
            waveform_bytes(&source, &m)
        );
        let mut mono = File::open(tracks.join("02 Vox.wav")).unwrap();
        let parsed = parse(&mut mono).unwrap();
        assert_eq!((parsed.channels, parsed.frames, parsed.rate), (1, 3, 44100));
        mono.seek(SeekFrom::Start(parsed.offset)).unwrap();
        let mut data = [0u8; 9];
        mono.read_exact(&mut data).unwrap();
        assert_eq!(data, [254, 255, 255, 244, 1, 0, 43, 0, 0]);
        let wav = root.join("out.wav");
        export_wav(&source, &wav).unwrap();
        let imported = root.join("imported");
        assert_eq!(
            import_wav(&wav, &imported).unwrap().channel_names,
            m.channel_names
        );
        let mut original = Vec::new();
        for s in &m.segments {
            let mut b = fs::read(source.join(&s.file)).unwrap();
            original.extend(b.drain(44..));
        }
        let im = read_manifest(&imported).unwrap();
        let mut actual = Vec::new();
        for s in &im.segments {
            let mut b = fs::read(imported.join(&s.file)).unwrap();
            actual.extend(b.drain(44..));
        }
        assert_eq!(actual, original);
        assert_eq!(im.frames, 3);
        assert_eq!(im.sample_rate, 44100);
        assert_eq!(copy_take(&source, &root.join("copy")).unwrap(), m);
        assert!(export_wav(&source, &wav).is_err());
        assert!(import_wav(&wav, &imported).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_truncation_incomplete_and_bad_format_without_leaving_destination() {
        let root = fixture();
        let source = root.join("source");
        let mut w =
            TakeWriter::create_with_layout(&source, 48000, 10, ChannelLayout::new(1).unwrap())
                .unwrap();
        w.append_interleaved(&[1, 2]).unwrap();
        w.finish().unwrap();
        let wav = root.join("out.wav");
        export_wav(&source, &wav).unwrap();
        let mut bytes = fs::read(&wav).unwrap();
        bytes.pop();
        fs::write(&wav, &bytes).unwrap();
        assert!(import_wav(&wav, &root.join("bad")).is_err());
        assert!(!root.join("bad").exists());
        let mut m = read_manifest(&source).unwrap();
        m.complete = false;
        publish(&source, &m).unwrap();
        assert!(copy_take(&source, &root.join("bad-native")).is_err());
        assert!(!root.join("bad-native").exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".openfader-transfer-")));
        fs::remove_dir_all(root).unwrap();
    }
}

/// Export exactly [start_frame, end_frame) and explicitly selected zero-based
/// channels as interleaved lossless PCM24 WAV. Selection order is preserved.
/// No inferred active channels, destination overwrite or source modification.
pub fn export_range_wav(
    source: &Path,
    destination: &Path,
    start_frame: u64,
    end_frame: u64,
    channels: &[usize],
) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source).export_at("validate export source take", source)?;
    validate_range(&m, start_frame, end_frame, channels)?;
    let gain = crate::take_gain::linear(&m)?;
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content");
    let mut out = BufWriter::new(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .export_at("create staged WAV", &staged)?,
    );
    export_header(
        &mut out,
        m.sample_rate,
        end_frame - start_frame,
        ChannelLayout::new(channels.len() as u16)?,
        0,
    )?;
    visit_range(source, &m, start_frame, end_frame, |frame| {
        for &channel in channels {
            let at = channel * 3;
            let sample = crate::pcm24_sample(&frame[at..at + 3]);
            out.write_all(&crate::take_gain::pcm24(sample, gain).to_le_bytes()[..3])?;
        }
        Ok(())
    })?;
    if !((end_frame - start_frame) * channels.len() as u64 * 3).is_multiple_of(2) {
        out.write_all(&[0])?;
    }
    out.flush().export_at("flush staged WAV", &staged)?;
    out.get_ref()
        .sync_all()
        .export_at("sync staged WAV", &staged)?;
    drop(out);
    commit_file(&staged, destination)?;
    Ok(m)
}
fn validate_range(m: &TakeManifest, start: u64, end: u64, channels: &[usize]) -> io::Result<()> {
    if start >= end
        || end > m.frames
        || channels.is_empty()
        || channels.len() > usize::from(m.channels)
        || channels.iter().any(|c| *c >= usize::from(m.channels))
    {
        return Err(invalid("invalid frame range or explicit channel selection"));
    }
    let mut sorted = channels.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != channels.len() {
        return Err(invalid("duplicate channel selection"));
    }
    Ok(())
}
fn visit_range(
    source: &Path,
    m: &TakeManifest,
    start: u64,
    end: u64,
    mut visit: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let frame_bytes = usize::from(m.channels) * 3;
    let mut block = vec![0u8; frame_bytes * 8192];
    for segment in &m.segments {
        let lo = start.max(segment.start_frame);
        let hi = end.min(segment.start_frame + segment.frames);
        if lo >= hi {
            continue;
        }
        let segment_path = source.join(&segment.file);
        let mut input =
            File::open(&segment_path).export_at("open recorded audio segment", &segment_path)?;
        input
            .seek(SeekFrom::Start(
                44 + (lo - segment.start_frame) * frame_bytes as u64,
            ))
            .export_at("seek recorded audio segment", &segment_path)?;
        let mut left = hi - lo;
        while left > 0 {
            let frames = left.min(8192) as usize;
            input
                .read_exact(&mut block[..frames * frame_bytes])
                .export_at("read recorded audio segment", &segment_path)?;
            for frame in block[..frames * frame_bytes].chunks_exact(frame_bytes) {
                visit(frame)?;
            }
            left -= frames as u64;
        }
    }
    Ok(())
}
/// Write and sync a new pretty-printed JSON manifest. The file is closed on
/// return, since Windows cannot rename a staging directory with it open.
fn write_manifest(path: &Path, value: &serde_json::Value, what: &str) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .export_at(&format!("create {what}"), path)?;
    serde_json::to_writer_pretty(&mut f, value)
        .map_err(io::Error::from)
        .export_at(&format!("write {what}"), path)?;
    f.sync_all().export_at(&format!("sync {what}"), path)
}
/// Export mono WAV files for only the explicitly selected active channels.
pub fn export_range_tracks(
    source: &Path,
    destination: &Path,
    start: u64,
    end: u64,
    active_channels: &[usize],
) -> io::Result<TakeManifest> {
    no_target(destination)?;
    let m = validate_take(source).export_at("validate export source take", source)?;
    validate_range(&m, start, end, active_channels)?;
    let tmp = stage(destination)?;
    let mut tracks = Vec::new();
    for &channel in active_channels {
        let name = format!("track-{:03}.wav", channel + 1);
        let path = tmp.0.join(&name);
        export_range_wav(source, &path, start, end, &[channel])
            .export_at("export selected mono WAV track", &path)?;
        tracks.push(serde_json::json!({"file":name,"source_channel":channel,"name":m.channel_names.get(channel)}));
    }
    write_manifest(
        &tmp.0.join("tracks.json"),
        &serde_json::json!({"version":1,"sample_rate":m.sample_rate,"start_frame":start,"frames":end-start,"tracks":tracks}),
        "track manifest",
    )?;
    commit_dir(&tmp.0, destination)
        .export_at("publish selected WAV track directory", destination)?;
    Ok(m)
}
/// MP3 is an explicit external dependency. Arguments go directly to ffmpeg,
/// never through a shell. The selected channels are summed to mono with fixed
/// 1/N gain (no peak normalization); take gain is applied before summing.
pub fn export_range_mp3(
    source: &Path,
    destination: &Path,
    start: u64,
    end: u64,
    channels: &[usize],
) -> io::Result<TakeManifest> {
    export_range_mp3_with_encoder(
        source,
        destination,
        start,
        end,
        channels,
        Path::new("ffmpeg"),
    )
}
/// Same export with an explicitly selected ffmpeg executable (for packaged hosts).
pub fn export_range_mp3_with_encoder(
    source: &Path,
    destination: &Path,
    start: u64,
    end: u64,
    channels: &[usize],
    encoder: &Path,
) -> io::Result<TakeManifest> {
    use std::process::{Command, Stdio};
    no_target(destination)?;
    let m = validate_take(source).export_at("validate export source take", source)?;
    validate_range(&m, start, end, channels)?;
    let probe = Command::new(encoder)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| {
            io::Error::new(e.kind(), format!("MP3 export requires ffmpeg on PATH: {e}"))
        })?;
    if !probe.success() {
        return Err(invalid(
            "ffmpeg availability check failed; MP3 export unavailable",
        ));
    }
    let gain = crate::take_gain::linear(&m)?;
    let tmp = stage(destination)?;
    let staged = tmp.0.join("content.mp3");
    let mut child = Command::new(encoder)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-n",
            "-f",
            "s24le",
            "-ar",
        ])
        .arg(m.sample_rate.to_string())
        .args([
            "-ac",
            "1",
            "-i",
            "pipe:0",
            "-codec:a",
            "libmp3lame",
            "-q:a",
            "2",
            "-f",
            "mp3",
        ])
        .arg(&staged)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .export_at("launch ffmpeg MP3 encoder", encoder)?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| invalid("ffmpeg stdin unavailable"))?;
    let streamed = (|| {
        let mut buffer = BufWriter::new(&mut input);
        visit_range(source, &m, start, end, |frame| {
            let mut sum = 0i64;
            for &c in channels {
                let at = c * 3;
                let sample = crate::pcm24_sample(&frame[at..at + 3]);
                sum += i64::from(crate::take_gain::pcm24(sample, gain));
            }
            buffer.write_all(&((sum / channels.len() as i64) as i32).to_le_bytes()[..3])
        })?;
        buffer.flush()
    })();
    drop(input);
    let result = child
        .wait_with_output()
        .export_at("wait for ffmpeg MP3 encoding", &staged)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "ffmpeg MP3 encoding failed: {}",
            String::from_utf8_lossy(&result.stderr)
        )));
    }
    streamed.export_at("stream selected audio into ffmpeg", &staged)?;
    // Windows FlushFileBuffers requires write access. Reopen only the completed
    // staging file, without create/truncate, and drop the handle before publish.
    let completed = OpenOptions::new()
        .write(true)
        .open(&staged)
        .export_at("reopen encoded MP3 with write access", &staged)?;
    completed
        .sync_all()
        .export_at("sync encoded MP3", &staged)?;
    drop(completed);
    commit_file(&staged, destination)?;
    Ok(m)
}
/// Sampling options are explicit: callers may choose sample_rate frames for a
/// one-second window and sample_rate * 20 for a twenty-second stride. This is
/// sampled peak detection, not a guarantee that unsampled audio is silent.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ActiveChannelAnalysisOptions {
    pub threshold_dbfs: f64,
    pub window_frames: u64,
    pub stride_frames: u64,
    pub always_include: Vec<usize>,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AnalysisWindow {
    pub start_frame: u64,
    pub end_frame: u64,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ActiveChannelAnalysis {
    pub channels: Vec<usize>,
    /// One entry per actual source channel, zero-based; None means sampled silence.
    pub peaks_dbfs: Vec<Option<f64>>,
    pub peak_absolute_pcm24: Vec<u32>,
    pub sampled_frames: u64,
    pub windows: Vec<AnalysisWindow>,
    pub total_frames: u64,
    pub sample_rate: u32,
    pub channel_count: u16,
    pub window_frames: u64,
    pub stride_frames: u64,
    pub threshold_dbfs: f64,
    pub always_include: Vec<usize>,
    pub signal_basis: String,
}
/// Read a complete take in bounded blocks, sampling the requested windows. No
/// files are created, changed or deleted. Peaks use raw PCM24 before take gain;
/// quiet/unsampled activity can be excluded and the complete schedule is returned.
pub fn analyze_active_channels(
    source: &Path,
    options: &ActiveChannelAnalysisOptions,
) -> io::Result<ActiveChannelAnalysis> {
    let m = validate_take(source).export_at("validate export source take", source)?;
    if !options.threshold_dbfs.is_finite()
        || options.threshold_dbfs > 0.0
        || options.window_frames == 0
        || options.stride_frames < options.window_frames
    {
        return Err(invalid("analysis requires finite threshold_dbfs <= 0, positive window_frames and stride_frames >= window_frames"));
    }
    let mut included = options.always_include.clone();
    included.sort_unstable();
    included.dedup();
    if included.len() != options.always_include.len()
        || included.iter().any(|c| *c >= usize::from(m.channels))
    {
        return Err(invalid(
            "always_include requires distinct actual zero-based channel indices",
        ));
    }
    let mut peaks = vec![0u32; usize::from(m.channels)];
    let mut windows = Vec::new();
    let mut sampled_frames = 0u64;
    let mut start = 0u64;
    while start < m.frames {
        let end = start.saturating_add(options.window_frames).min(m.frames);
        visit_range(source, &m, start, end, |frame| {
            for (channel, sample) in frame.as_chunks::<3>().0.iter().enumerate() {
                let value = crate::pcm24_sample(sample);
                peaks[channel] = peaks[channel].max(value.unsigned_abs());
            }
            Ok(())
        })?;
        sampled_frames += end - start;
        windows.push(AnalysisWindow {
            start_frame: start,
            end_frame: end,
        });
        let Some(next) = start.checked_add(options.stride_frames) else {
            break;
        };
        start = next;
    }
    let peaks_dbfs: Vec<Option<f64>> = peaks
        .iter()
        .map(|p| (*p != 0).then(|| 20.0 * (f64::from(*p) / 8_388_608.0).log10()))
        .collect();
    let channels = peaks_dbfs
        .iter()
        .enumerate()
        .filter_map(|(channel, peak)| {
            (included.binary_search(&channel).is_ok()
                || peak.is_some_and(|p| p >= options.threshold_dbfs))
            .then_some(channel)
        })
        .collect();
    Ok(ActiveChannelAnalysis {channels,peaks_dbfs,peak_absolute_pcm24:peaks,sampled_frames,windows,total_frames:m.frames,sample_rate:m.sample_rate,channel_count:m.channels,window_frames:options.window_frames,stride_frames:options.stride_frames,threshold_dbfs:options.threshold_dbfs,always_include:options.always_include.clone(),signal_basis:"sampled raw recorded PCM24 peaks before saved take gain; 0 dBFS = absolute 8388608; unsampled activity is unknown; channel indices are zero-based".into()})
}

/// Export a full-service MP3, snapshot-derived section MP3s, and explicit active
/// channel WAV tracks for every section in one new directory. Numeric filenames
/// avoid interpreting snapshot labels as paths; sections.json retains verbatim labels.
/// Compatibility: MP3 averages these same selected channels. Use
/// export_sections_with_options to choose an independent explicit main mix pair.
pub fn export_sections(
    source: &Path,
    destination: &Path,
    active_channels: &[usize],
) -> io::Result<Vec<crate::annotations::Section>> {
    export_sections_with_options(source, destination, active_channels, active_channels)
}
/// Export MP3 using only the explicitly selected mix channels (for example an
/// explicitly mapped main LR pair), independently of selected active raw tracks.
/// No main-bus mapping is inferred. MP3 is mono average of mix_channels; section
/// WAV and multitracks use track_channels. The compatibility wrapper above uses
/// its selected channels for both purposes.
pub fn export_sections_with_options(
    source: &Path,
    destination: &Path,
    track_channels: &[usize],
    mix_channels: &[usize],
) -> io::Result<Vec<crate::annotations::Section>> {
    no_target(destination)?;
    let m = validate_take(source).export_at("validate export source take", source)?;
    validate_range(&m, 0, m.frames, track_channels)?;
    validate_range(&m, 0, m.frames, mix_channels)?;
    let sections = crate::annotations::sections(source)
        .export_at("derive snapshot section boundaries", source)?;
    let tmp = stage(destination)?;
    let path = tmp.0.join("full-service.mp3");
    export_range_mp3(source, &path, 0, m.frames, mix_channels)
        .export_at("encode and publish full-service MP3", &path)?;
    let path = tmp.0.join("full-service-tracks");
    export_range_tracks(source, &path, 0, m.frames, track_channels)
        .export_at("export full-service selected WAV tracks", &path)?;
    for s in &sections {
        let prefix = format!("section-{:03}", s.index + 1);
        let (start, end) = (s.start_frame, s.end_frame);
        let path = tmp.0.join(format!("{prefix}.mp3"));
        export_range_mp3(source, &path, start, end, mix_channels)
            .export_at("encode and publish section MP3", &path)?;
        let path = tmp.0.join(format!("{prefix}.wav"));
        export_range_wav(source, &path, start, end, track_channels)
            .export_at("export section interleaved WAV", &path)?;
        let path = tmp.0.join(format!("{prefix}-tracks"));
        export_range_tracks(source, &path, start, end, track_channels)
            .export_at("export section selected WAV tracks", &path)?;
    }
    write_manifest(
        &tmp.0.join("sections.json"),
        &serde_json::json!({"version":1,"source_take":source.file_name().and_then(|s|s.to_str()),"active_channels":track_channels,"track_channels":track_channels,"mix_channels":mix_channels,"channel_index_base":0,"mp3_mix":"mono sum of explicit mix_channels at fixed 1/N gain; saved take gain applied before sum; independent of selected raw tracks","sections":sections}),
        "section manifest",
    )?;
    commit_dir(&tmp.0, destination).export_at("publish complete section bundle", destination)?;
    Ok(sections)
}

#[cfg(test)]
mod range_export_tests {
    use super::*;
    #[test]
    fn sections_stream_exact_selected_pcm_across_segments_without_overwrite() {
        for channels in [2, 5] {
            let root = std::env::temp_dir().join(format!(
                "range-export-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let source = root.join("take");
            let mut w = TakeWriter::create_with_layout(
                &source,
                48000,
                3,
                ChannelLayout::new(channels).unwrap(),
            )
            .unwrap();
            let samples: Vec<i32> = (0..7)
                .flat_map(|frame| (0..channels).map(move |ch| frame * 100 + i32::from(ch)))
                .collect();
            w.append_interleaved(&samples).unwrap();
            w.finish().unwrap();
            let dest = root.join("section.wav");
            export_range_wav(&source, &dest, 2, 6, &[usize::from(channels) - 1, 0]).unwrap();
            let mut f = File::open(&dest).unwrap();
            let wav = parse(&mut f).unwrap();
            assert_eq!((wav.frames, wav.channels), (4, 2));
            f.seek(SeekFrom::Start(wav.offset)).unwrap();
            let mut data = vec![0; 24];
            f.read_exact(&mut data).unwrap();
            let expected: Vec<u8> = (2..6)
                .flat_map(|frame| [frame * 100 + i32::from(channels) - 1, frame * 100])
                .flat_map(|s| s.to_le_bytes()[..3].to_vec())
                .collect();
            assert_eq!(data, expected);
            assert!(export_range_wav(&source, &dest, 0, 1, &[0]).is_err());
            assert!(export_range_wav(&source, &root.join("bad.wav"), 0, 8, &[0]).is_err());
            assert!(export_range_wav(&source, &root.join("bad.wav"), 0, 1, &[0, 0]).is_err());
            export_range_tracks(&source, &root.join("tracks"), 1, 4, &[1]).unwrap();
            assert!(root.join("tracks/track-002.wav").exists());
            assert!(!root.join("tracks/track-001.wav").exists());
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn mp3_dependency_failure_and_real_encoder_preserve_sources() {
        let root = std::env::temp_dir().join(format!(
            "mp3-export-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("take");
        let mut w =
            TakeWriter::create_with_layout(&source, 48000, 1024, ChannelLayout::new(3).unwrap())
                .unwrap();
        let samples: Vec<i32> = (0..4800)
            .flat_map(|i| [if i % 100 < 50 { 1000000 } else { -1000000 }, 0, 200000])
            .collect();
        w.append_interleaved(&samples).unwrap();
        w.finish().unwrap();
        let before = fs::read(source.join("manifest.json")).unwrap();
        let missing = root.join("missing.mp3");
        let err = export_range_mp3_with_encoder(
            &source,
            &missing,
            0,
            4800,
            &[0, 2],
            &root.join("nonexistent-ffmpeg"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("requires ffmpeg"));
        assert!(!missing.exists());
        // Exercise the real dependency when present, without requiring it for
        // lossless storage tests or silently treating absence as MP3 success.
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            let dest = root.join("mix.mp3");
            export_range_mp3(&source, &dest, 0, 4800, &[0, 2]).unwrap();
            let decoded = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&dest)
                .args(["-f", "s24le", "-acodec", "pcm_s24le", "pipe:1"])
                .output()
                .unwrap();
            assert!(decoded.status.success());
            assert_eq!(decoded.stdout.len(), 4800 * 3);
            assert!(export_range_mp3(&source, &dest, 0, 4800, &[0]).is_err());
            let sections = export_sections(&source, &root.join("sections"), &[0, 2]).unwrap();
            assert_eq!(sections.len(), 1);
            assert!(root.join("sections/full-service.mp3").exists());
            assert!(root
                .join("sections/section-001-tracks/track-003.wav")
                .exists());
            assert!(!root
                .join("sections/section-001-tracks/track-002.wav")
                .exists());
        }
        assert_eq!(fs::read(source.join("manifest.json")).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sampled_active_channels_report_peaks_windows_and_explicit_inclusions() {
        for channels in [2u16, 5] {
            let root = std::env::temp_dir().join(format!(
                "active-analysis-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let source = root.join("take");
            let mut writer = TakeWriter::create_with_layout(
                &source,
                48000,
                7,
                ChannelLayout::new(channels).unwrap(),
            )
            .unwrap();
            let mut samples = vec![0i32; 45 * usize::from(channels)];
            samples[0] = 1_000_000;
            samples[15 * usize::from(channels) + 1] = 2_000_000;
            if channels == 5 {
                samples[42 * 5 + 4] = 400_000;
                samples[20 * 5 + 3] = 5;
            }
            writer.append_interleaved(&samples).unwrap();
            writer.finish().unwrap();
            let before = fs::read(source.join("manifest.json")).unwrap();
            let options = ActiveChannelAnalysisOptions {
                threshold_dbfs: -40.0,
                window_frames: 10,
                stride_frames: 20,
                always_include: vec![if channels == 2 { 1 } else { 2 }],
            };
            let result = analyze_active_channels(&source, &options).unwrap();
            assert_eq!(
                result.channels,
                if channels == 2 {
                    vec![0, 1]
                } else {
                    vec![0, 2, 4]
                }
            );
            assert_eq!(result.peak_absolute_pcm24[0], 1_000_000);
            assert_eq!(result.peak_absolute_pcm24[1], 0);
            assert_eq!(result.peaks_dbfs[1], None);
            assert!(
                (result.peaks_dbfs[0].unwrap() - 20.0 * (1_000_000.0f64 / 8_388_608.0).log10())
                    .abs()
                    < 1e-10
            );
            assert_eq!(result.sampled_frames, 25);
            assert_eq!(result.total_frames, 45);
            assert_eq!(result.channel_count, channels);
            assert_eq!(
                result
                    .windows
                    .iter()
                    .map(|w| (w.start_frame, w.end_frame))
                    .collect::<Vec<_>>(),
                vec![(0, 10), (20, 30), (40, 45)]
            );
            assert!(serde_json::to_value(&result).unwrap()["signal_basis"]
                .as_str()
                .unwrap()
                .contains("unsampled activity is unknown"));
            for bad in [
                ActiveChannelAnalysisOptions {
                    threshold_dbfs: f64::NAN,
                    ..options.clone()
                },
                ActiveChannelAnalysisOptions {
                    window_frames: 0,
                    ..options.clone()
                },
                ActiveChannelAnalysisOptions {
                    stride_frames: 5,
                    ..options.clone()
                },
                ActiveChannelAnalysisOptions {
                    always_include: vec![usize::from(channels)],
                    ..options.clone()
                },
                ActiveChannelAnalysisOptions {
                    always_include: vec![0, 0],
                    ..options.clone()
                },
            ] {
                assert!(analyze_active_channels(&source, &bad).is_err());
            }
            assert_eq!(fs::read(source.join("manifest.json")).unwrap(), before);
            assert!(!source.join("annotations.lock").exists());
            fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn section_mp3_uses_independent_explicit_mix_while_raw_tracks_retain_signal() {
        if !std::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return;
        }
        for channels in [2u16, 5] {
            let root = std::env::temp_dir().join(format!(
                "explicit-section-mix-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let source = root.join("take");
            let mut writer = TakeWriter::create_with_layout(
                &source,
                48000,
                2000,
                ChannelLayout::new(channels).unwrap(),
            )
            .unwrap();
            let mut samples = vec![0i32; 4800 * usize::from(channels)];
            for frame in 0..4800 {
                samples[frame * usize::from(channels)] = if frame % 100 < 50 {
                    4_000_000
                } else {
                    -4_000_000
                };
            }
            writer.append_interleaved(&samples).unwrap();
            writer.finish().unwrap();
            let mix = if channels == 2 { vec![1] } else { vec![3, 4] };
            let destination = root.join("sections");
            export_sections_with_options(&source, &destination, &[0], &mix).unwrap();
            let metadata: serde_json::Value =
                serde_json::from_reader(File::open(destination.join("sections.json")).unwrap())
                    .unwrap();
            assert_eq!(metadata["mix_channels"], serde_json::json!(mix));
            assert_eq!(metadata["track_channels"], serde_json::json!([0]));
            for name in ["full-service.mp3", "section-001.mp3"] {
                let decoded = std::process::Command::new("ffmpeg")
                    .args(["-v", "error", "-i"])
                    .arg(destination.join(name))
                    .args(["-f", "s24le", "-acodec", "pcm_s24le", "pipe:1"])
                    .output()
                    .unwrap();
                assert!(decoded.status.success());
                assert_eq!(decoded.stdout.len(), 4800 * 3);
                assert!(
                    decoded.stdout.iter().all(|b| *b == 0),
                    "raw channel signal leaked into explicit silent mix"
                );
            }
            let mut raw =
                File::open(destination.join("full-service-tracks/track-001.wav")).unwrap();
            let wav = parse(&mut raw).unwrap();
            raw.seek(SeekFrom::Start(wav.offset)).unwrap();
            let mut first = [0u8; 3];
            raw.read_exact(&mut first).unwrap();
            assert_eq!(first, 4_000_000i32.to_le_bytes()[..3]);
            assert!(!destination
                .join("full-service-tracks/track-002.wav")
                .exists());
            fs::remove_dir_all(root).unwrap();
        }
    }
}
