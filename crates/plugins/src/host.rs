//! The plugin host process: control lines in, replies and notices out.
use crate::{
    chain::{Chain, Loader, Runner},
    format::{self, Module, Setup},
    host_loop::{with_pool, EventLoop},
    link::{self, ChainServer, LinkInfo, HUNG_AFTER},
    model::{Format, MAX_BLOCK, MAX_CHAIN_CHANNELS},
    protocol::{Busy, ChainStatus, Event, Notice, Op, Reply, Request},
    shm,
    wake::Ringer,
};
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc, Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// How often the plugins' own timers run and open windows are looked after.
const TICK: Duration = Duration::from_millis(10);
/// The same without timers and windows, and without any plugin.
const CALM: Duration = Duration::from_millis(30);
const IDLE: Duration = Duration::from_millis(500);
/// Time for an orderly end before the process is ended the hard way.
const GRACE: Duration = Duration::from_secs(2);
/// No block for this long means that no audio is flowing.
const QUIET: Duration = Duration::from_millis(100);
/// An audio thread that does not stop in this time is stuck in a plugin.
const STUCK: Duration = Duration::from_secs(2);
/// Time for the window system to answer at the start.
const STARTING: Duration = Duration::from_secs(20);
/// How often the parent hears that a plugin's dialog keeps it waiting.
const STILL_BUSY: Duration = Duration::from_secs(1);
const LONGEST_LINE: u64 = 4 << 20;

/// The real stdin and stdout. Afterwards plugins find nothing at the one, and
/// what they print to the other cannot get between our lines.
pub fn take_stdio() -> io::Result<(File, File)> {
    #[cfg(unix)]
    {
        use std::os::fd::{AsRawFd, BorrowedFd};
        // SAFETY: the standard descriptors stay open while they are copied.
        let copy = |fd| unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned();
        let pair = (File::from(copy(0)?), File::from(copy(1)?));
        let nothing = File::open("/dev/null")?;
        // SAFETY: valid descriptors; 0 and 1 are replaced in one step.
        unsafe {
            libc::dup2(nothing.as_raw_fd(), 0);
            if libc::dup2(2, 1) < 0 {
                libc::dup2(nothing.as_raw_fd(), 1);
            }
        }
        Ok(pair)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsHandle, AsRawHandle, IntoRawHandle};
        use windows_sys::Win32::{
            Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT},
            System::Console::{SetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        };
        extern "C" {
            fn _open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
            fn _dup2(from: i32, to: i32) -> i32;
        }
        let input = io::stdin().as_handle().try_clone_to_owned()?;
        let output = io::stdout().as_handle().try_clone_to_owned()?;
        let read = File::open("NUL")?.into_raw_handle();
        let write = File::create("NUL")?.into_raw_handle();
        // SAFETY: both handles stay open until the process ends. The runtime
        // calls get a valid path and descriptors.
        unsafe {
            // A program that a plugin starts must not hold our pipes open:
            // their end tells the other side that we are gone.
            for original in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle()] {
                SetHandleInformation(original, HANDLE_FLAG_INHERIT, 0);
            }
            SetStdHandle(STD_INPUT_HANDLE, read);
            SetStdHandle(STD_OUTPUT_HANDLE, write);
            for (flags, to) in [(0, 0), (1, 1)] {
                let nothing = _open(c"NUL".as_ptr(), flags);
                if nothing >= 0 {
                    _dup2(nothing, to);
                }
            }
        }
        Ok((File::from(input), File::from(output)))
    }
}

/// A plugin that crashes shall not leave a dialog or a memory dump behind.
pub fn crash_silently() {
    #[cfg(unix)]
    // SAFETY: a valid structure.
    unsafe {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
    }
    #[cfg(windows)]
    // SAFETY: only sets flags of this process.
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
        };
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
}

/// End now, without the plugins' own exit code, which often fails.
pub fn end(code: i32) -> ! {
    // Two threads can come here at the same time. The second one must not end
    // the process while the first one still cleans up.
    static ENDING: AtomicBool = AtomicBool::new(false);
    if ENDING.swap(true, Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
    } else {
        shm::remove_own();
    }
    #[cfg(unix)]
    // SAFETY: ends the process.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: ends this process.
        unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
        std::process::abort()
    }
}

/// End the process after `limit`, whatever a plugin does by then.
pub fn end_after(limit: Duration, code: i32) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        end(code)
    });
}

