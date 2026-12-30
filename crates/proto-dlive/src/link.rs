//! The connection: finds the strips, reads them and follows their changes.

use crate::midi::{self, Ear, Heard, Key, Raw};
use crate::params;
use crate::strips::{self, Layout, Strip};
use crate::{models, PORT, SURFACE_PORT};
use anyhow::{anyhow, bail, ensure, Context};
use openfader_core::{MixerIdentity, MixerInfo, ParamUpdate, ParamValue, StripId};
use openfader_transport::midi::{Message, Parser};
use openfader_transport::read_only::{Access, Traffic};
use openfader_transport::session_slot::LiveLink;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, Notify};
use tokio::time::timeout;

const CONNECT_LIMIT: Duration = Duration::from_secs(5);
const SEND_LIMIT: Duration = Duration::from_secs(3);
const READY_LIMIT: Duration = Duration::from_secs(20);
/// A question without an answer is asked once more, then it is given up.
const ANSWER_WAIT: Duration = Duration::from_millis(500);
/// Questions on their way at the same time.
const WINDOW: usize = 64;
const TICK: Duration = Duration::from_millis(50);
/// The app reports a mixer that is silent for two seconds.
const PROBE_SILENCE: Duration = Duration::from_millis(700);
const LOST_SILENCE: Duration = Duration::from_secs(10);

/// What the mixer is asked for.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Strips,
    Basics,
    Details,
    Done,
}

pub(crate) struct State {
    stage: Stage,
    values: HashMap<Key, Raw>,
    pub layout: Layout,
    writes: Vec<(Option<Key>, Vec<u8>)>,
    heard: Instant,
    pub ended: bool,
    pub revision: u64,
    /// The last scene the mixer named, and how often it did.
    pub scene: (Option<u16>, u64),
    reload: bool,
}

impl State {
    fn key(&self, strip: StripId, param: &str) -> anyhow::Result<(Key, params::Codec)> {
        let found = self.layout.strip(strip).and_then(|at| params::key(&self.layout, at, param));
        found.with_context(|| format!("dlive: {param} is not available on strip {}", strip.0))
    }

    pub fn read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        let (key, codec) = self.key(strip, param)?;
        let value = self.values.get(&key).and_then(|raw| codec.decode(raw));
        value.with_context(|| format!("dlive: {param} of strip {} is not known", strip.0))
    }

    /// What a new value means to the app.
    fn updates(&self, key: Key, raw: &Raw) -> Vec<(StripId, String, ParamValue)> {
        let shown = params::owner(&self.layout, key).and_then(|(strip, param)| {
            let value = self.key(strip, &param).ok()?.1.decode(raw)?;
            Some((strip, param, value))
        });
        let mut out: Vec<_> = shown.into_iter().collect();
        if let Some((strip, param, value)) = out.first().cloned() {
            let master = self.layout.strip(strip).filter(|at| at.is(&["mgroup"]) && param == "mute");
            out.extend(master.map(|at| (StripId(at.number - 1), "_mute_group".into(), value)));
        }
        out
    }

    /// The questions of a stage.
    fn questions(&self, stage: Stage) -> Vec<Key> {
        let ids: Vec<String> = match stage {
            Stage::Strips => return strips::all().map(|strip| presence(&strip)).collect(),
            Stage::Basics => params::BASICS.map(String::from).into(),
            Stage::Details => params::details(&self.layout).collect(),
            Stage::Done => Vec::new(),
        };
        let strips = self.layout.strips.iter();
        let keys = strips.flat_map(|strip| ids.iter().filter_map(|id| params::key(&self.layout, strip, id)));
        keys.map(|(key, _)| key).collect()
    }

    /// Go on when every question is settled.
    fn next_questions(&mut self) -> Vec<Key> {
        if self.reload && self.stage != Stage::Strips {
            self.reload = false;
            let again = [Stage::Basics, Stage::Details].into_iter().flat_map(|stage| self.questions(stage));
            return again.filter(|key| self.values.contains_key(key)).collect();
        }
        self.stage = match self.stage {
            Stage::Strips => {
                self.layout = Layout::new(|strip| self.values.contains_key(&presence(strip)));
                Stage::Basics
            }
            Stage::Basics => Stage::Details,
            Stage::Details => {
                self.revision += 1;
                Stage::Done
            }
            Stage::Done => return Vec::new(),
        };
        self.questions(self.stage)
    }
}

/// The setting that every strip has.
fn presence(strip: &Strip) -> Key {
    if strip.is(&["mgroup"]) {
        Key::Mute(strip.addr)
    } else {
        Key::Nrpn(strip.addr, midi::FADER)
    }
}

struct Shared {
    state: Mutex<State>,
    wake: Notify,
    traffic: Arc<Traffic>,
    updates: broadcast::Sender<ParamUpdate>,
}

