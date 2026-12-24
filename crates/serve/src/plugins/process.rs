//! The plugin host processes: one line of JSON for each request, reply and
//! notice. Nothing in here waits for a plugin.
use openfader_plugins::{
    dialog,
    protocol::{Busy, Notice, Op, Reply, Request},
};
use std::{
    cell::Cell,
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const LONGEST_LINE: u64 = 64 << 20;
/// Without another request a host is asked this often whether it is there.
const QUIET: Duration = Duration::from_secs(5);
/// A request may wait this long for a person to answer a plugin's dialog.
const DIALOG: Duration = Duration::from_secs(600);
/// Before that a window is not asked for: plugins show pictures while they load.
const DIALOG_AFTER: Duration = Duration::from_secs(3);
/// How long the answer holds.
const LOOK: Duration = Duration::from_secs(1);
/// Time to end after it was asked to, a bit more than the host allows itself.
pub const TO_QUIT: Duration = Duration::from_secs(3);

/// Beside our own program, like the capture helper.
pub fn find_program() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "openfader-plugin-host.exe"
    } else {
        "openfader-plugin-host"
    };
    std::env::var_os("OPENFADER_PLUGIN_HOST")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::current_exe().ok()?.with_file_name(name)))
        .filter(|path| path.is_file())
}

pub enum Said {
    Reply(Box<Reply>),
    Notice(Notice),
    /// It ended, or said something that is no line of ours.
    Gone,
}

struct Waiting<T> {
    seq: u64,
    what: T,
    limit: Duration,
}

/// One process. `T` is what the caller wants to remember about a request.
pub struct Host<T> {
    child: Child,
    /// Towards the thread that writes: a host that does not read must not
    /// stop us. Without it the host's stdin closes.
    lines: Option<mpsc::Sender<Vec<u8>>>,
    seq: u64,
    waiting: VecDeque<Waiting<T>>,
    /// The last sign of life, or when the oldest request got its turn.
    since: Cell<Instant>,
    /// The same without the time that a plugin's dialog was open.
    turn: Instant,
    /// The host said that a dialog keeps it waiting.
    busy: Arc<AtomicBool>,
    /// Whether it shows a window that waits for a person, and since when we know.
    dialog: Cell<(Instant, bool)>,
    /// It was asked to end.
    ending: Option<Instant>,
}

