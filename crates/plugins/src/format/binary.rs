//! Opening the shared library inside a plugin file or bundle.
use super::Result;
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{c_void, CStr},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

/// An open plugin library; closed on drop.
pub struct Binary(platform::Library);

impl Binary {
    /// Runs the library's own start code.
    pub fn open(file: &Path) -> Result<Self> {
        platform::Library::open(file).map(Self)
    }

    pub fn function(&self, name: &CStr) -> Option<*mut c_void> {
        self.0.function(name).filter(|p| !p.is_null())
    }

    pub fn data(&self, name: &CStr) -> Option<*mut c_void> {
        self.0.data(name).filter(|p| !p.is_null())
    }

    /// What the system calls the library: the `dlopen` handle, `HMODULE` or `CFBundleRef`.
    pub fn handle(&self) -> *mut c_void {
        self.0.handle()
    }
}

fn refused(error: impl Into<Box<dyn std::error::Error>>) -> String {
    let error = error.into();
    // The reason, such as a missing library, is in the error behind the error.
    let detail = error
        .source()
        .map_or_else(|| error.to_string(), |s| s.to_string());
    // Windows says no more than "%1 is not a valid Win32 application" about a
    // file for another processor.
    if cfg!(windows) && detail.ends_with("(os error 193)") {
        return "This plugin is not made for this kind of computer.".into();
    }
    let detail: String = detail.chars().take(300).collect();
    format!("This plugin file could not be loaded: {detail}")
}

/// One open module per file and thread, so that its start and end functions
/// run once however often the file is loaded.
pub struct Registry<T>(RefCell<HashMap<PathBuf, Weak<T>>>);

impl<T> Registry<T> {
    pub fn new() -> Self {
        Self(RefCell::new(HashMap::new()))
    }

    pub fn get(&self, path: &Path, load: impl FnOnce() -> Result<T>) -> Result<Rc<T>> {
        let key = path
            .canonicalize()
            .map_err(|_| "The plugin file is missing.")?;
        if let Some(open) = self.0.borrow().get(&key).and_then(Weak::upgrade) {
            return Ok(open);
        }
        let module = Rc::new(load()?);
        self.0.borrow_mut().insert(key, Rc::downgrade(&module));
        Ok(module)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use libloading::os::unix;

    pub struct Library {
        library: unix::Library,
        handle: *mut c_void,
    }

    impl Library {
        pub fn open(file: &Path) -> Result<Self> {
            // Every symbol is bound now: a missing one must not end the audio thread later.
            // SAFETY: loading a plugin runs its code; that is what the user asked for.
            let library =
                unsafe { unix::Library::open(Some(file), libc::RTLD_NOW | libc::RTLD_LOCAL) }
                    .map_err(refused)?;
            let handle = library.into_raw();
            // SAFETY: `handle` was just taken out of a library and is put back once.
            let library = unsafe { unix::Library::from_raw(handle) };
            Ok(Self { library, handle })
        }

        pub fn function(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: only the address is taken here; the callers know the type.
            unsafe { self.library.get::<*mut c_void>(name) }
                .ok()
                .map(|symbol| symbol.as_raw_ptr())
        }

        pub fn data(&self, name: &CStr) -> Option<*mut c_void> {
            self.function(name)
        }

        pub fn handle(&self) -> *mut c_void {
            self.handle
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use libloading::os::windows;

    pub struct Library {
        library: windows::Library,
        handle: *mut c_void,
    }

    impl Library {
        pub fn open(file: &Path) -> Result<Self> {
            // With an absolute path the plugin finds libraries that lie beside it.
            let file = std::path::absolute(file).map_err(refused)?;
            // SAFETY: loading a plugin runs its code; that is what the user asked for.
            let library = unsafe {
                windows::Library::load_with_flags(&file, windows::LOAD_WITH_ALTERED_SEARCH_PATH)
            }
            .map_err(refused)?;
            let raw = library.into_raw();
            // SAFETY: `raw` was just taken out of a library and is put back once.
            let library = unsafe { windows::Library::from_raw(raw) };
            Ok(Self {
                library,
                handle: raw as *mut c_void,
            })
        }

        pub fn function(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: only the address is taken here; the callers know the type.
            unsafe { self.library.get::<*mut c_void>(name) }
                .ok()
                .map(|symbol| symbol.as_raw_ptr())
        }

        pub fn data(&self, name: &CStr) -> Option<*mut c_void> {
            self.function(name)
        }

        pub fn handle(&self) -> *mut c_void {
            self.handle
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use core_foundation_sys::{
        base::{kCFAllocatorDefault, CFRelease},
        bundle::*,
        string::{kCFStringEncodingUTF8, CFStringCreateWithCString, CFStringRef},
        url::CFURLCreateFromFileSystemRepresentation,
    };
    use std::os::unix::ffi::OsStrExt;

    pub struct Library(CFBundleRef);

    impl Library {
        pub fn open(file: &Path) -> Result<Self> {
            let bytes = file.as_os_str().as_bytes();
            // SAFETY: the buffer and its length belong together and outlive the call.
            let url = unsafe {
                CFURLCreateFromFileSystemRepresentation(
                    kCFAllocatorDefault,
                    bytes.as_ptr(),
                    bytes.len() as _,
                    1,
                )
            };
            if url.is_null() {
                return Err(refused("its path is not usable"));
            }
            // SAFETY: `url` is valid and released once, after its last use.
            let bundle = unsafe {
                let bundle = CFBundleCreate(kCFAllocatorDefault, url);
                CFRelease(url as _);
                bundle
            };
            if bundle.is_null() {
                return Err(refused("it is not a bundle"));
            }
            // SAFETY: `bundle` is valid; loading a plugin runs its code.
            if unsafe { CFBundleLoadExecutable(bundle) } == 0 {
                // SAFETY: created above and not used again.
                unsafe { CFRelease(bundle as _) };
                return Err(refused("it is damaged or made for another processor"));
            }
            Ok(Self(bundle))
        }

        fn find(
            &self,
            name: &CStr,
            find: unsafe extern "C" fn(CFBundleRef, CFStringRef) -> *const c_void,
        ) -> Option<*mut c_void> {
            // SAFETY: `name` ends with a zero; the string is released once.
            unsafe {
                let name = CFStringCreateWithCString(
                    kCFAllocatorDefault,
                    name.as_ptr(),
                    kCFStringEncodingUTF8,
                );
                if name.is_null() {
                    return None;
                }
                let found = find(self.0, name);
                CFRelease(name as _);
                Some(found as *mut c_void)
            }
        }

        pub fn function(&self, name: &CStr) -> Option<*mut c_void> {
            self.find(name, CFBundleGetFunctionPointerForName)
        }

        pub fn data(&self, name: &CStr) -> Option<*mut c_void> {
            // The binding declares a `*mut` result; only the address matters.
            unsafe extern "C" fn find(bundle: CFBundleRef, name: CFStringRef) -> *const c_void {
                // SAFETY: both come from `Library::find`, which checked them.
                unsafe { CFBundleGetDataPointerForName(bundle, name) as *const c_void }
            }
            self.find(name, find)
        }

        pub fn handle(&self) -> *mut c_void {
            self.0 as *mut c_void
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: the bundle is ours and nothing of it is used after this.
            unsafe {
                CFBundleUnloadExecutable(self.0);
                CFRelease(self.0 as _);
            }
        }
    }
}
