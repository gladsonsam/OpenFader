//! CLAP plugins.
//!
//! The format says which thread may call what. [`ClapInstance`] keeps to the
//! calls of the main thread and [`ClapProcessor`] to those of the audio
//! thread; between them are only atomics and a ring.
use super::{
    binary::{Binary, Registry},
    support::*,
    Instance, InstanceEvent, Layout, Module, ParamChange, Processor, Result, Setup,
};
use crate::model::{Format, ParamInfo, PluginInfo, PluginRef};
use clap_sys::{
    audio_buffer::clap_audio_buffer,
    entry::clap_plugin_entry,
    events::*,
    ext::{
        audio_ports::*, audio_ports_config::*, configurable_audio_ports::*, gui::*, latency::*,
        log::*, params::*, state::*, thread_check::*, timer_support::*,
    },
    factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID},
    host::clap_host,
    plugin::clap_plugin,
    process::{clap_process, CLAP_PROCESS_ERROR},
    stream::{clap_istream, clap_ostream},
    version::{clap_version_is_compatible, CLAP_VERSION},
};
use std::{
    collections::BTreeMap,
    ffi::{c_char, c_void, CStr, CString},
    mem::ManuallyDrop,
    path::Path,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

#[cfg(unix)]
use clap_sys::ext::posix_fd_support::*;

const FAILED: &str = "The plugin could not be started.";

// The file

struct Entry {
    entry: *const clap_plugin_entry,
    factory: *const clap_plugin_factory,
    path: String,
    // Last, so that it closes after `drop` ended the plugin code.
    _binary: Binary,
}

impl Drop for Entry {
    fn drop(&mut self) {
        // SAFETY: the library is still open, `init` succeeded and every
        // instance held this entry, so none is left.
        if let Some(deinit) = unsafe { (*self.entry).deinit } {
            // SAFETY: as above.
            unsafe { deinit() };
        }
    }
}

struct ClapModule(Rc<Entry>);

thread_local! {
    static OPEN: Registry<Entry> = Registry::new();
}

pub fn load(path: &Path) -> Result<Box<dyn Module>> {
    let entry = OPEN.with(|open| open.get(path, || open_entry(path)))?;
    Ok(Box::new(ClapModule(entry)))
}

fn open_entry(path: &Path) -> Result<Entry> {
    let text = path.to_string_lossy().into_owned();
    let name = CString::new(text.as_str()).map_err(|_| "The path is not usable.")?;
    let binary = Binary::open(path)?;
    let entry = binary
        .data(c"clap_entry")
        .ok_or("This file has no CLAP plugin.")? as *const clap_plugin_entry;
    // SAFETY: the format promises this type under this name; the library stays open.
    let (version, init, factory) =
        unsafe { ((*entry).clap_version, (*entry).init, (*entry).get_factory) };
    if !clap_version_is_compatible(version) {
        return Err("This plugin was made for an old CLAP version.".into());
    }
    let (Some(init), Some(factory)) = (init, factory) else {
        return Err("This CLAP file is incomplete.".into());
    };
    // SAFETY: called once per opened file, with a path that ends with a zero.
    if !unsafe { init(name.as_ptr()) } {
        return Err("The plugin file refused to start.".into());
    }
    // From here `Entry` calls `deinit`.
    let mut entry = Entry {
        entry,
        factory: null(),
        path: text,
        _binary: binary,
    };
    // SAFETY: `init` succeeded.
    entry.factory = unsafe { factory(CLAP_PLUGIN_FACTORY_ID.as_ptr()) } as *const _;
    if entry.factory.is_null() {
        return Err("This file has no CLAP plugin.".into());
    }
    Ok(entry)
}

impl Module for ClapModule {
    fn plugins(&self) -> Vec<PluginInfo> {
        let factory = self.0.factory;
        // SAFETY: `Entry` checked the factory; it lives as long as the entry.
        let (Some(count), Some(get)) = (unsafe {
            (
                (*factory).get_plugin_count,
                (*factory).get_plugin_descriptor,
            )
        }) else {
            return Vec::new();
        };
        // SAFETY: as above.
        let count = unsafe { count(factory) }.min(MAX_PLUGINS);
        (0..count)
            .filter_map(|index| {
                FOUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                // SAFETY: `index` is below the count; the descriptor may be null.
                let d = unsafe { get(factory, index).as_ref() }?;
                // SAFETY: descriptor texts are null or end with a zero.
                let [id, name, vendor, version] =
                    unsafe { [text(d.id), text(d.name), text(d.vendor), text(d.version)] };
                if id.is_empty() {
                    return None;
                }
                let mut categories = Vec::new();
                if !d.features.is_null() {
                    for i in 0..64 {
                        // SAFETY: the list ends with a null and none was met yet.
                        let feature = unsafe { *d.features.add(i) };
                        if feature.is_null() {
                            break;
                        }
                        // SAFETY: a feature is a text that ends with a zero.
                        categories.push(unsafe { text(feature) });
                    }
                }
                let has = |name: &str| categories.iter().any(|c| c == name);
                let effect = has("audio-effect")
                    || !(has("instrument") || has("note-effect") || has("note-detector"));
                Some(PluginInfo {
                    plugin: PluginRef {
                        format: Format::Clap,
                        name: if name.is_empty() { id.clone() } else { name },
                        id,
                        vendor,
                        version,
                        path: self.0.path.clone(),
                    },
                    categories,
                    effect,
                })
            })
            .collect()
    }

    fn create(&self, id: &str) -> Result<Box<dyn Instance>> {
        let id = CString::new(id).map_err(|_| FAILED)?;
        let host = Host::new();
        // SAFETY: `Entry` checked the factory.
        let create = unsafe { (*self.0.factory).create_plugin }.ok_or(FAILED)?;
        // SAFETY: `host` lives in a box until after the plugin is destroyed.
        let plugin = unsafe { create(self.0.factory, &host.raw, id.as_ptr()) };
        // SAFETY: not null; plugins never change their function table.
        let Some(table) = (unsafe { plugin.as_ref() }).copied() else {
            return Err("This plugin is not in the file.".into());
        };
        // SAFETY: first call after creation, on the main thread.
        if !table.init.is_some_and(|init| unsafe { init(plugin) }) {
            if let Some(destroy) = table.destroy {
                // SAFETY: allowed after a failed `init`; the plugin is not used again.
                unsafe { destroy(plugin) };
            }
            return Err(FAILED.into());
        }
        let mut instance = ClapInstance {
            plugin,
            table,
            ext: Extensions::default(),
            ranges: Arc::default(),
            active: None,
            latency: 0,
            edited: BTreeMap::new(),
            window: false,
            host: ManuallyDrop::new(host),
            entry: ManuallyDrop::new(self.0.clone()),
        };
        instance.ext = instance.extensions();
        instance.read_ranges();
        Ok(Box::new(instance))
    }
}

// The host as the plugin sees it

struct Timer {
    id: u32,
    period: Duration,
    due: Instant,
}

struct HostShared {
    main: usize,
    wishes: Wishes,
    timers: Mutex<(u32, Vec<Timer>)>,
    #[cfg(unix)]
    fds: Mutex<Vec<(i32, clap_posix_fd_flags)>>,
    /// Plugin messages go to the error output when someone looks for them.
    log: bool,
}

struct Host {
    raw: clap_host,
    shared: Arc<HostShared>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host {
    fn new() -> Box<Self> {
        let shared = Arc::new(HostShared {
            main: thread(),
            wishes: Wishes::default(),
            timers: Mutex::default(),
            #[cfg(unix)]
            fds: Mutex::default(),
            log: std::env::var_os("OPENFADER_PLUGIN_LOG").is_some(),
        });
        Box::new(Self {
            raw: clap_host {
                clap_version: CLAP_VERSION,
                host_data: Arc::as_ptr(&shared) as *mut c_void,
                name: c"OpenFader".as_ptr(),
                vendor: c"OpenFader".as_ptr(),
                url: c"".as_ptr(),
                version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char,
                get_extension: Some(host_extension),
                request_restart: Some(host_restart),
                request_process: Some(host_nothing),
                request_callback: Some(host_callback),
            },
            shared,
        })
    }
}

/// # Safety
/// `host` is null or the pointer the plugin got from us.
unsafe fn shared<'a>(host: *const clap_host) -> Option<&'a HostShared> {
    // SAFETY: `host_data` points into the `Arc` that `Host` holds, and `Host`
    // outlives the plugin.
    unsafe { (host.as_ref()?.host_data as *const HostShared).as_ref() }
}

/// # Safety
/// As for [`shared`].
unsafe fn wish(host: *const clap_host, flags: u32) {
    // SAFETY: passed on to the caller.
    if let Some(shared) = unsafe { shared(host) } {
        shared.wishes.add(flags);
    }
}

// SAFETY of the callbacks below: the plugin calls them with the host pointer
// it got from us, as the format demands. Every other pointer is checked.

unsafe extern "C" fn host_extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    static PARAMS: clap_host_params = clap_host_params {
        rescan: Some(params_rescan),
        clear: Some(params_clear),
        request_flush: Some(params_flush),
    };
    static LATENCY: clap_host_latency = clap_host_latency {
        changed: Some(host_restart),
    };
    static STATE: clap_host_state = clap_host_state {
        mark_dirty: Some(state_dirty),
    };
    static LOG: clap_host_log = clap_host_log { log: Some(log) };
    static THREADS: clap_host_thread_check = clap_host_thread_check {
        is_main_thread: Some(is_main),
        is_audio_thread: Some(is_audio),
    };
    static GUI: clap_host_gui = clap_host_gui {
        resize_hints_changed: Some(gui_hints),
        request_resize: Some(gui_resize),
        request_show: Some(gui_no),
        request_hide: Some(gui_no),
        closed: Some(gui_closed),
    };
    static TIMERS: clap_host_timer_support = clap_host_timer_support {
        register_timer: Some(timer_add),
        unregister_timer: Some(timer_remove),
    };
    static PORTS: clap_host_audio_ports = clap_host_audio_ports {
        is_rescan_flag_supported: Some(ports_flag),
        rescan: Some(ports_rescan),
    };
    static PORTS_CONFIG: clap_host_audio_ports_config = clap_host_audio_ports_config {
        rescan: Some(host_nothing),
    };
    #[cfg(unix)]
    static FDS: clap_host_posix_fd_support = clap_host_posix_fd_support {
        register_fd: Some(fd_add),
        modify_fd: Some(fd_change),
        unregister_fd: Some(fd_remove),
    };

    if id.is_null() {
        return null();
    }
    fn table<T>(table: &'static T) -> *const c_void {
        table as *const T as *const c_void
    }
    // SAFETY: not null, and an extension id ends with a zero.
    let id = unsafe { CStr::from_ptr(id) };
    match id {
        _ if id == CLAP_EXT_PARAMS => table(&PARAMS),
        _ if id == CLAP_EXT_LATENCY => table(&LATENCY),
        _ if id == CLAP_EXT_STATE => table(&STATE),
        _ if id == CLAP_EXT_LOG => table(&LOG),
        _ if id == CLAP_EXT_THREAD_CHECK => table(&THREADS),
        _ if id == CLAP_EXT_GUI => table(&GUI),
        _ if id == CLAP_EXT_TIMER_SUPPORT => table(&TIMERS),
        _ if id == CLAP_EXT_AUDIO_PORTS => table(&PORTS),
        _ if id == CLAP_EXT_AUDIO_PORTS_CONFIG => table(&PORTS_CONFIG),
        #[cfg(unix)]
        _ if id == CLAP_EXT_POSIX_FD_SUPPORT => table(&FDS),
        _ => null(),
    }
}

unsafe extern "C" fn host_restart(host: *const clap_host) {
    // SAFETY: see above.
    unsafe { wish(host, RESTART) };
}

/// Blocks are always processed and layouts are read at every start, so there
/// is nothing to wake up or to read again.
unsafe extern "C" fn host_nothing(_: *const clap_host) {}

unsafe extern "C" fn host_callback(host: *const clap_host) {
    // SAFETY: see above.
    unsafe { wish(host, CALLBACK) };
}

unsafe extern "C" fn params_rescan(host: *const clap_host, flags: clap_param_rescan_flags) {
    let mut wishes = PARAMS_CHANGED;
    if flags & CLAP_PARAM_RESCAN_VALUES != 0 {
        // Another preset, for example. The plugin need not say more.
        wishes |= DIRTY;
    }
    if flags & CLAP_PARAM_RESCAN_ALL != 0 {
        // Ranges may have changed; the processor gets new ones when it starts again.
        wishes |= RESTART;
    }
    // SAFETY: see above.
    unsafe { wish(host, wishes) };
}

unsafe extern "C" fn params_clear(_: *const clap_host, _: u32, _: clap_param_clear_flags) {}

unsafe extern "C" fn params_flush(host: *const clap_host) {
    // SAFETY: see above.
    unsafe { wish(host, FLUSH) };
}

unsafe extern "C" fn state_dirty(host: *const clap_host) {
    // SAFETY: see above.
    unsafe { wish(host, DIRTY) };
}

unsafe extern "C" fn log(host: *const clap_host, severity: i32, message: *const c_char) {
    // SAFETY: see above; the message ends with a zero.
    let Some(true) = (unsafe { shared(host) }).map(|s| s.log && !in_audio()) else {
        return;
    };
    // SAFETY: as above.
    eprintln!("plugin message {severity}: {}", unsafe { text(message) });
}

unsafe extern "C" fn is_main(host: *const clap_host) -> bool {
    // SAFETY: see above.
    unsafe { shared(host) }.is_some_and(|s| s.main == thread()) && !in_audio()
}

unsafe extern "C" fn is_audio(_: *const clap_host) -> bool {
    in_audio()
}

unsafe extern "C" fn gui_hints(_: *const clap_host) {}

unsafe extern "C" fn gui_resize(host: *const clap_host, width: u32, height: u32) -> bool {
    // SAFETY: see above.
    unsafe { shared(host) }.is_some_and(|s| s.wishes.window(width, height))
}

/// The window is part of ours; only the user opens and closes it.
unsafe extern "C" fn gui_no(_: *const clap_host) -> bool {
    false
}

unsafe extern "C" fn gui_closed(host: *const clap_host, was_destroyed: bool) {
    let gone = if was_destroyed { WINDOW_GONE } else { 0 };
    // SAFETY: see above.
    unsafe { wish(host, WINDOW_CLOSED | gone) };
}

unsafe extern "C" fn timer_add(host: *const clap_host, period: u32, id: *mut u32) -> bool {
    // SAFETY: see above; `id` is null or a place for the number.
    let (Some(shared), Some(id)) = (unsafe { shared(host) }, unsafe { id.as_mut() }) else {
        return false;
    };
    let mut timers = lock(&shared.timers);
    if timers.1.len() >= 1024 {
        return false;
    }
    let period = Duration::from_millis(period.max(10).into());
    timers.0 = timers.0.wrapping_add(1);
    *id = timers.0;
    timers.1.push(Timer {
        id: *id,
        period,
        due: Instant::now() + period,
    });
    true
}

unsafe extern "C" fn timer_remove(host: *const clap_host, id: u32) -> bool {
    // SAFETY: see above.
    let Some(shared) = (unsafe { shared(host) }) else {
        return false;
    };
    let mut timers = lock(&shared.timers);
    let before = timers.1.len();
    timers.1.retain(|t| t.id != id);
    timers.1.len() != before
}

unsafe extern "C" fn ports_flag(_: *const clap_host, _: u32) -> bool {
    true
}

unsafe extern "C" fn ports_rescan(host: *const clap_host, flags: u32) {
    if flags & !CLAP_AUDIO_PORTS_RESCAN_NAMES != 0 {
        // SAFETY: see above.
        unsafe { wish(host, RESTART) };
    }
}

#[cfg(unix)]
unsafe extern "C" fn fd_add(host: *const clap_host, fd: i32, flags: u32) -> bool {
    // SAFETY: see above.
    let Some(shared) = (unsafe { shared(host) }) else {
        return false;
    };
    let mut fds = lock(&shared.fds);
    if fd < 0 || fds.len() >= 1024 || fds.iter().any(|f| f.0 == fd) {
        return false;
    }
    fds.push((fd, flags));
    true
}

#[cfg(unix)]
unsafe extern "C" fn fd_change(host: *const clap_host, fd: i32, flags: u32) -> bool {
    // SAFETY: see above.
    let Some(shared) = (unsafe { shared(host) }) else {
        return false;
    };
    match lock(&shared.fds).iter_mut().find(|f| f.0 == fd) {
        Some(found) => {
            found.1 = flags;
            true
        }
        None => false,
    }
}

#[cfg(unix)]
unsafe extern "C" fn fd_remove(host: *const clap_host, fd: i32) -> bool {
    // SAFETY: see above.
    let Some(shared) = (unsafe { shared(host) }) else {
        return false;
    };
    let mut fds = lock(&shared.fds);
    let before = fds.len();
    fds.retain(|f| f.0 != fd);
    fds.len() != before
}

// Parameter values

#[derive(Clone, Copy)]
struct Range {
    id: u32,
    min: f64,
    max: f64,
    stepped: bool,
    read_only: bool,
    cookie: *mut c_void,
}

impl Range {
    fn plain(&self, value: f64) -> f64 {
        let plain = self.min + unit(value) * (self.max - self.min);
        if self.stepped {
            plain.round().clamp(self.min, self.max)
        } else {
            plain
        }
    }

    fn unit(&self, plain: f64) -> f64 {
        if self.max > self.min {
            unit((plain - self.min) / (self.max - self.min))
        } else {
            0.0
        }
    }

    fn event(&self, value: f64, time: u32) -> clap_event_param_value {
        clap_event_param_value {
            header: clap_event_header {
                size: std::mem::size_of::<clap_event_param_value>() as u32,
                time,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id: self.id,
            cookie: self.cookie,
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value: self.plain(value),
        }
    }
}

/// Sorted by id.
fn range(ranges: &[Range], id: u32) -> Option<&Range> {
    ranges
        .binary_search_by_key(&id, |r| r.id)
        .ok()
        .map(|i| &ranges[i])
}

/// # Safety
/// `event` is null or starts with a valid event header of its stated size.
unsafe fn edited(ranges: &[Range], event: *const clap_event_header) -> Option<(u32, f64)> {
    // SAFETY: passed on to the caller.
    let header = unsafe { event.as_ref() }?;
    if header.space_id != CLAP_CORE_EVENT_SPACE_ID
        || header.type_ != CLAP_EVENT_PARAM_VALUE
        || (header.size as usize) < std::mem::size_of::<clap_event_param_value>()
    {
        return None;
    }
    // SAFETY: type and size say what it is; plugins may pack it without alignment.
    let event = unsafe { (event as *const clap_event_param_value).read_unaligned() };
    let range = range(ranges, event.param_id)?;
    (!range.read_only && event.value.is_finite()).then(|| (range.id, range.unit(event.value)))
}

unsafe extern "C" fn events_size(list: *const clap_input_events) -> u32 {
    // SAFETY: `ctx` is the event list that `input_events` was given.
    unsafe { (*((*list).ctx as *const Vec<clap_event_param_value>)).len() as u32 }
}

unsafe extern "C" fn events_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    // SAFETY: `ctx` is the event list that `input_events` was given.
    let events = unsafe { &*((*list).ctx as *const Vec<clap_event_param_value>) };
    events.get(index as usize).map_or(null(), |event| {
        event as *const _ as *const clap_event_header
    })
}

/// The plugin gets the address of the list itself, not of its content.
#[allow(clippy::ptr_arg)]
fn input_events(events: &Vec<clap_event_param_value>) -> clap_input_events {
    clap_input_events {
        ctx: events as *const Vec<_> as *mut c_void,
        size: Some(events_size),
        get: Some(events_get),
    }
}

struct FlushSink<'a> {
    ranges: &'a [Range],
    edited: Vec<(u32, f64)>,
}

