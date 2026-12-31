//! Serialized desktop audio worker. The service and streams remain on its thread.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use crate::disk_look::{self, DiskLook, DiskWatch};
use crate::insert_routes::InsertRoutes;
use crate::plugins::Plugins;
use crate::remote_access::RecorderPermit;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use crate::take_folders::TakeFolders;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use openfader_core::seen::Seen;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use std::{
    collections::VecDeque,
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

#[path = "soundcheck_backend.rs"]
pub mod soundcheck_backend;

#[cfg(any(windows, test))]
#[path = "device_scan.rs"]
mod device_scan;

// STOPPED confirms stream teardown, not successful finalization of the take.
fn capture_stop_error(reply: &Value) -> Option<String> {
    [&reply["status"]["error"], &reply["stop_error"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|message| !message.is_empty())
        .map(str::to_owned)
}

/// Saves a take that ended by itself, for example because the interface was
/// unplugged. The writer kept what it had, so nobody needs to ask for it. When
/// it cannot be saved the error goes on asking to recover the take.
fn keep_ended_take(
    service: &mut openfader_audio::RecorderService,
    status: Option<&Value>,
    recording_take: &mut Option<String>,
    capture_error: &mut Option<String>,
) {
    if let Some(status) = status.filter(|status| status["transport"] == "recording") {
        if let Some(id) = status["selected_take_id"].as_str() {
            if recording_take.as_deref() != Some(id) {
                *recording_take = Some(id.to_owned());
            }
        }
        return;
    }
    let Some(take) = recording_take.clone() else {
        return;
    };
    let Some(error) = capture_error.as_mut() else {
        *recording_take = None;
        return;
    };
    let lost = crate::capture_client::transport_closed(error)
        || crate::capture_client::transport_recoverable(error);
    if !lost && !error.contains("recover take") {
        *recording_take = None;
        return;
    }
    let saved = match service.take(&take) {
        // The recorder finished it, only its answer came late or never.
        Ok(manifest) if manifest.complete => {
            if lost && status.is_some() {
                *capture_error = None;
                *recording_take = None;
                return;
            }
            true
        }
        Ok(_) => match service.recover_take(&take) {
            Ok(_) => true,
            // It is still being written. The next look finds it.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(e) => {
                eprintln!("take {take} was not saved by itself: {e}");
                false
            }
        },
        Err(_) => false,
    };
    *recording_take = None;
    if saved && lost {
        *error = "recording ended: recorder failed; take saved".into();
    } else if saved {
        *error = error.replace("recover take", "take saved");
    }
}

pub(crate) fn recorder_device_matches(
    descriptor: &openfader_engine::drivers::RecorderDescriptor,
    device: &openfader_audio::DeviceInfo,
) -> bool {
    device.input_channels == descriptor.capture_channels
        && device.output_channels >= descriptor.output_channels
        && device.sample_rate > 0
        && matches_interface_name(descriptor, device)
}

fn matches_interface_name(
    descriptor: &openfader_engine::drivers::RecorderDescriptor,
    device: &openfader_audio::DeviceInfo,
) -> bool {
    fn tokens(name: &str) -> Vec<String> {
        name.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    }
    let words = tokens(&device.name);
    descriptor.interface_names.iter().any(|name| {
        let wanted = tokens(name);
        !wanted.is_empty() && words.windows(wanted.len()).any(|part| part == wanted)
    })
}

pub(crate) fn recorder_capture_matches(
    descriptor: &openfader_engine::drivers::RecorderDescriptor,
    device: &openfader_audio::DeviceInfo,
) -> bool {
    if device.input_channels != descriptor.capture_channels || device.sample_rate == 0 {
        return false;
    }
    // Model-specific names identify a capture-only endpoint. For a shared
    // manufacturer's ASIO name, require the driver's exact duplex layout.
    // This alias does not authorize automatic playback or routing changes.
    matches_interface_name(descriptor, device)
        || descriptor.capture_asio_driver.is_some_and(|name| {
            device.output_channels == descriptor.output_channels
                && device.name.eq_ignore_ascii_case(name)
                && device.id.split_once(':').is_some_and(|(host, driver)| {
                    host.eq_ignore_ascii_case("Asio") && driver.eq_ignore_ascii_case(name)
                })
        })
}

fn capture_interface_mismatch(
    descriptor: &openfader_engine::drivers::RecorderDescriptor,
    device: &openfader_audio::DeviceInfo,
) -> String {
    if device.input_channels != descriptor.capture_channels {
        return format!(
            "The mixer USB patch has {} inputs. {} reports {}. Choose the mixer’s full audio interface.",
            descriptor.capture_channels, device.name, device.input_channels
        );
    }
    format!(
        "The selected interface ({}, {} inputs and {} outputs) could not be matched to the mixer’s USB patch. Choose the mixer’s audio interface or use custom names.",
        device.name, device.input_channels, device.output_channels
    )
}

// Permissions travel outside the client-supplied JSON, including in the
// in-flight and completed-request cache. An ID alone cannot resume a start.
type Message = (Value, oneshot::Sender<Value>, Option<RecorderPermit>);
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
type Answer = (Value, Value, Option<RecorderPermit>);

/// The answers of the last commands. A client that lost one asks again within
/// seconds. Of older ones only the ID is known, so none is ever done twice.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[derive(Default)]
struct RequestCache {
    answers: HashMap<String, Answer>,
    /// The oldest first.
    order: VecDeque<(Instant, String)>,
    gone: Seen,
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl RequestCache {
    fn get(&self, id: &str) -> Option<&Answer> {
        self.answers.get(id)
    }
    /// Whether it was answered so long ago that the answer is not kept.
    fn gone(&self, id: &str) -> bool {
        self.gone.contains(id)
    }
    fn insert(&mut self, id: String, answer: Answer) {
        if self.answers.insert(id.clone(), answer).is_none() {
            self.order.push_back((Instant::now(), id));
        }
        while self.order.front().is_some_and(|(at, _)| {
            self.order.len() > 4096 || at.elapsed() > Duration::from_secs(600)
        }) {
            if let Some((_, id)) = self.order.pop_front() {
                self.answers.remove(&id);
                self.gone.insert(id.as_str());
            }
        }
    }
}

#[derive(Clone)]
pub struct Recorder {
    tx: tokio::sync::mpsc::UnboundedSender<Message>,
    /// The channels of the mixer that hear a live insert.
    routes: Option<InsertRoutes>,
}

impl Recorder {
    #[cfg(test)]
    pub(crate) fn with_test_mailbox(
        pairs: tokio::sync::mpsc::UnboundedSender<(Value, oneshot::Sender<Value>)>,
    ) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
        tokio::spawn(async move {
            while let Some((value, reply, _)) = rx.recv().await {
                if pairs.send((value, reply)).is_err() {
                    break;
                }
            }
        });
        Self { tx, routes: None }
    }
    pub(crate) fn start(
        root: PathBuf,
        engine: std::sync::Arc<openfader_engine::Engine>,
        plugins: Option<Plugins>,
    ) -> Self {
        let config = crate::coordinator_backend::BackendConfig::new(
            root.join("routing-journal.json"),
            root.clone(),
        );
        let backend = crate::coordinator_backend::CoordinatorBackend::new(engine.clone(), config);
        let routes = InsertRoutes::new(root.clone(), engine.clone());
        let recorder = Self {
            routes: Some(routes.clone()),
            ..Self::start_with_backend(root, engine, Some(Box::new(backend)), plugins)
        };
        routes.watch(&recorder);
        recorder
    }
    pub(crate) fn insert_routes(&self) -> Option<&InsertRoutes> {
        self.routes.as_ref()
    }
    /// Inject a backend for the serialized recorder worker.
    pub(crate) fn start_with_backend(
        root: PathBuf,
        engine: std::sync::Arc<openfader_engine::Engine>,
        backend: Option<Box<dyn soundcheck_backend::SoundcheckBackend>>,
        plugins: Option<Plugins>,
    ) -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
        let worker_tx = tx.downgrade();
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(worker(root, rx, engine, backend, worker_tx, plugins));
        });
        Self { tx, routes: None }
    }
    pub(crate) fn downgrade(&self) -> WeakRecorder {
        WeakRecorder(self.tx.downgrade())
    }
    pub async fn request(&self, value: Value) -> Value {
        self.enqueue(value)
            .await
            .unwrap_or_else(|_| json!({"error":"recorder worker unavailable"}))
    }
    /// Admit requests synchronously in caller order; waiting for an earlier
    /// reply must not prevent a later Stop from reaching the worker.
    pub(crate) fn enqueue(&self, value: Value) -> oneshot::Receiver<Value> {
        self.enqueue_with_permit(value, None)
    }
    pub(crate) async fn request_with_permit(
        &self,
        value: Value,
        permit: Option<RecorderPermit>,
    ) -> Value {
        self.enqueue_with_permit(value, permit)
            .await
            .unwrap_or_else(|_| json!({"error":"recorder worker unavailable"}))
    }
    fn enqueue_with_permit(
        &self,
        value: Value,
        permit: Option<RecorderPermit>,
    ) -> oneshot::Receiver<Value> {
        let (tx, rx) = oneshot::channel();
        let value = ahead_of_the_queue(value);
        let _ = self.tx.send((value, tx, permit));
        rx
    }
}
/// Does not keep the recorder running.
pub(crate) struct WeakRecorder(tokio::sync::mpsc::WeakUnboundedSender<Message>);
impl WeakRecorder {
    pub(crate) fn upgrade(&self) -> Option<Recorder> {
        self.0.upgrade().map(|tx| Recorder { tx, routes: None })
    }
}

/// The worker may be busy for seconds. Turning live inserts off does not wait
/// for it, and a request to turn one on is void when that came after it.
fn ahead_of_the_queue(mut request: Value) -> Value {
    match request["command"]["action"].as_str() {
        Some("inserts_off") => crate::capture_client::inserts_off_now(),
        Some("arm_insert") if request["inserts_off_count"].is_null() => {
            request["inserts_off_count"] = json!(crate::capture_client::inserts_off_count());
        }
        _ => {}
    }
    request
}
// A playback handoff owns only a confirmed monitor-only capture helper.
// Keep the handle on any uncertain result; playback must not compete for ASIO.
struct MonitorHandoff {
    client: Option<crate::capture_client::CaptureClient>,
    stopped: Option<Value>,
    error: Option<String>,
}

