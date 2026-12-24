//! The list of plugin chains the rack publishes, for playback and live inputs.
//!
//! Reads a file and connects on threads of its own; not for an audio callback.
use crate::MAX_CHANNELS;
use openfader_plugins::{
    link::{ChainClient, LinkInfo},
    model::MAX_CHAIN_CHANNELS,
};
use serde::Deserialize;
use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// How often the list of chains is looked at.
const LOOK: Duration = Duration::from_millis(200);
/// Where the list is, in the data folder.
pub(crate) const PLUGIN_LINKS: &str = "plugins/links.json";
/// A list larger than this is not ours.
const LONGEST_LIST: u64 = 1 << 20;

/// One chain of the list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Want {
    pub(crate) channels: Vec<usize>,
    pub(crate) link: LinkInfo,
}

#[derive(Deserialize)]
struct List {
    version: u32,
    scope: serde_json::Value,
    #[serde(default)]
    chains: Vec<serde_json::Value>,
}

type Connected = (Want, Option<ChainClient>);

pub(crate) struct Links {
    path: Option<PathBuf>,
    scope: serde_json::Value,
    channels: usize,
    rate: u32,
    text: Vec<u8>,
    looked: Option<Instant>,
    absent: bool,
    foreign: bool,
    wanted: Vec<Want>,
    connecting: Vec<Want>,
    sender: mpsc::Sender<Connected>,
    connected: mpsc::Receiver<Connected>,
}

impl Links {
    /// `scope` as the rack writes it, for audio with this layout.
    pub(crate) fn new(
        path: Option<PathBuf>,
        scope: serde_json::Value,
        channels: usize,
        rate: u32,
    ) -> Self {
        let (sender, connected) = mpsc::channel();
        Self {
            path,
            scope,
            channels,
            rate,
            text: Vec::new(),
            looked: None,
            absent: false,
            foreign: false,
            wanted: Vec::new(),
            connecting: Vec::new(),
            sender,
            connected,
        }
    }

    /// The chains that are meant to be there.
    pub(crate) fn wanted(&self) -> &[Want] {
        &self.wanted
    }

    /// The last list belongs to another scope.
    pub(crate) fn foreign(&self) -> bool {
        self.foreign
    }

    pub(crate) fn connecting(&self) -> bool {
        !self.connecting.is_empty()
    }

    /// Read the list if it is time to. True when it was read anew.
    pub(crate) fn look(&mut self) -> bool {
        if self.looked.is_some_and(|at| at.elapsed() < LOOK) {
            return false;
        }
        self.look_now()
    }

    pub(crate) fn look_now(&mut self) -> bool {
        self.looked = Some(Instant::now());
        self.read()
    }

    /// Connect to the chains `needed` says yes to, if that is not under way.
    pub(crate) fn connect(&mut self, needed: impl Fn(&Want) -> bool) {
        for want in &self.wanted {
            if self.connecting.contains(want) || !needed(want) {
                continue;
            }
            // Connecting may take a while when the other side hangs.
            let (sender, new) = (self.sender.clone(), want.clone());
            let connect = move || {
                let client = ChainClient::attach(&new.link).ok();
                let _ = sender.send((new, client));
            };
            let thread = thread::Builder::new().name("plugin link".into());
            if thread.spawn(connect).is_err() {
                let _ = self.sender.send((want.clone(), None));
            }
            self.connecting.push(want.clone());
        }
    }

    /// The next chain that is connected, or that could not be, if it is still
    /// wanted.
    pub(crate) fn connected(&mut self) -> Option<Connected> {
        loop {
            let (want, client) = self.connected.try_recv().ok()?;
            self.connecting.retain(|other| *other != want);
            if self.wanted.contains(&want) {
                return Some((want, client));
            }
        }
    }

    /// A list that cannot be read or understood changes nothing.
    fn read(&mut self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let mut text = Vec::new();
        let read = File::open(path).and_then(|file| file.take(LONGEST_LIST).read_to_end(&mut text));
        let understood = match read {
            Ok(_) if text == self.text => return false,
            Ok(_) => self.understand(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Once may be the moment in which it is replaced.
                if !std::mem::replace(&mut self.absent, true) {
                    return false;
                }
                Some((false, Vec::new()))
            }
            Err(_) => return false,
        };
        if !text.is_empty() {
            self.absent = false;
        }
        self.text = text;
        let Some((foreign, wanted)) = understood else {
            return false;
        };
        (self.foreign, self.wanted) = (foreign, wanted);
        true
    }

    /// Whether it is for another scope, and the chains. `None` when this is no
    /// list. Entries that do not fit the audio are left out.
    fn understand(&self, text: &[u8]) -> Option<(bool, Vec<Want>)> {
        let list: List = serde_json::from_slice(text).ok()?;
        if list.version != 1 {
            return None;
        }
        let mut wanted = Vec::new();
        if list.scope != self.scope {
            return Some((true, wanted));
        }
        let mut used = [false; MAX_CHANNELS];
        for chain in list.chains {
            #[derive(Deserialize)]
            struct Entry {
                channels: Vec<usize>,
                link: LinkInfo,
            }
            let Ok(Entry { channels, link }) = serde_json::from_value(chain) else {
                continue;
            };
            let mut taken = used;
            let fits = (1..=MAX_CHAIN_CHANNELS).contains(&channels.len())
                && channels.len() == usize::from(link.channels)
                && link.sample_rate == self.rate
                && link.max_block > 0
                && channels.iter().all(|&channel| {
                    channel < self.channels.min(MAX_CHANNELS)
                        && !std::mem::replace(&mut taken[channel], true)
                });
            if fits {
                used = taken;
                wanted.push(Want { channels, link });
            }
        }
        Some((false, wanted))
    }
}
