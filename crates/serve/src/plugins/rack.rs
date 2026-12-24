//! Which plugins sit on which channel, and the way back and forward through
//! its changes. No files and no processes in here.
use super::store::valid_state;
use openfader_plugins::model::{PluginRef, MAX_SLOTS};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

const MOST_STEPS: usize = 100;
const MOST_CHAINS: usize = 1024;
/// Channels are counted from 0 and stay below this.
pub const MOST_CHANNELS: u16 = 1024;

/// Stands for "the settings this plugin has here". The file behind it changes
/// as the plugin is used; another preset or another plugin gets another id.
/// Steps back and forward therefore bring the latest settings with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateId(u64);

impl StateId {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Relaxed))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub id: String,
    pub plugin: PluginRef,
    pub bypass: bool,
    pub state: StateId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub id: String,
    pub channels: Vec<u16>,
    pub on: bool,
    pub slots: Vec<Slot>,
}

enum Change {
    Rack {
        before: Vec<Chain>,
        after: Vec<Chain>,
    },
    Param {
        slot: String,
        param: u32,
        /// Not known before the plugin has told its values.
        from: Option<f64>,
        to: f64,
    },
}

struct Step {
    name: String,
    change: Change,
}

/// A parameter to set after a step back or forward.
#[derive(Debug, PartialEq)]
pub struct Turn {
    pub slot: String,
    pub param: u32,
    pub value: f64,
}

pub struct Rack {
    pub chains: Vec<Chain>,
    next: u64,
    states: HashMap<StateId, Option<String>>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The newest step is a parameter that is still being moved.
    moving: bool,
    /// Why nothing may be changed.
    pub locked: Option<String>,
    /// Differs from the file.
    pub unsaved: bool,
}

impl Default for Rack {
    fn default() -> Self {
        Self {
            chains: Vec::new(),
            next: 1,
            states: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            moving: false,
            locked: None,
            unsaved: false,
        }
    }
}

type Done<T = ()> = Result<T, String>;

fn no_slot<T>() -> Done<T> {
    Err("This plugin is no longer in the chain.".into())
}

fn full<T>() -> Done<T> {
    Err(format!("A channel holds {MAX_SLOTS} plugins at most."))
}

impl Rack {
    pub fn locked(reason: String) -> Self {
        Self {
            locked: Some(reason),
            ..Self::default()
        }
    }

    pub fn is_blank(&self) -> bool {
        self.chains.is_empty() && self.undo.is_empty() && self.redo.is_empty() && !self.unsaved
    }

    pub fn slot(&self, id: &str) -> Option<(&Chain, &Slot)> {
        self.chains.iter().find_map(|chain| {
            let slot = chain.slots.iter().find(|slot| slot.id == id)?;
            Some((chain, slot))
        })
    }

    pub fn on_channel(&self, channel: u16) -> Option<&Chain> {
        let mut chains = self.chains.iter();
        chains.find(|chain| chain.channels.contains(&channel))
    }

    /// The channels with at least one plugin.
    pub fn filled(&self) -> Vec<u16> {
        let chains = self.chains.iter().filter(|chain| !chain.slots.is_empty());
        chains.flat_map(|chain| chain.channels.clone()).collect()
    }

    fn slot_mut(&mut self, id: &str) -> Done<&mut Slot> {
        let mut slots = self.chains.iter_mut().flat_map(|chain| &mut chain.slots);
        slots.find(|slot| slot.id == id).map_or_else(no_slot, Ok)
    }

    // States

    pub fn state(&self, id: StateId) -> Option<&str> {
        self.states.get(&id)?.as_deref()
    }

    /// The plugin's settings were stored. False when nothing here needs them.
    pub fn stored(&mut self, id: StateId, sha: Option<String>) -> bool {
        let Some(state) = self.states.get_mut(&id) else {
            return false;
        };
        if *state != sha {
            *state = sha;
            self.unsaved = true;
        }
        true
    }

    pub fn used_states(&self) -> impl Iterator<Item = &str> {
        self.states.values().flatten().map(String::as_str)
    }

    fn new_state(&mut self, sha: Option<String>) -> StateId {
        let id = StateId::new();
        self.states.insert(id, sha);
        id
    }