/// Loaded plugin files. They stay loaded: many do not survive being unloaded.
#[derive(Default)]
struct Modules(RefCell<HashMap<(Format, PathBuf), Rc<dyn Module>>>);

impl Modules {
    fn get(&self, format: Format, path: &Path) -> format::Result<Rc<dyn Module>> {
        let key = (format, path.to_owned());
        if let Some(module) = self.0.borrow().get(&key) {
            return Ok(module.clone());
        }
        if !path.exists() {
            return Err("The plugin was not found on this computer.".into());
        }
        let module: Rc<dyn Module> = Rc::from(format::load(format, path)?);
        self.0.borrow_mut().insert(key, module.clone());
        Ok(module)
    }
}

/// Makes instances from plugin files; every file is loaded once.
pub fn loader() -> Loader {
    let modules = Modules::default();
    Rc::new(move |plugin| {
        let module = modules.get(plugin.format, Path::new(&plugin.path))?;
        module.create(&plugin.id)
    })
}

/// The thread that runs one chain's audio.
struct Audio {
    thread: JoinHandle<Runner>,
    stop: Arc<AtomicBool>,
    signs: Arc<Signs>,
    link: LinkInfo,
}

/// What the audio thread shows to the main thread.
#[derive(Default)]
struct Signs {
    /// Counts its rounds.
    rounds: AtomicU32,
    given_up: AtomicBool,
}

impl Audio {
    fn start(server: ChainServer, runner: Runner) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let link = server.info().clone();
        let stopped = stop.clone();
        let signs = Arc::new(Signs::default());
        let shown = signs.clone();
        let thread = std::thread::Builder::new()
            .name("audio".into())
            // Some plugins use a lot of it.
            .stack_size(4 << 20)
            .spawn(move || run_audio(server, runner, &stopped, &shown))?;
        Ok(Self {
            thread,
            stop,
            signs,
            link,
        })
    }

    /// `None` when the thread hangs or has failed; its plugins are lost then.
    fn finish(self, chain: &Chain) -> Option<Runner> {
        self.stop.store(true, Relaxed);
        chain.wake();
        let limit = Instant::now() + STUCK;
        while !self.thread.is_finished() {
            if Instant::now() > limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.thread.join().ok()
    }
}

fn run_audio(
    mut server: ChainServer,
    mut runner: Runner,
    stop: &AtomicBool,
    signs: &Signs,
) -> Runner {
    raise_priority();
    let info = server.info();
    let channel = || vec![0.0; info.max_block as usize];
    let mut audio: Vec<Vec<f32>> = (0..info.channels).map(|_| channel()).collect();
    runner.quiet();
    server.report(runner.latency() as u32, 0.0);
    let mut last = Instant::now();
    while !stop.load(Relaxed) {
        signs.rounds.fetch_add(1, Relaxed);
        signs.given_up.store(server.given_up(), Relaxed);
        if let Some(job) = server.take(&mut audio) {
            runner.process(&mut audio, job.frames, job.reset);
            server.report(runner.latency() as u32, runner.load());
            server.finish(job, &audio);
            last = Instant::now();
        } else if last.elapsed() >= QUIET {
            runner.quiet();
            server.report(runner.latency() as u32, runner.load());
        }
    }
    runner
}

