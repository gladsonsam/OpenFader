//! VST3 plugins.
// The type behind the enums of the format is not the same on every system.
#![allow(clippy::unnecessary_cast)]
mod changes;
mod host;
mod instance;
mod processor;

use super::{
    binary::{Binary, Registry},
    support::*,
    Instance, Module, Result,
};
use crate::model::{Format, PluginInfo, PluginRef};
use host::HostContext;
use std::{
    ffi::{c_void, CStr},
    mem::ManuallyDrop,
    path::{Path, PathBuf},
    rc::Rc,
};
use vst3::{ComPtr, ComWrapper, Interface, Steinberg::*};

/// An open plugin file with its class factory.
struct File {
    factory: ManuallyDrop<ComPtr<IPluginFactory>>,
    exit: Option<unsafe extern "system" fn() -> bool>,
    path: String,
    // Closed before `host` goes: the plugin code may keep the pointer without
    // counting it and use it until it is unloaded.
    _binary: Binary,
    host: ComWrapper<HostContext>,
}

impl Drop for File {
    fn drop(&mut self) {
        self.host.stop();
        // SAFETY: dropped once, here, while the library is still open. Every
        // instance held this file, so nothing of the plugin is left.
        unsafe {
            ManuallyDrop::drop(&mut self.factory);
            if let Some(exit) = self.exit {
                exit();
            }
        }
    }
}

impl File {
    /// A new object of class `id`, seen through interface `I`.
    fn create<I: Interface>(&self, id: &TUID) -> Option<ComPtr<I>> {
        let mut object: *mut c_void = std::ptr::null_mut();
        // SAFETY: both ids are 16 bytes; on success `object` is an `I` with
        // one reference for us.
        unsafe {
            let result =
                self.factory
                    .createInstance(id.as_ptr(), I::IID.as_ptr() as *const _, &mut object);
            if result != kResultOk {
                return None;
            }
            ComPtr::from_raw(object as *mut I)
        }
    }
}

struct Vst3Module(Rc<File>);

thread_local! {
    static OPEN: Registry<File> = Registry::new();
}

pub fn load(path: &Path) -> Result<Box<dyn Module>> {
    let file = OPEN.with(|open| open.get(path, || open_file(path)))?;
    Ok(Box::new(Vst3Module(file)))
}

type Entry = unsafe extern "system" fn(*mut c_void) -> bool;

/// Names of the start and end function and whether they have to exist.
#[cfg(windows)]
const ENTRY: (&CStr, &CStr, bool) = (c"InitDll", c"ExitDll", false);
#[cfg(target_os = "macos")]
const ENTRY: (&CStr, &CStr, bool) = (c"bundleEntry", c"bundleExit", true);
#[cfg(target_os = "linux")]
const ENTRY: (&CStr, &CStr, bool) = (c"ModuleEntry", c"ModuleExit", true);

fn open_file(path: &Path) -> Result<File> {
    let binary = Binary::open(&library_in(path)?)?;
    let (entry, exit) = (binary.function(ENTRY.0), binary.function(ENTRY.1));
    let factory = binary.function(c"GetPluginFactory");
    let (Some(factory), true) = (factory, !ENTRY.2 || entry.is_some()) else {
        return Err("This file has no VST3 plugin.".into());
    };
    if let Some(entry) = entry {
        // SAFETY: the format gives this name this type. `InitDll` takes no
        // argument; with the one calling convention of 64 bit Windows an
        // extra one is not seen.
        let started = unsafe { std::mem::transmute::<*mut c_void, Entry>(entry)(binary.handle()) };
        if !started {
            return Err("The plugin file refused to start.".into());
        }
    }
    // SAFETY: as above, for the end function and the factory.
    let (exit, factory) = unsafe {
        (
            exit.map(|f| {
                std::mem::transmute::<*mut c_void, unsafe extern "system" fn() -> bool>(f)
            }),
            std::mem::transmute::<*mut c_void, unsafe extern "system" fn() -> *mut IPluginFactory>(
                factory,
            )(),
        )
    };
    // SAFETY: the function returns a factory with a reference for us, or null.
    let Some(factory) = (unsafe { ComPtr::from_raw(factory) }) else {
        if let Some(exit) = exit {
            // SAFETY: started above and not used again.
            unsafe { exit() };
        }
        return Err("This file has no VST3 plugin.".into());
    };
    let host = ComWrapper::new(HostContext::default());
    if let (Some(factory), Some(context)) = (
        factory.cast::<IPluginFactory3>(),
        host.as_com_ref::<FUnknown>(),
    ) {
        // SAFETY: `context` lives until after the library is closed.
        unsafe { factory.setHostContext(context.as_ptr()) };
    }
    Ok(File {
        factory: ManuallyDrop::new(factory),
        exit,
        path: path.to_string_lossy().into_owned(),
        _binary: binary,
        host,
    })
}

