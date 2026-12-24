//! Keeps the computer from going to sleep by itself while audio runs, also
//! when the window is closed or a phone started the recording. The screen may
//! turn off. Where the system offers no way, nothing changes.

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
    // the recorder worker never leaves its thread.
    if unsafe { SetThreadExecutionState(CONTINUOUS | flags) } == 0 {
        eprintln!("the computer may go to sleep while audio runs");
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
                "--why=Audio is running",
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
            eprintln!("the computer may go to sleep while audio runs: {e}");
        }
        Self { child: child.ok() }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    pub(crate) fn hold() -> Self {
        Self {}
    }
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
