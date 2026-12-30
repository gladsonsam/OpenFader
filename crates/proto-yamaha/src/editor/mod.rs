//! Editor and parameter SysEx connections.

pub(crate) mod sysex;
pub(crate) mod link;
pub(crate) mod params;
pub(crate) mod wire;

use crate::models::ModelFacts;
use openfader_core::{ParamUpdate, ParamValue, StripId};
use openfader_transport::read_only::Traffic;
use std::sync::Arc;
use tokio::sync::{broadcast, watch, Notify};

pub(crate) enum Editor {
    Binary(link::BinaryEditor),
    Sysex(sysex::SysexEditor),
}

impl Editor {
    pub(crate) fn spawn_binary(
        addr: String,
        facts: ModelFacts,
        updates: broadcast::Sender<ParamUpdate>,
        traffic: Arc<Traffic>,
        stop: watch::Receiver<bool>,
    ) -> Self {
        Self::Binary(link::BinaryEditor::spawn(addr, facts, updates, traffic, stop))
    }

    pub(crate) fn spawn_sysex(
        addr: String,
        facts: ModelFacts,
        updates: broadcast::Sender<ParamUpdate>,
        traffic: Arc<Traffic>,
        stop: watch::Receiver<bool>,
        refresh: Arc<Notify>,
    ) -> Self {
        Self::Sysex(sysex::SysexEditor::spawn(
            addr, facts, updates, traffic, stop, refresh,
        ))
    }

    pub(crate) fn revision(&self) -> u64 {
        match self {
            Self::Binary(editor) => editor.revision(),
            Self::Sysex(editor) => editor.revision(),
        }
    }

    pub(crate) fn capabilities(&self) -> &'static [&'static str] {
        match self {
            Self::Binary(editor) => editor.capabilities(),
            Self::Sysex(editor) => editor.capabilities(),
        }
    }

    pub(crate) fn applicable(&self, param: &str) -> Vec<u16> {
        match self {
            Self::Binary(editor) => editor.applicable(param),
            Self::Sysex(editor) => editor.applicable(param),
        }
    }

    pub(crate) fn read(&self, strip: StripId, param: &str) -> anyhow::Result<ParamValue> {
        match self {
            Self::Binary(editor) => editor.read(strip, param),
            Self::Sysex(editor) => editor.read(strip, param),
        }
    }

    pub(crate) fn write(
        &self,
        strip: StripId,
        param: &str,
        value: &ParamValue,
    ) -> anyhow::Result<()> {
        match self {
            Self::Binary(editor) => editor.write(strip, param, value),
            Self::Sysex(editor) => editor.write(strip, param, value),
        }
    }
}

pub(crate) fn is_param(param: &str, facts: &ModelFacts) -> bool {
    if facts.editor_connection {
        params::is_param(param)
    } else if facts.sysex_connection {
        sysex::is_param(param)
    } else {
        false
    }
}
