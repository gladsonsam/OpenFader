//! One cursor on the session's ordered receives. A late query reply is an
//! unsolicited packet too, so packet count cannot represent a route revision.
use super::*;

#[derive(Default)]
pub(crate) struct Observations {
    links: [Option<bool>; 8],
    preamp_link: Option<bool>,
    gains: [Option<f32>; addrs::INPUT_CHANNELS as usize],
    selectors: [[Option<i32>; 3]; 16],
}

/// What a changed route or link can alter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Affected {
    /// One bit for each input channel.
    Channels(u16),
    All,
}

impl Affected {
    pub(crate) fn includes(self, ch: usize) -> bool {
        match self {
            Self::Channels(mask) => mask & (1 << ch) != 0,
            Self::All => true,
        }
    }
}

fn changed<T: Copy + PartialEq>(slot: &mut Option<T>, next: Option<T>) -> bool {
    let previous = std::mem::replace(slot, next);
    previous.is_some() && previous != next
}

/// Keep matched and unmatched physical reads in the same socket order.
/// A first query can establish a baseline. Later changes retire the cache
/// even on a matched read, since an incidental query may discard its result.
#[derive(Default)]
pub(crate) struct PhysicalReads {
    gains: [Option<f32>; 18],
    phantom: [Option<bool>; addrs::INPUT_CHANNELS as usize],
}

fn invalidates<T: Copy + PartialEq>(slot: &mut Option<T>, value: Option<T>, matched: bool) -> bool {
    if matched {
        // Once unknown, a failed refresh cannot queue itself again.
        return changed(slot, value);
    }
    std::mem::replace(slot, value) != value || value.is_none()
}

impl PhysicalReads {
    pub(crate) fn invalidates(&mut self, msg: &OscMessage, matched: bool) -> bool {
        let Some(path) = msg.addr.strip_prefix("/headamp/") else {
            return true;
        };
        let (id, leaf) = match path.split_once('/') {
            Some((id, field)) => (id, Some(field)),
            None => (path, None),
        };
        if id.len() != 2 || !id.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
        let Ok(head) = id.parse::<i32>() else {
            return true;
        };
        let source = ActiveSource {
            mode: 0,
            index: head - 1,
        };
        // Track every address the family answers, on any model.
        let Ok(target) = source.preamp(Some(models::offline())) else {
            return true;
        };
        let index = source.index as usize;
        let gain = &mut self.gains[index];
        match (leaf, msg.args.as_slice()) {
            (Some("gain"), [OscType::Float(wire)]) => {
                invalidates(gain, native_gain_db(*wire, target.max_db).ok(), matched)
            }
            (Some("phantom"), [OscType::Int(on @ 0..=1)]) if target.phantom => {
                invalidates(&mut self.phantom[index], Some(*on == 1), matched)
            }
            (None, [OscType::Float(wire), OscType::Int(on @ 0..=1)]) if target.phantom => {
                let gain_changed = invalidates(gain, mic_gain_db(*wire).ok(), matched);
                let phantom_changed =
                    invalidates(&mut self.phantom[index], Some(*on == 1), matched);
                gain_changed || phantom_changed
            }
            (Some("gain"), _) => invalidates(gain, None, matched),
            (Some("phantom"), _) if target.phantom => {
                invalidates(&mut self.phantom[index], None, matched)
            }
            _ => {
                let gain_changed = invalidates(gain, None, matched);
                let phantom_changed = self
                    .phantom
                    .get_mut(index)
                    .is_some_and(|slot| invalidates(slot, None, matched));
                gain_changed || phantom_changed
            }
        }
    }
}

impl Observations {
    // A repeated native gain is only a read. Loss of a known value or a
    // change followed by a reversal must retire an unequal-gain approval.
    pub(crate) fn changed_gain(&mut self, msg: &OscMessage) -> Option<usize> {
        let path = msg.addr.strip_prefix("/headamp/")?;
        let (id, leaf) = path.split_once('/').unwrap_or((path, ""));
        let i = id.parse::<usize>().ok()?.checked_sub(1)?;
        let value = match (leaf, msg.args.as_slice()) {
            ("gain", [OscType::Float(wire)])
            | ("", [OscType::Float(wire), OscType::Int(0..=1)]) => mic_gain_db(*wire).ok(),
            ("gain" | "", _) => None,
            _ => return None,
        };
        changed(self.gains.get_mut(i)?, value).then_some(i)
    }