unsafe extern "C" fn flush_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    // SAFETY: `ctx` is the `FlushSink` of the running `flush`.
    let sink = unsafe { &mut *((*list).ctx as *mut FlushSink) };
    // SAFETY: the plugin hands in an event of the stated size.
    if let Some(change) = unsafe { edited(sink.ranges, event) } {
        sink.edited.push(change);
    }
    true
}

/// Values from the audio thread to the main thread.
struct RingSink {
    ranges: Arc<[Range]>,
    ring: rtrb::Producer<(u32, f64)>,
    host: Arc<HostShared>,
}

unsafe extern "C" fn ring_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    // SAFETY: `ctx` is the `RingSink` of the running `process`.
    let sink = unsafe { &mut *((*list).ctx as *mut RingSink) };
    // SAFETY: the plugin hands in an event of the stated size.
    if let Some(change) = unsafe { edited(&sink.ranges, event) } {
        if sink.ring.push(change).is_err() {
            // The main thread reads all values again instead.
            sink.host.wishes.add(PARAMS_CHANGED);
        }
    }
    true
}

// The instance

#[derive(Default)]
struct Extensions {
    params: Option<clap_plugin_params>,
    latency: Option<clap_plugin_latency>,
    state: Option<clap_plugin_state>,
    ports: Option<clap_plugin_audio_ports>,
    configs: Option<clap_plugin_audio_ports_config>,
    configurable: Option<clap_plugin_configurable_audio_ports>,
    gui: Option<clap_plugin_gui>,
    timer: Option<clap_plugin_timer_support>,
    #[cfg(unix)]
    fd: Option<clap_plugin_posix_fd_support>,
}

