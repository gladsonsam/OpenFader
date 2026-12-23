//! The event loop of the main thread. Plugins rely on it for their timers and
//! messages even while no window is open.
use std::time::Duration;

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
    use windows_sys::Win32::{
        System::{
            Ole::OleInitialize,
            Threading::{CreateEventW, SetEvent},
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
            MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
        },
    };

    pub struct EventLoop {
        poked: Arc<Handle>,
    }

    /// Ends a wait early, from any thread.
    pub struct Poker(Arc<Handle>);

    impl EventLoop {
        pub fn new() -> io::Result<(Self, Poker)> {
            // SAFETY: called on the main thread; a null name makes an event of
            // this process.
            let event = unsafe {
                OleInitialize(std::ptr::null());
                CreateEventW(std::ptr::null(), 0, 0, std::ptr::null())
            };
            let poked = Arc::new(Handle::new(event)?);
            let poker = Poker(poked.clone());
            Ok((Self { poked }, poker))
        }

        /// Handle events until poked or for `limit` at most.
        pub fn wait(&mut self, limit: Duration) {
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
    use core_foundation_sys::{
        date::CFAbsoluteTimeGetCurrent,
        runloop::{kCFRunLoopDefaultMode, CFRunLoopRunInMode},
    };
    use std::{
        ffi::{c_char, c_void, CStr},
        io,
    };

    type Id = *mut c_void;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Id;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    fn class(name: &CStr) -> Id {
        // SAFETY: a valid C string.
        unsafe { objc_getClass(name.as_ptr()) }
    }

    fn selector(name: &CStr) -> Id {
        // SAFETY: a valid C string.
        unsafe { sel_registerName(name.as_ptr()) }
    }

    /// `objc_msgSend` has to be called with the exact type of the method.
    macro_rules! send {
        ($to:expr, $name:literal, ($($kind:ty),*) -> $result:ty $(, $value:expr)*) => {{
            let call: unsafe extern "C" fn(Id, Id $(, $kind)*) -> $result =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            call($to, selector($name) $(, $value)*)
        }};
    }

    pub struct EventLoop {
        application: Id,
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
            Ok((Self { application }, Poker))
        }

        /// Handle events for `limit`, 10 ms at most.
        pub fn wait(&mut self, limit: Duration) {
            let limit = limit.min(Duration::from_millis(10));
            // SAFETY: main thread, matching signatures; objects made in here
            // are released with the pool.
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let until = CFAbsoluteTimeGetCurrent() + limit.as_secs_f64();
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, limit.as_secs_f64(), 0);
                loop {
                    let event = send!(
                        self.application,
                        c"nextEventMatchingMask:untilDate:inMode:dequeue:",
                        (usize, Id, Id, i8) -> Id,
                        usize::MAX,
                        std::ptr::null_mut(),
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
                objc_autoreleasePoolPop(pool);
            }
        }
    }

    impl Poker {
        pub fn poke(&self) {}
    }
}

pub use system::*;
