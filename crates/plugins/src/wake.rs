//! Wakes the other side of a link. Ringing never blocks: it writes one byte
//! to a pipe, or sets an event.
use crate::shm::Place;
use std::{io, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    /// Something may have changed; look again.
    Yes,
    Timeout,
    /// The other process has ended.
    Gone,
}

#[cfg(unix)]
mod system {
    use super::*;
    use crate::shm::{TO_CLIENT, TO_HOST};
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Write},
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
        path::Path,
    };

    fn open(path: &Path, write: bool) -> io::Result<File> {
        OpenOptions::new()
            .read(!write)
            .write(write)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
    }

    /// A pipe this process rings. It keeps the reading end open too, so that
    /// writing after the other side is gone raises no signal.
    pub struct Ringer {
        write: File,
        _read: File,
    }

    impl Ringer {
        fn new(path: &Path) -> io::Result<Self> {
            let _read = open(path, false)?;
            Ok(Self {
                write: open(path, true)?,
                _read,
            })
        }

        pub fn ring(&self) {
            // A full pipe already wakes the other side.
            let _ = (&self.write).write(&[1]);
        }
    }

    pub struct Listener {
        read: File,
    }

    impl Listener {
        fn poll(&self, limit: Duration) -> io::Result<libc::c_short> {
            let mut fd = libc::pollfd {
                fd: self.read.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let millis = limit.as_nanos().div_ceil(1_000_000).min(60_000) as libc::c_int;
            // SAFETY: one valid entry.
            if unsafe { libc::poll(&mut fd, 1, millis) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(fd.revents)
        }

        pub fn listen(&mut self, limit: Duration) -> Rung {
            match self.poll(limit) {
                // Interrupted by a signal.
                Err(_) => Rung::Yes,
                Ok(events) if events & libc::POLLIN != 0 => {
                    let mut buffer = [0; 1024];
                    while self.read.read(&mut buffer).is_ok_and(|n| n == buffer.len()) {}
                    Rung::Yes
                }
                Ok(0) => Rung::Timeout,
                Ok(_) => Rung::Gone,
            }
        }

        /// The other process has ended. Does not block.
        pub fn gone(&self) -> bool {
            self.poll(Duration::ZERO)
                .is_ok_and(|e| e & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0)
        }
    }

    /// What the host listens to, what wakes the client and what wakes the
    /// host's own audio thread. The last one also keeps the pipe open while no
    /// client is there.
    pub fn host(place: &Place) -> io::Result<(Listener, Ringer, Ringer)> {
        let path = Place::find(&place.name())?;
        let read = open(&path.join(TO_HOST), false)?;
        let own = Ringer::new(&path.join(TO_HOST))?;
        Ok((Listener { read }, Ringer::new(&path.join(TO_CLIENT))?, own))
    }

    pub fn client(name: &str, _host: u32) -> io::Result<(Listener, Ringer)> {
        let path = Place::find(name)?;
        let read = open(&path.join(TO_CLIENT), false)?;
        // Only the host writes to it. At the end of the pipe there is no host;
        // if it ends later, waiting reports it.
        if matches!((&read).read(&mut [0]), Ok(0)) {
            return Err(io::Error::other("the plugin host has ended"));
        }
        let listener = Listener { read };
        Ok((listener, Ringer::new(&path.join(TO_HOST))?))
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
            WAIT_OBJECT_0,
        },
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{
            CreateEventW, OpenEventW, OpenProcess, SetEvent, WaitForMultipleObjects,
            WaitForSingleObject, EVENT_MODIFY_STATE, PROCESS_SYNCHRONIZE,
        },
    };

    pub fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub struct Handle(HANDLE);

    // SAFETY: a kernel handle may be used from every thread.
    unsafe impl Send for Handle {}
    // SAFETY: as above; the calls made with it are thread safe.
    unsafe impl Sync for Handle {}

    impl Handle {
        /// Takes over the handle a system call returned.
        pub fn new(raw: HANDLE) -> io::Result<Self> {
            match raw.is_null() || raw == INVALID_HANDLE_VALUE {
                true => Err(io::Error::last_os_error()),
                false => Ok(Self(raw)),
            }
        }
        pub fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: owned by us, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Ringer(Handle);

    impl Ringer {
        pub fn ring(&self) {
            // SAFETY: a valid event.
            unsafe { SetEvent(self.0.raw()) };
        }
    }

    pub struct Listener {
        event: Handle,
        /// The host process, on the client's side.
        other: Option<Handle>,
    }

    impl Listener {
        pub fn listen(&mut self, limit: Duration) -> Rung {
            let handles = [
                self.event.raw(),
                self.other.as_ref().map_or(self.event.raw(), Handle::raw),
            ];
            let count = 1 + self.other.is_some() as u32;
            let millis = limit.as_nanos().div_ceil(1_000_000).min(60_000) as u32;
            // SAFETY: `count` valid handles.
            let result = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, millis) };
            match result {
                WAIT_OBJECT_0 => Rung::Yes,
                x if x == WAIT_OBJECT_0 + 1 => Rung::Gone,
                _ => Rung::Timeout,
            }
        }

        /// The other process has ended. Does not block.
        pub fn gone(&self) -> bool {
            self.other.as_ref().is_some_and(|process| {
                // SAFETY: a valid process handle.
                unsafe { WaitForSingleObject(process.raw(), 0) == WAIT_OBJECT_0 }
            })
        }
    }

    fn names(name: &str) -> (Vec<u16>, Vec<u16>) {
        (wide(&format!("{name}-h")), wide(&format!("{name}-c")))
    }

    fn create(name: &[u16]) -> io::Result<Handle> {
        // SAFETY: `name` ends with a zero.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let event = Handle::new(event)?;
            match existed {
                true => Err(io::Error::other("the plugin link exists already")),
                false => Ok(event),
            }
        }
    }

    fn open(name: &[u16]) -> io::Result<Handle> {
        // SAFETY: `name` ends with a zero.
        Handle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, name.as_ptr()) })
    }

    /// What the host listens to, what wakes the client and what wakes the
    /// host's own audio thread.
    pub fn host(place: &Place) -> io::Result<(Listener, Ringer, Ringer)> {
        let (to_host, to_client) = names(&place.name());
        let listener = Listener {
            event: create(&to_host)?,
            other: None,
        };
        Ok((
            listener,
            Ringer(create(&to_client)?),
            Ringer(open(&to_host)?),
        ))
    }

    pub fn client(name: &str, host: u32) -> io::Result<(Listener, Ringer)> {
        let (to_host, to_client) = names(Place::find(name)?);
        // SAFETY: any number is allowed; an unknown process gives an error.
        let process = Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, host) })?;
        let listener = Listener {
            event: open(&to_client)?,
            other: Some(process),
        };
        if listener.gone() {
            return Err(io::Error::other("the plugin host has ended"));
        }
        Ok((listener, Ringer(open(&to_host)?)))
    }
}

pub use system::*;