struct Active {
    lease: Arc<Lease>,
    edits: rtrb::Consumer<(u32, f64)>,
}

struct ClapInstance {
    plugin: *const clap_plugin,
    /// A copy, so that a null function is seen once and not at every call.
    table: clap_plugin,
    ext: Extensions,
    ranges: Arc<[Range]>,
    active: Option<Active>,
    latency: u32,
    edited: BTreeMap<u32, f64>,
    window: bool,
    // The plugin uses the host until it is destroyed, and both need the file.
    host: ManuallyDrop<Box<Host>>,
    entry: ManuallyDrop<Rc<Entry>>,
}

/// Channel counts of the ports of one direction and the main one among them.
struct PortList {
    channels: Vec<usize>,
    main: Option<usize>,
}

impl PortList {
    fn main_channels(&self) -> usize {
        self.main.map_or(0, |m| self.channels[m])
    }
}

impl ClapInstance {
    fn extension<T: Copy>(&self, id: &CStr) -> Option<T> {
        let get = self.table.get_extension?;
        // SAFETY: allowed after `init`; `T` is the type the format gives this id,
        // and extension tables never change.
        unsafe { (get(self.plugin, id.as_ptr()) as *const T).as_ref() }.copied()
    }

    fn extensions(&self) -> Extensions {
        Extensions {
            params: self.extension(CLAP_EXT_PARAMS),
            latency: self.extension(CLAP_EXT_LATENCY),
            state: self.extension(CLAP_EXT_STATE),
            ports: self.extension(CLAP_EXT_AUDIO_PORTS),
            configs: self.extension(CLAP_EXT_AUDIO_PORTS_CONFIG),
            configurable: self
                .extension(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS)
                .or_else(|| self.extension(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT)),
            gui: self.extension(CLAP_EXT_GUI),
            timer: self.extension(CLAP_EXT_TIMER_SUPPORT),
            #[cfg(unix)]
            fd: self.extension(CLAP_EXT_POSIX_FD_SUPPORT),
        }
    }

