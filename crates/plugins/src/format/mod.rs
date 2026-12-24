//! One interface over the plugin formats.
//!
//! [`Module`] and [`Instance`] stay on the thread that made them, the main
//! thread of the plugin host. [`Processor`] goes to its audio thread.
use crate::model::{Format, ParamInfo, PluginInfo};
use std::path::Path;

mod binary;
pub mod clap;
mod support;
pub mod vst3;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setup {
    pub sample_rate: f64,
    pub max_block: usize,
    /// Channels of the chain. The plugin may settle for another number.
    pub channels: usize,
}

/// What the plugin accepted for its main input and output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub inputs: usize,
    pub outputs: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamChange {
    pub id: u32,
    /// 0 to 1.
    pub value: f64,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InstanceEvent {
    /// Deactivate and activate again, then read latency and layout again.
    Restart,
    /// Changed by the plugin or in its window.
    ParamEdited {
        id: u32,
        value: f64,
    },
    ParamsChanged,
    /// An active plugin has values to hand over and needs a block for it.
    Flush,
    /// The state changed in a way no parameter shows.
    Dirty,
    /// The plugin asks for this content size in pixels.
    WindowSize {
        width: u32,
        height: u32,
    },
    WindowClosed,
}

/// A loaded plugin file.
pub trait Module {
    fn plugins(&self) -> Vec<PluginInfo>;
    fn create(&self, id: &str) -> Result<Box<dyn Instance>>;
}

pub trait Instance {
    fn params(&self) -> Vec<ParamInfo>;
    fn param_text(&self, id: u32, value: f64) -> String;
    /// Tell the plugin's controller about a value that also goes to the
    /// processor. While inactive this is the only way to set a value.
    fn set_param(&mut self, id: u32, value: f64) -> Result<()>;
    /// All buffers are allocated here, none in [`Processor::process`].
    fn activate(&mut self, setup: Setup) -> Result<(Box<dyn Processor>, Layout)>;
    /// Give back the processor of the last `activate` after its last block.
    fn deactivate(&mut self, processor: Box<dyn Processor>);
    /// Samples; valid while active.
    fn latency(&self) -> u32;
    /// `None` when the plugin has no state; an error when saving failed.
    fn save_state(&mut self) -> Result<Option<Vec<u8>>>;
    /// Also valid while active.
    fn load_state(&mut self, state: &[u8]) -> Result<()>;
    /// Run timers and callbacks the plugin asked for. Called about every 10 ms.
    fn idle(&mut self);
    /// The plugin has timers or files that only [`Instance::idle`] looks after.
    fn has_timers(&self) -> bool {
        false
    }
    /// Events since the last call.
    fn events(&mut self) -> Vec<InstanceEvent>;
    fn has_window(&self) -> bool {
        false
    }
    /// Attach the plugin's view to a native parent: `HWND`, `NSView*` or an
    /// X11 window id. Returns the content size and whether it can be resized.
    fn attach_window(&mut self, _parent: usize, _scale: f64) -> Result<(u32, u32, bool)> {
        Err("This plugin has no window.".into())
    }
    /// The parent has a new size. Returns the size the plugin accepted.
    fn resize_window(&mut self, width: u32, height: u32) -> (u32, u32) {
        (width, height)
    }
    /// The window is on a screen with another scale now.
    fn rescale_window(&mut self, _scale: f64) {}
    fn detach_window(&mut self) {}
}

pub trait Processor: Send {
    /// Audio thread. No allocation, lock or system call on our side.
    /// `inputs` and `outputs` have the channel counts of [`Layout`]; every
    /// channel holds `frames` samples. `Err` means the plugin refused.
    #[allow(clippy::result_unit_err)]
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        params: &[ParamChange],
    ) -> std::result::Result<(), ()>;
    /// Forget all audio (a jump in the recording).
    fn reset(&mut self);
}

/// Load a plugin file or bundle.
pub fn load(format: Format, path: &Path) -> Result<Box<dyn Module>> {
    match format {
        Format::Clap => clap::load(path),
        Format::Vst3 => vst3::load(path),
    }
}

/// Classes read from plugin files by this process, to see that a large file
/// goes on.
pub fn found_so_far() -> u32 {
    support::FOUND.load(std::sync::atomic::Ordering::Relaxed)
}

pub use crate::model::format_of;
