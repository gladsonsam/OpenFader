//! Finding plugins. Every file is loaded in a process of its own, because
//! some crash or hang, and only again when it has changed.
#[cfg(feature = "host")]
use crate::{format, host};
use crate::{
    model::{format_of, PluginInfo},
    protocol::ScanReply,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, Metadata},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, UNIX_EPOCH},
};

const VERSION: u32 = 1;
/// Time for one file. Files that need longer get one more, longer try after
/// all others: a large plugin's first load after a start of the computer can
/// take that much.
const LIMIT: Duration = Duration::from_secs(10);
const SECOND_LIMIT: Duration = Duration::from_secs(60);
/// The same when the user asked to try the failed files again.
const PATIENT_LIMIT: Duration = Duration::from_secs(180);
/// A file that goes on finding plugins gets this much in all.
const PROGRESS_LIMIT: Duration = Duration::from_secs(900);
/// Time for a person to answer a dialog of the plugin, such as a licence.
const DIALOG_LIMIT: Duration = Duration::from_secs(300);
const DEEPEST: usize = 8;
const LONGEST_REPLY: u64 = 32 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    Loaded { plugins: Vec<PluginInfo> },
    Crashed,
    TimedOut,
    NotLoadable { reason: String },
}

/// What was found in one file, and which version of the file that was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanEntry {
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// Results by path. Store it and give it to the next scan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanCache {
    pub version: u32,
    pub files: BTreeMap<String, ScanEntry>,
    /// Slow files get more time in the next scan.
    #[serde(skip)]
    patient: bool,
}

impl Default for ScanCache {
    fn default() -> Self {
        Self {
            version: VERSION,
            files: BTreeMap::new(),
            patient: false,
        }
    }
}

impl ScanCache {
    pub fn plugins(&self) -> impl Iterator<Item = &PluginInfo> {
        self.files.values().flat_map(|entry| match &entry.outcome {
            Outcome::Loaded { plugins } => plugins.as_slice(),
            _ => &[],
        })
    }

    /// For a scan that tries the failed files again.
    pub fn without_failures(mut self) -> Self {
        let loaded = |entry: &ScanEntry| matches!(entry.outcome, Outcome::Loaded { .. });
        self.files.retain(|_, entry| loaded(entry));
        self.patient = true;
        self
    }
}

#[derive(Clone, Debug)]
pub struct Progress<'a> {
    /// Files looked at so far, of `total` new or changed ones.
    pub done: usize,
    pub total: usize,
    /// The file that is loaded now.
    pub file: &'a Path,
}

/// Where plugins are installed on this system.
pub fn default_folders() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let mut folders: Vec<PathBuf> = var("CLAP_PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    #[cfg(windows)]
    for (base, inner) in [
        ("COMMONPROGRAMFILES", ""),
        ("LOCALAPPDATA", r"Programs\Common"),
    ] {
        if let Some(base) = var(base) {
            let base = Path::new(&base).join(inner);
            folders.extend([base.join("VST3"), base.join("CLAP")]);
        }
    }
    #[cfg(target_os = "macos")]
    for base in [Some("/".into()), var("HOME")].into_iter().flatten() {
        let base = Path::new(&base).join("Library/Audio/Plug-Ins");
        folders.extend([base.join("VST3"), base.join("CLAP")]);
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = var("HOME") {
            let home = Path::new(&home);
            folders.extend([home.join(".vst3"), home.join(".clap")]);
        }
        for base in [
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/lib64",
            "/usr/local/lib",
        ] {
            folders.extend([Path::new(base).join("vst3"), Path::new(base).join("clap")]);
        }
    }
    folders.retain(|folder| folder.is_absolute());
    folders
}

/// Plugin files and bundles below these folders, each once.
pub fn find_files(folders: &[PathBuf]) -> Vec<PathBuf> {
    let (mut found, mut seen) = (BTreeMap::new(), BTreeSet::new());
    for folder in folders {
        search(folder, DEEPEST, &mut seen, &mut found);
    }
    let mut files: Vec<PathBuf> = found.into_values().collect();
    files.sort();
    files
}