    fn new_slot(&mut self, plugin: PluginRef, bypass: bool, sha: Option<String>) -> Slot {
        self.next += 1;
        Slot {
            id: format!("s{}", self.next),
            plugin,
            bypass,
            state: self.new_state(sha),
        }
    }

    fn new_chain(&mut self, channels: Vec<u16>) -> Chain {
        self.next += 1;
        Chain {
            id: format!("c{}", self.next),
            channels,
            on: true,
            slots: Vec::new(),
        }
    }

    // Changes

    /// Every change of the rack goes through here and becomes one step.
    fn change<T>(&mut self, name: String, edit: impl FnOnce(&mut Self) -> Done<T>) -> Done<T> {
        if let Some(reason) = &self.locked {
            return Err(reason.clone());
        }
        let before = self.chains.clone();
        let result = edit(self);
        if result.is_err() {
            self.chains = before;
            return result;
        }
        self.chains
            .retain(|chain| !chain.slots.is_empty() || chain.channels.len() > 1 || !chain.on);
        self.chains.sort_by_key(|chain| chain.channels[0]);
        if self.chains != before {
            let after = self.chains.clone();
            self.unsaved = true;
            self.push(name, Change::Rack { before, after });
        }
        result
    }

    fn push(&mut self, name: String, change: Change) {
        self.redo.clear();
        self.moving = false;
        self.undo.push(Step { name, change });
        if self.undo.len() > MOST_STEPS {
            self.undo.remove(0);
        }
        self.forget_states();
    }

    fn forget_states(&mut self) {
        let steps = self.undo.iter().chain(&self.redo);
        let steps = steps.flat_map(|step| match &step.change {
            Change::Rack { before, after } => [before.as_slice(), after.as_slice()],
            Change::Param { .. } => [&[][..], &[][..]],
        });
        let named: HashSet<StateId> = steps
            .chain([self.chains.as_slice()])
            .flatten()
            .flat_map(|chain| &chain.slots)
            .map(|slot| slot.state)
            .collect();
        self.states.retain(|id, _| named.contains(id));
    }

    pub fn add(&mut self, channel: u16, plugin: PluginRef, index: Option<usize>) -> Done<String> {
        self.insert(format!("Add {}", plugin.name), channel, plugin, None, index)
    }

    /// `sha`: the settings to start with.
    pub fn insert(
        &mut self,
        step: String,
        channel: u16,
        plugin: PluginRef,
        sha: Option<String>,
        index: Option<usize>,
    ) -> Done<String> {
        self.change(step, |rack| {
            let slot = rack.new_slot(plugin, false, sha);
            let id = slot.id.clone();
            let chain = rack.make_chain(channel);
            if chain.slots.len() >= MAX_SLOTS {
                return full();
            }
            let index = index.unwrap_or(usize::MAX).min(chain.slots.len());
            chain.slots.insert(index, slot);
            Ok(id)
        })
    }

    fn make_chain(&mut self, channel: u16) -> &mut Chain {
        let mut chains = self.chains.iter();
        let at = chains.position(|chain| chain.channels.contains(&channel));
        let at = at.unwrap_or_else(|| {
            let chain = self.new_chain(vec![channel]);
            self.chains.push(chain);
            self.chains.len() - 1
        });
        &mut self.chains[at]
    }

    pub fn move_to(&mut self, id: &str, index: usize) -> Done {
        let name = self.name_of(id)?;
        self.change(format!("Move {name}"), |rack| {
            let mut chains = rack.chains.iter_mut();
            let found = chains.find_map(|chain| {
                let at = chain.slots.iter().position(|slot| slot.id == id)?;
                Some((chain, at))
            });
            let Some((chain, at)) = found else {
                return no_slot();
            };
            let slot = chain.slots.remove(at);
            let index = index.min(chain.slots.len());
            chain.slots.insert(index, slot);
            Ok(())
        })
    }

    pub fn remove(&mut self, id: &str) -> Done {
        let name = self.name_of(id)?;
        self.change(format!("Remove {name}"), |rack| {
            let chains = rack.chains.iter_mut();
            chains.for_each(|chain| chain.slots.retain(|slot| slot.id != id));
            Ok(())
        })
    }

    pub fn bypass(&mut self, id: &str, bypass: bool) -> Done {
        let name = self.name_of(id)?;
        let word = if bypass { "off" } else { "on" };
        self.change(format!("Turn {word} {name}"), |rack| {
            rack.slot_mut(id)?.bypass = bypass;
            Ok(())
        })
    }

