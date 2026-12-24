//! The main thread side of a VST3 plugin: its component and controller.
use super::{
    super::{support::*, Instance, InstanceEvent, Layout, Processor, Result, Setup},
    host::{pointer, rect_size, Frame, Handler, HostContext, Notes, Stream},
    processor::{Line, Rings, Vst3Processor},
    File,
};
use crate::model::ParamInfo;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::c_void,
    mem::ManuallyDrop,
    ptr::null_mut,
    rc::Rc,
    sync::{
        atomic::{
            AtomicU32, AtomicU64,
            Ordering::{Relaxed, Release},
        },
        Arc, Mutex, PoisonError,
    },
};
use vst3::{ComPtr, ComWrapper, Steinberg::Vst::*, Steinberg::*};

const FAILED: &str = "The plugin could not be started.";
const NO_VIEW: &str = "The plugin could not open its window.";

struct Meta {
    units: String,
    read_only: bool,
}

struct View {
    view: ComPtr<IPlugView>,
    frame: ComWrapper<Frame>,
}

struct Active {
    line: Arc<Line>,
    to_audio: rtrb::Producer<(u32, f64)>,
    /// Values put into `to_audio` so far.
    sent: u64,
    from_audio: rtrb::Consumer<(u32, f64)>,
}

/// The plugin's objects, released in this order.
struct Parts {
    view: Option<View>,
    /// The two halves when they talk to each other: component, controller.
    link: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    controller: Option<ComPtr<IEditController>>,
    /// The controller is an object of its own with its own state and end.
    separate: bool,
    audio: ComPtr<IAudioProcessor>,
    component: ComPtr<IComponent>,
    handler: ComWrapper<Handler>,
    host: ComWrapper<HostContext>,
    file: Rc<File>,
}

pub struct Vst3Instance {
    parts: ManuallyDrop<Parts>,
    notes: Arc<Notes>,
    spare: Vec<(u32, f64)>,
    meta: HashMap<u32, Meta>,
    /// Values the audio side has not got yet.
    pending: BTreeMap<u32, f64>,
    edited: BTreeMap<u32, f64>,
    active: Option<Active>,
    setup: Option<Setup>,
    latency: u32,
    /// It gave no view when it was asked for one.
    windowless: bool,
}

pub fn create(file: Rc<File>, class: &TUID) -> Result<Vst3Instance> {
    let component = file
        .create::<IComponent>(class)
        .ok_or("This plugin is not in the file.")?;
    let host = ComWrapper::new(HostContext::default());
    // SAFETY: first call; the context is counted and lives as long as the parts.
    if unsafe { component.initialize(pointer(&host)) } != kResultOk {
        return Err(FAILED.into());
    }
    let Some(audio) = component.cast::<IAudioProcessor>() else {
        // SAFETY: ends what `initialize` began.
        unsafe { component.terminate() };
        return Err(FAILED.into());
    };
    let notes = Notes::new();
    // From here `drop` takes everything down in order.
    let mut instance = Vst3Instance {
        parts: ManuallyDrop::new(Parts {
            view: None,
            link: None,
            controller: None,
            separate: false,
            audio,
            component,
            handler: ComWrapper::new(Handler(notes.clone())),
            host,
            file,
        }),
        notes,
        spare: Vec::with_capacity(RING),
        meta: HashMap::new(),
        pending: BTreeMap::new(),
        edited: BTreeMap::new(),
        active: None,
        setup: None,
        latency: 0,
        windowless: false,
    };
    instance.connect();
    instance.read_params();
    Ok(instance)
}