    fn infos(&self) -> Vec<clap_param_info> {
        let Some(clap_plugin_params {
            count: Some(count),
            get_info: Some(get),
            ..
        }) = self.ext.params
        else {
            return Vec::new();
        };
        // SAFETY: main thread, after `init`.
        let count = unsafe { count(self.plugin) }.min(MAX_PARAMS);
        (0..count)
            .filter_map(|index| {
                // SAFETY: plain numbers, arrays and a pointer; zero is a valid value.
                let mut info: clap_param_info = unsafe { std::mem::zeroed() };
                // SAFETY: main thread; `info` is ours and has the right type.
                unsafe { get(self.plugin, index, &mut info) }.then_some(info)
            })
            .collect()
    }

    fn read_ranges(&mut self) {
        let mut ranges: Vec<Range> = self.infos().iter().map(range_of).collect();
        ranges.sort_by_key(|r| r.id);
        ranges.dedup_by_key(|r| r.id);
        self.ranges = ranges.into();
    }

    fn plain_value(&self, id: u32) -> Option<f64> {
        let get = self.ext.params?.get_value?;
        let mut value = 0.0;
        // SAFETY: main thread; `value` is ours.
        unsafe { get(self.plugin, id, &mut value) }.then_some(value)
    }

    fn plain_text(&self, id: u32, plain: f64) -> String {
        let mut buffer = [0 as c_char; 256];
        let written = self
            .ext
            .params
            .and_then(|p| p.value_to_text)
            // SAFETY: main thread; the last byte stays zero.
            .is_some_and(|f| unsafe { f(self.plugin, id, plain, buffer.as_mut_ptr(), 255) });
        let text = narrow(&buffer);
        if written && !text.is_empty() {
            text
        } else {
            number(plain)
        }
    }

    /// Hand values over without audio. Only while the plugin is not active.
    fn flush(&mut self, events: Vec<clap_event_param_value>) {
        let Some(flush) = self.ext.params.and_then(|p| p.flush) else {
            return;
        };
        let mut sink = FlushSink {
            ranges: &self.ranges,
            edited: Vec::new(),
        };
        let input = input_events(&events);
        let output = clap_output_events {
            ctx: &mut sink as *mut _ as *mut c_void,
            try_push: Some(flush_push),
        };
        // SAFETY: not active, so this belongs to the main thread; lists and
        // events outlive the call.
        unsafe { flush(self.plugin, &input, &output) };
        let edited = sink.edited;
        self.edited.extend(edited);
    }

