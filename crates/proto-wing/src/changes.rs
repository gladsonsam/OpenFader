//! Cheap search for settings that changed on the console. One request returns
//! a whole node as text (WING Remote Protocols, "Node data dump"). The text is
//! only compared with the last one: what differs is read again by its own
//! address, so nothing depends on how the text writes a number.
//! It needs no subscription, which the console grants to one client only.
use crate::{
    mapping::{mapping, root, STRIPS},
    outputs, source, WingDriver, QUERY_TIMEOUT,
};
use anyhow::Context;
use openfader_core::{StripId, StripKind};
use openfader_transport::{osc, OscSession};
use rosc::OscType;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, Weak},
};
use tokio::sync::broadcast::error::RecvError;

const MUTE_GROUPS: u16 = 8;
/// Source groups whose sockets carry a preamp or a mode.
pub(crate) const SOURCES: &[&str] = &[
    "LCL", "AUX", "A", "B", "C", "SC", "USB", "CRD", "MOD", "PLAY", "AES", "USR",
];
/// What an input strip shows of the socket behind it.
const SOCKET: &[&str] = &[
    "gain",
    "phantom",
    source::MODE,
    source::WRITABLE,
    source::EFFECTIVE,
    source::NAME,
    source::COLOR,
    source::MUTE,
    // Of the strips that follow their source.
    "name",
    "color",
    "icon",
];

