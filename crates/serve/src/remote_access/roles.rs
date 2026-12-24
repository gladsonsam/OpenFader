//! Owner-only grants follow authenticated identities across WebSockets.
//! Kept devices and recent sign-ins have theirs after a restart. The default for a newly
//! authenticated identity lives on disk.

use super::{Client, Keeper, RecorderPermit, RemoteAccess, State};
use openfader_engine::{engine::HostGrant, Engine};
use serde_json::{json, Value};
use std::{io::ErrorKind, path::PathBuf};

impl State {
    pub(super) fn initial_grant(&self) -> HostGrant {
        if self.read_only_default {
            HostGrant::read_only()
        } else {
            HostGrant::full()
        }
    }
}

/// On the first start new clients begin without rights. An installation that
/// was used before keeps what it had, also if it never chose.
pub(crate) fn start_read_only(root: &std::path::Path) -> anyhow::Result<()> {
    let used = [
        "remote-identity.json",
        "remote-password.json",
        "remote-devices.json",
        "web-host.json",
    ]
    .iter()
    .any(|name| {
        !matches!(std::fs::symlink_metadata(root.join(name)),
            Err(error) if error.kind() == ErrorKind::NotFound)
    });
    if used {
        return Ok(());
    }
    std::fs::create_dir_all(root)?;
    match std::fs::File::create_new(root.join(NEW_CLIENTS)) {
        Ok(file) => Ok(file.sync_all()?),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// While this file is there, new clients begin without rights.
pub(crate) const NEW_CLIENTS: &str = "new-clients-read-only";

impl RemoteAccess {
    pub(crate) fn with_access_marker(mut self, path: PathBuf) -> anyhow::Result<Self> {
        self.state.get_mut().unwrap().read_only_default = match std::fs::symlink_metadata(&path) {
            Ok(_) => true,
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        self.access_marker = Some(path);
        Ok(self)
    }

    // Existence alone selects read-only, so a failed or partial file write
    // cannot accidentally upgrade a new client on startup.
    pub(super) fn set_default(&self, state: &mut State, read_only: bool) -> anyhow::Result<()> {
        if state.read_only_default == read_only {
            return Ok(());
        }
        if let Some(path) = &self.access_marker {
            let parent = path
                .parent()
                .ok_or_else(|| anyhow::anyhow!("Invalid server settings path"))?;
            if read_only {
                std::fs::create_dir_all(parent)?;
                std::fs::File::create_new(path)?.sync_all()?;
            } else {
                std::fs::remove_file(path)?;
            }
            #[cfg(unix)]
            std::fs::File::open(parent)?.sync_all()?;
        }
        state.read_only_default = read_only;
        state.access_revision += 1;
        Ok(())
    }

    /// Without a password anyone can sign in again as a new client, which must
    /// not give more than the role it had.
    pub(super) fn guard_new_clients(
        &self,
        state: &mut State,
        grant: &HostGrant,
    ) -> anyhow::Result<()> {
        if grant.is_full() || state.password.is_some() {
            return Ok(());
        }
        self.set_default(state, true)
    }

    pub(crate) fn bind_actor(&self, id: &str, actor: &str, engine: &Engine) -> bool {
        // Serialize binding with revocation, replacement and issuance. The
        // socket's inbound loop is started only after this succeeds.
        let mut state = self.state.lock().unwrap();
        let Some(client) = state.clients.get_mut(id) else {
            return false;
        };
        if !engine.set_host_grant(actor, &client.grant) {
            return false;
        }
        client.actors.insert(actor.to_owned());
        self.note_seen(&mut state, id);
        true
    }

    /// Whether another device is connected and may do something.
    pub(crate) fn in_use(&self) -> bool {
        let state = self.state.lock().unwrap();
        state
            .clients
            .values()
            .any(|client| !client.actors.is_empty() && !client.waiting)
    }

    /// The connection is gone. What it leaves behind may go on until the result
    /// changes. `None` when it has lost its rights already.
    pub(crate) fn unbind_actor(
        &self,
        id: &str,
        actor: &str,
    ) -> Option<tokio::sync::watch::Receiver<()>> {
        let mut state = self.state.lock().unwrap();
        let client = state.clients.get_mut(id)?;
        if !client.actors.remove(actor) {
            return None;
        }
        let rights = client.rights.subscribe();
        self.note_seen(&mut state, id);
        Some(rights)
    }

    pub(crate) fn recorder_permit(&self, token: &str) -> Option<RecorderPermit> {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            return None;
        }
        let client = state
            .clients
            .values()
            .find(|client| client.has_token(token) && client.grant.is_full())?;
        Some(RecorderPermit {
            grant: std::sync::Arc::downgrade(&client.recorder_grant),
            host: None,
        })
    }

    /// Whether the host chose which channels this client is shown. Recordings
    /// name every channel, so it gets none of them.
    pub(crate) fn sees_part(&self, token: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.clients.values().any(|client| {
            client.has_token(token)
                && !client.grant.is_full()
                && !client.grant.selection().is_empty()
        })
    }

    /// The clients that need a decision of the owner, also those that are away.
    pub(crate) fn waiting(&self, engine: &Engine) -> Vec<Value> {
        let state = self.state.lock().unwrap();
        let mut waiting = state
            .clients
            .iter()
            .filter(|(_, client)| client.waiting || client.grant.needs_decision(engine))
            .collect::<Vec<_>>();
        waiting.sort_unstable_by_key(|(id, _)| *id);
        waiting
            .into_iter()
            .map(|(id, client)| {
                json!({"id":id, "name":client.device.as_ref().or(client.label.as_ref()),
                "connected":!client.actors.is_empty()})
            })
            .collect()
    }

    pub(crate) fn client_access(&self, engine: &Engine) -> Value {
        let state = self.state.lock().unwrap();
        let mut ids = state.clients.keys().collect::<Vec<_>>();
        ids.sort_unstable();
        let catalogue = engine.control_catalogue();
        let clients = ids
            .iter()
            .map(|&id| {
                let Client { grant, actors, device, label, waiting, seen, .. } = &state.clients[id];
                let hold = grant.hold(engine);
                let waiting = *waiting || grant.needs_decision(engine);
                let stale = hold.is_some();
                let role = if grant.is_full() {
                    "full"
                } else if grant.selection().is_empty() || stale {
                    "read_only"
                } else {
                    "musician"
                };
                json!({"id":id, "device":device, "label":label, "waiting":waiting, "role":role, "stale":stale, "hold":hold, "connections":actors.len(), "seen":seen,
                // An older app comes back as a new client when it signs in again.
                "unkept":!state.clients[id].is_stored(),
                "main_faders":!stale && grant.main_faders(),
                "strips":if stale {&[]} else {grant.selection()}})
            })
            .collect::<Vec<_>>();
        json!({"clients":ids,"access":{
            "revision":state.access_revision,
            "default":if state.read_only_default {"read_only"} else {"full"},
            "guards_new":state.password.is_none(),
            "persistent":self.access_marker.is_some(),
            "catalogue":catalogue,
            "clients":clients
        }})
    }

    /// The role asked for in [body], checked against the present mixer.
    pub(crate) fn requested_grant(engine: &Engine, body: &Value) -> anyhow::Result<HostGrant> {
        Ok(match body["role"].as_str().unwrap_or("") {
            "full" if body["confirmed"] == true => HostGrant::full(),
            "read_only" => HostGrant::read_only(),
            "musician" => {
                let driver = body["driver"].as_str().unwrap_or("");
                let epoch = body["epoch"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Missing mixer session."))?;
                let strips = body["strips"]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("Missing strip selection."))?
                    .iter()
                    .map(|s| {
                        s.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| anyhow::anyhow!("Invalid strip key."))
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                // An older app does not send this right, so it is not given.
                let main_faders = match body.get("main_faders") {
                    None => false,
                    Some(value) => value
                        .as_bool()
                        .ok_or_else(|| anyhow::anyhow!("Invalid main fader right."))?,
                };
                engine.personal_grant(driver, epoch, strips, main_faders)?
            }
            _ => anyhow::bail!("Invalid or unconfirmed client role."),
        })
    }

    pub(crate) fn update_access(&self, engine: &Engine, body: &Value) -> anyhow::Result<()> {
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(
            body["revision"].as_u64() == Some(state.access_revision),
            "Client access changed. Reopen the editor."
        );
        let role = body["role"].as_str().unwrap_or("");
        if body["scope"] == "default" {
            anyhow::ensure!(
                body["confirmed"] == true
                    && matches!(role, "full" | "read_only")
                    && body.get("client_id").is_none(),
                "Confirm access for new clients."
            );
            return self.set_default(&mut state, role == "read_only");
        }
        anyhow::ensure!(body["scope"] == "client", "Invalid client scope.");
        let id = body["client_id"].as_str().unwrap_or("");
        anyhow::ensure!(
            state.clients.contains_key(id),
            "Client no longer authorized."
        );
        let grant = Self::requested_grant(engine, body)?;
        if !grant.is_full() && !state.read_only_default && state.password.is_none() {
            anyhow::ensure!(
                body["protect_new"] == true,
                "Confirm that new devices can only view."
            );
        }
        self.guard_new_clients(&mut state, &grant)?;
        if body["protect_new"] == true && !grant.is_full() && !state.read_only_default {
            self.set_default(&mut state, true)?;
        }
        let room = self.devices_file.is_some() && self.room_for_device(&state);
        let client = state.clients.get_mut(id).expect("checked above");
        let before = std::mem::replace(&mut client.grant, grant.clone());
        let waited = std::mem::replace(&mut client.waiting, false);
        let stays = client.keeper.filter(|_| room && client.device.is_none());
        if let Some(keeper) = stays {
            let name = client.label.as_deref().unwrap_or_default();
            client.device = Some(super::devices::plain_name(name));
            client.browser = keeper == Keeper::Browser;
        }
        if client.is_stored() {
            if let Err(error) = self.save_devices(&state) {
                let client = state.clients.get_mut(id).expect("checked above");
                client.grant = before;
                client.waiting = waited;
                if stays.is_some() {
                    client.device = None;
                    client.browser = false;
                }
                return Err(error);
            }
        }
        let client = state
            .clients
            .get_mut(id)
            .expect("authenticated under this lock");
        if !grant.is_full() {
            client.recorder_grant = std::sync::Arc::new(());
            client.rights = tokio::sync::watch::channel(()).0;
        }
        client
            .actors
            .retain(|actor| engine.set_host_grant(actor, &grant));
        state.access_revision += 1;
        Ok(())
    }
}