    /// The channel a selector reply belongs to and the mic input it now
    /// listens to, or -1.
    pub(crate) fn listening(&self, addr: &str) -> Option<(usize, i32)> {
        let (ch, _) = addr.strip_prefix("/ch/")?.split_once('/')?;
        let ch = ch.parse::<usize>().ok()?.checked_sub(1)?;
        let [analog, _, bank] = self.selectors.get(ch)?;
        let head = analog.filter(|_| *bank == Some(0)).unwrap_or(-1);
        Some((ch, head))
    }

    /// The channels whose preamp ownership a selector change on `ch` can
    /// alter: those that select its old or new input, and the partners that
    /// a stereo link joins to them. An unknown value counts as a match.
    fn affected(&self, ch: usize, before: Option<i32>) -> Affected {
        let (Some(before), Some(now)) = (before, self.selectors[ch][0]) else {
            return Affected::All;
        };
        let mut inputs = vec![gain_source(before), gain_source(now)];
        let mut mask = 1u16 << ch;
        loop {
            let previous = mask;
            for (i, [analog, ..]) in self.selectors.iter().enumerate() {
                let joined = self.links[i / 2] != Some(false) && mask & (1 << (i ^ 1)) != 0;
                if joined || analog.is_none_or(|a| inputs.contains(&gain_source(a))) {
                    mask |= 1 << i;
                    inputs.extend(analog.map(gain_source));
                }
            }
            if mask == previous {
                return Affected::Channels(mask);
            }
        }
    }

    /// First observations establish a baseline. Invalidate on a change or
    /// loss of known state, even if the next packet restores the old value.
    pub(crate) fn observe(&mut self, msg: &OscMessage) -> Option<Affected> {
        let ch = msg
            .addr
            .strip_prefix("/ch/")
            .and_then(|rest| rest.split_once('/')?.0.parse::<usize>().ok())
            .filter(|ch| (1..=self.selectors.len()).contains(ch))
            .map(|ch| ch - 1);
        let before = ch.and_then(|ch| self.selectors[ch][0]);
        self.changes(msg)
            .then(|| ch.map_or(Affected::All, |ch| self.affected(ch, before)))
    }

    fn changes(&mut self, msg: &OscMessage) -> bool {
        let addr = msg.addr.as_str();
        if addr == assignments::CHANNEL_LINKS {
            let links = assignments::channel_links(msg);
            let mut dirty = false;
            for (index, slot) in self.links.iter_mut().enumerate() {
                dirty |= changed(slot, links.map(|bits| bits[index]));
            }
            return dirty;
        }
        if addr.starts_with("/config/chlink/") {
            if let Some((pair, linked)) = assignments::parse_channel_link(msg) {
                return changed(&mut self.links[pair], Some(linked));
            }
            let dirty = self.links.iter().any(Option::is_some);
            self.links.fill(None);
            return dirty;
        }
        if matches!(addr, "/config/linkcfg" | "/config/linkcfg/preamp") {
            let value = link_policy::parse(msg).and_then(|rows| {
                rows.into_iter()
                    .find(|(index, _)| link_policy::IDS[*index] == "preamp")
                    .map(|(_, value)| value)
            });
            return changed(&mut self.preamp_link, value);
        }
        let Some((ch, field)) = addr.strip_prefix("/ch/").and_then(|s| s.split_once('/')) else {
            return false;
        };
        let Ok(ch @ 1..=16) = ch.parse::<usize>() else {
            return false;
        };
        let [analog, usb, bank] = &mut self.selectors[ch - 1];
        match field {
            "config/insrc" => changed(analog, input::source_selector(msg, 18).ok()),
            "config/rtnsrc" => changed(usb, input::source_selector(msg, 17).ok()),
            "preamp/rtnsw" => changed(bank, input::source_selector(msg, 1).ok()),
            // XR18 1.20: /ch/15/config and /ch/16/config distinguish
            // the inactive analog selector from the active USB selector.
            "config" => {
                let values = match msg.args.as_slice() {
                    [OscType::String(_), OscType::Int(_), OscType::Int(a @ 0..=18), OscType::Int(u @ 0..=17)] => {
                        Some((*a, *u))
                    }
                    _ => None,
                };
                let a = changed(analog, values.map(|v| v.0));
                let u = changed(usb, values.map(|v| v.1));
                a || u
            }
            "preamp" => {
                let value = match msg.args.get(1) {
                    Some(OscType::Int(value @ 0..=1)) => Some(*value),
                    _ => None,
                };
                changed(bank, value)
            }
            _ => false,
        }
    }
}