    fn port_list(&self, is_input: bool) -> Result<PortList> {
        let mut list = PortList {
            channels: Vec::new(),
            main: None,
        };
        let Some(clap_plugin_audio_ports {
            count: Some(count),
            get: Some(get),
        }) = self.ext.ports
        else {
            return Ok(list);
        };
        // SAFETY: main thread, after `init`.
        let count = unsafe { count(self.plugin, is_input) };
        if count > MAX_PORTS {
            return Err(BAD_PORTS.into());
        }
        for index in 0..count {
            // SAFETY: plain numbers, arrays and a pointer; zero is a valid value.
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            // SAFETY: main thread; `info` is ours and has the right type.
            if !unsafe { get(self.plugin, index, is_input, &mut info) }
                || info.channel_count > MAX_PORT_CHANNELS
            {
                return Err(BAD_PORTS.into());
            }
            if info.flags & CLAP_AUDIO_PORT_IS_MAIN != 0 && list.main.is_none() {
                list.main = Some(index as usize);
            }
            list.channels.push(info.channel_count as usize);
        }
        if list.main.is_none() && !list.channels.is_empty() {
            list.main = Some(0);
        }
        Ok(list)
    }

    /// Ask for `channels` in and out; else choose what comes nearest.
    fn choose_ports(&self, channels: usize) -> Result<()> {
        let has = |i: &PortList, o: &PortList| {
            i.main_channels() == channels && o.main_channels() == channels
        };
        let (inputs, outputs) = (self.port_list(true)?, self.port_list(false)?);
        if has(&inputs, &outputs) {
            return Ok(());
        }
        if let (
            Some(clap_plugin_configurable_audio_ports {
                can_apply_configuration: Some(can),
                apply_configuration: Some(apply),
            }),
            Some(input),
            Some(output),
        ) = (self.ext.configurable, inputs.main, outputs.main)
        {
            let port_type = match channels {
                1 => CLAP_PORT_MONO.as_ptr(),
                2 => CLAP_PORT_STEREO.as_ptr(),
                _ => null(),
            };
            let request = |is_input, port| clap_audio_port_configuration_request {
                is_input,
                port_index: port as u32,
                channel_count: channels as u32,
                port_type,
                port_details: null(),
            };
            let wanted = [request(true, input), request(false, output)];
            // SAFETY: main thread, not active; the list and its length belong together.
            if unsafe {
                can(self.plugin, wanted.as_ptr(), 2) && apply(self.plugin, wanted.as_ptr(), 2)
            } {
                return Ok(());
            }
        }
        let Some(clap_plugin_audio_ports_config {
            count: Some(count),
            get: Some(get),
            select: Some(select),
        }) = self.ext.configs
        else {
            return Ok(());
        };
        let far = |inputs: usize, outputs: usize| {
            // A layout without output is of no use, one that loses channels little.
            let miss = |n: usize| n.abs_diff(channels) * 2 + usize::from(n < channels);
            miss(inputs) + miss(outputs) + if outputs == 0 { 10_000 } else { 0 }
        };
        let mut best = (far(inputs.main_channels(), outputs.main_channels()), None);
        // SAFETY: main thread, after `init`.
        let count = unsafe { count(self.plugin) }.min(1024);
        for index in 0..count {
            // SAFETY: plain numbers, arrays and pointers; zero is a valid value.
            let mut config: clap_audio_ports_config = unsafe { std::mem::zeroed() };
            // SAFETY: main thread; `config` is ours and has the right type.
            if !unsafe { get(self.plugin, index, &mut config) } {
                continue;
            }
            let count = |has: bool, n: u32| if has { n.min(1000) as usize } else { 0 };
            let miss = far(
                count(config.has_main_input, config.main_input_channel_count),
                count(config.has_main_output, config.main_output_channel_count),
            );
            if miss < best.0 {
                best = (miss, Some(config.id));
            }
        }
        if let Some(id) = best.1 {
            // SAFETY: main thread, not active. If it is refused, the old layout stays.
            unsafe { select(self.plugin, id) };
        }
        Ok(())
    }

    fn collect(&mut self) {
        if let Some(active) = &mut self.active {
            while let Ok((id, value)) = active.edits.pop() {
                self.edited.insert(id, value);
            }
        }
    }

    fn stop(&mut self) {
        self.collect();
        if self.active.take().is_some() {
            if let Some(deactivate) = self.table.deactivate {
                // SAFETY: main thread, active, and the processor is gone.
                unsafe { deactivate(self.plugin) };
            }
        }
    }

    fn gui(&self) -> Option<clap_plugin_gui> {
        let gui = self.ext.gui?;
        let supported = gui.is_api_supported?;
        // SAFETY: main thread; the name ends with a zero.
        (has_desktop() && unsafe { supported(self.plugin, WINDOW_API.as_ptr(), false) })
            .then_some(gui)
    }

    fn gui_size(&self, gui: &clap_plugin_gui) -> Option<(u32, u32)> {
        let (mut width, mut height) = (0, 0);
        // SAFETY: main thread, the window exists; both numbers are ours.
        unsafe { gui.get_size?(self.plugin, &mut width, &mut height) }
            .then_some(())
            .and_then(|()| window_size(width, height))
    }

    fn close_gui(&mut self) {
        if !std::mem::take(&mut self.window) {
            return;
        }
        if let Some(gui) = self.ext.gui {
            // SAFETY: main thread; the window was created and is not used again.
            unsafe {
                if let Some(hide) = gui.hide {
                    hide(self.plugin);
                }
                if let Some(destroy) = gui.destroy {
                    destroy(self.plugin);
                }
            }
        }
        self.host.shared.wishes.forget_window();
    }
}

fn range_of(info: &clap_param_info) -> Range {
    let sane = info.min_value.is_finite() && info.max_value.is_finite();
    let (min, max) = if sane && info.max_value > info.min_value {
        (info.min_value, info.max_value)
    } else {
        (0.0, 0.0)
    };
    Range {
        id: info.id,
        min,
        max,
        stepped: info.flags & (CLAP_PARAM_IS_STEPPED | CLAP_PARAM_IS_ENUM) != 0,
        read_only: info.flags & CLAP_PARAM_IS_READONLY != 0,
        cookie: info.cookie,
    }
}

#[cfg(windows)]
const WINDOW_API: &CStr = CLAP_WINDOW_API_WIN32;
#[cfg(target_os = "macos")]
const WINDOW_API: &CStr = CLAP_WINDOW_API_COCOA;
#[cfg(target_os = "linux")]
const WINDOW_API: &CStr = CLAP_WINDOW_API_X11;