impl Vst3Instance {
    /// Find or make the controller and introduce the two halves.
    fn connect(&mut self) {
        let parts = &mut *self.parts;
        parts.controller = parts.component.cast();
        if parts.controller.is_none() {
            let mut class: TUID = [0; 16];
            // SAFETY: initialized; `class` is ours.
            if unsafe { parts.component.getControllerClassId(&mut class) } == kResultOk {
                parts.controller = parts
                    .file
                    .create::<IEditController>(&class)
                    // SAFETY: first call on a new object.
                    .filter(|c| unsafe { c.initialize(pointer(&parts.host)) } == kResultOk);
                parts.separate = parts.controller.is_some();
            }
        }
        // A plugin without controller still makes sound; it has no settings.
        let Some(controller) = &parts.controller else {
            return;
        };
        // SAFETY: initialized; the handler is counted and lives as long as the parts.
        unsafe { controller.setComponentHandler(pointer(&parts.handler)) };
        if !parts.separate {
            return;
        }
        if let (Some(a), Some(b)) = (parts.component.cast(), controller.cast()) {
            let (a, b): (ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>) = (a, b);
            // SAFETY: both are valid and stay so until they are disconnected in `drop`.
            unsafe {
                a.connect(b.as_ptr());
                b.connect(a.as_ptr());
            }
            parts.link = Some((a, b));
        }
        if let Ok(Some(state)) = self.component_state() {
            self.tell_controller(state);
        }
    }

    /// `None` when the component has no state.
    fn component_state(&self) -> Result<Option<Vec<u8>>> {
        let stream = Stream::new(Vec::new());
        // SAFETY: initialized; allowed at any time after. The stream is counted.
        let result = unsafe { self.parts.component.getState(pointer(&stream)) };
        if result == kResultOk {
            Ok(Some(stream.take()))
        } else if result == kNotImplemented {
            Ok(None)
        } else {
            Err(NO_STATE.into())
        }
    }

    /// Give the controller the settings of the component.
    fn tell_controller(&self, state: Vec<u8>) {
        if let (Some(controller), true) = (&self.parts.controller, self.parts.separate) {
            // SAFETY: initialized. Plugins may refuse; then they do it by message.
            unsafe { controller.setComponentState(pointer(&Stream::new(state))) };
        }
    }

    fn infos(&self) -> Vec<ParameterInfo> {
        let Some(controller) = &self.parts.controller else {
            return Vec::new();
        };
        // SAFETY: main thread, initialized.
        let count = unsafe { controller.getParameterCount() }.clamp(0, MAX_PARAMS as i32);
        (0..count)
            .filter_map(|index| {
                // SAFETY: numbers and characters only, so zero is a valid value.
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                // SAFETY: as above; `info` is ours.
                (unsafe { controller.getParameterInfo(index, &mut info) } == kResultOk)
                    .then_some(info)
            })
            .collect()
    }

    fn read_params(&mut self) {
        self.meta = self
            .infos()
            .iter()
            .map(|info| {
                (
                    info.id,
                    Meta {
                        units: wide(&info.units),
                        read_only: read_only(info),
                    },
                )
            })
            .collect();
    }

    fn units(&self) -> HashMap<i32, String> {
        let info = self
            .parts
            .controller
            .as_ref()
            .and_then(|c| c.cast::<IUnitInfo>());
        let Some(info) = info else {
            return HashMap::new();
        };
        // SAFETY: main thread, initialized.
        let count = unsafe { info.getUnitCount() }.clamp(0, MAX_PARAMS as i32);
        (0..count)
            .filter_map(|index| {
                // SAFETY: numbers and characters only, so zero is a valid value.
                let mut unit: UnitInfo = unsafe { std::mem::zeroed() };
                // SAFETY: as above; `unit` is ours.
                (unsafe { info.getUnitInfo(index, &mut unit) } == kResultOk && unit.id != 0)
                    .then(|| (unit.id, wide(&unit.name)))
            })
            .collect()
    }

    fn text(&self, id: u32, value: f64, units: &str) -> String {
        let mut buffer: String128 = [0; 128];
        let written = self.parts.controller.as_ref().is_some_and(|c| {
            // SAFETY: main thread, initialized; `buffer` is ours.
            unsafe { c.getParamStringByValue(id, value, &mut buffer) == kResultOk }
        });
        let mut text = wide(&buffer);
        if !written || text.is_empty() {
            text = number(value);
        }
        if !units.is_empty() && !text.ends_with(units) {
            text.push(' ');
            text.push_str(units);
        }
        text
    }

    /// Set the controller's value without hearing about it.
    fn tell_value(&self, id: u32, value: f64) {
        if let Some(controller) = &self.parts.controller {
            self.notes.quietly(id, || {
                // SAFETY: main thread, initialized. The answer is not reliable:
                // some plugins say no and do it.
                unsafe { controller.setParamNormalized(id, value) };
            });
        }
    }

