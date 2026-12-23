//! A named piece of memory that two processes see.
use std::{io, ptr::NonNull};

const PREFIX: &str = "openfader-plugins-";

/// A name nobody can guess: hashed with keys from the system's random source.
fn new_name() -> String {
    use std::hash::{BuildHasher, RandomState};
    let (a, b) = (RandomState::new(), RandomState::new());
    format!("{PREFIX}{:016x}{:016x}", a.hash_one(1u8), b.hash_one(2u8))
}

fn is_our_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The mapping. Its address is aligned to a page.
pub struct Shared {
    address: NonNull<u8>,
    length: usize,
    #[cfg(windows)]
    _section: crate::wake::Handle,
}

// SAFETY: the mapping belongs to the process, not to a thread; what is in it
// is only reached through raw pointers and atomics.
unsafe impl Send for Shared {}

impl Shared {
    pub fn address(&self) -> NonNull<u8> {
        self.address
    }

    /// Bring every page in now, so that audio never waits for one.
    fn settle(&self, clear: bool) {
        for at in (0..self.length).step_by(4096) {
            // SAFETY: `at` lies inside the mapping. The creator writes before
            // anyone else knows the name.
            unsafe {
                let page = self.address.as_ptr().add(at);
                if clear {
                    page.write_volatile(0);
                } else {
                    page.read_volatile();
                }
            }
        }
        // Failure only means that pages may be swapped out.
        // SAFETY: address and length describe our own mapping.
        unsafe {
            #[cfg(unix)]
            libc::mlock(self.address.as_ptr().cast(), self.length);
            #[cfg(windows)]
            windows_sys::Win32::System::Memory::VirtualLock(
                self.address.as_ptr().cast(),
                self.length,
            );
        }
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    use std::{
        ffi::CString,
        fs::{self, DirBuilder, File, OpenOptions},
        os::{
            fd::AsRawFd,
            unix::{
                ffi::OsStrExt,
                fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
            },
        },
        path::{Path, PathBuf},
        sync::Mutex,
        time::Duration,
    };

    const MEMORY: &str = "audio";
    pub const TO_HOST: &str = "to-host";
    pub const TO_CLIENT: &str = "to-client";
    /// A folder younger than this may still be in the making.
    const SETTLED: Duration = Duration::from_secs(10);

    /// Folders of this process, for an exit that skips the destructors.
    static OWN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn bases() -> Vec<PathBuf> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .into_iter()
            .chain([PathBuf::from("/dev/shm"), std::env::temp_dir()])
            .collect()
    }

    fn user() -> u32 {
        // SAFETY: no arguments, cannot fail.
        unsafe { libc::geteuid() }
    }

