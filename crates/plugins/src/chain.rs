//! One chain of plugins.
//!
//! [`Chain`] lives on the main thread and owns the plugin instances. [`Runner`]
//! lives on the audio thread and owns their processors. They talk through
//! rings only, and whatever the audio thread no longer needs goes back to the
//! main thread to be destroyed there.
use crate::{
    fallback::{Level, CEILING},
    format::{Instance, InstanceEvent, Layout, ParamChange, Processor, Result, Setup},
    model::{ParamInfo, PluginRef, SlotSpec, SlotStatus, MAX_CHAIN_CHANNELS, MAX_SLOTS},
    protocol::{ChainStatus, Event},
    wake::Ringer,
    window::{catch_errors, PluginWindow},
};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    collections::HashMap,
    ops::RangeInclusive,
    rc::Rc,
    time::{Duration, Instant},
};

/// Every change of the chain fades this long, in seconds.
const FADE: f64 = 0.005;
/// Longest delay of one plugin, in seconds.
const LONGEST_DELAY: f64 = 10.0;
/// +24 dBFS. Nothing sensible is louder.
const LOUDEST: f32 = 15.848_932;
/// Most channels of a plugin's main input or output.
const MAX_PORT: usize = 32;
/// Parameters of one plugin that change within one block.
const MAX_CHANGES: usize = 256;
/// A plugin that refuses this many blocks in a row is turned off.
const REFUSALS: u32 = 8;
/// A parameter with this many steps may be shown as a list.
const LIST_STEPS: RangeInclusive<u32> = 2..=24;
/// Most texts of such lists for one plugin, and the longest time to ask for them.
const MAX_CHOICES: usize = 2048;
const CHOICES_TIME: Duration = Duration::from_millis(100);
const COMMANDS: usize = 1024;
/// Places kept free for commands that are not parameter values.
const RESERVED: usize = 64;
/// The shown load follows the real one over this time, in seconds.
const LOAD_TIME: f32 = 0.3;

/// Names a unit. A slot gets a new one each time its plugin is activated.
type Key = u64;

enum Command {
    Plan(Box<Plan>),
    Bypass(Key, bool),
    Param(Key, u32, f64),
    /// Give the processor back; the sound passes with the same delay.
    Detach(Key),
    /// Answer when every parameter value before this has reached its plugin.
    Sync(u64),
}

enum Returned {
    Plan(Box<Plan>),
    Processor(Key, Box<dyn Processor>),
    Synced(u64),
}

enum Report {
    Load(Key, f32),
    Fault(Key, Fault),
    Total(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Refused,
    Unusable,
}

/// The whole order with the units that are new. It comes back with those that
/// were taken out.
struct Plan {
    order: Vec<Key>,
    units: Vec<Unit>,
}

/// A delay of a fixed number of samples.
struct Line {
    channels: Vec<Vec<f32>>,
    at: usize,
}

impl Line {
    fn new(channels: usize, length: usize) -> Self {
        Self {
            channels: vec![vec![0.0; length]; channels],
            at: 0,
        }
    }

    fn run(&mut self, inputs: &[Vec<f32>], outputs: &mut [Vec<f32>], frames: usize) {
        let mut end = self.at;
        for ((line, input), output) in self.channels.iter_mut().zip(inputs).zip(outputs) {
            let (mut at, mut done) = (self.at, 0);
            while done < frames {
                let n = (frames - done).min(line.len() - at);
                output[done..done + n].copy_from_slice(&line[at..at + n]);
                line[at..at + n].copy_from_slice(&input[done..done + n]);
                done += n;
                at = (at + n) % line.len();
            }
            end = at;
        }
        self.at = end;
    }

    fn clear(&mut self) {
        self.channels.iter_mut().for_each(|line| line.fill(0.0));
    }
}

/// Value of a fade after `i + 1` more samples.
fn ramp(from: f32, up: bool, step: f32, i: usize) -> f32 {
    let way = step * (i + 1) as f32;
    if up {
        (from + way).min(1.0)
    } else {
        (from - way).max(0.0)
    }
}

/// One plugin as the audio thread sees it.
struct Unit {
    key: Key,
    latency: usize,
    line: Option<Line>,
    processor: Option<Box<dyn Processor>>,
    layout: Layout,
    channels: usize,
    silence: Vec<f32>,
    outputs: Vec<Vec<f32>>,
    dry: Vec<Vec<f32>>,
    params: Vec<ParamChange>,
    step: f32,
    bypass: bool,
    detaching: bool,
    fault: Option<Fault>,
    /// Blocks refused in a row.
    refused: u32,
    /// It refused one, and has not been faded out since.
    skips: bool,
    told: bool,
    /// 1 is the plugin, 0 the same signal without it but with its delay.
    wet: f32,
    /// 1 is in the chain, 0 is not there at all.
    here: f32,
    leaving: bool,
    /// Samples until everything inside is filled and it may be heard.
    warm: usize,
    /// Last good sample of each channel, to fade from when it fails.
    held: [f32; MAX_CHAIN_CHANNELS],
    /// What the plugin does to the level, and the gain of the signal that
    /// stands in for it when it fails or starts again.
    level: Level,
    stand_in: f32,
    load: f32,
}

impl Unit {
    fn failing(&self) -> bool {
        self.fault.is_some() || self.skips
    }

    fn works(&self) -> bool {
        self.processor.is_some() && !self.failing()
    }

    fn wanted(&self) -> bool {
        self.works() && !self.bypass && !self.detaching
    }

    fn change(&mut self, id: u32, value: f64) -> bool {
        if let Some(change) = self.params.iter_mut().find(|change| change.id == id) {
            change.value = value;
        } else if self.params.len() < MAX_CHANGES {
            self.params.push(ParamChange {
                id,
                value,
                offset: 0,
            });
        } else {
            return false;
        }
        true
    }