    /// Move values between the plugin's window, us and the audio side.
    fn exchange(&mut self) {
        self.notes.take(&mut self.spare);
        for (id, value) in self.spare.drain(..) {
            self.pending.insert(id, value);
            self.edited.insert(id, value);
        }
        let mut heard = BTreeMap::new();
        if let Some(active) = &mut self.active {
            while let Some((&id, &value)) = self.pending.first_key_value() {
                if active.to_audio.push((id, value)).is_err() {
                    break;
                }
                active.sent += 1;
                self.pending.pop_first();
            }
            while let Ok((id, value)) = active.from_audio.pop() {
                heard.insert(id, value);
            }
            if active.line.lost.swap(0, Relaxed) != 0 {
                self.notes.wishes.add(PARAMS_CHANGED);
            }
        }
        for (id, value) in heard {
            let value = unit(value);
            // Meters come this way; the plugin's window wants them.
            self.tell_value(id, value);
            if self.meta.get(&id).is_some_and(|m| !m.read_only) {
                self.edited.insert(id, value);
            }
        }
    }

    fn bus_channels(&self, dir: BusDirection) -> Result<Vec<usize>> {
        let audio = MediaTypes_::kAudio as MediaType;
        // SAFETY: main thread, initialized.
        let count = unsafe { self.parts.component.getBusCount(audio, dir) };
        if !(0..=MAX_PORTS as i32).contains(&count) {
            return Err(BAD_PORTS.into());
        }
        (0..count)
            .map(|index| {
                // SAFETY: numbers and characters only, so zero is a valid value.
                let mut info: BusInfo = unsafe { std::mem::zeroed() };
                // SAFETY: as above; `info` is ours.
                let result = unsafe {
                    self.parts
                        .component
                        .getBusInfo(audio, dir, index, &mut info)
                };
                if result != kResultOk
                    || !(0..=MAX_PORT_CHANNELS as i32).contains(&info.channelCount)
                {
                    return Err(BAD_PORTS.to_owned());
                }
                Ok(info.channelCount as usize)
            })
            .collect()
    }

    fn arrangements(&self, dir: BusDirection, channels: &[usize]) -> Vec<SpeakerArrangement> {
        channels
            .iter()
            .enumerate()
            .map(|(index, &channels)| {
                let mut found = 0;
                // SAFETY: main thread, initialized; `found` is ours.
                let result = unsafe {
                    self.parts
                        .audio
                        .getBusArrangement(dir, index as i32, &mut found)
                };
                if result == kResultOk {
                    found
                } else {
                    speakers(channels).first().copied().unwrap_or(0)
                }
            })
            .collect()
    }

    /// Ask for `channels` in and out; else keep what the plugin proposes.
    fn choose_buses(&self, channels: usize) -> Result<()> {
        let fits = || -> Result<bool> {
            let main = |list: Vec<usize>| list.first().copied().unwrap_or(0);
            Ok(main(self.bus_channels(INPUT)?) == channels
                && main(self.bus_channels(OUTPUT)?) == channels)
        };
        if fits()? {
            return Ok(());
        }
        for &wanted in speakers(channels) {
            if self.ask(Some(wanted))? && fits()? {
                return Ok(());
            }
        }
        // It may have changed to something near; confirm whatever it is.
        self.ask(None)?;
        let outputs = self.bus_channels(OUTPUT)?;
        if channels == 1 && outputs.first().is_some_and(|&n| n > 2) {
            self.ask(Some(SpeakerArr::kStereo))?;
        }
        Ok(())
    }

    fn ask(&self, main: Option<SpeakerArrangement>) -> Result<bool> {
        let mut inputs = self.arrangements(INPUT, &self.bus_channels(INPUT)?);
        let mut outputs = self.arrangements(OUTPUT, &self.bus_channels(OUTPUT)?);
        if let Some(main) = main {
            for list in [&mut inputs, &mut outputs] {
                if let Some(first) = list.first_mut() {
                    *first = main;
                }
            }
        }
        // SAFETY: main thread, not active; lists and lengths belong together.
        Ok(unsafe {
            self.parts.audio.setBusArrangements(
                inputs.as_mut_ptr(),
                inputs.len() as i32,
                outputs.as_mut_ptr(),
                outputs.len() as i32,
            )
        } == kResultOk)
    }

