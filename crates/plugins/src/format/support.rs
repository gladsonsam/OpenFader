//! Parts both formats need.
use super::{InstanceEvent, Result};
use std::{
    cell::{Cell, UnsafeCell},
    collections::BTreeMap,
    ffi::{c_char, c_void},
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
};

/// Limits for numbers a plugin gives us.
/// One file can hold hundreds, and two or more classes for each.
pub const MAX_PLUGINS: u32 = 16_384;
pub const MAX_PARAMS: u32 = 65_536;
pub const MAX_PORTS: u32 = 64;
pub const MAX_PORT_CHANNELS: u32 = 64;
pub const MAX_STATE: usize = 512 << 20;
/// Counts the classes read from plugin files.
pub static FOUND: AtomicU32 = AtomicU32::new(0);
const MAX_WINDOW: u32 = 16_384;
/// Values on their way between the main and the audio thread.
pub const RING: usize = 4096;

pub const NO_PARAM: &str = "The plugin has no such setting.";
pub const READ_ONLY: &str = "This setting only shows a value.";
pub const NO_STATE: &str = "The plugin cannot save its settings.";
pub const BAD_STATE: &str = "The plugin did not accept the saved settings.";
pub const NO_WINDOW: &str = "This plugin has no window.";
pub const ACTIVE: &str = "The plugin is already running.";
pub const REFUSED_SETUP: &str = "The plugin does not run at this sample rate or block size.";
pub const BAD_PORTS: &str = "The plugin's inputs and outputs cannot be used.";
pub const NO_OUTPUT: &str = "The plugin has no audio output.";

// Threads

thread_local! {
    static IN_AUDIO: Cell<bool> = const { Cell::new(false) };
    static TOKEN: u8 = const { 0 };
}

/// Names the calling thread without allocating. 0 while the thread ends.
pub fn thread() -> usize {
    TOKEN.try_with(|t| t as *const u8 as usize).unwrap_or(0)
}

pub fn in_audio() -> bool {
    IN_AUDIO.try_with(Cell::get).unwrap_or(false)
}

/// While it lives, the calling thread is the audio thread for the plugin.
pub struct AudioScope(bool);

impl AudioScope {
    pub fn enter() -> Self {
        Self(IN_AUDIO.try_with(|a| a.replace(true)).unwrap_or(false))
    }
}

impl Drop for AudioScope {
    fn drop(&mut self) {
        let _ = IN_AUDIO.try_with(|a| a.set(self.0));
    }
}

/// Tells an instance whether its [`super::Processor`] still exists.
#[derive(Default)]
pub struct Lease(AtomicBool);

impl Lease {
    pub fn taken() -> Self {
        Self(AtomicBool::new(true))
    }
    pub fn end(&self) {
        self.0.store(false, Release);
    }
    pub fn lives(&self) -> bool {
        self.0.load(Acquire)
    }
}

// What a plugin asks for, from any thread

pub const RESTART: u32 = 1 << 0;
pub const PARAMS_CHANGED: u32 = 1 << 1;
pub const DIRTY: u32 = 1 << 2;
pub const CALLBACK: u32 = 1 << 3;
pub const FLUSH: u32 = 1 << 4;
pub const WINDOW_CLOSED: u32 = 1 << 5;
pub const WINDOW_GONE: u32 = 1 << 6;

#[derive(Default)]
pub struct Wishes {
    flags: AtomicU32,
    window: AtomicU64,
}

impl Wishes {
    pub fn add(&self, flags: u32) {
        self.flags.fetch_or(flags, AcqRel);
    }

    /// True when one of `flags` was set; they are cleared.
    pub fn take(&self, flags: u32) -> bool {
        self.flags.fetch_and(!flags, AcqRel) & flags != 0
    }

    pub fn window(&self, width: u32, height: u32) -> bool {
        let fits = window_size(width, height).is_some();
        if fits {
            self.window
                .store((u64::from(width) << 32) | u64::from(height), Release);
        }
        fits
    }

    pub fn forget_window(&self) {
        self.window.store(0, Release);
    }

    pub fn events(&self, edited: &mut BTreeMap<u32, f64>) -> Vec<InstanceEvent> {
        let mut events = Vec::new();
        if self.take(RESTART) {
            events.push(InstanceEvent::Restart);
        }
        if self.take(FLUSH) {
            events.push(InstanceEvent::Flush);
        }
        if self.take(PARAMS_CHANGED) {
            events.push(InstanceEvent::ParamsChanged);
        }
        events.extend(
            std::mem::take(edited)
                .into_iter()
                .map(|(id, value)| InstanceEvent::ParamEdited { id, value }),
        );
        if self.take(DIRTY) {
            events.push(InstanceEvent::Dirty);
        }
        let size = self.window.swap(0, AcqRel);
        if size != 0 {
            events.push(InstanceEvent::WindowSize {
                width: (size >> 32) as u32,
                height: size as u32,
            });
        }
        if self.take(WINDOW_CLOSED) {
            events.push(InstanceEvent::WindowClosed);
        }
        events
    }
}