/// `seen` holds the real paths of folders, so links cannot lead in circles;
/// `found` maps the real path of a file to the first path that led to it.
fn search(
    folder: &Path,
    depth: usize,
    seen: &mut BTreeSet<PathBuf>,
    found: &mut BTreeMap<PathBuf, PathBuf>,
) {
    let Ok(real) = folder.canonicalize() else {
        return;
    };
    if depth == 0 || !seen.insert(real) {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let plugin = format_of(&path).is_some();
        if plugin && (meta.is_file() || path.join("Contents").is_dir()) {
            if let Ok(real) = path.canonicalize() {
                found.entry(real).or_insert(path);
            }
        } else if meta.is_dir() {
            search(&path, depth - 1, seen, found);
        }
    }
}

/// Size and time of a file, or of everything a bundle would load.
fn fingerprint(path: &Path) -> Option<(u64, u64)> {
    let modified = |meta: &Metadata| {
        let age = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(age.as_millis() as u64)
    };
    let meta = fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return Some((meta.len(), modified(&meta).unwrap_or(0)));
    }
    let (mut size, mut newest) = (0, modified(&meta).unwrap_or(0));
    let inside = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten();
    for folder in inside(&path.join("Contents")) {
        let parts = inside(&folder.path()).map(|entry| entry.path());
        for part in parts.chain([folder.path()]) {
            if let Ok(meta) = fs::metadata(part) {
                newest = newest.max(modified(&meta).unwrap_or(0));
                size += if meta.is_file() { meta.len() } else { 0 };
            }
        }
    }
    Some((size, newest))
}