impl Shared {
    fn announce(&self, news: Vec<(StripId, String, ParamValue)>, written: Option<(StripId, &str)>) {
        for (strip, param, value) in news {
            if written != Some((strip, &param)) {
                let _ = self.updates.send(ParamUpdate { received_at: Instant::now(), strip, param, value });
            }
        }
    }
}

pub struct Live {
    info: MixerInfo,
    base: u8,
    shared: Arc<Shared>,
    access: Access,
    hold: Arc<AtomicBool>,
}

impl Live {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock().unwrap()
    }

    /// The surface answers scene numbers with its cues.
    pub(crate) fn has_scenes(&self) -> bool {
        !self.info.addr.ends_with(&format!(":{SURFACE_PORT}"))
    }

    fn admit(&self) -> anyhow::Result<MutexGuard<'_, State>> {
        ensure!(!self.hold.load(Ordering::Acquire), "dlive: writes are held until the mixer is confirmed");
        if self.access == Access::ReadOnly {
            self.shared.traffic.count_refused();
            bail!("dlive: this connection only reads the mixer");
        }
        let state = self.state();
        ensure!(!state.ended, "dlive: connection is closed; reconnect first");
        Ok(state)
    }

    /// `own` is what the caller changed, which needs no announcement.
    pub(crate) fn write(
        &self,
        strip: StripId,
        param: &str,
        value: &ParamValue,
        own: (StripId, &str),
    ) -> anyhow::Result<()> {
        let mut state = self.admit()?;
        let (key, codec) = state.key(strip, param)?;
        ensure!(state.values.contains_key(&key), "dlive: {param} of strip {} is not known", strip.0);
        let raw = codec.encode(value)?;
        state.writes.retain(|(waiting, _)| *waiting != Some(key));
        state.writes.push((Some(key), midi::tell(self.base, key, &raw)));
        let news = state.updates(key, &raw);
        state.values.insert(key, raw);
        drop(state);
        self.shared.announce(news, Some(own));
        self.shared.wake.notify_one();
        Ok(())
    }

    pub(crate) fn recall(&self, scene: u16) -> anyhow::Result<()> {
        // Settings that still wait belong to the scene before.
        self.admit()?.writes = vec![(None, midi::recall(self.base, scene))];
        self.shared.wake.notify_one();
        Ok(())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.state().ended = true;
        self.shared.wake.notify_one();
    }
}

impl LiveLink for Live {
    const NAME: &'static str = "dlive";
    const PORT: u16 = PORT;
    const HEALTH_SILENCE: Duration = LOST_SILENCE;
    type Plan = ();

    async fn open(
        addr: String,
        access: Access,
        hold: Arc<AtomicBool>,
        updates: broadcast::Sender<ParamUpdate>,
        _: (),
    ) -> anyhow::Result<Self> {
        let (stream, base) = dial(&addr).await?;
        let state = State {
            stage: Stage::Strips,
            values: HashMap::new(),
            layout: Layout::fixed(),
            writes: Vec::new(),
            heard: Instant::now(),
            ended: false,
            revision: 0,
            scene: (None, 0),
            reload: false,
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            wake: Notify::new(),
            traffic: Arc::default(),
            updates,
        });
        tokio::spawn(run(stream, base, shared.clone()));
        // The protocol tells neither the model nor the firmware.
        let info = MixerInfo {
            name: models::display_name(models::DLIVE.name),
            model: models::DLIVE.name.into(),
            firmware: String::new(),
            addr,
        };
        let live = Self { info, base, shared, access, hold };
        let limit = Instant::now() + READY_LIMIT;
        loop {
            {
                let state = live.state();
                ensure!(!state.ended, "dlive: connection closed before the mixer state arrived");
                if matches!(state.stage, Stage::Details | Stage::Done) {
                    break;
                }
            }
            ensure!(Instant::now() < limit, "dlive: the mixer did not send its state");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(live)
    }

    fn info(&self) -> &MixerInfo {
        &self.info
    }

    fn traffic(&self) -> Arc<Traffic> {
        self.shared.traffic.clone()
    }

    fn ended(&self) -> bool {
        self.state().ended
    }

    fn silent_for(&self) -> Duration {
        self.state().heard.elapsed()
    }

    async fn probe_identity(addr: &str, budget: Duration) -> anyhow::Result<MixerIdentity> {
        let answer = timeout(budget, dial(addr)).await;
        answer.map_err(|_| anyhow!("dlive: no answer from {addr}"))??;
        Ok(MixerIdentity { model: models::DLIVE.name.into(), firmware: String::new() })
    }
}