    /// Only the main input and output are used.
    fn activate_buses(&self) {
        for media in [MediaTypes_::kAudio, MediaTypes_::kEvent] {
            for dir in [INPUT, OUTPUT] {
                // SAFETY: main thread, initialized, not active.
                unsafe {
                    let count = self.parts.component.getBusCount(media as MediaType, dir);
                    for index in 0..count.clamp(0, MAX_PORTS as i32) {
                        let on = media == MediaTypes_::kAudio && index == 0;
                        self.parts
                            .component
                            .activateBus(media as MediaType, dir, index, on.into());
                    }
                }
            }
        }
    }

    fn start(&mut self, setup: Setup) -> Result<(Vst3Processor, Layout)> {
        if self.active.is_some() {
            return Err(ACTIVE.into());
        }
        let max_block = setup.max_block.max(1);
        let (Ok(block), true) = (i32::try_from(max_block), setup.sample_rate > 0.0) else {
            return Err(REFUSED_SETUP.into());
        };
        let sample32 = SymbolicSampleSizes_::kSample32 as i32;
        // SAFETY: main thread, initialized.
        if unsafe { self.parts.audio.canProcessSampleSize(sample32) } != kResultOk {
            return Err(REFUSED_SETUP.into());
        }
        self.choose_buses(setup.channels)?;
        let (inputs, outputs) = (self.bus_channels(INPUT)?, self.bus_channels(OUTPUT)?);
        let main = |list: &[usize]| list.first().copied().unwrap_or(0);
        let layout = Layout {
            inputs: main(&inputs),
            outputs: main(&outputs),
        };
        if layout.outputs == 0 {
            return Err(NO_OUTPUT.into());
        }
        self.activate_buses();
        let mut process_setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: sample32,
            maxSamplesPerBlock: block,
            sampleRate: setup.sample_rate,
        };
        // SAFETY: main thread, not active; the struct outlives the call.
        if unsafe { self.parts.audio.setupProcessing(&mut process_setup) } != kResultOk {
            return Err(REFUSED_SETUP.into());
        }
        // SAFETY: set up just now.
        let result = unsafe { self.parts.component.setActive(1) };
        if result != kResultOk && result != kNotImplemented {
            // SAFETY: undoes the call above, whatever it did.
            unsafe { self.parts.component.setActive(0) };
            return Err(REFUSED_SETUP.into());
        }
        // SAFETY: active.
        self.latency = unsafe { self.parts.audio.getLatencySamples() };
        // SAFETY: active. Many plugins do not implement it, so the answer says nothing.
        unsafe { self.parts.audio.setProcessing(1) };
        // Whatever it asked for while starting is taken into account now.
        self.notes.wishes.take(RESTART);
        self.setup = Some(setup);