/// A setting to read again, or everything of the strip.
pub type Change = (StripId, Option<&'static str>);

#[derive(Default)]
struct Texts {
    session: Weak<OscSession>,
    last: HashMap<usize, String>,
}
#[derive(Default)]
pub(crate) struct Changes(Mutex<Texts>);

enum Part {
    Strip(StripId),
    Source(&'static str),
    MuteGroups,
    Outputs(usize),
}
impl Part {
    fn at(part: usize) -> Option<Self> {
        if part < STRIPS {
            return Some(Self::Strip(StripId(part as u16)));
        }
        match SOURCES.get(part - STRIPS) {
            Some(group) => Some(Self::Source(group)),
            None => match part - STRIPS - SOURCES.len() {
                0 => Some(Self::MuteGroups),
                n => (n <= outputs::PARTS).then(|| Self::Outputs(n - 1)),
            },
        }
    }
    fn path(&self) -> anyhow::Result<String> {
        Ok(match self {
            Self::Strip(strip) => root(*strip)?.0,
            Self::Source(group) => format!("/io/in/{group}"),
            Self::MuteGroups => "/mgrp".into(),
            Self::Outputs(group) => outputs::node(*group).context("WING: no such outputs")?,
        })
    }
}

/// The settings in a node text: a leading dot goes up one level, other dots go
/// down. `None` when a free text, such as a name, makes that ambiguous.
pub(crate) fn settings(text: &str) -> Option<BTreeMap<String, &str>> {
    parse(text, false)
}

/// The same without what looks like no setting. A free text can then hide some
/// others or give them a wrong value, so what differs has to be read again.
pub(crate) fn known_settings(text: &str) -> Option<BTreeMap<String, &str>> {
    parse(text, true)
}

fn parse(text: &str, skip: bool) -> Option<BTreeMap<String, &str>> {
    let mut at: Vec<&str> = Vec::new();
    let mut found = BTreeMap::new();
    for token in text.split(',').filter(|token| !token.is_empty()) {
        let Some((key, value)) = token.split_once('=') else {
            if skip {
                continue;
            }
            return None;
        };
        let down = key.trim_start_matches('.');
        at.truncate(at.len().checked_sub(key.len() - down.len())?);
        at.extend(down.split('.'));
        found.insert(at.join("/"), value);
        at.pop();
    }
    Some(found)
}

/// The paths that differ, or `None` when only a full read can tell.
fn differing(before: &str, after: &str) -> Option<Vec<String>> {
    let (before, after) = (settings(before)?, settings(after)?);
    let all = before
        .keys()
        .chain(after.keys().filter(|key| !before.contains_key(*key)));
    Some(
        all.filter(|key| before.get(*key) != after.get(*key))
            .cloned()
            .collect(),
    )
}

/// A mixer or a network that does not carry these long replies must not hold up
/// the values, so this uses neither their queues nor their repeats.
pub(crate) async fn node_text(session: &OscSession, path: &str) -> anyhow::Result<String> {
    let mut replies = session.subscribe_updates();
    let node = vec![OscType::String("*".into())];
    session
        .socket()
        .send(&osc::encode_message(path, node)?)
        .await?;
    tokio::time::timeout(QUERY_TIMEOUT, async {
        loop {
            match replies.recv().await {
                Ok(message) if message.addr == path => {
                    if let Some(OscType::String(text)) = message.args.into_iter().next() {
                        return Ok(text);
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => anyhow::bail!("WING: the connection ended"),
            }
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("{path}: timed out after {QUERY_TIMEOUT:?}"))?
}

impl WingDriver {
    pub fn change_parts(&self) -> usize {
        STRIPS + SOURCES.len() + 1 + outputs::PARTS
    }

    /// Read the sources of one output group. False when some are missing.
    pub(crate) async fn read_output_group(&self, group: usize) -> anyhow::Result<bool> {
        let session = self.session()?;
        let begun = std::time::Instant::now();
        let text = node_text(&session, &Part::Outputs(group).path()?).await?;
        self.ensure_current(&session)?;
        let settings = settings(&text).context("WING: unreadable outputs")?;
        Ok(self.learn_outputs(&session, group, &settings, begun))
    }

    /// Look at one part and tell what differs from the last look at it.
    pub async fn changed_settings(&self, part: usize) -> anyhow::Result<Vec<Change>> {
        let looked = Part::at(part).context("WING: no such part")?;
        let session = self.session()?;
        let begun = std::time::Instant::now();
        let text = node_text(&session, &looked.path()?).await?;
        self.ensure_current(&session)?;
        let before = {
            let mut texts = self.changes.0.lock().unwrap();
            if !texts.session.ptr_eq(&std::sync::Arc::downgrade(&session)) {
                *texts = Texts {
                    session: std::sync::Arc::downgrade(&session),
                    last: HashMap::new(),
                };
            }
            texts.last.insert(part, text.clone())
        };
        if let Part::Strip(strip) = &looked {
            self.learn_send_pan_links(*strip, &text);
        }
        if let (Part::Strip(strip), Some(settings)) = (&looked, settings(&text)) {
            self.learn_inserts(*strip, &settings, begun);
        }
        // A write from here is known without a look. When the console takes it
        // back before the next one, the text is the same as before.
        if before.as_ref() == Some(&text) && !matches!(looked, Part::Outputs(_)) {
            return Ok(Vec::new());
        }
        Ok(match looked {
            Part::Strip(strip) => self.strip_changes(strip, before.as_deref(), &text),
            Part::Source(_) => (0..STRIPS as u16)
                .map(StripId)
                .filter(|strip| matches!(root(*strip), Ok((_, StripKind::In | StripKind::Ret))))
                .flat_map(|strip| SOCKET.iter().map(move |id| (strip, Some(*id))))
                .collect(),
            Part::MuteGroups => (0..MUTE_GROUPS)
                .flat_map(|group| {
                    ["_mute_group", "_mute_group_name"].map(|id| (StripId(group), Some(id)))
                })
                .collect(),
            // The text says it all, so nothing has to be read again.
            Part::Outputs(group) => {
                if let Some(settings) = settings(&text) {
                    self.learn_outputs(&session, group, &settings, begun);
                }
                Vec::new()
            }
        })
    }

    fn strip_changes(&self, strip: StripId, before: Option<&str>, after: &str) -> Vec<Change> {
        let all = vec![(strip, None)];
        let Some(paths) = before.and_then(|before| differing(before, after)) else {
            return all;
        };
        let Ok((base, _)) = root(strip) else {
            return all;
        };
        let mut changes = Vec::new();
        for path in paths {
            // The model and the source decide what other settings mean.
            if path.ends_with("mdl") || path.starts_with("in/conn/") || path == "in/set/altsrc" {
                return all;
            }
            let shown: &[&'static str] = match path.as_str() {
                "name" | "$name" => &["name"],
                "col" | "$col" => &["color"],
                "icon" | "$icon" => &["icon"],
                "clink" => &[source::LINK, "name", "color", "icon"],
                _ => &[],
            };
            if !shown.is_empty() {
                changes.extend(shown.iter().map(|id| (strip, Some(*id))));
                continue;
            }
            let path = format!("{base}/{path}");
            let known = changes.len();
            for &id in openfader_core::MixerDriver::capabilities(self) {
                if mapping(strip, id).is_ok_and(|m| m.path == path) {
                    changes.push((strip, Some(id)));
                }
            }
            if changes.len() == known {
                return all;
            }
        }
        changes
    }
}