/// Look at all files below `folders`, one process of `host_program` for each
/// new or changed one. Files that are gone are dropped. When `cancelled` says
/// so, files not looked at yet keep what is known about them.
pub fn scan_all(
    host_program: &Path,
    folders: &[PathBuf],
    known: &ScanCache,
    mut progress: impl FnMut(Progress),
    cancelled: impl Fn() -> bool,
) -> ScanCache {
    let mut cache = ScanCache::default();
    let mut wanted = Vec::new();
    for file in find_files(folders) {
        let Some((size, modified)) = fingerprint(&file) else {
            continue;
        };
        let name = file.to_string_lossy().into_owned();
        match known.files.get(&name).filter(|_| known.version == VERSION) {
            Some(entry) if (entry.size, entry.modified) == (size, modified) => {
                cache.files.insert(name, entry.clone());
            }
            _ => wanted.push((file, name, size, modified)),
        }
    }
    let total = wanted.len();
    let mut slow = Vec::new();
    for (done, (file, name, size, modified)) in wanted.iter().enumerate() {
        progress(Progress { done, total, file });
        let Some(outcome) = scan_apart(host_program, file, LIMIT, &cancelled) else {
            break;
        };
        if outcome == Outcome::TimedOut {
            slow.push((file, name));
        }
        let entry = ScanEntry {
            size: *size,
            modified: *modified,
            outcome,
        };
        cache.files.insert(name.clone(), entry);
    }
    let second = if known.patient {
        PATIENT_LIMIT
    } else {
        SECOND_LIMIT
    };
    for (file, name) in slow {
        progress(Progress {
            done: total,
            total,
            file,
        });
        let Some(outcome) = scan_apart(host_program, file, second, &cancelled) else {
            break;
        };
        if let Some(entry) = cache.files.get_mut(name) {
            entry.outcome = outcome;
        }
    }
    if cancelled() {
        for (_, name, ..) in &wanted {
            if let Some(entry) = known.files.get(name).filter(|_| known.version == VERSION) {
                cache
                    .files
                    .entry(name.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
    }
    cache
}

/// `None` when cancelled.
fn scan_apart(
    host_program: &Path,
    file: &Path,
    limit: Duration,
    cancelled: &impl Fn() -> bool,
) -> Option<Outcome> {
    let failed = |reason: String| Some(Outcome::NotLoadable { reason });
    if cancelled() {
        return None;
    }
    let mut command = Command::new(host_program);
    command
        .arg("--scan")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
    );
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("The plugin host could not be started: {e}")),
    };
    let (sender, replies) = mpsc::channel();
    let output = child.stdout.take();
    std::thread::spawn(move || {
        let mut output = output.map(|output| BufReader::new(output.take(LONGEST_REPLY)));
        loop {
            let mut reply = Vec::new();
            // Not up to the end: a program the plugin started may keep the
            // pipe open.
            if let Some(output) = &mut output {
                let _ = output.read_until(b'\n', &mut reply);
            }
            // An empty line says that it goes on.
            let more = reply == b"\n";
            if sender.send(reply).is_err() || !more {
                return;
            }
        }
    });
    let start = Instant::now();
    let mut deadline = start + limit;
    let mut dialog = false;
    // A crash closes the pipe, which ends the reply as well.
    let reply = loop {
        match replies.recv_timeout(Duration::from_millis(50)) {
            Ok(reply) if reply == b"\n" => {
                if start.elapsed() < PROGRESS_LIMIT {
                    deadline = Instant::now() + limit;
                }
            }
            Ok(reply) => break reply,
            Err(_) if cancelled() => {
                kill(&mut child);
                return None;
            }
            Err(_)
                if Instant::now() > deadline
                    && start.elapsed() < DIALOG_LIMIT
                    && crate::dialog::shown(child.id(), !dialog) =>
            {
                dialog = true;
                deadline = Instant::now() + limit;
            }
            Err(_) if Instant::now() > deadline => {
                kill(&mut child);
                return Some(Outcome::TimedOut);
            }
            Err(_) => {}
        }
    };
    kill(&mut child);
    Some(match serde_json::from_slice::<ScanReply>(&reply) {
        Ok(ScanReply {
            error: Some(reason),
            ..
        }) => Outcome::NotLoadable { reason },
        Ok(ScanReply { plugins, .. }) => Outcome::Loaded { plugins },
        Err(_) => Outcome::Crashed,
    })
}

/// End the process and what it started. Its answer is already here, or it has
/// had its time.
fn kill(child: &mut Child) {
    #[cfg(unix)]
    // SAFETY: the child leads its own group and was not waited for, so the
    // number is still its own.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// `--scan`: load one file, print one line, end.
#[cfg(feature = "host")]
pub fn run(file: &Path) -> ! {
    use std::io::Write;
    host::crash_silently();
    // In case nobody is left to end us.
    host::end_after(PROGRESS_LIMIT + PATIENT_LIMIT + LIMIT, 1);
    let Ok((_, out)) = host::take_stdio() else {
        host::end(1)
    };
    let out = std::sync::Arc::new(std::sync::Mutex::new(out));
    let alive = out.clone();
    std::thread::spawn(move || {
        let mut last = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = format::found_so_far();
            if now != last {
                last = now;
                if let Ok(mut out) = alive.lock() {
                    let _ = out.write_all(b"\n");
                }
            }
        }
    });
    let events = crate::host_loop::EventLoop::new();
    let loaded = match format_of(file) {
        Some(format) => format::load(format, file),
        None => Err("This is not a plugin file.".into()),
    };
    let reply = match &loaded {
        Ok(module) => ScanReply {
            plugins: module.plugins(),
            error: None,
        },
        Err(error) => ScanReply {
            plugins: Vec::new(),
            error: Some(error.clone()),
        },
    };
    let mut line = serde_json::to_vec(&reply).unwrap_or_default();
    line.push(b'\n');
    // Kept until the end: nothing may follow this line.
    let mut out = out.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sent = out.write_all(&line);
    drop(events);
    host::end(if sent.is_ok() { 0 } else { 1 })
}
