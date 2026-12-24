//! Our objects a plugin calls. They are counted, so a plugin may keep them
//! longer than we do; and they are safe to call from any thread, because
//! plugins do so against the rules.
//!
//! SAFETY of all functions here: the plugin passes pointers that are null or
//! point to what the format says. Null is checked before each use.
use super::super::support::*;
use std::{
    collections::HashMap,
    ffi::{c_void, CString},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::*},
        Arc, Mutex, MutexGuard, PoisonError,
    },
};
use vst3::{
    Class, ComRef, ComWrapper, Interface,
    Steinberg::Vst::{IAttributeList_::AttrID, *},
    Steinberg::*,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// # Safety
/// `id` is null or points to 16 bytes.
unsafe fn is<I: Interface>(id: *const TUID) -> bool {
    // SAFETY: passed on to the caller; bytes need no alignment.
    !id.is_null() && unsafe { *(id as *const [u8; 16]) } == I::IID
}

// Host context

#[derive(Default)]
pub struct HostContext {
    #[cfg(target_os = "linux")]
    run_loop: RunLoop,
}

impl Class for HostContext {
    #[cfg(target_os = "linux")]
    type Interfaces = (IHostApplication, IPlugInterfaceSupport, Linux::IRunLoop);
    #[cfg(not(target_os = "linux"))]
    type Interfaces = (IHostApplication, IPlugInterfaceSupport);
}

impl HostContext {
    pub fn idle(&self) {
        #[cfg(target_os = "linux")]
        self.run_loop.run();
    }

    /// Elsewhere plugins use the timers of the system.
    pub fn has_timers(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.run_loop.is_used()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// Let go of everything the plugin registered.
    pub fn stop(&self) {
        #[cfg(target_os = "linux")]
        self.run_loop.clear();
    }
}

impl IHostApplicationTrait for HostContext {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        // SAFETY: see the top of the file.
        let Some(name) = (unsafe { name.as_mut() }) else {
            return kInvalidArgument;
        };
        name.fill(0);
        for (to, from) in name.iter_mut().zip("OpenFader".encode_utf16()) {
            *to = from;
        }
        kResultOk
    }

    unsafe fn createInstance(
        &self,
        class: *mut TUID,
        _: *mut TUID,
        object: *mut *mut c_void,
    ) -> tresult {
        // SAFETY: see the top of the file. The object gets a reference that
        // belongs to the plugin.
        unsafe {
            if object.is_null() {
                return kInvalidArgument;
            }
            *object = if is::<IMessage>(class) {
                give::<_, IMessage>(ComWrapper::new(Message::default()))
            } else if is::<IAttributeList>(class) {
                give::<_, IAttributeList>(ComWrapper::new(Attributes::default()))
            } else {
                std::ptr::null_mut()
            };
            if (*object).is_null() {
                kNoInterface
            } else {
                kResultOk
            }
        }
    }
}

fn give<C: Class, I: Interface>(object: ComWrapper<C>) -> *mut c_void {
    object
        .to_com_ptr::<I>()
        .map_or(std::ptr::null_mut(), |p| p.into_raw() as *mut c_void)
}

impl IPlugInterfaceSupportTrait for HostContext {
    unsafe fn isPlugInterfaceSupported(&self, id: *const TUID) -> tresult {
        // SAFETY: see the top of the file.
        let known = unsafe {
            is::<IComponent>(id)
                || is::<IAudioProcessor>(id)
                || is::<IEditController>(id)
                || is::<IConnectionPoint>(id)
                || is::<IUnitInfo>(id)
                || is::<IPlugViewContentScaleSupport>(id)
        };
        if known {
            kResultTrue
        } else {
            kResultFalse
        }
    }
}

// Messages between the two halves of a plugin

pub struct Message {
    id: Mutex<CString>,
    attributes: ComWrapper<Attributes>,
}

impl Default for Message {
    fn default() -> Self {
        Self {
            id: Mutex::default(),
            attributes: ComWrapper::new(Attributes::default()),
        }
    }
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        // Stays valid until the id is set again, as the plugin expects.
        lock(&self.id).as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        // SAFETY: see the top of the file.
        *lock(&self.id) = CString::new(unsafe { bytes(id, 4096) }).unwrap_or_default();
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        // Without a reference for the caller, as in the original host classes.
        self.attributes
            .as_com_ref::<IAttributeList>()
            .map_or(std::ptr::null_mut(), |a| a.as_ptr())
    }
}

