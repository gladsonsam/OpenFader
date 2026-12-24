//! The names of the stored scenes, read once after connecting and kept up to date.
//!
//! The whole library with its cues and presets is read on request, which takes much
//! longer. The scene list does not wait for that.

use super::*;
use openfader_core::{NativeSnapshotSlot, NativeSnapshots};
use std::collections::BTreeMap;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const SCENE_ROOT: &str = "/-show/showfile/scene/";
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LAST_WAIT: Duration = Duration::from_secs(60);

/// What is known of the scene list on one connection.
#[derive(Debug, Default)]
pub(crate) struct SceneNames {
    owner: Weak<OscSession>,
    /// The name of each slot that was read. `None` is an empty slot.
    slots: BTreeMap<u8, Option<String>>,
    error: Option<String>,
    /// Takes the slots to read again.
    changed: Option<UnboundedSender<u8>>,
}

impl SceneNames {
    pub(crate) fn begin(&mut self, session: &Arc<OscSession>, changed: UnboundedSender<u8>) {
        *self = Self {
            owner: Arc::downgrade(session),
            changed: Some(changed),
            ..Self::default()
        };
    }

    pub(super) fn read_again(&self, slots: impl IntoIterator<Item = u8>) {
        if let Some(changed) = &self.changed {
            for slot in slots {
                let _ = changed.send(slot);
            }
        }
    }

    /// Take over the scenes of a library that was read completely.
    pub(super) fn take(&mut self, session: &Arc<OscSession>, scenes: &[NativeSceneSlot]) {
        if !self.belongs_to(session) {
            return;
        }
        self.slots = (0..SCENE_SLOTS as u8).map(|slot| (slot, None)).collect();
        for scene in scenes {
            if scene.hasdata || !scene.name.is_empty() {
                self.slots.insert(scene.slot, Some(scene.name.clone()));
            }
        }
        self.error = None;
    }

    fn belongs_to(&self, session: &Arc<OscSession>) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| Arc::ptr_eq(&owner, session))
    }

    pub(super) fn name_of(&self, slot: u32) -> Option<String> {
        self.slots.get(&u8::try_from(slot).ok()?)?.clone()
    }

    /// The scenes read so far, from the first one on.
    pub(super) fn view(&self, session: &Arc<OscSession>) -> NativeSnapshots {
        if !self.belongs_to(session) {
            return NativeSnapshots {
                connected: true,
                ..NativeSnapshots::default()
            };
        }
        let slots: Vec<_> = self
            .slots
            .iter()
            .filter_map(|(slot, name)| {
                Some(NativeSnapshotSlot {
                    slot: u32::from(*slot),
                    name: name.clone()?,
                })
            })
            .collect();
        let complete = self.slots.len() == SCENE_SLOTS;
        NativeSnapshots {
            complete,
            error: self.error.clone(),
            received: complete || !slots.is_empty(),
            connected: true,
            current: None,
            slots,
        }
    }
}

/// The scene slot a message of the mixer is about.
pub(crate) fn scene_slot_of(address: &str) -> Option<u8> {
    let slot = address.strip_prefix(SCENE_ROOT)?.split('/').next()?;
    slot.parse().ok().filter(|slot| usize::from(*slot) < SCENE_SLOTS)
}

/// Read every slot, one after another, so that the values of the mixer page hardly
/// wait for it. Then read those that the mixer reports as changed. What did not
/// answer is asked again later.
pub(crate) async fn follow_scene_names(
    session: Arc<OscSession>,
    names: Arc<Mutex<SceneNames>>,
    mut changed: UnboundedReceiver<u8>,
) {
    let mut left: Vec<u8> = (0..SCENE_SLOTS as u8).collect();
    let mut wait = FIRST_WAIT;
    loop {
        let mut unread = Vec::new();
        let mut slots = left.drain(..);
        for slot in slots.by_ref() {
            let base = format!("{SCENE_ROOT}{slot:03}");
            let (data_path, name_path) = (format!("{base}/hasdata"), format!("{base}/name"));
            let (has_data, name) = tokio::join!(
                read_int(&session, &data_path),
                read_string(&session, &name_path),
            );
            let mut names = names.lock().unwrap();
            if !names.belongs_to(&session) {
                return;
            }
            match has_data.and_then(|has_data| Ok((has_data != 0, name?))) {
                Ok((has_data, name)) => {
                    let used = has_data || !name.is_empty();
                    names.slots.insert(slot, used.then_some(name));
                }
                Err(_) => {
                    unread.push(slot);
                    // A mixer that does not answer now is not asked for the rest.
                    break;
                }
            }
        }
        unread.extend(slots);
        left = unread;
        names.lock().unwrap().error =
            (!left.is_empty()).then(|| "The mixer did not send its whole scene list.".to_string());
        let report = tokio::select! {
            report = changed.recv() => report,
            _ = tokio::time::sleep(wait), if !left.is_empty() => {
                wait = (wait * 2).min(LAST_WAIT);
                continue;
            }
        };
        let Some(slot) = report else { return };
        left.push(slot);
        while let Ok(slot) = changed.try_recv() {
            left.push(slot);
        }
        left.sort_unstable();
        left.dedup();
        wait = FIRST_WAIT;
    }
}