    pub fn chain_on(&mut self, id: &str, on: bool) -> Done {
        let word = if on { "on" } else { "off" };
        self.change(format!("Turn {word} plugins"), |rack| {
            let mut chains = rack.chains.iter_mut();
            let Some(chain) = chains.find(|chain| chain.id == id) else {
                return Err("This plugin chain is not there any more.".into());
            };
            chain.on = on;
            Ok(())
        })
    }

    /// One chain for `channel` and the next one.
    pub fn pair(&mut self, channel: u16) -> Done {
        let (first, second) = (u32::from(channel) + 1, u32::from(channel) + 2);
        self.change(format!("Pair channels {first} and {second}"), |rack| {
            let both = vec![channel, channel + 1];
            let has = |chain: &Chain, c| chain.channels.contains(c);
            let mut old = Vec::new();
            while let Some(at) = rack
                .chains
                .iter()
                .position(|chain| both.iter().any(|c| has(chain, c)))
            {
                old.push(rack.chains.remove(at));
            }
            if old.iter().any(|chain| chain.channels == both) {
                rack.chains.append(&mut old);
                return Ok(());
            }
            if old.iter().any(|chain| chain.channels.len() > 1) {
                return Err("One of these channels is paired with another one.".into());
            }
            let mut filled = old.iter().filter(|chain| !chain.slots.is_empty());
            let mut chain = match (filled.next(), filled.next()) {
                (Some(_), Some(_)) => {
                    return Err(
                        "Both channels have plugins. Remove them from one channel first.".into(),
                    )
                }
                (Some(chain), None) => chain.clone(),
                _ => rack.new_chain(Vec::new()),
            };
            chain.channels = both;
            rack.chains.push(chain);
            Ok(())
        })
    }

    /// Both channels keep the plugins, the second one gets copies.
    pub fn unpair(&mut self, channel: u16) -> Done {
        let Some(chain) = self.on_channel(channel).filter(|c| c.channels.len() > 1) else {
            return Ok(());
        };
        let (id, channels) = (chain.id.clone(), chain.channels.clone());
        let slots: Vec<_> = chain.slots.iter().map(|slot| self.file(slot)).collect();
        let on = chain.on;
        let name = format!(
            "Separate channels {} and {}",
            u32::from(channels[0]) + 1,
            u32::from(channels[1]) + 1
        );
        self.change(name, |rack| {
            for chain in rack.chains.iter_mut().filter(|chain| chain.id == id) {
                chain.channels.truncate(1);
            }
            for channel in &channels[1..] {
                let mut copy = rack.new_chain(vec![*channel]);
                copy.on = on;
                copy.slots = slots.iter().map(|slot| rack.copy(slot)).collect();
                rack.chains.push(copy);
            }
            Ok(())
        })
    }

    pub fn load_state(&mut self, id: &str, preset: &str, sha: Option<String>) -> Done {
        self.change(format!("Load {preset}"), |rack| {
            let state = rack.new_state(sha);
            rack.slot_mut(id)?.state = state;
            Ok(())
        })
    }

    /// The plugins of a preset instead of the ones on this channel.
    pub fn fill(&mut self, channel: u16, preset: &str, plugins: &[SlotFile]) -> Done {
        self.change(format!("Load {preset}"), |rack| {
            let slots = plugins.iter().map(|slot| rack.copy(slot)).collect();
            rack.make_chain(channel).slots = slots;
            Ok(())
        })
    }

    /// Everything as in another rack. Channels that are not here stay out.
    pub fn copy_from(&mut self, chains: &[ChainFile], tracks: Option<u16>) -> Done {
        self.change("Copy plugins".into(), |rack| {
            let here = |chain: &&ChainFile| {
                let mut channels = chain.channels.iter();
                channels.all(|channel| tracks.is_none_or(|tracks| *channel < tracks))
            };
            rack.chains.clear();
            for chain in chains.iter().filter(here) {
                let mut copy = rack.new_chain(chain.channels.clone());
                copy.on = chain.on;
                copy.slots = chain.slots.iter().map(|slot| rack.copy(slot)).collect();
                rack.chains.push(copy);
            }
            Ok(())
        })
    }