enum Value {
    Int(i64),
    Float(f64),
    Text(Vec<u16>),
    Binary(Box<[u8]>),
}

#[derive(Default)]
pub struct Attributes(Mutex<HashMap<Vec<u8>, Value>>);

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl Attributes {
    unsafe fn set(&self, id: AttrID, value: Value) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: see the top of the file.
        lock(&self.0).insert(unsafe { bytes(id, 4096) }, value);
        kResultOk
    }

    unsafe fn get(&self, id: AttrID, read: impl FnOnce(&Value) -> bool) -> tresult {
        // SAFETY: see the top of the file.
        let id = unsafe { bytes(id, 4096) };
        if lock(&self.0).get(&id).is_some_and(read) {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: i64) -> tresult {
        // SAFETY: see the top of the file.
        unsafe { self.set(id, Value::Int(value)) }
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut i64) -> tresult {
        // SAFETY: see the top of the file.
        unsafe {
            self.get(id, |found| match (found, value.as_mut()) {
                (Value::Int(v), Some(value)) => {
                    *value = *v;
                    true
                }
                _ => false,
            })
        }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        // SAFETY: see the top of the file.
        unsafe { self.set(id, Value::Float(value)) }
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        // SAFETY: see the top of the file.
        unsafe {
            self.get(id, |found| match (found, value.as_mut()) {
                (Value::Float(v), Some(value)) => {
                    *value = *v;
                    true
                }
                _ => false,
            })
        }
    }

    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let mut text = Vec::new();
        for i in 0..1 << 20 {
            // SAFETY: no zero was found before `i`.
            match unsafe { *string.add(i) } {
                0 => break,
                c => text.push(c),
            }
        }
        // SAFETY: see the top of the file.
        unsafe { self.set(id, Value::Text(text)) }
    }

    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: u32) -> tresult {
        let room = size as usize / 2;
        if string.is_null() || room == 0 {
            return kInvalidArgument;
        }
        // SAFETY: `string` has room for `room` characters; `n` leaves one for the zero.
        unsafe {
            self.get(id, |found| match found {
                Value::Text(text) => {
                    let n = text.len().min(room - 1);
                    std::ptr::copy_nonoverlapping(text.as_ptr(), string, n);
                    *string.add(n) = 0;
                    true
                }
                _ => false,
            })
        }
    }

    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: u32) -> tresult {
        let data = match (data.is_null(), size) {
            (_, 0) => Box::default(),
            (true, _) => return kInvalidArgument,
            // SAFETY: the plugin gives `size` readable bytes.
            (false, _) => unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }
                .to_vec()
                .into_boxed_slice(),
        };
        // SAFETY: see the top of the file.
        unsafe { self.set(id, Value::Binary(data)) }
    }

    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut u32) -> tresult {
        // SAFETY: see the top of the file. The bytes stay valid until the
        // value is replaced, as the plugin expects.
        unsafe {
            self.get(id, |found| match (found, data.as_mut(), size.as_mut()) {
                (Value::Binary(bytes), Some(data), Some(size)) => {
                    *data = bytes.as_ptr() as *const c_void;
                    *size = bytes.len() as u32;
                    true
                }
                _ => false,
            })
        }
    }
}

// Saved state

#[derive(Default)]
pub struct Stream(Mutex<Bytes>);

impl Class for Stream {
    type Interfaces = (IBStream, ISizeableStream);
}

impl Stream {
    pub fn new(data: Vec<u8>) -> ComWrapper<Self> {
        ComWrapper::new(Self(Mutex::new(Bytes { data, at: 0 })))
    }

    pub fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *lock(&self.0)).data
    }
}