pub fn window_size(width: u32, height: u32) -> Option<(u32, u32)> {
    let fits = |v| (1..=MAX_WINDOW).contains(&v);
    (fits(width) && fits(height)).then_some((width, height))
}

/// Whether plugin windows can exist in this session at all.
pub fn has_desktop() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
}

// Numbers and text

/// More than ten seconds of delay is a mistake.
pub fn sane_latency(samples: u32, sample_rate: f64) -> u32 {
    samples.min((sample_rate * 10.0) as u32)
}

pub fn unit(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clean(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    text.trim().to_owned()
}

/// Text in a fixed field, with or without its closing zero.
pub fn narrow(field: &[c_char]) -> String {
    let bytes: Vec<u8> = field
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    clean(&String::from_utf8_lossy(&bytes))
}

pub fn wide(field: &[u16]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    clean(&String::from_utf16_lossy(&field[..end]))
}

/// Bytes up to the closing zero, at most `limit`.
///
/// # Safety
/// `text` is null or points to a string that ends with a zero, or to at
/// least `limit` readable bytes.
pub unsafe fn bytes(text: *const c_char, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    if !text.is_null() {
        for i in 0..limit {
            // SAFETY: no zero was found before `i`, so the caller vouches for it.
            match unsafe { *text.add(i) } {
                0 => break,
                c => out.push(c as u8),
            }
        }
    }
    out
}

/// # Safety
/// As for [`bytes`], with a limit of 1024.
pub unsafe fn text(text: *const c_char) -> String {
    // SAFETY: passed on to the caller.
    clean(&String::from_utf8_lossy(&unsafe { bytes(text, 1024) }))
}

pub fn number(value: f64) -> String {
    format!("{value:.3}")
}

// Audio buffers

#[repr(C, align(64))]
struct Line(UnsafeCell<[f32; 16]>);

/// Zeroed channels of equal length, each starting on a 64 byte boundary.
struct Planes {
    lines: Box<[Line]>,
    per_channel: usize,
}

impl Planes {
    fn new(channels: usize, frames: usize) -> Self {
        // One spare line keeps a plugin that rounds up inside the buffer.
        let per_channel = frames.div_ceil(16) + 1;
        Self {
            lines: (0..channels * per_channel)
                .map(|_| Line(UnsafeCell::new([0.0; 16])))
                .collect(),
            per_channel,
        }
    }

    fn frames(&self) -> usize {
        (self.per_channel - 1) * 16
    }

    fn channel(&self, index: usize) -> *mut f32 {
        // The pointer is made from the whole slice, so it reaches all lines of the channel.
        assert!((index + 1) * self.per_channel <= self.lines.len());
        // SAFETY: checked above; lines are cells, so writing through it is allowed.
        unsafe { self.lines.as_ptr().add(index * self.per_channel) as *mut f32 }
    }
}

struct Port {
    first: usize,
    channels: usize,
}

/// Buffers for all inputs or all outputs of a plugin. The main port has its
/// own channels; every other port shares one block, silent for inputs and
/// thrown away for outputs.
pub struct Ports {
    main: Option<usize>,
    ports: Box<[Port]>,
    planes: Planes,
    pointers: Box<[Cell<*mut f32>]>,
}

impl Ports {
    pub fn new(channels: &[usize], main: Option<usize>, frames: usize) -> Self {
        let mut first = 0;
        let ports: Box<[Port]> = channels
            .iter()
            .map(|&channels| {
                let port = Port { first, channels };
                first += channels;
                port
            })
            .collect();
        let main = main.filter(|&m| m < ports.len());
        let own = main.map_or(0, |m| ports[m].channels);
        let ports = Self {
            main,
            planes: Planes::new(own + 1, frames),
            // One more, so that a port without channels still gets an address.
            pointers: (0..=first)
                .map(|_| Cell::new(std::ptr::null_mut()))
                .collect(),
            ports,
        };
        ports.rearm();
        ports
    }

    pub fn len(&self) -> usize {
        self.ports.len()
    }

    pub fn channels(&self, port: usize) -> usize {
        self.ports[port].channels
    }

    pub fn main_channels(&self) -> usize {
        self.main.map_or(0, |m| self.ports[m].channels)
    }

    pub fn is_main(&self, port: usize) -> bool {
        self.main == Some(port)
    }

    /// Channel addresses of one port, valid as long as `self`.
    pub fn pointers(&self, port: usize) -> *mut *mut f32 {
        // The pointer is made from the whole slice, so it reaches all channels of the port.
        // SAFETY: `first` is at most the index of the last, extra pointer.
        unsafe { (self.pointers.as_ptr() as *mut *mut f32).add(self.ports[port].first) }
    }

    /// Put the addresses back, whatever a plugin did to them.
    pub fn rearm(&self) {
        let spare = self.planes.channel(self.main_channels());
        for pointer in &self.pointers {
            pointer.set(spare);
        }
        if let Some(main) = self.main {
            let port = &self.ports[main];
            for channel in 0..port.channels {
                self.pointers[port.first + channel].set(self.planes.channel(channel));
            }
        }
    }

    pub fn clear(&self, frames: usize) {
        let frames = frames.min(self.planes.frames());
        for channel in 0..=self.main_channels() {
            // SAFETY: `frames` fits the channel and no reference into it exists.
            unsafe { std::ptr::write_bytes(self.planes.channel(channel), 0, frames) };
        }
    }

    /// Fill the main port; the shared block becomes silent again.
    pub fn write(&self, inputs: &[&[f32]], frames: usize) {
        self.clear(frames);
        for (channel, input) in inputs.iter().take(self.main_channels()).enumerate() {
            let n = frames.min(input.len()).min(self.planes.frames());
            // SAFETY: `n` fits both; ours is not visible to the caller, so they do not overlap.
            unsafe {
                std::ptr::copy_nonoverlapping(input.as_ptr(), self.planes.channel(channel), n)
            };
        }
    }

    pub fn read(&self, outputs: &mut [&mut [f32]], frames: usize) {
        let main = self.main_channels();
        for (channel, output) in outputs.iter_mut().enumerate() {
            let n = frames.min(output.len()).min(self.planes.frames());
            if channel < main {
                // SAFETY: `n` fits both and they do not overlap.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        self.planes.channel(channel),
                        output.as_mut_ptr(),
                        n,
                    )
                };
            } else {
                output[..n].fill(0.0);
            }
        }
    }
}