        let (to_audio, from_main) = rtrb::RingBuffer::new(RING);
        let (to_main, from_audio) = rtrb::RingBuffer::new(RING);
        let line = Arc::new(Line {
            lease: Lease::taken(),
            lost: AtomicU32::new(0),
            taken: AtomicU64::new(0),
            outdated: AtomicU64::new(0),
            left: Mutex::new(None),
        });
        self.active = Some(Active {
            line: line.clone(),
            to_audio,
            sent: 0,
            from_audio,
        });
        self.exchange();
        let ports = |list: &[usize]| Ports::new(list, Some(0), max_block);
        let processor = Vst3Processor::new(
            self.parts.audio.clone(),
            (ports(&inputs), ports(&outputs)),
            self.meta.len(),
            Rings { from_main, to_main },
            (setup.sample_rate, max_block),
            line,
        );
        Ok((processor, layout))
    }

    /// After the processor is gone.
    fn stop(&mut self) {
        self.exchange();
        let Some(active) = self.active.take() else {
            return;
        };
        // What the audio side never saw waits for the next start.
        let left = active
            .line
            .left
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut left) = left {
            while let Some((id, value)) = active.line.next(&mut left) {
                self.pending.entry(id).or_insert(value);
            }
        }
        // SAFETY: active; the processor stopped processing and is gone.
        unsafe { self.parts.component.setActive(0) };
    }

    /// Bring waiting values into the component while there is no audio.
    fn settle(&mut self) {
        self.exchange();
        if self.active.is_some() || self.pending.is_empty() {
            return;
        }
        let setup = self.setup.unwrap_or(Setup {
            sample_rate: 48_000.0,
            max_block: 512,
            channels: 2,
        });
        // More values than the ring holds need another round.
        for _ in 0..=self.pending.len() / RING {
            let Ok((mut processor, _)) = self.start(setup) else {
                return;
            };
            // A short silent block carries the values. The format also allows a
            // block without samples, but some plugins do not read it.
            let frames = setup.max_block.clamp(1, 64);
            let _ = processor.process(&[], &mut [], frames, &[]);
            drop(processor);
            self.stop();
        }
    }

    fn new_view(&self) -> Option<ComPtr<IPlugView>> {
        let controller = self.parts.controller.as_ref().filter(|_| has_desktop())?;
        // SAFETY: main thread, initialized; the view comes with a reference for us.
        unsafe {
            let view = ComPtr::from_raw(controller.createView(ViewType::kEditor))?;
            (view.isPlatformTypeSupported(PLATFORM) == kResultTrue).then_some(view)
        }
    }

    fn close_view(&mut self) {
        if let Some(View { view, frame }) = self.parts.view.take() {
            // SAFETY: main thread; the view was attached. It keeps the frame
            // until it has closed: on Linux the frame is also its event loop,
            // where it takes its timers back now. The frame outlives both.
            unsafe {
                view.removed();
                view.setFrame(null_mut());
            }
            drop(view);
            frame.stop();
            self.notes.wishes.forget_window();
        }
    }
}

const INPUT: BusDirection = BusDirections_::kInput as BusDirection;
const OUTPUT: BusDirection = BusDirections_::kOutput as BusDirection;

#[cfg(windows)]
const PLATFORM: FIDString = kPlatformTypeHWND;
#[cfg(target_os = "macos")]
const PLATFORM: FIDString = kPlatformTypeNSView;
#[cfg(target_os = "linux")]
const PLATFORM: FIDString = kPlatformTypeX11EmbedWindowID;

fn read_only(info: &ParameterInfo) -> bool {
    info.flags & ParameterInfo_::ParameterFlags_::kIsReadOnly as i32 != 0
}

/// Speaker layouts to try for a number of channels.
fn speakers(channels: usize) -> &'static [SpeakerArrangement] {
    use SpeakerArr::*;
    match channels {
        1 => &[kMono],
        2 => &[kStereo],
        3 => &[k30Cine],
        4 => &[k40Music, k40Cine],
        5 => &[k50],
        6 => &[k51, k60Cine],
        7 => &[k70Cine, k61Cine],
        8 => &[k71Music, k71Cine],
        _ => &[],
    }
}

fn view_size(view: &ComPtr<IPlugView>) -> Option<(u32, u32)> {
    let mut rect = ViewRect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: main thread; `rect` is ours.
    (unsafe { view.getSize(&mut rect) } == kResultOk)
        .then(|| rect_size(&rect))
        .flatten()
}

// Saved state: a mark, a version, two lengths, then the component's and the
// controller's own bytes.

const MARK: &[u8; 4] = b"OFV3";
const VERSION: u32 = 1;
const HEAD: usize = 24;

fn pack(component: &[u8], controller: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEAD + component.len() + controller.len());
    out.extend_from_slice(MARK);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(component.len() as u64).to_le_bytes());
    out.extend_from_slice(&(controller.len() as u64).to_le_bytes());
    out.extend_from_slice(component);
    out.extend_from_slice(controller);
    out
}

fn unpack(state: &[u8]) -> Option<(&[u8], &[u8])> {
    let head = state.get(..HEAD)?;
    let number = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap_or_default());
    if &head[..4] != MARK || head[4..8] != VERSION.to_le_bytes() {
        return None;
    }
    let body = &state[HEAD..];
    let component = usize::try_from(number(8)).ok()?;
    let controller = usize::try_from(number(16)).ok()?;
    (component.checked_add(controller)? == body.len()).then(|| body.split_at(component))
}