/// Null only if the class did not offer the interface, which it does.
pub fn pointer<C: Class, I: Interface>(object: &ComWrapper<C>) -> *mut I {
    object
        .as_com_ref::<I>()
        .map_or(std::ptr::null_mut(), |p| p.as_ptr())
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, size: i32, done: *mut i32) -> tresult {
        let Ok(size) = usize::try_from(size) else {
            return kInvalidArgument;
        };
        let n = lock(&self.0).read(buffer, size);
        // SAFETY: see the top of the file.
        if let Some(done) = unsafe { done.as_mut() } {
            *done = n as i32;
        }
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, size: i32, done: *mut i32) -> tresult {
        let Ok(length) = usize::try_from(size) else {
            return kInvalidArgument;
        };
        let written = lock(&self.0).write(buffer, length).is_ok();
        // SAFETY: see the top of the file.
        if let Some(done) = unsafe { done.as_mut() } {
            *done = if written { size } else { 0 };
        }
        if written {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn seek(&self, offset: i64, mode: i32, result: *mut i64) -> tresult {
        use IBStream_::IStreamSeekMode_::*;
        let mut bytes = lock(&self.0);
        let from = match mode {
            _ if mode == kIBSeekSet as i32 => 0,
            _ if mode == kIBSeekCur as i32 => bytes.at as i64,
            _ if mode == kIBSeekEnd as i32 => bytes.data.len() as i64,
            _ => return kInvalidArgument,
        };
        let Some(at) = from
            .checked_add(offset)
            .filter(|at| (0..=MAX_STATE as i64).contains(at))
        else {
            return kInvalidArgument;
        };
        bytes.at = at as usize;
        // SAFETY: see the top of the file.
        if let Some(result) = unsafe { result.as_mut() } {
            *result = at;
        }
        kResultOk
    }

    unsafe fn tell(&self, at: *mut i64) -> tresult {
        // SAFETY: see the top of the file.
        match unsafe { at.as_mut() } {
            Some(at) => {
                *at = lock(&self.0).at as i64;
                kResultOk
            }
            None => kInvalidArgument,
        }
    }
}

impl ISizeableStreamTrait for Stream {
    unsafe fn getStreamSize(&self, size: *mut i64) -> tresult {
        // SAFETY: see the top of the file.
        match unsafe { size.as_mut() } {
            Some(size) => {
                *size = lock(&self.0).data.len() as i64;
                kResultOk
            }
            None => kInvalidArgument,
        }
    }

    unsafe fn setStreamSize(&self, size: i64) -> tresult {
        match usize::try_from(size) {
            Ok(size) if size <= MAX_STATE => {
                lock(&self.0).data.resize(size, 0);
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }
}

// What the plugin's controller tells us

pub struct Notes {
    main: usize,
    pub wishes: Wishes,
    /// Values the plugin changed. A thread other than ours only tries the lock.
    edits: Mutex<Vec<(u32, f64)>>,
    /// The parameter we are setting right now, plus one. Its echo is not news.
    quiet: AtomicU64,
}

impl Notes {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            main: thread(),
            wishes: Wishes::default(),
            edits: Mutex::new(Vec::with_capacity(RING)),
            quiet: AtomicU64::new(0),
        })
    }

    pub fn quietly(&self, id: u32, set: impl FnOnce()) {
        let before = self.quiet.swap(u64::from(id) + 1, Relaxed);
        set();
        self.quiet.store(before, Relaxed);
    }

    /// Swap the list with `spare`, which must be empty.
    pub fn take(&self, spare: &mut Vec<(u32, f64)>) {
        std::mem::swap(&mut *lock(&self.edits), spare);
    }

    fn edit(&self, id: u32, value: f64) {
        if thread() == self.main {
            if self.quiet.load(Relaxed) != u64::from(id) + 1 {
                lock(&self.edits).push((id, value));
            }
            return;
        }
        let kept = match self.edits.try_lock() {
            Ok(mut edits) if edits.len() < edits.capacity() => {
                edits.push((id, value));
                true
            }
            _ => false,
        };
        if !kept {
            self.wishes.add(PARAMS_CHANGED);
        }
    }
}

pub struct Handler(pub Arc<Notes>);

