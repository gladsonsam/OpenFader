//! Trusted host grants, scoped to the active mixer's reported strip keys.
//! No role setter is exposed through the mixer command protocol.

use super::*;
use openfader_core::{strip_index_for_key, strip_key_for_index, StripKind};
use serde::Serialize;

#[derive(Clone)]
pub struct HostGrant {
    policy: Policy,
    selection: Vec<String>,
    scope: Option<(String, u64)>,
}

impl HostGrant {
    pub fn full() -> Self {
        Self {
            policy: Policy::admin(),
            selection: Vec::new(),
            scope: None,
        }
    }

    pub fn read_only() -> Self {
        Self {
            policy: Policy::musician([]),
            selection: Vec::new(),
            scope: None,
        }
    }

    pub fn is_full(&self) -> bool {
        self.policy.role == Role::Admin
    }

    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    /// Whether this grant may move the main mix faders of its strips.
    pub fn main_faders(&self) -> bool {
        self.policy.allow_main_faders
    }

    pub fn stale(&self, engine: &Engine) -> bool {
        self.scope.as_ref().is_some_and(|(driver, epoch)| {
            *epoch != engine.connection_generation() || *driver != engine.active_driver()
        })
    }
}

#[derive(Serialize)]
pub struct ControlTarget {
    pub key: String,
    pub label: String,
    pub kind: &'static str,
    #[serde(skip)]
    index: u16,
}

#[derive(Serialize)]
pub struct ControlCatalogue {
    pub driver: String,
    pub epoch: u64,
    pub targets: Vec<ControlTarget>,
}

impl Engine {
    /// A bus target only permits feeding the bus. The ordinary master
    /// checks remain in force regardless of a musician's selection.
    pub fn control_catalogue(&self) -> ControlCatalogue {
        let _sync = self.sync_state.lock().unwrap();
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
                    index,
                });
            }
        }
        ControlCatalogue {
            driver,
            epoch,
            targets,
        }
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
        let mut indices = HashSet::new();
        let mut source = false;
        for key in &keys {
            let target = catalogue
                .targets
                .iter()
                .find(|t| &t.key == key)
                .ok_or_else(|| anyhow::anyhow!("Strip unavailable. Reopen client access."))?;
            anyhow::ensure!(indices.insert(target.index), "Duplicate strip selection.");
            source |= matches!(target.kind, "in" | "ret");
        }
        anyhow::ensure!(source, "Select an input or return.");
        Ok(HostGrant {
            policy: Policy::musician(indices).with_main_faders(main_faders),
            selection: keys,
            scope: Some((driver.to_owned(), epoch)),
        })
    }

    /// Called under the host's authenticated-client lock, before the
    /// inbound task starts. A stale or changed desk never reuses integer IDs.
    pub fn set_host_grant(&self, id: &str, grant: &HostGrant) -> bool {
        let _sync = self.sync_state.lock().unwrap();
        let policy = if grant.stale(self) {
            Policy::musician([])
        } else {
            grant.policy.clone()
        };
        self.set_client_policy(id, policy)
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
            if policy.max_fader != client.policy.max_fader {
                client.policy = policy;
                self.queue_client_policy(id, client);
            }
        }
    }

    /// The connection barrier is held here. A fresh mixer session must
    /// have its own reviewed set of strip keys.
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
            self.set_client_policy(&id, Policy::musician([]));
        }
    }
}
