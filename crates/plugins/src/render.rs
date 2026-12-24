//! A sound file through a chain into another file.
use crate::{
    chain::{Chain, Runner},
    format::Setup,
    host,
    link::{Block, ChainClient},
    model::{SlotSpec, MAX_BLOCK, MAX_CHAIN_CHANNELS},
    protocol::{ChainStatus, Op, Reply, Request},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

/// Longest time for one block; beyond it the plugin counts as hung.
const BLOCK_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    /// WAV, 16, 24 or 32 bit whole numbers or 32 bit float.
    pub input: String,
    /// WAV, 32 bit float.
    pub output: String,
    pub block: usize,
    pub slots: Vec<SlotSpec>,
    #[serde(default)]
    pub params: Vec<ParamValue>,
    /// Through a host process of its own instead of in this one.
    #[serde(default)]
    pub link: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParamValue {
    pub slot: String,
    pub param: u32,
    pub value: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Done {
    pub frames: u64,
    /// Already taken out of the file.
    pub latency: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `--render`: do the job in the file and print one line about it.
pub fn run(job: &Path) -> ! {
    host::crash_silently();
    let Ok((_, mut out)) = host::take_stdio() else {
        host::end(1)
    };
    let _events = crate::host_loop::EventLoop::new();
    let result = std::fs::read(job)
        .map_err(|e| format!("The job could not be read: {e}"))
        .and_then(|text| {
            serde_json::from_slice(&text).map_err(|e| format!("The job was not understood: {e}"))
        })
        .and_then(|job: Job| render(&job));
    let failed = result.is_err();
    let done = result.unwrap_or_else(|error| Done {
        error: Some(error),
        ..Done::default()
    });
    let _ = serde_json::to_writer(&mut out, &done);
    let _ = out.write_all(b"\n");
    host::end(i32::from(failed))
}

/// Takes blocks in and gives them back in order.
trait Route {
    /// `audio` holds the next block and gets a finished one, whose length is
    /// returned; 0 while the first ones are on their way.
    fn run(&mut self, audio: &mut [Vec<f32>], frames: usize) -> Result<usize, String>;
    /// A block that is still on its way, 0 when there is none.
    fn rest(&mut self, audio: &mut [Vec<f32>]) -> Result<usize, String>;
    fn status(&mut self) -> Result<ChainStatus, String>;
}

fn render(job: &Job) -> Result<Done, String> {
    let unreadable = |e| format!("The sound file could not be read: {e}");
    let unwritable = |e| format!("The sound file could not be written: {e}");
    let mut input = WavReader::open(Path::new(&job.input)).map_err(unreadable)?;
    if !(1..=MAX_BLOCK).contains(&job.block) || input.channels > MAX_CHAIN_CHANNELS {
        return Err("The block size or the number of channels is out of range.".into());
    }
    let setup = Setup {
        sample_rate: input.rate as f64,
        max_block: job.block,
        channels: input.channels,
    };
    let mut route: Box<dyn Route> = if job.link {
        Box::new(Apart::new(job, setup)?)
    } else {
        Box::new(Here::new(job, setup)?)
    };
    let latency = route.status()?.latency;
    let total = input.frames;
    let mut output = WavWriter::create(Path::new(&job.output), input.rate, input.channels)
        .map_err(unwritable)?;
    let mut audio = vec![vec![0.0; job.block]; input.channels];
    let (mut skip, mut fed, mut written) = (latency as u64, 0, 0);
    while written < total {
        let end = total + latency as u64;
        let done = if fed < end {
            let frames = (end - fed).min(job.block as u64) as usize;
            let real = total.saturating_sub(fed).min(frames as u64) as usize;
            input.read(&mut audio, real).map_err(unreadable)?;
            audio
                .iter_mut()
                .for_each(|channel| channel[real..].fill(0.0));
            fed += frames as u64;
            route.run(&mut audio, frames)?
        } else {
            match route.rest(&mut audio)? {
                0 => return Err("The plugins gave back less sound than they got.".into()),
                frames => frames,
            }
        };
        let from = skip.min(done as u64) as usize;
        skip -= from as u64;
        let until = done.min(from + (total - written) as usize);
        output.write(&audio, from..until).map_err(unwritable)?;
        written += (until - from) as u64;
    }
    output.finish().map_err(unwritable)?;
    let status = route.status()?;
    if let Some(error) = status.slots.iter().find_map(|slot| slot.error.clone()) {
        return Err(error);
    }
    if status.latency != latency {
        return Err("A plugin changed its delay on the way.".into());
    }
    Ok(Done {
        frames: total,
        latency,
        error: None,
    })
}

/// The chain in this process.
struct Here {
    chain: Chain,
    /// Only gone while dropping.
    runner: Option<Runner>,
}

impl Here {
    fn new(job: &Job, setup: Setup) -> Result<Self, String> {
        let (chain, runner) = Chain::new(setup, host::loader());
        let mut route = Self {
            chain,
            runner: Some(runner),
        };
        route.chain.set(&job.slots)?;
        for param in &job.params {
            route
                .chain
                .set_param(&param.slot, param.param, param.value)?;
        }
        // A value can make a plugin start again with another delay.
        let mut still = 0;
        for _ in 0..1000 {
            route.runner()?.quiet();
            route.chain.pump();
            still = if route.chain.settled() { still + 1 } else { 0 };
            if still == 10 {
                return Ok(route);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("The plugins do not come to rest.".into())
    }

    fn runner(&mut self) -> Result<&mut Runner, String> {
        self.runner
            .as_mut()
            .ok_or_else(|| "The chain has ended.".into())
    }
}

impl Route for Here {
    fn run(&mut self, audio: &mut [Vec<f32>], frames: usize) -> Result<usize, String> {
        self.runner()?.process(audio, frames, false);
        self.chain.pump();
        Ok(frames)
    }
    fn rest(&mut self, _: &mut [Vec<f32>]) -> Result<usize, String> {
        Ok(0)
    }
    fn status(&mut self) -> Result<ChainStatus, String> {
        self.chain.pump();
        Ok(self.chain.status())
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        // The plugins get their processors back before they are destroyed.
        if let Some(runner) = self.runner.take() {
            self.chain.stop(runner);
        }
    }
}

/// The chain in a host process, over the same link that live audio uses.
struct Apart {
    child: Child,
    requests: ChildStdin,
    replies: BufReader<ChildStdout>,
    seq: u64,
    client: Option<ChainClient>,
    sent: VecDeque<(u64, usize)>,
}

impl Apart {
    fn new(job: &Job, setup: Setup) -> Result<Self, String> {
        let failed = |e| format!("The plugin host could not be started: {e}");
        let mut child = Command::new(std::env::current_exe().map_err(failed)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let (Some(requests), Some(replies)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("The plugin host could not be started.".into());
        };
        let mut path = Self {
            child,
            requests,
            replies: BufReader::new(replies),
            seq: 0,
            client: None,
            sent: VecDeque::new(),
        };
        let open = Op::Open {
            sample_rate: setup.sample_rate as u32,
            max_block: setup.max_block as u32,
            channels: setup.channels as u16,
        };
        let link = path
            .ask(open)?
            .link
            .ok_or("The plugin host gave no link.")?;
        path.ask(Op::SetChain {
            slots: job.slots.clone(),
        })?;
        for param in &job.params {
            path.ask(Op::SetParam {
                slot: param.slot.clone(),
                param: param.param,
                value: param.value,
            })?;
        }
        path.client = Some(ChainClient::attach(&link).map_err(failed)?);
        path.settle()?;
        Ok(path)
    }

    /// Wait until the audio side has the whole chain and no plugin starts
    /// again. Each look is longer than a silent audio thread needs to react.
    fn settle(&mut self) -> Result<(), String> {
        let mut last = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            let wanted = self.status()?.latency;
            let client = self.client.as_ref().ok_or("The plugin host is gone.")?;
            let now = Some(wanted).filter(|latency| *latency == client.latency());
            if now.is_some() && now == last {
                return Ok(());
            }
            last = now;
        }
        Err("The plugins do not come to rest.".into())
    }

    fn ask(&mut self, op: Op) -> Result<Reply, String> {
        self.seq += 1;
        let lost = |_| "The plugin host has ended.".to_string();
        let request = Request {
            seq: self.seq,
            chain: 0,
            op,
        };
        let mut line = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.requests.write_all(&line).map_err(lost)?;
        loop {
            let mut line = String::new();
            if self.replies.read_line(&mut line).map_err(lost)? == 0 {
                return Err("The plugin host has ended.".into());
            }
            match serde_json::from_str::<Reply>(&line) {
                Ok(reply) if reply.seq == self.seq => {
                    return reply.error.clone().map_or(Ok(reply), Err);
                }
                // A notice.
                _ => {}
            }
        }
    }

    fn collect(&mut self, audio: &mut [Vec<f32>]) -> Result<usize, String> {
        let (Some((number, frames)), Some(client)) = (self.sent.pop_front(), &mut self.client)
        else {
            return Ok(0);
        };
        let mut outputs: Vec<&mut [f32]> = audio.iter_mut().map(|a| &mut a[..frames]).collect();
        match client.wait(number, &mut outputs, BLOCK_LIMIT) {
            Block::Ready => Ok(frames),
            Block::Pending => Err("A plugin does not answer.".into()),
            Block::Failed => Err("The plugin host has failed.".into()),
        }
    }
}

impl Route for Apart {
    fn run(&mut self, audio: &mut [Vec<f32>], frames: usize) -> Result<usize, String> {
        let client = self.client.as_mut().ok_or("The plugin host is gone.")?;
        let inputs: Vec<&[f32]> = audio.iter().map(|a| &a[..frames]).collect();
        let number = client.submit(&inputs, frames, false);
        self.sent
            .push_back((number.ok_or("The plugin host has failed.")?, frames));
        match self.sent.len() {
            // A few blocks on the way, as when playing ahead.
            0..4 => Ok(0),
            _ => self.collect(audio),
        }
    }
    fn rest(&mut self, audio: &mut [Vec<f32>]) -> Result<usize, String> {
        self.collect(audio)
    }
    fn status(&mut self) -> Result<ChainStatus, String> {
        self.ask(Op::Status)?
            .status
            .ok_or_else(|| "The plugin host gave no status.".into())
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        let _ = self.ask(Op::Quit);
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy)]
enum Sample {
    Int16,
    Int24,
    Int32,
    Float,
}

struct WavReader {
    file: BufReader<File>,
    sample: Sample,
    rate: u32,
    channels: usize,
    frames: u64,
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

impl WavReader {
    fn open(path: &Path) -> io::Result<Self> {
        let mut file = BufReader::with_capacity(1 << 16, File::open(path)?);
        let length = file.get_ref().metadata()?.len();
        let mut head = [0; 12];
        file.read_exact(&mut head)?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return Err(bad("it is no WAV file"));
        }
        let mut layout = None;
        loop {
            let mut head = [0; 8];
            file.read_exact(&mut head)?;
            let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
            if &head[..4] == b"fmt " && (16..=1024).contains(&size) {
                let mut data = vec![0; size.next_multiple_of(2) as usize];
                file.read_exact(&mut data)?;
                let short = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
                // The extensible form has the real kind further on.
                let kind = match short(0) {
                    0xfffe if size >= 26 => short(24),
                    kind => kind,
                };
                let sample = match (kind, short(14)) {
                    (1, 16) => Sample::Int16,
                    (1, 24) => Sample::Int24,
                    (1, 32) => Sample::Int32,
                    (3, 32) => Sample::Float,
                    _ => return Err(bad("its sample format is not known")),
                };
                let rate = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
                layout = Some((sample, short(2) as usize, rate));
            } else if &head[..4] == b"data" {
                let (sample, channels, rate) = layout.ok_or_else(|| bad("it has no format"))?;
                if channels == 0 || !(8_000..=768_000).contains(&rate) {
                    return Err(bad("its format makes no sense"));
                }
                // The size is wrong when a recording was cut off.
                let size = size.min(length.saturating_sub(file.stream_position()?));
                let wav = Self {
                    frames: size / (channels * width(sample)) as u64,
                    file,
                    sample,
                    rate,
                    channels,
                };
                return Ok(wav);
            } else {
                file.seek_relative(size.next_multiple_of(2) as i64)?;
            }
        }
    }

    fn read(&mut self, audio: &mut [Vec<f32>], frames: usize) -> io::Result<()> {
        let mut data = [0; 4];
        let width = width(self.sample);
        for i in 0..frames {
            for channel in audio.iter_mut() {
                self.file.read_exact(&mut data[..width])?;
                let [a, b, c, d] = data;
                channel[i] = match self.sample {
                    Sample::Int16 => i16::from_le_bytes([a, b]) as f32 / 32_768.0,
                    Sample::Int24 => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
                    Sample::Int32 => (i32::from_le_bytes(data) as f64 / 2_147_483_648.0) as f32,
                    Sample::Float => f32::from_le_bytes([a, b, c, d]),
                };
            }
        }
        Ok(())
    }
}

fn width(sample: Sample) -> usize {
    match sample {
        Sample::Int16 => 2,
        Sample::Int24 => 3,
        Sample::Int32 | Sample::Float => 4,
    }
}

struct WavWriter {
    file: BufWriter<File>,
    rate: u32,
    channels: usize,
    size: u64,
}

impl WavWriter {
    fn create(path: &Path, rate: u32, channels: usize) -> io::Result<Self> {
        let mut writer = Self {
            file: BufWriter::with_capacity(1 << 16, File::create(path)?),
            rate,
            channels,
            size: 0,
        };
        writer.head()?;
        Ok(writer)
    }

    fn head(&mut self) -> io::Result<()> {
        let size = u32::try_from(self.size)
            .ok()
            .filter(|size| *size < u32::MAX - 50);
        let size = size.ok_or_else(|| bad("it would be larger than 4 GB"))?;
        let frame = self.channels as u32 * 4;
        let mut head = Vec::with_capacity(58);
        head.extend(b"RIFF");
        head.extend((50 + size).to_le_bytes());
        head.extend(b"WAVEfmt ");
        head.extend(18u32.to_le_bytes());
        head.extend(3u16.to_le_bytes());
        head.extend((self.channels as u16).to_le_bytes());
        head.extend(self.rate.to_le_bytes());
        head.extend((self.rate * frame).to_le_bytes());
        head.extend((frame as u16).to_le_bytes());
        head.extend(32u16.to_le_bytes());
        head.extend(0u16.to_le_bytes());
        head.extend(b"fact");
        head.extend(4u32.to_le_bytes());
        head.extend((size / frame).to_le_bytes());
        head.extend(b"data");
        head.extend(size.to_le_bytes());
        self.file.write_all(&head)
    }

    fn write(&mut self, audio: &[Vec<f32>], range: std::ops::Range<usize>) -> io::Result<()> {
        self.size += (range.len() * audio.len() * 4) as u64;
        for i in range {
            for channel in audio {
                self.file.write_all(&channel[i].to_le_bytes())?;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.head()?;
        self.file.flush()
    }
}