    /// Run the plugin. The result is in `outputs`.
    fn run(&mut self, audio: &[Vec<f32>], frames: usize) {
        let Some(processor) = self.processor.as_mut().filter(|_| self.fault.is_none()) else {
            self.params.clear();
            return;
        };
        let mut inputs: [&[f32]; MAX_PORT] = [&[]; MAX_PORT];
        for (i, input) in inputs.iter_mut().enumerate().take(self.layout.inputs) {
            *input = match self.channels {
                // One channel goes to both sides.
                1 if i < 2 => &audio[0][..frames],
                n if i < n => &audio[i][..frames],
                _ => &self.silence[..frames],
            };
        }
        let mut outputs: [&mut [f32]; MAX_PORT] = std::array::from_fn(|_| Default::default());
        for (output, buffer) in outputs.iter_mut().zip(&mut self.outputs) {
            *output = &mut buffer[..frames];
        }
        let result = processor.process(
            &inputs[..self.layout.inputs],
            &mut outputs[..self.layout.outputs],
            frames,
            &self.params,
        );
        self.params.clear();
        if frames == 0 {
            // Only for the values. Some plugins do not know blocks without
            // samples, and what they answer says nothing.
            return;
        }
        if result.is_err() {
            // The dry signal stands in until it works again.
            self.skips = true;
            self.refused += 1;
            if self.refused >= REFUSALS {
                self.fault = Some(Fault::Refused);
            }
            return;
        }
        self.refused = 0;
        // Back in from silence only, or there would be a jump.
        self.skips &= self.wet > 0.0;
        let used = self.outputs.iter().take(self.channels);
        if used
            .flat_map(|buffer| &buffer[..frames])
            .fold(false, |bad, x| bad | x.is_nan() | (x.abs() > LOUDEST))
        {
            self.fault = Some(Fault::Unusable);
        }
    }

    fn process(&mut self, audio: &mut [Vec<f32>], frames: usize) {
        let audio = &mut audio[..self.channels];
        self.run(audio, frames);
        match &mut self.line {
            Some(line) => line.run(audio, &mut self.dry, frames),
            None => {
                for (dry, input) in self.dry.iter_mut().zip(audio.iter()) {
                    dry[..frames].copy_from_slice(&input[..frames]);
                }
            }
        }
        self.stand_in(frames);
        let (on, good, last) = (self.wanted(), self.works(), frames - 1);
        let steady = self.here == 1.0 && !self.leaving && self.wet == f32::from(u8::from(on));
        if steady && on {
            for (dry, wet) in self.dry.iter().zip(&self.outputs).take(self.channels) {
                self.level.follow(&dry[..frames], &wet[..frames]);
            }
        }
        for (channel, sound) in audio.iter_mut().enumerate() {
            let sound = &mut sound[..frames];
            let plugin = &self.outputs[channel][..frames];
            let dry = &self.dry[channel][..frames];
            if steady {
                sound.copy_from_slice(if on { plugin } else { dry });
            } else {
                for (i, x) in sound.iter_mut().enumerate() {
                    let wet = ramp(self.wet, on, self.step, i);
                    let plugin = if good { plugin[i] } else { self.held[channel] };
                    let through = plugin * wet + dry[i] * (1.0 - wet);
                    let here = self.here_at(i);
                    *x = *x * (1.0 - here) + through * here;
                }
            }
            if good {
                self.held[channel] = plugin[last];
            }
        }
        if !steady {
            self.wet = ramp(self.wet, on, self.step, last);
            self.here = self.here_at(last);
            self.warm = self.warm.saturating_sub(frames);
        }
    }

    /// Without a limiter or a cut the sound could be far louder. Only a bypass
    /// by hand gives the untouched signal.
    fn stand_in(&mut self, frames: usize) {
        if self.failing() && self.wet == 0.0 {
            self.level.recover(frames);
        }
        let failed = (self.failing() || self.detaching) && !self.bypass;
        let target = if failed { self.level.gain() } else { 1.0 };
        if self.wet == 1.0 {
            // Not heard yet.
            self.stand_in = target;
        }
        let (from, up) = (self.stand_in, target > self.stand_in);
        if !failed && from == 1.0 {
            return;
        }
        let gain = |i| {
            let gain = ramp(from, up, self.step, i);
            if up {
                gain.min(target)
            } else {
                gain.max(target)
            }
        };
        let limit = if failed { CEILING } else { LOUDEST };
        for dry in self.dry.iter_mut().take(self.channels) {
            for (i, x) in dry[..frames].iter_mut().enumerate() {
                *x = (*x * gain(i)).clamp(-limit, limit);
            }
        }
        self.stand_in = gain(frames - 1);
    }

    fn here_at(&self, i: usize) -> f32 {
        if self.leaving {
            ramp(self.here, false, self.step, i)
        } else if i < self.warm {
            self.here
        } else {
            ramp(self.here, true, self.step, i - self.warm)
        }
    }

    /// End every fade now; nobody hears a jump.
    fn settle(&mut self) {
        self.wet = f32::from(u8::from(self.wanted()));
        self.here = f32::from(u8::from(!self.leaving));
        self.warm = 0;
    }