// Saved state

/// A byte stream a plugin reads or writes, with a position it can move.
#[derive(Default)]
pub struct Bytes {
    pub data: Vec<u8>,
    pub at: usize,
}

impl Bytes {
    pub fn read(&mut self, out: *mut c_void, size: usize) -> usize {
        let n = size.min(self.data.len().saturating_sub(self.at));
        if out.is_null() || n == 0 {
            return 0;
        }
        // SAFETY: the plugin offers `size` writable bytes at `out`; `n` is not more,
        // and `at + n` stays inside `data`.
        unsafe {
            std::ptr::copy_nonoverlapping(self.data.as_ptr().add(self.at), out as *mut u8, n)
        };
        self.at += n;
        n
    }

    /// Writes all or nothing. Data after the end of the stream is made of zeros.
    pub fn write(&mut self, from: *const c_void, size: usize) -> Result<()> {
        if size == 0 {
            return Ok(());
        }
        let end = self.at.checked_add(size).filter(|&end| end <= MAX_STATE);
        let (false, Some(end)) = (from.is_null(), end) else {
            return Err(NO_STATE.into());
        };
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        // SAFETY: the plugin offers `size` readable bytes at `from`; `data` was
        // made long enough and is ours alone.
        unsafe {
            std::ptr::copy_nonoverlapping(
                from as *const u8,
                self.data.as_mut_ptr().add(self.at),
                size,
            )
        };
        self.at = end;
        Ok(())
    }
}

// File descriptors a plugin waits for

/// Which of these are ready, without waiting.
#[cfg(unix)]
pub fn ready(wanted: &[(i32, libc::c_short)]) -> Vec<(i32, libc::c_short)> {
    let mut fds: Vec<libc::pollfd> = wanted
        .iter()
        .map(|&(fd, events)| libc::pollfd {
            fd,
            events,
            revents: 0,
        })
        .collect();
    // SAFETY: the array and its length belong together; a timeout of 0 returns at once.
    let count = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 0) };
    if count <= 0 {
        return Vec::new();
    }
    fds.into_iter()
        .filter(|p| p.revents != 0 && p.revents & libc::POLLNVAL == 0)
        .map(|p| (p.fd, p.revents))
        .collect()
}
