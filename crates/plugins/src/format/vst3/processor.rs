//! The audio side of a VST3 plugin.
use super::{
    super::{support::*, ParamChange, Processor},
    changes::{Changes, NoEvents},
    host::pointer,
};
use std::{
    ptr::null_mut,
    sync::{
        atomic::{
            AtomicU32, AtomicU64,
            Ordering::{Acquire, Relaxed},
        },
        Arc, Mutex, PoisonError,
    },
};
use vst3::{ComPtr, ComWrapper, Steinberg::Vst::*, Steinberg::*};

/// What the two threads share while the plugin is active.
pub struct Line {
    pub lease: Lease,
    /// Values that did not fit the ring since the main thread looked.
    pub lost: AtomicU32,
    /// How many values were taken out of the ring to the processor, and up to
    /// which one they are older than the settings loaded since.
    pub taken: AtomicU64,
    pub outdated: AtomicU64,
    /// The processor puts its end of the ring back here when it goes.
    pub left: Mutex<Option<rtrb::Consumer<(u32, f64)>>>,
}

impl Line {
    /// The next value of the ring that still counts.
    pub fn next(&self, ring: &mut rtrb::Consumer<(u32, f64)>) -> Option<(u32, f64)> {
        loop {
            let value = ring.pop().ok()?;
            let number = self.taken.load(Relaxed);
            self.taken.store(number + 1, Relaxed);
            if number >= self.outdated.load(Acquire) {
                return Some(value);
            }
        }
    }
}

pub struct Vst3Processor {
    // Before `line`, whose lease ends in `drop`.
    audio: Option<ComPtr<IAudioProcessor>>,
    inputs: Ports,
    outputs: Ports,
    input_buses: Box<[AudioBusBuffers]>,
    output_buses: Box<[AudioBusBuffers]>,
    changes_in: ComWrapper<Changes>,
    changes_out: ComWrapper<Changes>,
    events: ComWrapper<NoEvents>,
    from_main: Option<rtrb::Consumer<(u32, f64)>>,
    to_main: rtrb::Producer<(u32, f64)>,
    context: ProcessContext,
    max_block: usize,
    line: Arc<Line>,
}

// SAFETY: the format separates the calls of the processing thread (`process`,
// `setProcessing`) from those of the main thread and allows both at once. This
// type makes only the first kind; the instance makes the others and frees
// nothing before the lease ended. The change lists, buffers and bus arrays
// belong to this type alone, and the plugin may use the lists only inside
// `process`. Reference counts of plugin objects may change on any thread.
unsafe impl Send for Vst3Processor {}

pub struct Rings {
    pub from_main: rtrb::Consumer<(u32, f64)>,
    pub to_main: rtrb::Producer<(u32, f64)>,
}

impl Vst3Processor {
    pub fn new(
        audio: ComPtr<IAudioProcessor>,
        (inputs, outputs): (Ports, Ports),
        params: usize,
        rings: Rings,
        (sample_rate, max_block): (f64, usize),
        line: Arc<Line>,
    ) -> Self {
        use ProcessContext_::StatesAndFlags_::*;
        // SAFETY: numbers only, so zero is a valid value.
        let mut context: ProcessContext = unsafe { std::mem::zeroed() };
        context.state = (kPlaying
            | kContTimeValid
            | kProjectTimeMusicValid
            | kBarPositionValid
            | kTempoValid
            | kTimeSigValid) as u32;
        context.sampleRate = sample_rate;
        context.tempo = 120.0;
        context.timeSigNumerator = 4;
        context.timeSigDenominator = 4;
        // Room for every parameter in one block, and a few unlisted ones.
        let queues = params + 16;
        Self {
            audio: Some(audio),
            input_buses: buses(&inputs),
            output_buses: buses(&outputs),
            inputs,
            outputs,
            changes_in: Changes::new(queues),
            changes_out: Changes::new(queues),
            events: ComWrapper::new(NoEvents),
            from_main: Some(rings.from_main),
            to_main: rings.to_main,
            context,
            max_block,
            line,
        }
    }
}

