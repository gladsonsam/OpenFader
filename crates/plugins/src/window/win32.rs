use super::{Result, Size, NO_WINDOW};
use crate::{dialog::CLASS, wake::wide};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{GetStockObject, BLACK_BRUSH},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, GetWindowLongPtrW, IsIconic,
            LoadCursorW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
            ShowWindow, CW_USEDEFAULT, GWLP_USERDATA, GWL_STYLE, GW_CHILD, HWND_NOTOPMOST,
            HWND_TOPMOST, IDC_ARROW, SIZE_MINIMIZED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_RESTORE, WM_CLOSE, WM_DPICHANGED,
            WM_SETFOCUS, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_MAXIMIZEBOX,
            WS_OVERLAPPEDWINDOW, WS_THICKFRAME,
        },
    },
};

/// Written by the window procedure.
struct Seen {
    closed: Cell<bool>,
    size: Cell<Size>,
}

pub struct Window {
    handle: HWND,
    seen: Rc<Seen>,
}

// SAFETY for this file: main thread only. The handle is valid from `open`
// until `drop`; `Seen` stays at its place for as long, and the window forgets
// it before it goes.
unsafe extern "system" fn procedure(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let seen = GetWindowLongPtrW(handle, GWLP_USERDATA) as *const Seen;
        if let Some(seen) = seen.as_ref() {
            match message {
                // The view has to go first.
                WM_CLOSE => {
                    seen.closed.set(true);
                    return 0;
                }
                WM_SIZE if wparam != SIZE_MINIMIZED as usize => {
                    let side = |bits: isize| (bits as u32 & 0xffff).max(1);
                    seen.size.set((side(lparam), side(lparam >> 16)));
                }
                // On a screen with another scale; the system proposes a place.
                WM_DPICHANGED => {
                    if let Some(place) = (lparam as *const RECT).as_ref() {
                        let (width, height) = (place.right - place.left, place.bottom - place.top);
                        let how = SWP_NOZORDER | SWP_NOACTIVATE;
                        let (x, y) = (place.left, place.top);
                        SetWindowPos(handle, null_mut(), x, y, width, height, how);
                    }
                    return 0;
                }
                WM_SETFOCUS => {
                    let view = GetWindow(handle, GW_CHILD);
                    if !view.is_null() {
                        SetFocus(view);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        DefWindowProcW(handle, message, wparam, lparam)
    }
}

impl Window {
    pub fn open(title: &str) -> Result<Self> {
        let (class, title) = (wide(CLASS), wide(title));
        let seen = Rc::new(Seen {
            closed: Cell::new(false),
            size: Cell::new((400, 300)),
        });
        unsafe {
            let program = GetModuleHandleW(null());
            // Fails when it exists already, which is fine.
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(procedure),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: program,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: GetStockObject(BLACK_BRUSH),
                lpszMenuName: null(),
                lpszClassName: class.as_ptr(),
                hIconSm: null_mut(),
            });
            let handle = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                400,
                300,
                null_mut(),
                null_mut(),
                program,
                null(),
            );
            if handle.is_null() {
                return Err(NO_WINDOW.into());
            }
            SetWindowLongPtrW(handle, GWLP_USERDATA, Rc::as_ptr(&seen) as isize);
            Ok(Self { handle, seen })
        }
    }

    pub fn parent(&self) -> usize {
        self.handle as usize
    }

    fn dpi(&self) -> u32 {
        match unsafe { GetDpiForWindow(self.handle) } {
            0 => 96,
            dpi => dpi,
        }
    }

    pub fn scale(&self) -> f64 {
        f64::from(self.dpi()) / 96.0
    }

    pub fn show(&mut self, size: Size, resizable: bool) {
        if !resizable {
            let fixed = !(WS_THICKFRAME | WS_MAXIMIZEBOX) as isize;
            unsafe {
                let style = GetWindowLongPtrW(self.handle, GWL_STYLE);
                SetWindowLongPtrW(self.handle, GWL_STYLE, style & fixed);
            }
        }
        self.resize(size);
        self.raise();
    }

    pub fn raise(&mut self) {
        let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        unsafe {
            if IsIconic(self.handle) != 0 {
                ShowWindow(self.handle, SW_RESTORE);
            }
            // The user is in another process, so the system may refuse the
            // focus. This brings the window to the front all the same.
            SetWindowPos(self.handle, HWND_TOPMOST, 0, 0, 0, 0, stay);
            SetWindowPos(self.handle, HWND_NOTOPMOST, 0, 0, 0, 0, stay);
            SetForegroundWindow(self.handle);
        }
    }

    pub fn resize(&mut self, size: Size) {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: size.0 as i32,
            bottom: size.1 as i32,
        };
        let how = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        unsafe {
            let style = GetWindowLongPtrW(self.handle, GWL_STYLE) as u32;
            AdjustWindowRectExForDpi(&mut rect, style, 0, 0, self.dpi());
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            SetWindowPos(self.handle, null_mut(), 0, 0, width, height, how);
        }
    }

    /// The event loop has told everything already.
    pub fn look(&mut self) {}

    pub fn closed(&self) -> bool {
        self.seen.closed.get()
    }

    pub fn size(&self) -> Size {
        self.seen.size.get()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.handle, GWLP_USERDATA, 0);
            DestroyWindow(self.handle);
        }
    }
}