    /// The plugins of one chain on other channels, instead of those there.
    pub fn copy_chain(&mut self, id: &str, channels: &[u16]) -> Done {
        let chain = self.chains.iter().find(|chain| chain.id == id);
        let Some(chain) = chain.filter(|chain| !chain.slots.is_empty()) else {
            return Err("There are no plugins to copy.".into());
        };
        let (on, mut done) = (chain.on, chain.channels.clone());
        let slots: Vec<_> = chain.slots.iter().map(|slot| self.file(slot)).collect();
        self.change("Copy plugins".into(), |rack| {
            for channel in channels {
                if done.contains(channel) {
                    continue;
                }
                let copies = slots.iter().map(|slot| rack.copy(slot)).collect();
                let chain = rack.make_chain(*channel);
                chain.slots = copies;
                chain.on = on;
                // Both of a pair.
                done.extend_from_slice(&chain.channels);
            }
            Ok(())
        })
    }

    fn copy(&mut self, slot: &SlotFile) -> Slot {
        self.new_slot(slot.plugin.clone(), slot.bypass, slot.state.clone())
    }

    fn name_of(&self, id: &str) -> Done<String> {
        self.slot(id)
            .map_or_else(no_slot, |(_, slot)| Ok(slot.plugin.name.clone()))
    }

    // Parameters

    /// A parameter was moved. Moves of one parameter are one step until `done`.
    pub fn moved(&mut self, turn: &Turn, name: &str, from: Option<f64>, done: bool) {
        if let (true, Some(Step { change, .. })) = (self.moving, self.undo.last_mut()) {
            match change {
                Change::Param {
                    slot, param, to, ..
                } if *slot == turn.slot && *param == turn.param => {
                    *to = turn.value;
                    self.moving = !done;
                    return;
                }
                _ => {}
            }
        }
        let change = Change::Param {
            slot: turn.slot.clone(),
            param: turn.param,
            from,
            to: turn.value,
        };
        self.push(format!("Change {name}"), change);
        self.moving = !done;
    }

    /// The plugin refused the newest move.
    pub fn not_moved(&mut self, turn: &Turn) {
        let refused = |step: &Step| {
            matches!(&step.change, Change::Param { slot, param, .. }
                if *slot == turn.slot && *param == turn.param)
        };
        if self.undo.last().is_some_and(refused) {
            self.undo.pop();
            self.moving = false;
        }
    }

