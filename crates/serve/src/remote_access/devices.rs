//! Devices that joined with a one-time secret, and those that signed in and got
//! their rights from the owner. Each keeps its own token and role until the
//! owner removes it. Only a hash of the token is on disk.

use super::{hex, random_hex, Client, Keeper, RemoteAccess, State};
use openfader_engine::engine::HostGrant;
use serde_json::{json, Value};
use std::{io::ErrorKind, path::Path, path::PathBuf, sync::atomic::Ordering};

const MOST: usize = 64;

pub(super) fn now() -> Option<u64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.ok().map(|time| time.as_secs())
}

/// Whether a sign-in from then still counts.
pub(super) fn lately(seen: Option<u64>) -> bool {
    const DAY: u64 = 24 * 60 * 60;
    match (seen, now()) {
        (Some(seen), Some(now)) => now.abs_diff(seen) < DAY,
        _ => false,
    }
}

/// What a device calls itself, short and without control characters.
pub(super) fn plain_name(name: &str) -> String {
    let text: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(40)
        .collect();
    let text = text.trim();
    if text.is_empty() { "Device" } else { text }.to_owned()
}

/// Atomically replaces a file that only its owner may read.
pub(super) fn write_private(path: &Path, document: &Value) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid settings path"))?;
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".remote-settings-{}", random_hex(12)?));
    let result = (|| -> anyhow::Result<()> {
        use std::io::Write;
        let mut file = super::create_private(&temporary)?;
        file.write_all(&serde_json::to_vec(document)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn read(row: &Value) -> Option<(String, Client)> {
    let hash = row["token_sha256"].as_str()?;
    if hash.len() != 64 || !hash.is_ascii() {
        return None;
    }
    let mut token_hash = [0; 32];
    for (i, byte) in token_hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).ok()?;
    }
    // A role that cannot be read gives no rights until the owner decides.
    let grant = HostGrant::from_saved(&row["grant"]);
    let waiting = grant.is_none() || row["waiting"] == true;
    let grant = grant.unwrap_or_else(HostGrant::read_only);
    let keeper = match row["keeper"].as_str() {
        None => None,
        Some("app") => Some(Keeper::App),
        Some("browser") => Some(Keeper::Browser),
        Some(_) => return None,
    };
    let mut client = Client::new(token_hash, grant, None);
    if keeper.is_none() {
        client.device = Some(plain_name(row["name"].as_str()?));
        client.browser = row["browser"] == true;
    } else {
        client.label = row["name"].as_str().map(plain_name);
        client.keeper = keeper;
    }
    client.waiting = waiting;
    client.seen = row["seen"].as_u64();
    Some((
        row["id"].as_str().filter(|id| !id.is_empty())?.to_owned(),
        client,
    ))
}

impl RemoteAccess {
    pub(crate) fn with_devices_file(mut self, path: PathBuf) -> anyhow::Result<Self> {
        match std::fs::read(&path) {
            Ok(bytes) => {
                // A damaged file lets nobody in. They can join again.
                let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                self.state.get_mut().unwrap().clients = ["devices", "sign_ins"]
                    .iter()
                    .filter_map(|list| value[*list].as_array())
                    .flatten()
                    .filter_map(read)
                    .map(|(id, mut client)| {
                        // After a power cut some computers do not know the time
                        // at first. A day begins now for what seems to come later.
                        if client.seen > now() {
                            client.seen = now();
                        }
                        (id, client)
                    })
                    .filter(|(_, client)| !client.has_ended())
                    .collect();
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        self.devices_file = Some(path);
        Ok(self)
    }

    pub(super) fn save_devices(&self, state: &State) -> anyhow::Result<()> {
        let Some(path) = &self.devices_file else {
            return Ok(());
        };
        let (mut devices, mut sign_ins) = (Vec::new(), Vec::new());
        for (id, client) in &state.clients {
            let mut row = json!({"id":id, "name":client.device.as_ref().or(client.label.as_ref()),
                "token_sha256":hex(&client.token_hash), "grant":client.grant.saved(),
                "waiting":client.waiting, "seen":client.seen});
            match (&client.device, client.keeper) {
                (Some(_), _) => {
                    row["browser"] = json!(client.browser);
                    devices.push(row);
                }
                (None, Some(keeper)) => {
                    row["keeper"] = json!(match keeper {
                        Keeper::App => "app",
                        Keeper::Browser => "browser",
                    });
                    sign_ins.push(row);
                }
                (None, None) => {}
            }
        }
        let saved = write_private(path, &json!({"devices":devices, "sign_ins":sign_ins}));
        self.unsaved.store(saved.is_err(), Ordering::Release);
        saved
    }

    /// Writes what could not be written before, and that the clients that stay
    /// connected are still here. Otherwise a power cut after a day would sign
    /// them out.
    pub(crate) fn save_again(&self) {
        const HOUR: u64 = 60 * 60;
        let mut state = self.state.lock().unwrap();
        let now = now();
        let mut due = self.unsaved.load(Ordering::Acquire);
        let here = state.clients.values_mut().filter(|client| !client.actors.is_empty());
        for client in here {
            let hour_ago = match (client.seen, now) {
                (Some(seen), Some(now)) => now.abs_diff(seen) >= HOUR,
                (None, Some(_)) => true,
                (_, None) => false,
            };
            if hour_ago {
                client.seen = now;
                due |= client.is_stored();
            }
        }
        if due {
            let _ = self.save_devices(&state);
        }
    }

    /// Notes that a client is here or was until now. One whose connection
    /// comes and goes is not written each time.
    pub(super) fn note_seen(&self, state: &mut State, id: &str) {
        const APART: u64 = 5 * 60;
        let Some(client) = state.clients.get_mut(id) else {
            return;
        };
        let now = now();
        let old = client
            .seen
            .is_none_or(|seen| now.is_none_or(|now| now.abs_diff(seen) >= APART));
        // The time that is kept here is the one on disk.
        if old {
            client.seen = now;
            if client.is_stored() {
                let _ = self.save_devices(state);
            }
        }
    }

    /// Whether one more device can be kept.
    pub(super) fn room_for_device(&self, state: &State) -> bool {
        state
            .clients
            .values()
            .filter(|c| c.device.is_some())
            .count()
            < MOST
    }
}