    /// A folder of this user that nobody else can enter.
    fn private(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_dir() && meta.uid() == user() && meta.mode() & 0o077 == 0)
    }

    fn remove(path: &Path) {
        for file in [MEMORY, TO_HOST, TO_CLIENT] {
            let _ = fs::remove_file(path.join(file));
        }
        let _ = fs::remove_dir(path);
    }

    /// The folder with the memory and the two wake-up pipes.
    pub struct Place(PathBuf);

    impl Place {
        pub fn create() -> io::Result<Self> {
            let mut last = io::Error::other("no folder for shared memory");
            for base in bases() {
                let path = base.join(new_name());
                match DirBuilder::new().mode(0o700).create(&path) {
                    Ok(()) => {
                        if let Ok(mut own) = OWN.lock() {
                            own.push(path.clone());
                        }
                        let place = Self(path);
                        place.pipe(TO_HOST)?;
                        place.pipe(TO_CLIENT)?;
                        return Ok(place);
                    }
                    Err(e) => last = e,
                }
            }
            Err(last)
        }

        fn pipe(&self, file: &str) -> io::Result<()> {
            let path = CString::new(self.0.join(file).as_os_str().as_bytes())?;
            // SAFETY: `path` is a valid C string.
            if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn name(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }

        /// Checks that `name` is such a folder and really private.
        pub fn find(name: &str) -> io::Result<PathBuf> {
            let path = PathBuf::from(name);
            let ours = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_our_name);
            if !(ours && path.is_absolute() && private(&path)) {
                return Err(io::Error::other("not a plugin link"));
            }
            Ok(path)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            remove(&self.0);
            if let Ok(mut own) = OWN.lock() {
                own.retain(|path| *path != self.0);
            }
        }
    }

    pub fn create(place: &Place, length: usize) -> io::Result<Shared> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(place.0.join(MEMORY))?;
        file.set_len(length as u64)?;
        // Take the space now: a full memory disk would otherwise end the
        // process at the first write.
        #[cfg(target_os = "linux")]
        // SAFETY: a valid descriptor and a positive length.
        match unsafe { libc::posix_fallocate(file.as_raw_fd(), 0, length as libc::off_t) } {
            0 => {}
            e => return Err(io::Error::from_raw_os_error(e)),
        }
        let shared = map(&file, length)?;
        shared.settle(true);
        Ok(shared)
    }

    pub fn open(name: &str, length: usize) -> io::Result<Shared> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(Place::find(name)?.join(MEMORY))?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != length as u64 {
            return Err(io::Error::other("the plugin link has another size"));
        }
        let shared = map(&file, length)?;
        shared.settle(false);
        Ok(shared)
    }

    fn map(file: &File, length: usize) -> io::Result<Shared> {
        // SAFETY: a new mapping of an open file at an address of the system's
        // choice; the result is checked.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if address == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let address = NonNull::new(address.cast()).ok_or_else(|| io::Error::other("no memory"))?;
        Ok(Shared { address, length })
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: made by `mmap` with this length, unmapped once.
            unsafe { libc::munmap(self.address.as_ptr().cast(), self.length) };
        }
    }

    /// Remove links whose host process no longer lives. Only folders with our
    /// kind of name, of this user, and with nobody at the host's pipe.
    pub fn clean_left_overs() {
        for base in bases() {
            let Ok(entries) = fs::read_dir(base) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let named = entry.file_name().to_str().is_some_and(is_our_name);
                if named && private(&path) && settled(&path) && !attended(&path) {
                    remove(&path);
                }
            }
        }
    }

    fn settled(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > SETTLED))
    }

    /// Somebody has the pipe towards the host open for reading.
    fn attended(path: &Path) -> bool {
        let pipe = path.join(TO_HOST);
        if !fs::symlink_metadata(&pipe).is_ok_and(|meta| meta.file_type().is_fifo()) {
            return false;
        }
        match OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&pipe)
        {
            Ok(_) => true,
            Err(e) => e.raw_os_error() != Some(libc::ENXIO),
        }
    }

    /// For an exit that skips the destructors.
    #[cfg(feature = "host")]
    pub fn remove_own() {
        // Others hold the lock only for a moment. A thread that hangs may keep
        // it; the next start cleans then.
        for _ in 0..50 {
            if let Ok(own) = OWN.try_lock() {
                own.iter().for_each(|path| remove(path));
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use crate::wake::{wide, Handle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, INVALID_HANDLE_VALUE},
        System::Memory::{
            CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
            FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
        },
    };

    /// The names of the memory and the two wake-up events. The system removes
    /// them with the last process that uses them.
    pub struct Place(String);

    impl Place {
        pub fn create() -> io::Result<Self> {
            Ok(Self(format!("Local\\{}", new_name())))
        }
        pub fn name(&self) -> String {
            self.0.clone()
        }
        pub fn find(name: &str) -> io::Result<&str> {
            match name.strip_prefix("Local\\").is_some_and(is_our_name) {
                true => Ok(name),
                false => Err(io::Error::other("not a plugin link")),
            }
        }
    }

    pub fn create(place: &Place, length: usize) -> io::Result<Shared> {
        let name = wide(&place.0);
        // SAFETY: `name` ends with a zero; a null descriptor gives the default
        // access, which is this user's session.
        let section = unsafe {
            let section = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                (length as u64 >> 32) as u32,
                length as u32,
                name.as_ptr(),
            );
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let section = Handle::new(section)?;
            if existed {
                return Err(io::Error::other("the plugin link exists already"));
            }
            section
        };
        let shared = map(section, length)?;
        shared.settle(true);
        Ok(shared)
    }

    pub fn open(name: &str, length: usize) -> io::Result<Shared> {
        let name = wide(Place::find(name)?);
        // SAFETY: `name` ends with a zero.
        let section =
            Handle::new(unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name.as_ptr()) })?;
        let shared = map(section, length)?;
        shared.settle(false);
        Ok(shared)
    }

    /// Fails when the memory is shorter than `length`.
    fn map(section: Handle, length: usize) -> io::Result<Shared> {
        // SAFETY: a valid section; the result is checked.
        let view = unsafe { MapViewOfFile(section.raw(), FILE_MAP_ALL_ACCESS, 0, 0, length) };
        let address = NonNull::new(view.Value.cast()).ok_or_else(io::Error::last_os_error)?;
        Ok(Shared {
            address,
            length,
            _section: section,
        })
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: made by `MapViewOfFile`, unmapped once.
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.address.as_ptr().cast(),
                })
            };
        }
    }

    /// Nothing outlives its processes here.
    pub fn clean_left_overs() {}
    #[cfg(feature = "host")]
    pub fn remove_own() {}
}

pub use system::*;
