//! An X11 window. The library is loaded while running, so the plugin host also
//! starts where it is missing.
use super::{Result, Size, NO_WINDOW};
use std::{
    ffi::{c_int, c_long, c_uchar, c_ulong, CStr, CString},
    io::Write,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        Once,
    },
};
use x11_dl::xlib::{
    ClientMessage, ConfigureNotify, Display, FocusChangeMask, FocusIn, NotifyInferior, PMaxSize,
    PMinSize, PropModeReplace, RevertToParent, StructureNotifyMask, XClientMessageEvent,
    XConfigureEvent, XErrorEvent, XEvent, XFocusChangeEvent, XSizeHints, Xlib, XA_ATOM,
};

pub struct Window {
    x: Xlib,
    display: *mut Display,
    window: c_ulong,
    delete: c_ulong,
    size: Size,
    closed: bool,
    resizable: bool,
}

/// Notes the first errors and goes on. Called on the thread that uses the
/// connection, where no other request may be made.
unsafe extern "C" fn note(_: *mut Display, error: *mut XErrorEvent) -> c_int {
    static NOTED: AtomicU32 = AtomicU32::new(0);
    if NOTED.load(Relaxed) < 10 {
        NOTED.fetch_add(1, Relaxed);
        // SAFETY: the library passes a valid event.
        let error = unsafe { &*error };
        let _ = writeln!(
            std::io::stderr(),
            "X error {} of request {}.{}, resource {:#x}",
            error.error_code,
            error.request_code,
            error.minor_code,
            error.resourceid
        );
    }
    0
}

/// The library's own handler ends the process at any error, and the sound with
/// it. There is one handler for all plugins of the process, and one that a
/// plugin has left may be gone with it. Without the library nothing is done.
pub fn catch_errors() {
    if let Ok(x) = Xlib::open() {
        // SAFETY: main thread; `note` stays valid. The threads come first, as
        // the library demands.
        unsafe {
            static THREADS: Once = Once::new();
            THREADS.call_once(|| {
                (x.XInitThreads)();
            });
            (x.XSetErrorHandler)(Some(note));
        }
    }
}

// SAFETY for this file: main thread only. `display` and `window` are valid
// from `open` until `drop`; names end with a zero, all structures are ours.
impl Window {
    pub fn open(title: &str) -> Result<Self> {
        let x = Xlib::open().map_err(|_| NO_WINDOW.to_owned())?;
        let title = CString::new(title).unwrap_or_default();
        catch_errors();
        unsafe {
            let display = (x.XOpenDisplay)(null());
            if display.is_null() {
                return Err(NO_WINDOW.into());
            }
            let root = (x.XDefaultRootWindow)(display);
            let size = (400, 300);
            let window = (x.XCreateSimpleWindow)(display, root, 0, 0, size.0, size.1, 0, 0, 0);
            let atom = |name: &CStr| (x.XInternAtom)(display, name.as_ptr(), 0);
            let mut delete = atom(c"WM_DELETE_WINDOW");
            (x.XSelectInput)(display, window, StructureNotifyMask | FocusChangeMask);
            (x.XSetWMProtocols)(display, window, &mut delete, 1);
            (x.XStoreName)(display, window, title.as_ptr());
            let text = title.as_bytes();
            (x.XChangeProperty)(
                display,
                window,
                atom(c"_NET_WM_NAME"),
                atom(c"UTF8_STRING"),
                8,
                PropModeReplace,
                text.as_ptr(),
                text.len() as c_int,
            );
            // Tiling window managers leave dialogs at their own size.
            let kind = atom(c"_NET_WM_WINDOW_TYPE_DIALOG");
            (x.XChangeProperty)(
                display,
                window,
                atom(c"_NET_WM_WINDOW_TYPE"),
                XA_ATOM,
                32,
                PropModeReplace,
                (&raw const kind).cast::<c_uchar>(),
                1,
            );
            // The plugin looks for the window over its own connection.
            (x.XSync)(display, 0);
            Ok(Self {
                x,
                display,
                window,
                delete,
                size,
                closed: false,
                resizable: false,
            })
        }
    }

    pub fn parent(&self) -> usize {
        self.window as usize
    }

    pub fn scale(&self) -> f64 {
        let text = unsafe {
            let value = (self.x.XGetDefault)(self.display, c"Xft".as_ptr(), c"dpi".as_ptr());
            if value.is_null() {
                return 1.0;
            }
            CStr::from_ptr(value).to_string_lossy()
        };
        let dots = text.trim().parse::<f64>().unwrap_or(96.0);
        (dots / 96.0).clamp(1.0, 4.0)
    }

    pub fn show(&mut self, size: Size, resizable: bool) {
        self.resizable = resizable;
        self.resize(size);
        self.raise();
    }

    pub fn raise(&mut self) {
        unsafe {
            (self.x.XMapRaised)(self.display, self.window);
            (self.x.XFlush)(self.display);
        }
    }

    pub fn resize(&mut self, size: Size) {
        self.size = size;
        let (width, height) = (size.0 as c_int, size.1 as c_int);
        unsafe {
            let mut hints: XSizeHints = std::mem::zeroed();
            if !self.resizable {
                hints.flags = PMinSize | PMaxSize;
                (hints.min_width, hints.min_height) = (width, height);
                (hints.max_width, hints.max_height) = (width, height);
            }
            (self.x.XSetWMNormalHints)(self.display, self.window, &mut hints);
            (self.x.XResizeWindow)(self.display, self.window, size.0, size.1);
            (self.x.XFlush)(self.display);
        }
    }

    /// Take what happened since the last look.
    #[allow(non_upper_case_globals)]
    pub fn look(&mut self) {
        unsafe {
            // A flood of events must not keep requests waiting.
            for _ in 0..200 {
                if (self.x.XPending)(self.display) <= 0 {
                    break;
                }
                let mut event: XEvent = std::mem::zeroed();
                (self.x.XNextEvent)(self.display, &mut event);
                match event.get_type() {
                    ConfigureNotify => {
                        let event = XConfigureEvent::from(event);
                        if event.window == self.window {
                            self.size = (event.width.max(1) as u32, event.height.max(1) as u32);
                        }
                    }
                    ClientMessage => {
                        let event = XClientMessageEvent::from(event);
                        let delete = self.delete as c_long;
                        self.closed |= event.format == 32 && event.data.get_long(0) == delete;
                    }
                    FocusIn if XFocusChangeEvent::from(event).detail != NotifyInferior => {
                        self.focus_view();
                    }
                    _ => {}
                }
            }
        }
    }

    /// The keyboard belongs to the plugin's view.
    fn focus_view(&self) {
        unsafe {
            let (mut root, mut parent, mut count) = (0, 0, 0);
            let mut children = null_mut();
            let found = (self.x.XQueryTree)(
                self.display,
                self.window,
                &mut root,
                &mut parent,
                &mut children,
                &mut count,
            );
            if found != 0 && !children.is_null() {
                if count > 0 {
                    (self.x.XSetInputFocus)(self.display, *children, RevertToParent, 0);
                }
                (self.x.XFree)(children.cast());
            }
            (self.x.XFlush)(self.display);
        }
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn size(&self) -> Size {
        self.size
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // The plugin may have changed it while its view closed.
        catch_errors();
        unsafe {
            (self.x.XDestroyWindow)(self.display, self.window);
            (self.x.XCloseDisplay)(self.display);
        }
    }
}
