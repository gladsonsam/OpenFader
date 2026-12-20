//! One private stop target per writer. A stop can win the race to admission
//! over FFI or the relay, but never replaces or aborts another writer's edit.
use super::*;
use crate::protocol::FxPresetCancel as Key;
use openfader_core::fx::edit::Edit;
use std::{
    collections::HashMap,
    sync::{atomic::AtomicBool, Arc, Mutex, Weak},
};

#[derive(Default)]
pub(crate) struct FxPresetStops(Mutex<HashMap<String, Writer>>);

#[derive(Default)]
struct Writer {
    active: Option<(Key, Weak<AtomicBool>)>,
    stopped: std::collections::VecDeque<Key>,
}

impl Key {
    pub(crate) fn for_write(edit: &Edit) -> Option<Self> {
        edit.preset.as_ref().filter(|step| !step.verify_only)?;
        Some(Self {
            request_id: edit.request_id.clone(),
            driver: edit.driver.clone(),
            generation: edit.generation,
            epoch: edit.epoch,
            slot: edit.slot,
        })
    }

    pub fn cancels(&self, edit: &Edit) -> bool {
        Self::for_write(edit).as_ref() == Some(self)
    }
}

impl FxPresetStops {
    pub(crate) fn revoke(&self, writer: &str) {
        if let Some((_, flag)) = self
            .0
            .lock()
            .unwrap()
            .remove(writer)
            .and_then(|entry| entry.active)
        {
            if let Some(stop) = flag.upgrade() {
                stop.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn start(
        &self,
        writer: &str,
        edit: &Edit,
    ) -> anyhow::Result<Option<Arc<AtomicBool>>> {
        let Some(key) = Key::for_write(edit) else {
            return Ok(None);
        };
        let mut writers = self.0.lock().unwrap();
        let state = writers.entry(writer.to_owned()).or_default();
        anyhow::ensure!(
            state
                .active
                .as_ref()
                .is_none_or(|(_, flag)| flag.strong_count() == 0),
            "FX preset busy."
        );
        let stop = Arc::new(AtomicBool::new(state.stopped.contains(&key)));
        state.active = Some((key, Arc::downgrade(&stop)));
        Ok(Some(stop))
    }
}

impl Engine {
    pub(in crate::engine::commands) fn stop_fx_preset(&self, writer: &str, key: Key) {
        if key.request_id.is_empty()
            || key.request_id.len() > 128
            || key.epoch != self.connection_gen.load(Ordering::Acquire)
            || key.driver != self.active_driver()
        {
            return;
        }
        // Hold the roster read lock only through registration. Detaching
        // the writer always retires its state, even with concurrent FFI calls.
        let roster = self.clients.read().unwrap();
        if !roster.contains_key(writer) {
            return;
        }
        let mut writers = self.fx_preset_stops.0.lock().unwrap();
        let state = writers.entry(writer.to_owned()).or_default();
        if let Some((active, flag)) = &state.active {
            if active == &key {
                if let Some(stop) = flag.upgrade() {
                    stop.store(true, Ordering::Release);
                }
            }
        }
        // Stop can precede admission, or an identical frame may already
        // be queued behind the active request. Keep both cases stopped
        // across the relay's bounded backlog. An in-flight stop stays latched.
        if !state.stopped.contains(&key) {
            if state.stopped.len() == 32 {
                state.stopped.pop_front();
            }
            state.stopped.push_back(key);
        }
    }
}