    /// Values from before moves that were made without knowing them.
    pub fn values(&mut self, of: &str, value: impl Fn(u32) -> Option<f64>) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            if let Change::Param {
                slot, param, from, ..
            } = &mut step.change
            {
                if slot == of && from.is_none() {
                    *from = value(*param);
                }
            }
        }
    }

    // Undo

    pub fn next_undo(&self) -> Option<&str> {
        self.undo.last().map(|step| step.name.as_str())
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.redo.last().map(|step| step.name.as_str())
    }

    /// One step back or forward. A parameter has to be set by the caller;
    /// `loaded` says whether that is possible for a slot. `missing` are slots
    /// whose plugins are not installed. Their steps are left out, or none of
    /// the steps before could be reached.
    pub fn step(
        &mut self,
        back: bool,
        loaded: impl Fn(&str) -> bool,
        missing: impl Fn(&str) -> bool,
    ) -> Done<Option<Turn>> {
        if let Some(reason) = &self.locked {
            return Err(reason.clone());
        }
        self.moving = false;
        let steps = if back { &self.undo } else { &self.redo };
        let Some(step) = steps.last() else {
            let word = if back { "undo" } else { "redo" };
            return Err(format!("There is nothing to {word}."));
        };
        let mut turn = None;
        let mut left_out = None;
        match &step.change {
            Change::Param { slot, .. } if missing(slot) => {
                let plugin = self.slot(slot).map(|(_, slot)| slot.plugin.name.as_str());
                let word = if back { "undone" } else { "redone" };
                left_out = Some(format!(
                    "This step cannot be {word}: {} is not installed.",
                    plugin.unwrap_or("the plugin")
                ));
            }
            Change::Rack { before, after } => {
                self.chains = if back { before } else { after }.clone();
                self.unsaved = true;
            }
            Change::Param {
                slot,
                param,
                from,
                to,
            } => {
                let value = if back { *from } else { Some(*to) };
                match value.filter(|_| loaded(slot)) {
                    Some(value) => {
                        turn = Some(Turn {
                            slot: slot.clone(),
                            param: *param,
                            value,
                        })
                    }
                    None => return Err("The plugin is not ready yet.".into()),
                }
            }
        }
        if back {
            self.redo.extend(self.undo.pop());
        } else {
            self.undo.extend(self.redo.pop());
        }
        left_out.map_or(Ok(turn), Err)
    }

    // Files

    pub fn file(&self, slot: &Slot) -> SlotFile {
        SlotFile {
            slot: slot.id.clone(),
            plugin: slot.plugin.clone(),
            bypass: slot.bypass,
            state: self.state(slot.state).map(str::to_owned),
        }
    }

    pub fn to_file(&self, version: u64) -> RackFile {
        let chain = |chain: &Chain| ChainFile {
            id: chain.id.clone(),
            channels: chain.channels.clone(),
            on: chain.on,
            slots: chain.slots.iter().map(|slot| self.file(slot)).collect(),
        };
        RackFile {
            version,
            next: self.next,
            chains: self.chains.iter().map(chain).collect(),
        }
    }

    /// `None` when the file says something that cannot be.
    pub fn from_file(file: RackFile) -> Option<Self> {
        let (mut ids, mut channels) = (HashSet::new(), HashSet::new());
        let mut chains = file.chains.iter();
        let good = file.chains.len() <= MOST_CHAINS
            && file.next < u64::MAX / 2
            && chains.all(|chain| {
                let (first, count) = (chain.channels.first(), chain.channels.len());
                valid_id(&chain.id)
                    && ids.insert(&chain.id)
                    && (1..=2).contains(&count)
                    && chain.channels.iter().all(|c| *c < MOST_CHANNELS)
                    && (count == 1 || first.map(|c| c + 1) == chain.channels.last().copied())
                    && chain.channels.iter().all(|c| channels.insert(*c))
                    && chain.slots.len() <= MAX_SLOTS
                    && chain.slots.iter().all(valid_slot)
                    && chain.slots.iter().all(|slot| ids.insert(&slot.slot))
            });
        if !good {
            return None;
        }
        let mut rack = Self::default();
        // Ids are never used twice, whatever the file says is next.
        let numbers = ids.iter().filter_map(|id| id.get(1..)?.parse::<u64>().ok());
        let numbers = numbers.filter(|number| *number < u64::MAX / 2);
        rack.next = numbers.fold(file.next, u64::max);
        for chain in file.chains {
            let mut slots = Vec::new();
            for slot in chain.slots {
                slots.push(Slot {
                    id: slot.slot,
                    plugin: slot.plugin,
                    bypass: slot.bypass,
                    state: rack.new_state(slot.state),
                });
            }
            rack.chains.push(Chain {
                id: chain.id,
                channels: chain.channels,
                on: chain.on,
                slots,
            });
        }
        rack.chains.sort_by_key(|chain| chain.channels[0]);
        Some(rack)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RackFile {
    pub version: u64,
    next: u64,
    pub chains: Vec<ChainFile>,
}

impl RackFile {
    /// See [`Rack::filled`].
    pub fn filled(&self) -> Vec<u16> {
        let chains = self.chains.iter().filter(|chain| !chain.slots.is_empty());
        let mut channels: Vec<u16> = chains.flat_map(|chain| chain.channels.clone()).collect();
        channels.sort_unstable();
        channels
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChainFile {
    id: String,
    pub channels: Vec<u16>,
    on: bool,
    pub slots: Vec<SlotFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SlotFile {
    #[serde(default)]
    pub slot: String,
    pub plugin: PluginRef,
    #[serde(default)]
    pub bypass: bool,
    /// Checksum of the settings, which is also the name of their file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

fn valid_id(id: &str) -> bool {
    (2..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub fn valid_slot(slot: &SlotFile) -> bool {
    let plugin = &slot.plugin;
    let texts = [
        &plugin.id,
        &plugin.name,
        &plugin.vendor,
        &plugin.version,
        &plugin.path,
    ];
    valid_id(&slot.slot)
        && !plugin.id.is_empty()
        && texts.iter().all(|text| text.len() <= 4096)
        && slot.state.as_deref().is_none_or(valid_state)
}