/// As far as it is allowed without special rights.
fn raise_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: valid values for the calling thread. A refusal changes nothing.
    unsafe {
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = 10;
        let policy = libc::SCHED_FIFO | libc::SCHED_RESET_ON_FORK;
        libc::sched_setscheduler(0, policy, &param);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: applies to the calling thread only.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    #[cfg(windows)]
    // SAFETY: the function is taken from the system's own library and called
    // with its documented signature; the names end with a zero.
    unsafe {
        use crate::wake::wide;
        use windows_sys::Win32::System::{
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
        };
        type Set = unsafe extern "system" fn(*const u16, *mut u32) -> *mut std::ffi::c_void;
        let library = LoadLibraryExW(
            wide("avrt.dll").as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        let mut done = false;
        if !library.is_null() {
            let name = c"AvSetMmThreadCharacteristicsW".as_ptr();
            if let Some(set) = GetProcAddress(library, name.cast()) {
                let set = std::mem::transmute::<unsafe extern "system" fn() -> isize, Set>(set);
                done = !set(wide("Pro Audio").as_ptr(), &mut 0).is_null();
            }
        }
        if !done {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
    }
}

struct Output(File);

impl Output {
    fn line(&mut self, value: &impl Serialize) {
        let sent = serde_json::to_vec(value).map(|mut line| {
            line.push(b'\n');
            self.0.write_all(&line)
        });
        if !matches!(sent, Ok(Ok(()))) {
            // Nobody listens any more.
            end(0);
        }
    }
}

struct Entry {
    chain: Chain,
    audio: Audio,
    told: ChainStatus,
    told_at: Instant,
    /// The audio thread's round when it last moved on, and when that was.
    round: (u32, Instant),
    looked: Instant,
    hung: bool,
}

impl Entry {
    fn status(&self) -> ChainStatus {
        ChainStatus {
            hung: self.hung,
            given_up: self.audio.signs.given_up.load(Relaxed),
            ..self.chain.status()
        }
    }

    fn watch(&mut self) {
        let now = Instant::now();
        let round = self.audio.signs.rounds.load(Relaxed);
        // After a long pause of this thread, or of the computer, the audio
        // thread gets the full time once more.
        let rested = now - std::mem::replace(&mut self.looked, now) > HUNG_AFTER / 2;
        if rested || round != self.round.0 {
            self.round = (round, now);
        }
        self.hung = now - self.round.1 > HUNG_AFTER;
    }
}

struct Host {
    chains: BTreeMap<u32, Entry>,
    loader: Loader,
    out: Output,
    /// Taken from the queue, not handled yet. The inner `None` is the end.
    held: Option<Option<Vec<u8>>>,
}

/// Runs until `Quit` or until stdin closes.
pub fn run(loader: Loader) -> ! {
    crash_silently();
    link::clean_left_overs();
    // Nobody notices that the parent is gone before the event loop is there.
    // Should the window system not answer, this process must not stay.
    let (ready, waited) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        if waited.recv_timeout(STARTING) == Err(mpsc::RecvTimeoutError::Timeout) {
            end(1)
        }
    });
    let started = take_stdio().and_then(|io| Ok((io, EventLoop::new()?)));
    let ((input, output), (mut events, poker)) = match started {
        Ok(parts) => parts,
        Err(e) => {
            eprintln!("The plugin host cannot start: {e}");
            end(1)
        }
    };
    drop(ready);
    let Ok(copy) = output.try_clone() else { end(1) };
    let (sender, requests) = mpsc::channel();
    std::thread::spawn(move || {
        read_lines(input, |line| {
            let _ = sender.send(Some(line));
            poker.poke();
        });
        // The parent is gone.
        let _ = sender.send(None);
        poker.poke();
        std::thread::sleep(GRACE);
        end(0)
    });
    let host = Rc::new(RefCell::new(Host {
        chains: BTreeMap::new(),
        loader,
        out: Output(output),
        held: None,
    }));
    let requests = Rc::new(requests);
    let (inner_host, inner_requests) = (host.clone(), requests.clone());
    let (busy, told) = (RefCell::new(Output(copy)), Cell::new(None::<Instant>));
    events.while_inner(move || {
        let waits = match inner_host.try_borrow_mut() {
            Ok(mut host) => {
                host.round(&inner_requests, true);
                host.held.is_some()
            }
            // From within a call to a plugin, which shows a dialog while it
            // loads, for example.
            Err(_) => true,
        };
        if waits && told.get().is_none_or(|at| at.elapsed() >= STILL_BUSY) {
            told.set(Some(Instant::now()));
            busy.borrow_mut().line(&Busy { busy: true });
        }
    });
    loop {
        let (limit, windows) = {
            let chains = &host.borrow().chains;
            let has = |what: fn(&Chain) -> bool| chains.values().any(|entry| what(&entry.chain));
            let limit = if has(Chain::is_lively) {
                TICK
            } else if has(|chain| !chain.is_empty()) {
                CALM
            } else {
                IDLE
            };
            (limit, has(Chain::has_open_window))
        };
        events.set_windows(windows);
        events.wait(limit);
        with_pool(|| host.borrow_mut().round(&requests, false));
    }
}

fn read_lines(input: File, mut each: impl FnMut(Vec<u8>)) {
    let mut input = BufReader::new(input);
    loop {
        let mut line = Vec::new();
        match input
            .by_ref()
            .take(LONGEST_LINE)
            .read_until(b'\n', &mut line)
        {
            Ok(n) if n > 0 && line.last() == Some(&b'\n') => each(line),
            // The end, an error, or a line that is no request of ours.
            _ => return,
        }
    }
}

