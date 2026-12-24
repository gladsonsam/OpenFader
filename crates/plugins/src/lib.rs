//! Audio plugins in processes of their own.
//!
//! `openfader-plugin-host` loads plugins and runs one chain per process.
//! The process that owns the audio exchanges blocks with it through [`link`].
//! A plugin that crashes or hangs therefore takes down one chain only.
#![cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]

pub mod dialog;
pub mod fallback;
pub mod link;
pub mod model;
pub mod protocol;
mod shm;
mod wake;

#[cfg(feature = "host")]
pub mod chain;
#[cfg(feature = "host")]
pub mod format;
#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
mod host_loop;
#[cfg(all(feature = "host", target_os = "macos"))]
mod objc;
#[cfg(feature = "host")]
mod priority;
#[cfg(feature = "host")]
pub mod render;
pub mod scan;
#[cfg(feature = "host")]
mod window;
