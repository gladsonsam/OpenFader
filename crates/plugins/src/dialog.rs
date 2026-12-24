//! Whether a plugin process waits for a person.

/// A window of this process other than a plugin's own view is open and its
/// thread answers, such as a licence question. With `raise` it comes to the
/// front, because the system opens it behind the app. Known on Windows only.
#[cfg(windows)]
pub fn shown(process: u32, raise: bool) -> bool {
    use windows_sys::{
        core::BOOL,
        Win32::{
            Foundation::{HWND, LPARAM, RECT},
            UI::WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
                IsHungAppWindow, IsWindowVisible, SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST,
                SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            },
        },
    };

    struct Search {
        process: u32,
        found: HWND,
    }

    // SAFETY of both functions: `lparam` is the `Search` of the running call;
    // a window that is gone by now makes the calls fail and nothing else.
    unsafe extern "system" fn look(window: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let search = &mut *(lparam as *mut Search);
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            if process != search.process || IsWindowVisible(window) == 0 {
                return 1;
            }
            let mut class = [0u16; 64];
            let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
            let class = &class[..usize::try_from(length).unwrap_or(0)];
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(window, &mut rect);
            let empty = rect.right <= rect.left || rect.bottom <= rect.top;
            if empty || class.iter().copied().eq(CLASS.encode_utf16()) {
                return 1;
            }
            if IsHungAppWindow(window) != 0 {
                return 1;
            }
            search.found = window;
            0
        }
    }

    let mut search = Search {
        process,
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(look), &raw mut search as LPARAM);
        if search.found.is_null() {
            return false;
        }
        if !raise {
            return true;
        }
        let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        SetWindowPos(search.found, HWND_TOPMOST, 0, 0, 0, 0, stay);
        SetWindowPos(search.found, HWND_NOTOPMOST, 0, 0, 0, 0, stay);
    }
    true
}

#[cfg(not(windows))]
pub fn shown(_process: u32, _raise: bool) -> bool {
    false
}

/// Class of the windows we put around plugin views.
#[cfg(windows)]
pub(crate) const CLASS: &str = "OpenFaderPlugin";