unsafe extern "C" fn stream_write(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    // SAFETY: `ctx` is the `Bytes` of the running `save_state`.
    let bytes = unsafe { &mut *((*stream).ctx as *mut Bytes) };
    match usize::try_from(size) {
        Ok(size) if bytes.write(buffer, size).is_ok() => size as i64,
        _ => -1,
    }
}

unsafe extern "C" fn stream_read(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    // SAFETY: `ctx` is the `Bytes` of the running `load_state`.
    let bytes = unsafe { &mut *((*stream).ctx as *mut Bytes) };
    bytes.read(buffer, usize::try_from(size).unwrap_or(usize::MAX)) as i64
}

impl Instance for ClapInstance {
    fn params(&self) -> Vec<ParamInfo> {
        self.infos()
            .iter()
            .filter(|info| info.flags & CLAP_PARAM_IS_HIDDEN == 0)
            .map(|info| {
                let range = range_of(info);
                let plain = self.plain_value(info.id).unwrap_or(info.default_value);
                ParamInfo {
                    id: info.id,
                    name: narrow(&info.name),
                    group: narrow(&info.module),
                    value: range.unit(plain),
                    default: range.unit(info.default_value),
                    steps: if range.stepped {
                        (range.max - range.min).round() as u32
                    } else {
                        0
                    },
                    text: self.plain_text(info.id, plain),
                    read_only: range.read_only,
                }
            })
            .collect()
    }

