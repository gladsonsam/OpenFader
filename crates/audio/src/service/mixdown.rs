//! All heard tracks of a take as one sound, for listening without a mixer.
use super::error;
use rubato::{
    audioadapter_buffers::direct::SequentialSliceOfVecs, Async, FixedAsync, Resampler,
    SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::io;

/// How far the level looks ahead, in frames: it is down when a peak arrives.
const AHEAD: usize = 256;
/// Frames that are converted at once.
const BLOCK: usize = 128;
const SINC: usize = 128;

pub(super) enum Mixed {
    /// Left and right.
    Frame([f32; 2]),
    /// Nothing is ready yet.
    Empty,
    End,
}

/// Lowers the level once the sum is too loud, by as much as the exported mix
/// is lowered for the loudest place so far. It never goes up again, so that a
/// track keeps its level in the mix.
struct Level {
    ahead: [[f32; 2]; AHEAD],
    at: usize,
    peak: f32,
    gain: f32,
    step: f32,
}
impl Level {
    fn next(&mut self, sum: [f32; 2]) -> [f32; 2] {
        let loud = sum[0].abs().max(sum[1].abs());
        if loud > self.peak {
            self.peak = loud;
            self.step = self.step.max((self.gain - 1.0 / loud) / AHEAD as f32);
        }
        let wanted = 1.0 / self.peak;
        if self.gain > wanted {
            self.gain = (self.gain - self.step).max(wanted);
        } else {
            self.step = 0.0;
        }
        let sample = std::mem::replace(&mut self.ahead[self.at], sum);
        self.at = (self.at + 1) % AHEAD;
        sample.map(|v| v * self.gain)
    }
}

/// The sum at the rate of the take.
struct Line {
    level: Level,
    /// Silent frames still to follow the end, so that nothing of it is lost.
    tail: Option<usize>,
    tail_frames: usize,
}
impl Line {
    fn next(&mut self, source: &mut impl FnMut() -> Mixed) -> Mixed {
        let sum = match self.tail {
            Some(0) => return Mixed::End,
            Some(left) => {
                self.tail = Some(left - 1);
                [0.0; 2]
            }
            None => match source() {
                Mixed::Frame(sum) => sum,
                Mixed::Empty => return Mixed::Empty,
                Mixed::End => {
                    self.tail = Some(self.tail_frames - 1);
                    [0.0; 2]
                }
            },
        };
        Mixed::Frame(self.level.next(sum))
    }
}

/// To the rate of the interface.
struct Convert {
    resampler: Async<f32>,
    input: [Vec<f32>; 2],
    filled: usize,
    output: [Vec<f32>; 2],
    position: usize,
    available: usize,
}
impl Convert {
    fn new(from: u32, to: u32) -> io::Result<Self> {
        let resampler = Async::new_sinc(
            f64::from(to) / f64::from(from),
            1.0,
            &SincInterpolationParameters {
                sinc_len: SINC,
                f_cutoff: Some(0.94),
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            },
            BLOCK,
            2,
            FixedAsync::Input,
        )
        .map_err(error)?;
        let output = std::array::from_fn(|_| vec![0.0; resampler.output_frames_max()]);
        Ok(Self {
            resampler,
            input: std::array::from_fn(|_| vec![0.0; BLOCK]),
            filled: 0,
            output,
            position: 0,
            available: 0,
        })
    }
    /// Runs in the audio callback: the buffers are there already.
    fn block(&mut self) {
        self.filled = 0;
        self.position = 0;
        self.available = 0;
        let frames = self.output[0].len();
        let (Ok(input), Ok(mut output)) = (
            SequentialSliceOfVecs::new(&self.input, 2, BLOCK),
            SequentialSliceOfVecs::new_mut(&mut self.output, 2, frames),
        ) else {
            return;
        };
        if let Ok((_, count)) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)
        {
            self.available = count;
        }
    }
}

pub(super) struct Mixdown {
    line: Line,
    convert: Option<Convert>,
}
impl Mixdown {
    pub(super) fn new(take_rate: u32, device_rate: u32) -> io::Result<Self> {
        let convert = (take_rate != device_rate)
            .then(|| Convert::new(take_rate, device_rate))
            .transpose()?;
        Ok(Self {
            line: Line {
                level: Level {
                    ahead: [[0.0; 2]; AHEAD],
                    at: 0,
                    peak: 1.0,
                    gain: 1.0,
                    step: 0.0,
                },
                tail: None,
                tail_frames: if convert.is_some() {
                    AHEAD + SINC
                } else {
                    AHEAD
                },
            },
            convert,
        })
    }
    /// Forgets what waits, for another place in the take. The level stays.
    pub(super) fn reset(&mut self) {
        self.line.level.ahead = [[0.0; 2]; AHEAD];
        self.line.tail = None;
        if let Some(convert) = &mut self.convert {
            convert.resampler.reset();
            convert.filled = 0;
            convert.position = 0;
            convert.available = 0;
        }
    }
    /// The next frame for the interface. `source` gives the sums of the take.
    pub(super) fn next(&mut self, mut source: impl FnMut() -> Mixed) -> Mixed {
        let Some(convert) = &mut self.convert else {
            return self.line.next(&mut source);
        };
        if convert.position >= convert.available {
            while convert.filled < BLOCK {
                match self.line.next(&mut source) {
                    Mixed::Frame(sample) => {
                        for (input, sample) in convert.input.iter_mut().zip(sample) {
                            input[convert.filled] = sample;
                        }
                        convert.filled += 1;
                    }
                    Mixed::Empty => return Mixed::Empty,
                    Mixed::End if convert.filled == 0 => return Mixed::End,
                    Mixed::End => {
                        for input in &mut convert.input {
                            input[convert.filled..].fill(0.0);
                        }
                        convert.filled = BLOCK;
                    }
                }
            }
            convert.block();
            if convert.available == 0 {
                return Mixed::Empty;
            }
        }
        let sample = std::array::from_fn(|side| convert.output[side][convert.position]);
        convert.position += 1;
        Mixed::Frame(sample)
    }
}
