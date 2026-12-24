//! Keeps the computer from going to sleep by itself while audio runs or other
//! devices mix through it, also when the window is closed or a phone started
//! the recording. The screen may turn off. Where the system offers no way,
//! nothing changes.

use std::{
    sync::{mpsc, Arc, Weak},
    time::Duration,
};

use openfader_engine::Engine;

use crate::RemoteHost;

pub(crate) struct Awake {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    child: Option<std::process::Child>,
}

#[cfg(windows)]
fn execution_state(flags: u32) {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const CONTINUOUS: u32 = 0x8000_0000;
    // SAFETY: the call takes flags only. It holds for the calling thread, and
    // everything that holds it stays on one thread.
    if unsafe { SetThreadExecutionState(CONTINUOUS | flags) } == 0 {
        eprintln!("the computer may go to sleep while it is in use");
    }
}

impl Awake {
    #[cfg(windows)]
    pub(crate) fn hold() -> Self {
        const SYSTEM_REQUIRED: u32 = 1;
        execution_state(SYSTEM_REQUIRED);
        Self {}
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn hold() -> Self {
        use std::process::{Command, Stdio};
        // Both end by themselves when this program does.
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = Command::new("/usr/bin/caffeinate");
            command.args(["-i", "-w", &std::process::id().to_string()]);
            command
        };
        #[cfg(target_os = "linux")]
        let mut command = {
            let mut command = Command::new("systemd-inhibit");
            command.args([
                "--what=idle:sleep",
                "--who=OpenFader",
                "--why=The mixer or audio is in use",
                "--mode=block",
                "cat",
            ]);
            command
        };
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = &child {
            eprintln!("the computer may go to sleep while it is in use: {e}");
        }
        Self { child: child.ok() }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    pub(crate) fn hold() -> Self {
        Self {}
    }
}

/// Watches whether other devices mix through this computer. It ends when the
/// returned sender is dropped.
pub(crate) fn watch(engine: &Arc<Engine>, remote: &Arc<RemoteHost>) -> mpsc::Sender<()> {
    const LOOK: Duration = Duration::from_secs(5);
    let (stay, ended) = mpsc::channel::<()>();
    let (engine, remote) = (Arc::downgrade(engine), Arc::downgrade(remote));
    let in_use = move || {
        let both = Weak::upgrade(&engine).zip(Weak::upgrade(&remote));
        both.is_some_and(|(engine, remote)| remote.access.in_use() && engine.uses_mixer())
    };
    let started = std::thread::Builder::new()
        .name("openfader-awake".into())
        .spawn(move || {
            let mut awake: Option<Awake> = None;
            while ended.recv_timeout(LOOK) == Err(mpsc::RecvTimeoutError::Timeout) {
                if in_use() {
                    awake.get_or_insert_with(Awake::hold);
                } else {
                    awake = None;
                }
            }
        });
    if let Err(e) = started {
        eprintln!("the computer may go to sleep while it is in use: {e}");
    }
    stay
}

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(windows)]
        execution_state(0);
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(child) = &mut self.child {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