    fn param_text(&self, id: u32, value: f64) -> String {
        range(&self.ranges, id).map_or_else(String::new, |r| self.plain_text(id, r.plain(value)))
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<()> {
        let range = *range(&self.ranges, id).ok_or(NO_PARAM)?;
        if range.read_only {
            return Err(READ_ONLY.into());
        }
        // While active the value reaches the plugin with the next block.
        if self.active.is_none() {
            self.flush(vec![range.event(value, 0)]);
        }
        Ok(())
    }

    fn activate(&mut self, setup: Setup) -> Result<(Box<dyn Processor>, Layout)> {
        if self.active.is_some() {
            return Err(ACTIVE.into());
        }
        let (Some(activate), Some(start), Some(stop), Some(process)) = (
            self.table.activate,
            self.table.start_processing,
            self.table.stop_processing,
            self.table.process,
        ) else {
            return Err(FAILED.into());
        };
        let frames = u32::try_from(setup.max_block.max(1)).map_err(|_| REFUSED_SETUP)?;
        self.choose_ports(setup.channels)?;
        self.read_ranges();
        // SAFETY: main thread, not active.
        if !unsafe { activate(self.plugin, setup.sample_rate, 1, frames) } {
            return Err(REFUSED_SETUP.into());
        }
        let (edits_in, edits) = rtrb::RingBuffer::new(RING);
        let lease = Arc::new(Lease::taken());
        self.active = Some(Active {
            lease: lease.clone(),
            edits,
        });
        // The ports are fixed from here until the plugin is stopped.
        let ports = self.port_list(true).and_then(|inputs| {
            let outputs = self.port_list(false)?;
            if outputs.main_channels() == 0 {
                return Err(NO_OUTPUT.into());
            }
            Ok((inputs, outputs))
        });
        let (inputs, outputs) = match ports {
            Ok(ports) => ports,
            Err(error) => {
                self.stop();
                return Err(error);
            }
        };
        let layout = Layout {
            inputs: inputs.main_channels(),
            outputs: outputs.main_channels(),
        };
        self.latency = self
            .ext
            .latency
            .and_then(|l| l.get)
            // SAFETY: main thread, active.
            .map_or(0, |get| {
                sane_latency(unsafe { get(self.plugin) }, setup.sample_rate)
            });
        // Whatever it asked for while starting is taken into account now.
        self.host.shared.wishes.take(RESTART);
        let ports = |list: &PortList| Ports::new(&list.channels, list.main, setup.max_block.max(1));
        let (inputs, outputs) = (ports(&inputs), ports(&outputs));
        let processor = ClapProcessor {
            plugin: self.plugin,
            start,
            stop,
            process,
            reset: self.table.reset,
            flush: self.ext.params.and_then(|p| p.flush),
            input_buffers: buffers(&inputs),
            output_buffers: buffers(&outputs),
            inputs,
            outputs,
            events: Vec::with_capacity(RING),
            sink: RingSink {
                ranges: self.ranges.clone(),
                ring: edits_in,
                host: self.host.shared.clone(),
            },
            sample_rate: setup.sample_rate,
            position: 0,
            max_block: setup.max_block.max(1),
            started: false,
            lease,
        };
        Ok((Box::new(processor), layout))
    }

    fn deactivate(&mut self, processor: Box<dyn Processor>) {
        drop(processor);
        if self.active.as_ref().is_some_and(|a| !a.lease.lives()) {
            self.stop();
        }
    }

    fn latency(&self) -> u32 {
        self.latency
    }

    fn save_state(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(save) = self.ext.state.and_then(|s| s.save) else {
            return Ok(None);
        };
        let mut bytes = Bytes::default();
        let stream = clap_ostream {
            ctx: &mut bytes as *mut _ as *mut c_void,
            write: Some(stream_write),
        };
        // SAFETY: main thread; the stream outlives the call.
        if !unsafe { save(self.plugin, &stream) } {
            return Err(NO_STATE.into());
        }
        Ok(Some(bytes.data))
    }

    fn load_state(&mut self, state: &[u8]) -> Result<()> {
        let load = self.ext.state.and_then(|s| s.load).ok_or(BAD_STATE)?;
        let mut bytes = Bytes {
            data: state.to_vec(),
            at: 0,
        };
        let stream = clap_istream {
            ctx: &mut bytes as *mut _ as *mut c_void,
            read: Some(stream_read),
        };
        // SAFETY: main thread; the stream outlives the call.
        if !unsafe { load(self.plugin, &stream) } {
            return Err(BAD_STATE.into());
        }
        // These are the saved settings, not new ones.
        self.host.shared.wishes.take(DIRTY);
        Ok(())
    }

    fn idle(&mut self) {
        let host = self.host.shared.clone();
        if host.wishes.take(CALLBACK) {
            if let Some(callback) = self.table.on_main_thread {
                // SAFETY: main thread.
                unsafe { callback(self.plugin) };
            }
        }
        // An active plugin gets the same chance with every block.
        if self.active.is_none() && host.wishes.take(FLUSH) {
            self.flush(Vec::new());
        }
        if let Some(on_timer) = self.ext.timer.and_then(|t| t.on_timer) {
            let now = Instant::now();
            let due: Vec<u32> = lock(&host.timers)
                .1
                .iter_mut()
                .filter(|t| t.due <= now)
                .map(|t| {
                    t.due = now + t.period;
                    t.id
                })
                .collect();
            for id in due {
                // An earlier timer may have removed this one.
                if lock(&host.timers).1.iter().any(|t| t.id == id) {
                    // SAFETY: main thread; the lock is free again, so it may change its timers.
                    unsafe { on_timer(self.plugin, id) };
                }
            }
        }
        #[cfg(unix)]
        if let Some(on_fd) = self.ext.fd.and_then(|f| f.on_fd) {
            let wanted: Vec<(i32, libc::c_short)> = lock(&host.fds)
                .iter()
                .map(|&(fd, flags)| {
                    let bit = |flag, event| if flags & flag != 0 { event } else { 0 };
                    (
                        fd,
                        bit(CLAP_POSIX_FD_READ, libc::POLLIN)
                            | bit(CLAP_POSIX_FD_WRITE, libc::POLLOUT),
                    )
                })
                .collect();
            if !wanted.is_empty() {
                for (fd, events) in ready(&wanted) {
                    let bit = |event, flag| if events & event != 0 { flag } else { 0 };
                    let flags = bit(libc::POLLIN | libc::POLLHUP, CLAP_POSIX_FD_READ)
                        | bit(libc::POLLOUT, CLAP_POSIX_FD_WRITE)
                        | bit(libc::POLLERR | libc::POLLHUP, CLAP_POSIX_FD_ERROR);
                    if lock(&host.fds).iter().any(|f| f.0 == fd) {
                        // SAFETY: main thread; the lock is free again.
                        unsafe { on_fd(self.plugin, fd, flags) };
                    }
                }
            }
        }
        if host.wishes.take(WINDOW_GONE) {
            self.close_gui();
        }
    }

    fn has_timers(&self) -> bool {
        let shared = &self.host.shared;
        #[cfg(unix)]
        if !lock(&shared.fds).is_empty() {
            return true;
        }
        !lock(&shared.timers).1.is_empty()
    }

    fn events(&mut self) -> Vec<InstanceEvent> {
        self.collect();
        self.host.shared.wishes.events(&mut self.edited)
    }

    fn has_window(&self) -> bool {
        self.gui().is_some()
    }

    fn attach_window(&mut self, parent: usize, scale: f64) -> Result<(u32, u32, bool)> {
        self.close_gui();
        let gui = self.gui().ok_or(NO_WINDOW)?;
        let (Some(create), Some(set_parent)) = (gui.create, gui.set_parent) else {
            return Err(NO_WINDOW.into());
        };
        let failed = || "The plugin could not open its window.".to_owned();
        // SAFETY: main thread; the format is supported and no window exists.
        if !unsafe { create(self.plugin, WINDOW_API.as_ptr(), false) } {
            return Err(failed());
        }
        self.window = true;
        // Cocoa scales by itself.
        if let (Some(set_scale), false) = (gui.set_scale, cfg!(target_os = "macos")) {
            if scale.is_finite() && scale > 0.0 {
                // SAFETY: main thread, the window exists. Plugins may ignore it.
                unsafe { set_scale(self.plugin, scale) };
            }
        }
        let window = clap_window {
            api: WINDOW_API.as_ptr(),
            #[cfg(target_os = "linux")]
            specific: clap_window_handle { x11: parent as _ },
            #[cfg(not(target_os = "linux"))]
            specific: clap_window_handle {
                ptr: parent as *mut c_void,
            },
        };
        // SAFETY: main thread; the caller gives a window of this system.
        if !unsafe { set_parent(self.plugin, &window) } {
            self.close_gui();
            return Err(failed());
        }
        if let Some(show) = gui.show {
            // SAFETY: main thread, the window exists. Some answer false though it shows.
            unsafe { show(self.plugin) };
        }
        let Some((width, height)) = self.gui_size(&gui) else {
            self.close_gui();
            return Err(failed());
        };
        // SAFETY: main thread, the window exists.
        let can_resize = gui.can_resize.is_some_and(|f| unsafe { f(self.plugin) });
        // What it asked for until now is in the size already.
        self.host.shared.wishes.forget_window();
        self.host.shared.wishes.take(WINDOW_CLOSED | WINDOW_GONE);
        Ok((width, height, can_resize))
    }

    fn resize_window(&mut self, width: u32, height: u32) -> (u32, u32) {
        let (Some(gui), true) = (self.ext.gui, self.window) else {
            return (width, height);
        };
        let now = self.gui_size(&gui);
        if window_size(width, height).is_none() || now == Some((width, height)) {
            return now.unwrap_or((width, height));
        }
        let (mut w, mut h) = (width, height);
        // SAFETY: main thread, the window exists; both numbers are ours.
        unsafe {
            if gui.can_resize.is_some_and(|f| f(self.plugin)) {
                if let Some(adjust) = gui.adjust_size {
                    if !adjust(self.plugin, &mut w, &mut h) || window_size(w, h).is_none() {
                        (w, h) = (width, height);
                    }
                }
            }
            if let Some(set) = gui.set_size {
                set(self.plugin, w, h);
            }
        }
        self.gui_size(&gui).unwrap_or((w, h))
    }

    fn rescale_window(&mut self, scale: f64) {
        let set_scale = self.ext.gui.and_then(|gui| gui.set_scale);
        if let (Some(set_scale), true, false) = (set_scale, self.window, cfg!(target_os = "macos"))
        {
            // SAFETY: main thread, the window exists. Plugins may ignore it.
            unsafe { set_scale(self.plugin, scale) };
        }
    }

    fn detach_window(&mut self) {
        self.close_gui();
    }
}

impl Drop for ClapInstance {
    fn drop(&mut self) {
        if self.active.as_ref().is_some_and(|a| a.lease.lives()) {
            // A processor still points to the plugin. Better keep it than break it.
            return;
        }
        self.close_gui();
        self.stop();
        if let Some(destroy) = self.table.destroy {
            // SAFETY: main thread, not active; the plugin is not used again.
            unsafe { destroy(self.plugin) };
        }
        // SAFETY: dropped once, here; the plugin that used them is gone.
        unsafe {
            ManuallyDrop::drop(&mut self.host);
            ManuallyDrop::drop(&mut self.entry);
        }
    }
}

// The audio thread

fn buffers(ports: &Ports) -> Box<[clap_audio_buffer]> {
    (0..ports.len()).map(|port| buffer(ports, port)).collect()
}

fn buffer(ports: &Ports, port: usize) -> clap_audio_buffer {
    clap_audio_buffer {
        data32: ports.pointers(port),
        data64: null_mut(),
        channel_count: ports.channels(port) as u32,
        latency: 0,
        // All channels of a side chain hold one value.
        constant_mask: if ports.is_main(port) { 0 } else { u64::MAX },
    }
}

struct ClapProcessor {
    plugin: *const clap_plugin,
    start: unsafe extern "C" fn(*const clap_plugin) -> bool,
    stop: unsafe extern "C" fn(*const clap_plugin),
    process: unsafe extern "C" fn(*const clap_plugin, *const clap_process) -> i32,
    reset: Option<unsafe extern "C" fn(*const clap_plugin)>,
    flush: Option<
        unsafe extern "C" fn(
            *const clap_plugin,
            *const clap_input_events,
            *const clap_output_events,
        ),
    >,
    inputs: Ports,
    outputs: Ports,
    input_buffers: Box<[clap_audio_buffer]>,
    output_buffers: Box<[clap_audio_buffer]>,
    events: Vec<clap_event_param_value>,
    sink: RingSink,
    sample_rate: f64,
    position: i64,
    max_block: usize,
    started: bool,
    lease: Arc<Lease>,
}

// SAFETY: the format splits a plugin's functions between a main thread and an
// audio thread that run at the same time, and lets the audio thread change
// between calls. This type calls only functions of the audio thread, while the
// instance calls only those of the main thread and frees nothing before the
// lease ended. Buffers and events belong to this type alone; the pointers in
// `clap_audio_buffer` point into them. Cookies are only handed back.
unsafe impl Send for ClapProcessor {}

impl ClapProcessor {
    fn outputs_list(&mut self) -> clap_output_events {
        clap_output_events {
            ctx: &mut self.sink as *mut _ as *mut c_void,
            try_push: Some(ring_push),
        }
    }

