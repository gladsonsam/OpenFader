//! The event loop of the main thread. Plugins rely on it for their timers and
//! messages even while no window is open.
use std::time::Duration;

/// How often the host looks after its work while a plugin or the system runs
/// an event loop of its own: a menu is open, or the user drags a window.
#[cfg(any(windows, target_os = "macos"))]
const INNER: Duration = Duration::from_millis(20);
/// The same while no window of ours is open. Plugins show dialogs then too.
#[cfg(any(windows, target_os = "macos"))]
const INNER_CALM: Duration = Duration::from_millis(250);

/// Work for that time, and when our own loop was last seen.
#[cfg(any(windows, target_os = "macos"))]
mod inner {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::{Duration, Instant},
    };

    thread_local! {
        static WORK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
        static SEEN: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    pub fn set(work: impl Fn() + 'static) {
        WORK.set(Some(Rc::new(work)));
    }

    pub fn seen() {
        SEEN.set(Some(Instant::now()));
    }

    /// Called by a timer that also runs in other event loops.
    pub fn tick() {
        let late = SEEN
            .get()
            .is_some_and(|at| at.elapsed() > Duration::from_millis(60));
        if late {
            let work = WORK.with_borrow(Clone::clone);
            if let Some(work) = work {
                work();
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use super::*;
    use std::{
        io::{self, PipeReader, PipeWriter, Read, Write},
        os::fd::AsRawFd,
    };

    pub struct EventLoop {
        poked: PipeReader,
    }

    /// Ends a wait early, from any thread.
    pub struct Poker(PipeWriter);

    impl EventLoop {
        pub fn new() -> io::Result<(Self, Poker)> {
            let (poked, poker) = io::pipe()?;
            Ok((Self { poked }, Poker(poker)))
        }

        /// Nothing here runs an event loop of its own.
        pub fn while_inner(&self, _work: impl Fn() + 'static) {}

        pub fn set_windows(&mut self, _open: bool) {}

        /// Handle events until poked or for `limit` at most.
        pub fn wait(&mut self, limit: Duration) {
            let mut fd = libc::pollfd {
                fd: self.poked.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid entry.
            let count = unsafe { libc::poll(&mut fd, 1, limit.as_millis() as libc::c_int) };
            if count > 0 {
                let _ = self.poked.read(&mut [0; 256]);
            }
        }
    }

    pub fn with_pool<T>(run: impl FnOnce() -> T) -> T {
        run()
    }

    impl Poker {
        pub fn poke(&self) {
            let _ = (&self.0).write(&[1]);
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use crate::wake::Handle;
    use std::{io, sync::Arc};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::{
        System::{
            Ole::OleInitialize,
            Threading::{CreateEventW, SetEvent},
        },
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::{
                DispatchMessageW, KillTimer, MsgWaitForMultipleObjectsEx, PeekMessageW, SetTimer,
                TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
            },
        },
    };

    pub struct EventLoop {
        poked: Arc<Handle>,
        timer: usize,
        /// Whether the timer runs at the pace for open windows.
        windows: bool,
    }

    unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
        inner::tick();
    }

    /// Ends a wait early, from any thread.
    pub struct Poker(Arc<Handle>);

    impl EventLoop {
        pub fn new() -> io::Result<(Self, Poker)> {
            // SAFETY: called on the main thread; a null name makes an event of
            // this process.
            let event = unsafe {
                // Before the first window, or plugins are drawn blurred.
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                OleInitialize(std::ptr::null());
                CreateEventW(std::ptr::null(), 0, 0, std::ptr::null())
            };
            let poked = Arc::new(Handle::new(event)?);
            let poker = Poker(poked.clone());
            let events = Self {
                poked,
                timer: 0,
                windows: false,
            };
            Ok((events, poker))
        }

        /// `work` runs on this thread now and then while another event loop
        /// keeps [`EventLoop::wait`] from being called.
        pub fn while_inner(&self, work: impl Fn() + 'static) {
            inner::set(work);
        }

        /// Our own windows need more attention than a plugin's dialog.
        pub fn set_windows(&mut self, open: bool) {
            if self.timer != 0 && open == self.windows {
                return;
            }
            self.windows = open;
            let period = if open { INNER } else { INNER_CALM };
            // SAFETY: a timer of this thread without a window.
            unsafe {
                if self.timer != 0 {
                    KillTimer(std::ptr::null_mut(), self.timer);
                }
                let period = period.as_millis() as u32;
                self.timer = SetTimer(std::ptr::null_mut(), 0, period, Some(tick));
            }
        }

        /// Handle events until poked or for `limit` at most.
        pub fn wait(&mut self, limit: Duration) {
            inner::seen();
            let handle = self.poked.raw();
            // SAFETY: one valid handle, and a message structure of our own.
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    1,
                    &handle,
                    limit.as_millis() as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                let mut message: MSG = std::mem::zeroed();
                // A flood of messages must not keep requests waiting.
                for _ in 0..200 {
                    if PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 {
                        break;
                    }
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }

    pub fn with_pool<T>(run: impl FnOnce() -> T) -> T {
        run()
    }

    impl Poker {
        pub fn poke(&self) {
            // SAFETY: a valid event.
            unsafe { SetEvent(self.0.raw()) };
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use crate::objc::{class, send, Id};
    use core_foundation_sys::{
        base::CFRelease,
        date::CFAbsoluteTimeGetCurrent,
        runloop::{
            kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFRunLoopAddTimer, CFRunLoopGetMain,
            CFRunLoopRunInMode, CFRunLoopTimerCreate, CFRunLoopTimerInvalidate, CFRunLoopTimerRef,
        },
    };
    use std::{ffi::c_void, io, ptr::null_mut};

    pub use crate::objc::with_pool;

    pub struct EventLoop {
        application: Id,
        timer: Option<CFRunLoopTimerRef>,
        /// Whether the timer runs at the pace for open windows.
        windows: bool,
    }

    extern "C" fn tick(_: CFRunLoopTimerRef, _: *mut c_void) {
        inner::tick();
    }

    /// Requests are seen within one round of the loop, so there is nothing to
    /// do.
    pub struct Poker;

    impl EventLoop {
        pub fn new() -> io::Result<(Self, Poker)> {
            // SAFETY: called on the main thread; the signatures are those of
            // NSApplication.
            let application = unsafe {
                let application = send!(class(c"NSApplication"), c"sharedApplication", () -> Id);
                // Windows, but no icon in the dock.
                send!(application, c"setActivationPolicy:", (isize) -> i8, 1);
                send!(application, c"finishLaunching", () -> ());
                application
            };
            let events = Self {
                application,
                timer: None,
                windows: false,
            };
            Ok((events, Poker))
        }

        /// `work` runs on this thread now and then while another event loop
        /// keeps [`EventLoop::wait`] from being called.
        pub fn while_inner(&self, work: impl Fn() + 'static) {
            inner::set(work);
        }

        /// Our own windows need more attention than a plugin's dialog.
        pub fn set_windows(&mut self, open: bool) {
            if self.timer.is_some() && open == self.windows {
                return;
            }
            self.windows = open;
            let period = if open { INNER } else { INNER_CALM }.as_secs_f64();
            // SAFETY: main thread; the run loop keeps the timer until it is
            // made invalid, which happens once.
            unsafe {
                if let Some(timer) = self.timer.take() {
                    CFRunLoopTimerInvalidate(timer);
                    CFRelease(timer as *const c_void);
                }
                let first = CFAbsoluteTimeGetCurrent() + period;
                let timer =
                    CFRunLoopTimerCreate(std::ptr::null(), first, period, 0, 0, tick, null_mut());
                if !timer.is_null() {
                    CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
                    self.timer = Some(timer);
                }
            }
        }

        /// Handle events for `limit`, 30 ms at most: requests wait until then.
        pub fn wait(&mut self, limit: Duration) {
            inner::seen();
            let limit = limit.min(Duration::from_millis(30));
            // SAFETY: main thread, matching signatures.
            with_pool(|| unsafe {
                let until = CFAbsoluteTimeGetCurrent() + limit.as_secs_f64();
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, limit.as_secs_f64(), 0);
                loop {
                    let event = send!(
                        self.application,
                        c"nextEventMatchingMask:untilDate:inMode:dequeue:",
                        (usize, Id, Id, i8) -> Id,
                        usize::MAX,
                        null_mut(),
                        kCFRunLoopDefaultMode as Id,
                        1
                    );
                    if event.is_null() {
                        break;
                    }
                    send!(self.application, c"sendEvent:", (Id) -> (), event);
                    if CFAbsoluteTimeGetCurrent() > until + 0.05 {
                        break;
                    }
                }
            });
        }
    }

    impl Poker {
        pub fn poke(&self) {}
    }
}

pub use system::*;
