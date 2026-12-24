//! The plugin host processes: one line of JSON for each request, reply and
//! notice. Nothing in here waits for a plugin.
use openfader_plugins::protocol::{Notice, Op, Reply, Request};
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const LONGEST_LINE: u64 = 64 << 20;
/// Without another request a host is asked this often whether it is there.
const QUIET: Duration = Duration::from_secs(5);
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
    since: Instant,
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
        let threads = match (child.stdin.take(), child.stdout.take()) {
            (Some(input), Some(output)) => threads(input, to_write, output, tell),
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
            since: Instant::now(),
            ending: None,
        })
    }

    /// Requests are answered in order.
    pub fn ask(&mut self, chain: u32, op: Op, what: T) {
        self.seq += 1;
        // Loading a large plugin for the first time can take very long.
        let limit = Duration::from_secs(match op {
            Op::SetChain { .. } => 90,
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
            self.since = Instant::now();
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
        self.since = Instant::now();
        let next = self.waiting.front()?.seq == seq;
        next.then(|| self.waiting.pop_front())?
            .map(|waiting| waiting.what)
    }

    pub fn heard(&mut self) {
        if self.waiting.is_empty() {
            self.since = Instant::now();
        }
    }

    pub fn is_quiet(&self) -> bool {
        self.waiting.is_empty() && self.ending.is_none() && self.since.elapsed() > QUIET
    }

    /// It has not answered in time, or has not ended in time.
    pub fn is_stuck(&self) -> bool {
        match self.ending {
            Some(since) => since.elapsed() > TO_QUIT,
            None => {
                let first = self.waiting.front();
                first.is_some_and(|first| self.since.elapsed() > first.limit)
            }
        }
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
        while let Some(said) = read(&mut output) {
            tell(said);
        }
        tell(Said::Gone);
    })?;
    Ok(())
}

fn read(output: &mut impl BufRead) -> Option<Said> {
    let mut line = Vec::new();
    let mut limited = output.take(LONGEST_LINE);
    limited.read_until(b'\n', &mut line).ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    // Only notices have an event.
    match serde_json::from_slice::<Notice>(&line) {
        Ok(notice) => Some(Said::Notice(notice)),
        Err(_) => {
            let reply = serde_json::from_slice(&line).ok()?;
            Some(Said::Reply(Box::new(reply)))
        }
    }
}