/// The library for this computer in a bundle; a plain file is the library.
fn library_in(path: &Path) -> Result<PathBuf> {
    if cfg!(target_os = "macos") || path.is_file() {
        return Ok(path.into());
    }
    let (folders, ending): (&[&str], &str) = match (cfg!(windows), cfg!(target_arch = "aarch64")) {
        (true, false) => (&["x86_64-win"], "vst3"),
        (true, true) => (&["arm64x-win", "arm64-win", "arm64ec-win"], "vst3"),
        (false, false) => (&["x86_64-linux"], "so"),
        (false, true) => (&["aarch64-linux"], "so"),
    };
    for folder in folders {
        let folder = path.join("Contents").join(folder);
        if let Some(name) = path.file_stem() {
            let mut name = name.to_os_string();
            name.push(".");
            name.push(ending);
            if folder.join(&name).is_file() {
                return Ok(folder.join(name));
            }
        }
        // A renamed bundle keeps the old name inside.
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|file| {
                file.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(ending))
            })
            .collect();
        files.sort();
        if let Some(file) = files.into_iter().next() {
            return Ok(file);
        }
    }
    let old = ["x86-win", "i386-linux", "i686-linux"];
    if old.iter().any(|f| path.join("Contents").join(f).is_dir()) {
        return Err(super::binary::OLD.into());
    }
    Err("This plugin is not made for this kind of computer.".into())
}

struct ClassInfo {
    id: TUID,
    category: String,
    name: String,
    sub: String,
    vendor: String,
    version: String,
}

const AUDIO_CLASS: &str = "Audio Module Class";

impl File {
    fn class(&self, index: i32) -> Option<ClassInfo> {
        FOUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY for the three calls: `index` is below the count; the structs
        // hold numbers and characters only, so zero is a valid value.
        if let Some(factory) = self.factory.cast::<IPluginFactory3>() {
            let mut info: PClassInfoW = unsafe { std::mem::zeroed() };
            if unsafe { factory.getClassInfoUnicode(index, &mut info) } == kResultOk {
                return Some(ClassInfo {
                    id: info.cid,
                    category: narrow(&info.category),
                    name: wide(&info.name),
                    sub: narrow(&info.subCategories),
                    vendor: wide(&info.vendor),
                    version: wide(&info.version),
                });
            }
        }
        if let Some(factory) = self.factory.cast::<IPluginFactory2>() {
            let mut info: PClassInfo2 = unsafe { std::mem::zeroed() };
            if unsafe { factory.getClassInfo2(index, &mut info) } == kResultOk {
                return Some(ClassInfo {
                    id: info.cid,
                    category: narrow(&info.category),
                    name: narrow(&info.name),
                    sub: narrow(&info.subCategories),
                    vendor: narrow(&info.vendor),
                    version: narrow(&info.version),
                });
            }
        }
        let mut info: PClassInfo = unsafe { std::mem::zeroed() };
        (unsafe { self.factory.getClassInfo(index, &mut info) } == kResultOk).then(|| ClassInfo {
            id: info.cid,
            category: narrow(&info.category),
            name: narrow(&info.name),
            sub: String::new(),
            vendor: String::new(),
            version: String::new(),
        })
    }

    fn audio_classes(&self) -> Vec<ClassInfo> {
        // SAFETY: the factory is valid as long as `self`.
        let count = unsafe { self.factory.countClasses() }.clamp(0, MAX_PLUGINS as i32);
        (0..count)
            .filter_map(|index| self.class(index))
            .filter(|class| class.category == AUDIO_CLASS)
            .collect()
    }
}

impl Module for Vst3Module {
    fn plugins(&self) -> Vec<PluginInfo> {
        // SAFETY: characters and a number only, so zero is a valid value.
        let mut maker: PFactoryInfo = unsafe { std::mem::zeroed() };
        // SAFETY: the factory is valid as long as `self`.
        unsafe { self.0.factory.getFactoryInfo(&mut maker) };
        let maker = narrow(&maker.vendor);
        self.0
            .audio_classes()
            .into_iter()
            .map(|class| {
                let categories: Vec<String> = class
                    .sub
                    .split('|')
                    .map(|c| c.trim().to_owned())
                    .filter(|c| !c.is_empty())
                    .collect();
                let has = |name: &str| categories.iter().any(|c| c == name);
                PluginInfo {
                    effect: has("Fx") || !(has("Instrument") || has("Generator")),
                    plugin: PluginRef {
                        format: Format::Vst3,
                        id: class_text(&class.id),
                        name: class.name,
                        vendor: if class.vendor.is_empty() {
                            maker.clone()
                        } else {
                            class.vendor
                        },
                        version: class.version,
                        path: self.0.path.clone(),
                    },
                    categories,
                }
            })
            .collect()
    }

    fn create(&self, id: &str) -> Result<Box<dyn Instance>> {
        let class = class_id(id).ok_or("This plugin is not in the file.")?;
        Ok(Box::new(instance::create(self.0.clone(), &class)?))
    }
}

/// Where each printed byte is in memory; Windows turns the first groups around.
const ORDER: [usize; 16] = if cfg!(windows) {
    [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]
} else {
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
};

/// The same text for the same plugin on every system.
fn class_text(id: &TUID) -> String {
    ORDER
        .iter()
        .map(|&i| format!("{:02X}", id[i] as u8))
        .collect()
}

fn class_id(text: &str) -> Option<TUID> {
    if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut id: TUID = [0; 16];
    for (i, &at) in ORDER.iter().enumerate() {
        id[at] = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()? as _;
    }
    Some(id)
}