impl Class for Handler {
    type Interfaces = (IComponentHandler, IComponentHandler2);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, value: f64) -> tresult {
        if !value.is_finite() {
            return kInvalidArgument;
        }
        self.0.edit(id, unit(value));
        kResultOk
    }

    unsafe fn endEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: i32) -> tresult {
        use RestartFlags_::*;
        let mut wishes = 0;
        if flags & (kReloadComponent | kIoChanged | kLatencyChanged) != 0 {
            wishes |= RESTART;
        }
        if flags & (kReloadComponent | kParamValuesChanged | kParamTitlesChanged) != 0 {
            wishes |= PARAMS_CHANGED;
        }
        if flags & (kReloadComponent | kParamValuesChanged) != 0 {
            // Another preset, for example. Not every plugin says more.
            wishes |= DIRTY;
        }
        self.0.wishes.add(wishes);
        kResultOk
    }
}

impl IComponentHandler2Trait for Handler {
    unsafe fn setDirty(&self, state: TBool) -> tresult {
        if state != 0 {
            self.0.wishes.add(DIRTY);
        }
        kResultOk
    }

    unsafe fn requestOpenEditor(&self, _: FIDString) -> tresult {
        kNotImplemented
    }

    unsafe fn startGroupEdit(&self) -> tresult {
        kResultOk
    }

    unsafe fn finishGroupEdit(&self) -> tresult {
        kResultOk
    }
}

// Window

pub struct Frame {
    notes: Arc<Notes>,
    resizing: AtomicBool,
    #[cfg(target_os = "linux")]
    run_loop: RunLoop,
}

impl Class for Frame {
    #[cfg(target_os = "linux")]
    type Interfaces = (IPlugFrame, Linux::IRunLoop);
    #[cfg(not(target_os = "linux"))]
    type Interfaces = (IPlugFrame,);
}

impl Frame {
    pub fn new(notes: Arc<Notes>) -> ComWrapper<Self> {
        ComWrapper::new(Self {
            notes,
            resizing: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            run_loop: RunLoop::default(),
        })
    }

    pub fn idle(&self) {
        #[cfg(target_os = "linux")]
        self.run_loop.run();
    }

    pub fn stop(&self) {
        #[cfg(target_os = "linux")]
        self.run_loop.clear();
    }
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        // SAFETY: see the top of the file.
        let (Some(view), Some(size)) =
            (unsafe { ComRef::from_raw(view) }, unsafe { size.as_ref() })
        else {
            return kInvalidArgument;
        };
        let mut size = *size;
        let Some((width, height)) = rect_size(&size) else {
            return kInvalidArgument;
        };
        self.notes.wishes.window(width, height);
        // The plugin expects its new size before this call ends. The window
        // around it follows with the event.
        if thread() == self.notes.main && !self.resizing.swap(true, AcqRel) {
            // SAFETY: the plugin's view is valid during its own call.
            unsafe { view.onSize(&mut size) };
            self.resizing.store(false, Release);
        }
        kResultOk
    }
}

pub fn rect_size(rect: &ViewRect) -> Option<(u32, u32)> {
    let side = |from: i32, to: i32| u32::try_from(to.checked_sub(from)?).ok();
    window_size(side(rect.left, rect.right)?, side(rect.top, rect.bottom)?)
}

// Timers and file events for Linux, where plugins have no message loop of their own

#[cfg(target_os = "linux")]
pub use run_loop::RunLoop;

#[cfg(target_os = "linux")]
mod run_loop {
    use super::*;
    use std::time::{Duration, Instant};
    use vst3::{ComPtr, Steinberg::Linux::*};

    struct Timer {
        handler: ComPtr<ITimerHandler>,
        period: Duration,
        due: Instant,
    }

    #[derive(Default)]
    pub struct RunLoop {
        timers: Mutex<Vec<Timer>>,
        events: Mutex<Vec<(ComPtr<IEventHandler>, i32)>>,
    }

    /// Take out what matches. It is released after the lock, because that may
    /// call back into the list.
    fn remove<T>(list: &Mutex<Vec<T>>, matches: impl Fn(&T) -> bool) -> Vec<T> {
        let mut list = lock(list);
        let (out, stay) = std::mem::take(&mut *list).into_iter().partition(matches);
        *list = stay;
        out
    }

    impl RunLoop {
        pub fn clear(&self) {
            drop(remove(&self.timers, |_| true));
            drop(remove(&self.events, |_| true));
        }