impl<T> Host<T> {
    /// `tell` is called from a thread of its own for everything the host says.
    pub fn start(program: &Path, tell: impl Fn(Said) + Send + 'static) -> io::Result<Self> {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
        );
        let mut child = command.spawn()?;
        let (lines, to_write) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let threads = match (child.stdin.take(), child.stdout.take()) {
            (Some(input), Some(output)) => threads(input, to_write, output, busy.clone(), tell),
            _ => Err(io::Error::other("no connection to the plugin host")),
        };
        if let Err(e) = threads {
            kill(&mut child);
            return Err(e);
        }
        Ok(Self {
            child,
            lines: Some(lines),
            seq: 0,
            waiting: VecDeque::new(),
            since: Cell::new(Instant::now()),
            turn: Instant::now(),
            busy,
            dialog: Cell::new((Instant::now(), false)),
            ending: None,
        })
    }

    fn next_turn(&mut self) {
        self.turn = Instant::now();
        self.since.set(self.turn);
    }

    /// Requests are answered in order.
    pub fn ask(&mut self, chain: u32, op: Op, what: T) {
        self.seq += 1;
        // Loading a large plugin for the first time can take very long.
        let limit = Duration::from_secs(match op {
            Op::SetChain { ref slots } => 60 + 30 * slots.len().max(1) as u64,
            Op::LoadState { .. } | Op::OpenWindow { .. } => 30,
            Op::SaveState { .. } | Op::Reopen { .. } | Op::SetBypass { .. } => 20,
            _ => 10,
        });
        let request = Request {
            seq: self.seq,
            chain,
            op,
        };
        if self.waiting.is_empty() {
            self.next_turn();
        }
        self.waiting.push_back(Waiting {
            seq: self.seq,
            what,
            limit,
        });
        // A line that cannot be sent shows as a missing answer.
        if let (Ok(mut line), Some(lines)) = (serde_json::to_vec(&request), &self.lines) {
            line.push(b'\n');
            let _ = lines.send(line);
        }
    }

    /// The request that belongs to a reply. `None` when it is not the next one.
    pub fn answered(&mut self, seq: u64) -> Option<T> {
        self.next_turn();
        let next = self.waiting.front()?.seq == seq;
        next.then(|| self.waiting.pop_front())?
            .map(|waiting| waiting.what)
    }

    pub fn heard(&mut self) {
        if self.waiting.is_empty() {
            self.next_turn();
        }
    }

    pub fn is_quiet(&self) -> bool {
        self.waiting.is_empty() && self.ending.is_none() && self.since.get().elapsed() > QUIET
    }

    /// It has not answered in time, or has not ended in time.
    pub fn is_stuck(&self) -> bool {
        match self.ending {
            Some(since) => since.elapsed() > TO_QUIT,
            None => {
                let Some(first) = self.waiting.front() else {
                    return false;
                };
                let late = self.since.get().elapsed() > first.limit;
                let person = self.busy.swap(false, Relaxed) | self.shows_dialog();
                if person && self.turn.elapsed() < DIALOG {
                    // The time counts from when the dialog is gone.
                    self.since.set(Instant::now());
                    return false;
                }
                late
            }
        }
    }

    /// A request waits for a person, such as at the question for a licence.
    pub fn shows_dialog(&self) -> bool {
        if self.waiting.is_empty() || self.turn.elapsed() < DIALOG_AFTER {
            return false;
        }
        let (at, known) = self.dialog.get();
        // What was seen during an earlier request says nothing.
        let known = (at > self.turn).then_some(known);
        if let Some(known) = known.filter(|_| at.elapsed() < LOOK) {
            return known;
        }
        let shown = dialog::shown(self.child.id(), known != Some(true));
        self.dialog.set((Instant::now(), shown));
        shown
    }

    pub fn is_ending(&self) -> bool {
        self.ending.is_some()
    }

    /// Ask it to end after everything it was asked before.
    pub fn quit(&mut self, what: T) {
        if self.ending.is_none() {
            self.ask(0, Op::Quit, what);
            self.lines = None;
            self.ending = Some(Instant::now());
        }
    }

    /// End it now. Returns the requests that get no answer any more.
    pub fn end(mut self) -> Vec<T> {
        kill(&mut self.child);
        let waiting = std::mem::take(&mut self.waiting);
        waiting.into_iter().map(|waiting| waiting.what).collect()
    }
}

/// Also when the service itself fails.
impl<T> Drop for Host<T> {
    fn drop(&mut self) {
        kill(&mut self.child);
    }
}

/// End the process and what it started.
fn kill(child: &mut Child) {
    if matches!(child.try_wait(), Ok(None)) {
        #[cfg(unix)]
        // SAFETY: the child leads its own group and was not waited for, so the
        // number is still its own.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn threads(
    mut input: ChildStdin,
    to_write: mpsc::Receiver<Vec<u8>>,
    output: ChildStdout,
    busy: Arc<AtomicBool>,
    tell: impl Fn(Said) + Send + 'static,
) -> io::Result<()> {
    let thread = |name: &str| std::thread::Builder::new().name(name.into());
    thread("plugin-write").spawn(move || {
        for line in to_write {
            if input.write_all(&line).is_err() {
                return;
            }
        }
    })?;
    thread("plugin-read").spawn(move || {
        let mut output = BufReader::new(output);
        while let Some(said) = read(&mut output, &busy) {
            tell(said);
        }
        tell(Said::Gone);
    })?;
    Ok(())
}

fn read(output: &mut impl BufRead, busy: &AtomicBool) -> Option<Said> {
    loop {
        let mut line = Vec::new();
        let mut limited = output.by_ref().take(LONGEST_LINE);
        limited.read_until(b'\n', &mut line).ok()?;
        if line.last() != Some(&b'\n') {
            return None;
        }
        if let Ok(said) = serde_json::from_slice::<Busy>(&line) {
            busy.store(said.busy, Relaxed);
            continue;
        }
        // Only notices have an event.
        return match serde_json::from_slice::<Notice>(&line) {
            Ok(notice) => Some(Said::Notice(notice)),
            Err(_) => {
                let reply = serde_json::from_slice(&line).ok()?;
                Some(Said::Reply(Box::new(reply)))
            }
        };
    }
}
