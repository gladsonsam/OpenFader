//! Windows around the plugins' own views. Main thread only.
use crate::format::{Instance, Result};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "cocoa.rs"]
mod system;
#[cfg(windows)]
#[path = "win32.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod system;

use system::Window;

/// Errors of the window system shall not end the process. Again after a plugin
/// may have changed that.
#[cfg(target_os = "linux")]
pub use system::catch_errors;
#[cfg(not(target_os = "linux"))]
pub fn catch_errors() {}

const NO_WINDOW: &str = "The plugin window could not be opened.";
/// A size the plugin does not take is corrected when the user has let go.
const STILL: Duration = Duration::from_millis(250);

type Size = (u32, u32);

/// An open window with the view of one plugin in it.
pub struct PluginWindow {
    window: Window,
    scale: f64,
    size: Size,
    /// What the plugin made of the last size, and when that was.
    unfit: Option<(Size, Instant)>,
    /// Corrected once already. A window manager may insist on it.
    refused: Option<Size>,
}

impl PluginWindow {
    pub fn open(instance: &mut dyn Instance, title: &str) -> Result<Self> {
        if !instance.has_window() {
            return Err("This plugin has no window.".into());
        }
        let title: String = title.chars().filter(|c| !c.is_control()).collect();
        let mut window = Window::open(&title)?;
        // An error leaves no view behind, so the window may go.
        let scale = window.scale();
        let attached = instance.attach_window(window.parent(), scale);
        catch_errors();
        let (width, height, resizable) = attached?;
        window.show((width, height), resizable);
        Ok(Self {
            window,
            scale,
            size: (width, height),
            unfit: None,
            refused: None,
        })
    }

    pub fn close(self, instance: &mut dyn Instance) {
        // The view goes before the window it is in.
        instance.detach_window();
    }

    pub fn raise(&mut self) {
        self.window.raise();
    }

    /// The plugin has a new size already.
    pub fn plugin_resized(&mut self, size: Size) {
        self.size = size;
        self.unfit = None;
        self.window.resize(size);
    }

    /// Follow what the user did. False when the window shall close.
    pub fn follow(&mut self, instance: &mut dyn Instance) -> bool {
        self.window.look();
        if self.window.closed() {
            return false;
        }
        let scale = self.window.scale();
        if scale != self.scale {
            self.scale = scale;
            instance.rescale_window(scale);
        }
        let size = self.window.size();
        if size != self.size {
            self.size = size;
            let taken = instance.resize_window(size.0, size.1);
            self.unfit = (taken != size).then(|| (taken, Instant::now()));
        }
        if let Some((taken, since)) = self.unfit {
            if since.elapsed() >= STILL {
                self.unfit = None;
                if self.refused != Some(size) {
                    self.refused = Some(size);
                    self.size = taken;
                    self.window.resize(taken);
                }
            }
        }
        true
    }
}