    fn reset(&mut self) {
        if let Some(processor) = self.processor.as_mut().filter(|_| self.fault.is_none()) {
            processor.reset();
        }
        if let Some(line) = &mut self.line {
            line.clear();
        }
        self.held = [0.0; MAX_CHAIN_CHANNELS];
    }
}

/// Audio side of a chain. Nothing in here allocates, locks or waits.
pub struct Runner {
    commands: Consumer<Command>,
    returned: Producer<Returned>,
    reports: Producer<Report>,
    units: Vec<Unit>,
    /// Always empty; the new order is put together in it.
    next: Vec<Unit>,
    /// Waits for the units it took out to fade.
    spent: Option<Box<Plan>>,
    /// Waits for the output to be silent: units change places in it.
    turning: Option<Box<Plan>>,
    /// Samples the output stays silent after that, and its level.
    hold: usize,
    gain: f32,
    step: f32,
    rate: f32,
    synced: Option<u64>,
    load: f32,
    since_report: usize,
}

impl Runner {
    /// `audio` has one buffer for each channel of the chain, `frames` is 1 to
    /// the largest block. `reset` forgets all audio first.
    pub fn process(&mut self, audio: &mut [Vec<f32>], frames: usize, reset: bool) {
        let start = Instant::now();
        flush_denormals();
        self.read_commands();
        if reset {
            self.settle();
            self.units.iter_mut().for_each(|unit| unit.reset());
        }
        for x in audio.iter_mut().flat_map(|channel| &mut channel[..frames]) {
            if !x.is_finite() {
                *x = 0.0;
            }
        }
        let time = frames as f32 / self.rate;
        let k = (time / LOAD_TIME).min(1.0);
        let mut before = Instant::now();
        for unit in &mut self.units {
            flush_denormals();
            unit.process(audio, frames);
            let now = Instant::now();
            unit.load += ((now - before).as_secs_f32() / time - unit.load) * k;
            before = now;
        }
        self.dip(audio, frames);
        self.tidy();
        self.load += (start.elapsed().as_secs_f32() / time - self.load) * k;
        self.since_report += frames;
        if self.since_report as f32 > self.rate / 4.0 {
            self.report();
        }
    }

    /// No audio is flowing: changes take effect at once, and parameter values
    /// reach the plugins with an empty block.
    pub fn quiet(&mut self) {
        flush_denormals();
        self.read_commands();
        for unit in &mut self.units {
            // Before saving, plugins also hand over what their windows changed.
            if !unit.params.is_empty() || self.synced.is_some() {
                unit.run(&[const { Vec::new() }; MAX_CHAIN_CHANNELS], 0);
            }
        }
        self.settle();
        self.tidy();
        if self.load != 0.0 {
            self.load = 0.0;
            self.units.iter_mut().for_each(|unit| unit.load = 0.0);
            self.report();
        }
    }

    fn report(&mut self) {
        self.since_report = 0;
        for unit in &self.units {
            let _ = self.reports.push(Report::Load(unit.key, unit.load));
        }
        let _ = self.reports.push(Report::Total(self.load));
    }

    /// Samples from input to output at this moment.
    pub fn latency(&self) -> usize {
        let counted = self
            .units
            .iter()
            .filter(|unit| !unit.leaving && unit.warm == 0);
        counted.map(|unit| unit.latency).sum()
    }

    pub fn load(&self) -> f32 {
        self.load
    }

    fn read_commands(&mut self) {
        while let Ok(command) = self.commands.peek() {
            match *command {
                Command::Plan(_) => {
                    if self.spent.is_some() || self.turning.is_some() {
                        return;
                    }
                }
                Command::Param(key, id, value) => {
                    let unit = self.units.iter_mut().find(|unit| unit.key == key);
                    if unit.is_some_and(|unit| !unit.change(id, value)) {
                        // Full; the rest goes with the next block.
                        return;
                    }
                }
                Command::Bypass(key, bypass) => {
                    if let Some(unit) = self.units.iter_mut().find(|unit| unit.key == key) {
                        unit.bypass = bypass;
                    }
                }
                Command::Detach(key) => {
                    if let Some(unit) = self.units.iter_mut().find(|unit| unit.key == key) {
                        unit.detaching = true;
                    }
                }
                Command::Sync(number) => self.synced = Some(number),
            }
            if let Ok(Command::Plan(plan)) = self.commands.pop() {
                self.begin(plan);
            }
        }
    }

    fn begin(&mut self, plan: Box<Plan>) {
        let place = |unit: &Unit| plan.order.iter().position(|key| *key == unit.key);
        let kept = self.units.iter().filter_map(place);
        if kept.is_sorted() {
            self.splice(plan);
        } else {
            self.turning = Some(plan);
        }
    }

    /// Put new units in and mark the ones to leave. Those that stay keep their
    /// order, so nothing else is heard.
    fn splice(&mut self, mut plan: Box<Plan>) {
        let Plan { order, units } = &mut *plan;
        let mut wanted = order.iter();
        for mut unit in self.units.drain(..) {
            if order.contains(&unit.key) {
                for key in wanted.by_ref().take_while(|key| **key != unit.key) {
                    take_unit(units, *key, &mut self.next);
                }
            } else {
                unit.leaving = true;
            }
            self.next.push(unit);
        }
        for key in wanted {
            take_unit(units, *key, &mut self.next);
        }
        if self.hold > 0 {
            // The sound from before the last turn needs that much longer to
            // get out.
            let new = self
                .next
                .iter()
                .filter(|unit| unit.here == 0.0 && !unit.leaving);
            self.hold += new.map(|unit| unit.latency).sum::<usize>();
        }
        std::mem::swap(&mut self.units, &mut self.next);
        self.spent = Some(plan);
    }

    /// The output is silent: everything changes at once.
    fn turn(&mut self) {
        let Some(plan) = self.turning.take() else {
            return;
        };
        self.splice(plan);
        self.units.iter_mut().for_each(|unit| unit.settle());
        if let Some(plan) = &self.spent {
            let place = |key| plan.order.iter().position(|other| *other == key);
            self.units.sort_unstable_by_key(|unit| place(unit.key));
        }
        self.hold = self.latency();
    }

    fn dip(&mut self, audio: &mut [Vec<f32>], frames: usize) {
        let down = self.turning.is_some();
        if !down && self.hold == 0 && self.gain == 1.0 {
            return;
        }
        let at = |i: usize| match i < self.hold && !down {
            true => 0.0,
            false if down => ramp(self.gain, false, self.step, i),
            false => ramp(self.gain, true, self.step, i - self.hold),
        };
        for channel in audio {
            for (i, x) in channel[..frames].iter_mut().enumerate() {
                *x *= at(i);
            }
        }
        self.gain = at(frames - 1);
        if !down {
            self.hold = self.hold.saturating_sub(frames);
        } else if self.gain == 0.0 {
            self.turn();
        }
    }

