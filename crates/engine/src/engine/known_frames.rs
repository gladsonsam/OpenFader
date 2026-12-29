//! What the connected devices were told about this session's masters,
//! memberships, routing and identity. A device that joins later gets the same
//! view at once instead of waiting until the mixer has answered it all again.
use super::*;

/// Section, then strip or group, then the part of it: the order of a snapshot.
type Place = (u8, u16, u16);

#[derive(Default)]
pub(super) struct KnownFrames {
    info: Option<Event>,
    frames: BTreeMap<Place, (Instant, Event)>,
    /// The end of the load, once everything was read.
    loaded: Option<Event>,
}

const ROUTING: Place = (6, 0, 0);

fn place(event: &Event) -> Option<Place> {
    Some(match event {
        Event::Bus { bus, .. } => (0, u16::from(*bus), 0),
        Event::Subgroup { group, .. } => (1, u16::from(*group), 0),
        Event::MuteGroupName { group, .. } => (2, u16::from(*group), 0),
        Event::MuteGroup { group, .. } => (2, u16::from(*group), 1),
        Event::Main { .. } => (3, 0, 0),
        Event::SubgroupAssign { ch, group, .. } => (4, *ch, u16::from(*group)),
        Event::MuteGroupAssign { ch, group, .. } => (4, *ch, 256 + u16::from(*group)),
        Event::Solo { ch, .. } => (5, *ch, 0),
        Event::Routing { .. } => ROUTING,
        _ => return None,
    })
}

impl KnownFrames {
    fn remember(&mut self, event: &Event) {
        let now = Instant::now();
        match event {
            // Clients forget their controls here too.
            Event::SyncEpoch { .. } => *self = Self::default(),
            Event::NativeControlsInvalidated { .. } => {
                let loaded = self.loaded.take();
                *self = Self {
                    loaded,
                    ..Self::default()
                };
            }
            Event::LoadProgress { stage, .. } => {
                self.loaded = (stage == "done").then(|| event.clone());
            }
            Event::Info { .. } => self.info = Some(event.clone()),
            Event::Master {
                target,
                fader,
                muted,
            } => self.remember_part(target, *fader, *muted, now),
            Event::Main { fader, muted } if self.frames.contains_key(&(3, 0, 0)) => {
                self.remember_part("main", *fader, *muted, now);
            }
            _ => {
                if let Some(place) = place(event) {
                    self.frames.insert(place, (now, event.clone()));
                }
            }
        }
    }

    /// One half of a master. Without the other half there is no full frame yet.
    fn remember_part(&mut self, target: &str, level: Option<f32>, mute: Option<bool>, now: Instant) {
        let place = if target == "main" {
            (3, 0, 0)
        } else {
            let Some((family, index)) = target.split_once('/') else {
                return;
            };
            let section = match family {
                "bus" => 0,
                "subgroup" => 1,
                _ => return,
            };
            let Some(index) = index.parse::<u16>().ok().and_then(|i| i.checked_sub(1)) else {
                return;
            };
            (section, index, 0)
        };
        let Some((at, event)) = self.frames.get_mut(&place) else {
            return;
        };
        match event {
            Event::Main { fader, muted } => {
                *fader = level.or(*fader);
                *muted = mute.or(*muted);
            }
            Event::Bus { fader, muted, .. } | Event::Subgroup { fader, muted, .. } => {
                *fader = level.unwrap_or(*fader);
                *muted = mute.unwrap_or(*muted);
            }
            _ => return,
        }
        *at = now;
    }

    /// Whether a value read since `started` is news to the devices.
    fn is_news(&self, event: &Event, started: Instant) -> bool {
        let known = match event {
            Event::Info { .. } => self.info.as_ref(),
            _ => match place(event).and_then(|place| self.frames.get(&place)) {
                // Told while the read was on its way, so that one is newer.
                Some((at, _)) if *at >= started => return false,
                known => known.map(|(_, event)| event),
            },
        };
        let text = |event: &Event| serde_json::to_string(event).ok();
        known.is_none_or(|known| text(known) != text(event))
    }
}

impl Engine {
    /// Called for every broadcast, while the client table is locked: a device
    /// that joins finds a change here or gets it as an update, never neither.
    pub(super) fn remember_frame(&self, event: &Event) {
        self.known_frames.lock().unwrap().remember(event);
    }

    /// The controls are read again. Nothing told before that counts.
    pub(super) fn forget_frames(&self) {
        *self.known_frames.lock().unwrap() = KnownFrames::default();
    }

    /// Identity, routing and masters for a joining device. What was not read
    /// yet is absent and follows as an update.
    pub(super) fn known_desk(&self) -> (Option<Event>, Option<Event>, Vec<Event>) {
        let known = self.known_frames.lock().unwrap();
        (
            known.info.clone(),
            known.frames.get(&ROUTING).map(|(_, event)| event.clone()),
            known
                .frames
                .range(..ROUTING)
                .map(|(_, (_, event))| event.clone())
                .collect(),
        )
    }

    /// Master mute frames already observed, for a fast command attachment.
    pub(super) fn known_command_masters(&self) -> Vec<Event> {
        let known = self.known_frames.lock().unwrap();
        known
            .frames
            .range(..ROUTING)
            .map(|(_, (_, event))| event)
            .filter(|event| matches!(event, Event::MuteGroup { .. } | Event::Main { .. }))
            .cloned()
            .collect()
    }

    /// Tells a joining device that nothing is still to come.
    pub(super) fn known_load(&self) -> Option<Event> {
        self.known_frames.lock().unwrap().loaded.clone()
    }

    /// Read the same parts from the mixer after a device joined, and tell
    /// everyone only what differs. One run serves all who join meanwhile.
    pub(super) fn check_known_desk(self: &Arc<Self>, generation: u64) {
        if self.checking_desk.swap(true, Ordering::AcqRel) {
            return;
        }
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let changed = engine.connection_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let recovery = engine.control_recoveries.load(Ordering::Acquire);
            let started = Instant::now();
            let tell = |events: Vec<Event>| {
                let sync = engine.sync_state.lock().unwrap();
                if engine.connection_gen.load(Ordering::Acquire) != generation
                    || engine.control_recoveries.load(Ordering::Acquire) != recovery
                    || engine.reads_suspended.load(Ordering::Acquire)
                {
                    return;
                }
                for event in events {
                    let Some(event) = engine.reconcile_event(event, &sync, started) else {
                        continue;
                    };
                    let news = engine.known_frames.lock().unwrap().is_news(&event, started);
                    if news {
                        engine.broadcast(event);
                    }
                }
            };
            let read = async {
                tokio::join!(
                    async { tell(engine.info_message().await.ok().into_iter().collect()) },
                    async { tell(vec![engine.routing_message().await]) },
                    async { tell(engine.masters_snapshot().await) },
                )
            };
            tokio::select! {
                _ = &mut changed => {},
                _ = read => {},
            }
            engine.checking_desk.store(false, Ordering::Release);
        });
    }
}