fn buses(ports: &Ports) -> Box<[AudioBusBuffers]> {
    (0..ports.len()).map(|port| bus(ports, port)).collect()
}

fn bus(ports: &Ports, port: usize) -> AudioBusBuffers {
    AudioBusBuffers {
        numChannels: ports.channels(port) as i32,
        silenceFlags: if ports.is_main(port) { 0 } else { u64::MAX },
        __field0: AudioBusBuffers__type0 {
            channelBuffers32: ports.pointers(port),
        },
    }
}

impl Processor for Vst3Processor {
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        params: &[ParamChange],
    ) -> Result<(), ()> {
        let Some(audio) = self.audio.as_ref().filter(|_| frames <= self.max_block) else {
            return Err(());
        };
        let _audio = AudioScope::enter();
        self.changes_in.clear();
        self.changes_out.clear();
        if let Some(ring) = &mut self.from_main {
            while let Some((id, value)) = self.line.next(ring) {
                self.changes_in.add(id, 0, value);
            }
        }
        for change in params {
            let offset = change.offset.min(frames.saturating_sub(1) as u32);
            self.changes_in
                .add(change.id, offset as i32, unit(change.value));
        }
        self.inputs.rearm();
        self.outputs.rearm();
        for (port, b) in self.input_buses.iter_mut().enumerate() {
            *b = bus(&self.inputs, port);
        }
        for (port, b) in self.output_buses.iter_mut().enumerate() {
            *b = AudioBusBuffers {
                silenceFlags: 0,
                ..bus(&self.outputs, port)
            };
        }
        self.inputs.write(inputs, frames);
        // A plugin that writes nothing gives silence, not the last block.
        self.outputs.clear(frames);
        // A song that always runs, at 120 beats per minute in 4/4.
        let beats = self.context.projectTimeSamples as f64 / self.context.sampleRate * 2.0;
        self.context.projectTimeMusic = beats;
        self.context.barPositionMusic = (beats / 4.0).floor() * 4.0;
        let mut context = self.context;
        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: frames as i32,
            numInputs: self.input_buses.len() as i32,
            numOutputs: self.output_buses.len() as i32,
            inputs: array(&mut self.input_buses),
            outputs: array(&mut self.output_buses),
            inputParameterChanges: pointer(&self.changes_in),
            outputParameterChanges: pointer(&self.changes_out),
            inputEvents: pointer(&self.events),
            outputEvents: pointer(&self.events),
            processContext: &mut context,
        };
        // SAFETY: active and processing; everything `data` points to is sized
        // for `max_block` and outlives the call.
        let result = unsafe { audio.process(&mut data) };
        self.context.projectTimeSamples += frames as i64;
        self.context.continousTimeSamples += frames as i64;
        self.outputs.read(outputs, frames);
        for change in self.changes_out.last() {
            if self.to_main.push(change).is_err() {
                self.line.lost.fetch_add(1, Relaxed);
            }
        }
        // The format gives the answers no meaning beyond "done". Some plugins
        // say false when they had nothing to do; the outputs are silent then.
        if result == kResultOk || result == kResultFalse {
            Ok(())
        } else {
            Err(())
        }
    }

    fn reset(&mut self) {
        let _scope = AudioScope::enter();
        if let Some(audio) = &self.audio {
            // SAFETY: active, not inside `process`. Stopping and starting is
            // how the format says that the sound is interrupted.
            unsafe {
                audio.setProcessing(0);
                audio.setProcessing(1);
            }
        }
    }
}

fn array(buses: &mut [AudioBusBuffers]) -> *mut AudioBusBuffers {
    if buses.is_empty() {
        null_mut()
    } else {
        buses.as_mut_ptr()
    }
}

impl Drop for Vst3Processor {
    fn drop(&mut self) {
        if let Some(audio) = self.audio.take() {
            let _scope = AudioScope::enter();
            // SAFETY: active, and no block runs any more.
            unsafe { audio.setProcessing(0) };
        }
        let mut left = self
            .line
            .left
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *left = self.from_main.take();
        drop(left);
        self.line.lease.end();
    }
}