    fn settle(&mut self) {
        self.turn();
        self.hold = 0;
        self.gain = 1.0;
        self.units.iter_mut().for_each(|unit| unit.settle());
    }

    /// Send back what is no longer needed, and tell about failures. What does
    /// not fit into a ring stays until the next block.
    fn tidy(&mut self) {
        for unit in &mut self.units {
            if let (Some(fault), false) = (unit.fault, unit.told) {
                unit.told = self.reports.push(Report::Fault(unit.key, fault)).is_ok();
            }
            if unit.detaching && unit.wet == 0.0 && !self.returned.is_full() {
                if let Some(processor) = unit.processor.take() {
                    let _ = self.returned.push(Returned::Processor(unit.key, processor));
                }
            }
        }
        if let Some(plan) = &mut self.spent {
            let gone = |unit: &Unit| unit.leaving && unit.here == 0.0;
            while let Some(at) = self.units.iter().position(gone) {
                plan.units.push(self.units.remove(at));
            }
        }
        if !self.units.iter().any(|unit| unit.leaving) && !self.returned.is_full() {
            if let Some(plan) = self.spent.take() {
                let _ = self.returned.push(Returned::Plan(plan));
            }
        }
        if !self.returned.is_full() {
            if let Some(number) = self.synced.take() {
                let _ = self.returned.push(Returned::Synced(number));
            }
        }
    }
}

fn take_unit(units: &mut Vec<Unit>, key: Key, to: &mut Vec<Unit>) {
    if let Some(at) = units.iter().position(|unit| unit.key == key) {
        to.push(units.swap_remove(at));
    }
}

/// Very small numbers make some processors a hundred times slower. Plugins may
/// change this setting, so it is made before each of them.
fn flush_denormals() {
    // SAFETY: sets the two flush bits of this thread's floating point control
    // register and leaves the others alone.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut control = 0u32;
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut control, options(nostack));
        control |= 0x8040;
        std::arch::asm!("ldmxcsr [{}]", in(reg) &control, options(nostack));
    }
    // SAFETY: as above.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let mut control: u64;
        std::arch::asm!("mrs {}, fpcr", out(reg) control, options(nomem, nostack));
        control |= 1 << 24;
        std::arch::asm!("msr fpcr, {}", in(reg) control, options(nomem, nostack));
    }
}

/// The texts of every parameter that is a choice between names. Parameters
/// beyond the limits have none.
fn choices(instance: &dyn Instance, params: &[ParamInfo]) -> HashMap<u32, Vec<String>> {
    let start = Instant::now();
    let mut found = HashMap::new();
    let mut asked = 0;
    for param in params.iter().filter(|p| LIST_STEPS.contains(&p.steps)) {
        asked += param.steps as usize + 1;
        if asked > MAX_CHOICES {
            break;
        }
        let mut texts = Vec::new();
        for step in 0..=param.steps {
            if start.elapsed() > CHOICES_TIME {
                return found;
            }
            let text = instance.param_text(param.id, f64::from(step) / f64::from(param.steps));
            if text.trim().is_empty() {
                break;
            }
            texts.push(text);
        }
        let complete = texts.len() == param.steps as usize + 1;
        if complete && texts.iter().any(|t| t.trim().parse::<f64>().is_err()) {
            found.insert(param.id, texts);
        }
    }
    found
}

/// Makes the instance for a plugin.
pub type Loader = Rc<dyn Fn(&PluginRef) -> Result<Box<dyn Instance>>>;

struct Slot {
    spec: SlotSpec,
    instance: Option<Box<dyn Instance>>,
    /// Below the instance, because it has to go after it.
    window: Option<PluginWindow>,
    key: Key,
    /// Its processor is with the audio side or on the way there.
    active: bool,
    detaching: bool,
    /// Set while the processor is on its way back; it did not see them.
    late: Vec<(u32, f64)>,
    error: Option<String>,
    /// The plugin closed its view by itself.
    window_gone: bool,
    /// Asked once: some plugins take long to answer.
    has_window: bool,
    /// Asked for with the first parameters, until the plugin changes them.
    choices: Option<HashMap<u32, Vec<String>>>,
    latency: u32,
    load: f32,
    dirty: bool,
    /// Restarts since the time beside it.
    restarts: (u32, Instant),
}

impl Slot {
    fn close_window(&mut self) {
        self.window_gone = false;
        if let (Some(window), Some(instance)) = (self.window.take(), &mut self.instance) {
            window.close(&mut **instance);
        }
    }

    fn status(&self) -> SlotStatus {
        SlotStatus {
            slot: self.spec.slot.clone(),
            loaded: self.instance.is_some(),
            error: self.error.clone(),
            latency: self.latency,
            load: self.load,
            has_window: self.has_window,
            window_open: self.window.is_some(),
            dirty: self.dirty,
        }
    }
}

/// Main side of a chain.
pub struct Chain {
    setup: Setup,
    loader: Loader,
    slots: Vec<Slot>,
    commands: Producer<Command>,
    returned: Consumer<Returned>,
    reports: Consumer<Report>,
    waker: Option<Ringer>,
    next_key: Key,
    /// Units the audio side has not been given yet.
    fresh: Vec<Unit>,
    /// Removed; destroyed when their processor is back.
    leaving: Vec<(Key, Box<dyn Instance>)>,
    /// The audio side has a plan and has not sent it back.
    in_flight: bool,
    changed: bool,
    /// Parameter values that found the ring full.
    backlog: Vec<(Key, u32, f64)>,
    sync: u64,
    synced: u64,
    load: f32,
    events: Vec<Event>,
}

const NO_SLOT: &str = "This plugin is no longer in the chain.";
const NOT_LOADED: &str = "This plugin is not loaded.";