impl Host {
    /// Whether this request can take a plugin or its window away.
    fn takes_away(&self, request: &Option<Vec<u8>>) -> bool {
        let Some(line) = request else {
            return true;
        };
        serde_json::from_slice::<Request>(line).is_ok_and(|request| match request.op {
            // Only a value for the audio thread, unless it starts a failed
            // plugin again.
            Op::SetBypass { slot, bypass } => {
                let failed = |entry: &Entry| {
                    let slots = entry.chain.status().slots;
                    slots.iter().any(|s| s.slot == slot && s.error.is_some())
                };
                !bypass && self.chains.get(&request.chain).is_some_and(failed)
            }
            Op::SetChain { .. }
            | Op::Reopen { .. }
            | Op::LoadState { .. }
            | Op::CloseWindow { .. }
            | Op::Close
            | Op::Quit => true,
            _ => false,
        })
    }

    /// Do what was asked, then what is due. While `inner`, another event loop
    /// may be busy with a plugin, so nothing is taken away from under it.
    fn round(&mut self, requests: &mpsc::Receiver<Option<Vec<u8>>>, inner: bool) {
        loop {
            if self.held.is_none() {
                self.held = requests.try_recv().ok();
            }
            if inner && self.held.as_ref().is_some_and(|held| self.takes_away(held)) {
                break;
            }
            match self.held.take() {
                Some(Some(line)) => self.request(&line),
                Some(None) => self.quit(),
                None => break,
            }
        }
        self.pump(inner);
    }

    fn request(&mut self, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let request: Request = match serde_json::from_slice(line) {
            Ok(request) => request,
            Err(e) => {
                let value: serde_json::Value = serde_json::from_slice(line).unwrap_or_default();
                let mut reply = reply(value["seq"].as_u64().unwrap_or(0), 0);
                reply.error = Some(format!("The request was not understood: {e}"));
                return self.out.line(&reply);
            }
        };
        let mut answer = reply(request.seq, request.chain);
        let quit = matches!(request.op, Op::Quit);
        if let Err(error) = self.answer(request.chain, request.op, &mut answer) {
            answer.error = Some(error);
        }
        self.out.line(&answer);
        if quit {
            end_after(GRACE, 0);
            self.quit();
        }
    }

    fn entry(&mut self, chain: u32) -> format::Result<&mut Entry> {
        let entry = self.chains.get_mut(&chain);
        entry.ok_or_else(|| "This plugin chain is not open.".into())
    }

    fn answer(&mut self, id: u32, op: Op, reply: &mut Reply) -> format::Result<()> {
        match op {
            Op::Open {
                sample_rate,
                max_block,
                channels,
            } => {
                if self.chains.contains_key(&id) {
                    return Err("This plugin chain is already open.".into());
                }
                let setup = setup(sample_rate, max_block, channels)?;
                let (server, waker) = open_link(setup)?;
                let (mut chain, runner) = Chain::new(setup, self.loader.clone());
                chain.set_waker(waker);
                let audio = Audio::start(server, runner).map_err(no_link)?;
                reply.link = Some(audio.link.clone());
                let told = chain.status();
                let entry = Entry {
                    chain,
                    audio,
                    told,
                    told_at: Instant::now(),
                    round: (0, Instant::now()),
                    looked: Instant::now(),
                    hung: false,
                };
                self.chains.insert(id, entry);
            }
            Op::Reopen {
                sample_rate,
                max_block,
                channels,
            } => {
                let setup = setup(sample_rate, max_block, channels)?;
                self.entry(id)?;
                let (server, waker) = open_link(setup)?;
                let Some(mut entry) = self.chains.remove(&id) else {
                    return Ok(());
                };
                if let Err(error) = stop(&mut entry.chain, entry.audio) {
                    std::mem::forget(entry.chain);
                    return Err(error);
                }
                let runner = entry.chain.start(setup);
                entry.chain.set_waker(waker);
                entry.audio = Audio::start(server, runner).map_err(no_link)?;
                entry.round = (0, Instant::now());
                reply.link = Some(entry.audio.link.clone());
                reply.status = Some(entry.status());
                self.chains.insert(id, entry);
            }
            Op::SetChain { slots } => {
                let entry = self.entry(id)?;
                entry.chain.set(&slots)?;
                reply.status = Some(entry.status());
            }
            Op::SetBypass { slot, bypass } => self.entry(id)?.chain.set_bypass(&slot, bypass)?,
            Op::Params { slot } => reply.params = Some(self.entry(id)?.chain.params(&slot)?),
            Op::SetParam { slot, param, value } => {
                let chain = &mut self.entry(id)?.chain;
                chain.set_param(&slot, param, value)?;
                reply.text = Some(chain.instance(&slot)?.param_text(param, value));
            }
            Op::SaveState { slot, path } => {
                let chain = &mut self.entry(id)?.chain;
                let state = chain.save_state(&slot)?;
                write_whole(Path::new(&path), &state)
                    .map_err(|e| format!("The settings could not be saved: {e}"))?;
                chain.saved(&slot);
            }
            Op::LoadState { slot, path } => self.entry(id)?.chain.load_state(&slot, &path)?,
            Op::OpenWindow { slot, title } => self.entry(id)?.chain.open_window(&slot, &title)?,
            Op::CloseWindow { slot } => self.entry(id)?.chain.close_window(&slot)?,
            Op::Status => reply.status = Some(self.entry(id)?.status()),
            Op::Close => {
                self.entry(id)?;
                if let Some(mut entry) = self.chains.remove(&id) {
                    match stop(&mut entry.chain, entry.audio) {
                        Ok(()) => {}
                        // Its plugins are still in use by the stuck thread.
                        Err(_) => std::mem::forget(entry.chain),
                    }
                }
            }
            Op::Quit => {}
        }
        Ok(())
    }