impl Instance for Vst3Instance {
    fn params(&self) -> Vec<ParamInfo> {
        let Some(controller) = &self.parts.controller else {
            return Vec::new();
        };
        let groups = self.units();
        self.infos()
            .iter()
            .filter(|info| info.flags & ParameterInfo_::ParameterFlags_::kIsHidden as i32 == 0)
            .map(|info| {
                // SAFETY: main thread, initialized.
                let value = unit(unsafe { controller.getParamNormalized(info.id) });
                ParamInfo {
                    id: info.id,
                    name: wide(&info.title),
                    group: groups.get(&info.unitId).cloned().unwrap_or_default(),
                    value,
                    default: unit(info.defaultNormalizedValue),
                    steps: info.stepCount.max(0) as u32,
                    text: self.text(info.id, value, &wide(&info.units)),
                    read_only: read_only(info),
                    choices: Vec::new(),
                }
            })
            .collect()
    }

    fn param_text(&self, id: u32, value: f64) -> String {
        self.meta
            .get(&id)
            .map_or_else(String::new, |meta| self.text(id, unit(value), &meta.units))
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<()> {
        if self.meta.get(&id).ok_or(NO_PARAM)?.read_only {
            return Err(READ_ONLY.into());
        }
        let value = unit(value);
        self.exchange();
        self.tell_value(id, value);
        if self.active.is_none() {
            self.pending.insert(id, value);
        }
        Ok(())
    }

    fn activate(&mut self, setup: Setup) -> Result<(Box<dyn Processor>, Layout)> {
        if self.active.is_none() {
            // Values set while stopped may change the latency, which counts from the start.
            self.setup = Some(setup);
            self.settle();
        }
        let (processor, layout) = self.start(setup)?;
        Ok((Box::new(processor), layout))
    }

    fn deactivate(&mut self, processor: Box<dyn Processor>) {
        drop(processor);
        if self.active.as_ref().is_some_and(|a| !a.line.lease.lives()) {
            self.stop();
        }
    }

    fn latency(&self) -> u32 {
        self.latency
    }

    fn save_state(&mut self) -> Result<Option<Vec<u8>>> {
        self.settle();
        let Some(component) = self.component_state()? else {
            return Ok(None);
        };
        let stream = Stream::new(Vec::new());
        if let (Some(controller), true) = (&self.parts.controller, self.parts.separate) {
            // SAFETY: main thread, initialized; the stream is counted. Most
            // controllers have nothing of their own to save.
            if unsafe { controller.getState(pointer(&stream)) } != kResultOk {
                stream.take();
            }
        }
        Ok(Some(pack(&component, &stream.take())))
    }

    fn load_state(&mut self, state: &[u8]) -> Result<()> {
        let (component, controller) = unpack(state).ok_or("The saved settings are damaged.")?;
        // Older values must not come after the new state.
        self.exchange();
        self.pending.clear();
        if let Some(active) = &self.active {
            active.line.outdated.store(active.sent, Release);
        }
        let stream = Stream::new(component.to_vec());
        // SAFETY: main thread, initialized; the stream is counted.
        let result = unsafe { self.parts.component.setState(pointer(&stream)) };
        if result != kResultOk {
            return Err(BAD_STATE.into());
        }
        self.tell_controller(component.to_vec());
        if let (Some(own), true, false) = (
            &self.parts.controller,
            self.parts.separate,
            controller.is_empty(),
        ) {
            let stream = Stream::new(controller.to_vec());
            // SAFETY: main thread, initialized; the stream is counted. This
            // is about the window, so a refusal is not a failure.
            unsafe { own.setState(pointer(&stream)) };
        }
        // These are the saved settings, not new ones.
        self.notes.wishes.take(DIRTY);
        Ok(())
    }

    fn idle(&mut self) {
        self.exchange();
        self.parts.file.host.idle();
        self.parts.host.idle();
        if let Some(view) = &self.parts.view {
            view.frame.idle();
        }
        self.exchange();
    }

    fn has_timers(&self) -> bool {
        // An open window counts by itself.
        self.parts.file.host.has_timers() || self.parts.host.has_timers()
    }

    fn events(&mut self) -> Vec<InstanceEvent> {
        self.exchange();
        let events = self.notes.wishes.events(&mut self.edited);
        if events.contains(&InstanceEvent::ParamsChanged) {
            self.read_params();
        }
        events
    }

    fn has_window(&self) -> bool {
        // Only a view can tell, and making one can be slow. So most plugins are
        // believed to have one until the user asks for it.
        !self.windowless && self.parts.controller.is_some() && has_desktop()
    }

    fn attach_window(&mut self, parent: usize, scale: f64) -> Result<(u32, u32, bool)> {
        self.close_view();
        let view = self.new_view();
        self.windowless = view.is_none();
        let view = view.ok_or(NO_WINDOW)?;
        let frame = Frame::new(self.notes.clone());
        // SAFETY for this block: main thread. The frame is counted and kept
        // until the view is closed; the caller gives a window of this system.
        unsafe {
            view.setFrame(pointer(&frame));
            if let (Some(support), false) = (
                view.cast::<IPlugViewContentScaleSupport>(),
                cfg!(target_os = "macos"),
            ) {
                if scale.is_finite() && scale > 0.0 {
                    support.setContentScaleFactor(scale as f32);
                }
            }
            if view.attached(parent as *mut c_void, PLATFORM) != kResultOk {
                view.setFrame(null_mut());
                drop(view);
                frame.stop();
                return Err(NO_VIEW.into());
            }
        }
        let size = view_size(&view);
        // SAFETY: as above.
        let can_resize = unsafe { view.canResize() } == kResultTrue;
        self.parts.view = Some(View { view, frame });
        let Some((width, height)) = size else {
            self.close_view();
            return Err(NO_VIEW.into());
        };
        // What it asked for until now is in the size already.
        self.notes.wishes.forget_window();
        Ok((width, height, can_resize))
    }

    fn resize_window(&mut self, width: u32, height: u32) -> (u32, u32) {
        let Some(View { view, .. }) = &self.parts.view else {
            return (width, height);
        };
        let now = view_size(view);
        if window_size(width, height).is_none() || now == Some((width, height)) {
            return now.unwrap_or((width, height));
        }
        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        // SAFETY: main thread, attached; `rect` is ours.
        unsafe {
            if view.canResize() != kResultTrue {
                return now.unwrap_or((width, height));
            }
            view.checkSizeConstraint(&mut rect);
            if let Some(size) = rect_size(&rect).filter(|&size| Some(size) != now) {
                view.onSize(&mut rect);
                return size;
            }
        }
        now.unwrap_or((width, height))
    }

    fn rescale_window(&mut self, scale: f64) {
        let view = self.parts.view.as_ref();
        let support = view.and_then(|v| v.view.cast::<IPlugViewContentScaleSupport>());
        if let (Some(support), false) = (support, cfg!(target_os = "macos")) {
            // SAFETY: main thread, attached. The plugin asks for its new size.
            unsafe { support.setContentScaleFactor(scale as f32) };
        }
    }

    fn detach_window(&mut self) {
        self.close_view();
    }
}

impl Drop for Vst3Instance {
    fn drop(&mut self) {
        if self.active.as_ref().is_some_and(|a| a.line.lease.lives()) {
            // A processor still uses the plugin. Better keep it than break it.
            return;
        }
        self.close_view();
        self.stop();
        let parts = &mut *self.parts;
        // SAFETY: main thread, not active. Each half ends once, in reverse
        // order; after that the parts are only released.
        unsafe {
            if let Some(controller) = &parts.controller {
                controller.setComponentHandler(null_mut());
            }
            if let Some((component, controller)) = parts.link.take() {
                component.disconnect(controller.as_ptr());
                controller.disconnect(component.as_ptr());
            }
            if let (Some(controller), true) = (&parts.controller, parts.separate) {
                controller.terminate();
            }
            parts.component.terminate();
            parts.host.stop();
            ManuallyDrop::drop(&mut self.parts);
        }
    }
}