type MainEnds = (Producer<Command>, Consumer<Returned>, Consumer<Report>);
type AudioEnds = (Consumer<Command>, Producer<Returned>, Producer<Report>);

fn rings() -> (MainEnds, AudioEnds) {
    let (a, b) = RingBuffer::new(COMMANDS);
    // One plan, one processor for each slot and a few answers at most.
    let (c, d) = RingBuffer::new(8 * MAX_SLOTS);
    let (e, f) = RingBuffer::new(16 * MAX_SLOTS);
    ((a, d, f), (b, c, e))
}

impl Chain {
    pub fn new(setup: Setup, loader: Loader) -> (Self, Runner) {
        let ((commands, returned, reports), audio) = rings();
        let chain = Self {
            setup,
            loader,
            slots: Vec::new(),
            commands,
            returned,
            reports,
            waker: None,
            next_key: 0,
            fresh: Vec::new(),
            leaving: Vec::new(),
            in_flight: false,
            changed: false,
            backlog: Vec::new(),
            sync: 0,
            synced: 0,
            load: 0.0,
            events: Vec::new(),
        };
        let runner = chain.runner(audio);
        (chain, runner)
    }

    fn runner(&self, (commands, returned, reports): AudioEnds) -> Runner {
        Runner {
            commands,
            returned,
            reports,
            units: Vec::with_capacity(2 * MAX_SLOTS),
            next: Vec::with_capacity(2 * MAX_SLOTS),
            spent: None,
            turning: None,
            hold: 0,
            gain: 1.0,
            step: self.step(),
            rate: self.setup.sample_rate as f32,
            synced: None,
            load: 0.0,
            since_report: 0,
        }
    }

    fn step(&self) -> f32 {
        (1.0 / (self.setup.sample_rate * FADE)) as f32
    }

    /// Wakes the audio thread after every change.
    pub fn set_waker(&mut self, waker: Ringer) {
        self.waker = Some(waker);
    }

    /// Take everything back from the audio side, which has stopped. The
    /// plugins stay loaded and inactive.
    pub fn stop(&mut self, mut runner: Runner) {
        self.waker = None;
        let mut params = std::mem::take(&mut self.backlog);
        let mut units = std::mem::take(&mut self.fresh);
        while let Ok(back) = self.returned.pop() {
            match back {
                Returned::Plan(plan) => units.extend(plan.units),
                Returned::Processor(key, processor) => self.receive(key, processor, false),
                Returned::Synced(_) => {}
            }
        }
        while let Ok(command) = runner.commands.pop() {
            match command {
                Command::Plan(plan) => units.extend(plan.units),
                Command::Param(key, id, value) => params.push((key, id, value)),
                _ => {}
            }
        }
        for plan in [runner.spent.take(), runner.turning.take()]
            .into_iter()
            .flatten()
        {
            units.extend(plan.units);
        }
        units.append(&mut runner.units);
        for mut unit in units {
            let key = unit.key;
            // Values from the ring are newer than the ones in the unit.
            let unseen = unit
                .params
                .iter()
                .map(|change| (key, change.id, change.value));
            params.splice(0..0, unseen);
            if let Some(processor) = unit.processor.take() {
                self.receive(key, processor, false);
            }
        }
        for (key, id, value) in params {
            let slot = self.slots.iter_mut().find(|slot| slot.key == key);
            if let Some(instance) = slot.and_then(|slot| slot.instance.as_mut()) {
                let _ = instance.set_param(id, value);
            }
        }
        self.leaving.clear();
        self.in_flight = false;
        self.load = 0.0;
        self.slots.iter_mut().for_each(|slot| slot.load = 0.0);
    }

    /// Activate again with new values after [`Chain::stop`].
    pub fn start(&mut self, setup: Setup) -> Runner {
        self.setup = setup;
        let (main, audio) = rings();
        (self.commands, self.returned, self.reports) = main;
        for index in 0..self.slots.len() {
            if self.slots[index].instance.is_some() {
                self.activate(index);
            }
        }
        let runner = self.runner(audio);
        self.changed = true;
        self.send();
        runner
    }

    fn activate(&mut self, index: usize) {
        let result = self.unit(index);
        let slot = &mut self.slots[index];
        slot.latency = 0;
        slot.load = 0.0;
        match result {
            Ok(unit) => {
                slot.error = None;
                slot.active = true;
                slot.key = unit.key;
                slot.latency = unit.latency as u32;
                self.fresh.push(unit);
            }
            Err(error) => slot.error = Some(error),
        }
        self.changed = true;
    }

    fn unit(&mut self, index: usize) -> Result<Unit> {
        let (setup, step) = (self.setup, self.step());
        let slot = &mut self.slots[index];
        let instance = slot.instance.as_mut().ok_or(NOT_LOADED)?;
        let (processor, layout) = instance.activate(setup)?;
        let latency = instance.latency() as usize;
        let fits = if latency as f64 > setup.sample_rate * LONGEST_DELAY {
            Err("This plugin delays the sound by more than 10 seconds.".into())
        } else {
            fits(layout, setup.channels)
        };
        if let Err(error) = fits {
            instance.deactivate(processor);
            return Err(error);
        }
        self.next_key += 1;
        let buffers = |count| vec![vec![0.0; setup.max_block]; count];
        Ok(Unit {
            key: self.next_key,
            latency,
            line: (latency > 0).then(|| Line::new(setup.channels, latency)),
            processor: Some(processor),
            layout,
            channels: setup.channels,
            silence: vec![0.0; setup.max_block],
            outputs: buffers(layout.outputs),
            dry: buffers(setup.channels),
            params: Vec::with_capacity(MAX_CHANGES),
            step,
            bypass: slot.spec.bypass,
            detaching: false,
            fault: None,
            refused: 0,
            skips: false,
            told: false,
            wet: f32::from(u8::from(!slot.spec.bypass)),
            here: 0.0,
            leaving: false,
            warm: latency,
            held: [0.0; MAX_CHAIN_CHANNELS],
            level: Level::new(setup.sample_rate as f32),
            stand_in: 1.0,
            load: 0.0,
        })
    }