/// A take whose recording has been asked for and has not begun.
struct OpeningTake {
    id: String,
    /// Its folder, when this start is the one that makes it.
    dir: Option<PathBuf>,
    ended: Option<oneshot::Receiver<()>>,
}
impl OpeningTake {
    fn new(root: &Path, id: &str, ended: Option<oneshot::Receiver<()>>) -> Self {
        let plain = Path::new(id).file_name() == Some(std::ffi::OsStr::new(id));
        Self {
            id: id.to_owned(),
            dir: Some(root.join(id)).filter(|dir| plain && dir.symlink_metadata().is_err()),
            ended,
        }
    }
    /// Take away what a start that came to nothing has made of the take, once
    /// its helper is gone. A take with audio stays.
    async fn discard(self) {
        let (Some(dir), Some(mut ended)) = (self.dir, self.ended) else {
            return;
        };
        let clean = move || {
            if dir.symlink_metadata().is_ok() {
                if let Err(e) = openfader_audio::discard_unstarted(&dir) {
                    eprintln!("the take that did not start stays: {e}");
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(1), &mut ended)
            .await
            .is_ok()
        {
            clean();
        } else {
            tokio::spawn(async move {
                let _ = ended.await;
                clean();
            });
        }
    }
}
/// The commands that begin to play a take.
fn enters_playback(action: &str) -> bool {
    matches!(
        action,
        "enter_soundcheck" | "enter_manual_soundcheck" | "listen_take"
    )
}
/// Whether an operation works on the files of a take, and waits for their disk.
fn needs_disk(action: &str) -> bool {
    enters_playback(action)
        || matches!(
            action,
            "start_recording"
                | "prepare_soundcheck"
                | "import_take"
                | "export_take"
                | "delete_take"
                | "rename_take"
                | "recover_take"
                | "set_take_gain"
                | "set_track_mix"
        )
}
/// Whether an operation leaves the mixer as it is, so that nothing has to be
/// recovered when it is given up.
fn leaves_routing(action: &Value) -> bool {
    action == "prepare_soundcheck" || action == "listen_take"
}
async fn until_cancelled(cancellation: &soundcheck_backend::CancellationHandle) {
    while !cancellation.cancellation_requested() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
async fn release_monitor_for_playback(c: crate::capture_client::CaptureClient) -> MonitorHandoff {
    let result: Result<Value, String> = async {
        let status = c.status().await?;
        if status["status"]["transport"] != "stopped" {
            return Err("Stop recording before starting playback.".into());
        }
        let monitor = c
            .stop_monitor(Instant::now() + Duration::from_secs(10))
            .await?;
        if let Some(error) = monitor["error"].as_str() {
            return Err(format!("Input monitoring could not stop: {error}"));
        }
        if monitor["monitor"]["active"] != false {
            return Err(
                "Input monitoring has not stopped. Try stopping it again before playback.".into(),
            );
        }
        let stopped = c.stop(Instant::now() + Duration::from_secs(4)).await?;
        if let Some(error) = stopped["stop_error"].as_str() {
            return Err(format!(
                "The audio interface could not be released: {error}"
            ));
        }
        Ok(stopped)
    }
    .await;
    match result {
        Ok(stopped) => MonitorHandoff {
            client: None,
            stopped: Some(stopped),
            error: None,
        },
        Err(error) => MonitorHandoff {
            client: Some(c),
            stopped: None,
            error: Some(error),
        },
    }
}

pub fn data_dir() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("OPENFADER_DATA_DIR") {
        let directory = PathBuf::from(directory);
        return directory.is_absolute().then_some(directory);
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support/OpenFader/Recorder"))
    }
    #[cfg(target_os = "windows")]
    {
        let below = |variable, folder| {
            std::env::var_os(variable)
                .filter(|dir| !dir.is_empty())
                .map(|dir| PathBuf::from(dir).join(folder))
        };
        // Recordings are too large for a profile that is copied over a network.
        // An installation that used that place keeps it, also while it cannot
        // be reached. Beside the folder of the host descriptor, not in it.
        let roaming = below("APPDATA", "OpenFader/Recorder");
        let used = |dir: &PathBuf| {
            !std::fs::symlink_metadata(dir)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        roaming
            .clone()
            .filter(used)
            .or_else(|| below("LOCALAPPDATA", "OpenFader/Recordings"))
            .or(roaming)
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty() && PathBuf::from(v).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|base| base.join("OpenFader/Recorder"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        None
    }
}
// Device preferences belong to the recorder host and never imply mixer routing.
fn same_device(a: &openfader_audio::DeviceInfo, b: &openfader_audio::DeviceInfo) -> bool {
    a.id == b.id
        && a.input_channels == b.input_channels
        && a.output_channels == b.output_channels
        && a.sample_rate == b.sample_rate
}
fn read_device_preference(
    root: &std::path::Path,
) -> Result<Option<(openfader_audio::DeviceInfo, Vec<String>)>, String> {
    let Some(bytes) = read_preference(
        &root.join("audio-device.json"),
        131072,
        "Cannot read saved audio interface",
        "Saved audio interface preference is too large",
    )?
    else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Saved audio interface preference is invalid".to_string())?;
    let device: openfader_audio::DeviceInfo = serde_json::from_value(value["device"].clone())
        .map_err(|_| "Saved audio interface descriptor is invalid".to_string())?;
    if device.id.is_empty() || device.id.len() > 4096 || device.sample_rate == 0 {
        return Err("Saved audio interface descriptor is invalid".into());
    }
    let names: Vec<String> =
        serde_json::from_value(value.get("channel_names").cloned().unwrap_or(json!([])))
            .map_err(|_| "Saved input labels are invalid".to_string())?;
    if !names.is_empty() {
        openfader_audio::validate_channel_names(Some(&names), device.input_channels)
            .map_err(|e| e.to_string())?;
    }
    Ok(Some((device, names)))
}
fn write_device_preference(
    root: &std::path::Path,
    device: &openfader_audio::DeviceInfo,
    names: &[String],
) -> Result<(), String> {
    write_preference(
        root,
        "audio-device",
        &json!({"device":device,"channel_names":names}),
        "Cannot save audio interface",
    )
}

/// Read a preference file of at most `limit` bytes; `None` when it is absent.
pub(crate) fn read_preference(
    path: &Path,
    limit: u64,
    read_error: &str,
    too_large: &str,
) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{read_error}: {e}")),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large.into());
    }
    Ok(Some(bytes))
}

/// Atomically replace `<root>/<name>.json` with `value` and a trailing newline.
pub(crate) fn write_preference(
    root: &Path,
    name: &str,
    value: &Value,
    save_error: &str,
) -> Result<(), String> {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let temp = root.join(format!(
        ".{name}-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        serde_json::to_writer(&mut file, value).map_err(std::io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        openfader_audio::replace_file(&temp, &root.join(format!("{name}.json")))?;
        #[cfg(unix)]
        std::fs::File::open(root)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(|e| format!("{save_error}: {e}"))
}

// Monitor preferences are one versioned document beside the capture-device
// preference. No channel layout or endpoint is inferred when restoring.
const MONITOR_CONFIG_SCHEMA: u32 = 1;
/// How long a recording that failed may take to write what it still holds.
const SAVE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one `input_meter` request keeps setup metering running.
const METER_LEASE: Duration = Duration::from_secs(10);
struct SavedMonitor {
    /// Exact capture-interface identity the routing was reviewed against.
    input: openfader_audio::DeviceInfo,
    config: openfader_audio::monitor::MonitorConfig,
}
fn read_monitor_preference(root: &Path) -> Result<Option<SavedMonitor>, String> {
    let Some(bytes) = read_preference(
        &root.join("monitor-config.json"),
        262144,
        "Cannot read saved monitor configuration",
        "Saved monitor configuration is too large",
    )?
    else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Saved monitor configuration is invalid".to_string())?;
    if value["schema"].as_u64() != Some(u64::from(MONITOR_CONFIG_SCHEMA)) {
        return Err("Saved monitor configuration version is not supported".into());
    }
    let input: openfader_audio::DeviceInfo = serde_json::from_value(value["input_device"].clone())
        .map_err(|_| "Saved monitor configuration is invalid".to_string())?;
    let config: openfader_audio::monitor::MonitorConfig =
        serde_json::from_value(value["config"].clone())
            .map_err(|_| "Saved monitor configuration is invalid".to_string())?;
    if input.id.is_empty()
        || input.id.len() > 4096
        || input.input_channels == 0
        || input.sample_rate == 0
        || config.schema != MONITOR_CONFIG_SCHEMA
        || config.output_device_id.is_empty()
        || config.output_device_id.len() > 4096
        || config.channels.len() > 512
    {
        return Err("Saved monitor configuration is invalid".into());
    }
    Ok(Some(SavedMonitor { input, config }))
}
fn write_monitor_preference(
    root: &Path,
    input: &openfader_audio::DeviceInfo,
    config: &openfader_audio::monitor::MonitorConfig,
) -> Result<(), String> {
    write_preference(
        root,
        "monitor-config",
        &json!({
            "schema":MONITOR_CONFIG_SCHEMA,
            "input_device":input,
            "config":config,
        }),
        "Cannot save monitor configuration",
    )
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn inserts_of(reply: &Value) -> Option<Value> {
    reply
        .get("inserts")
        .filter(|value| value.is_object())
        .cloned()
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn inserts_run(inserts: &Option<Value>) -> bool {
    inserts.as_ref().is_some_and(|i| i["running"] == true)
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn monitor_runs(monitor: &Option<Value>) -> bool {
    monitor.as_ref().is_some_and(|m| m["active"] == true)
}
/// Ends a take that failed. The live inserts are on the same stream and go on
/// where [keep] is set. Otherwise the helper ends too.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
async fn end_failed_take(
    c: crate::capture_client::CaptureClient,
    keep: bool,
) -> (
    Option<crate::capture_client::CaptureClient>,
    Result<Value, String>,
) {
    if keep {
        let deadline = Instant::now() + Duration::from_secs(10);
        match c.stop_recording(deadline).await {
            Ok(ended) if ended["status"]["transport"] == "stopped" => {
                return (Some(c), Ok(ended));
            }
            _ => {}
        }
    }
    let ended = c.stop(Instant::now() + SAVE_TIMEOUT).await;
    (None, ended)
}
/// Why this input cannot go to this output, as far as that is known without
/// asking the helper. It has the last word.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn clash(
    device: &Option<openfader_audio::DeviceInfo>,
    inserts: &Option<Value>,
    input: Option<u64>,
    output: &Value,
) -> Option<&'static str> {
    let (device, input, output) = (device.as_ref()?, input?, output.as_u64()?);
    if input >= u64::from(device.input_channels) {
        return Some("This interface does not have this input.");
    }
    if output >= u64::from(device.output_channels) {
        return Some("This interface does not have this output.");
    }
    let returns = inserts.as_ref()?["returns"].as_array()?;
    let mut on = returns.iter().filter(|r| r["armed"] == true);
    on.find_map(|r| {
        if r["input"] == input {
            Some("This input is already on. Turn it off first.")
        } else if r["output"] == output {
            Some("Another input already uses this output.")
        } else {
            None
        }
    })
}
/// Keep what a reply about live inserts says, and return its error.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn note_inserts(
    reply: &Value,
    inserts: &mut Option<Value>,
    capture: &mut Option<Value>,
    monitor: &mut Option<Value>,
) -> Result<(), String> {
    *inserts = inserts_of(reply);
    *capture = reply.get("status").cloned();
    *monitor = reply
        .get("monitor")
        .cloned()
        .filter(|value| !value.is_null());
    match reply["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(()),
    }
}
#[cfg(windows)]
fn list_monitor_outputs(
    helper: &Path,
    deadline: Instant,
) -> Result<Vec<openfader_audio::monitor::MonitorOutput>, String> {
    use openfader_audio::process_supervisor::ProcessSupervisor;
    let mut child =
        ProcessSupervisor::spawn(helper, ["--list-monitor-outputs"]).map_err(|e| e.to_string())?;
    let response = child
        .wait_for_ready(deadline, 262144, |value| {
            value["state"] == "MONITOR_OUTPUTS" || value["state"] == "ERROR"
        })
        .map_err(|e| e.to_string())?;
    let _ = child.stop(deadline);
    if let Some(error) = response["error"].as_str() {
        return Err(error.to_owned());
    }
    serde_json::from_value(response["outputs"].clone()).map_err(|e| e.to_string())
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn pump_monitor_scan(
    scan: &mut Option<mpsc::Receiver<Result<Vec<openfader_audio::monitor::MonitorOutput>, String>>>,
    outputs: &mut Vec<openfader_audio::monitor::MonitorOutput>,
    error: &mut Option<String>,
) {
    let Some(receiver) = scan.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(Ok(found)) => {
            *outputs = found;
            *error = None;
            *scan = None;
        }
        Ok(Err(message)) => {
            *scan = None;
            *error = Some(message);
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            *scan = None;
            *error = Some("monitor output scan failed".into());
        }
        Err(mpsc::TryRecvError::Empty) => {}
    }
}
/// Muted and soloed tracks of a take, counted from zero.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[derive(Clone, Default)]
struct TrackMix {
    muted: std::collections::BTreeSet<usize>,
    solo: std::collections::BTreeSet<usize>,
    tracks: usize,
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl TrackMix {
    fn to_json(&self) -> Value {
        json!({"muted": self.muted, "solo": self.solo})
    }
    /// A mute wins from a solo.
    fn audible(&self) -> Vec<bool> {
        (0..self.tracks)
            .map(|track| {
                !self.muted.contains(&track) && (self.solo.is_empty() || self.solo.contains(&track))
            })
            .collect()
    }
}

/// The mix of a take with `muted` or `solo` set for one `track`, or for all of
/// them without `track`.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn changed_track_mix(
    folders: &TakeFolders,
    all: &std::collections::BTreeMap<String, TrackMix>,
    args: &Value,
) -> Result<(String, TrackMix), String> {
    let take = args["take_id"].as_str().ok_or("take_id required")?;
    if take.is_empty() || take == "." || take == ".." || take.contains(['/', '\\']) {
        return Err("invalid take ID".into());
    }
    let manifest = openfader_audio::read_manifest(folders.of(take).join(take))
        .map_err(|_| "This take could not be read".to_owned())?;
    let tracks = usize::from(manifest.channels);
    let range = match &args["track"] {
        Value::Null => 0..tracks,
        value => {
            let track = value
                .as_u64()
                .and_then(|track| usize::try_from(track).ok())
                .filter(|track| *track < tracks)
                .ok_or("This take has no such track")?;
            track..track + 1
        }
    };
    let (muted, solo) = (args["muted"].as_bool(), args["solo"].as_bool());
    if muted.is_none() && solo.is_none() {
        return Err("muted or solo required".into());
    }
    let mut mix = all.get(take).cloned().unwrap_or_default();
    mix.tracks = tracks;
    for (set, on) in [(&mut mix.muted, muted), (&mut mix.solo, solo)] {
        match on {
            Some(true) => set.extend(range.clone()),
            Some(false) => set.retain(|track| !range.contains(track)),
            None => {}
        }
    }
    Ok((take.to_owned(), mix))
}

/// A take being copied into or out of the recordings. It runs beside the
/// recorder, which goes on answering: three hours of many tracks take minutes.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
struct Transfer {
    id: String,
    cmd: Value,
    owner: Option<RecorderPermit>,
    replies: Vec<oneshot::Sender<Value>>,
    task: tokio::task::JoinHandle<Transferred>,
    progress: std::sync::Arc<openfader_audio::transfer::Progress>,
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl Transfer {
    fn answer(self, ended: Result<Transferred, tokio::task::JoinError>) -> (String, Answer) {
        let (note, error) = match ended {
            Ok(Ok(note)) => (note, None),
            Ok(Err(e)) => (None, Some(e)),
            Err(e) => (None, Some(e.to_string())),
        };
        let mut response = json!({"ok":error.is_none(),"request_id":self.id,"error":error});
        if let Some(note) = note {
            response["note"] = json!(note);
        }
        for reply in self.replies {
            let _ = reply.send(response.clone());
        }
        (self.id, (self.cmd, response, self.owner))
    }
    fn to_json(&self) -> Value {
        let (done, total) = self.progress.bytes();
        json!({
            "action": self.cmd["action"],
            "take_id": self.cmd["args"]["take_id"],
            "done_bytes": done,
            "total_bytes": total,
            "waiting": self.progress.held(),
        })
    }
}

/// The end of a transfer, with what the user has to know when it went well.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
type Transferred = Result<Option<String>, String>;

/// What a transfer command does, checked but not started.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn take_transfer(
    folders: &TakeFolders,
    plugins: Option<&Plugins>,
    action: &str,
    args: &Value,
) -> Result<impl FnOnce() -> Transferred + Send + 'static, String> {
    use openfader_audio::transfer;
    let safe = |s: &str| {
        let device = s.split('.').next().unwrap_or("").to_ascii_uppercase();
        let numbered = |prefix: &str| {
            device
                .strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
        };
        !s.is_empty()
            && !s.starts_with('.')
            && s.len() <= 128
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            && !s.ends_with('.')
            && !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !numbered("COM")
            && !numbered("LPT")
    };
    let (Some(take), Some(name), Some(format)) = (
        args["take_id"].as_str(),
        args["transfer_name"].as_str(),
        args["format"].as_str(),
    ) else {
        return Err("valid take_id, transfer_name and format required".into());
    };
    if !safe(take) || !safe(name) || take.eq_ignore_ascii_case("transfers") {
        return Err("valid take_id, transfer_name and format required".into());
    }
    let new = action == "import_take";
    // Only the native format has more than the sound.
    let plugins = plugins
        .filter(|_| format == "native")
        .map(|plugins| (plugins.clone(), take.to_owned()));
    if let Some(problem) = folders.problem().filter(|_| new) {
        return Err(problem.into());
    }
    if new && folders.of(take) != folders.current() {
        return Err("This take is there already.".into());
    }
    let transfers = folders.transfers();
    std::fs::create_dir_all(&transfers).map_err(|e| e.to_string())?;
    transfer::reject_link(&transfers).map_err(|e| e.to_string())?;
    let file = transfers.join(name);
    let take = folders.of(take).join(take);
    let range = match (&args["start_frame"], &args["end_frame"]) {
        (Value::Null, Value::Null) => None,
        (start, end) => Some(
            start
                .as_u64()
                .zip(end.as_u64())
                .ok_or("start_frame and end_frame go together")?,
        ),
    };
    let tracks = match &args["tracks"] {
        Value::Null => None,
        value => Some(
            value
                .as_array()
                .and_then(|tracks| {
                    tracks
                        .iter()
                        .map(|track| track.as_u64().and_then(|t| usize::try_from(t).ok()))
                        .collect::<Option<Vec<usize>>>()
                })
                .ok_or("tracks must be a list of numbers")?,
        ),
    };
    let split = match &args["split"] {
        Value::Null => false,
        value => value.as_bool().ok_or("split must be true or false")?,
    };
    if split && (range.is_some() || !matches!((action, format), ("export_take", "tracks" | "mix")))
    {
        return Err("only a whole take can be split at its markers".into());
    }
    // Nobody shall take a whole copy for the part that was asked for.
    if range.is_some() && !matches!((action, format), ("export_take", "tracks" | "mix"))
        || tracks.is_some() && (action, format) != ("export_take", "mix")
    {
        return Err("this format always holds the whole take".into());
    }
    type CopyTake = Box<
        dyn FnOnce(&Path, &Path) -> std::io::Result<openfader_audio::TakeManifest> + Send + 'static,
    >;
    let (run, from, to): (CopyTake, PathBuf, PathBuf) = match (action, format) {
        ("import_take", "wav") => (Box::new(transfer::import_wav), file, take),
        ("import_take", "native") => (Box::new(transfer::copy_take), file, take),
        ("import_take", "tracks") => (Box::new(transfer::import_tracks), file, take),
        ("export_take", "wav") => (Box::new(transfer::export_wav), take, file),
        ("export_take", "native") => (Box::new(transfer::copy_take), take, file),
        ("export_take", "tracks" | "mix") if split => {
            let mix = format == "mix";
            (
                Box::new(move |from: &Path, to: &Path| {
                    transfer::export_marked(from, to, mix, tracks.as_deref())
                }),
                take,
                file,
            )
        }
        ("export_take", "tracks") => (
            Box::new(move |from: &Path, to: &Path| {
                transfer::export_tracks_between(from, to, range)
            }),
            take,
            file,
        ),
        ("export_take", "mix") => (
            Box::new(move |from: &Path, to: &Path| {
                transfer::export_mix_of(from, to, range, tracks.as_deref())
            }),
            take,
            file,
        ),
        _ => return Err("unsupported take transfer format".into()),
    };
    Ok(move || {
        let run = || run(&from, &to).map_err(|e| e.to_string());
        let Some((plugins, id)) = plugins else {
            return run().map(|_| None);
        };
        if new {
            run()?;
            return plugins.unpack(&id, &from).map(|()| None);
        }
        // First: it may fail, and the copy can take an hour.
        let unsaved = plugins.save_take(&id)?;
        run()?;
        plugins.pack(&id, &to)?;
        let names = unsaved.join(", ");
        Ok((!names.is_empty()).then(|| {
            format!("Exported with older plugin settings. These could not be saved now: {names}.")
        }))
    })
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
async fn worker(
    root: PathBuf,
    rx: tokio::sync::mpsc::UnboundedReceiver<Message>,
    engine: std::sync::Arc<openfader_engine::Engine>,
    backend: Option<Box<dyn soundcheck_backend::SoundcheckBackend>>,
    tx: tokio::sync::mpsc::WeakUnboundedSender<Message>,
    plugins: Option<Plugins>,
) {
    // Can be tens of gigabytes, so the recorder does not wait for it.
    let folders = TakeFolders::begin(&root).0;
    std::thread::spawn(move || {
        let folders = folders.all().iter();
        for directory in folders.flat_map(|folder| [folder.join("transfers"), folder.clone()]) {
            match openfader_audio::transfer::clear_leftovers(&directory) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    eprintln!("half copies remain in {}: {e}", directory.display());
                }
                _ => {}
            }
        }
    });
    let recordings = root.clone();
    let done = tx.clone();
    std::thread::spawn(move || {
        let mut total = 0;
        // The recorder of a host that ended may still be writing.
        for _ in 0..15 {
            // A disk can appear a little later than the program.
            let folders = TakeFolders::read(&recordings);
            let away = !folders.complete();
            let left = match openfader_audio::save_interrupted(&recordings, folders.all().to_vec())
            {
                Ok((saved, left)) => {
                    total += saved;
                    left || away
                }
                Err(e) => {
                    eprintln!("interrupted takes were not looked for: {e}");
                    false
                }
            };
            if !left {
                break;
            }
            std::thread::sleep(Duration::from_secs(4));
        }
        if total > 0 {
            if let Some(tx) = done.upgrade() {
                let (reply, _) = oneshot::channel();
                let _ = tx.send((json!({"op":"interrupted_saved"}), reply, None));
            }
        }
    });
    worker_with_config(root, rx, None, Some(engine), backend, Some(tx), plugins).await;
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
async fn worker_with_config(
    root: PathBuf,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Message>,
    fixture: Option<(PathBuf, openfader_audio::DeviceInfo)>,
    engine: Option<std::sync::Arc<openfader_engine::Engine>>,
    mut backend: Option<Box<dyn soundcheck_backend::SoundcheckBackend>>,
    // A weak sender lets the unattended monitor scheduler enqueue ordinary
    // worker requests without keeping the actor alive after Recorder is dropped.
    tx: Option<tokio::sync::mpsc::WeakUnboundedSender<Message>>,
    plugins: Option<Plugins>,
) {
    let mut soundcheck = crate::soundcheck::Soundcheck::new(
        crate::routing_transaction::RoutingTransaction::new(root.join("routing-journal.json")),
    );
    let (mut folders, mut folder_error) = TakeFolders::begin(&root);
    if let Some(e) = &folder_error {
        eprintln!("the recordings folder is not used: {e}");
    }
    let mut folder_state = folders.to_json(folder_error.as_deref());
    let mut transfer_directory = folders.transfers();
    let mut service = openfader_audio::RecorderService::new(&root).and_then(|mut service| {
        service.set_take_folders(folders.all().to_vec())?;
        Ok(service)
    });
    let mut requests = RequestCache::default();
    // What is heard of each take. Never kept in the take itself: a track that
    // was silent last week would be missing today.
    let mut track_mix = std::collections::BTreeMap::<String, TrackMix>::new();
    let mut track_mix_before: Option<(String, Option<TrackMix>)> = None;
    let mut playing_take: Option<String> = None;
    // The part that repeats, so that every device can show it.
    let mut playing_loop = Value::Null;
    let mut shutting_down = false;
    // CoreAudio device drivers can block indefinitely while enumerating. Keep
    // that call off the serialized transport worker and never spawn a second
    // scan while the first one is still outstanding.
    let mut scan: Option<mpsc::Receiver<Result<Vec<openfader_audio::DeviceInfo>, String>>> = None;
    let mut devices = Vec::new();
    let mut scan_started = false;
    let mut scan_error: Option<String> = None;
    let helper = std::env::var_os("OPENFADER_CAPTURE_HELPER")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe().ok().map(|p| {
                p.with_file_name(if cfg!(windows) {
                    "openfader-capture-helper.exe"
                } else {
                    "openfader-capture-helper"
                })
            })
        });
    let (mut saved_device, mut restore_reason) = match read_device_preference(&root) {
        Ok(saved) => (saved, None),
        Err(error) => (None, Some(error)),
    };
    let mut selected = None;
    let mut capture_channel_names: Vec<String> = Vec::new();
    let helper = if let Some((path, device)) = fixture {
        devices.push(device.clone());
        selected = Some(device);
        Some(path)
    } else {
        helper
    };
    let mut recorder_descriptor = None;
    let mut descriptor_reason =
        Some("Checking the connected provider's capture mapping".to_owned());
    let mut descriptor_job: Option<
        tokio::task::JoinHandle<
            Result<Option<openfader_engine::drivers::RecorderDescriptor>, String>,
        >,
    > = None;
    let mut descriptor_generation = engine.as_ref().map(|e| e.connection_generation());
    let mut descriptor_dirty = true;
    let mut descriptor_retry_at = Instant::now();
    let mut active_capture_names: Vec<String> = Vec::new();
    let mut soundcheck_mapping = Value::Null;
    let mut disk = DiskWatch::default();
    let mut disk_free_bytes: Option<u64> = None;
    let mut disk_space_error: Option<String> = None;
    let mut measured_take: Option<String> = None;
    let mut measured_bytes: Option<u64> = None;
    let mut measured_error: Option<String> = None;
    let mut takes_known: Option<String> = None;
    let mut takes_noted: Option<String> = None;
    let mut generation = 0u64;
    type Pending = (
        String,
        Value,
        Vec<oneshot::Sender<Value>>,
        tokio::task::JoinHandle<Result<(crate::capture_client::CaptureClient, Value), String>>,
    );
    let mut pending: Option<Pending> = None;
    let mut opening_take: Option<OpeningTake> = None;
    let mut transfer: Option<Transfer> = None;
    let mut recording_take: Option<String> = None;
    let mut awake: Option<crate::awake::Awake> = None;
    let mut client: Option<crate::capture_client::CaptureClient> = None;
    let mut capture_status: Option<Value> = None;
    let mut capture_error: Option<String> = None;
    // Recoverable IPC failures are reported without discarding the last
    // confirmed transport or monitor state.
    let mut control_error: Option<String> = None;
    // Monitor state is reported separately from the take transport. The saved
    // config is only ever used with an exactly matching interface layout.
    let (mut monitor_pref, mut monitor_pref_reason) = match read_monitor_preference(&root) {
        Ok(saved) => (saved, None),
        Err(error) => (None, Some(error)),
    };
    let mut monitor_status: Option<Value> = None;
    let mut monitor_error: Option<String> = None;
    let mut monitor_outputs: Vec<openfader_audio::monitor::MonitorOutput> = Vec::new();
    #[cfg(not(windows))]
    let mut monitor_outputs_error: Option<String> =
        Some("Monitor output devices require Windows".into());
    #[cfg(windows)]
    let mut monitor_outputs_error: Option<String> = None;
    let mut monitor_scan: Option<
        mpsc::Receiver<Result<Vec<openfader_audio::monitor::MonitorOutput>, String>>,
    > = None;
    #[cfg(windows)]
    let mut monitor_scan_started = false;
    let mut monitor_pending: Option<Pending> = None;
    // Setup level meters: a helper that only runs the selected input so its
    // status carries live peaks. It is never active capture; any device
    // action closes it first, and it ends when the client's lease lapses.
    let mut meter_until: Option<Instant> = None;
    let mut meter_only = false;
    let mut meter_pending: Option<
        tokio::task::JoinHandle<Result<crate::capture_client::CaptureClient, String>>,
    > = None;
    macro_rules! close_meter {
        () => {
            if let Some(task) = meter_pending.take() {
                task.abort();
            }
            if meter_only {
                meter_only = false;
                capture_status = None;
                if let Some(c) = client.take() {
                    generation = generation.wrapping_add(1);
                    if let Err(e) = c.stop(Instant::now() + Duration::from_secs(2)).await {
                        capture_error = Some(format!("input meter did not stop: {e}"));
                    }
                }
            }
        };
    }
    // Live inserts: the helper with this generation was opened or taken over
    // for them. What is on is only known by the helper and never saved.
    let mut insert_client: Option<u64> = None;
    let mut insert_status: Option<Value> = None;
    let mut insert_error: Option<String> = None;
    // The helper with this generation did not answer whether it records now.
    let mut take_unsure: Option<u64> = None;
    macro_rules! recording {
        () => {
            capture_status
                .as_ref()
                .is_some_and(|status| status["transport"] == "recording")
                || take_unsure
                    .is_some_and(|unsure| client.as_ref().is_some_and(|c| c.generation() == unsure))
        };
    }
    // Nobody knows what the helper does, so all are off and every client sees
    // why. A recording must not end because of that: its helper stays.
    macro_rules! inserts_unanswered {
        () => {
            crate::capture_client::inserts_off_now();
            insert_status = None;
            insert_error = Some(crate::capture_client::NO_ANSWER.to_owned());
            if !recording!() {
                // Dropping it ends the process.
                client = None;
                capture_status = None;
                monitor_status = None;
                control_error = None;
            }
        };
    }
    // One that is still opening is cancelled, and its request is void.
    macro_rules! void_arm {
        () => {
            if let Some((id, cmd, replies, task)) =
                monitor_pending.take_if(|p| p.1["action"] == "arm_insert")
            {
                task.abort();
                let error = crate::capture_client::TURNED_OFF;
                let response = json!({"ok":false,"request_id":id,"error":error});
                requests.insert(id, (cmd, response.clone(), None));
                for reply in replies {
                    let _ = reply.send(response.clone());
                }
            }
        };
    }
    // Forget a helper that is gone, and release one without a use.
    macro_rules! settle_inserts {
        () => {
            if insert_client.is_some() && insert_client != client.as_ref().map(|c| c.generation()) {
                insert_client = None;
                if inserts_run(&insert_status) {
                    insert_status = None;
                    insert_error =
                        Some("The audio input was closed, so all live inserts are off.".to_owned());
                }
            } else if insert_client.is_some()
                && !inserts_run(&insert_status)
                && !monitor_runs(&monitor_status)
                && !recording!()
                && capture_status
                    .as_ref()
                    .is_some_and(|status| status["transport"] == "stopped")
            {
                insert_client = None;
                monitor_status = None;
                generation = generation.wrapping_add(1);
                if let Some(c) = client.take() {
                    match c.stop(Instant::now() + Duration::from_secs(2)).await {
                        Ok(stopped) => {
                            capture_error = capture_stop_error(&stopped);
                            capture_status = Some(stopped["status"].clone());
                        }
                        Err(e) => {
                            capture_status = None;
                            capture_error = Some(e);
                        }
                    }
                }
            }
        };
    }
    // A helper that neither records nor monitors nor runs live inserts only
    // keeps the interface busy, and with it everything that needs a stopped
    // recorder.
    macro_rules! close_idle {
        () => {
            if client.is_some()
                && !meter_only
                && capture_status
                    .as_ref()
                    .is_some_and(|status| status["transport"] == "stopped")
                && monitor_status
                    .as_ref()
                    .is_none_or(|status| status["active"] != true)
                && !inserts_run(&insert_status)
                && !recording!()
            {
                generation = generation.wrapping_add(1);
                monitor_status = None;
                if let Some(c) = client.take() {
                    // The take is finished already. Dropping the client ends a
                    // helper that does not answer.
                    let _ = c.stop(Instant::now() + Duration::from_secs(2)).await;
                }
            }
        };
    }
    // Unattended restore: retry without app polling, never duplicate the ASIO
    // owner and never tear down a take to retry the output endpoint.
    let mut monitor_auto = monitor_pref
        .as_ref()
        .is_some_and(|saved| saved.config.auto_start);
    let mut monitor_auto_suppressed = false;
    let mut resume_monitor: Option<soundcheck_backend::CancellationHandle> = None;
    let mut monitor_retry_at = Instant::now();
    let mut monitor_retry_delay = Duration::from_secs(2);
    let mut monitor_auto_request: Option<String> = None;
    let mut monitor_auto_seq = 0u64;
    let mut monitor_health_at = Instant::now() + Duration::from_secs(2);
    let mut monitor_health_seq = 0u64;
    let mut cached_backend = backend.as_ref().map(|b| (b.state(), b.available()));
    let mut soundcheck_reason = backend.as_ref().and_then(|b| b.unavailable_reason());
    let mut playback_telemetry: Option<Value> = None;
    let mut backend_operation = 0u64;
    type BackendTask = (
        String,
        Value,
        Vec<oneshot::Sender<Value>>,
        tokio::task::JoinHandle<(
            Box<dyn soundcheck_backend::SoundcheckBackend>,
            Result<(), String>,
            Option<MonitorHandoff>,
            bool,
        )>,
        u64,
        Option<RecorderPermit>,
    );
    let mut backend_task: Option<BackendTask> = None;
    let mut queued_stops: Vec<(Value, oneshot::Sender<Value>)> = Vec::new();
    let mut backend_cancel: Option<soundcheck_backend::CancellationHandle> = None;
    let mut quarantined = false;
    // A take is played for listening only.
    let mut listening = false;
    let mut quarantine_handle: Option<soundcheck_backend::CancellationHandle> = None;
    let mut backend_deadline: Option<tokio::time::Instant> = None;
    let mut backend_overdue = false;
    // Why no live insert can be turned on now.
    macro_rules! insert_refusal {
        () => {
            if !helper.as_ref().is_some_and(|path| path.is_file()) {
                Some("Recording helper missing. Check the desktop installation.")
            } else if quarantined
                || backend_task.is_some()
                || root.join("routing-journal.json").exists()
                || root.join("manual-routing-pending").exists()
                || cached_backend.as_ref().is_some_and(|(state, _)| {
                    state.input_mode != "live" || state.transport != "stopped"
                })
            {
                Some("Stop playback and return to the live inputs first.")
            } else if selected.is_none() {
                Some("Select an audio interface first.")
            } else if selected.as_ref().is_some_and(|d| d.output_channels == 0) {
                Some("This audio interface has no outputs.")
            } else if pending.is_some() {
                Some("The recording is starting. Try again in a moment.")
            } else if monitor_pending
                .as_ref()
                .is_some_and(|p| p.1["action"] == "arm_insert")
            {
                Some("Another live insert is starting. Try again in a moment.")
            } else if monitor_pending.is_some() {
                Some("Input monitoring is starting. Try again in a moment.")
            } else if monitor_runs(&monitor_status)
                && !selected.as_ref().is_some_and(|device| {
                    let output = monitor_status.as_ref().map(|m| &m["output_name"]);
                    openfader_audio::monitor::apart(
                        &device.name,
                        output.and_then(Value::as_str).unwrap_or_default(),
                    )
                })
            {
                Some(openfader_audio::monitor::ON_INTERFACE)
            } else if insert_client.is_none()
                && capture_status
                    .as_ref()
                    .is_some_and(|status| status["transport"] == "recording")
            {
                Some("Opening the outputs could interrupt the recording. Turn on a live insert before you record, or stop the recording first.")
            } else {
                None
            }
        };
    }
    let mut rx_open = true;
    let mut guard_poll = tokio::time::interval(Duration::from_millis(80));
    guard_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if !rx_open && backend_task.is_none() && queued_stops.is_empty() {
            if let Some(transfer) = &transfer {
                transfer.progress.stop();
            }
            break;
        }
        let recording = client.is_some() && recording!();
        let playing = cached_backend
            .as_ref()
            .is_some_and(|(state, _)| state.transport == "playing");
        if let Some(transfer) = &transfer {
            // A recording and playback have the disk to themselves.
            transfer
                .progress
                .hold(pending.is_some() || backend_task.is_some() || recording || playing);
        }
        if recording || playing || transfer.is_some() {
            awake.get_or_insert_with(crate::awake::Awake::hold);
        } else {
            awake = None;
        }
        if let (Ok(service), false) = (&mut service, disk.silent()) {
            keep_ended_take(
                service,
                capture_status.as_ref().filter(|_| client.is_some()),
                &mut recording_take,
                &mut capture_error,
            );
        }
        if resume_monitor
            .as_ref()
            .is_some_and(|handle| handle.output_terminated())
            && !shutting_down
            && !quarantined
            && backend_task.is_none()
            && pending.is_none()
            && monitor_pending.is_none()
            && client.is_none()
            && cached_backend
                .as_ref()
                .is_some_and(|(state, _)| state.input_mode == "live")
            && !root.join("routing-journal.json").exists()
            && !root.join("manual-routing-pending").exists()
        {
            // Resume the monitor that Play suspended, even if it was manually
            // started. This does not change the saved sign-in startup choice.
            resume_monitor = None;
            monitor_auto = monitor_pref.is_some();
            monitor_auto_suppressed = false;
            monitor_retry_at = Instant::now();
        }
        let monitor_active = monitor_status
            .as_ref()
            .and_then(|status| status["active"].as_bool())
            .unwrap_or(false);
        let monitor_tick =
            (monitor_auto && !monitor_auto_suppressed && !shutting_down && !monitor_active)
                .then_some(monitor_retry_at);
        // Cable or driver loss while monitoring must surface without app
        // polling. A running helper is polled independently of the UI.
        // The same finds the end of a recording that nobody watches.
        let monitor_health = (client.is_some()
            && (monitor_pref.is_some() || insert_client.is_some() || recording)
            && !shutting_down)
            .then_some(monitor_health_at);
        let playback_guard = backend.as_ref().and_then(|b| b.active_playback_guard());
        let (request, reply, permit) = tokio::select! {
            // No client needs to keep the recorder page open for the host to
            // detect a routing conflict. A pause without a prompt
            // acknowledgement must terminate the helper.
            _ = guard_poll.tick(), if playback_guard.is_some() && !quarantined => {
                let b = backend.as_mut().expect("guard belongs to this backend");
                let result = tokio::time::timeout(
                    Duration::from_millis(250), b.poll_playback_guard(),
                ).await;
                if !matches!(result, Ok(Ok(()))) {
                    let handle = playback_guard.expect("active playback");
                    handle.cancel();
                    quarantined = true;
                    quarantine_handle = Some(handle);
                }
                cached_backend = Some((b.state(), b.available()));
                continue;
            },
            _ = async { tokio::time::sleep_until(tokio::time::Instant::from_std(monitor_health.unwrap())).await }, if monitor_health.is_some() => {
                monitor_health_at = Instant::now() + Duration::from_secs(2);
                monitor_health_seq = monitor_health_seq.wrapping_add(1);
                if let Some(tx) = tx.as_ref().and_then(|tx| tx.upgrade()) {
                    let (reply, _) = oneshot::channel();
                    let _ = tx.send((json!({"op":"monitor_status","id":monitor_health_seq}), reply, None));
                }
                continue;
            },
            _ = async { tokio::time::sleep_until(tokio::time::Instant::from_std(monitor_tick.unwrap())).await }, if monitor_tick.is_some() => {
                let now = Instant::now();
                let mut next = now + Duration::from_millis(500);
                if let Some(id) = monitor_auto_request.clone() {
                    if let Some((_, response, _)) = requests.get(&id) {
                        monitor_auto_request = None;
                        if response["ok"] == true {
                            monitor_retry_delay = Duration::from_secs(2);
                        } else {
                            monitor_retry_delay =
                                (monitor_retry_delay * 2).min(Duration::from_secs(300));
                            next = now + monitor_retry_delay;
                        }
                    }
                } else if monitor_pending.is_none()
                    && pending.is_none()
                    && !quarantined
                    && !root.join("routing-journal.json").exists()
                    && !root.join("manual-routing-pending").exists()
                    && cached_backend
                        .as_ref()
                        .is_none_or(|(state, _)| state.input_mode == "live")
                {
                    if devices.is_empty() || selected.is_none() {
                        monitor_retry_delay =
                            (monitor_retry_delay * 2).min(Duration::from_secs(30));
                        next = now + monitor_retry_delay;
                        if let Some(tx) = tx.as_ref().and_then(|tx| tx.upgrade()) {
                            let (reply, _) = oneshot::channel();
                            let _ = tx.send((json!({"op":"refresh_devices"}), reply, None));
                        }
                    } else if let (Some(saved), Some(device)) =
                        (monitor_pref.as_ref(), selected.as_ref())
                    {
                        #[cfg(windows)]
                        if monitor_outputs.is_empty() && monitor_outputs_error.is_some() {
                            // Endpoint enumeration can fail transiently (for
                            // example before the cable driver loads); retry it
                            // on the same backoff clock as the output start.
                            monitor_outputs_error = None;
                            monitor_scan_started = false;
                        }
                        let config = &saved.config;
                        if !same_device(&saved.input, device) {
                            monitor_error = Some("Monitor routing was saved for a different audio interface; review and save monitoring again".into());
                            monitor_auto = false;
                        } else if config.channels.len() != usize::from(device.input_channels) {
                            monitor_error = Some(
                                "The saved monitor channel layout does not match the selected audio interface; configure monitoring again".into(),
                            );
                            monitor_auto = false;
                        } else if let Some(tx) = tx.as_ref().and_then(|tx| tx.upgrade()) {
                            monitor_auto_seq = monitor_auto_seq.wrapping_add(1);
                            let id = format!("auto-monitor-{monitor_auto_seq}");
                            let (reply, _) = oneshot::channel();
                            let _ = tx.send((
                                json!({"op":"command","command":{"request_id":id,"action":"start_monitor","args":{}}}),
                                reply,
                                None,
                            ));
                            monitor_auto_request = Some(id);
                        }
                    } else {
                        monitor_auto = false;
                    }
                }
                monitor_retry_at = next;
                continue;
            },
            _ = async { tokio::time::sleep_until(backend_deadline.unwrap()).await }, if backend_deadline.is_some() => {
                backend_deadline = None;
                backend_overdue = true;
                if let Some(handle) = &backend_cancel {
                    handle.cancel();
                    if !backend_task.as_ref().is_some_and(|pending| leaves_routing(&pending.1["action"])) {
                        quarantine_handle = Some(handle.clone());
                        quarantined = true;
                    }
                }
                continue;
            },
            completion = async { (&mut backend_task.as_mut().unwrap().3).await }, if backend_task.is_some() => {
                backend_deadline = None;
                backend_overdue = false;
                let (id, cmd, replies, _, operation, owner) = backend_task.take().unwrap();
                let stale = operation != backend_operation;
                let handle = backend_cancel.take();
                // The initiator's grant covers only the pending start.
                if let Some(handle) = &handle {
                    handle.finish_remote_start();
                }
                let cancelled = stale || handle.as_ref().is_some_and(|h| h.cancellation_requested());
                let read_only = leaves_routing(&cmd["action"]);
                if cancelled && !read_only {
                    quarantined = true;
                    if quarantine_handle.is_none() { quarantine_handle = handle.clone(); }
                }
                let response = match completion {
                    Ok((mut returned, result, handoff, started)) => {
                        if cancelled && returned.listening() {
                            let _ = returned.command("return_live", &json!({})).await;
                        }
                        listening = returned.listening();
                        if let Some(handoff) = handoff {
                            client = handoff.client;
                            if let Some(stopped) = handoff.stopped {
                                generation = generation.wrapping_add(1);
                                capture_status = Some(stopped["status"].clone());
                                monitor_status = None;
                                resume_monitor = handle.clone();
                            } else {
                                monitor_error = handoff.error;
                            }
                        }
                        // A cancellation before output entry has no routing to
                        // recover. Its reservation is already marked terminated.
                        if cancelled && !started && !read_only {
                            quarantined = false;
                            quarantine_handle = None;
                        }
                        let state = returned.state();
                        // The inputs are live and nothing plays, however long it
                        // took and whoever cancelled it: a start that was undone,
                        // or a return that was done.
                        let settled = (cancelled || result.is_ok()
                            && matches!(cmd["action"].as_str(), Some("return_live" | "accept_current_routing" | "return_manual_live")))
                            && state.input_mode == "live"
                            && !root.join("routing-journal.json").exists()
                            && !root.join("manual-routing-pending").exists()
                            && (!cancelled || handle.as_ref().is_none_or(|h| h.output_terminated()))
                            && quarantine_handle.as_ref().is_none_or(|h| h.output_terminated());
                        let returned_live = settled && result.is_ok()
                            && cmd["action"].as_str().is_some_and(|action| !enters_playback(action));
                        if quarantined && settled {
                            quarantined = false;
                            quarantine_handle = None;
                        }
                        if !stale || settled { soundcheck_reason = returned.unavailable_reason(); cached_backend = Some((state, returned.available())); }
                        // The actor serializes backend ownership; retain the completed owner for recovery.
                        if backend.is_none() { backend = Some(returned); }
                        match result {
                            Ok(()) if returned_live => json!({"ok":true,"request_id":id,"error":null}),
                            _ if cancelled && (read_only || !started || settled) => json!({"ok":false,"request_id":id,"error":"playback preparation cancelled"}),
                            _ if cancelled => json!({"ok":false,"request_id":id,"error":"operation cancelled; routing recovery required"}),
                            Ok(()) => json!({"ok":true,"request_id":id,"error":null}),
                            Err(e) => json!({"ok":false,"request_id":id,"error":e}),
                        }
                    }
                    Err(e) => json!({"ok":false,"request_id":id,"error":format!("backend task failed: {e}")}),
                };
                if response["ok"] == true
                    && cmd["action"].as_str().is_some_and(enters_playback)
                {
                    playing_take = cmd["args"]["take_id"].as_str().map(str::to_owned);
                    playing_loop = Value::Null;
                }
                if response["ok"] == true && cmd["action"] == "set_loop" {
                    let args = &cmd["args"];
                    playing_loop = json!({
                        "start_frame": args["start_frame"],
                        "end_frame": args["end_frame"],
                        "enabled": args["enabled"],
                    });
                }
                if let Some((take, before)) = track_mix_before.take() {
                    if response["ok"] != true {
                        match before {
                            Some(mix) => track_mix.insert(take, mix),
                            None => track_mix.remove(&take),
                        };
                    }
                }
                requests.insert(id, (cmd, response.clone(), owner));
                for reply in replies { let _ = reply.send(response.clone()); }
                continue;
            },
            queued = async { queued_stops.remove(0) }, if backend_task.is_none() && !queued_stops.is_empty() => (queued.0, queued.1, None),
            completion = async { (&mut pending.as_mut().unwrap().3).await }, if pending.is_some() => {
                let (id, cmd, replies, _) = pending.take().unwrap();
                let begun = opening_take.take();
                let response = match completion {
                    Ok(Ok((c, status))) => { client = Some(c); capture_status = Some(status); capture_error = None; json!({"ok":true,"request_id":id,"error":null}) },
                    other => {
                        let error = format!("capture failed: {}", match other { Ok(Err(e)) => e, Err(e) => e.to_string(), _ => unreachable!() });
                        capture_error = Some(error.clone());
                        if let Some(begun) = begun { begun.discard().await; }
                        json!({"ok":false,"request_id":id,"error":error})
                    },
                };
                requests.insert(id, (cmd, response.clone(), None));
                for reply in replies { let _ = reply.send(response.clone()); }
                continue;
            },
            ended = async { (&mut transfer.as_mut().unwrap().task).await }, if transfer.is_some() => {
                let (id, answer) = transfer.take().unwrap().answer(ended);
                requests.insert(id, answer);
                continue;
            },
            completion = async { (&mut monitor_pending.as_mut().unwrap().3).await }, if monitor_pending.is_some() => {
                let (id, cmd, replies, _) = monitor_pending.take().unwrap();
                let arms = cmd["action"] == "arm_insert";
                let response = match completion {
                    Ok(Ok((c, payload))) if arms => {
                        insert_client = Some(c.generation());
                        client = Some(c);
                        let result = note_inserts(
                            &payload,
                            &mut insert_status,
                            &mut capture_status,
                            &mut monitor_status,
                        );
                        settle_inserts!();
                        match result {
                            Ok(()) => json!({"ok":true,"request_id":id,"error":null}),
                            Err(error) => json!({"ok":false,"request_id":id,"error":error}),
                        }
                    }
                    other if arms => {
                        let error = match other { Ok(Err(e)) => e, Err(e) => e.to_string(), _ => unreachable!() };
                        if crate::capture_client::ended_all(&error) {
                            insert_error = Some(error.clone());
                        }
                        json!({"ok":false,"request_id":id,"error":error})
                    }
                    Ok(Ok((c, payload))) => {
                        monitor_status = payload.get("monitor").cloned().filter(|value| !value.is_null());
                        let error = payload["error"].as_str().map(str::to_owned);
                        monitor_error = error.clone();
                        // A failed output start leaves a valid, prepared helper:
                        // retries reuse the same ASIO owner instead of reopening it.
                        client = Some(c);
                        match error {
                            Some(error) => json!({"ok":false,"request_id":id,"error":format!("monitor failed: {error}")}),
                            None => json!({"ok":true,"request_id":id,"error":null}),
                        }
                    }
                    other => {
                        let error = format!("monitor failed: {}", match other { Ok(Err(e)) => e, Err(e) => e.to_string(), _ => unreachable!() });
                        monitor_error = Some(error.clone());
                        json!({"ok":false,"request_id":id,"error":error})
                    }
                };
                requests.insert(id, (cmd, response.clone(), None));
                for reply in replies { let _ = reply.send(response.clone()); }
                continue;
            },
            completion = async { meter_pending.as_mut().unwrap().await }, if meter_pending.is_some() => {
                meter_pending = None;
                if let Ok(Ok(c)) = completion {
                    if client.is_none() && pending.is_none() && monitor_pending.is_none() && meter_until.is_some() {
                        client = Some(c);
                        meter_only = true;
                        capture_status = None;
                    } else {
                        // Superseded while starting: release the input again.
                        let _ = c.stop(Instant::now() + Duration::from_secs(2)).await;
                    }
                }
                // A failed meter start is not a recorder fault; levels stay absent.
                continue;
            },
            _ = async { tokio::time::sleep_until(tokio::time::Instant::from_std(meter_until.unwrap())).await }, if meter_until.is_some() && (meter_only || meter_pending.is_some()) => {
                if meter_until.is_some_and(|until| Instant::now() >= until) {
                    meter_until = None;
                    close_meter!();
                }
                continue;
            },
            request = rx.recv(), if rx_open => match request { Some(v) => v, None => { rx_open = false; continue; } },
        };
        // The take in use, and whether it is being written.
        let used_take = capture_status
            .as_ref()
            .and_then(|s| s["selected_take_id"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                service
                    .as_ref()
                    .ok()
                    .and_then(|s| s.status().selected_take_id)
            });
        let growing = capture_status
            .as_ref()
            .is_some_and(|status| status["transport"] == "recording");
        let mut looked = disk.fetch();
        if disk.due() {
            let (root, folders, error) = (root.clone(), folders.clone(), folder_error.clone());
            let retry = folders.is_fixed() && folder_state["problem"].is_string();
            let (take, noted) = (used_take.clone(), takes_noted.clone());
            looked = disk
                .start(move || DiskLook::at(&root, folders, error, retry, take, growing, noted))
                .await
                .or(looked);
        }
        if let Some(look) = looked {
            if let Some(e) = look
                .folder_error
                .as_ref()
                .filter(|_| look.folder_error != folder_error)
            {
                eprintln!("the recordings folder is not used: {e}");
            }
            if look.folders.all() != folders.all() {
                // An old disk stopped answering, or answers again.
                if let Ok(service) = &mut service {
                    if let Err(e) = service.set_take_folders(look.folders.all().to_vec()) {
                        eprintln!("the recordings folders stay as they were: {e}");
                    }
                }
            }
            folders = look.folders;
            folder_error = look.folder_error;
            folder_state = look.recordings;
            transfer_directory = look.transfers;
            (disk_free_bytes, disk_space_error) = match look.free {
                Ok(bytes) => (Some(bytes), None),
                Err(e) => (None, Some(e)),
            };
            (measured_take, measured_bytes, measured_error) = match look.take {
                Some((id, Ok(bytes))) => (Some(id), Some(bytes), None),
                Some((id, Err(e))) => (Some(id), None, Some(e)),
                None => (None, None, None),
            };
            takes_known = look.revision;
            takes_noted = look.noted;
        }
        let disk_silent = disk.silent();
        if disk_silent {
            // The next look that ends says more.
            folder_state["problem"] = json!(disk_look::SILENT);
        }
        let current_generation = engine.as_ref().map(|e| e.connection_generation());
        // A monitor-only helper owns the audio stream without owning a take.
        // Provider metadata reads may continue in that confirmed state; keep
        // recording, uncertain IPC and routing transitions out of this lane.
        let descriptor_read_safe = pending.is_none()
            && monitor_pending.is_none()
            && backend_task.is_none()
            && service
                .as_ref()
                .is_ok_and(|service| service.status().transport == "stopped")
            && (client.is_none()
                || (control_error.is_none()
                    && capture_status
                        .as_ref()
                        .is_some_and(|status| status["transport"] == "stopped")
                    && (monitor_runs(&monitor_status) || inserts_run(&insert_status))))
            && cached_backend
                .as_ref()
                .is_none_or(|(state, _)| state.input_mode == "live")
            && !root.join("routing-journal.json").exists()
            && !root.join("manual-routing-pending").exists();
        if descriptor_generation != current_generation {
            if let Some(job) = descriptor_job.take() {
                job.abort();
            }
            recorder_descriptor = None;
            descriptor_reason = Some("Checking the connected provider's capture mapping".into());
            descriptor_generation = current_generation;
            descriptor_dirty = true;
            descriptor_retry_at = Instant::now();
        }
        if descriptor_read_safe && descriptor_job.as_ref().is_some_and(|job| job.is_finished()) {
            match descriptor_job.take().unwrap().await {
                Ok(Ok(Some(descriptor)))
                    if engine.as_ref().map(|e| e.connection_generation())
                        == descriptor_generation =>
                {
                    recorder_descriptor = Some(descriptor);
                    descriptor_reason = None;
                }
                Ok(Ok(_)) => {
                    recorder_descriptor = None;
                    descriptor_reason = Some("The connected provider has no verified capture naming or interface descriptor".into());
                }
                other => {
                    recorder_descriptor = None;
                    // The epoch advances before a connection is ready. A lookup
                    // during that handshake can fail while the same epoch later
                    // becomes usable, so do not cache a failed lookup forever.
                    // Retry on subsequent worker requests, bounded to avoid
                    // repeatedly querying an unavailable provider.
                    descriptor_dirty = true;
                    descriptor_retry_at = Instant::now() + Duration::from_secs(2);
                    descriptor_reason = Some(format!(
                        "Capture mapping unavailable: {}",
                        match other {
                            Ok(Err(e)) => e,
                            Err(e) => e.to_string(),
                            _ => unreachable!(),
                        }
                    ));
                }
            }
            if selected.is_none() && client.is_none() && pending.is_none() && backend_task.is_none()
            {
                if let (Some(descriptor), Ok(service)) = (&recorder_descriptor, &mut service) {
                    let matches: Vec<_> = devices
                        .iter()
                        .filter(|device| recorder_capture_matches(descriptor, device))
                        .collect();
                    if matches.len() == 1
                        && service.select_discovered_device(matches[0].clone()).is_ok()
                    {
                        selected = Some(matches[0].clone());
                        if let Some(backend) = &mut backend {
                            backend.configure(helper.clone(), selected.clone());
                            cached_backend = Some((backend.state(), backend.available()));
                            soundcheck_reason = backend.unavailable_reason();
                        }
                    }
                }
            }
        }
        if descriptor_job.is_none()
            && descriptor_dirty
            && Instant::now() >= descriptor_retry_at
            && descriptor_read_safe
        {
            if let Some(engine) = engine.clone() {
                descriptor_dirty = false;
                descriptor_job = Some(tokio::spawn(async move {
                    tokio::time::timeout(Duration::from_secs(3), async move {
                        engine.selector_session().await?.recorder_descriptor().await
                    })
                    .await
                    .map_err(|_| "provider readback timed out".to_owned())?
                    .map_err(|e| e.to_string())
                }));
            }
        }
        let result = if shutting_down {
            json!({"error":"host shutting down"})
        } else {
            match service.as_mut() {
                Err(e) => json!({"error":format!("recorder initialization failed: {e}")}),
                Ok(_s)
                    if quarantined
                        && !matches!(request["op"].as_str(), Some("state" | "command")) =>
                {
                    json!({"error":"routing recovery required; wait for backend and confirmed output termination"})
                }
                Ok(s) => match request["op"].as_str().unwrap_or("") {
                    "shutdown" => {
                        void_arm!();
                        if insert_client.is_some() {
                            crate::capture_client::inserts_off_now();
                        }
                        let answer = if backend_task.is_some()
                            || pending.is_some()
                            || monitor_pending.is_some()
                            || s.status().transport == "recording"
                            || root.join("routing-journal.json").exists()
                            || root.join("manual-routing-pending").exists()
                        {
                            json!({"ok":false,"error":"recording or routing recovery active"})
                        } else if client.is_some() {
                            // Quit may close a confirmed monitor-only helper, but
                            // never guess: an unknown status cannot authorize a
                            // terminal stop while a take might be running.
                            let status = match &client {
                                Some(c) => Some(c.status().await),
                                None => None,
                            };
                            match status {
                                Some(Ok(value)) if value["status"]["transport"] == "recording" => {
                                    json!({"ok":false,"error":"recording active"})
                                }
                                Some(Ok(_)) => {
                                    monitor_auto = false;
                                    monitor_auto_suppressed = true;
                                    generation = generation.wrapping_add(1);
                                    let c = client.take().unwrap();
                                    let _ = c.stop(Instant::now() + Duration::from_secs(2)).await;
                                    monitor_status = None;
                                    capture_status = None;
                                    capture_error = None;
                                    shutting_down = true;
                                    json!({"ok":true})
                                }
                                Some(Err(error)) => {
                                    json!({"ok":false,"error":format!("cannot confirm monitor stopped: {error}")})
                                }
                                None => json!({"ok":true}),
                            }
                        } else {
                            shutting_down = true;
                            json!({"ok":true})
                        };
                        if answer["ok"] == true {
                            if let Some(mut copying) = transfer.take() {
                                // Half a copy is removed before the program ends.
                                copying.progress.stop();
                                if let Ok(ended) =
                                    tokio::time::timeout(Duration::from_secs(5), &mut copying.task)
                                        .await
                                {
                                    let (id, answer) = copying.answer(ended);
                                    requests.insert(id, answer);
                                }
                            }
                        }
                        answer
                    }
                    "monitor_status" => {
                        let checked = if let Some(c) = &client {
                            match c.status_soft(Instant::now() + Duration::from_secs(2)).await {
                                Ok(v) => {
                                    if insert_client == Some(c.generation()) {
                                        insert_status = inserts_of(&v);
                                    }
                                    let mut status = v["status"].clone();
                                    control_error = None;
                                    take_unsure = None;
                                    if let Some(object) = status.as_object_mut() {
                                        object.remove("monitor");
                                    }
                                    if status["error"].as_str().is_some()
                                        && status["transport"] == "recording"
                                    {
                                        // Same finalization as the UI state path.
                                        if let Some(c) = client.take() {
                                            let keep = inserts_run(&insert_status);
                                            let (kept, ended) = end_failed_take(c, keep).await;
                                            client = kept;
                                            match ended {
                                                Ok(stopped) => {
                                                    capture_error = capture_stop_error(&stopped)
                                                        .or_else(|| {
                                                            status["error"]
                                                                .as_str()
                                                                .map(str::to_owned)
                                                        });
                                                    capture_status =
                                                        Some(stopped["status"].clone());
                                                }
                                                Err(e) => {
                                                    capture_error = Some(e);
                                                    capture_status = None;
                                                }
                                            }
                                        }
                                        monitor_status = None;
                                    } else {
                                        capture_status = Some(status);
                                        monitor_status = v
                                            .get("monitor")
                                            .cloned()
                                            .filter(|value| !value.is_null());
                                    }
                                    json!({"ok":true})
                                }
                                Err(e) => {
                                    if crate::capture_client::transport_closed(&e) {
                                        client = None;
                                        capture_status = None;
                                        monitor_status = None;
                                        control_error = None;
                                        capture_error = Some(e.clone());
                                        json!({"ok":false,"error":e})
                                    } else {
                                        // Keep the session and last confirmed state;
                                        // a later correlated status drains the late reply.
                                        control_error = Some(e.clone());
                                        if insert_client == Some(c.generation())
                                            && inserts_run(&insert_status)
                                        {
                                            inserts_unanswered!();
                                        }
                                        json!({"ok":false,"error":e})
                                    }
                                }
                            }
                        } else {
                            json!({"ok":true})
                        };
                        settle_inserts!();
                        let mut checked = checked;
                        checked["inserts"] = json!(insert_status);
                        checked
                    }
                    "state" => {
                        if let Some(b) = backend.as_mut() {
                            playback_telemetry = b.telemetry().await;
                            soundcheck_mapping = b.mapping_options().unwrap_or(Value::Null);
                            cached_backend = Some((b.state(), b.available()));
                            soundcheck_reason = b.unavailable_reason();
                        }
                        if let Some(c) = &client {
                            match c.status().await {
                                Ok(v) => {
                                    if insert_client == Some(c.generation()) {
                                        insert_status = inserts_of(&v);
                                    }
                                    let mut status = v["status"].clone();
                                    monitor_status =
                                        v.get("monitor").cloned().filter(|value| !value.is_null());
                                    control_error = None;
                                    take_unsure = None;
                                    if let Some(object) = status.as_object_mut() {
                                        object.remove("monitor");
                                    }
                                    if status["error"].as_str().is_some()
                                        && status["transport"] == "recording"
                                    {
                                        // Failed capture must release its stream before recovery.
                                        if let Some(c) = client.take() {
                                            let keep = inserts_run(&insert_status);
                                            let (kept, ended) = end_failed_take(c, keep).await;
                                            client = kept;
                                            match ended {
                                                Ok(stopped) => {
                                                    capture_error = capture_stop_error(&stopped)
                                                        .or_else(|| {
                                                            status["error"]
                                                                .as_str()
                                                                .map(str::to_owned)
                                                        });
                                                    capture_status =
                                                        Some(stopped["status"].clone());
                                                }
                                                Err(e) => {
                                                    capture_error = Some(e);
                                                    capture_status = None;
                                                }
                                            }
                                        }
                                        // The terminal stop also ends monitoring.
                                        monitor_status = None;
                                    } else {
                                        capture_status = Some(status);
                                    }
                                }
                                Err(e) => {
                                    if crate::capture_client::transport_closed(&e) {
                                        // Confirmed process exit: the session is gone.
                                        client = None;
                                        capture_status = None;
                                        monitor_status = None;
                                        control_error = None;
                                        capture_error = Some(e);
                                    } else {
                                        // Recoverable IPC timeout: keep the session
                                        // and last confirmed state for the retry path.
                                        control_error = Some(e);
                                        if insert_client == Some(c.generation())
                                            && inserts_run(&insert_status)
                                        {
                                            inserts_unanswered!();
                                        }
                                    }
                                }
                            }
                        }
                        settle_inserts!();
                        #[cfg(windows)]
                        if monitor_scan.is_none()
                            && !monitor_scan_started
                            && monitor_outputs.is_empty()
                            && monitor_outputs_error.is_none()
                        {
                            if let Some(path) = helper.clone() {
                                let (scan_tx, scan_rx) = mpsc::channel();
                                std::thread::spawn(move || {
                                    let _ = scan_tx.send(list_monitor_outputs(
                                        &path,
                                        Instant::now() + Duration::from_secs(10),
                                    ));
                                });
                                monitor_scan = Some(scan_rx);
                                monitor_scan_started = true;
                            } else {
                                monitor_outputs_error = Some("capture helper unavailable".into());
                            }
                        }
                        pump_monitor_scan(
                            &mut monitor_scan,
                            &mut monitor_outputs,
                            &mut monitor_outputs_error,
                        );
                        // Before the first answer that tells of the end.
                        if !disk_silent {
                            keep_ended_take(
                                s,
                                capture_status.as_ref().filter(|_| client.is_some()),
                                &mut recording_take,
                                &mut capture_error,
                            );
                        }
                        let mut v = capture_status.clone().unwrap_or_else(|| {
                            serde_json::to_value(s.status()).unwrap_or_else(|_| json!({}))
                        });
                        v["capture_error"] = json!(capture_error);
                        v["control_error"] = json!(control_error);
                        if let Some(o) = v.as_object_mut() {
                            o.insert("available".into(), json!(true));
                            o.insert("soundcheck_mapping".into(), soundcheck_mapping.clone());
                            let mapping_descriptor =
                                recorder_descriptor.as_ref().filter(|descriptor| {
                                    selected.as_ref().is_some_and(|device| {
                                        recorder_capture_matches(descriptor, device)
                                    })
                                });
                            let names = mapping_descriptor
                                .map(|descriptor| descriptor.channel_names.clone())
                                .unwrap_or_default();
                            let names = if client.is_some() && insert_client.is_none() {
                                active_capture_names.clone()
                            } else if !capture_channel_names.is_empty() || names.is_empty() {
                                capture_channel_names.clone()
                            } else {
                                names
                            };
                            o.insert(
                                "capture_sources".into(),
                                json!(mapping_descriptor
                                    .map(|descriptor| &descriptor.capture_sources)
                                    .cloned()
                                    .unwrap_or_default()),
                            );
                            o.insert(
                                "capture_strip_ids".into(),
                                json!(mapping_descriptor
                                    .map(|descriptor| &descriptor.capture_strip_ids)
                                    .cloned()
                                    .unwrap_or_default()),
                            );
                            o.insert(
                                "capture_gains".into(),
                                json!(mapping_descriptor
                                    .map(|descriptor| &descriptor.capture_gains)
                                    .cloned()
                                    .unwrap_or_default()),
                            );
                            o.insert(
                                "capture_source_names".into(),
                                json!(mapping_descriptor
                                    .map(|descriptor| &descriptor.channel_names)
                                    .cloned()
                                    .unwrap_or_default()),
                            );
                            o.insert("channel_names".into(), json!(names));
                            o.insert(
                                "capture_names_automatic".into(),
                                json!(capture_channel_names.is_empty()),
                            );
                            o.insert(
                                "mixer_input_names".into(),
                                json!(recorder_descriptor.as_ref().map(|d| &d.input_channel_names)),
                            );
                            let device_reason = recorder_descriptor.as_ref().map(|descriptor| {
                                let count = devices.iter().filter(|device| recorder_capture_matches(descriptor, device)).count();
                                if count > 1 {
                                    "Multiple matching audio interfaces were found; select the intended interface".to_owned()
                                } else if count == 0 {
                                    "No audio interface matches the connected provider's model and channel layout".to_owned()
                                } else if selected.as_ref().is_some_and(|device| recorder_capture_matches(descriptor, device)) {
                                    "The selected interface matches the connected provider's model and channel layout".to_owned()
                                } else {
                                    "A matching interface is available; the manually selected interface was preserved".to_owned()
                                }
                            }).or_else(|| descriptor_reason.clone());
                            o.insert("device_match_reason".into(), json!(device_reason));
                            let names_reason = match (&recorder_descriptor, &selected) {
                                (Some(descriptor), Some(device)) if mapping_descriptor.is_none() => {
                                    Some(capture_interface_mismatch(descriptor, device))
                                }
                                _ if !names.is_empty() => None,
                                _ => descriptor_reason.clone().or_else(|| {
                                    Some("Select the mixer’s audio interface to use names from its USB patch".into())
                                }),
                            };
                            o.insert("channel_names_reason".into(), json!(names_reason));
                            o.insert(
                                "selected_device_id".into(),
                                json!(selected.as_ref().map(|d| &d.id)),
                            );
                            o.insert("device_restore_reason".into(), json!(restore_reason));
                            o.insert("capture_channel_names".into(), json!(capture_channel_names));
                            o.insert(
                                "channels".into(),
                                selected
                                    .as_ref()
                                    .map(|device| json!(device.input_channels))
                                    .unwrap_or(Value::Null),
                            );
                            o.insert("soundcheck_reason".into(), if selected.is_none() {
                                json!("Select an audio interface")
                            } else if !cached_backend.as_ref().is_some_and(|(_, available)| *available) {
                                json!(soundcheck_reason.as_deref().unwrap_or("The connected driver has no available verified soundcheck profile"))
                            } else { Value::Null });
                            o.insert(
                                "input_mode".into(),
                                json!(match soundcheck.mode() {
                                    crate::soundcheck::InputMode::Live => "live",
                                    crate::soundcheck::InputMode::Soundcheck => "soundcheck",
                                    crate::soundcheck::InputMode::RecoveryRequired =>
                                        "recovery_required",
                                }),
                            );
                            if let Some((state, _)) = &cached_backend {
                                o.insert("input_mode".into(), json!(state.input_mode));
                                if client.is_none() && pending.is_none() {
                                    o.insert("transport".into(), json!(state.transport));
                                    if state.input_mode == "soundcheck" {
                                        o.insert("loop_range".into(), playing_loop.clone());
                                        if let Some(telemetry) =
                                            playback_telemetry.as_ref().and_then(Value::as_object)
                                        {
                                            for (key, value) in telemetry {
                                                o.insert(key.clone(), value.clone());
                                            }
                                        }
                                    }
                                }
                            }
                            if quarantined {
                                o.insert("input_mode".into(), json!("recovery_required"));
                                o.insert(
                                    "transport".into(),
                                    json!(if quarantine_handle
                                        .as_ref()
                                        .is_some_and(|h| h.output_terminated())
                                    {
                                        "stopped"
                                    } else {
                                        "unknown"
                                    }),
                                );
                                o.insert(
                                    "output_termination_confirmed".into(),
                                    json!(quarantine_handle
                                        .as_ref()
                                        .is_some_and(|h| h.output_terminated())),
                                );
                            }
                            o.insert(
                                "manual_routing".into(),
                                json!(root.join("manual-routing-pending").exists()),
                            );
                            o.insert(
                                "listening".into(),
                                json!(
                                    listening
                                        && cached_backend
                                            .as_ref()
                                            .is_some_and(|(state, _)| state.input_mode != "live")
                                ),
                            );
                            // Without its driver no interface is found there.
                            o.insert("needs_asio".into(), json!(cfg!(windows)));
                            let mixes: serde_json::Map<_, _> = track_mix
                                .iter()
                                .map(|(take, mix)| (take.clone(), mix.to_json()))
                                .collect();
                            o.insert("track_mix".into(), Value::Object(mixes));
                            o.insert("soundcheck_pending".into(), json!(backend_task.is_some()));
                            o.insert("soundcheck_overdue".into(), json!(backend_overdue));
                            let monitor_status = monitor_status.as_ref();
                            let monitor_value = |key: &str, fallback: Value| {
                                monitor_status
                                    .and_then(|status| status.get(key))
                                    .cloned()
                                    .unwrap_or(fallback)
                            };
                            // Saved routing is only presented for the exact
                            // interface identity it was reviewed against.
                            let saved_for_selected = monitor_pref.as_ref().filter(|saved| {
                                selected
                                    .as_ref()
                                    .is_none_or(|device| same_device(&saved.input, device))
                            });
                            let monitor_config_error = monitor_pref_reason.clone().or_else(|| {
                                monitor_pref.as_ref().and_then(|saved| {
                                    selected
                                        .as_ref()
                                        .filter(|device| !same_device(&saved.input, device))
                                        .map(|_| {
                                            "Monitor routing was saved for a different audio interface; review and save monitoring again".to_owned()
                                        })
                                })
                            });
                            o.insert(
                                "monitor".into(),
                                json!({
                                    "config": saved_for_selected
                                        .and_then(|saved| serde_json::to_value(&saved.config).ok()),
                                    "active": monitor_value("active", json!(false)),
                                    "error": monitor_status
                                        .and_then(|status| status["error"].as_str().map(str::to_owned))
                                        .or_else(|| monitor_error.clone()),
                                    "peak_left": monitor_value("peak_left", json!(0.0)),
                                    "peak_right": monitor_value("peak_right", json!(0.0)),
                                    "dropped_frames": monitor_value("dropped_frames", json!(0)),
                                    "underrun_frames": monitor_value("underrun_frames", json!(0)),
                                    "clipped_frames": monitor_value("clipped_frames", json!(0)),
                                    "queue_frames": monitor_value("queue_frames", json!(0)),
                                    "drift_ppm": monitor_value("drift_ppm", json!(0.0)),
                                }),
                            );
                            o.insert(
                                "monitor_outputs".into(),
                                serde_json::to_value(&monitor_outputs).unwrap_or(json!([])),
                            );
                            o.insert("monitor_outputs_error".into(), json!(monitor_outputs_error));
                            let arming = monitor_pending
                                .as_ref()
                                .is_some_and(|p| p.1["action"] == "arm_insert");
                            o.insert(
                                "monitor_pending".into(),
                                json!(monitor_pending.is_some() && !arming),
                            );
                            let mut inserts = insert_status
                                .clone()
                                .unwrap_or_else(|| json!(openfader_audio::InsertStatus::default()));
                            let refusal = insert_refusal!();
                            // The helper says with this why all of them ended.
                            let ended = inserts["reason"].take();
                            inserts["error"] = match &insert_error {
                                Some(error) => json!(error),
                                None => ended,
                            };
                            inserts["available"] = json!(refusal.is_none());
                            inserts["reason"] = json!(refusal);
                            // Every client keeps the way to turn them off while
                            // the helper has not said whether one is on.
                            let unknown = insert_client.is_some() && insert_status.is_none();
                            inserts["pending"] = json!(arming || unknown);
                            o.insert("inserts".into(), inserts);
                            o.insert("monitor_config_error".into(), json!(monitor_config_error));
                            o.insert("disk_free_bytes".into(), json!(disk_free_bytes));
                            o.insert("take_storage_id".into(), json!(measured_take));
                            o.insert("take_storage_bytes".into(), json!(measured_bytes));
                            o.insert("take_storage_error".into(), json!(measured_error));
                            o.insert("transfer_directory".into(), json!(transfer_directory));
                            o.insert("recordings".into(), folder_state.clone());
                            o.insert("takes_revision".into(), json!(takes_known));
                            o.insert(
                                "transfer".into(),
                                json!(transfer.as_ref().map(Transfer::to_json)),
                            );
                            o.insert("disk_space_error".into(), json!(disk_space_error));
                            let recording_reason = if !helper.as_ref().is_some_and(|p| p.is_file())
                            {
                                Some(
                                    "Recording helper missing. Check the desktop installation."
                                        .to_owned(),
                                )
                            } else if let Some(problem) = folder_state["problem"].as_str() {
                                Some(problem.to_owned())
                            } else if selected.as_ref().is_some_and(|device| {
                                openfader_audio::ChannelLayout::new(device.input_channels).is_err()
                            }) {
                                Some(format!(
                                    "Choose an interface with 1 to {} inputs.",
                                    openfader_audio::MAX_CHANNELS
                                ))
                            } else {
                                None
                            };
                            o.insert("recording_reason".into(), json!(recording_reason));
                            o.insert(
                                "capabilities".into(),
                                json!({"recording":recording_reason.is_none(),"soundcheck":cached_backend.as_ref().is_some_and(|(_, available)| *available), "prepare_playback":backend.is_some() || backend_task.is_some(), "listen":backend.is_some() || backend_task.is_some(), "play": backend.is_some(), "pause": backend.is_some(), "seek": backend.is_some() || backend_task.is_some(), "loop": backend.is_some() || backend_task.is_some(), "start_at": backend.is_some() || backend_task.is_some(), "track_mix": backend.is_some() || backend_task.is_some(), "export_part": true, "export_split": true, "check_take": true, "take_report": true, "build_mix": true, "monitor": cfg!(windows)}),
                            );
                        }
                        v
                    }
                    "interrupted_saved" => {
                        if client.is_none() && pending.is_none() && capture_error.is_none() {
                            capture_error = Some("recording ended: program ended; take saved".into());
                        }
                        json!({"ok":true})
                    }
                    "devices" | "refresh_devices" => {
                        if request["op"] == "refresh_devices" {
                            close_meter!();
                            close_idle!();
                        }
                        // One that is opening keeps the interface it was asked for.
                        let opening = monitor_pending
                            .as_ref()
                            .is_some_and(|p| p.1["action"] == "arm_insert");
                        if let Some(rx) = scan.as_ref().filter(|_| !opening) {
                            match rx.try_recv() {
                                Ok(Ok(found)) => {
                                    devices = found;
                                    descriptor_dirty = true;
                                    if let Some((saved, names)) = &saved_device {
                                        if let Some(device) =
                                            devices.iter().find(|d| same_device(d, saved)).cloned()
                                        {
                                            if selected.is_none() {
                                                match s.select_discovered_device(device.clone()) {
                                                    Ok(()) => {
                                                        match &monitor_pref {
                                                            Some(saved)
                                                                if same_device(
                                                                    &saved.input,
                                                                    &device,
                                                                ) =>
                                                            {
                                                                monitor_error = None;
                                                                monitor_auto =
                                                                    saved.config.auto_start
                                                                        && !monitor_auto_suppressed;
                                                                monitor_retry_at = Instant::now();
                                                            }
                                                            Some(_) => {
                                                                monitor_auto = false;
                                                                monitor_error = Some("Monitor routing was saved for a different audio interface; review and save monitoring again".into());
                                                            }
                                                            None => {}
                                                        }
                                                        selected = Some(device);
                                                        capture_channel_names = names.clone();
                                                        restore_reason = None;
                                                        if let Some(backend) = &mut backend {
                                                            backend.configure(
                                                                helper.clone(),
                                                                selected.clone(),
                                                            );
                                                            cached_backend = Some((
                                                                backend.state(),
                                                                backend.available(),
                                                            ));
                                                            soundcheck_reason =
                                                                backend.unavailable_reason();
                                                        }
                                                    }
                                                    Err(e) => {
                                                        restore_reason = Some(format!(
                                                        "Cannot restore saved audio interface: {e}"
                                                    ))
                                                    }
                                                }
                                            }
                                        } else {
                                            selected = None;
                                            capture_channel_names.clear();
                                            restore_reason = Some(if devices.iter().any(|d| d.id == saved.id) { "Saved audio interface configuration changed; select it again" } else { "Saved audio interface is unavailable; connect it or select another" }.into());
                                            if let Some(backend) = &mut backend {
                                                backend.configure(helper.clone(), None);
                                                cached_backend =
                                                    Some((backend.state(), backend.available()));
                                                soundcheck_reason = backend.unavailable_reason();
                                            }
                                        }
                                    }
                                    scan = None;
                                    scan_error = (cfg!(windows) && devices.is_empty()).then(||
                                        "No usable ASIO interfaces found. Install the interface manufacturer's 64-bit ASIO driver, connect its USB audio cable, and close other audio applications before refreshing.".into());
                                }
                                Ok(Err(e)) => {
                                    scan = None;
                                    scan_error = Some(e);
                                }
                                Err(mpsc::TryRecvError::Disconnected) => {
                                    scan = None;
                                    scan_error = Some("device scan failed".into());
                                }
                                Err(mpsc::TryRecvError::Empty) => {}
                            }
                        }
                        let transport_active = pending.is_some()
                            || opening
                            || client.is_some()
                            || backend_task.is_some()
                            || cached_backend
                                .as_ref()
                                .is_some_and(|(state, _)| state.input_mode != "live");
                        // An earlier scan can complete after selection. Never silently
                        // retarget a live helper or retain changed device capabilities.
                        if !transport_active
                            && scan.is_none()
                            && selected.as_ref().is_some_and(|d| {
                                let mut matches = devices.iter().filter(|seen| seen.id == d.id);
                                matches.next() != Some(d) || matches.next().is_some()
                            })
                        {
                            selected = None;
                            capture_status = None;
                            if let Some(backend) = &mut backend {
                                backend.configure(helper.clone(), None);
                                cached_backend = Some((backend.state(), backend.available()));
                                soundcheck_reason = backend.unavailable_reason();
                            }
                        }
                        // Only the answer to this request says it. The list and
                        // what the last search found stay as they are.
                        let refusal = if !transport_active || request["op"] != "refresh_devices" {
                            None
                        } else if opening {
                            Some("A live insert is starting. Try again in a moment.")
                        } else if inserts_run(&insert_status) && !recording!() {
                            Some("Turn off the live inserts first.")
                        } else {
                            Some("Stop capture or playback and return to live before refreshing audio interfaces")
                        };
                        if scan.is_none()
                            && !transport_active
                            && (!scan_started || request["op"] == "refresh_devices")
                        {
                            let (tx, rx) = mpsc::channel();
                            #[cfg(not(windows))]
                            let scan_root = root.clone();
                            #[cfg(windows)]
                            let scan_helper = helper.clone();
                            std::thread::spawn(move || {
                                #[cfg(not(windows))]
                                let result = openfader_audio::RecorderService::new(scan_root)
                                    .and_then(|service| service.devices())
                                    .map_err(|e| e.to_string());
                                #[cfg(windows)]
                                let result = scan_helper
                                    .ok_or_else(|| {
                                        "audio device scan helper unavailable".to_string()
                                    })
                                    .and_then(|helper| {
                                        device_scan::in_helper(
                                            &helper,
                                            Instant::now() + Duration::from_secs(10),
                                        )
                                    });
                                let _ = tx.send(result);
                            });
                            scan_started = true;
                            scan = Some(rx);
                            scan_error = None;
                        }
                        let error = refusal.or(scan_error.as_deref());
                        json!({"devices":devices, "scan_pending":scan.is_some(), "scan_error":error})
                    }
                    "takes" if disk_silent => json!({"error":disk_look::SILENT}),
                    "takes" => {
                        let growing = used_take.filter(|_| growing);
                        if let Some(revision) =
                            disk_look::answer_takes(folders.clone(), growing, reply).await
                        {
                            takes_known = Some(revision);
                        }
                        continue;
                    }
                    "command" => {
                        let cmd = &request["command"];
                        let id = cmd["request_id"].as_str().unwrap_or("");
                        if id.is_empty() || id.len() > 128 {
                            json!({"ok":false,"request_id":cmd["request_id"],"error":"request_id must be a nonempty string of at most 128 bytes"})
                        } else if permit.as_ref().is_some_and(|grant| {
                            !grant.current() || cmd["action"] != "enter_soundcheck"
                        }) {
                            json!({"ok":false,"request_id":id,"error":"Recorder access changed. Review playback."})
                        } else if backend_task.as_ref().is_some_and(|p| p.0 == id) {
                            let p = backend_task.as_mut().unwrap();
                            if p.1 == *cmd && p.5 == permit {
                                p.2.push(reply);
                                continue;
                            }
                            json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                        } else if let Some((queued, _)) = queued_stops
                            .iter()
                            .find(|(v, _)| v["command"]["request_id"] == id)
                        {
                            if queued["command"] == *cmd {
                                queued_stops.push((request.clone(), reply));
                                continue;
                            }
                            json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                        } else if pending.as_ref().is_some_and(|p| p.0 == id) {
                            let p = pending.as_mut().unwrap();
                            if p.1 == *cmd {
                                p.2.push(reply);
                                continue;
                            }
                            json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                        } else if transfer.as_ref().is_some_and(|t| t.id == id) {
                            let t = transfer.as_mut().unwrap();
                            if t.cmd == *cmd && t.owner == permit {
                                t.replies.push(reply);
                                continue;
                            }
                            json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                        } else if monitor_pending.as_ref().is_some_and(|p| p.0 == id) {
                            let p = monitor_pending.as_mut().unwrap();
                            if p.1 == *cmd {
                                p.2.push(reply);
                                continue;
                            }
                            json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                        } else if let Some((old, result, owner)) = requests.get(id) {
                            if old == cmd && *owner == permit {
                                result.clone()
                            } else {
                                json!({"ok":false,"request_id":id,"error":"request_id already used for a different command"})
                            }
                        } else if requests.gone(id) {
                            json!({"ok":false,"request_id":id,"error":"This request was handled before; nothing was done again"})
                        } else if crate::automation::late(&request) {
                            json!({"ok":false,"request_id":id,"error":"The recorder was busy for too long; nothing was done"})
                        } else {
                            let args = &cmd["args"];
                            let action = cmd["action"].as_str().unwrap_or("");
                            if action == "cancel_transfer" {
                                // The transfer ends by itself and answers
                                // whoever started it. One that is over by now
                                // needs nothing.
                                if let Some(transfer) = transfer.as_ref().filter(|t| {
                                    args["take_id"].is_null()
                                        || args["take_id"] == t.cmd["args"]["take_id"]
                                }) {
                                    transfer.progress.stop();
                                }
                                let _ = reply.send(json!({"ok":true,"request_id":id,"error":null}));
                                continue;
                            }
                            if disk_silent && needs_disk(action) {
                                let response = json!({"ok":false,"request_id":id,"error":disk_look::SILENT});
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            if action == "inserts_off" {
                                // Already done when this was asked for; this
                                // makes sure and releases what is not used.
                                void_arm!();
                                insert_error = None;
                                let mut error = None;
                                if let Some(c) = client
                                    .as_ref()
                                    .filter(|c| insert_client == Some(c.generation()))
                                {
                                    let off = json!({"op":"inserts_off"});
                                    let reply = c
                                        .inserts(off, Instant::now() + Duration::from_secs(2))
                                        .await;
                                    let sure = match &reply {
                                        Ok(reply) => {
                                            let noted = note_inserts(
                                                reply,
                                                &mut insert_status,
                                                &mut capture_status,
                                                &mut monitor_status,
                                            );
                                            noted.is_ok() && reply["inserts"]["running"] == false
                                        }
                                        Err(_) => false,
                                    };
                                    if !sure {
                                        let said = insert_status.take().filter(|_| reply.is_ok());
                                        inserts_unanswered!();
                                        if client.is_none() {
                                            // They are off, as the user wanted.
                                            insert_error = None;
                                        } else {
                                            let text = "Live inserts may still be on. Mute the outputs on the mixer, then tap Stop inserts again.";
                                            if inserts_run(&said) {
                                                insert_error = Some(text.to_owned());
                                            }
                                            insert_status = said;
                                            error = Some(text);
                                        }
                                    }
                                }
                                if error.is_none() {
                                    insert_status = None;
                                }
                                settle_inserts!();
                                // Not kept: doing it again does no harm.
                                let response =
                                    json!({"ok":error.is_none(),"request_id":id,"error":error});
                                let _ = reply.send(response);
                                continue;
                            }
                            if backend_task.is_some() {
                                if action == "stop" {
                                    if let Some(handle) = &backend_cancel {
                                        handle.cancel();
                                    }
                                    backend_operation = backend_operation
                                        .checked_add(1)
                                        .expect("backend operation id exhausted");
                                    let read_only = backend_task.as_ref().is_some_and(|pending| {
                                        leaves_routing(&pending.1["action"])
                                    });
                                    let response = if read_only {
                                        json!({"ok":true,"request_id":id,"error":null})
                                    } else {
                                        quarantined = true;
                                        quarantine_handle = backend_cancel.clone();
                                        json!({"ok":false,"request_id":id,"error":"cancellation requested; output termination and routing recovery unconfirmed"})
                                    };
                                    requests.insert(
                                        id.to_owned(),
                                        (cmd.clone(), response.clone(), permit.clone()),
                                    );
                                    let _ = reply.send(response);
                                    continue;
                                }
                                let error = if action == "start_recording" {
                                    "soundcheck transition active"
                                } else {
                                    "soundcheck operation pending"
                                };
                                let response = json!({"ok":false,"request_id":id,"error":error});
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            if quarantined
                                && !(action == "stop"
                                    || (matches!(
                                        action,
                                        "rebind_recovery"
                                            | "return_live"
                                            | "accept_current_routing"
                                            | "stop_manual_output"
                                            | "return_manual_live"
                                    ) && quarantine_handle
                                        .as_ref()
                                        .is_some_and(|h| h.output_terminated())))
                            {
                                let response = json!({"ok":false,"request_id":id,"error":"routing recovery required; wait for backend and confirmed output termination, then rebind recovery and return live"});
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            if matches!(action, "arm_insert" | "disarm_insert" | "set_insert_level")
                            {
                                let (input, level) =
                                    (args["input"].as_u64(), args["level_db"].as_f64());
                                let deadline = Instant::now() + Duration::from_secs(10);
                                let outcome: Result<(), String> = if action == "arm_insert" {
                                    let asked = request["inserts_off_count"]
                                        .as_u64()
                                        .unwrap_or_else(crate::capture_client::inserts_off_count);
                                    let refusal = if args["confirmed"] != true {
                                        Some("Confirm the routing before you turn this on.")
                                    } else if input.is_none() || args["output"].as_u64().is_none() {
                                        Some("Choose an input and an output.")
                                    } else if !level.is_some_and(|db| (-60.0..=0.0).contains(&db)) {
                                        Some("The level must be between -60 and 0 dB.")
                                    } else {
                                        insert_refusal!().or_else(|| {
                                            clash(&selected, &insert_status, input, &args["output"])
                                        })
                                    };
                                    let insert = json!({
                                        "input": input,
                                        "output": args["output"],
                                        "level_db": level,
                                        "confirmed": args["confirmed"],
                                    });
                                    if refusal.is_none() {
                                        insert_error = None;
                                        // The input of the level meters is taken over.
                                        if let Some(task) = meter_pending.take() {
                                            task.abort();
                                        }
                                        if std::mem::take(&mut meter_only) {
                                            meter_until = None;
                                        }
                                    }
                                    if let Some(refusal) = refusal {
                                        Err(refusal.into())
                                    } else if let Some(c) = &client {
                                        insert_client = Some(c.generation());
                                        match c.arm_insert(&insert, asked, deadline).await {
                                            Ok(reply) => note_inserts(
                                                &reply,
                                                &mut insert_status,
                                                &mut capture_status,
                                                &mut monitor_status,
                                            ),
                                            Err(error) => {
                                                if error == crate::capture_client::NO_ANSWER {
                                                    inserts_unanswered!();
                                                } else if crate::capture_client::ended_all(&error) {
                                                    insert_error = Some(error.clone());
                                                }
                                                Err(error)
                                            }
                                        }
                                    } else if let (Some(path), Some(device)) =
                                        (helper.clone(), selected.clone())
                                    {
                                        generation = generation.wrapping_add(1);
                                        let prep = crate::capture_client::CaptureClient::prepare(
                                            path,
                                            device,
                                            (root.clone(), folders.current().to_owned()),
                                            generation,
                                            Instant::now() + Duration::from_secs(30),
                                        );
                                        let task = tokio::spawn(async move {
                                            let c = prep.ready().await.map_err(|e| {
                                                format!("The audio input could not be opened: {e}")
                                            })?;
                                            let deadline = Instant::now() + Duration::from_secs(10);
                                            let reply =
                                                c.arm_insert(&insert, asked, deadline).await?;
                                            Ok((c, reply))
                                        });
                                        monitor_pending =
                                            Some((id.to_owned(), cmd.clone(), vec![reply], task));
                                        continue;
                                    } else {
                                        Err("Select an audio interface first.".into())
                                    }
                                } else if let Some(input) = input {
                                    let own = client
                                        .as_ref()
                                        .filter(|c| insert_client == Some(c.generation()));
                                    let command = if action == "disarm_insert" {
                                        json!({"op":action, "input":input})
                                    } else {
                                        json!({"op":action, "input":input, "level_db":level})
                                    };
                                    match own {
                                        Some(_)
                                            if action == "set_insert_level" && level.is_none() =>
                                        {
                                            Err("The level must be between -60 and 0 dB.".into())
                                        }
                                        Some(c) => match c.inserts(command, deadline).await {
                                            Ok(reply) => note_inserts(
                                                &reply,
                                                &mut insert_status,
                                                &mut capture_status,
                                                &mut monitor_status,
                                            ),
                                            Err(_) => {
                                                inserts_unanswered!();
                                                Err(crate::capture_client::NO_ANSWER.into())
                                            }
                                        },
                                        None if action == "disarm_insert" => {
                                            // Only the note why it ended is left.
                                            if let Some(returns) = insert_status
                                                .as_mut()
                                                .and_then(|status| status["returns"].as_array_mut())
                                            {
                                                returns.retain(|r| r["input"] != input);
                                            }
                                            Ok(())
                                        }
                                        None => Err("This input is not on.".into()),
                                    }
                                } else {
                                    Err("Choose an input.".into())
                                };
                                settle_inserts!();
                                let response = match outcome {
                                    Ok(()) => json!({"ok":true,"request_id":id,"error":null}),
                                    Err(e) => json!({"ok":false,"request_id":id,"error":e}),
                                };
                                // A level comes many times and may be set again.
                                if action != "set_insert_level" {
                                    requests.insert(
                                        id.to_owned(),
                                        (cmd.clone(), response.clone(), permit.clone()),
                                    );
                                }
                                let _ = reply.send(response);
                                continue;
                            }
                            // Nothing else gets the interface while they are on.
                            let excluded = enters_playback(action)
                                || matches!(
                                    action,
                                    "play" | "select_device" | "probe_output"
                                );
                            let needs_stop = matches!(
                                action,
                                "delete_take"
                                    | "set_take_gain"
                                    | "rename_take"
                                    | "recover_take"
                                    | "import_take"
                                    | "export_take"
                                    | "set_recordings_folder"
                            );
                            let excluded = excluded || needs_stop && !recording!();
                            if excluded && insert_client.is_some() {
                                // They may have ended since the last look.
                                if let Some(c) = &client {
                                    let deadline = Instant::now() + Duration::from_secs(2);
                                    if let Ok(reply) = c.status_soft(deadline).await {
                                        let _ = note_inserts(
                                            &reply,
                                            &mut insert_status,
                                            &mut capture_status,
                                            &mut monitor_status,
                                        );
                                    }
                                }
                                settle_inserts!();
                            }
                            let refusal = if monitor_pending
                                .as_ref()
                                .is_some_and(|p| p.1["action"] == "arm_insert")
                                && (excluded || action == "start_recording")
                            {
                                Some("A live insert is starting. Try again in a moment.")
                            } else if excluded && inserts_run(&insert_status) {
                                Some("Turn off the live inserts first.")
                            } else {
                                None
                            };
                            if let Some(error) = refusal {
                                let response = json!({"ok":false,"request_id":id,"error":error});
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            if action == "input_meter" {
                                let response = if args["enabled"].as_bool() == Some(true) {
                                    meter_until = Some(Instant::now() + METER_LEASE);
                                    let reason = if client.is_some() || meter_pending.is_some() {
                                        // An open input already reports levels.
                                        None
                                    } else if shutting_down {
                                        Some("host shutting down")
                                    } else if pending.is_some() || monitor_pending.is_some() {
                                        Some("capture starting")
                                    } else if root.join("routing-journal.json").exists()
                                        || root.join("manual-routing-pending").exists()
                                        || cached_backend.as_ref().is_some_and(|(state, _)| {
                                            state.input_mode != "live"
                                                || state.transport != "stopped"
                                        })
                                        || s.status().transport != "stopped"
                                    {
                                        Some("stop transport and return to live first")
                                    } else if let Some(device) = selected.clone() {
                                        match helper.clone().filter(|path| path.is_file()) {
                                            Some(path) => {
                                                generation = generation.wrapping_add(1);
                                                let prep =
                                                    crate::capture_client::CaptureClient::prepare(
                                                        path,
                                                        device,
                                                        (
                                                            root.clone(),
                                                            folders.current().to_owned(),
                                                        ),
                                                        generation,
                                                        Instant::now() + Duration::from_secs(30),
                                                    );
                                                meter_pending = Some(tokio::spawn(async move {
                                                    let c = prep.ready().await?;
                                                    c.start_meter(
                                                        Instant::now() + Duration::from_secs(10),
                                                    )
                                                    .await?;
                                                    Ok(c)
                                                }));
                                                None
                                            }
                                            None => Some("capture helper unavailable"),
                                        }
                                    } else {
                                        Some("select an audio interface first")
                                    };
                                    match reason {
                                        None => json!({"ok":true,"request_id":id,"error":null}),
                                        Some(error) => {
                                            meter_until = None;
                                            json!({"ok":false,"request_id":id,"error":error})
                                        }
                                    }
                                } else {
                                    meter_until = None;
                                    close_meter!();
                                    json!({"ok":true,"request_id":id,"error":null})
                                };
                                // Asked every few seconds and safe to repeat, so
                                // the answer is not kept.
                                let _ = reply.send(response);
                                continue;
                            }
                            // Device actions never share the input with a meter.
                            if !matches!(
                                action,
                                "set_capture_channel_names"
                                    | "configure_monitor"
                                    | "set_take_gain"
                                    | "rename_take"
                                    | "set_track_mix"
                                    | "annotate"
                                    | "list_annotations"
                                    | "list_markers"
                                    | "rename_marker"
                                    | "move_marker"
                                    | "delete_marker"
                                    | "restore_marker"
                                    | "export_sections"
                                    | "analyze_channels"
                            ) {
                                close_meter!();
                                close_idle!();
                            }
                            let capture_active = pending.is_some()
                                || monitor_pending.is_some()
                                || (client.is_some() && !meter_only)
                                || s.status().transport == "recording";
                            if matches!(
                                action,
                                "configure_monitor"
                                    | "start_monitor"
                                    | "stop_monitor"
                                    | "stop_recording"
                            ) {
                                let monitor_deadline = Instant::now() + Duration::from_secs(10);
                                let outcome: Result<(), String> = match action {
                                    "configure_monitor" => {
                                        let prepared = (|| -> Result<Value, String> {
                                            if quarantined {
                                                return Err("routing recovery required before configuring monitoring".into());
                                            }
                                            let device = selected.as_ref().ok_or(
                                                "select an audio interface before configuring monitoring",
                                            )?;
                                            let config: openfader_audio::monitor::MonitorConfig =
                                                serde_json::from_value(args["config"].clone())
                                                    .map_err(|_| {
                                                        "monitor configuration is invalid"
                                                            .to_string()
                                                    })?;
                                            if config.schema != MONITOR_CONFIG_SCHEMA {
                                                return Err("monitor configuration version is not supported".into());
                                            }
                                            config
                                                .validate(usize::from(device.input_channels))
                                                .map_err(|e| e.to_string())?;
                                            if config.channels.len()
                                                != usize::from(device.input_channels)
                                            {
                                                return Err("monitor channel layout does not match the selected audio interface".into());
                                            }
                                            write_monitor_preference(&root, device, &config)?;
                                            let value = serde_json::to_value(&config)
                                                .map_err(|e| e.to_string())?;
                                            let auto_was = monitor_pref
                                                .as_ref()
                                                .is_some_and(|saved| saved.config.auto_start);
                                            if config.auto_start && !auto_was {
                                                monitor_auto_suppressed = false;
                                            }
                                            monitor_auto = config.auto_start;
                                            monitor_pref = Some(SavedMonitor {
                                                input: device.clone(),
                                                config,
                                            });
                                            monitor_pref_reason = None;
                                            monitor_retry_at = Instant::now();
                                            Ok(value)
                                        })();
                                        match prepared {
                                            Err(error) => Err(error),
                                            Ok(config_value) => {
                                                // Applied only to a running monitor; configuring
                                                // never starts or restarts the output by itself.
                                                let active = monitor_status
                                                    .as_ref()
                                                    .and_then(|status| status["active"].as_bool())
                                                    .unwrap_or(false);
                                                match (client.as_ref(), active) {
                                                    (Some(c), true) => c
                                                        .configure_monitor(
                                                            &config_value,
                                                            monitor_deadline,
                                                        )
                                                        .await
                                                        .and_then(|value| {
                                                            monitor_status = value
                                                                .get("monitor")
                                                                .cloned()
                                                                .filter(|value| !value.is_null());
                                                            let error = value["error"]
                                                                .as_str()
                                                                .map(str::to_owned);
                                                            match error {
                                                                Some(error) => Err(error),
                                                                None => Ok(()),
                                                            }
                                                        }),
                                                    _ => Ok(()),
                                                }
                                            }
                                        }
                                    }
                                    "start_monitor" => {
                                        if quarantined {
                                            Err("routing recovery required before starting monitoring".into())
                                        } else if root.join("manual-routing-pending").exists() {
                                            Err("return to live before starting monitoring".into())
                                        } else if cached_backend
                                            .as_ref()
                                            .is_some_and(|(state, _)| state.input_mode != "live")
                                        {
                                            Err("live capture must be in live mode".into())
                                        } else if monitor_pending.is_some() {
                                            Err("monitor starting".into())
                                        } else if pending.is_some() {
                                            Err("capture active".into())
                                        } else {
                                            let prepared = (|| -> Result<Value, String> {
                                                let device = selected
                                                    .as_ref()
                                                    .ok_or("select an audio interface before starting monitoring")?;
                                                let saved = monitor_pref
                                                    .as_ref()
                                                    .ok_or("no saved monitor configuration")?;
                                                if !same_device(&saved.input, device) {
                                                    return Err("monitor routing was saved for a different audio interface; review and save monitoring again".into());
                                                }
                                                let config = &saved.config;
                                                config
                                                    .validate(usize::from(device.input_channels))
                                                    .map_err(|e| e.to_string())?;
                                                if config.channels.len()
                                                    != usize::from(device.input_channels)
                                                {
                                                    return Err("monitor channel layout does not match the selected audio interface".into());
                                                }
                                                #[cfg(windows)]
                                                {
                                                    if monitor_outputs.is_empty()
                                                        && monitor_outputs_error.is_none()
                                                    {
                                                        if monitor_scan.is_none()
                                                            && !monitor_scan_started
                                                        {
                                                            if let Some(path) = helper.clone() {
                                                                let (scan_tx, scan_rx) =
                                                                    mpsc::channel();
                                                                std::thread::spawn(move || {
                                                                    let _ = scan_tx.send(list_monitor_outputs(
                                                                        &path,
                                                                        Instant::now() + Duration::from_secs(10),
                                                                    ));
                                                                });
                                                                monitor_scan = Some(scan_rx);
                                                                monitor_scan_started = true;
                                                            }
                                                        }
                                                        pump_monitor_scan(
                                                            &mut monitor_scan,
                                                            &mut monitor_outputs,
                                                            &mut monitor_outputs_error,
                                                        );
                                                    }
                                                    if monitor_outputs.is_empty()
                                                        && monitor_outputs_error.is_none()
                                                    {
                                                        return Err(
                                                            "Scanning monitor output devices"
                                                                .into(),
                                                        );
                                                    }
                                                    if !monitor_outputs.iter().any(|output| {
                                                        output.id == config.output_device_id
                                                    }) {
                                                        let error = monitor_outputs_error.clone().unwrap_or_else(|| {
                                                            "The saved monitor output device is unavailable".into()
                                                        });
                                                        monitor_error = Some(error.clone());
                                                        return Err(error);
                                                    }
                                                }
                                                let value = serde_json::to_value(config)
                                                    .map_err(|e| e.to_string())?;
                                                monitor_auto = config.auto_start;
                                                Ok(value)
                                            })(
                                            );
                                            match prepared {
                                                Err(error) => {
                                                    if error != "no saved monitor configuration"
                                                        && error
                                                            != "Scanning monitor output devices"
                                                    {
                                                        monitor_error = Some(error.clone());
                                                    }
                                                    Err(error)
                                                }
                                                Ok(config_value) => {
                                                    monitor_auto_suppressed = false;
                                                    monitor_retry_at = Instant::now();
                                                    if let Some(c) = &client {
                                                        match c
                                                            .start_monitor(
                                                                &config_value,
                                                                monitor_deadline,
                                                            )
                                                            .await
                                                        {
                                                            Err(error) => Err(error),
                                                            Ok(value) => {
                                                                monitor_status = value
                                                                    .get("monitor")
                                                                    .cloned()
                                                                    .filter(|value| {
                                                                        !value.is_null()
                                                                    });
                                                                let error = value["error"]
                                                                    .as_str()
                                                                    .map(str::to_owned);
                                                                monitor_error = error.clone();
                                                                match error {
                                                                    Some(error) => Err(format!(
                                                                        "monitor failed: {error}"
                                                                    )),
                                                                    None => Ok(()),
                                                                }
                                                            }
                                                        }
                                                    } else if let Some(path) =
                                                        helper.clone().filter(|path| path.is_file())
                                                    {
                                                        let device = selected.clone().unwrap();
                                                        generation = generation.wrapping_add(1);
                                                        let gen = generation;
                                                        let prep = crate::capture_client::CaptureClient::prepare(
                                                            path,
                                                            device,
                                                            (root.clone(), folders.current().to_owned()),
                                                            gen,
                                                            Instant::now() + Duration::from_secs(30),
                                                        );
                                                        let task = tokio::spawn(async move {
                                                            let c = prep.ready().await?;
                                                            let value = c
                                                                .start_monitor(
                                                                    &config_value,
                                                                    Instant::now()
                                                                        + Duration::from_secs(10),
                                                                )
                                                                .await?;
                                                            let error = value["error"]
                                                                .as_str()
                                                                .map(str::to_owned);
                                                            let monitor = value
                                                                .get("monitor")
                                                                .cloned()
                                                                .unwrap_or(Value::Null);
                                                            Ok((
                                                                c,
                                                                json!({"monitor":monitor,"error":error}),
                                                            ))
                                                        });
                                                        monitor_pending = Some((
                                                            id.to_owned(),
                                                            cmd.clone(),
                                                            vec![reply],
                                                            task,
                                                        ));
                                                        continue;
                                                    } else {
                                                        Err("capture helper unavailable".into())
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    "stop_monitor" => {
                                        resume_monitor = None;
                                        if let Some((id, cmd, replies, task)) = monitor_pending
                                            .take_if(|p| p.1["action"] != "arm_insert")
                                        {
                                            task.abort();
                                            let response = json!({"ok":false,"request_id":id,"error":"monitor start cancelled"});
                                            requests.insert(id, (cmd, response.clone(), None));
                                            for reply in replies {
                                                let _ = reply.send(response.clone());
                                            }
                                        }
                                        monitor_auto_suppressed = true;
                                        let mut error = None;
                                        if let Some(c) = &client {
                                            match c.stop_monitor(monitor_deadline).await {
                                                Err(failure) => error = Some(failure),
                                                Ok(value) => {
                                                    monitor_status = value
                                                        .get("monitor")
                                                        .cloned()
                                                        .filter(|value| !value.is_null());
                                                    error =
                                                        value["error"].as_str().map(str::to_owned);
                                                }
                                            }
                                            if !recording!() && !inserts_run(&insert_status) {
                                                generation = generation.wrapping_add(1);
                                                let c = client.take().unwrap();
                                                match c
                                                    .stop(Instant::now() + Duration::from_secs(2))
                                                    .await
                                                {
                                                    Ok(stopped) => {
                                                        capture_error = stopped["stop_error"]
                                                            .as_str()
                                                            .map(str::to_owned);
                                                        capture_status =
                                                            Some(stopped["status"].clone());
                                                    }
                                                    Err(e) => {
                                                        capture_status = None;
                                                        capture_error = Some(e);
                                                    }
                                                }
                                                monitor_status = None;
                                            }
                                        } else {
                                            monitor_status = None;
                                        }
                                        monitor_error = error.clone();
                                        match error {
                                            Some(error) => Err(error),
                                            None => Ok(()),
                                        }
                                    }
                                    _ => {
                                        if let Some(c) = &client {
                                            match c.stop_recording(monitor_deadline).await {
                                                Err(error) => Err(error),
                                                Ok(value) => {
                                                    if let Some(status) = value.get("status") {
                                                        capture_status = Some(status.clone());
                                                    }
                                                    monitor_status = value
                                                        .get("monitor")
                                                        .cloned()
                                                        .filter(|value| !value.is_null());
                                                    let stop_error = capture_stop_error(&value);
                                                    capture_error = stop_error.clone();
                                                    match stop_error {
                                                        Some(error) => Err(error),
                                                        None => Ok(()),
                                                    }
                                                }
                                            }
                                        } else {
                                            Ok(())
                                        }
                                    }
                                };
                                if outcome.is_ok() && action == "stop_recording" {
                                    close_idle!();
                                }
                                let response = match outcome {
                                    Ok(()) => json!({"ok":true,"request_id":id,"error":null}),
                                    Err(e) => json!({"ok":false,"request_id":id,"error":e}),
                                };
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            if action == "probe_output" {
                                let idle = !capture_active
                                    && !quarantined
                                    && !root.join("routing-journal.json").exists()
                                    && !root.join("manual-routing-pending").exists()
                                    && cached_backend
                                        .as_ref()
                                        .is_none_or(|(state, _)| state.input_mode == "live");
                                let response = if !idle || args["diagnostic_ack"] != true {
                                    json!({"ok":false,"request_id":id,"error":"probe requires idle live transport and explicit diagnostic_ack"})
                                } else if let (Some(helper), Some(device)) =
                                    (helper.clone(), selected.clone())
                                {
                                    let outcome = tokio::task::spawn_blocking(move || {
                                        use openfader_audio::process_supervisor::ProcessSupervisor;
                                        let deadline = std::time::Instant::now() + Duration::from_secs(10);
                                        let mut stages = Vec::new();
                                        let mut child = ProcessSupervisor::spawn(helper, ["--probe-output", device.id.as_str(), &device.sample_rate.to_string()])
                                            .map_err(|e| e.to_string())?;
                                        let pid = child.id();
                                        let result = child.wait_for_ready(deadline, 4096, |value| {
                                            stages.push(value.clone());
                                            value["stage"] == "stream_dropped" || value["stage"] == "error"
                                        });
                                        let exit = child.stop(deadline).map_err(|e| e.to_string())?;
                                        Ok::<_, String>(json!({"pid":pid,"stages":stages,"result":result.map_err(|e| e.to_string()),"exit_success":exit.success()}))
                                    }).await;
                                    match outcome {
                                        Ok(Ok(probe)) => {
                                            json!({"ok":true,"request_id":id,"probe":probe})
                                        }
                                        other => {
                                            json!({"ok":false,"request_id":id,"error":format!("probe failed: {other:?}")})
                                        }
                                    }
                                } else {
                                    json!({"ok":false,"request_id":id,"error":"select an interface first"})
                                };
                                requests.insert(
                                    id.to_owned(),
                                    (cmd.clone(), response.clone(), permit.clone()),
                                );
                                let _ = reply.send(response);
                                continue;
                            }
                            // Listening changed nothing, so a recording just ends it.
                            if action == "start_recording" && listening {
                                if let Some(b) = backend.as_mut() {
                                    let _ = b.command("return_live", args).await;
                                    listening = b.listening();
                                    cached_backend = Some((b.state(), b.available()));
                                }
                            }
                            let playback_entry = enters_playback(action);
                            if action == "prepare_soundcheck" || playback_entry {
                                let recording_active = pending.is_some()
                                    || s.status().transport == "recording"
                                    || capture_status
                                        .as_ref()
                                        .is_some_and(|status| status["transport"] == "recording");
                                let error = if pending.is_some() {
                                    Some("capture active")
                                } else if backend.is_none() {
                                    Some("Playback is unavailable on this recorder host.")
                                } else if recording_active {
                                    Some("Stop recording before starting playback.")
                                } else if playback_entry && monitor_pending.is_some() {
                                    Some("Input monitoring is starting. Wait for it to finish before playback.")
                                } else {
                                    None
                                };
                                if let Some(error) = error {
                                    let response =
                                        json!({"ok":false,"request_id":id,"error":error});
                                    requests.insert(
                                        id.to_owned(),
                                        (cmd.clone(), response.clone(), permit.clone()),
                                    );
                                    let _ = reply.send(response);
                                    continue;
                                }
                            }
                            // The tracks that the player has to be told about.
                            let mut audible: Option<Vec<bool>> = None;
                            if playback_entry {
                                let take = args["take_id"].as_str();
                                audible = take
                                    .and_then(|take| track_mix.get(take))
                                    .map(TrackMix::audible);
                                // The player refuses this while another take plays.
                                if cached_backend
                                    .as_ref()
                                    .is_none_or(|(state, _)| state.input_mode == "live")
                                {
                                    playing_take = take.map(str::to_owned);
                                }
                            } else if action == "set_track_mix" {
                                match changed_track_mix(&folders, &track_mix, args) {
                                    Err(error) => {
                                        let response =
                                            json!({"ok":false,"request_id":id,"error":error});
                                        requests.insert(
                                            id.to_owned(),
                                            (cmd.clone(), response.clone(), permit.clone()),
                                        );
                                        let _ = reply.send(response);
                                        continue;
                                    }
                                    Ok((take, mix)) => {
                                        let playing = playing_take.as_ref() == Some(&take)
                                            && cached_backend.as_ref().is_some_and(|(state, _)| {
                                                state.input_mode != "live"
                                            });
                                        audible = playing.then(|| mix.audible());
                                        let before = track_mix.insert(take.clone(), mix);
                                        // Taken back when the player refuses it.
                                        if playing && backend.is_some() {
                                            track_mix_before = Some((take, before));
                                        }
                                    }
                                }
                            }
                            let dispatch = backend.is_some()
                                && match action {
                                    "set_track_mix" => audible.is_some(),
                                    "prepare_soundcheck"
                                    | "enter_soundcheck"
                                    | "enter_manual_soundcheck"
                                    | "listen_take" => true,
                                    "accept_current_routing" => !capture_active,
                                    "play" | "pause" | "seek" | "set_loop" | "set_track_eq"
                                    | "set_mix"
                                    | "rebind_recovery" | "stop_manual_output"
                                    | "return_manual_live" | "return_live" => true,
                                    "stop" => {
                                        quarantined
                                            || !capture_active
                                                && cached_backend.as_ref().is_some_and(
                                                    |(state, _)| state.input_mode != "live",
                                                )
                                    }
                                    _ => false,
                                };
                            if dispatch {
                                // Never attach a new client's grant to an active helper.
                                if permit.is_some()
                                    && cached_backend.as_ref().is_none_or(|(state, _)| {
                                        state.input_mode != "live" || state.transport != "stopped"
                                    })
                                {
                                    let response = json!({"ok":false,"request_id":id,"error":"Return to live before starting another soundcheck"});
                                    requests.insert(
                                        id.to_owned(),
                                        (cmd.clone(), response.clone(), permit),
                                    );
                                    let _ = reply.send(response);
                                    continue;
                                }
                                backend_operation = backend_operation
                                    .checked_add(1)
                                    .expect("backend operation id exhausted");
                                let mut owned = backend.take().unwrap();
                                if matches!(
                                    action,
                                    "prepare_soundcheck"
                                        | "enter_soundcheck"
                                        | "enter_manual_soundcheck"
                                        | "listen_take"
                                        | "play"
                                ) {
                                    owned.configure(helper.clone(), selected.clone());
                                }
                                let cancellation = owned.cancellation_handle();
                                if let Some(grant) = permit.clone() {
                                    cancellation.bind_remote(grant);
                                }
                                backend_cancel = Some(cancellation.clone());
                                let monitor = if playback_entry { client.take() } else { None };
                                if monitor.is_some() {
                                    monitor_auto_suppressed = true;
                                }
                                let action = action.to_owned();
                                let mut args = args.clone();
                                // Only the mix kept here says what is heard.
                                if let Some(tracks) = &audible {
                                    args["audible"] = json!(tracks);
                                } else if let Some(args) = args.as_object_mut() {
                                    args.remove("audible");
                                }
                                let take = args["take_id"].as_str().map(str::to_owned);
                                let loads = plugins.clone().zip(take).filter(|_| playback_entry);
                                let task = tokio::spawn(async move {
                                    let handoff = match monitor {
                                        Some(c) => Some(release_monitor_for_playback(c).await),
                                        None => None,
                                    };
                                    let free = handoff.as_ref().is_none_or(|h| h.error.is_none());
                                    if let Some((plugins, take)) = loads.filter(|_| free) {
                                        // Stop does not wait for a plugin.
                                        tokio::select! {
                                            () = plugins.load_take(&take) => {}
                                            () = until_cancelled(&cancellation) => {}
                                        }
                                    }
                                    let mut started = false;
                                    let result = if let Some(error) =
                                        handoff.as_ref().and_then(|h| h.error.clone())
                                    {
                                        Err(error)
                                    } else if cancellation.cancellation_requested() {
                                        Err("Playback preparation was cancelled.".into())
                                    } else {
                                        started = true;
                                        owned.command(&action, &args).await
                                    };
                                    if !started {
                                        // No output command ran; no helper or routing
                                        // change can outlive this reserved operation.
                                        cancellation
                                            .terminated
                                            .store(true, std::sync::atomic::Ordering::Release);
                                    }
                                    (owned, result, handoff, started)
                                });
                                backend_deadline =
                                    Some(tokio::time::Instant::now() + Duration::from_secs(30));
                                backend_task = Some((
                                    id.to_owned(),
                                    cmd.clone(),
                                    vec![reply],
                                    task,
                                    backend_operation,
                                    permit,
                                ));
                                continue;
                            }
                            let result = match cmd["action"].as_str().unwrap_or("") {
                                "select_device"
                                    if root.join("manual-routing-pending").exists()
                                        || cached_backend.as_ref().is_some_and(|(state, _)| {
                                            state.input_mode != "live"
                                        }) =>
                                {
                                    Err("return to live before changing the interface".into())
                                }
                                "select_device" => args["device_id"]
                                    .as_str()
                                    .ok_or_else(|| "device_id required".to_string())
                                    .and_then(|id| {
                                        let mut found = devices.iter().filter(|d| d.id == id);
                                        let device = found.next().ok_or_else(|| {
                                            "device is not in the latest scan".to_string()
                                        })?;
                                        if found.next().is_some() {
                                            return Err("ambiguous audio interface".to_string());
                                        }
                                        Ok(device.clone())
                                    })
                                    .and_then(|device| {
                                        if pending.is_some()
                                            || monitor_pending.is_some()
                                            || client.is_some()
                                        {
                                            return Err("capture active".into());
                                        }
                                        let names = saved_device
                                            .as_ref()
                                            .filter(|(saved, _)| same_device(saved, &device))
                                            .map(|(_, names)| names.clone())
                                            .unwrap_or_default();
                                        write_device_preference(&root, &device, &names)?;
                                        s.select_discovered_device(device.clone())
                                            .map_err(|e| e.to_string())?;
                                        // The stopped helper still describes the previous interface.
                                        capture_status = None;
                                        selected = Some(device.clone());
                                        capture_channel_names = names.clone();
                                        saved_device = Some((device.clone(), names));
                                        restore_reason = None;
                                        descriptor_dirty = true;
                                        // Monitor routing belongs to one exact interface
                                        // snapshot; a different interface needs a fresh review.
                                        match &monitor_pref {
                                            Some(saved) if same_device(&saved.input, &device) => {
                                                monitor_error = None;
                                                monitor_auto = saved.config.auto_start
                                                    && !monitor_auto_suppressed;
                                                monitor_retry_at = Instant::now();
                                            }
                                            Some(_) => {
                                                monitor_auto = false;
                                                monitor_error = Some("Monitor routing was saved for a different audio interface; review and save monitoring again".into());
                                            }
                                            None => {}
                                        }
                                        if let Some(backend) = &mut backend {
                                            backend.configure(helper.clone(), selected.clone());
                                            cached_backend =
                                                Some((backend.state(), backend.available()));
                                            soundcheck_reason = backend.unavailable_reason();
                                        }
                                        Ok(())
                                    }),
                                "set_capture_channel_names" => {
                                    if capture_active
                                        || root.join("routing-journal.json").exists()
                                        || root.join("manual-routing-pending").exists()
                                        || cached_backend.as_ref().is_some_and(|(state, _)| {
                                            state.input_mode != "live"
                                                || state.transport != "stopped"
                                        })
                                    {
                                        Err("stop transport and return to live before changing input labels".into())
                                    } else if let Some(device) = selected.as_ref().filter(|d| {
                                        args["device_id"].as_str() == Some(d.id.as_str())
                                    }) {
                                        if args["auto"] == true {
                                            let mapping = if let Some(engine) = engine.clone() {
                                                tokio::time::timeout(
                                                    Duration::from_secs(3),
                                                    async move {
                                                        engine
                                                            .selector_session()
                                                            .await?
                                                            .recorder_descriptor()
                                                            .await
                                                    },
                                                )
                                                .await
                                                .map_err(|_| {
                                                    "USB patch readback timed out".to_string()
                                                })
                                                .and_then(|r| r.map_err(|e| e.to_string()))
                                            } else {
                                                Err("Mixer connection unavailable".into())
                                            };
                                            match mapping {
                                                Ok(Some(descriptor)) if recorder_capture_matches(&descriptor, device) => {
                                                    write_device_preference(&root, device, &[]).map(|_| {
                                                        capture_channel_names.clear();
                                                        saved_device = Some((device.clone(), Vec::new()));
                                                        recorder_descriptor = Some(descriptor);
                                                        descriptor_reason = None;
                                                        if let Some(job) = descriptor_job.take() { job.abort(); }
                                                        descriptor_dirty = false;
                                                    })
                                                }
                                                Ok(Some(descriptor)) => Err(capture_interface_mismatch(&descriptor, device)),
                                                Ok(None) => Err("The connected mixer does not expose a readable USB patch for automatic naming.".into()),
                                                Err(e) => Err(format!("Auto names unavailable: {e}")),
                                            }
                                        } else {
                                            let names: Result<Vec<String>, _> =
                                                serde_json::from_value(
                                                    args["channel_names"].clone(),
                                                );
                                            names
                                                .map_err(|_| {
                                                    "channel_names must be an array of strings"
                                                        .to_string()
                                                })
                                                .and_then(|names| {
                                                    let names =
                                                        openfader_audio::validate_channel_names(
                                                            Some(&names),
                                                            device.input_channels,
                                                        )
                                                        .map_err(|e| e.to_string())?;
                                                    write_device_preference(&root, device, &names)?;
                                                    capture_channel_names = names.clone();
                                                    saved_device = Some((device.clone(), names));
                                                    Ok(())
                                                })
                                        }
                                    } else {
                                        Err("device_id must match the selected audio interface"
                                            .into())
                                    }
                                }
                                "start_recording" => {
                                    if cached_backend
                                        .as_ref()
                                        .is_some_and(|(state, _)| state.input_mode != "live")
                                        || root.join("routing-journal.json").exists()
                                        || root.join("manual-routing-pending").exists()
                                    {
                                        Err("routing recovery required before recording".into())
                                    } else if pending.is_some() {
                                        Err("capture active".into())
                                    } else if monitor_pending.is_some() {
                                        Err("monitor starting".into())
                                    } else if let Some(problem) = folders.problem() {
                                        // Never on another disk instead.
                                        Err(problem.into())
                                    } else if args["take_id"]
                                        .as_str()
                                        .is_some_and(|take| folders.of(take) != folders.current())
                                    {
                                        Err("This take is there already.".into())
                                    } else if args.get("name").is_some_and(|name| {
                                        !name.is_null()
                                            && name
                                                .as_str()
                                                .and_then(|name| {
                                                    openfader_audio::validate_take_name(name).ok()
                                                })
                                                .is_none()
                                    }) {
                                        Err("invalid take name".into())
                                    } else if let (Some(device), Some(take)) = (
                                        selected.clone(),
                                        args["take_id"].as_str(),
                                    ) {
                                        let names = match args.get("channel_names") {
                                            None | Some(Value::Null) => Ok(None),
                                            Some(value) => {
                                                serde_json::from_value::<Vec<String>>(value.clone())
                                                    .map_err(|_| {
                                                        "channel_names must be an array of strings"
                                                            .to_string()
                                                    })
                                                    .and_then(|names| {
                                                        openfader_audio::validate_channel_names(
                                                            Some(&names),
                                                            device.input_channels,
                                                        )
                                                        .map(Some)
                                                        .map_err(|e| e.to_string())
                                                    })
                                            }
                                        };
                                        let names = match names {
                                            Ok(names) => names,
                                            Err(error) => {
                                                let response = json!({"ok":false,"request_id":id,"error":error});
                                                requests.insert(
                                                    id.to_owned(),
                                                    (cmd.clone(), response.clone(), permit.clone()),
                                                );
                                                let _ = reply.send(response);
                                                continue;
                                            }
                                        };
                                        // The interface opens while the mixer is asked, so a
                                        // slow answer does not hold up the start.
                                        let asked = Instant::now();
                                        let opening = if client.is_none() {
                                            helper.clone().filter(|p| p.is_file()).map(|path| {
                                                generation = generation.wrapping_add(1);
                                                let mut prep =
                                                    crate::capture_client::CaptureClient::prepare(
                                                        path,
                                                        device,
                                                        (root.clone(), folders.current().to_owned()),
                                                        generation,
                                                        asked + Duration::from_secs(30),
                                                    );
                                                opening_take = Some(OpeningTake::new(
                                                    folders.current(),
                                                    take,
                                                    prep.take_ended(),
                                                ));
                                                (generation, prep)
                                            })
                                        } else {
                                            None
                                        };
                                        // Re-read mapping at record start, rather than trusting stale
                                        // UI channel order or a cached USB patch.
                                        let (automatic_names, capture_sources) =
                                            if let Some(engine) = engine.clone() {
                                                match tokio::time::timeout(
                                                    Duration::from_secs(3),
                                                    async move {
                                                        engine
                                                            .selector_session()
                                                            .await?
                                                            .recorder_descriptor()
                                                            .await
                                                    },
                                                )
                                                .await
                                                {
                                                    Ok(Ok(Some(descriptor)))
                                                        if selected.as_ref().is_some_and(
                                                            |device| {
                                                                recorder_capture_matches(
                                                                    &descriptor,
                                                                    device,
                                                                )
                                                            },
                                                        ) =>
                                                    {
                                                        (
                                                            descriptor.channel_names,
                                                            descriptor.capture_sources,
                                                        )
                                                    }
                                                    _ => (Vec::new(), Vec::new()),
                                                }
                                            } else {
                                                (Vec::new(), Vec::new())
                                            };
                                        let mapped = asked.elapsed();
                                        // A take needs a name for each input, also where the
                                        // mixer has none.
                                        active_capture_names = automatic_names
                                            .into_iter()
                                            .enumerate()
                                            .map(|(index, name)| {
                                                if name.trim().is_empty() {
                                                    format!("Channel {}", index + 1)
                                                } else {
                                                    name
                                                }
                                            })
                                            .collect();
                                        if active_capture_names.is_empty() {
                                            descriptor_reason = Some("Fresh capture mapping could not be verified for the selected interface at record start".into());
                                        }
                                        let names = names.or_else(|| {
                                            if !capture_channel_names.is_empty() {
                                                Some(capture_channel_names.clone())
                                            } else if !active_capture_names.is_empty() {
                                                Some(active_capture_names.clone())
                                            } else {
                                                None
                                            }
                                        });
                                        active_capture_names = names.clone().unwrap_or_default();
                                        if let Some(c) = &client {
                                            // Monitor-only sessions already own the one
                                            // ASIO stream; attach the take without reopening.
                                            let gen = c.generation();
                                            let name = args["name"].as_str();
                                            match c
                                                .commit_retained(
                                                    gen,
                                                    take,
                                                    name,
                                                    names.as_deref(),
                                                    Some(&capture_sources),
                                                )
                                                .await
                                            {
                                                Err(error) => {
                                                    // It may start it all the same, later.
                                                    if crate::capture_client::transport_recoverable(&error) {
                                                        take_unsure = Some(gen);
                                                    }
                                                    capture_error = Some(error.clone());
                                                    Err(error)
                                                }
                                                Ok(value) => {
                                                    if let Some(error) = value["error"].as_str() {
                                                        capture_error = Some(error.to_owned());
                                                        Err(format!("capture failed: {error}"))
                                                    } else {
                                                        capture_status =
                                                            Some(value["status"].clone());
                                                        monitor_status = value
                                                            .get("monitor")
                                                            .cloned()
                                                            .filter(|value| !value.is_null());
                                                        capture_error = None;
                                                        Ok(())
                                                    }
                                                }
                                            }
                                        } else if let Some((gen, prep)) = opening {
                                            let take = take.to_owned();
                                            let name =
                                                args["name"].as_str().map(str::to_owned);
                                            let task = tokio::spawn(async move {
                                                let c = prep.ready().await?;
                                                let opened = asked.elapsed();
                                                let v = c
                                                    .commit_with_mapping(
                                                        gen,
                                                        &take,
                                                        name.as_deref(),
                                                        names.as_deref(),
                                                        Some(&capture_sources),
                                                    )
                                                    .await?;
                                                eprintln!(
                                                    "recording started after {} ms: mixer {} ms, interface {} ms",
                                                    asked.elapsed().as_millis(),
                                                    mapped.as_millis(),
                                                    opened.as_millis()
                                                );
                                                Ok((c, v["status"].clone()))
                                            });
                                            pending = Some((
                                                id.to_owned(),
                                                cmd.clone(),
                                                vec![reply],
                                                task,
                                            ));
                                            continue;
                                        } else {
                                            Err("capture helper and take_id required".into())
                                        }
                                    } else {
                                        Err("selected device and take_id required".into())
                                    }
                                }
                                "stop" => {
                                    // Meant for the start of one take only: nothing
                                    // else that runs by now may end with it.
                                    if let Some(only) = args["only_take"].as_str() {
                                        let opening = pending.is_some()
                                            && opening_take.as_ref().is_some_and(|o| o.id == only);
                                        let recording =
                                            capture_status.as_ref().is_some_and(|status| {
                                                status["transport"] == "recording"
                                                    && status["selected_take_id"] == only
                                            });
                                        if !opening && !recording {
                                            let response =
                                                json!({"ok":true,"request_id":id,"error":null});
                                            requests.insert(
                                                id.to_owned(),
                                                (cmd.clone(), response.clone(), permit.clone()),
                                            );
                                            let _ = reply.send(response);
                                            continue;
                                        }
                                    }
                                    if let Some((id, cmd, replies, task)) = pending.take() {
                                        task.abort();
                                        // Before the answer, so that no list shows it.
                                        if let Some(begun) = opening_take.take() {
                                            begun.discard().await;
                                        }
                                        let response = json!({"ok":false,"request_id":id,"error":"capture cancelled"});
                                        requests.insert(id, (cmd, response.clone(), None));
                                        for reply in replies {
                                            let _ = reply.send(response.clone());
                                        }
                                    }
                                    if let Some((id, cmd, replies, task)) = monitor_pending.take() {
                                        task.abort();
                                        let error = if cmd["action"] == "arm_insert" {
                                            "The live insert was cancelled."
                                        } else {
                                            "monitor start cancelled"
                                        };
                                        let response =
                                            json!({"ok":false,"request_id":id,"error":error});
                                        requests.insert(id, (cmd, response.clone(), None));
                                        for reply in replies {
                                            let _ = reply.send(response.clone());
                                        }
                                    }
                                    if let Some(c) = &client {
                                        let mut recording = capture_status
                                            .as_ref()
                                            .and_then(|status| status["transport"].as_str())
                                            == Some("recording");
                                        if capture_status.is_none()
                                            || take_unsure == Some(c.generation())
                                        {
                                            // Unknown cached transport cannot authorize a
                                            // terminal stop; confirm with the helper first.
                                            match c.status().await {
                                                Ok(value) => {
                                                    take_unsure = None;
                                                    recording = value["status"]["transport"]
                                                        == "recording";
                                                    capture_status =
                                                        Some(value["status"].clone());
                                                    monitor_status = value
                                                        .get("monitor")
                                                        .cloned()
                                                        .filter(|value| !value.is_null());
                                                }
                                                Err(error) => {
                                                    let response = json!({"ok":false,"request_id":id,"error":format!("cannot confirm capture transport: {error}")});
                                                    requests.insert(id.to_owned(), (cmd.clone(), response.clone(), permit.clone()));
                                                    let _ = reply.send(response);
                                                    continue;
                                                }
                                            }
                                        }
                                        if recording {
                                            // Stop the take; monitoring keeps the stream.
                                            match c
                                                .stop_recording(
                                                    Instant::now() + Duration::from_secs(10),
                                                )
                                                .await
                                            {
                                                Ok(value) => {
                                                    if let Some(status) = value.get("status") {
                                                        capture_status = Some(status.clone());
                                                    }
                                                    monitor_status = value
                                                        .get("monitor")
                                                        .cloned()
                                                        .filter(|value| !value.is_null());
                                                    let stop_error = capture_stop_error(&value);
                                                    capture_error = stop_error.clone();
                                                    match stop_error {
                                                        Some(error) => Err(error),
                                                        None => Ok(()),
                                                    }
                                                }
                                                Err(error) => {
                                                    capture_error = Some(error.clone());
                                                    Err(error)
                                                }
                                            }
                                        } else if inserts_run(&insert_status) {
                                            // The take has ended by itself. This
                                            // must not take the inserts with it.
                                            Ok(())
                                        } else {
                                            // Legacy stop stays terminal for a session
                                            // that is not recording.
                                            monitor_auto_suppressed = monitor_pref.is_some();
                                            generation = generation.wrapping_add(1);
                                            let c = client.take().unwrap();
                                            monitor_status = None;
                                            match c
                                                .stop(
                                                    Instant::now() + Duration::from_secs(2),
                                                )
                                                .await
                                            {
                                                Ok(stopped) => {
                                                    capture_error = stopped["stop_error"]
                                                        .as_str()
                                                        .map(str::to_owned);
                                                    capture_status =
                                                        Some(stopped["status"].clone());
                                                    Ok(())
                                                }
                                                Err(e) => {
                                                    capture_status = None;
                                                    capture_error = Some(e.clone());
                                                    Err(e)
                                                }
                                            }
                                        }
                                    } else {
                                        let capture_active = pending.is_some()
                                            || monitor_pending.is_some()
                                            || s.status().transport == "recording";
                                        generation = generation.wrapping_add(1);
                                        if !capture_active
                                            && backend
                                                .as_ref()
                                                .is_some_and(|b| b.state().input_mode != "live")
                                        {
                                            backend.as_mut().unwrap().command("stop", args).await
                                        } else {
                                            s.stop().map_err(|e| e.to_string())
                                        }
                                    }
                                }
                                "delete_take" | "set_take_gain" | "rename_take" | "recover_take"
                                    if transfer.as_ref().is_some_and(|t| {
                                        t.cmd["args"]["take_id"] == args["take_id"]
                                    }) =>
                                {
                                    Err("This take is being copied. Wait until it is done.".into())
                                }
                                "import_take" | "export_take" if transfer.is_some() => {
                                    Err("Another take is being copied. Wait until it is done.".into())
                                }
                                "delete_take" => {
                                    if capture_active
                                        || s.status().transport != "stopped"
                                        || root.join("manual-routing-pending").exists()
                                        || cached_backend
                                            .as_ref()
                                            .is_some_and(|(state, _)| state.input_mode != "live")
                                    {
                                        Err("stop recording and playback and return to live before deleting a take".into())
                                    } else if args["confirm"] != true {
                                        Err("take deletion requires explicit confirmation".into())
                                    } else {
                                        args["take_id"]
                                            .as_str()
                                            .ok_or_else(|| "take_id required".to_string())
                                            .and_then(|take| {
                                                s.delete_take(take).map_err(|e| e.to_string())
                                            })
                                    }
                                }
                                "set_track_mix" => Ok(()),
                                "set_recordings_folder" => {
                                    if capture_active
                                        || s.status().transport != "stopped"
                                        || cached_backend
                                            .as_ref()
                                            .is_some_and(|(state, _)| state.input_mode != "live")
                                    {
                                        Err("stop recording, playback and monitoring before changing the recordings folder".into())
                                    } else if transfer.is_some() {
                                        Err("A take is being copied. Wait until it is done.".into())
                                    } else {
                                        let folder = match &args["folder"] {
                                            Value::Null => Ok(None),
                                            Value::String(folder) => Ok(Some(folder.into())),
                                            _ => Err("folder must be a path".to_string()),
                                        };
                                        let chosen = match folder {
                                            Ok(folder) => {
                                                disk_look::choose_folder(&root, folder).await
                                            }
                                            Err(e) => Err(e),
                                        };
                                        chosen.and_then(|chosen| {
                                            s.set_take_folders(chosen.all().to_vec())
                                                .map_err(|e| e.to_string())?;
                                            folders = chosen;
                                            folder_state = folders.to_json(None);
                                            transfer_directory = folders.transfers();
                                            // Look at the new disk at once.
                                            disk = DiskWatch::default();
                                            Ok(())
                                        })
                                    }
                                }
                                "rename_take" => {
                                    if capture_active || s.status().transport != "stopped" {
                                        Err("stop recording, playback and monitoring before renaming a take".into())
                                    } else {
                                        match (args["take_id"].as_str(), args["name"].as_str()) {
                                            (Some(id), Some(name)) => {
                                                s.rename_take(id, name).map_err(|e| e.to_string())
                                            }
                                            _ => Err("take_id and name required".into()),
                                        }
                                    }
                                }
                                "set_take_gain" => {
                                    if capture_active || s.status().transport != "stopped" {
                                        Err("stop recording, playback and monitoring before changing audio gain".into())
                                    } else {
                                        match (args["take_id"].as_str(), args["gain_db"].as_f64()) {
                                            (Some(id), Some(db)) => s.set_take_gain(id, db).map_err(|e| e.to_string()),
                                            _ => Err("take_id and gain_db required".into()),
                                        }
                                    }
                                }
                                "recover_take"
                                    if capture_active || s.status().transport != "stopped" =>
                                {
                                    Err("stop recording and playback before recovering a take"
                                        .into())
                                }
                                "recover_take" => {
                                    if args["confirm"] != true {
                                        Err("take recovery requires explicit confirmation".into())
                                    } else {
                                        args["take_id"]
                                            .as_str()
                                            .ok_or_else(|| "take_id required".to_string())
                                            .and_then(|take| {
                                                s.recover_take(take)
                                                    .map(|_| ())
                                                    .map_err(|e| e.to_string())
                                            })
                                    }
                                }
                                "import_take" | "export_take"
                                    if root.join("manual-routing-pending").exists()
                                        || cached_backend.as_ref().is_some_and(|(state, _)| {
                                            state.input_mode != "live"
                                        })
                                        || client.is_some()
                                        || pending.is_some()
                                        || s.status().transport != "stopped" =>
                                {
                                    Err("stop transport before transferring takes".to_string())
                                }
                                "import_take" | "export_take" => {
                                    match take_transfer(&folders, plugins.as_ref(), action, args) {
                                        Err(e) => Err(e),
                                        Ok(run) => {
                                            let progress = std::sync::Arc::<
                                                openfader_audio::transfer::Progress,
                                            >::default();
                                            let reported = progress.clone();
                                            transfer = Some(Transfer {
                                                id: id.to_owned(),
                                                cmd: cmd.clone(),
                                                owner: permit,
                                                replies: vec![reply],
                                                task: tokio::task::spawn_blocking(move || {
                                                    openfader_audio::transfer::with_progress(
                                                        &reported, run,
                                                    )
                                                }),
                                                progress,
                                            });
                                            continue;
                                        }
                                    }
                                }
                                "load_take" => args["take_id"]
                                    .as_str()
                                    .ok_or_else(|| "take_id required".to_string())
                                    .and_then(|id| {
                                        s.load_take(id).map(|_| ()).map_err(|e| e.to_string())
                                    }),
                                "pause" if backend.is_some() => {
                                    backend.as_mut().unwrap().command("pause", args).await
                                }
                                "pause" => s.pause().map_err(|e| e.to_string()),
                                "seek" | "set_loop" if backend.is_some() => {
                                    backend
                                        .as_mut()
                                        .unwrap()
                                        .command(cmd["action"].as_str().unwrap(), args)
                                        .await
                                }
                                "seek" => args["position_frames"]
                                    .as_u64()
                                    .ok_or_else(|| "position_frames required".to_string())
                                    .and_then(|frame| s.seek(frame).map_err(|e| e.to_string())),
                                "set_loop" => {
                                    match (
                                        args["start_frame"].as_u64(),
                                        args["end_frame"].as_u64(),
                                        args["enabled"].as_bool(),
                                    ) {
                                        (Some(start), Some(end), Some(enabled)) => s
                                            .set_loop(start, end, enabled)
                                            .map_err(|e| e.to_string()),
                                        _ => Err("start_frame, end_frame and enabled required"
                                            .to_string()),
                                    }
                                }
                                "rebind_recovery" | "return_live" => {
                                    if let Some(backend) = &mut backend {
                                        backend.command(cmd["action"].as_str().unwrap(), args).await
                                    } else if let Some(engine) = &engine {
                                        match engine.selector_session().await {
                                            Ok(session) => {
                                                let provider = match soundcheck.recovery_keys() {
                                                    Ok(Some(keys)) => Ok(crate::engine_adapter::EngineAdapter::with_snapshot_keys(session, keys)),
                                                    Ok(None) => crate::engine_adapter::EngineAdapter::new(session).await,
                                                    Err(e) => Err(e),
                                                };
                                                match provider {
                                                    Ok(mut provider) => {
                                                        let result = if cmd["action"]
                                                            == "rebind_recovery"
                                                        {
                                                            soundcheck
                                                                .rebind_for_recovery(&mut provider)
                                                                .await
                                                        } else {
                                                            soundcheck
                                                                .return_live(&mut provider)
                                                                .await
                                                        };
                                                        result.map_err(|e| e.to_string())
                                                    }
                                                    Err(e) => Err(e.to_string()),
                                                }
                                            }
                                            Err(e) => Err(e.to_string()),
                                        }
                                    } else {
                                        Err("engine unavailable".into())
                                    }
                                }
                                "enter_soundcheck"
                                    if pending.is_some()
                                        || client.is_some()
                                        || s.status().transport == "recording" =>
                                {
                                    Err("capture active".into())
                                }
                                "enter_soundcheck" | "play" => {
                                    if let Some(backend) = &mut backend {
                                        backend.configure(helper.clone(), selected.clone());
                                        backend.command(cmd["action"].as_str().unwrap(), args).await
                                    } else {
                                        Err("physical routing is not verified".to_string())
                                    }
                                }
                                "accept_current_routing" => Err("Stop recording and input monitoring before accepting routing recovery.".into()),
                                _ => Err("unknown action".to_string()),
                            };
                            if result.is_ok() && action == "stop" {
                                close_idle!();
                            }
                            if result.is_ok() && matches!(action, "recover_take" | "delete_take") {
                                capture_status = None;
                                capture_error = None;
                            }
                            if result.is_ok() && action == "delete_take" {
                                if let Some(id) = args["take_id"].as_str() {
                                    track_mix.remove(id);
                                    if let Some(plugins) = &plugins {
                                        plugins.forget_take(id);
                                    }
                                }
                            }
                            let response = match result {
                                Ok(()) => json!({"ok":true,"request_id":id,"error":null}),
                                Err(e) => json!({"ok":false,"request_id":id,"error":e}),
                            };
                            // Retain for the process lifetime: eviction could repeat a side effect.
                            requests.insert(
                                id.to_owned(),
                                (cmd.clone(), response.clone(), permit.clone()),
                            );
                            response
                        }
                    }
                    _ => json!({"error":"unknown request"}),
                },
            }
        };
        let _ = reply.send(result);
    }
}
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
async fn worker(
    _root: PathBuf,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Message>,
    _engine: std::sync::Arc<openfader_engine::Engine>,
    _backend: Option<Box<dyn soundcheck_backend::SoundcheckBackend>>,
) {
    let _ = HashMap::<String, String>::new();
    while let Some((_, reply, _)) = rx.recv().await {
        let _ = reply.send(json!({"error":"recorder unsupported on this platform"}));
    }
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod tests {
    use super::*;

    #[test]
    fn capture_accepts_shared_asio_driver_only_with_the_exact_layout() {
        let descriptor = openfader_engine::drivers::RecorderDescriptor {
            interface_names: vec!["DL32S".into()],
            capture_asio_driver: Some("Mackie ASIO Driver"),
            capture_channels: 32,
            output_channels: 32,
            capture_sources: vec![],
            channel_names: vec![],
            capture_strip_ids: vec![],
            capture_gains: vec![],
            input_channel_names: Default::default(),
        };
        let mut device = openfader_audio::DeviceInfo {
            id: "Asio:Mackie ASIO Driver".into(),
            name: "Mackie ASIO Driver".into(),
            input_channels: 32,
            output_channels: 32,
            sample_rate: 48000,
        };
        assert!(recorder_capture_matches(&descriptor, &device));
        assert!(!recorder_device_matches(&descriptor, &device));

        device.output_channels = 2;
        assert!(!recorder_capture_matches(&descriptor, &device));
        device.output_channels = 32;
        device.input_channels = 16;
        assert!(!recorder_capture_matches(&descriptor, &device));

        device.input_channels = 32;
        device.id = "Wasapi:Mackie ASIO Driver".into();
        assert!(!recorder_capture_matches(&descriptor, &device));
        device.id = "Asio:ASIO4ALL".into();
        device.name = "ASIO4ALL".into();
        assert!(!recorder_capture_matches(&descriptor, &device));

        device.name = "Mackie DL32S".into();
        device.id = "CoreAudio:Fixture".into();
        device.output_channels = 0;
        assert!(recorder_capture_matches(&descriptor, &device));
        assert!(!recorder_device_matches(&descriptor, &device));
    }

    #[cfg(unix)]
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    #[cfg(unix)]
    async fn fixture(script: &str) -> (Recorder, PathBuf) {
        fixture_with_backend(script, None).await
    }
    #[cfg(unix)]
    async fn fixture_with_backend(
        script: &str,
        backend: Option<Box<dyn soundcheck_backend::SoundcheckBackend>>,
    ) -> (Recorder, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "openfader-worker-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let helper = root.join("helper");
        // A script this process has open for writing cannot run, and a child
        // started by another test inherits the open file. Let `cp` write it.
        let draft = root.join("draft");
        std::fs::write(&draft, format!("#!/bin/sh\n{script}\n")).unwrap();
        let copied = std::process::Command::new("cp")
            .args([&draft, &helper])
            .status();
        assert!(copied.unwrap().success());
        std::fs::remove_file(&draft).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let device = openfader_audio::DeviceInfo {
            id: "fixture".into(),
            name: "fixture".into(),
            input_channels: 18,
            output_channels: 18,
            sample_rate: 48000,
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(worker_with_config(
            root.clone(),
            rx,
            Some((helper, device)),
            None,
            backend,
            Some(tx.downgrade()),
            None,
        ));
        (Recorder { tx, routes: None }, root)
    }
    #[cfg(unix)]
    fn command(id: &str, action: &str) -> Value {
        json!({"op":"command","command":{"request_id":id,"action":action,"args":{"take_id":"test"}}})
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn recording_does_not_require_a_soundcheck_profile() {
        struct Unsupported;
        impl soundcheck_backend::SoundcheckBackend for Unsupported {
            fn state(&self) -> soundcheck_backend::SoundcheckState {
                soundcheck_backend::SoundcheckState {
                    input_mode: "live".into(),
                    transport: "stopped".into(),
                }
            }
            fn unavailable_reason(&self) -> Option<String> {
                Some("driver signal path is unverified".into())
            }
            fn command<'a>(
                &'a mut self,
                _: &'a str,
                _: &'a Value,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
            {
                Box::pin(async { Err("driver signal path is unverified".into()) })
            }
        }
        let (recorder, root) = fixture_with_backend(
            r#"read line
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"recording"}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
            Some(Box::new(Unsupported)),
        )
        .await;
        let state = recorder.request(json!({"op":"state"})).await;
        assert_eq!(state["capabilities"]["recording"], true);
        assert_eq!(state["capabilities"]["soundcheck"], false);
        assert_eq!(
            state["soundcheck_reason"],
            "driver signal path is unverified"
        );
        assert_eq!(
            recorder.request(command("record", "start_recording")).await["ok"],
            true
        );
        assert_eq!(recorder.request(command("stop", "stop")).await["ok"], true);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn session_end_window_handles_cancel_and_confirm_without_audio_device() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION};
        let root = std::env::temp_dir().join(format!(
            "openfader-session-test-{}",
            getrandom::u64().unwrap()
        ));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(worker_with_config(
            root.clone(),
            rx,
            None,
            None,
            None,
            Some(tx.downgrade()),
            None,
        ));
        let recorder = Recorder { tx, routes: None };
        let shutdown = std::sync::Arc::new(tokio::sync::Notify::new());
        let window =
            crate::session_shutdown::SessionWindow::start(recorder.clone(), shutdown.clone())
                .unwrap();
        let window = tokio::task::spawn_blocking(move || {
            assert_eq!(window.test_message(WM_QUERYENDSESSION, 0), 1);
            window.test_message(WM_ENDSESSION, 0);
            window
        })
        .await
        .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), shutdown.notified())
                .await
                .is_err()
        );
        assert_ne!(
            recorder.request(json!({"op":"state"})).await["error"],
            "host shutting down"
        );
        tokio::task::spawn_blocking(move || {
            assert_eq!(window.test_message(WM_QUERYENDSESSION, 0), 1);
            window.test_message(WM_ENDSESSION, 1);
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(2), shutdown.notified())
            .await
            .unwrap();
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["error"],
            "host shutting down"
        );
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn session_end_finalizes_take_before_closing_helper() {
        let (recorder, root) = fixture(
            r#"read line
printf '{"state":"READY","generation":1}\n'
rec=stopped
while read line; do
 case "$line" in
 *commit*) rec=recording; printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"%s"}}\n' "$rec";;
 *stop_recording*) echo finalized >> "$(dirname "$0")/events"; rec=stopped; printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"}}\n';;
 *stop*) echo closed >> "$(dirname "$0")/events"; printf '{"state":"STOPPED","generation":1,"status":{"transport":"stopped"}}\n'; exit 0;;
 esac
done"#,
        ).await;
        assert_eq!(
            recorder.request(command("record", "start_recording")).await["ok"],
            true
        );
        // Ordinary Quit still protects a running take; an OS session end saves it.
        assert_eq!(
            recorder.request(json!({"op":"shutdown"})).await["ok"],
            false
        );
        crate::session_shutdown::finalize(&recorder).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("events")).unwrap(),
            "finalized\nclosed\n"
        );
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn session_end_does_not_report_success_after_failed_finalization() {
        let (recorder, root) = fixture(
            r#"read line
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"recording"}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"stop_error":"disk sync failed"}\n';;
 *stop*) echo closed >> "$(dirname "$0")/events"; printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
        ).await;
        assert_eq!(
            recorder.request(command("record", "start_recording")).await["ok"],
            true
        );
        assert!(crate::session_shutdown::finalize(&recorder)
            .await
            .unwrap_err()
            .contains("disk sync failed"));
        assert!(!root.join("events").exists());
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn monitor_session_reuses_the_stream_and_survives_stop_recording() {
        let (recorder, root) = fixture(
            r#"read line
echo prepare >> "$(dirname "$0")/ops"
printf '{"state":"READY","generation":1}\n'
rec=stopped
while read line; do
 case "$line" in
 *configure_monitor*) printf '{"state":"MONITOR","generation":1,"error":null,"monitor":{"active":false}}\n';;
 *start_monitor*) printf '{"state":"MONITOR","generation":1,"error":null,"monitor":{"active":true}}\n';;
 *stop_monitor*) printf '{"state":"MONITOR","generation":1,"error":null,"monitor":{"active":false}}\n';;
 *commit*) rec=recording; printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"},"monitor":{"active":true}}\n';;
 *stop_recording*) rec=stopped; printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"%s"},"monitor":{"active":true}}\n' "$rec";;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
        )
        .await;
        let config = json!({
            "schema": 1,
            "output_device_id": "cable",
            "auto_start": false,
            "channels": (0..18).map(|_| json!({"enabled": false, "gain_db": 0.0, "pan": 0.0})).collect::<Vec<_>>(),
            "master_gain_db": 0.0,
            "muted": false,
        });
        let configure = recorder
            .request(json!({"op":"command","command":{"request_id":"configure","action":"configure_monitor","args":{"config":config}}}))
            .await;
        assert_eq!(configure["ok"], true, "{configure}");
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("monitor-config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["input_device"]["id"], "fixture");
        assert_eq!(saved["input_device"]["input_channels"], 18);
        assert_eq!(saved["input_device"]["sample_rate"], 48000);
        assert_eq!(saved["config"]["channels"].as_array().unwrap().len(), 18);
        assert_eq!(
            recorder.request(command("monitor", "start_monitor")).await["ok"],
            true
        );
        let state = recorder.request(json!({"op":"state"})).await;
        assert_eq!(state["monitor"]["active"], true);
        assert_eq!(state["monitor"]["config"]["output_device_id"], "cable");
        // A monitor-only helper owns the single ASIO stream; recording attaches
        // to it instead of reporting capture active.
        assert_eq!(
            recorder.request(command("record", "start_recording")).await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["transport"],
            "recording"
        );
        // Quit must not silently kill an unconfirmed recording.
        assert_eq!(
            recorder.request(json!({"op":"shutdown"})).await["ok"],
            false
        );
        assert_eq!(recorder.request(command("stop", "stop")).await["ok"], true);
        let state = recorder.request(json!({"op":"state"})).await;
        assert_eq!(state["transport"], "stopped");
        assert_eq!(state["monitor"]["active"], true);
        let ops = std::fs::read_to_string(root.join("ops")).unwrap();
        assert_eq!(
            ops.lines().count(),
            1,
            "monitor session must not reopen ASIO"
        );
        assert_eq!(
            recorder
                .request(command("stop-monitor", "stop_monitor"))
                .await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["monitor"]["active"],
            false
        );
        // With monitoring confirmed stopped and no take, quit may close it.
        assert_eq!(recorder.request(json!({"op":"shutdown"})).await["ok"], true);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn unattended_monitor_restore_starts_without_ui_polling() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "openfader-monitor-auto-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let helper = root.join("helper");
        std::fs::write(
            &helper,
            r#"#!/bin/sh
read line
echo prepare >> "$(dirname "$0")/ops"
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *start_monitor*) printf '{"state":"MONITOR","generation":1,"error":null,"monitor":{"active":true}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let device = openfader_audio::DeviceInfo {
            id: "fixture".into(),
            name: "Fixture interface".into(),
            input_channels: 18,
            output_channels: 18,
            sample_rate: 48000,
        };
        std::fs::write(
            root.join("audio-device.json"),
            json!({"device": device, "channel_names": []}).to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("monitor-config.json"),
            json!({
                "schema": 1,
                "input_device": device,
                "config": {
                    "schema": 1,
                    "output_device_id": "cable",
                    "auto_start": true,
                    "channels": (0..18).map(|_| json!({"enabled": false, "gain_db": 0.0, "pan": 0.0})).collect::<Vec<_>>(),
                    "master_gain_db": 0.0,
                    "muted": false,
                }
            })
            .to_string(),
        )
        .unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(worker_with_config(
            root.clone(),
            rx,
            Some((helper, device)),
            None,
            None,
            Some(tx.downgrade()),
            None,
        ));
        let recorder = Recorder { tx, routes: None };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = recorder.request(json!({"op":"state"})).await;
            if state["monitor"]["active"] == true {
                break;
            }
            assert!(Instant::now() < deadline, "monitor did not auto-start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let ops = std::fs::read_to_string(root.join("ops")).unwrap();
        assert_eq!(ops.lines().count(), 1);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn probe_requires_ack_and_idle_and_returns_stages() {
        let (recorder, root) = fixture("echo '{\"stage\":\"stream_dropped\"}'").await;
        let probe = |id, ack| json!({"op":"command","command":{"request_id":id,"action":"probe_output","args":{"diagnostic_ack":ack}}});
        let denied = recorder.request(probe("no-ack", false)).await;
        assert_eq!(denied["ok"], false);
        std::fs::write(root.join("routing-journal.json"), "{}").unwrap();
        let busy = recorder.request(probe("journal", true)).await;
        assert_eq!(busy["ok"], false);
        std::fs::remove_file(root.join("routing-journal.json")).unwrap();
        let result = recorder.request(probe("allowed", true)).await;
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["probe"]["stages"][0]["stage"], "stream_dropped");
        assert_eq!(result["probe"]["result"]["Ok"]["stage"], "stream_dropped");
        assert!(result["probe"]["pid"].is_u64());
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn pending_duplicate_and_stop_cancel_preparation() {
        let (recorder, root) =
            fixture("echo $$ >> \"$(dirname \"$0\")/pids\"; read line; exec sleep 30").await;
        // The helper's own directory is the test root; wait for it to start.
        let start = tokio::spawn({
            let r = recorder.clone();
            async move { r.request(command("start", "start_recording")).await }
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !root.join("pids").exists() {
            assert!(Instant::now() < deadline, "helper did not start");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let busy = recorder.request(command("busy", "enter_soundcheck")).await;
        assert_eq!(busy["error"], "capture active");
        let duplicate = tokio::spawn({
            let r = recorder.clone();
            async move { r.request(command("start", "start_recording")).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stopped = tokio::time::timeout(
            Duration::from_secs(2),
            recorder.request(command("stop", "stop")),
        )
        .await
        .unwrap();
        assert_eq!(stopped["ok"], true);
        let first = start.await.unwrap();
        assert_eq!(first["error"], "capture cancelled");
        assert_eq!(duplicate.await.unwrap(), first);
        assert_eq!(
            recorder.request(command("start", "start_recording")).await,
            first
        );
        let pids = std::fs::read_to_string(root.join("pids")).unwrap();
        assert_eq!(pids.lines().count(), 1);
        let pid = pids.trim();
        let deadline = Instant::now() + Duration::from_secs(2);
        while std::process::Command::new("kill")
            .args(["-0", pid])
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(Instant::now() < deadline, "helper was not reaped");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(std::fs::read_dir(&root)
            .unwrap()
            .all(|e| matches!(e.unwrap().file_name().to_str(), Some("helper" | "pids"))));
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn worker_ready_status_stop_and_crash_recovery() {
        let (recorder, root) = fixture(
            r#"read line
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"recording"}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
        )
        .await;
        assert_eq!(
            recorder.request(command("start", "start_recording")).await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["transport"],
            "recording"
        );
        assert_eq!(recorder.request(command("stop", "stop")).await["ok"], true);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
        let (recorder, root) = fixture("exit 1").await;
        let failed = recorder.request(command("start", "start_recording")).await;
        assert_eq!(failed["ok"], false);
        assert!(recorder.request(json!({"op":"state"})).await["capture_error"].is_string());
        assert!(failed["error"].as_str().unwrap().contains("capture failed"));
        assert_eq!(recorder.request(command("stop", "stop")).await["ok"], true);
        assert!(recorder.request(json!({"op":"state"})).await["available"]
            .as_bool()
            .unwrap());
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn state_reports_playback_telemetry() {
        struct TelemetryBackend {
            count: u64,
        }
        impl soundcheck_backend::SoundcheckBackend for TelemetryBackend {
            fn state(&self) -> soundcheck_backend::SoundcheckState {
                soundcheck_backend::SoundcheckState {
                    input_mode: "soundcheck".into(),
                    transport: "playing".into(),
                }
            }
            fn telemetry(
                &mut self,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Value>> + Send + '_>>
            {
                Box::pin(async move {
                    self.count += 1;
                    let transport = match self.count {
                        1 | 2 => "playing",
                        3 => "paused",
                        _ => "stopped",
                    };
                    Some(
                        json!({"position_frames": self.count * 48000, "sample_rate": 48000, "transport": transport}),
                    )
                })
            }
            fn command<'a>(
                &'a mut self,
                _: &'a str,
                _: &'a Value,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
            {
                Box::pin(async { Ok(()) })
            }
        }
        let (recorder, root) =
            fixture_with_backend("exit 1", Some(Box::new(TelemetryBackend { count: 0 }))).await;
        for (frame, transport) in [
            (48000, "playing"),
            (96000, "playing"),
            (144000, "paused"),
            (192000, "stopped"),
        ] {
            let state = recorder.request(json!({"op":"state"})).await;
            assert_eq!(state["position_frames"], frame);
            assert_eq!(state["sample_rate"], 48000);
            assert_eq!(state["transport"], transport);
            assert_eq!(state["input_mode"], "soundcheck");
        }
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    const MONITOR_PLAYBACK_HELPER: &str = r#"read line
gen=$(printf '%s\n' "$line" | sed -n 's/.*"generation":\([0-9]*\).*/\1/p')
root=$(dirname "$0")
echo prepare >> "$root/ops"
printf '{"state":"READY","generation":%s}\n' "$gen"
rec=stopped
mon=false
while read line; do
 case "$line" in
 *configure_monitor*) printf '{"state":"MONITOR","generation":%s,"error":null,"monitor":{"active":%s}}\n' "$gen" "$mon";;
 *start_monitor*) mon=true; echo monitor-start >> "$root/ops"; printf '{"state":"MONITOR","generation":%s,"error":null,"monitor":{"active":true}}\n' "$gen";;
 *stop_monitor*)
 echo monitor-stop >> "$root/ops"
 while test -f "$root/delay-stop" && ! test -f "$root/release-stop"; do sleep 0.01; done
 if test -f "$root/reject-monitor"; then printf '{"state":"MONITOR","generation":%s,"error":"monitor stop rejected","monitor":{"active":true}}\n' "$gen"; else mon=false; printf '{"state":"MONITOR","generation":%s,"error":null,"monitor":{"active":false}}\n' "$gen"; fi;;
 *commit*) rec=recording; printf '{"state":"RECORDING","generation":%s,"status":{"transport":"recording"},"monitor":{"active":%s}}\n' "$gen" "$mon";;
 *stop_recording*) rec=stopped; printf '{"state":"RECORDING_STOPPED","generation":%s,"status":{"transport":"stopped"},"monitor":{"active":%s}}\n' "$gen" "$mon";;
 *status*) printf '{"state":"STATUS","generation":%s,"status":{"transport":"%s"},"monitor":{"active":%s}}\n' "$gen" "$rec" "$mon";;
 *stop*) echo helper-stop >> "$root/ops"; if test -f "$root/reject-stop"; then printf '{"state":"STOPPED","generation":%s,"status":{"transport":"stopped"},"stop_error":"driver release unconfirmed"}\n' "$gen"; else printf '{"state":"STOPPED","generation":%s,"status":{"transport":"stopped"}}\n' "$gen"; fi; exit 0;;
 esac
done"#;

    #[cfg(unix)]
    struct MonitorPlaybackBackend {
        root: std::sync::Arc<std::sync::Mutex<PathBuf>>,
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        handle: std::sync::Mutex<soundcheck_backend::CancellationHandle>,
        mode: String,
    }
    #[cfg(unix)]
    impl soundcheck_backend::SoundcheckBackend for MonitorPlaybackBackend {
        fn state(&self) -> soundcheck_backend::SoundcheckState {
            soundcheck_backend::SoundcheckState {
                input_mode: self.mode.clone(),
                transport: "stopped".into(),
            }
        }
        fn cancellation_handle(&self) -> soundcheck_backend::CancellationHandle {
            let mut handle = self.handle.lock().unwrap();
            if handle.output_terminated() {
                *handle = soundcheck_backend::CancellationHandle::default();
            }
            handle.clone()
        }
        fn command<'a>(
            &'a mut self,
            action: &'a str,
            _: &'a Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
        {
            Box::pin(async move {
                self.calls.lock().unwrap().push(action.to_owned());
                let handle = self.handle.get_mut().unwrap();
                if matches!(action, "enter_soundcheck" | "enter_manual_soundcheck") {
                    let root = self.root.lock().unwrap();
                    // The output backend may not open until input teardown is acknowledged.
                    let ops = std::fs::read_to_string(root.join("ops")).unwrap();
                    assert!(ops.ends_with("helper-stop\n"), "{ops}");
                    if root.join("reject-playback").exists() {
                        handle
                            .terminated
                            .store(true, std::sync::atomic::Ordering::Release);
                        return Err("playback endpoint unavailable".into());
                    }
                    handle
                        .terminated
                        .store(false, std::sync::atomic::Ordering::Release);
                    if action == "enter_manual_soundcheck" {
                        std::fs::write(root.join("manual-routing-pending"), "").unwrap();
                    }
                    self.mode = "soundcheck".into();
                } else {
                    if matches!(action, "return_live" | "return_manual_live") {
                        if action == "return_manual_live" {
                            std::fs::remove_file(
                                self.root.lock().unwrap().join("manual-routing-pending"),
                            )
                            .unwrap();
                        }
                        self.mode = "live".into();
                    }
                    handle
                        .terminated
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                Ok(())
            })
        }
    }
    #[cfg(unix)]
    async fn monitor_playback_fixture(
        auto_start: bool,
    ) -> (
        Recorder,
        PathBuf,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let root_slot = std::sync::Arc::new(std::sync::Mutex::new(PathBuf::new()));
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (recorder, root) = fixture_with_backend(
            MONITOR_PLAYBACK_HELPER,
            Some(Box::new(MonitorPlaybackBackend {
                root: root_slot.clone(),
                calls: calls.clone(),
                handle: std::sync::Mutex::new(soundcheck_backend::CancellationHandle::default()),
                mode: "live".into(),
            })),
        )
        .await;
        *root_slot.lock().unwrap() = root.clone();
        let config = json!({"schema":1,"output_device_id":"cable","auto_start":auto_start,
            "channels":(0..18).map(|_|json!({"enabled":false,"gain_db":0.0,"pan":0.0})).collect::<Vec<_>>(),
            "master_gain_db":0.0,"muted":false});
        let configured = recorder.request(json!({"op":"command","command":{"request_id":"config","action":"configure_monitor","args":{"config":config}}})).await;
        assert_eq!(configured["ok"], true, "{configured}");
        if auto_start {
            wait_for_monitor(&recorder).await;
        } else {
            let started = recorder.request(command("monitor", "start_monitor")).await;
            assert_eq!(started["ok"], true, "{started}");
        }
        (recorder, root, calls)
    }
    #[cfg(unix)]
    async fn wait_for_monitor(recorder: &Recorder) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if recorder.request(json!({"op":"state"})).await["monitor"]["active"] == true {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("monitor should resume after confirmed return to live");
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_preparation_with_monitoring_is_read_only() {
        let (recorder, root, calls) = monitor_playback_fixture(false).await;
        let prepared = recorder
            .request(command("prepare-playback", "prepare_soundcheck"))
            .await;
        assert_eq!(prepared["ok"], true, "{prepared}");
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["monitor"]["active"],
            true
        );
        assert_eq!(*calls.lock().unwrap(), vec!["prepare_soundcheck"]);
        assert!(!std::fs::read_to_string(root.join("ops"))
            .unwrap()
            .contains("monitor-stop"));
        recorder
            .request(command("end-monitor", "stop_monitor"))
            .await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_handoff_releases_input_and_restores_manual_monitor() {
        let (recorder, root, _) = monitor_playback_fixture(false).await;
        let playback = recorder
            .request(command("playback", "enter_soundcheck"))
            .await;
        assert_eq!(playback["ok"], true, "{playback}");
        let state = recorder.request(json!({"op":"state"})).await;
        assert_eq!(state["input_mode"], "soundcheck");
        assert_ne!(state["monitor"]["active"], true);
        assert_eq!(
            recorder.request(command("return", "return_live")).await["ok"],
            true
        );
        wait_for_monitor(&recorder).await;
        assert_eq!(
            std::fs::read_to_string(root.join("ops"))
                .unwrap()
                .matches("prepare")
                .count(),
            2
        );
        recorder
            .request(command("end-monitor", "stop_monitor"))
            .await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_handoff_never_stops_an_active_recording() {
        let (recorder, root, calls) = monitor_playback_fixture(false).await;
        assert_eq!(
            recorder.request(command("record", "start_recording")).await["ok"],
            true
        );
        for (id, action) in [
            ("prepare", "prepare_soundcheck"),
            ("play", "enter_soundcheck"),
        ] {
            let result = recorder.request(command(id, action)).await;
            assert_eq!(result["ok"], false);
            assert_eq!(result["error"], "Stop recording before starting playback.");
        }
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["transport"],
            "recording"
        );
        assert!(!std::fs::read_to_string(root.join("ops"))
            .unwrap()
            .contains("monitor-stop"));
        recorder
            .request(command("end-record", "stop_recording"))
            .await;
        recorder
            .request(command("end-monitor", "stop_monitor"))
            .await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_handoff_requires_monitor_and_helper_stop_acknowledgements() {
        for rejection in ["reject-monitor", "reject-stop"] {
            let (recorder, root, calls) = monitor_playback_fixture(false).await;
            std::fs::write(root.join(rejection), "").unwrap();
            let result = recorder.request(command("play", "enter_soundcheck")).await;
            assert_eq!(result["ok"], false, "{result}");
            assert!(calls.lock().unwrap().is_empty());
            assert_eq!(
                recorder.request(json!({"op":"state"})).await["input_mode"],
                "live"
            );
            drop(recorder);
            let _ = std::fs::remove_dir_all(root);
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_failure_restores_monitor_and_explicit_stop_prevents_resume() {
        let (recorder, root, _) = monitor_playback_fixture(false).await;
        std::fs::write(root.join("reject-playback"), "").unwrap();
        let failed = recorder
            .request(command("failed-playback", "enter_soundcheck"))
            .await;
        assert_eq!(failed["ok"], false);
        wait_for_monitor(&recorder).await;
        std::fs::remove_file(root.join("reject-playback")).unwrap();
        assert_eq!(
            recorder
                .request(command("playback", "enter_soundcheck"))
                .await["ok"],
            true
        );
        recorder
            .request(command("explicit-stop", "stop_monitor"))
            .await;
        recorder.request(command("return", "return_live")).await;
        let state = recorder.request(json!({"op":"state"})).await;
        assert_ne!(state["monitor"]["active"], true);
        assert_eq!(
            std::fs::read_to_string(root.join("ops"))
                .unwrap()
                .matches("prepare")
                .count(),
            2
        );
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn playback_handoff_is_responsive_and_cancellable_before_output_entry() {
        let (recorder, root, calls) = monitor_playback_fixture(false).await;
        std::fs::write(root.join("delay-stop"), "").unwrap();
        let play = tokio::spawn({
            let recorder = recorder.clone();
            async move { recorder.request(command("play", "enter_soundcheck")).await }
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while !std::fs::read_to_string(root.join("ops"))
                .unwrap()
                .contains("monitor-stop")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let state = tokio::time::timeout(
            Duration::from_secs(2),
            recorder.request(json!({"op":"state"})),
        )
        .await
        .unwrap();
        assert_eq!(state["soundcheck_pending"], true);
        recorder.request(command("cancel", "stop")).await;
        std::fs::write(root.join("release-stop"), "").unwrap();
        assert_eq!(play.await.unwrap()["ok"], false);
        assert!(calls.lock().unwrap().is_empty());
        wait_for_monitor(&recorder).await;
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "live"
        );
        recorder
            .request(command("end-monitor", "stop_monitor"))
            .await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn automatic_monitoring_resumes_only_after_playback_returns_live() {
        let (recorder, root, _) = monitor_playback_fixture(true).await;
        let result = recorder
            .request(command("playback", "enter_manual_soundcheck"))
            .await;
        assert_eq!(result["ok"], true, "{result}");
        for _ in 0..3 {
            let state = recorder.request(json!({"op":"state"})).await;
            assert_eq!(state["input_mode"], "soundcheck");
            assert_ne!(state["monitor"]["active"], true);
        }
        assert_eq!(
            std::fs::read_to_string(root.join("ops"))
                .unwrap()
                .matches("prepare")
                .count(),
            1
        );
        recorder
            .request(command("stop-output", "stop_manual_output"))
            .await;
        assert_ne!(
            recorder.request(json!({"op":"state"})).await["monitor"]["active"],
            true
        );
        assert!(root.join("manual-routing-pending").exists());
        recorder
            .request(command("return", "return_manual_live"))
            .await;
        wait_for_monitor(&recorder).await;
        recorder
            .request(command("stop-monitor", "stop_monitor"))
            .await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn host_without_playback_reports_unavailable_instead_of_unknown_action() {
        let (recorder, root) = fixture(MONITOR_PLAYBACK_HELPER).await;
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["capabilities"]["prepare_playback"],
            false
        );
        let result = recorder
            .request(command("prepare", "prepare_soundcheck"))
            .await;
        assert_eq!(
            result["error"],
            "Playback is unavailable on this recorder host."
        );
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    struct FakeBackend {
        calls: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        mode: String,
        transport: String,
    }
    impl soundcheck_backend::SoundcheckBackend for FakeBackend {
        fn state(&self) -> soundcheck_backend::SoundcheckState {
            soundcheck_backend::SoundcheckState {
                input_mode: self.mode.clone(),
                transport: self.transport.clone(),
            }
        }
        fn command<'a>(
            &'a mut self,
            action: &'a str,
            args: &'a Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
        {
            Box::pin(async move {
                self.calls
                    .lock()
                    .unwrap()
                    .push((action.to_owned(), args.clone()));
                match action {
                    "enter_soundcheck" => {
                        self.mode = "soundcheck".into();
                        self.transport = "playing".into();
                    }
                    "stop" => self.transport = "stopped".into(),
                    "return_live" => self.mode = "live".into(),
                    _ => {}
                }
                Ok(())
            })
        }
    }
    #[cfg(unix)]
    struct BlockingBackend {
        cancellation: soundcheck_backend::CancellationHandle,
        entered: std::sync::Arc<tokio::sync::Notify>,
        release: std::sync::Arc<tokio::sync::Notify>,
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        mode: String,
    }
    #[cfg(unix)]
    impl soundcheck_backend::SoundcheckBackend for BlockingBackend {
        fn cancellation_handle(&self) -> soundcheck_backend::CancellationHandle {
            if self.cancellation.output_terminated() {
                soundcheck_backend::CancellationHandle::default()
            } else {
                self.cancellation.clone()
            }
        }
        fn state(&self) -> soundcheck_backend::SoundcheckState {
            soundcheck_backend::SoundcheckState {
                input_mode: self.mode.clone(),
                transport: if self.mode == "soundcheck" {
                    "playing"
                } else {
                    "stopped"
                }
                .into(),
            }
        }
        fn command<'a>(
            &'a mut self,
            action: &'a str,
            _: &'a Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
        {
            Box::pin(async move {
                self.calls.lock().unwrap().push(action.to_owned());
                if matches!(action, "enter_soundcheck" | "prepare_soundcheck") {
                    self.entered.notify_one();
                    self.release.notified().await;
                    if action == "enter_soundcheck" {
                        self.mode = "soundcheck".into();
                    }
                } else if action == "return_live" {
                    self.mode = "live".into();
                }
                Ok(())
            })
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_read_only_preparation_keeps_recording_available() {
        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let (recorder, root) = fixture_with_backend(
            r#"read line
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"recording"}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
            Some(Box::new(BlockingBackend {
                cancellation: soundcheck_backend::CancellationHandle::default(),
                entered: entered.clone(),
                release: release.clone(),
                calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
                mode: "live".into(),
            })),
        )
        .await;
        let prepare = tokio::spawn({
            let recorder = recorder.clone();
            async move {
                recorder
                    .request(command("prepare", "prepare_soundcheck"))
                    .await
            }
        });
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .unwrap();
        assert_eq!(
            recorder.request(command("cancel", "stop")).await["ok"],
            true
        );
        release.notify_one();
        assert_eq!(prepare.await.unwrap()["ok"], false);
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "live"
        );
        assert_eq!(recorder.request(json!({"op":"command","command":{"request_id":"capture","action":"start_recording","args":{"take_id":"after-cancel"}}})).await["ok"], true);
        recorder.request(command("stop-recording", "stop")).await;
        recorder.request(json!({"op":"shutdown"})).await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn backend_transition_keeps_actor_responsive_and_queues_stop() {
        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let cancellation = soundcheck_backend::CancellationHandle::default();
        let (recorder, root) = fixture_with_backend(
            r#"read line
printf '{"state":"READY","generation":1}\n'
while read line; do
 case "$line" in
 *commit*) printf '{"state":"RECORDING","generation":1,"status":{"transport":"recording"}}\n';;
 *status*) printf '{"state":"STATUS","generation":1,"status":{"transport":"recording"}}\n';;
 *stop_recording*) printf '{"state":"RECORDING_STOPPED","generation":1,"status":{"transport":"stopped"},"monitor":{"active":true}}\n';;
 *stop*) printf '{"state":"STOPPED","generation":1,"status":{}}\n'; exit 0;;
 esac
done"#,
            Some(Box::new(BlockingBackend {
                cancellation: cancellation.clone(),
                entered: entered.clone(),
                release: release.clone(),
                calls: calls.clone(),
                mode: "live".into(),
            })),
        )
        .await;
        let first = tokio::spawn({
            let r = recorder.clone();
            async move { r.request(command("enter", "enter_soundcheck")).await }
        });
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .unwrap();
        let duplicate = tokio::spawn({
            let r = recorder.clone();
            async move { r.request(command("enter", "enter_soundcheck")).await }
        });
        let state = tokio::time::timeout(
            Duration::from_secs(2),
            recorder.request(json!({"op":"state"})),
        )
        .await
        .unwrap();
        assert_eq!(state["soundcheck_pending"], true);
        assert_eq!(
            recorder
                .request(command("capture", "start_recording"))
                .await["ok"],
            false
        );
        let stop = tokio::spawn({
            let r = recorder.clone();
            async move { r.request(command("stop", "stop")).await }
        });
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), stop)
                .await
                .unwrap()
                .unwrap()["ok"],
            false
        );
        assert!(cancellation.cancellation_requested());
        release.notify_one();
        let first_result = first.await.unwrap();
        assert_eq!(first_result, duplicate.await.unwrap());
        assert_eq!(first_result["ok"], false);
        assert_eq!(*calls.lock().unwrap(), vec!["enter_soundcheck"]);
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "recovery_required"
        );
        assert_eq!(
            recorder.request(command("again", "enter_soundcheck")).await["ok"],
            false
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["transport"],
            "unknown"
        );
        assert_eq!(
            recorder
                .request(command("blocked-rebind", "rebind_recovery"))
                .await["ok"],
            false
        );
        assert_eq!(
            recorder
                .request(command("blocked-capture", "start_recording"))
                .await["ok"],
            false
        );
        cancellation
            .terminated
            .store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            recorder.request(command("rebind", "rebind_recovery")).await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "recovery_required"
        );
        assert_eq!(
            recorder.request(command("live", "return_live")).await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "live"
        );
        assert!(!root.join("routing-journal.json").exists());
        assert_eq!(
            recorder
                .request(command("record-after-recovery", "start_recording"))
                .await["ok"],
            true
        );
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["transport"],
            "recording"
        );
        assert_eq!(
            recorder.request(command("stop-recording", "stop")).await["ok"],
            true
        );
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn injected_backend_receives_recorder_commands() {
        let root = std::env::temp_dir().join(format!("openfader-backend-{}", std::process::id()));
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let backend = FakeBackend {
            calls: calls.clone(),
            mode: "live".into(),
            transport: "stopped".into(),
        };
        let engine = openfader_engine::Engine::new(openfader_engine::EngineConfig::default());
        let recorder =
            Recorder::start_with_backend(root.clone(), engine, Some(Box::new(backend)), None);
        for (id, action, args) in [
            ("1", "enter_soundcheck", json!({"take_id":"take"})),
            ("2", "pause", json!({})),
            ("3", "seek", json!({"position_frames":42})),
            (
                "4",
                "set_loop",
                json!({"start_frame":1,"end_frame":9,"enabled":true}),
            ),
            ("5", "stop", json!({})),
        ] {
            assert_eq!(recorder.request(json!({"op":"command","command":{"request_id":id,"action":action,"args":args}})).await["ok"], true);
        }
        let state = recorder.request(json!({"op":"state"})).await;
        assert_eq!(state["input_mode"], "soundcheck");
        assert_eq!(state["transport"], "stopped");
        assert_eq!(recorder.request(json!({"op":"command","command":{"request_id":"6","action":"return_live","args":{}}})).await["ok"], true);
        assert_eq!(
            recorder.request(json!({"op":"state"})).await["input_mode"],
            "live"
        );
        let log = calls.lock().unwrap();
        assert_eq!(
            log.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            [
                "enter_soundcheck",
                "pause",
                "seek",
                "set_loop",
                "stop",
                "return_live"
            ]
        );
        assert_eq!(log[2].1["position_frames"], 42);
        assert_eq!(
            log[3].1,
            json!({"start_frame":1,"end_frame":9,"enabled":true})
        );
        drop(log);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn serialized_commands_replay_and_reject_reused_ids() {
        let root = std::env::temp_dir().join(format!(
            "openfader-recorder-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(worker_with_config(
            root.clone(),
            rx,
            None,
            None,
            None,
            Some(tx.downgrade()),
            None,
        ));
        let recorder = Recorder { tx, routes: None };
        let cmd =
            json!({"op":"command","command":{"request_id":"test-1","action":"stop","args":{}}});
        let first = recorder.request(cmd.clone()).await;
        assert_eq!(first["ok"], true);
        assert_eq!(recorder.request(cmd).await, first);
        let duplicate = recorder.request(json!({"op":"command","command":{"request_id":"test-1","action":"enter_soundcheck","args":{}}})).await;
        assert_eq!(duplicate["ok"], false);
        assert!(duplicate["error"].as_str().unwrap().contains("different"));
        let blocked = recorder.request(json!({"op":"command","command":{"request_id":"test-2","action":"enter_soundcheck","args":{}}})).await;
        assert_eq!(blocked["ok"], false);
        drop(recorder);
        let _ = std::fs::remove_dir_all(root);
    }
}