        pub fn is_used(&self) -> bool {
            !lock(&self.timers).is_empty() || !lock(&self.events).is_empty()
        }

        pub fn run(&self) {
            let now = Instant::now();
            let due: Vec<ComPtr<ITimerHandler>> = lock(&self.timers)
                .iter_mut()
                .filter(|t| t.due <= now)
                .map(|t| {
                    t.due = now + t.period;
                    t.handler.clone()
                })
                .collect();
            for handler in due {
                // An earlier handler may have removed this one.
                let listed = lock(&self.timers)
                    .iter()
                    .any(|t| t.handler.as_ptr() == handler.as_ptr());
                if listed {
                    // SAFETY: we hold a reference; the lock is free again.
                    unsafe { handler.onTimer() };
                }
            }
            let waiting: Vec<(ComPtr<IEventHandler>, i32)> = lock(&self.events).clone();
            if waiting.is_empty() {
                return;
            }
            let wanted: Vec<_> = waiting.iter().map(|w| (w.1, libc::POLLIN)).collect();
            let ready = ready(&wanted);
            for (handler, fd) in waiting {
                let listed = || {
                    lock(&self.events)
                        .iter()
                        .any(|e| e.0.as_ptr() == handler.as_ptr() && e.1 == fd)
                };
                if ready.iter().any(|r| r.0 == fd) && listed() {
                    // SAFETY: we hold a reference; the lock is free again.
                    unsafe { handler.onFDIsSet(fd) };
                }
            }
        }

        /// # Safety
        /// `handler` is null or a valid object.
        pub unsafe fn add_event(&self, handler: *mut IEventHandler, fd: i32) -> tresult {
            // SAFETY: passed on to the caller.
            let handler = unsafe { ComRef::from_raw(handler) };
            let (Some(handler), true) = (handler, fd >= 0) else {
                return kInvalidArgument;
            };
            let handler = handler.to_com_ptr();
            let mut events = lock(&self.events);
            if events.len() >= 1024 {
                return kResultFalse;
            }
            events.push((handler, fd));
            kResultOk
        }

        pub fn remove_event(&self, handler: *mut IEventHandler) -> tresult {
            found(remove(&self.events, |e| e.0.as_ptr() == handler))
        }

        /// # Safety
        /// `handler` is null or a valid object.
        pub unsafe fn add_timer(&self, handler: *mut ITimerHandler, period: u64) -> tresult {
            // SAFETY: passed on to the caller.
            let Some(handler) = (unsafe { ComRef::from_raw(handler) }) else {
                return kInvalidArgument;
            };
            let period = Duration::from_millis(period.clamp(1, 86_400_000));
            let handler = handler.to_com_ptr();
            let mut timers = lock(&self.timers);
            if timers.len() >= 1024 {
                return kResultFalse;
            }
            timers.push(Timer {
                handler,
                period,
                due: Instant::now() + period,
            });
            kResultOk
        }

        pub fn remove_timer(&self, handler: *mut ITimerHandler) -> tresult {
            found(remove(&self.timers, |t| t.handler.as_ptr() == handler))
        }
    }

    fn found<T>(removed: Vec<T>) -> tresult {
        if removed.is_empty() {
            kResultFalse
        } else {
            kResultOk
        }
    }

    macro_rules! run_loop {
        ($class:ty) => {
            impl IRunLoopTrait for $class {
                unsafe fn registerEventHandler(
                    &self,
                    handler: *mut IEventHandler,
                    fd: FileDescriptor,
                ) -> tresult {
                    // SAFETY: see the top of the file.
                    unsafe { self.run_loop.add_event(handler, fd) }
                }
                unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
                    self.run_loop.remove_event(handler)
                }
                unsafe fn registerTimer(
                    &self,
                    handler: *mut ITimerHandler,
                    period: TimerInterval,
                ) -> tresult {
                    // SAFETY: see the top of the file.
                    unsafe { self.run_loop.add_timer(handler, period) }
                }
                unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
                    self.run_loop.remove_timer(handler)
                }
            }
        };
    }
    run_loop!(HostContext);
    run_loop!(Frame);
}