    /// The whole chain in order. Plugins already loaded are kept and moved. A
    /// plugin that cannot be loaded gets an error and lets the sound pass.
    pub fn set(&mut self, specs: &[SlotSpec]) -> Result<()> {
        if specs.len() > MAX_SLOTS {
            return Err(format!("A chain holds {MAX_SLOTS} plugins at most."));
        }
        let twice = |(i, spec): (usize, &SlotSpec)| specs[..i].iter().any(|s| s.slot == spec.slot);
        if specs.iter().enumerate().any(twice) {
            return Err("The chain names one place twice.".into());
        }
        let mut old = std::mem::take(&mut self.slots);
        for spec in specs {
            let same = |slot: &Slot| {
                let (a, b) = (&slot.spec.plugin, &spec.plugin);
                slot.spec.slot == spec.slot
                    && if slot.instance.is_some() {
                        a.format == b.format && a.id == b.id
                    } else {
                        a == b
                    }
            };
            match old.iter().position(same) {
                Some(at) => {
                    let slot = old.remove(at);
                    self.slots.push(slot);
                    let index = self.slots.len() - 1;
                    self.bypass(index, spec.bypass);
                    self.slots[index].spec = spec.clone();
                }
                None => self.load(spec),
            }
        }
        for slot in old {
            self.discard(slot);
        }
        self.changed = true;
        self.send();
        Ok(())
    }

    fn load(&mut self, spec: &SlotSpec) {
        let mut slot = Slot {
            spec: spec.clone(),
            instance: None,
            window: None,
            key: 0,
            active: false,
            detaching: false,
            late: Vec::new(),
            error: None,
            window_gone: false,
            has_window: false,
            choices: None,
            latency: 0,
            load: 0.0,
            dirty: false,
            restarts: (0, Instant::now()),
        };
        let mut warning = None;
        match (self.loader)(&spec.plugin) {
            Ok(mut instance) => {
                if let Some(path) = &spec.state {
                    if restore(&mut *instance, path).is_err() {
                        warning = Some("The settings of this plugin could not be loaded.".into());
                    }
                }
                // What it says while it is being set up is no change.
                instance.events();
                slot.has_window = instance.has_window();
                slot.instance = Some(instance);
            }
            Err(error) => slot.error = Some(error),
        }
        self.slots.push(slot);
        let index = self.slots.len() - 1;
        if self.slots[index].instance.is_some() {
            self.activate(index);
            let error = &mut self.slots[index].error;
            *error = error.take().or(warning);
        }
        catch_errors();
    }

    /// Destroy a slot, now or when the audio side has let go of it.
    fn discard(&mut self, mut slot: Slot) {
        slot.close_window();
        let Some(mut instance) = slot.instance else {
            return;
        };
        if !slot.active {
            return;
        }
        if let Some(at) = self.fresh.iter().position(|unit| unit.key == slot.key) {
            if let Some(processor) = self.fresh.swap_remove(at).processor.take() {
                instance.deactivate(processor);
            }
            return;
        }
        self.leaving.push((slot.key, instance));
    }

    fn find(&mut self, slot: &str) -> Result<usize> {
        let at = self.slots.iter().position(|other| other.spec.slot == slot);
        at.ok_or_else(|| NO_SLOT.into())
    }

    /// Open the plugin's own window, or bring it to the front.
    pub fn open_window(&mut self, slot: &str, title: &str) -> Result<()> {
        let index = self.find(slot)?;
        let slot = &mut self.slots[index];
        let instance = slot.instance.as_mut().ok_or(NOT_LOADED)?;
        match &mut slot.window {
            Some(window) => window.raise(),
            None => {
                let window = PluginWindow::open(&mut **instance, title);
                // Some plugins only show now that they have none.
                slot.has_window = instance.has_window();
                slot.window = Some(window?);
                slot.window_gone = false;
            }
        }
        Ok(())
    }

    pub fn close_window(&mut self, slot: &str) -> Result<()> {
        let index = self.find(slot)?;
        self.slots[index].close_window();
        Ok(())
    }

    pub fn has_open_window(&self) -> bool {
        self.slots.iter().any(|slot| slot.window.is_some())
    }

    /// Something wants to be looked after often.
    pub fn is_lively(&self) -> bool {
        let timers = |slot: &Slot| slot.instance.as_ref().is_some_and(|i| i.has_timers());
        !self.settled() || self.has_open_window() || self.slots.iter().any(timers)
    }

    /// Let the windows follow the user. None is closed while `inner`: another
    /// event loop may still be busy with it.
    pub fn follow_windows(&mut self, inner: bool) {
        for slot in &mut self.slots {
            let (Some(window), Some(instance)) = (&mut slot.window, &mut slot.instance) else {
                continue;
            };
            let stays = window.follow(&mut **instance) && !slot.window_gone;
            if !stays && !inner {
                slot.close_window();
                let slot = slot.spec.slot.clone();
                self.events.push(Event::WindowClosed { slot });
            }
        }
    }

    /// Main side of a loaded plugin.
    pub fn instance(&mut self, slot: &str) -> Result<&mut dyn Instance> {
        let index = self.find(slot)?;
        match &mut self.slots[index].instance {
            Some(instance) => Ok(&mut **instance),
            None => Err(NOT_LOADED.into()),
        }
    }

    /// Turning a failed plugin on starts it again.
    pub fn set_bypass(&mut self, slot: &str, bypass: bool) -> Result<()> {
        let index = self.find(slot)?;
        self.bypass(index, bypass);
        let slot = &mut self.slots[index];
        if !bypass && slot.error.is_some() {
            if slot.instance.is_none() {
                let spec = slot.spec.clone();
                self.load(&spec);
                self.slots.swap_remove(index);
            } else if slot.active {
                self.restart(index);
            } else {
                self.activate(index);
            }
        }
        self.send();
        Ok(())
    }