/// Connect and find the base MIDI channel, which is a setting of the mixer.
async fn dial(addr: &str) -> anyhow::Result<(TcpStream, u8)> {
    let stream = timeout(CONNECT_LIMIT, TcpStream::connect(addr)).await;
    let mut stream = stream
        .map_err(|_| anyhow!("dlive: no answer from {addr}"))?
        .with_context(|| format!("dlive: cannot connect to {addr}"))?;
    stream.set_nodelay(true)?;
    let ask: Vec<u8> = (0..=11).flat_map(midi::ask_gain).collect();
    let answer = timeout(CONNECT_LIMIT, async {
        stream.write_all(&ask).await?;
        let (mut parser, mut buffer) = (Parser::new(), [0; 1024]);
        loop {
            let count = stream.read(&mut buffer).await?;
            ensure!(count > 0, "dlive: the mixer closed the connection");
            for message in parser.push(&buffer[..count]) {
                if let Message::PitchBend { channel: base @ 0..=11, low: 0, .. } = message {
                    return Ok(base);
                }
            }
        }
    });
    let base = answer.await.map_err(|_| anyhow!("dlive: no MIDI answer from {addr}"))??;
    Ok((stream, base))
}

/// Questions to the mixer that wait or are on their way.
#[derive(Default)]
struct Asks {
    queue: VecDeque<(Key, bool)>,
    open: HashMap<Key, (Instant, bool)>,
    /// Written after they were asked, so that the answer is old.
    stale: HashSet<Key>,
}

impl Asks {
    fn settled(&self) -> bool {
        self.queue.is_empty() && self.open.is_empty()
    }

    fn add(&mut self, keys: impl IntoIterator<Item = Key>) {
        self.queue.extend(keys.into_iter().map(|key| (key, false)));
    }

    fn fill(&mut self, base: u8, out: &mut Vec<u8>) {
        let queue = &mut self.queue;
        self.open.retain(|key, (asked, again)| {
            let waits = asked.elapsed() < ANSWER_WAIT;
            if !waits && !*again {
                queue.push_back((*key, true));
            }
            waits
        });
        while self.open.len() < WINDOW {
            let Some((key, again)) = self.queue.pop_front() else { break };
            self.open.insert(key, (Instant::now(), again));
            out.extend(midi::ask(base, key));
        }
    }

    fn written(&mut self, key: Key) {
        if self.open.remove(&key).is_some() {
            self.stale.insert(key);
        }
    }

    /// Whether the value counts. An old answer is asked for again.
    fn answered(&mut self, key: Key) -> bool {
        self.open.remove(&key);
        let stale = self.stale.remove(&key);
        if stale {
            self.add([key]);
        }
        !stale
    }
}

async fn run(mut stream: TcpStream, base: u8, shared: Arc<Shared>) {
    let (mut source, mut sink) = stream.split();
    let (mut parser, mut ear, mut asks) = (Parser::new(), Ear::new(base), Asks::default());
    let mut buffer = [0; 4096];
    asks.add(shared.state.lock().unwrap().questions(Stage::Strips));
    loop {
        let mut out = Vec::new();
        let ended = {
            let mut state = shared.state.lock().unwrap();
            for (key, message) in state.writes.drain(..) {
                key.into_iter().for_each(|key| asks.written(key));
                out.extend(message);
            }
            if asks.settled() {
                asks.add(state.next_questions());
                if asks.settled() && state.heard.elapsed() >= PROBE_SILENCE {
                    asks.add(state.layout.strips.first().map(presence));
                }
            }
            state.ended || state.heard.elapsed() >= LOST_SILENCE
        };
        asks.fill(base, &mut out);
        if !out.is_empty() {
            if !matches!(timeout(SEND_LIMIT, sink.write_all(&out)).await, Ok(Ok(()))) {
                break;
            }
            shared.traffic.count_sent();
        }
        if ended {
            break;
        }
        let count = tokio::select! {
            read = source.read(&mut buffer) => match read {
                Ok(0) | Err(_) => break,
                Ok(count) => count,
            },
            () = shared.wake.notified() => continue,
            () = tokio::time::sleep(TICK) => continue,
        };
        let mut state = shared.state.lock().unwrap();
        state.heard = Instant::now();
        for heard in parser.push(&buffer[..count]).into_iter().filter_map(|message| ear.hear(message)) {
            let (key, raw) = match heard {
                Heard::Value(key, raw) => (key, raw),
                Heard::Scene(scene) => {
                    state.scene = (Some(scene), state.scene.1 + 1);
                    state.reload = true;
                    continue;
                }
            };
            let written = state.writes.iter().any(|(waiting, _)| *waiting == Some(key));
            if !asks.answered(key) || written || state.values.get(&key) == Some(&raw) {
                continue;
            }
            if matches!(state.stage, Stage::Details | Stage::Done) {
                shared.announce(state.updates(key, &raw), None);
            }
            state.values.insert(key, raw);
        }
    }
    shared.state.lock().unwrap().ended = true;
}
