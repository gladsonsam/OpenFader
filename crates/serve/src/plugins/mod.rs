//! The plugin rack: which plugins sit on which channel, the processes they
//! run in, and the app's way to all of it. One thread owns everything; it
//! never waits for a plugin, and reading the state never waits for it.
mod process;
mod rack;
mod store;

use crate::{
    disk_look, error_reply, part_reply, recorder::Recorder, recorder_authorized, sees_part,
    AppState, AxumState,
};
use axum::{
    http::{HeaderMap, StatusCode},
    Json,
};
use openfader_plugins::{
    link::LinkInfo,
    model::{Format, PluginInfo, PluginRef, SlotSpec, SlotStatus, MAX_BLOCK},
    protocol::{ChainStatus, Event, Notice, Op, Reply},
    scan::{self, Outcome, ScanCache},
};
use process::{Host, Said};
use rack::{Rack, Slot, StateId, Turn, MOST_CHANNELS};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};
use store::{Found, Linked, Preset, PresetKind, Scope, Store, Taken};
use tokio::sync::oneshot;

/// A plugin that crashes takes the others in its process with it.
const CHAINS_PER_PROCESS: usize = 1;
/// For recordings, and for live inputs unless the request says otherwise.
const TAKE_BLOCK: u32 = 512;
const LIVE: (u32, u32) = (48_000, 256);
/// A crashed chain comes back by itself this often in this time.
const COMES_BACK: (usize, Duration) = (3, Duration::from_secs(60));

const TICK: Duration = Duration::from_millis(50);
/// With nothing loaded there is nothing to look after.
const IDLE: Duration = Duration::from_secs(60);
/// Settings are saved when nothing was moved for the first time, and while
/// something is moved all the time after the second.
const SAVE_AFTER: (Duration, Duration) = (Duration::from_secs(3), Duration::from_secs(20));
/// For plugins that are missing, such as on a disk that is not there yet.
const LOOK_AGAIN: Duration = Duration::from_secs(2);
const WRITE_AFTER: Duration = Duration::from_millis(300);
/// The app asks for the state every few seconds while a window is open. When it
/// has not for this long it is gone, and nobody could close the windows.
const APP_GONE: Duration = Duration::from_secs(15);
const WRITE_AGAIN: Duration = Duration::from_secs(5);
/// The audio side needs this long at most to let go of a chain.
const LET_GO: Duration = Duration::from_millis(500);
/// How long a command waits for settings to be saved before it goes on.
const SAVE_LIMIT: Duration = Duration::from_secs(8);
const ANSWER_LIMIT: Duration = Duration::from_secs(25);
const PLAYBACK_LIMIT: Duration = Duration::from_secs(5);
const DISK_LIMIT: Duration = Duration::from_secs(3);
/// Together with the ends of the processes the whole time for a shutdown.
const LAST_SAVE: Duration = Duration::from_millis(1500);
const LAST_QUIT: Duration = Duration::from_millis(1000);

const NO_ANSWER: &str = "The plugin does not answer.";
const NOT_LOADED: &str = "This plugin is not loaded.";
const NOT_EXPORTED: &str = "The take was not exported. Its plugins could not be saved with it.";
const NOT_RESTORED: &str = "The settings of this plugin could not be loaded.";

type Answer = oneshot::Sender<Value>;
type Shown = Arc<Mutex<Arc<Value>>>;

enum Msg {
    Command(Value, Answer),
    /// A `scope` command; the answer comes when its chains are there.
    Prepare(Value, Answer),
    /// The take was deleted.
    Forget(String),
    /// The take came with a rack.
    Imported(String),
    /// Folders of the user, checked.
    Folders(Vec<PathBuf>, Answer),
    Stop(Option<Answer>),
    Host(u64, Said),
    Taken(Save, Result<Taken, String>),
    Scanning {
        done: usize,
        total: usize,
    },
    Scanned(ScanCache),
    /// These files of plugins in the rack are not there now.
    Gone(HashSet<String>),
}

/// The way to the service. The last one to go ends it.
#[derive(Clone)]
pub(crate) struct Plugins(Arc<Handle>);

struct Handle {
    root: PathBuf,
    tx: mpsc::Sender<Msg>,
    shown: Shown,
    /// The app has asked for something since the service last looked.
    seen: Arc<AtomicBool>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop(None));
    }
}

impl Plugins {
    pub(crate) fn start(root: PathBuf) -> Self {
        let (tx, inbox) = mpsc::channel();
        let shown: Shown = Arc::new(Mutex::new(Arc::new(nothing("Plugins are starting."))));
        let seen = Arc::new(AtomicBool::new(false));
        let handle = Handle {
            root: root.clone(),
            tx: tx.clone(),
            shown: shown.clone(),
            seen: seen.clone(),
        };
        std::thread::spawn(move || run(&root, tx, inbox, shown, seen));
        Self(Arc::new(handle))
    }

    fn state(&self) -> Value {
        Value::clone(&look(&self.0.shown))
    }

    async fn ask(&self, limit: Duration, msg: impl FnOnce(Answer) -> Msg) -> Option<Value> {
        let (answer, answered) = oneshot::channel();
        self.0.tx.send(msg(answer)).ok()?;
        tokio::time::timeout(limit, answered).await.ok()?.ok()
    }

    /// What the service has to know about a take goes with the request to open
    /// it: the disk of the take may not answer.
    async fn describe(&self, mut command: Value) -> Result<Value, String> {
        if command["action"] != "scope" {
            return Ok(command);
        }
        command["recorded"] = Value::Null;
        if let Scope::Take(id) = Scope::read(&command["scope"])? {
            let root = self.0.root.clone();
            let found = disk_look::aside(move || store::take(&root, &id));
            let found = tokio::time::timeout(DISK_LIMIT, found).await;
            let found = found.ok().and_then(Result::ok);
            let recorded = found.unwrap_or_else(|| Err(store::NO_TAKE.into()))?;
            command["recorded"] = json!(recorded);
        }
        Ok(command)
    }

    /// Load the take's plugins before it is played. Whatever goes wrong here,
    /// playback goes on.
    pub(crate) async fn load_take(&self, take: &str) {
        let load = async {
            let scope = Scope::Take(take.to_owned()).json();
            let command = json!({ "action": "scope", "scope": scope });
            if let Ok(command) = self.describe(command).await {
                let msg = |answer| Msg::Prepare(command, answer);
                self.ask(PLAYBACK_LIMIT, msg).await;
            }
        };
        let _ = tokio::time::timeout(PLAYBACK_LIMIT, load).await;
    }

    /// Load the live plugins, for the rate and block of the interface.
    pub(crate) async fn prepare_live(&self, recorder: &Recorder) {
        let prepare = async {
            let state = recorder.request(json!({"op":"state"})).await;
            if state["input_mode"] != "live" || state["selected_device_id"].is_null() {
                return;
            }
            let mut command = json!({ "action": "scope", "scope": "live" });
            if let Some(rate) = state["sample_rate"].as_u64() {
                command["sample_rate"] = json!(rate);
            }
            // 0 until the outputs run.
            let block = state["inserts"]["block"]
                .as_u64()
                .filter(|block| *block > 0);
            if let Some(block) = block {
                command["block"] = json!(block.min(MAX_BLOCK as u64));
            }
            let msg = |answer| Msg::Prepare(command, answer);
            self.ask(PLAYBACK_LIMIT, msg).await;
        };
        let _ = tokio::time::timeout(PLAYBACK_LIMIT, prepare).await;
    }

    /// The take was deleted.
    pub(crate) fn forget_take(&self, take: &str) {
        let _ = self.0.tx.send(Msg::Forget(take.to_owned()));
    }

    // For the thread that copies a take.

    /// Save the settings of a take's plugins. Returns the plugins that could
    /// not be saved; for them the last saved settings count.
    pub(crate) fn save_take(&self, take: &str) -> Result<Vec<String>, String> {
        let command = json!({ "action": "save", "scope": Scope::Take(take.to_owned()).json() });
        let (answer, mut answered) = oneshot::channel();
        let until = Instant::now() + ANSWER_LIMIT;
        let sent = self.0.tx.send(Msg::Command(command, answer)).is_ok();
        let reply = loop {
            match answered.try_recv() {
                Ok(reply) => break reply,
                Err(oneshot::error::TryRecvError::Empty) if sent && Instant::now() < until => {
                    std::thread::sleep(TICK);
                }
                Err(_) => break Value::Null,
            }
        };
        // Where no plugins run, all is in the files.
        if reply["ok"] != true && look(&self.0.shown)["available"] == true {
            return Err(NOT_EXPORTED.into());
        }
        Ok(serde_json::from_value(reply["unsaved"].clone()).unwrap_or_default())
    }

    /// The plugins of a take go into its exported folder. Without them there
    /// is no export.
    pub(crate) fn pack(&self, take: &str, to: &Path) -> Result<(), String> {
        store::pack(&self.0.root, take, to).map_err(|error| {
            eprintln!("openfader-serve: {error}");
            let _ = std::fs::remove_dir_all(to);
            NOT_EXPORTED.into()
        })
    }

    /// And back, into the rack of the imported take. The take stays without
    /// them too.
    pub(crate) fn unpack(&self, take: &str, from: &Path) -> Result<(), String> {
        let unpacked = store::unpack(&self.0.root, take, from);
        let _ = self.0.tx.send(Msg::Imported(take.to_owned()));
        unpacked.map_err(|error| {
            eprintln!("openfader-serve: {error}");
            "The take was imported without its plugins.".into()
        })
    }

    /// Say of each take in the recorder's list whether its sound is not all.
    pub(crate) async fn mark_takes(&self, list: &mut Value) {
        let Some(takes) = list.get_mut("takes").and_then(Value::as_array_mut) else {
            return;
        };
        let id = |take: &Value| take["id"].as_str().unwrap_or_default().to_owned();
        let ids: Vec<String> = takes.iter().map(id).collect();
        let root = self.0.root.clone();
        // Without an answer of the disk they are listed as sound only.
        let look = disk_look::aside(move || store::more_than_sound(&root, &ids));
        let more = tokio::time::timeout(DISK_LIMIT, look).await;
        let more = more.ok().and_then(Result::ok).unwrap_or_default();
        for (take, more) in takes.iter_mut().zip(more) {
            let gain = take["manifest"]["audio_gain_db"].as_f64();
            take["more"] = json!(more || gain.is_some_and(|db| db != 0.0));
        }
    }

    /// Save everything and end the processes.
    pub(crate) async fn shut_down(&self) {
        let msg = |answer| Msg::Stop(Some(answer));
        self.ask(Duration::from_secs(3), msg).await;
    }
}

