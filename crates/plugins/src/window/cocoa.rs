use super::{Result, Size, NO_WINDOW};
use crate::objc::{class, selector, send, Id};
use std::ffi::{c_char, CString};

#[repr(C)]
#[derive(Clone, Copy)]
struct Extent {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    extent: Extent,
}

const FIXED: usize = 1 | 2 | 4;
const RESIZABLE: usize = 8;
const BUFFERED: usize = 2;

pub struct Window {
    window: Id,
    view: Id,
}

fn application() -> Id {
    // SAFETY: main thread, no arguments.
    unsafe { send!(class(c"NSApplication"), c"sharedApplication", () -> Id) }
}

fn extent(size: Size) -> Extent {
    Extent {
        width: size.0.into(),
        height: size.1.into(),
    }
}

// SAFETY for this file: main thread only, and the signatures are those of
// NSWindow, NSView and NSString. The window is ours from `open` until `drop`.
impl Window {
    pub fn open(title: &str) -> Result<Self> {
        let title = CString::new(title).unwrap_or_default();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            extent: extent((400, 300)),
        };
        unsafe {
            let window = send!(class(c"NSWindow"), c"alloc", () -> Id);
            let window = send!(
                window,
                c"initWithContentRect:styleMask:backing:defer:",
                (Rect, usize, usize, i8) -> Id,
                rect,
                FIXED | RESIZABLE,
                BUFFERED,
                0
            );
            if window.is_null() {
                return Err(NO_WINDOW.into());
            }
            send!(window, c"setReleasedWhenClosed:", (i8) -> (), 0);
            let text = send!(
                class(c"NSString"),
                c"stringWithUTF8String:",
                (*const c_char) -> Id,
                title.as_ptr()
            );
            if !text.is_null() {
                send!(window, c"setTitle:", (Id) -> (), text);
            }
            let view = send!(window, c"contentView", () -> Id);
            Ok(Self { window, view })
        }
    }

    pub fn parent(&self) -> usize {
        self.view as usize
    }

    /// Sizes are in points; the system scales.
    pub fn scale(&self) -> f64 {
        1.0
    }

    pub fn show(&mut self, size: Size, resizable: bool) {
        if !resizable {
            unsafe { send!(self.window, c"setStyleMask:", (usize) -> (), FIXED) };
        }
        self.resize(size);
        unsafe { send!(self.window, c"center", () -> ()) };
        self.raise();
    }

    pub fn raise(&mut self) {
        unsafe {
            if send!(self.window, c"isMiniaturized", () -> i8) != 0 {
                send!(self.window, c"deminiaturize:", (Id) -> (), std::ptr::null_mut());
            }
            send!(application(), c"activateIgnoringOtherApps:", (i8) -> (), 1);
            send!(self.window, c"makeKeyAndOrderFront:", (Id) -> (), std::ptr::null_mut());
            send!(self.window, c"orderFrontRegardless", () -> ());
        }
    }

    pub fn resize(&mut self, size: Size) {
        unsafe { send!(self.window, c"setContentSize:", (Extent) -> (), extent(size)) };
    }

    /// The event loop has done everything already.
    pub fn look(&mut self) {}

    /// A closed window is only hidden, as it is not released.
    pub fn closed(&self) -> bool {
        unsafe {
            send!(self.window, c"isVisible", () -> i8) == 0
                && send!(self.window, c"isMiniaturized", () -> i8) == 0
                && send!(application(), c"isHidden", () -> i8) == 0
        }
    }

    pub fn size(&self) -> Size {
        #[cfg(not(target_arch = "x86_64"))]
        use crate::objc::objc_msgSend as send_rect;
        #[cfg(target_arch = "x86_64")]
        use crate::objc::objc_msgSend_stret as send_rect;
        let rect = unsafe {
            let frame: unsafe extern "C" fn(Id, Id) -> Rect =
                std::mem::transmute(send_rect as unsafe extern "C" fn());
            frame(self.view, selector(c"frame"))
        };
        let side = |length: f64| length.round().max(1.0) as u32;
        (side(rect.extent.width), side(rect.extent.height))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            send!(self.window, c"close", () -> ());
            send!(self.window, c"release", () -> ());
        }
    }
}