    fn bypass(&mut self, index: usize, bypass: bool) {
        let slot = &mut self.slots[index];
        if std::mem::replace(&mut slot.spec.bypass, bypass) == bypass || !slot.active {
            return;
        }
        let key = slot.key;
        match self.fresh.iter_mut().find(|unit| unit.key == key) {
            Some(unit) => {
                unit.bypass = bypass;
                unit.wet = f32::from(u8::from(!bypass));
            }
            None => self.push(Command::Bypass(key, bypass)),
        }
    }

    /// Bring the processor back, activate again and put the result in place.
    fn restart(&mut self, index: usize) {
        let slot = &mut self.slots[index];
        if !slot.active {
            self.activate(index);
        } else if !std::mem::replace(&mut slot.detaching, true) {
            let key = slot.key;
            match self.fresh.iter().position(|unit| unit.key == key) {
                Some(at) => {
                    let mut unit = self.fresh.swap_remove(at);
                    let unseen = unit.params.iter().map(|change| (change.id, change.value));
                    self.slots[index].late.extend(unseen);
                    if let Some(processor) = unit.processor.take() {
                        self.receive(key, processor, true);
                    }
                }
                None => self.push(Command::Detach(key)),
            }
        }
    }

    /// A processor is back from the audio side.
    fn receive(&mut self, key: Key, processor: Box<dyn Processor>, again: bool) {
        if let Some(at) = self.leaving.iter().position(|(other, _)| *other == key) {
            let (_, mut instance) = self.leaving.swap_remove(at);
            instance.deactivate(processor);
            return;
        }
        let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.active && slot.key == key)
        else {
            return;
        };
        let slot = &mut self.slots[index];
        slot.active = false;
        slot.detaching = false;
        if let Some(instance) = &mut slot.instance {
            instance.deactivate(processor);
            for (id, value) in slot.late.drain(..) {
                let _ = instance.set_param(id, value);
            }
        }
        if again {
            self.activate(index);
        }
    }

    /// Room is certain: parameter values leave places free, and there is only
    /// a handful of other commands between two looks of the audio side.
    fn push(&mut self, command: Command) {
        if self.commands.push(command).is_err() {
            debug_assert!(false, "command ring full");
        }
        self.wake();
    }

    /// Let a waiting audio thread look at once.
    pub fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.ring();
        }
    }

    /// Tell the audio side about the new chain, one plan at a time.
    fn send(&mut self) {
        if self.changed && !self.in_flight && self.commands.slots() > 0 {
            self.changed = false;
            self.in_flight = true;
            let mut units = Vec::with_capacity(3 * MAX_SLOTS);
            units.append(&mut self.fresh);
            let active = self.slots.iter().filter(|slot| slot.active);
            let order = active.map(|slot| slot.key).collect();
            self.push(Command::Plan(Box::new(Plan { order, units })));
        }
    }

    pub fn params(&mut self, slot: &str) -> Result<Vec<ParamInfo>> {
        let mut params = self.instance(slot)?.params();
        let index = self.find(slot)?;
        let slot = &mut self.slots[index];
        if let Some(instance) = &slot.instance {
            let known = slot
                .choices
                .get_or_insert_with(|| choices(&**instance, &params));
            for param in &mut params {
                if let Some(texts) = known.get(&param.id) {
                    param.choices.clone_from(texts);
                }
            }
        }
        Ok(params)
    }

    pub fn set_param(&mut self, slot: &str, id: u32, value: f64) -> Result<()> {
        if !(0.0..=1.0).contains(&value) {
            return Err("A parameter value is between 0 and 1.".into());
        }
        self.instance(slot)?.set_param(id, value)?;
        let index = self.find(slot)?;
        let slot = &mut self.slots[index];
        slot.dirty = true;
        if !slot.active {
            return Ok(());
        }
        if slot.detaching {
            slot.late.push((id, value));
        }
        let key = slot.key;
        if let Some(unit) = self.fresh.iter_mut().find(|unit| unit.key == key) {
            if unit.change(id, value) {
                return Ok(());
            }
        }
        let known = |entry: &&mut (Key, u32, f64)| entry.0 == key && entry.1 == id;
        match self.backlog.iter_mut().find(known) {
            Some(entry) => entry.2 = value,
            None => self.backlog.push((key, id, value)),
        }
        self.send_params();
        Ok(())
    }

    fn send_params(&mut self) {
        let waiting = |key: Key| self.fresh.iter().any(|unit| unit.key == key);
        // A value for a unit the audio side does not know yet has to wait.
        if self.backlog.iter().any(|(key, ..)| waiting(*key)) {
            return;
        }
        let room = self.commands.slots().saturating_sub(RESERVED);
        let count = room.min(self.backlog.len());
        for (key, id, value) in self.backlog.drain(..count) {
            let _ = self.commands.push(Command::Param(key, id, value));
        }
        if count > 0 {
            self.wake();
        }
    }

    /// Until the plugins have every value set so far, for a short time at most.
    fn catch_up(&mut self) {
        // What was turned in their windows a moment ago counts too.
        self.events = self.pump();
        let limit = Instant::now() + Duration::from_millis(500);
        let mut sent = false;
        while self.waker.is_some() && Instant::now() < limit {
            self.receive_all();
            self.send();
            self.send_params();
            if !sent && self.backlog.is_empty() && self.fresh.is_empty() {
                self.sync += 1;
                self.push(Command::Sync(self.sync));
                sent = true;
            }
            if sent && self.synced == self.sync {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The state with every value set so far, empty if the plugin has none to
    /// save. Waits shortly for the audio side.
    pub fn save_state(&mut self, slot: &str) -> Result<Vec<u8>> {
        self.instance(slot)?;
        self.catch_up();
        Ok(self.instance(slot)?.save_state()?.unwrap_or_default())
    }

    /// The state from the last [`Chain::save_state`] is safely stored.
    pub fn saved(&mut self, slot: &str) {
        if let Ok(index) = self.find(slot) {
            self.slots[index].dirty = false;
        }
    }

    pub fn load_state(&mut self, slot: &str, path: &str) -> Result<()> {
        self.instance(slot)?;
        // Values set before must not come after the new state, nor news of them.
        self.catch_up();
        self.events = self.pump();
        restore(self.instance(slot)?, path)?;
        let index = self.find(slot)?;
        self.slots[index].dirty = false;
        self.slots[index].choices = None;
        self.events.push(Event::ParamsChanged { slot: slot.into() });
        Ok(())
    }

    /// Take in what the audio side has reported until now.
    pub fn receive_all(&mut self) {
        while let Ok(back) = self.returned.pop() {
            match back {
                Returned::Plan(plan) => {
                    self.in_flight = false;
                    for mut unit in plan.units {
                        if let Some(processor) = unit.processor.take() {
                            self.receive(unit.key, processor, true);
                        }
                    }
                }
                Returned::Processor(key, processor) => self.receive(key, processor, true),
                Returned::Synced(number) => self.synced = number,
            }
        }
        while let Ok(report) = self.reports.pop() {
            let mut slots = self.slots.iter_mut();
            match report {
                Report::Total(load) => self.load = load,
                Report::Load(key, load) => {
                    if let Some(slot) = slots.find(|slot| slot.key == key) {
                        slot.load = load;
                    }
                }
                Report::Fault(key, fault) => {
                    if let Some(slot) = slots.find(|slot| slot.key == key) {
                        slot.error = Some(
                            match fault {
                                Fault::Refused => "The plugin stopped working and was turned off.",
                                Fault::Unusable => {
                                    "The plugin made a wrong or much too loud signal and was turned off."
                                }
                            }
                            .into(),
                        );
                    }
                }
            }
        }
    }

    /// Run the plugins' own timers and everything that waits. Called about
    /// every 10 ms. Returns what the user should hear about.
    pub fn pump(&mut self) -> Vec<Event> {
        let mut flush = false;
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            let Some(instance) = &mut slot.instance else {
                continue;
            };
            instance.idle();
            let mut restart = false;
            for event in instance.events() {
                let name = || slot.spec.slot.clone();
                match event {
                    InstanceEvent::Restart => restart = true,
                    InstanceEvent::ParamEdited { id, value } => {
                        slot.dirty = true;
                        self.events.retain(|event| {
                            !matches!(event, Event::ParamEdited { slot: s, param, .. }
                                if *s == slot.spec.slot && *param == id)
                        });
                        self.events.push(Event::ParamEdited {
                            slot: name(),
                            param: id,
                            value,
                            text: instance.param_text(id, value),
                        });
                    }
                    InstanceEvent::ParamsChanged => {
                        slot.choices = None;
                        self.events.push(Event::ParamsChanged { slot: name() });
                    }
                    InstanceEvent::Dirty => slot.dirty = true,
                    InstanceEvent::Flush => flush |= slot.active,
                    InstanceEvent::WindowSize { width, height } => {
                        if let Some(window) = &mut slot.window {
                            window.plugin_resized((width, height));
                        }
                    }
                    InstanceEvent::WindowClosed => slot.window_gone = true,
                }
            }
            if restart {
                let (count, since) = &mut slot.restarts;
                if since.elapsed() > Duration::from_secs(10) {
                    (*count, *since) = (0, Instant::now());
                }
                *count += 1;
                if *count <= 20 {
                    self.restart(index);
                } else {
                    slot.error = Some(
                        "The plugin does not settle. Remove it or try another version.".into(),
                    );
                }
            }
        }
        self.receive_all();
        self.send();
        self.send_params();
        // While no audio flows, plugins get an empty block with the answer.
        // The number is an old one, which nobody waits for.
        if flush && self.commands.slots() > RESERVED {
            self.push(Command::Sync(self.sync));
        }
        std::mem::take(&mut self.events)
    }

    pub fn status(&self) -> ChainStatus {
        ChainStatus {
            latency: self.slots.iter().map(|slot| slot.latency).sum(),
            load: self.load,
            hung: false,
            given_up: false,
            slots: self.slots.iter().map(Slot::status).collect(),
        }
    }

    /// The audio side has everything and no plugin is being started again.
    pub fn settled(&self) -> bool {
        let still = |slot: &Slot| !slot.detaching;
        !self.in_flight && !self.changed && self.backlog.is_empty() && self.slots.iter().all(still)
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.leaving.is_empty()
    }
}

/// Whether a plugin with this layout can work on that many channels.
fn fits(layout: Layout, channels: usize) -> Result<()> {
    let Layout { inputs, outputs } = layout;
    Err(if inputs == 0 {
        "This plugin takes no sound in.".into()
    } else if outputs == 0 {
        "This plugin gives no sound out.".into()
    } else if inputs > MAX_PORT || outputs > MAX_PORT {
        "This plugin has too many channels.".into()
    } else if inputs >= channels && outputs >= channels {
        return Ok(());
    } else if channels == 2 {
        "This plugin only works on one channel, not on a pair.".into()
    } else {
        format!("This plugin does not work on {channels} channels.")
    })
}

/// Give a plugin its saved state. An empty file means that it had none.
fn restore(instance: &mut dyn Instance, path: &str) -> Result<()> {
    match read_state(path)? {
        state if state.is_empty() => Ok(()),
        state => instance.load_state(&state),
    }
}

fn read_state(path: &str) -> Result<Vec<u8>> {
    const LARGEST: u64 = 512 << 20;
    let plain = |_| "The saved settings could not be read.".to_string();
    if std::fs::metadata(path).map_err(plain)?.len() > LARGEST {
        return Err("The saved settings are too large.".into());
    }
    std::fs::read(path).map_err(plain)
}