fn look(shown: &Shown) -> Arc<Value> {
    let shown = shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    shown.clone()
}

/// The state of a computer without plugins.
fn nothing(reason: &str) -> Value {
    json!({
        "available": false, "reason": reason, "problem": null, "revision": 0, "scope": "live",
        "scan": {"running": false, "done": 0, "total": 0, "found": 0, "failed": []},
        "chains": [], "total": {"latency_ms": 0.0, "load": 0.0}, "undo": null, "redo": null,
    })
}

// HTTP

/// A plugin is a program, and its files name the user.
const ONLY_HERE: &str = "Plugins are only available on the recorder computer.";

pub(crate) async fn state(
    AxumState(app): AxumState<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if sees_part(&app, &headers) {
        return part_reply();
    }
    if app.remote_audience {
        return (StatusCode::OK, Json(nothing(ONLY_HERE)));
    }
    match &app.plugins {
        Some(plugins) => {
            plugins.0.seen.store(true, Relaxed);
            (StatusCode::OK, Json(plugins.state()))
        }
        None => error_reply(StatusCode::SERVICE_UNAVAILABLE, "recorder unavailable"),
    }
}

pub(crate) async fn command(
    AxumState(app): AxumState<AppState>,
    headers: HeaderMap,
    Json(command): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if !recorder_authorized(&app, &headers) {
        return error_reply(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if sees_part(&app, &headers) {
        return part_reply();
    }
    if app.remote_audience {
        let reply = json!({ "ok": false, "error": ONLY_HERE });
        return (StatusCode::FORBIDDEN, Json(reply));
    }
    let Some(plugins) = app.plugins.clone() else {
        return error_reply(StatusCode::SERVICE_UNAVAILABLE, "recorder unavailable");
    };
    plugins.0.seen.store(true, Relaxed);
    let refuse = |error: String| {
        let reply = json!({ "ok": false, "error": error, "state": plugins.state() });
        (StatusCode::OK, Json(reply))
    };
    if command["action"] == "set_folders" {
        let root = plugins.0.root.clone();
        let checked = disk_look::aside(move || store::check_folders(&root, &command["folders"]));
        let folders = match tokio::time::timeout(DISK_LIMIT, checked).await {
            Ok(Ok(Ok(folders))) => folders,
            Ok(Ok(Err(error))) => return refuse(error),
            _ => return refuse("This disk does not answer. Choose another folder.".into()),
        };
        let answer = plugins.ask(ANSWER_LIMIT, |answer| Msg::Folders(folders, answer));
        return match answer.await {
            Some(answer) => (StatusCode::OK, Json(answer)),
            None => refuse("The plugins do not answer.".into()),
        };
    }
    let mut command = match plugins.describe(command).await {
        Ok(command) => command,
        Err(error) => return refuse(error),
    };
    if command["action"] == "scope" {
        // It would end the live inserts of a running show.
        if let Some(recorder) = app.recorder.as_ref().filter(|_| command["scope"] != "live") {
            let state = recorder.request(json!({"op":"state"})).await;
            if state["inserts"]["running"] == true {
                return refuse("Turn off the live inserts first.".into());
            }
        }
        command["asked"] = json!(true);
    }
    let answer = plugins.ask(ANSWER_LIMIT, |answer| Msg::Command(command, answer));
    let answer = answer.await.unwrap_or_else(
        || json!({ "ok": false, "error": "The plugins do not answer.", "state": plugins.state() }),
    );
    (StatusCode::OK, Json(answer))
}

// Service

fn run(
    root: &Path,
    tx: mpsc::Sender<Msg>,
    inbox: mpsc::Receiver<Msg>,
    shown: Shown,
    seen: Arc<AtomicBool>,
) {
    let store = Store::open(root);
    match (store, process::find_program()) {
        (Ok(store), Some(program)) => Service::new(store, program, tx, shown, seen).run(&inbox),
        (Ok(store), None) => {
            let reason = "The program that runs plugins is missing.";
            refuse(Some(&store), reason, &inbox, &shown);
        }
        (Err(reason), _) => refuse(None, &reason, &inbox, &shown),
    }
}

/// There are no plugins here, but the files are kept in order.
fn refuse(store: Option<&Store>, reason: &str, inbox: &mpsc::Receiver<Msg>, shown: &Shown) {
    let state = Arc::new(nothing(reason));
    *shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = state.clone();
    for msg in inbox {
        match msg {
            Msg::Command(_, answer) | Msg::Folders(_, answer) => {
                let _ = answer.send(json!({ "ok": false, "error": reason, "state": *state }));
            }
            Msg::Prepare(_, answer) => {
                let _ = answer.send(Value::Null);
            }
            Msg::Forget(take) => {
                if let Some(store) = store.filter(|_| store::valid_take(&take)) {
                    let _ = store.delete_rack(&Scope::Take(take));
                }
            }
            Msg::Stop(answer) => {
                if let Some(answer) = answer {
                    let _ = answer.send(Value::Null);
                }
                return;
            }
            _ => {}
        }
    }
}

/// Settings on their way from a plugin to their file.
struct Save {
    slot: String,
    state: StateId,
    path: PathBuf,
    /// Slot names may mean something else in the next scope.
    period: u64,
}

/// What a request to a plugin host was for.
enum What {
    Plain,
    Open {
        chain: String,
        channels: Vec<u16>,
    },
    SetChain {
        chain: String,
        /// Slots whose plugins are loaded with this.
        loads: Vec<String>,
    },
    SetBypass(String),
    LoadState(String),
    Save(Save),
    Params(String, Option<Answer>),
    SetParam(Turn, Option<Answer>),
    Window(Answer),
}

/// How a command ends other than with an answer.
enum Stop {
    Error(String),
    /// Do it again when the settings of these slots are saved.
    Save(Vec<String>),
    /// A plugin host has the answer.
    Asked,
}

impl From<String> for Stop {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

impl From<&str> for Stop {
    fn from(error: &str) -> Self {
        Self::Error(error.into())
    }
}

/// A command that waits for settings to be saved.
struct Later {
    command: Value,
    answer: Answer,
    slots: Vec<String>,
    until: Instant,
}

#[derive(Clone, Debug, PartialEq)]
struct Setup {
    sample_rate: u32,
    max_block: u32,
    channels: Vec<u16>,
}

/// A chain with its process.
struct Running {
    /// `None` after a crash that it does not come back from by itself.
    host: Option<u64>,
    /// Its number in that process.
    number: u32,
    starting: bool,
    /// It crashed or hung, and is not back yet.
    replaced: bool,
    error: Option<String>,
    /// For the audio side, when the plugins are loaded.
    opened: Option<(Vec<u16>, LinkInfo)>,
    link: Option<(Vec<u16>, LinkInfo)>,
    /// It gets a new rate or channel count when the audio side has let go of
    /// the old link, which is no longer in the list since then.
    reopen: Option<Instant>,
    setup: Setup,
    told: Vec<Slot>,
    load: f32,
    came_back: Vec<Instant>,
}

impl Running {
    /// It will have a link soon.
    fn is_coming(&self) -> bool {
        self.host.is_some() && (self.starting || self.link.is_none())
    }
}

/// What is known about a slot besides its place in the rack.
#[derive(Default)]
struct Known {
    status: SlotStatus,
    edited: u64,
    /// When a change that is not saved was made, the first and the last.
    changed: Option<(Instant, Instant)>,
    /// How many times it is being saved.
    saving: u32,
    /// Its newest settings went with a crash, since saving was last asked for.
    lost: bool,
    /// The saved settings could not be loaded. They stay as they are until
    /// the user changes something.
    guarded: bool,
    by_user: bool,
    /// Names and values, once somebody asked for them.
    params: HashMap<u32, (String, f64)>,
    /// Something that went wrong, besides what the host says.
    error: Option<String>,
    /// An error of the host that no longer holds.
    outdated: Option<String>,
}

impl Known {
    fn change(&mut self) {
        let now = Instant::now();
        self.changed = Some((self.changed.map_or(now, |(first, _)| first), now));
    }

    fn unsaved(&self) -> bool {
        self.status.loaded
            && (self.status.dirty || self.changed.is_some())
            && (!self.guarded || self.by_user)
    }

    /// After saving was asked for.
    fn is_not_saved(&self) -> bool {
        self.unsaved() || self.saving > 0 || self.lost
    }

    /// The plugin is started again.
    fn restart(&mut self) {
        self.lost |= self.unsaved();
        self.status = SlotStatus::default();
        self.changed = None;
        self.params.clear();
        self.error = None;
        self.outdated = None;
        self.edited += 1;
    }

    fn error(&self) -> Option<&str> {
        let told = self.status.error.as_ref();
        let told = told.filter(|error| self.outdated.as_ref() != Some(*error));
        told.or(self.error.as_ref()).map(String::as_str)
    }
}

/// A chain that is no longer in the rack; the audio side may still use it.
struct Leaving {
    host: u64,
    number: u32,
    since: Instant,
}

#[derive(Default)]
struct Scan {
    running: bool,
    done: usize,
    total: usize,
    cancel: Arc<AtomicBool>,
}

struct Service {
    tx: mpsc::Sender<Msg>,
    to_take_in: mpsc::Sender<Save>,
    shown: Shown,
    seen: Arc<AtomicBool>,
    /// How long the app has not asked, and when that was last counted.
    unseen: Duration,
    counted: Instant,
    program: PathBuf,
    store: Store,

    scope: Scope,
    /// Nothing is loaded before somebody opens a rack or plays something.
    awake: bool,
    /// Rate and block, and the number of tracks when it is known.
    format: (u32, u32),
    tracks: Option<u16>,
    period: u64,
    rack: Rack,
    /// Racks of other scopes, with their steps back.
    parked: HashMap<Scope, Rack>,
    /// The channels with plugins in every saved rack, by its scope's name.
    racked: BTreeMap<String, Vec<u16>>,
    presets: Vec<Preset>,
    write_at: Option<Instant>,
    problem: Option<String>,

    cache: ScanCache,
    /// The first of each plugin in `cache`.
    plugins: HashMap<(Format, String), PluginInfo>,
    scan: Scan,
    /// The folders have changed while it ran.
    scan_again: bool,
    /// Where to look for plugins: as usual, and what the user added.
    usual_folders: Vec<PathBuf>,
    own_folders: Vec<PathBuf>,

    hosts: HashMap<u64, Host<What>>,
    next_host: u64,
    next_number: u32,
    running: HashMap<String, Running>,
    leaving: Vec<Leaving>,
    slots: HashMap<String, Known>,
    missing: HashSet<String>,
    /// Files that were not there at the last look, and whether one is under
    /// way or due.
    gone: HashSet<String>,
    looked: Instant,
    looking: bool,
    look_now: bool,
    /// Settings that are on their way, of any scope.
    saves: usize,

    linked: Vec<Linked>,
    links_scope: Scope,
    links_revision: u64,
    /// The audio side has been given a list since the start.
    links_written: bool,

    later: Vec<Later>,
    prepared: Vec<(Scope, Answer)>,
    /// They go out when the state they carry is ready.
    answers: Vec<(Answer, Value)>,
    stopping: bool,
}

impl Service {
    fn new(
        store: Store,
        program: PathBuf,
        tx: mpsc::Sender<Msg>,
        shown: Shown,
        seen: Arc<AtomicBool>,
    ) -> Self {
        // Reading a large file takes its time.
        let (to_take_in, saves) = mpsc::channel::<Save>();
        let taken = tx.clone();
        std::thread::spawn(move || {
            for save in saves {
                let result = store::take_in(&save.path);
                if taken.send(Msg::Taken(save, result)).is_err() {
                    return;
                }
            }
        });
        let age = UNIX_EPOCH.elapsed().unwrap_or_default();
        let mut service = Self {
            tx,
            to_take_in,
            shown,
            seen,
            unseen: Duration::ZERO,
            counted: Instant::now(),
            program,
            scope: Scope::Live,
            awake: false,
            format: LIVE,
            tracks: None,
            period: 0,
            rack: Rack::default(),
            parked: HashMap::new(),
            racked: store.racked(),
            presets: store.read_presets(),
            write_at: None,
            problem: None,
            cache: ScanCache::default(),
            plugins: HashMap::new(),
            scan: Scan::default(),
            scan_again: false,
            usual_folders: scan::default_folders(),
            own_folders: store.read_folders(),
            hosts: HashMap::new(),
            next_host: 0,
            next_number: 0,
            running: HashMap::new(),
            leaving: Vec::new(),
            slots: HashMap::new(),
            missing: HashSet::new(),
            gone: HashSet::new(),
            looked: Instant::now(),
            looking: false,
            look_now: false,
            saves: 0,
            linked: Vec::new(),
            links_scope: Scope::Live,
            // Grows over restarts too: the audio side must see a new list.
            links_revision: age.as_millis() as u64,
            links_written: false,
            later: Vec::new(),
            prepared: Vec::new(),
            answers: Vec::new(),
            stopping: false,
            store,
        };
        service.take_catalogue(service.store.read_scan());
        service.rack = service.read_rack(&Scope::Live);
        service.publish();
        service
    }

    fn run(mut self, inbox: &mpsc::Receiver<Msg>) {
        loop {
            let wait = if self.is_busy() {
                TICK
            } else if self.gone.is_empty() || !self.awake {
                IDLE
            } else {
                LOOK_AGAIN
            };
            let first = match inbox.recv_timeout(wait) {
                Ok(msg) => Some(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            for msg in first.into_iter().chain(inbox.try_iter()) {
                if let Msg::Stop(answer) = msg {
                    self.stop(inbox);
                    if let Some(answer) = answer {
                        let _ = answer.send(Value::Null);
                    }
                    return;
                }
                self.handle(msg);
            }
            self.tick();
            self.publish();
        }
    }

    fn is_busy(&self) -> bool {
        !self.hosts.is_empty()
            || !self.later.is_empty()
            || !self.prepared.is_empty()
            || self.write_at.is_some()
            || self.awake && self.look_now && !self.looking
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Command(_, answer) | Msg::Prepare(_, answer) | Msg::Folders(_, answer)
                if self.stopping =>
            {
                self.answer(answer, Err("OpenFader is closing.".into()));
            }
            Msg::Command(command, answer) => self.execute(command, false, answer),
            Msg::Prepare(command, answer) => match Scope::read(&command["scope"]) {
                Ok(scope) => {
                    self.execute(command, false, oneshot::channel().0);
                    self.prepared.push((scope, answer));
                }
                Err(error) => self.answer(answer, Err(error)),
            },
            Msg::Forget(take) => self.forget(take),
            Msg::Imported(take) => {
                if store::valid_take(&take) {
                    let scope = Scope::Take(take);
                    let channels = self.store.racked_in(&scope);
                    self.note_racked(&scope, channels.unwrap_or_default());
                }
            }
            Msg::Folders(folders, answer) => {
                let result = self.set_folders(folders);
                self.answer(answer, result.map(|()| json!({})));
            }
            Msg::Stop(answer) => {
                if let Some(answer) = answer {
                    self.answer(answer, Ok(json!({})));
                }
            }
            Msg::Host(id, said) => self.host_said(id, said),
            Msg::Taken(save, result) => self.saved(save, result),
            Msg::Scanning { done, total } => {
                (self.scan.done, self.scan.total) = (done, total);
            }
            Msg::Scanned(cache) => {
                self.scan.running = false;
                self.scan.done = self.scan.total;
                self.take_catalogue(cache);
                if let Err(e) = self.store.write_scan(&self.cache) {
                    eprintln!("openfader-serve: the plugin list could not be saved: {e}");
                }
                if !self.stopping {
                    if std::mem::take(&mut self.scan_again) {
                        self.start_scan(false);
                    }
                    self.sync();
                }
            }
            Msg::Gone(gone) => {
                self.looking = false;
                if gone != self.gone {
                    self.gone = gone;
                    if !self.stopping {
                        self.sync();
                    }
                }
            }
        }
    }

    fn answer(&mut self, to: Answer, result: Result<Value, String>) {
        let reply = match result {
            Ok(mut fields) => {
                fields["ok"] = json!(true);
                fields
            }
            Err(error) => json!({ "ok": false, "error": error }),
        };
        self.answers.push((to, reply));
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let waits = |later: &Later| {
            let saving = |slot: &String| self.slots.get(slot).is_some_and(|slot| slot.saving > 0);
            now < later.until && later.slots.iter().any(saving)
        };
        let (waiting, ready) = std::mem::take(&mut self.later)
            .into_iter()
            .partition::<Vec<_>, _>(waits);
        self.later = waiting;
        for later in ready {
            self.execute(later.command, true, later.answer);
        }

        let stuck: Vec<u64> = self.ids(|host| host.is_stuck());
        for id in stuck {
            self.crashed(id, "stopped answering");
        }
        for id in self.ids(|host| host.is_quiet()) {
            let mut chains = self.running.values();
            let number = chains.find(|running| running.host == Some(id));
            if let (Some(running), Some(host)) = (number, self.hosts.get_mut(&id)) {
                host.ask(running.number, Op::Status, What::Plain);
            }
        }

        // Counted in small steps: time in which the computer slept is not missed.
        self.unseen += (now - self.counted).min(TICK * 4);
        self.counted = now;
        if self.seen.swap(false, Relaxed) {
            self.unseen = Duration::ZERO;
        } else if self.unseen > APP_GONE {
            self.unseen = Duration::ZERO;
            self.close_windows();
        }

        let again = !self.gone.is_empty() && now - self.looked > LOOK_AGAIN;
        if self.awake && (self.look_now || again) && !self.looking {
            self.look_for_files();
        }

        let due = |known: &Known| {
            known.changed.is_some_and(|(first, last)| {
                now - last > SAVE_AFTER.0 || now - first > SAVE_AFTER.1
            })
        };
        let due: Vec<String> = self
            .slots
            .iter()
            .filter(|(_, known)| known.saving == 0 && due(known))
            .map(|(id, _)| id.clone())
            .collect();
        if !due.is_empty() {
            self.flush(Some(&due), false);
        }

        if !self.write_links() {
            // The audio side does not know yet.
            let leaving = self.leaving.iter_mut().map(|leaving| &mut leaving.since);
            let running = self.running.values_mut();
            let reopen = running.filter_map(|running| running.reopen.as_mut());
            leaving.chain(reopen).for_each(|since| *since = now);
        }
        self.reopen();
        let (gone, leaving) = std::mem::take(&mut self.leaving)
            .into_iter()
            .partition::<Vec<_>, _>(|leaving| now - leaving.since > LET_GO);
        self.leaving = leaving;
        for Leaving {
            host: id, number, ..
        } in gone
        {
            let shared = self.running.values().any(|r| r.host == Some(id))
                || self.leaving.iter().any(|leaving| leaving.host == id);
            if let Some(host) = self.hosts.get_mut(&id) {
                if shared {
                    host.ask(number, Op::Close, What::Plain);
                } else {
                    host.quit(What::Plain);
                }
            }
        }

        if self.write_at.is_none() && self.unsaved() {
            self.write_at = Some(now + WRITE_AFTER);
        }
        if self.write_at.is_some_and(|at| at <= now) {
            self.write_racks();
        }

        for (scope, answer) in std::mem::take(&mut self.prepared) {
            let changing = |later: &Later| later.command["action"] == "scope";
            let wait = if scope == self.scope {
                self.running.values().any(Running::is_coming)
            } else {
                self.later.iter().any(changing)
            };
            if wait {
                self.prepared.push((scope, answer));
            } else {
                self.answer(answer, Ok(json!({})));
            }
        }
    }

    fn ids(&self, which: impl Fn(&Host<What>) -> bool) -> Vec<u64> {
        let hosts = self.hosts.iter().filter(|(_, host)| which(host));
        hosts.map(|(id, _)| *id).collect()
    }

    // Commands

    /// `saved`: the settings it needs were saved, as far as possible.
    fn execute(&mut self, command: Value, saved: bool, answer: Answer) {
        let mut answer = Some(answer);
        let result = self.command(&command, saved, &mut answer);
        let Some(answer) = answer else {
            return;
        };
        match result {
            Ok(fields) => self.answer(answer, Ok(fields)),
            Err(Stop::Error(error)) => self.answer(answer, Err(error)),
            Err(Stop::Asked) => self.answer(answer, Err(NO_ANSWER.into())),
            Err(Stop::Save(slots)) => self.later.push(Later {
                command,
                answer,
                slots,
                until: Instant::now() + SAVE_LIMIT,
            }),
        }
    }

    /// Takes the answer when a plugin host has to give it.
    fn command(
        &mut self,
        command: &Value,
        saved: bool,
        answer: &mut Option<Answer>,
    ) -> Result<Value, Stop> {
        let text = |name: &str| {
            let text = command[name].as_str();
            text.ok_or_else(|| format!("The request needs \"{name}\"."))
        };
        let on = || {
            let on = command["on"].as_bool();
            on.ok_or_else(|| "The request needs \"on\".".to_string())
        };
        let index = |name: &str| {
            let index = command[name].as_u64();
            index.map(|index| usize::try_from(index).unwrap_or(usize::MAX))
        };
        let action = command["action"].as_str().unwrap_or_default();
        let reads = matches!(
            action,
            "scope" | "scan" | "save" | "catalog" | "presets" | "delete_preset"
        );
        if !reads && !self.awake {
            self.awake = true;
            self.sync();
        }
        match action {
            "scope" => return self.change_scope(command, saved),
            "scan" => {
                self.start_scan(command["again"] == true);
                return Ok(json!({}));
            }
            "save" => {
                // Without a scope all that is loaded has to be saved.
                let scope = match &command["scope"] {
                    Value::Null => None,
                    scope => Some(Scope::read(scope)?),
                };
                let here = scope.as_ref().is_none_or(|scope| *scope == self.scope);
                if here && !saved {
                    let saving = self.flush(None, true);
                    if !saving.is_empty() {
                        return Err(Stop::Save(saving));
                    }
                }
                self.write_racks();
                let slots = self.slots.iter().filter(|_| here);
                let slots = slots.filter(|(_, known)| known.is_not_saved());
                let names = slots.filter_map(|(id, _)| Some(&self.rack.slot(id)?.1.plugin.name));
                let names: BTreeSet<&String> = names.collect();
                let written = match &scope {
                    None => names.is_empty() && !self.unsaved(),
                    Some(_) if here => !self.rack.unsaved,
                    Some(scope) => self.parked.get(scope).is_none_or(|rack| !rack.unsaved),
                };
                if !written {
                    return Err("The settings of a plugin could not be saved.".into());
                }
                return Ok(json!({ "unsaved": names }));
            }
            "catalog" => {
                let mut plugins: Vec<_> = self.plugins.values().filter(|p| p.effect).collect();
                plugins
                    .sort_by_cached_key(|p| (p.plugin.name.to_lowercase(), p.plugin.path.clone()));
                return Ok(json!({ "plugins": plugins }));
            }
            "add" => {
                let channel = self.channel(command, 0)?;
                let format: Option<Format> = serde_json::from_value(command["format"].clone()).ok();
                let key = format.map(|format| Ok::<_, String>((format, text("id")?.to_owned())));
                let found = key.transpose()?.and_then(|key| self.plugins.get(&key));
                let Some(info) = found.filter(|info| info.effect) else {
                    return Err("This plugin was not found on this computer.".into());
                };
                let slot = self
                    .rack
                    .add(channel, info.plugin.clone(), index("index"))?;
                self.sync();
                return Ok(json!({ "slot": slot }));
            }
            "pair" => {
                let channel = self.channel(command, 0)?;
                if on()? {
                    self.channel(command, 1)?;
                    self.rack.pair(channel)?;
                } else {
                    let chain = self.rack.on_channel(channel);
                    let slots = chain.map(|chain| ids(&chain.slots)).unwrap_or_default();
                    self.save_first(&slots, saved)?;
                    self.rack.unpair(channel)?;
                }
            }
            "move" => {
                let index = index("index").ok_or("The request needs \"index\".")?;
                self.rack.move_to(text("slot")?, index)?;
            }
            "remove" => self.rack.remove(text("slot")?)?,
            "bypass" => self.rack.bypass(text("slot")?, on()?)?,
            "chain" => self.rack.chain_on(text("chain")?, on()?)?,
            "restart" => {
                self.restart(text("slot")?, saved)?;
                return Ok(json!({}));
            }
            "params" => {
                let slot = text("slot")?;
                let what = What::Params(slot.into(), answer.take());
                let op = Op::Params { slot: slot.into() };
                return self.ask(slot, op, what);
            }
            "set_param" => return self.set_param(command, text("slot")?, answer),
            "open_window" => {
                let id = text("slot")?;
                let Some((chain, slot)) = self.rack.slot(id) else {
                    return Err(NOT_LOADED.into());
                };
                let title = format!("{} - {}", slot.plugin.name, channels(&chain.channels));
                let slot = id.to_owned();
                return self.ask_window(id, Op::OpenWindow { slot, title }, answer);
            }
            "close_window" => {
                let id = text("slot")?;
                let slot = id.to_owned();
                return self.ask_window(id, Op::CloseWindow { slot }, answer);
            }
            "close_windows" => {
                self.close_windows();
                return Ok(json!({}));
            }
            "presets" => return self.list_presets(command["slot"].as_str()),
            "save_preset" => return self.save_preset(command, text("name")?, saved),
            "load_preset" => return self.load_preset(command, text("id")?),
            "delete_preset" => {
                let at = self.preset(text("id")?)?;
                self.store.delete_preset(&self.presets[at])?;
                self.presets.remove(at);
                return Ok(json!({}));
            }
            "copy_from" => return self.copy_from(command),
            "copy_chain" => {
                let id = text("chain")?;
                let list = command["channels"].as_array();
                let list = list.ok_or("The request needs \"channels\".")?;
                let channels = list.iter().map(|channel| self.channel_at(channel, 0));
                let channels = channels.collect::<Result<Vec<u16>, String>>()?;
                let chain = self.rack.chains.iter().find(|chain| chain.id == id);
                let slots = chain.map(|chain| ids(&chain.slots)).unwrap_or_default();
                self.save_first(&slots, saved)?;
                self.rack.copy_chain(id, &channels)?;
            }
            "undo" | "redo" => {
                // What was removed a moment ago comes back as it was.
                let saving = self.slots.iter().filter(|(_, known)| known.saving > 0);
                let saving: Vec<String> = saving.map(|(id, _)| id.clone()).collect();
                if !saved && !saving.is_empty() {
                    return Err(Stop::Save(saving));
                }
                let slots = &self.slots;
                let loaded = |slot: &str| slots.get(slot).is_some_and(|slot| slot.status.loaded);
                // A scan may still find it.
                let missing = |slot: &str| !self.scan.running && self.missing.contains(slot);
                if let Some(turn) = self.rack.step(action == "undo", loaded, missing)? {
                    if let Some(known) = self.slots.get_mut(&turn.slot) {
                        known.edited += 1;
                    }
                    self.turn(turn, None);
                    return Ok(json!({}));
                }
            }
            _ => return Err("This request is not known.".into()),
        }
        self.sync();
        Ok(json!({}))
    }

    /// The channel in a request, or one after it.
    fn channel(&self, command: &Value, after: u16) -> Result<u16, String> {
        self.channel_at(&command["channel"], after)
    }

    fn channel_at(&self, channel: &Value, after: u16) -> Result<u16, String> {
        let limit = self.tracks.unwrap_or(MOST_CHANNELS).min(MOST_CHANNELS);
        let channel = channel.as_u64();
        let channel = channel.and_then(|channel| channel.checked_add(u64::from(after)));
        let channel = channel.filter(|channel| *channel < u64::from(limit));
        let channel = channel.and_then(|channel| u16::try_from(channel).ok());
        channel.ok_or_else(|| "This channel does not exist.".into())
    }

    /// Before the settings of these slots are used elsewhere.
    fn save_first(&mut self, slots: &[String], saved: bool) -> Result<(), Stop> {
        if !saved {
            let saving = self.flush(Some(slots), true);
            if !saving.is_empty() {
                return Err(Stop::Save(saving));
            }
        }
        let mut known = slots.iter().filter_map(|slot| self.slots.get(slot));
        if known.any(Known::is_not_saved) {
            return Err("The settings of a plugin could not be saved.".into());
        }
        Ok(())
    }

    /// The process a loaded slot is in, and its chain's number there.
    fn place(&self, slot: &str) -> Result<(u64, u32), String> {
        let loaded = self.slots.get(slot).is_some_and(|slot| slot.status.loaded);
        let mut chains = self.running.values().filter(|_| loaded);
        chains
            .find(|running| running.told.iter().any(|told| told.id == slot))
            .and_then(|running| Some((running.host?, running.number)))
            .ok_or_else(|| NOT_LOADED.into())
    }

    /// Ask a slot's host. What waits for an answer always gets one.
    fn ask(&mut self, slot: &str, op: Op, what: What) -> Result<Value, Stop> {
        if let Ok((id, number)) = self.place(slot) {
            if let Some(host) = self.hosts.get_mut(&id) {
                host.ask(number, op, what);
                return Err(Stop::Asked);
            }
        }
        self.unanswered(what, NOT_LOADED);
        Err(Stop::Asked)
    }

    /// The app cannot be seen any more. What was changed is saved at once.
    fn close_windows(&mut self) {
        let mut open = Vec::new();
        for running in self.running.values() {
            let Some(host) = running.host else {
                continue;
            };
            for slot in &running.told {
                let known = self.slots.get(&slot.id);
                if known.is_some_and(|known| known.status.window_open) {
                    open.push((host, running.number, slot.id.clone()));
                }
            }
        }
        if open.is_empty() {
            return;
        }
        for (id, number, slot) in open {
            if let Some(host) = self.hosts.get_mut(&id) {
                host.ask(number, Op::CloseWindow { slot }, What::Plain);
            }
        }
        self.flush(None, false);
    }

    fn ask_window(
        &mut self,
        slot: &str,
        op: Op,
        answer: &mut Option<Answer>,
    ) -> Result<Value, Stop> {
        match answer.take() {
            Some(answer) => self.ask(slot, op, What::Window(answer)),
            None => Err(Stop::Asked),
        }
    }

    fn set_param(
        &mut self,
        command: &Value,
        slot: &str,
        answer: &mut Option<Answer>,
    ) -> Result<Value, Stop> {
        let param = command["param"].as_u64();
        let param = param.and_then(|param| u32::try_from(param).ok());
        let value = command["value"].as_f64();
        let value = value.filter(|value| (0.0..=1.0).contains(value));
        let (Some(param), Some(value)) = (param, value) else {
            return Err("A parameter value is between 0 and 1.".into());
        };
        self.place(slot)?;
        let known = self.slots.get(slot);
        let known = known.and_then(|known| known.params.get(&param)).cloned();
        if known.is_none() {
            // The step back needs the value from before.
            let op = Op::Params { slot: slot.into() };
            let _ = self.ask(slot, op, What::Params(slot.into(), None));
        }
        let (name, from) = known.map_or((None, None), |(name, from)| (Some(name), Some(from)));
        let name = name.or_else(|| Some(self.rack.slot(slot)?.1.plugin.name.clone()));
        let turn = Turn {
            slot: slot.into(),
            param,
            value,
        };
        let done = command["done"] != false;
        self.rack
            .moved(&turn, &name.unwrap_or_default(), from, done);
        self.turn(turn, answer.take());
        Err(Stop::Asked)
    }

    fn turn(&mut self, turn: Turn, answer: Option<Answer>) {
        if let Some(known) = self.slots.get_mut(&turn.slot) {
            known.change();
            known.by_user = true;
        }
        let slot = turn.slot.clone();
        let op = Op::SetParam {
            slot: slot.clone(),
            param: turn.param,
            value: turn.value,
        };
        let _ = self.ask(&slot, op, What::SetParam(turn, answer));
    }

    /// Load a plugin again, or a whole chain that did not come back.
    fn restart(&mut self, slot: &str, saved: bool) -> Result<(), Stop> {
        let Some((chain, _)) = self.rack.slot(slot) else {
            return Err(NOT_LOADED.into());
        };
        let chain = chain.id.clone();
        if self.missing.contains(slot) {
            return Err("This plugin is not installed on this computer.".into());
        }
        let Some(running) = self.running.get_mut(&chain) else {
            self.sync();
            return Ok(());
        };
        let Some(id) = running.host else {
            running.came_back.clear();
            self.start(&chain);
            return Ok(());
        };
        if !saved {
            let saving = self.flush(Some(&[slot.to_owned()]), false);
            if !saving.is_empty() {
                return Err(Stop::Save(saving));
            }
        }
        if let Some(running) = self.running.get(&chain) {
            let (number, told) = (running.number, running.told.clone());
            self.load(&chain, (id, number), &told, vec![slot.to_owned()], true);
        }
        Ok(())
    }

    // Presets and copies

    fn preset(&self, id: &str) -> Result<usize, String> {
        let at = self.presets.iter().position(|preset| preset.id == id);
        at.ok_or_else(|| "This preset does not exist any more.".into())
    }

    fn list_presets(&self, slot: Option<&str>) -> Result<Value, Stop> {
        let only = match slot {
            Some(slot) => Some(&self.rack.slot(slot).ok_or(NOT_LOADED)?.1.plugin),
            None => None,
        };
        let fits = |preset: &&Preset| {
            only.is_none_or(|only| {
                preset.kind == PresetKind::Plugin && same(&preset.plugins[0].plugin, only)
            })
        };
        let mut presets: Vec<_> = self.presets.iter().filter(fits).collect();
        presets.sort_by_cached_key(|preset| (preset.name.to_lowercase(), preset.id.clone()));
        let entry = |preset: &&Preset| {
            let names = preset.plugins.iter().map(|slot| &slot.plugin.name);
            json!({
                "id": preset.id,
                "name": preset.name,
                "kind": preset.kind,
                "plugins": names.collect::<Vec<_>>(),
            })
        };
        Ok(json!({ "presets": presets.iter().map(entry).collect::<Vec<_>>() }))
    }

    fn save_preset(&mut self, command: &Value, name: &str, saved: bool) -> Result<Value, Stop> {
        let name = store::valid_name(name)?.to_owned();
        let (kind, slots) = match (command["slot"].as_str(), command["chain"].as_str()) {
            (Some(slot), None) => (PresetKind::Plugin, vec![slot.to_owned()]),
            (None, Some(id)) => {
                let chain = self.rack.chains.iter().find(|chain| chain.id == id);
                let slots = chain.map(|chain| ids(&chain.slots)).unwrap_or_default();
                (PresetKind::Chain, slots)
            }
            _ => return Err("Choose a plugin or a channel for the preset.".into()),
        };
        self.save_first(&slots, saved)?;
        let found = slots.iter().filter_map(|slot| self.rack.slot(slot));
        let mut plugins: Vec<_> = found.map(|(_, slot)| self.rack.file(slot)).collect();
        if plugins.is_empty() {
            return Err("There are no plugins here.".into());
        }
        for (n, plugin) in plugins.iter_mut().enumerate() {
            plugin.slot = format!("p{n}");
        }
        let old = self.presets.iter().position(|preset| {
            preset.kind == kind
                && preset.name == name
                && (kind == PresetKind::Chain
                    || same(&preset.plugins[0].plugin, &plugins[0].plugin))
        });
        if old.is_some() && command["replace"] != true {
            return Err("There is already a preset with this name.".into());
        }
        let mut preset = Preset::new(name, kind, plugins)?;
        if let Some(old) = old {
            preset.id = self.presets[old].id.clone();
        }
        self.store.write_preset(&preset)?;
        let id = preset.id.clone();
        match old {
            Some(old) => self.presets[old] = preset,
            None => self.presets.push(preset),
        }
        Ok(json!({ "id": id }))
    }

    fn load_preset(&mut self, command: &Value, id: &str) -> Result<Value, Stop> {
        let preset = self.presets[self.preset(id)?].clone();
        for sha in preset.plugins.iter().filter_map(|slot| slot.state.as_ref()) {
            let file = self.store.state_file(sha);
            if !file.is_some_and(|file| Path::new(&file).is_file()) {
                return Err("The settings of this preset are missing.".into());
            }
        }
        let first = &preset.plugins[0];
        let answer = match (preset.kind, command["slot"].as_str()) {
            (PresetKind::Plugin, Some(slot)) => {
                let (_, there) = self.rack.slot(slot).ok_or(NOT_LOADED)?;
                if !same(&there.plugin, &first.plugin) {
                    return Err("This preset is for another plugin.".into());
                }
                let state = first.state.clone();
                self.rack.load_state(slot, &preset.name, state)?;
                if let Some(known) = self.slots.get_mut(slot) {
                    known.edited += 1;
                }
                json!({ "slot": slot })
            }
            (PresetKind::Chain, Some(_)) => {
                return Err("This preset is for a whole channel.".into());
            }
            (PresetKind::Plugin, None) => {
                let channel = self.channel(command, 0)?;
                let (plugin, state) = (first.plugin.clone(), first.state.clone());
                let step = format!("Load {}", preset.name);
                let slot = self.rack.insert(step, channel, plugin, state, None)?;
                json!({ "slot": slot })
            }
            (PresetKind::Chain, None) => {
                let channel = self.channel(command, 0)?;
                self.rack.fill(channel, &preset.name, &preset.plugins)?;
                json!({})
            }
        };
        self.sync();
        Ok(answer)
    }

    /// `take` names the recording, or is `"live"`; `scope` works as well.
    fn copy_from(&mut self, command: &Value) -> Result<Value, Stop> {
        let from = match &command["take"] {
            Value::Null => command["scope"].clone(),
            Value::String(id) if id != "live" => json!({ "take": id }),
            other => other.clone(),
        };
        let from = Scope::read(&from)?;
        if from == self.scope {
            return Err("Choose another recording to copy from.".into());
        }
        let file = match self.parked.get(&from) {
            Some(rack) => rack.to_file(0),
            None => match self.store.read_rack(&from) {
                Found::Rack(rack) => rack.to_file(0),
                Found::Damaged(reason) | Found::Unusable(reason) => return Err(reason.into()),
            },
        };
        if file.chains.is_empty() {
            return Err("There are no plugins to copy.".into());
        }
        self.rack.copy_from(&file.chains, self.tracks)?;
        self.sync();
        let left_out = file.chains.len().saturating_sub(self.rack.chains.len());
        Ok(json!({ "left_out": left_out }))
    }

    // Scopes

    fn change_scope(&mut self, command: &Value, saved: bool) -> Result<Value, Stop> {
        let scope = Scope::read(&command["scope"])?;
        let number = |name: &str, limits: std::ops::RangeInclusive<u32>| {
            let given = &command[name];
            let number = given.as_u64().and_then(|number| u32::try_from(number).ok());
            match number.filter(|number| limits.contains(number)) {
                None if !given.is_null() => {
                    Err("Plugins do not work with this rate or block size.".to_string())
                }
                number => Ok(number),
            }
        };
        let (format, tracks) = match &scope {
            Scope::Take(_) => {
                let recorded = serde_json::from_value(command["recorded"].clone());
                let (rate, tracks): (u32, u16) = recorded.map_err(|_| store::NO_TAKE)?;
                ((rate, TAKE_BLOCK), Some(tracks))
            }
            Scope::Live => {
                let old = if self.scope == scope {
                    self.format
                } else {
                    LIVE
                };
                let rate = number("sample_rate", 8_000..=768_000)?;
                let block = number("block", 1..=MAX_BLOCK as u32)?;
                ((rate.unwrap_or(old.0), block.unwrap_or(old.1)), None)
            }
        };
        if scope != self.scope {
            if !saved {
                let saving = self.flush(None, false);
                if !saving.is_empty() {
                    return Err(Stop::Save(saving));
                }
            }
            self.open(scope);
        }
        (self.format, self.tracks) = (format, tracks);
        let opened = !std::mem::replace(&mut self.awake, true) || self.scope != Scope::Live;
        self.sync();
        // Only a person who opens a rack wants to wait for a scan.
        if opened && command["asked"] == true && self.has_unknown() {
            self.start_scan(false);
        }
        Ok(json!({}))
    }

    /// Everything of the old scope ends; the caller loads the new one.
    fn open(&mut self, scope: Scope) {
        let chains: Vec<String> = self.running.keys().cloned().collect();
        for chain in chains {
            self.retire(&chain);
        }
        self.problem = None;
        let rack = match self.parked.remove(&scope) {
            Some(rack) => rack,
            None => self.read_rack(&scope),
        };
        let rack = std::mem::replace(&mut self.rack, rack);
        let scope = std::mem::replace(&mut self.scope, scope);
        if rack.locked.is_none() && !rack.is_blank() {
            self.parked.insert(scope, rack);
        }
        self.slots.clear();
        self.period += 1;
        self.write_racks();
    }

    fn read_rack(&mut self, scope: &Scope) -> Rack {
        match self.store.read_rack(scope) {
            Found::Rack(rack) => rack,
            Found::Damaged(reason) => {
                eprintln!("openfader-serve: {reason}");
                self.problem = Some(reason);
                Rack::default()
            }
            Found::Unusable(reason) => {
                self.problem = Some(reason.clone());
                Rack::locked(reason)
            }
        }
    }

    fn forget(&mut self, take: String) {
        if !store::valid_take(&take) {
            return;
        }
        let scope = Scope::Take(take);
        if self.scope == scope {
            self.open(Scope::Live);
            (self.format, self.tracks) = (LIVE, None);
            self.awake = false;
        }
        self.parked.remove(&scope);
        self.note_racked(&scope, Vec::new());
        if let Err(e) = self.store.delete_rack(&scope) {
            eprintln!("openfader-serve: the plugins of a deleted take remain: {e}");
        }
    }

    // Files

    fn note_racked(&mut self, scope: &Scope, channels: Vec<u16>) {
        if channels.is_empty() {
            self.racked.remove(scope.name());
        } else {
            self.racked.insert(scope.name().to_owned(), channels);
        }
    }

    fn unsaved(&self) -> bool {
        self.rack.unsaved || self.parked.values().any(|rack| rack.unsaved)
    }

    fn write_racks(&mut self) {
        self.write_at = None;
        let mut written = Vec::new();
        let racks = self.parked.iter_mut();
        for (scope, rack) in racks.chain([(&self.scope, &mut self.rack)]) {
            if !rack.unsaved || rack.locked.is_some() {
                continue;
            }
            match self.store.write_rack(scope, rack) {
                Ok(()) => {
                    rack.unsaved = false;
                    written.push((scope.clone(), rack.filled()));
                }
                Err(e) => {
                    self.problem = Some(format!("The plugins could not be saved: {e}"));
                    self.write_at = Some(Instant::now() + WRITE_AGAIN);
                }
            }
        }
        for (scope, channels) in written {
            self.note_racked(&scope, channels);
        }
        if self.write_at.is_none() {
            let racks = self.parked.values().chain([&self.rack]);
            let presets = self.presets.iter().flat_map(|preset| &preset.plugins);
            let presets = presets.filter_map(|slot| slot.state.as_deref());
            let used: HashSet<&str> = racks.flat_map(Rack::used_states).chain(presets).collect();
            self.store.sweep(&used);
        }
    }

    /// Tell the audio side which chains there are. False when it failed.
    fn write_links(&mut self) -> bool {
        let chains = self.rack.chains.iter().filter(|chain| chain.on);
        let linked: Vec<Linked> = chains
            .filter_map(|chain| {
                let (channels, link) = self.running.get(&chain.id)?.link.clone()?;
                let id = chain.id.clone();
                Some(Linked { id, channels, link })
            })
            .collect();
        if linked == self.linked && self.links_scope == self.scope {
            return true;
        }
        if linked.is_empty() && !self.links_written {
            // Without a list there are no plugins either.
            self.links_scope = self.scope.clone();
            return true;
        }
        let revision = self.links_revision + 1;
        // What fails is tried again at the next look.
        let written = self.store.write_links(&self.scope, revision, &linked);
        if written.is_ok() {
            self.links_written = true;
            self.links_revision = revision;
            self.links_scope = self.scope.clone();
            self.linked = linked;
        }
        written.is_ok()
    }

    // Finding plugins

    fn start_scan(&mut self, again: bool) {
        if self.scan.running {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.scan = Scan {
            running: true,
            cancel: cancel.clone(),
            ..Scan::default()
        };
        let mut known = self.cache.clone();
        if again {
            known = known.without_failures();
        }
        let (program, tx) = (self.program.clone(), self.tx.clone());
        let folders = self.folders();
        std::thread::spawn(move || {
            let found = scan::scan_all(
                &program,
                &folders,
                &known,
                |progress| {
                    let (done, total) = (progress.done, progress.total);
                    let _ = tx.send(Msg::Scanning { done, total });
                },
                || cancel.load(Relaxed),
            );
            let _ = tx.send(Msg::Scanned(found));
        });
    }

    fn folders(&self) -> Vec<PathBuf> {
        let folders = self.usual_folders.iter().chain(&self.own_folders);
        folders.cloned().collect()
    }

    /// Folders of the user instead of the ones from before.
    fn set_folders(&mut self, folders: Vec<PathBuf>) -> Result<(), String> {
        self.store.write_folders(&folders)?;
        self.own_folders = folders;
        let cache = std::mem::take(&mut self.cache);
        self.take_catalogue(cache);
        self.sync();
        if self.scan.running {
            self.scan.cancel.store(true, Relaxed);
            self.scan_again = true;
        } else {
            self.start_scan(false);
        }
        Ok(())
    }

    /// Only files below the folders in use count.
    fn take_catalogue(&mut self, mut cache: ScanCache) {
        let folders = self.folders();
        let below = |path: &String| folders.iter().any(|f| Path::new(path).starts_with(f));
        cache.files.retain(|path, _| below(path));
        self.cache = cache;
        self.plugins.clear();
        for info in self.cache.plugins() {
            let key = (info.plugin.format, info.plugin.id.clone());
            self.plugins.entry(key).or_insert_with(|| info.clone());
        }
    }

    /// The files a plugin may be in, the best first. Only files that a scan has
    /// seen are loaded, whatever a rack says: a rack can come from elsewhere.
    fn places(&self, plugin: &PluginRef) -> Vec<String> {
        let old = self.cache.files.get(&plugin.path).filter(|entry| {
            match &entry.outcome {
                Outcome::Loaded { plugins } => {
                    plugins.iter().any(|info| same(&info.plugin, plugin))
                }
                // It may have been in a bad mood that day.
                _ => true,
            }
        });
        let old = old.map(|_| plugin.path.clone());
        let found = self.plugins.get(&(plugin.format, plugin.id.clone()));
        let found = found.map(|info| info.plugin.path.clone());
        old.into_iter().chain(found).collect()
    }

    fn locate(&self, plugin: &PluginRef) -> Option<String> {
        let mut places = self.places(plugin).into_iter();
        places.find(|path| !self.gone.contains(path))
    }

    /// Look on a thread of its own which files are gone. A disk may not answer.
    fn look_for_files(&mut self) {
        self.look_now = false;
        self.looked = Instant::now();
        let slots = self.rack.chains.iter().flat_map(|chain| &chain.slots);
        let mut paths: HashSet<String> = slots.flat_map(|slot| self.places(&slot.plugin)).collect();
        if paths.is_empty() {
            self.gone.clear();
            return;
        }
        self.looking = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            paths.retain(|path| !Path::new(path).exists());
            let _ = tx.send(Msg::Gone(paths));
        });
    }

    /// Whether the rack has a plugin that no scan has found.
    fn has_unknown(&self) -> bool {
        let mut slots = self.rack.chains.iter().flat_map(|chain| &chain.slots);
        slots.any(|slot| self.places(&slot.plugin).is_empty())
    }

    // Processes

    /// Bring the processes in line with the rack.
    fn sync(&mut self) {
        if !self.awake {
            return;
        }
        self.look_now = true;
        let mut missing = HashSet::new();
        let mut wanted = Vec::new();
        for chain in &self.rack.chains {
            let mut slots = chain.slots.clone();
            slots.retain_mut(|slot| match self.locate(&slot.plugin) {
                Some(path) => {
                    slot.plugin.path = path;
                    true
                }
                None => {
                    missing.insert(slot.id.clone());
                    false
                }
            });
            let setup = Setup {
                sample_rate: self.format.0,
                max_block: self.format.1,
                channels: chain.channels.clone(),
            };
            if !slots.is_empty() {
                wanted.push((chain.id.clone(), setup, slots));
            }
        }
        self.missing = missing;
        let mut places = self
            .rack
            .chains
            .iter_mut()
            .flat_map(|chain| &mut chain.slots);
        let mut moved = false;
        for slot in wanted.iter().flat_map(|(_, _, slots)| slots) {
            // Both have the same order.
            if let Some(place) = places.find(|place| place.id == slot.id) {
                moved |= place.plugin.path != slot.plugin.path;
                place.plugin.path.clone_from(&slot.plugin.path);
            }
        }
        self.rack.unsaved |= moved;

        let gone = |id: &&String| !wanted.iter().any(|(chain, ..)| chain == *id);
        let gone: Vec<String> = self.running.keys().filter(gone).cloned().collect();
        for chain in gone {
            self.retire(&chain);
        }
        for (chain, setup, slots) in wanted {
            self.update(chain, setup, slots);
        }
    }

    fn update(&mut self, chain: String, setup: Setup, slots: Vec<Slot>) {
        let Some(running) = self.running.get_mut(&chain) else {
            let running = Running {
                host: None,
                number: 0,
                starting: false,
                replaced: false,
                error: None,
                opened: None,
                link: None,
                reopen: None,
                setup,
                told: slots,
                load: 0.0,
                came_back: Vec::new(),
            };
            self.running.insert(chain.clone(), running);
            return self.start(&chain);
        };
        if running.told == slots && running.setup == setup {
            return;
        }
        let before = std::mem::replace(&mut running.told, slots.clone());
        if running.setup != setup {
            running.setup = setup;
            running.link = None;
            running.opened = None;
            running.reopen = Some(Instant::now());
        }
        let number = running.number;
        let Some(id) = running.host else {
            // It had given up; another chain may work.
            running.came_back.clear();
            return self.start(&chain);
        };

        let (mut again, mut other_settings) = (Vec::new(), Vec::new());
        for old in &before {
            let new = slots.iter().find(|slot| slot.id == old.id);
            if new.is_some_and(|new| new.state == old.state) {
                continue;
            }
            // Undo brings back what it has now.
            let unknown = new.is_some() && self.rack.state(old.state).is_none();
            self.save(old, (id, number), unknown);
            let Some(new) = new else {
                continue;
            };
            let file = self.rack.state(new.state);
            let file = file.and_then(|sha| self.store.state_file(sha));
            let loaded = self.slots.get(&new.id).is_some_and(|k| k.status.loaded);
            match file.filter(|_| loaded) {
                Some(path) => other_settings.push((new.id.clone(), path)),
                None => again.push(new.id.clone()),
            }
        }
        let place = |slot: &Slot| (slot.id.clone(), slot.plugin.clone());
        if !again.is_empty() || !before.iter().map(place).eq(slots.iter().map(place)) {
            let known = |slot: &&Slot| before.iter().any(|old| old.id == slot.id);
            let more = !again.is_empty();
            again.extend(ids(slots.iter().filter(|slot| !known(slot))));
            self.load(&chain, (id, number), &slots, again, more);
        } else {
            let pairs = before.iter().zip(&slots);
            for (_, new) in pairs.filter(|(old, new)| old.bypass != new.bypass) {
                let (slot, bypass) = (new.id.clone(), new.bypass);
                if let Some(host) = self.hosts.get_mut(&id) {
                    let what = What::SetBypass(slot.clone());
                    host.ask(number, Op::SetBypass { slot, bypass }, what);
                }
            }
        }
        if let Some(host) = self.hosts.get_mut(&id) {
            for (slot, path) in other_settings {
                let what = What::LoadState(slot.clone());
                host.ask(number, Op::LoadState { slot, path }, what);
            }
        }
    }

    fn reopen(&mut self) {
        for (chain, running) in &mut self.running {
            let due = running.reopen.is_some_and(|since| since.elapsed() > LET_GO);
            let host = running.host.filter(|_| due);
            let Some(host) = host.and_then(|id| self.hosts.get_mut(&id)) else {
                continue;
            };
            running.reopen = None;
            let op = Op::Reopen {
                sample_rate: running.setup.sample_rate,
                max_block: running.setup.max_block,
                channels: running.setup.channels.len() as u16,
            };
            let what = What::Open {
                chain: chain.clone(),
                channels: running.setup.channels.clone(),
            };
            host.ask(running.number, op, what);
        }
    }

    /// Give the whole chain to its host. The plugins in `loads` are loaded with
    /// it, and `away` takes them out before that.
    fn load(
        &mut self,
        chain: &str,
        (id, number): (u64, u32),
        slots: &[Slot],
        loads: Vec<String>,
        away: bool,
    ) {
        for slot in &loads {
            self.slots.entry(slot.clone()).or_default().restart();
        }
        let specs = self.specs(slots);
        let Some(host) = self.hosts.get_mut(&id) else {
            return;
        };
        if away {
            let others = specs.iter().filter(|spec| !loads.contains(&spec.slot));
            let slots = others.cloned().collect();
            host.ask(number, Op::SetChain { slots }, What::Plain);
        }
        let what = What::SetChain {
            chain: chain.to_owned(),
            loads,
        };
        host.ask(number, Op::SetChain { slots: specs }, what);
    }

    fn specs(&self, slots: &[Slot]) -> Vec<SlotSpec> {
        let spec = |slot: &Slot| SlotSpec {
            slot: slot.id.clone(),
            plugin: slot.plugin.clone(),
            bypass: slot.bypass,
            state: self
                .rack
                .state(slot.state)
                .and_then(|sha| self.store.state_file(sha)),
        };
        slots.iter().map(spec).collect()
    }

    /// Start a chain from what is known about it.
    fn start(&mut self, chain: &str) {
        let host = self.host_with_room();
        let Some(running) = self.running.get_mut(chain) else {
            return;
        };
        self.next_number += 1;
        running.number = self.next_number;
        running.opened = None;
        running.reopen = None;
        let (id, number) = match host {
            Ok(id) => (id, running.number),
            Err(e) => {
                running.starting = false;
                running.replaced = true;
                running.error = Some(format!("The plugins could not be started: {e}"));
                return;
            }
        };
        running.host = Some(id);
        running.starting = true;
        let (setup, slots) = (running.setup.clone(), running.told.clone());
        if let Some(host) = self.hosts.get_mut(&id) {
            let op = Op::Open {
                sample_rate: setup.sample_rate,
                max_block: setup.max_block,
                channels: setup.channels.len() as u16,
            };
            let what = What::Open {
                chain: chain.to_owned(),
                channels: setup.channels,
            };
            host.ask(number, op, what);
        }
        let loads = ids(&slots);
        self.load(chain, (id, number), &slots, loads, false);
    }

    fn host_with_room(&mut self) -> std::io::Result<u64> {
        let chains = |id: u64| {
            let running = self.running.values().filter_map(|running| running.host);
            let leaving = self.leaving.iter().map(|leaving| leaving.host);
            running.chain(leaving).filter(|host| *host == id).count()
        };
        let mut hosts = self.hosts.iter().filter(|(_, host)| !host.is_ending());
        if let Some((id, _)) = hosts.find(|(id, _)| chains(**id) < CHAINS_PER_PROCESS) {
            return Ok(*id);
        }
        self.next_host += 1;
        let (id, tx) = (self.next_host, self.tx.clone());
        let host = Host::start(&self.program, move |said| {
            let _ = tx.send(Msg::Host(id, said));
        })?;
        self.hosts.insert(id, host);
        Ok(id)
    }

    /// A chain that is not wanted any more. It goes when the audio side has
    /// let go of it.
    fn retire(&mut self, chain: &str) {
        let Some(running) = self.running.remove(chain) else {
            return;
        };
        let Some(host) = running.host else {
            return;
        };
        for slot in &running.told {
            self.save(slot, (host, running.number), false);
        }
        self.leaving.push(Leaving {
            host,
            number: running.number,
            since: Instant::now(),
        });
    }

    /// A process is gone, or has to go.
    fn crashed(&mut self, id: u64, what_it_did: &str) {
        let Some(host) = self.hosts.remove(&id) else {
            return;
        };
        for what in host.end() {
            self.unanswered(what, NO_ANSWER);
        }
        self.leaving.retain(|leaving| leaving.host != id);
        let mut again = Vec::new();
        for (chain, running) in &mut self.running {
            if running.host != Some(id) {
                continue;
            }
            running.host = None;
            running.starting = false;
            running.replaced = true;
            running.load = 0.0;
            let name = match running.told.as_slice() {
                [slot] => slot.plugin.name.as_str(),
                _ => "A plugin",
            };
            let mut error = format!("{name} {what_it_did}.");
            for slot in &running.told {
                self.slots.entry(slot.id.clone()).or_default().restart();
            }
            let (times, period) = COMES_BACK;
            running.came_back.retain(|at| at.elapsed() < period);
            if running.came_back.len() < times {
                running.came_back.push(Instant::now());
                again.push(chain.clone());
            } else {
                error += " Restart it to try again.";
            }
            running.error = Some(error);
        }
        if !self.stopping {
            for chain in again {
                self.start(&chain);
            }
        }
    }

    /// A request that gets no answer any more.
    fn unanswered(&mut self, what: What, error: &str) {
        match what {
            What::Save(save) => {
                let _ = std::fs::remove_file(&save.path);
                self.saved(save, Err(error.into()));
            }
            What::Params(_, Some(answer))
            | What::SetParam(_, Some(answer))
            | What::Window(answer) => self.answer(answer, Err(error.into())),
            _ => {}
        }
    }

    // Settings

    /// Ask for the settings of a slot if they have changed, or in any case.
    fn save(&mut self, slot: &Slot, (host, number): (u64, u32), in_any_case: bool) {
        let Some(known) = self.slots.get_mut(&slot.id) else {
            return;
        };
        let wanted = in_any_case && known.status.loaded && !known.guarded;
        if !known.unsaved() && !wanted {
            return;
        }
        let Some(host) = self.hosts.get_mut(&host).filter(|host| !host.is_ending()) else {
            return;
        };
        known.changed = None;
        known.status.dirty = false;
        known.saving += 1;
        self.saves += 1;
        let path = self.store.incoming();
        let save = Save {
            slot: slot.id.clone(),
            state: slot.state,
            path: path.clone().into(),
            period: self.period,
        };
        let slot = slot.id.clone();
        host.ask(number, Op::SaveState { slot, path }, What::Save(save));
    }

    /// Save what has changed, in all slots or in some; `unknown` also saves
    /// settings that were never saved. Returns the slots that are being saved.
    fn flush(&mut self, only: Option<&[String]>, unknown: bool) -> Vec<String> {
        let wanted = |slot: &String| only.is_none_or(|only| only.contains(slot));
        for (_, known) in self.slots.iter_mut().filter(|(slot, _)| wanted(slot)) {
            known.lost = false;
        }
        let mut slots = Vec::new();
        for running in self.running.values() {
            if let Some(host) = running.host {
                let told = running.told.iter().filter(|slot| wanted(&slot.id));
                slots.extend(told.map(|slot| (slot.clone(), (host, running.number))));
            }
        }
        let mut saving = Vec::new();
        for (slot, place) in slots {
            let unknown = unknown && self.rack.state(slot.state).is_none();
            self.save(&slot, place, unknown);
            if self.slots.get(&slot.id).is_some_and(|k| k.saving > 0) {
                saving.push(slot.id);
            }
        }
        saving
    }

    /// Settings have arrived in their file, or never will.
    fn saved(&mut self, save: Save, result: Result<Taken, String>) {
        self.saves = self.saves.saturating_sub(1);
        let known = self.slots.get_mut(&save.slot);
        let mut known = known.filter(|_| save.period == self.period);
        if let Some(known) = &mut known {
            known.saving = known.saving.saturating_sub(1);
        }
        match result {
            Ok(taken) => {
                self.store.arrived(&taken);
                if let Some(known) = known {
                    if std::mem::take(&mut known.guarded) {
                        known.outdated = known.status.error.clone();
                    }
                    known.error = None;
                }
                let sha = &taken.sha;
                let mut racks = self.parked.values_mut().chain([&mut self.rack]);
                racks.any(|rack| rack.stored(save.state, sha.clone()));
            }
            Err(error) => {
                if let Some(known) = known.filter(|known| known.status.loaded) {
                    known.status.dirty = true;
                    known.error = Some(error);
                }
            }
        }
    }

    // What the hosts say

    fn host_said(&mut self, id: u64, said: Said) {
        match said {
            Said::Gone => self.crashed(id, "crashed"),
            Said::Notice(Notice { chain, event }) => {
                let Some(host) = self.hosts.get_mut(&id) else {
                    return;
                };
                host.heard();
                self.notice((id, chain), event);
            }
            Said::Reply(reply) => {
                let Some(host) = self.hosts.get_mut(&id) else {
                    return;
                };
                match host.answered(reply.seq) {
                    Some(what) => self.reply(id, *reply, what),
                    // It has lost count.
                    None => self.crashed(id, "stopped answering"),
                }
            }
        }
    }

    fn running_at(&self, (id, number): (u64, u32)) -> Option<&String> {
        let mut chains = self.running.iter();
        let at = |running: &Running| running.host == Some(id) && running.number == number;
        chains.find(|(_, running)| at(running)).map(|(id, _)| id)
    }

    fn notice(&mut self, place: (u64, u32), event: Event) {
        // Of a chain that has just left the rack.
        if self.running_at(place).is_none() {
            return;
        }
        match event {
            Event::ParamEdited {
                slot, param, value, ..
            } => {
                if let Some(known) = self.slots.get_mut(&slot) {
                    known.edited += 1;
                    known.by_user = true;
                    known.change();
                    if let Some((_, old)) = known.params.get_mut(&param) {
                        *old = value;
                    }
                }
            }
            Event::ParamsChanged { slot } => {
                if let Some(known) = self.slots.get_mut(&slot) {
                    known.edited += 1;
                    known.params.clear();
                }
            }
            Event::Status { status } => self.status(place, status),
            // The status says it as well.
            Event::WindowClosed { .. } => {}
        }
    }

    fn status(&mut self, place: (u64, u32), status: ChainStatus) {
        let Some(chain) = self.running_at(place).cloned() else {
            return;
        };
        if status.hung {
            return self.crashed(place.0, "stopped answering");
        }
        if status.given_up {
            let why = match self.scope {
                Scope::Live => "was too slow. Raise the buffer size of the interface",
                Scope::Take(_) => "was too slow",
            };
            return self.crashed(place.0, why);
        }
        if let Some(running) = self.running.get_mut(&chain) {
            running.load = status.load;
        }
        for status in status.slots {
            if let Some(known) = self.slots.get_mut(&status.slot) {
                if status.dirty && !known.status.dirty {
                    known.change();
                }
                known.status = status;
            }
        }
    }

    fn reply(&mut self, id: u64, reply: Reply, what: What) {
        let place = (id, reply.chain);
        if let Some(status) = reply.status {
            self.status(place, status);
        }
        let result = reply.error.map_or(Ok(()), Err);
        match what {
            What::Plain => {}
            What::Open { chain, channels } => {
                let (Ok(()), Some(link)) = (&result, reply.link) else {
                    // Without its link a chain is worth nothing.
                    return self.crashed(id, "could not be connected");
                };
                if self.running_at(place) == Some(&chain) {
                    if let Some(running) = self.running.get_mut(&chain) {
                        let link = Some((channels, link));
                        if running.reopen.is_some() {
                            // It will not last; the next one is on the way.
                        } else if running.starting {
                            running.opened = link;
                        } else {
                            running.link = link;
                        }
                    }
                }
            }
            What::SetChain { chain, loads } => {
                if self.running_at(place) != Some(&chain) {
                    return;
                }
                let Some(running) = self.running.get_mut(&chain) else {
                    return;
                };
                running.starting = false;
                running.replaced = false;
                running.error = result.err();
                if let Some(link) = running.opened.take() {
                    running.link = Some(link);
                }
                for slot in &running.told {
                    let Some(known) = self.slots.get_mut(&slot.id) else {
                        continue;
                    };
                    if loads.contains(&slot.id) {
                        let state = self.rack.state(slot.state);
                        known.guarded = state.is_some() && known.status.error.is_some();
                        known.by_user = false;
                    }
                }
            }
            What::SetBypass(slot) => {
                if let Some(known) = self.slots.get_mut(&slot) {
                    known.error = result.err();
                }
            }
            What::LoadState(slot) => {
                if let Some(known) = self.slots.get_mut(&slot) {
                    known.guarded = result.is_err();
                    known.by_user = false;
                    known.error = result.err().map(|_| NOT_RESTORED.into());
                    known.outdated = known.status.error.clone();
                    known.params.clear();
                }
            }
            What::Save(save) => match result {
                Ok(()) => {
                    // Only the host knows whether something changed meanwhile.
                    if let Some(host) = self.hosts.get_mut(&id).filter(|h| !h.is_ending()) {
                        host.ask(reply.chain, Op::Status, What::Plain);
                    }
                    if let Err(mpsc::SendError(save)) = self.to_take_in.send(save) {
                        self.saved(save, Err("The settings could not be saved.".into()));
                    }
                }
                Err(error) => self.saved(save, Err(error)),
            },
            What::Params(slot, answer) => {
                let params = reply.params.unwrap_or_default();
                if let Some(known) = self.slots.get_mut(&slot) {
                    let values = params.iter();
                    let values = values.map(|p| (p.id, (p.name.clone(), p.value)));
                    known.params = values.collect();
                    let value = |param: u32| known.params.get(&param).map(|(_, value)| *value);
                    self.rack.values(&slot, value);
                }
                if let Some(answer) = answer {
                    self.answer(answer, result.map(|()| json!({ "params": params })));
                }
            }
            What::SetParam(turn, answer) => {
                if let Some(known) = self.slots.get_mut(&turn.slot) {
                    if let Some((_, value)) = known.params.get_mut(&turn.param) {
                        *value = turn.value;
                    }
                }
                if let Some(answer) = answer {
                    if result.is_err() {
                        self.rack.not_moved(&turn);
                    }
                    self.answer(answer, result.map(|()| json!({ "text": reply.text })));
                }
            }
            What::Window(answer) => self.answer(answer, result.map(|()| json!({}))),
        }
    }

    // State for the app

    fn publish(&mut self) {
        let old = look(&self.shown);
        let mut state = self.show();
        state["revision"] = old["revision"].clone();
        if state != *old {
            state["revision"] = json!(old["revision"].as_u64().unwrap_or(0) + 1);
            let mut shown = self.shown.lock().unwrap_or_else(|p| p.into_inner());
            *shown = Arc::new(state);
        }
        if !self.answers.is_empty() {
            let state = look(&self.shown);
            for (answer, mut reply) in self.answers.drain(..) {
                reply["state"] = Value::clone(&state);
                let _ = answer.send(reply);
            }
        }
    }

    fn show(&self) -> Value {
        let ms = |samples: u32| {
            let ms = f64::from(samples) * 1000.0 / f64::from(self.format.0);
            (ms * 100.0).round() / 100.0
        };
        let (mut delay, mut load) = (0, 0.0);
        let mut chains = Vec::new();
        let shown = self.rack.chains.iter().filter(|_| self.awake);
        for chain in shown {
            let running = self.running.get(&chain.id);
            let state = match running {
                _ if !chain.on => "off",
                Some(running) if running.replaced => "replaced",
                Some(running) if running.is_coming() => "starting",
                _ => "ready",
            };
            let nothing = Known::default();
            let slots = chain.slots.iter().map(|slot| {
                let missing = self.missing.contains(&slot.id);
                let known = self.slots.get(&slot.id).filter(|_| !missing);
                let known = known.unwrap_or(&nothing);
                let error = missing.then_some("This plugin is not installed on this computer.");
                (slot, missing, known, error.or(known.error()))
            });
            let latency: u32 = slots.clone().map(|(_, _, k, _)| k.status.latency).sum();
            let slots = slots.map(|(slot, missing, known, error)| {
                json!({
                    "slot": slot.id,
                    "plugin": slot.plugin,
                    "bypass": slot.bypass,
                    "missing": missing,
                    "loaded": known.status.loaded,
                    "error": error,
                    "latency": known.status.latency,
                    "load": known.status.load,
                    "has_window": known.status.has_window,
                    "window_open": known.status.window_open,
                    "edited": known.edited,
                })
            });
            let slots: Vec<Value> = slots.collect();
            let own_load = running.map_or(0.0, |running| running.load);
            if chain.on {
                delay = latency.max(delay);
                load += own_load;
            }
            let error = running.and_then(|running| running.error.clone());
            let error = error.or_else(|| running.and_then(|running| self.dialog(running)));
            chains.push(json!({
                "id": chain.id,
                "channels": chain.channels,
                "on": chain.on,
                "state": state,
                "error": error,
                "latency": latency,
                "latency_ms": ms(latency),
                "load": own_load,
                "slots": slots,
            }));
        }
        let mut racked = self.racked.clone();
        if self.rack.locked.is_none() {
            racked.remove(self.scope.name());
            let filled = Some(self.rack.filled()).filter(|filled| !filled.is_empty());
            racked.extend(filled.map(|filled| (self.scope.name().to_owned(), filled)));
        }
        let folder =
            |own: bool| move |path: &PathBuf| json!({ "path": path.to_string_lossy(), "own": own });
        let folders = self.usual_folders.iter().map(folder(false));
        let folders = folders.chain(self.own_folders.iter().map(folder(true)));
        let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
        json!({
            "available": true,
            "reason": null,
            "problem": self.problem,
            "revision": 0,
            // Null until somebody opens one.
            "scope": self.awake.then(|| self.scope.json()),
            "racks": racked,
            "folders": folders.collect::<Vec<Value>>(),
            "scan": {
                "running": self.scan.running,
                "done": self.scan.done,
                "total": self.scan.total,
                "found": self.plugins.values().filter(|info| info.effect).count(),
                "failed": self.failed(),
            },
            "chains": chains,
            "total": { "latency_ms": ms(delay), "load": load / processors as f32 },
            "undo": self.rack.next_undo(),
            "redo": self.rack.next_redo(),
        })
    }

    /// A plugin of this chain asks a person something, such as for a licence.
    fn dialog(&self, running: &Running) -> Option<String> {
        self.hosts
            .get(&running.host?)
            .filter(|h| h.shows_dialog())?;
        let loads = |slot: &&Slot| {
            let known = self.slots.get(&slot.id);
            known.is_none_or(|known| !known.status.loaded && known.error().is_none())
        };
        let slot = running.told.iter().find(loads);
        let name = slot.map_or("a plugin", |slot| slot.plugin.name.as_str());
        Some(format!("Waiting for a window of {name}."))
    }

    fn failed(&self) -> Vec<Value> {
        let failed = self.cache.files.iter().filter_map(|(path, entry)| {
            let reason = match &entry.outcome {
                Outcome::Loaded { .. } => return None,
                Outcome::Crashed => "Stopped while loading",
                Outcome::TimedOut => "Took too long to load",
                Outcome::NotLoadable { reason } => reason.as_str(),
            };
            let name = Path::new(path).file_stem().unwrap_or_default();
            Some(json!({ "path": path, "name": name.to_string_lossy(), "reason": reason }))
        });
        failed.collect()
    }

    // The end

    /// Save, then end all processes. Takes a limited time whatever they do.
    fn stop(&mut self, inbox: &mpsc::Receiver<Msg>) {
        self.stopping = true;
        self.scan.cancel.store(true, Relaxed);
        for later in std::mem::take(&mut self.later) {
            self.answer(later.answer, Err("OpenFader is closing.".into()));
        }
        self.flush(None, false);
        self.settle(inbox, LAST_SAVE, |service| service.saves == 0);
        self.write_racks();
        self.store.remove_links();
        for host in self.hosts.values_mut() {
            host.quit(What::Plain);
        }
        self.settle(inbox, LAST_QUIT, |service| {
            service.hosts.is_empty() && !service.scan.running
        });
        // What is left is ended the hard way.
        self.hosts.clear();
        self.publish();
    }

    fn settle(
        &mut self,
        inbox: &mpsc::Receiver<Msg>,
        limit: Duration,
        done: impl Fn(&Self) -> bool,
    ) {
        let until = Instant::now() + limit;
        while !done(self) {
            let left = until.saturating_duration_since(Instant::now());
            match inbox.recv_timeout(left) {
                Ok(msg) => self.handle(msg),
                Err(_) => return,
            }
        }
    }
}

fn ids<'a>(slots: impl IntoIterator<Item = &'a Slot>) -> Vec<String> {
    slots.into_iter().map(|slot| slot.id.clone()).collect()
}

fn same(a: &PluginRef, b: &PluginRef) -> bool {
    a.format == b.format && a.id == b.id
}

fn channels(channels: &[u16]) -> String {
    let numbers: Vec<String> = channels
        .iter()
        .map(|channel| (u32::from(*channel) + 1).to_string())
        .collect();
    let word = if numbers.len() > 1 {
        "Channels"
    } else {
        "Channel"
    };
    format!("{word} {}", numbers.join(" and "))
}