    /// The plugins' timers, and news for the parent.
    fn pump(&mut self, inner: bool) {
        for (&chain, entry) in &mut self.chains {
            entry.chain.follow_windows(inner);
            for event in entry.chain.pump() {
                self.out.line(&Notice { chain, event });
            }
            entry.watch();
            let status = entry.status();
            let plain = |status: &ChainStatus| {
                let mut status = status.clone();
                status.load = 0.0;
                status.slots.iter_mut().for_each(|slot| slot.load = 0.0);
                status
            };
            let moved = (status.load - entry.told.load).abs() > 0.005;
            let due = moved && entry.told_at.elapsed() > Duration::from_secs(1);
            if due || plain(&status) != plain(&entry.told) {
                entry.told = status.clone();
                entry.told_at = Instant::now();
                let event = Event::Status { status };
                self.out.line(&Notice { chain, event });
            }
        }
    }

    /// Orderly if the plugins let us; a watchdog runs already.
    fn quit(&mut self) -> ! {
        for (_, mut entry) in std::mem::take(&mut self.chains) {
            if stop(&mut entry.chain, entry.audio).is_err() {
                std::mem::forget(entry.chain);
            }
        }
        end(0)
    }
}

fn reply(seq: u64, chain: u32) -> Reply {
    Reply {
        seq,
        chain,
        error: None,
        link: None,
        params: None,
        text: None,
        status: None,
    }
}

fn setup(sample_rate: u32, max_block: u32, channels: u16) -> format::Result<Setup> {
    let setup = Setup {
        sample_rate: sample_rate as f64,
        max_block: max_block as usize,
        channels: channels as usize,
    };
    if !(1..=MAX_BLOCK).contains(&setup.max_block)
        || !(1..=MAX_CHAIN_CHANNELS).contains(&setup.channels)
        || !(8_000..=768_000).contains(&sample_rate)
    {
        return Err("Plugins do not work with this rate, block or channel count.".into());
    }
    Ok(setup)
}

fn no_link(e: io::Error) -> String {
    format!("The plugin host could not make its audio connection: {e}")
}

fn open_link(setup: Setup) -> format::Result<(ChainServer, Ringer)> {
    let Setup {
        sample_rate,
        max_block,
        channels,
    } = setup;
    ChainServer::create(sample_rate as u32, max_block as u32, channels as u16).map_err(no_link)
}

/// Get everything back from the audio thread and make the plugins inactive.
fn stop(chain: &mut Chain, audio: Audio) -> format::Result<()> {
    let runner = audio.finish(chain).ok_or("A plugin does not answer.")?;
    chain.stop(runner);
    Ok(())
}

/// The old file stays until the new one is complete on the disk.
fn write_whole(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    let new = path.with_file_name(name);
    let written = File::create(&new).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    let done = written.and_then(|()| std::fs::rename(&new, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done?;
    #[cfg(unix)]
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}
