//! Trusted host grants, scoped to the active mixer's reported strip keys.
//! No role setter is exposed through the mixer command protocol.

use super::*;
use openfader_core::{strip_index_for_key, strip_key_for_index, StripKind};
use serde::Serialize;

#[derive(Clone)]
pub struct HostGrant {
    full: bool,
    main_faders: bool,
    selection: Vec<String>,
    scope: Option<GrantScope>,
}

/// The mixer whose strips the host chose.
#[derive(Clone)]
struct GrantScope {
    driver: String,
    /// `None` after a restart, when only the mixer can tell.
    epoch: Option<u64>,
    /// See [`LockScope::fingerprint`]. `None` when the driver cannot tell
    /// which mixer it is.
    mixer: Option<String>,
}

/// Why a personal grant gives no access now.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantHold {
    /// Access returns once the same mixer is confirmed.
    Waiting,
    /// Another mixer is connected.
    Changed,
    /// The driver cannot tell whether this is the same mixer.
    Ended,
}

impl HostGrant {
    pub fn full() -> Self {
        Self {
            full: true,
            main_faders: true,
            selection: Vec::new(),
            scope: None,
        }
    }

    pub fn read_only() -> Self {
        Self {
            full: false,
            main_faders: false,
            selection: Vec::new(),
            scope: None,
        }
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    /// The driver and the strips the host chose from, or `None` for a grant
    /// that shows the whole mixer.
    pub(super) fn choice(&self) -> Option<(&str, &[String])> {
        let scope = self.scope.as_ref().filter(|_| !self.full)?;
        Some((&scope.driver, &self.selection))
    }

    /// Whether this grant may move the main mix faders of its strips.
    pub fn main_faders(&self) -> bool {
        self.main_faders
    }

    /// For a file of the host. The mixer session is left out, as it ends with
    /// the process.
    pub fn saved(&self) -> serde_json::Value {
        serde_json::json!({"full":self.full, "main_faders":self.main_faders,
            "strips":self.selection,
            "driver":self.scope.as_ref().map(|s| &s.driver),
            "mixer":self.scope.as_ref().and_then(|s| s.mixer.as_ref())})
    }

    /// `None` when it is not exactly what [`Self::saved`] wrote.
    pub fn from_saved(value: &serde_json::Value) -> Option<Self> {
        let full = value["full"].as_bool()?;
        let main_faders = value["main_faders"].as_bool()?;
        let selection = value["strips"]
            .as_array()?
            .iter()
            .map(|s| s.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        if full {
            return selection.is_empty().then(Self::full);
        }
        if selection.is_empty() {
            return Some(Self::read_only());
        }
        Some(Self {
            full,
            main_faders,
            selection,
            scope: Some(GrantScope {
                driver: value["driver"].as_str()?.to_owned(),
                epoch: None,
                mixer: value["mixer"].as_str().map(str::to_owned),
            }),
        })
    }

    pub fn hold(&self, engine: &Engine) -> Option<GrantHold> {
        let scope = self.scope.as_ref()?;
        if scope.epoch == Some(engine.connection_generation()) && scope.driver == engine.active_driver() {
            return None;
        }
        let Some(mixer) = &scope.mixer else {
            return Some(GrantHold::Ended);
        };
        if scope.driver != engine.active_driver()
            || engine
                .lock_scope
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(|now| now.fingerprint() != *mixer)
        {
            return Some(GrantHold::Changed);
        }
        (!engine.mixer_confirmed() || !engine.lock_scope_known.load(Ordering::Acquire))
            .then_some(GrantHold::Waiting)
    }

    /// Whether only a new decision of the host gives access again. That is not
    /// known before the present mixer has said which one it is.
    pub fn needs_decision(&self, engine: &Engine) -> bool {
        engine.mixer_confirmed()
            && engine.lock_scope_known.load(Ordering::Acquire)
            && matches!(
                self.hold(engine),
                Some(GrantHold::Changed | GrantHold::Ended)
            )
    }
}

#[derive(Serialize)]
pub struct ControlTarget {
    pub key: String,
    pub label: String,
    pub kind: &'static str,
    /// `None` for a mix or an effect that has no strip on this mixer.
    #[serde(skip)]
    index: Option<u16>,
}

#[derive(Serialize)]
pub struct ControlCatalogue {
    pub driver: String,
    pub epoch: u64,
    pub targets: Vec<ControlTarget>,
    #[serde(skip)]
    mixer: Option<LockScope>,
}

impl Engine {
    /// A bus target only permits feeding the bus. The ordinary master
    /// checks remain in force regardless of a musician's selection.
    pub fn control_catalogue(&self) -> ControlCatalogue {
        let _sync = self.sync_state.lock().unwrap();
        self.current_catalogue()
    }

    /// The session barrier is held by the caller.
    fn current_catalogue(&self) -> ControlCatalogue {
        let epoch = self.connection_generation();
        let driver = self.active_driver();
        let topology = self.driver_topology(&driver);
        let connected = self.drv(&driver).connected_inputs();
        let mut targets = Vec::new();
        if !self.reads_suspended.load(Ordering::Acquire) {
            for i in 0..self.driver_strips(&driver) {
                let Some(family) = topology.iter().find(|f| f.contains(i)) else {
                    continue;
                };
                if !matches!(
                    family.kind,
                    StripKind::In | StripKind::Ret | StripKind::Bus | StripKind::FxSnd
                ) {
                    continue;
                }
                // Channels this model answers but has no connector for.
                if family.kind == StripKind::In
                    && connected.is_some_and(|inputs| i - family.first >= inputs)
                {
                    continue;
                }
                let Some(key) = strip_key_for_index(&topology, i) else {
                    continue;
                };
                let Ok(index) = u16::try_from(i) else {
                    continue;
                };
                if strip_index_for_key(&topology, &key) != Some(i) {
                    continue;
                }
                targets.push(ControlTarget {
                    key,
                    label: if family.count == 1 {
                        family.label.to_owned()
                    } else {
                        format!("{} {}", family.name_prefix, i - family.first + 1)
                    },
                    kind: family.kind.as_str(),
                    index: Some(index),
                });
            }
            targets.extend(self.bare_destinations(&driver, &topology));
        }
        let mixer = self
            .lock_scope
            .lock()
            .unwrap()
            .clone()
            .filter(|scope| {
                self.lock_scope_known.load(Ordering::Acquire)
                    && scope.driver == driver
                    && scope
                        .identity
                        .as_ref()
                        .is_some_and(|id| !id.model.is_empty() && !id.firmware.is_empty())
            });
        ControlCatalogue {
            mixer,
            driver,
            epoch,
            targets,
        }
    }

    /// Mixes and effects that the provider describes only as a destination of
    /// sends. Where it has strips for a kind, those are all there are.
    fn bare_destinations(
        &self,
        driver: &str,
        topology: &[openfader_core::StripFamily],
    ) -> Vec<ControlTarget> {
        let drv = self.drv(driver);
        let slots: std::collections::BTreeSet<u16> = drv
            .capabilities()
            .iter()
            .filter_map(|id| openfader_core::access::send_field(id))
            .filter(|(family, _, leaf)| *family == "send" && *leaf == "level")
            .map(|(_, slot, _)| slot)
            .collect();
        let mut targets: Vec<ControlTarget> = Vec::new();
        for slot in slots {
            let Some(destination) = drv.send_destination(slot) else {
                continue;
            };
            let Some((family, number)) = destination.key.split_once('/') else {
                continue;
            };
            let kind = match family {
                // Its level is set by number.
                "bus"
                    if number
                        .parse()
                        .is_ok_and(|n: u8| (1..=drv.bus_count()).contains(&n)) =>
                {
                    StripKind::Bus
                }
                "fx" => StripKind::FxSnd,
                _ => continue,
            };
            if topology.iter().any(|family| family.kind == kind)
                || targets.iter().any(|target| target.key == destination.key)
            {
                continue;
            }
            targets.push(ControlTarget {
                key: destination.key,
                label: destination.label,
                kind: kind.as_str(),
                index: None,
            });
        }
        targets
    }

    /// `main_faders` also lets the client move the selected strips' faders in
    /// the main mix, up to the role's limit.
    pub fn personal_grant(
        &self,
        driver: &str,
        epoch: u64,
        keys: Vec<String>,
        main_faders: bool,
    ) -> anyhow::Result<HostGrant> {
        let catalogue = self.control_catalogue();
        anyhow::ensure!(
            driver == catalogue.driver && epoch == catalogue.epoch,
            "Mixer changed. Reopen client access."
        );
        anyhow::ensure!(
            !keys.is_empty() && keys.len() <= catalogue.targets.len(),
            "Select input strips for this mixer."
        );
        anyhow::ensure!(
            keys.iter().collect::<HashSet<_>>().len() == keys.len(),
            "Duplicate strip selection."
        );
        let mut source = false;
        for key in &keys {
            let target = catalogue
                .targets
                .iter()
                .find(|t| &t.key == key)
                .ok_or_else(|| anyhow::anyhow!("Strip unavailable. Reopen client access."))?;
            source |= matches!(target.kind, "in" | "ret");
        }
        anyhow::ensure!(source, "Select an input or return.");
        Ok(HostGrant {
            full: false,
            main_faders,
            selection: keys,
            scope: Some(GrantScope {
                driver: driver.to_owned(),
                epoch: Some(epoch),
                mixer: catalogue.mixer.map(|scope| scope.fingerprint()),
            }),
        })
    }

    /// Called under the host's authenticated-client lock, before the
    /// inbound task starts. The grant stays with the client, so that access
    /// can return with its mixer.
    pub fn set_host_grant(&self, id: &str, grant: &HostGrant) -> bool {
        let mut sync = self.sync_state.lock().unwrap();
        let policy = self.grant_policy(grant);
        let before = match self.clients.write().unwrap().get_mut(id) {
            // A new client has not been sent anything yet.
            Some(client) => client
                .grant
                .replace(grant.clone())
                .map(|_| client.sight()),
            None => None,
        };
        let more = self.apply_sight(id, Some(grant));
        let known =
            self.replace_client_policy(id, policy.unwrap_or_else(|| Policy::musician([])));
        if more {
            self.show_again(id);
        }
        let now = self.clients.read().unwrap().get(id).map(|c| c.sight());
        if more || before.is_some() && before != now {
            // It drops what it may no longer see, and gets what it now may.
            for event in [
                self.caps_message(),
                self.shows_message(),
                self.scenes_message(),
                self.native_snapshots_message(),
            ] {
                self.unicast(id, event);
            }
            self.publish_destination_controls(
                &mut sync,
                self.active_drv().destination_controls(),
                Some((id, &self.clients.read().unwrap())),
            );
        }
        known
    }

    /// What a grant allows now. Strip numbers always come from the keys and
    /// the current layout. `None` while the mixer is not the confirmed one.
    fn grant_policy(&self, grant: &HostGrant) -> Option<Policy> {
        if grant.full {
            return Some(Policy::admin());
        }
        if grant.selection.is_empty() {
            return Some(Policy::musician([]));
        }
        if !self.mixer_confirmed() || grant.hold(self).is_some() {
            return None;
        }
        let targets = self.current_catalogue().targets;
        let strips = grant
            .selection
            .iter()
            .map(|key| targets.iter().find(|t| t.key == *key))
            .collect::<Option<Vec<_>>>()?;
        let own = |target: &ControlTarget| target.kind == StripKind::Bus.as_str();
        let bare = strips.iter().filter(|t| t.index.is_none());
        Some(
            Policy::musician(strips.iter().filter_map(|t| t.index))
                .with_main_faders(grant.main_faders)
                .with_own_mixes(strips.iter().filter(|t| own(t)).filter_map(|t| t.index))
                .with_destinations(bare.map(|t| (t.key.clone(), own(t)))),
        )
    }

    /// Whether the link is up with the mixer that this session was opened
    /// with. A local editor has no mixer to confirm.
    fn mixer_confirmed(&self) -> bool {
        !self.reads_suspended.load(Ordering::Acquire)
            && (!self.active_drv().is_hardware()
                || self.confirmed_session.load(Ordering::Acquire) == self.connection_generation()
                    && self.link.read().unwrap().state == "connected")
    }

    /// The mixer of this session was just identified as the same one.
    pub(super) fn confirm_session(&self, generation: u64) {
        let _sync = self.sync_state.lock().unwrap();
        if generation == self.connection_generation() {
            self.confirmed_session.store(generation, Ordering::Release);
            self.restore_personal_grants();
        }
    }

    /// Give musicians their access back once their mixer is confirmed. The
    /// session barrier is held here.
    pub(super) fn restore_personal_grants(&self) {
        if !self.mixer_confirmed() {
            return;
        }
        let held: Vec<_> = self
            .clients
            .read()
            .unwrap()
            .iter()
            .filter(|(_, client)| {
                client
                    .policy
                    .allowed_strips
                    .as_ref()
                    .is_some_and(|strips| strips.is_empty())
            })
            .filter_map(|(id, client)| {
                let grant = client.grant.as_ref().filter(|g| !g.selection.is_empty())?;
                Some((id.clone(), grant.clone()))
            })
            .collect();
        for (id, grant) in held {
            if let Some(policy) = self.grant_policy(&grant) {
                let more = self.apply_sight(&id, Some(&grant));
                self.replace_client_policy(&id, policy);
                if more {
                    self.show_again(&id);
                }
            }
        }
    }

    /// The role's fader limit, on the active mixer's scale.
    pub(super) fn with_level_limit(&self, policy: Policy) -> Policy {
        let driver = self.active_drv();
        policy.with_level_limit(|db| driver.send_level_position(db))
    }

    /// Switch the active driver and move every client's fader limit to it.
    pub(super) fn activate_driver(&self, name: &str) {
        *self.active.write().unwrap() = name.to_owned();
        for (id, client) in self.clients.write().unwrap().iter_mut() {
            let policy = self.with_level_limit(client.policy.clone());
            let limited = policy.max_fader != client.policy.max_fader;
            client.policy = policy;
            if self.refresh_sight(client) | limited {
                self.queue_client_policy(id, client);
            }
        }
    }

    /// The connection barrier is held here. Nobody keeps strip numbers
    /// across sessions; see [`Self::restore_personal_grants`].
    pub(super) fn expire_personal_grants(&self) {
        let ids: Vec<_> = self
            .clients
            .read()
            .unwrap()
            .iter()
            .filter(|(_, client)| {
                client.policy.role == Role::Musician
                    && client
                        .policy
                        .allowed_strips
                        .as_ref()
                        .is_some_and(|s| !s.is_empty())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.replace_client_policy(&id, Policy::musician([]));
        }
    }
}