    /// Hand the collected values over without audio.
    fn send_events(&mut self) {
        if let Some(flush) = self.flush {
            let output = self.outputs_list();
            let input = input_events(&self.events);
            // SAFETY: audio thread, active, not inside `process`.
            unsafe { flush(self.plugin, &input, &output) };
        }
        self.events.clear();
    }

    fn collect(&mut self, params: &[ParamChange], frames: usize) {
        self.events.clear();
        for change in params {
            let Some(range) = range(&self.sink.ranges, change.id).copied() else {
                continue;
            };
            if self.events.len() == self.events.capacity() {
                self.send_events();
            }
            let time = change.offset.min(frames.saturating_sub(1) as u32);
            self.events.push(range.event(change.value, time));
            // The format wants them in order of time; the caller's list nearly is.
            let mut i = self.events.len() - 1;
            while i > 0 && self.events[i - 1].header.time > time {
                self.events.swap(i - 1, i);
                i -= 1;
            }
        }
    }
}

impl Processor for ClapProcessor {
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        params: &[ParamChange],
    ) -> std::result::Result<(), ()> {
        if frames > self.max_block {
            return Err(());
        }
        let _audio = AudioScope::enter();
        self.collect(params, frames);
        if frames == 0 {
            self.send_events();
            return Ok(());
        }
        if !self.started {
            // SAFETY: audio thread, active and not started.
            self.started = unsafe { (self.start)(self.plugin) };
            if !self.started {
                return Err(());
            }
        }
        self.inputs.rearm();
        self.outputs.rearm();
        for (port, b) in self.input_buffers.iter_mut().enumerate() {
            *b = buffer(&self.inputs, port);
        }
        for (port, b) in self.output_buffers.iter_mut().enumerate() {
            *b = clap_audio_buffer {
                constant_mask: 0,
                ..buffer(&self.outputs, port)
            };
        }
        self.inputs.write(inputs, frames);
        // A plugin that writes nothing gives silence, not the last block.
        self.outputs.clear(frames);
        let seconds = self.position as f64 / self.sample_rate;
        let transport = transport(seconds);
        let output = self.outputs_list();
        let input = input_events(&self.events);
        let block = clap_process {
            steady_time: self.position,
            frames_count: frames as u32,
            transport: &transport,
            audio_inputs: self.input_buffers.as_ptr(),
            audio_outputs: self.output_buffers.as_mut_ptr(),
            audio_inputs_count: self.input_buffers.len() as u32,
            audio_outputs_count: self.output_buffers.len() as u32,
            in_events: &input,
            out_events: &output,
        };
        // SAFETY: audio thread, started; everything the block points to is
        // sized for `max_block` and outlives the call.
        let status = unsafe { (self.process)(self.plugin, &block) };
        self.events.clear();
        self.position = self.position.saturating_add(frames as i64);
        self.outputs.read(outputs, frames);
        if status == CLAP_PROCESS_ERROR {
            Err(())
        } else {
            Ok(())
        }
    }

    fn reset(&mut self) {
        let _audio = AudioScope::enter();
        if let Some(reset) = self.reset {
            // SAFETY: audio thread, active.
            unsafe { reset(self.plugin) };
        }
    }
}

impl Drop for ClapProcessor {
    fn drop(&mut self) {
        if self.started {
            let _audio = AudioScope::enter();
            // SAFETY: no block runs any more; the thread that drops this is the
            // audio thread from the plugin's view.
            unsafe { (self.stop)(self.plugin) };
        }
        self.lease.end();
    }
}

/// A song that always runs, at 120 beats per minute in 4/4.
fn transport(seconds: f64) -> clap_event_transport {
    let beats = seconds * 2.0;
    let bar = (beats / 4.0).floor();
    let fixed = |v: f64| (v * (1i64 << 31) as f64) as i64;
    clap_event_transport {
        header: clap_event_header {
            size: std::mem::size_of::<clap_event_transport>() as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_TRANSPORT,
            flags: 0,
        },
        flags: CLAP_TRANSPORT_HAS_TEMPO
            | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
            | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
            | CLAP_TRANSPORT_HAS_TIME_SIGNATURE
            | CLAP_TRANSPORT_IS_PLAYING,
        song_pos_beats: fixed(beats),
        song_pos_seconds: fixed(seconds),
        tempo: 120.0,
        tempo_inc: 0.0,
        loop_start_beats: 0,
        loop_end_beats: 0,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: fixed(bar * 4.0),
        bar_number: bar as i32,
        tsig_num: 4,
        tsig_denom: 4,
    }
}
