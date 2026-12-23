//! Devices that joined with a one-time secret, and those that signed in and got
//! their rights from the owner. Each keeps its own token and role until the
//! owner removes it. Only a hash of the token is on disk.

use super::{hex, random_hex, Client, RemoteAccess, State};
use openfader_engine::engine::HostGrant;
use serde_json::{json, Value};
use std::{io::ErrorKind, path::Path, path::PathBuf};

const MOST: usize = 64;

pub(super) fn now() -> Option<u64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.ok().map(|time| time.as_secs())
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
    let name = plain_name(row["name"].as_str()?);
    let mut client = Client::new(token_hash, grant, Some(name));
    client.browser = row["browser"] == true;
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
                self.state.get_mut().unwrap().clients = value["devices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(read)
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
        let devices: Vec<_> = state
            .clients
            .iter()
            .filter_map(|(id, client)| {
                let name = client.device.as_ref()?;
                Some(
                    json!({"id":id, "name":name, "token_sha256":hex(&client.token_hash),
                    "grant":client.grant.saved(), "browser":client.browser, "waiting":client.waiting,
                    "seen":client.seen}),
                )
            })
            .collect();
        write_private(path, &json!({"devices":devices}))
    }

    /// Notes that a client is here or was until now. One whose connection
    /// comes and goes is not written each time.
    pub(super) fn note_seen(&self, state: &mut State, id: &str) {
        const APART: u64 = 5 * 60;
        let Some(client) = state.clients.get_mut(id) else {
            return;
        };
        let before = std::mem::replace(&mut client.seen, now());
        let old = before.is_none_or(|t| client.seen.is_none_or(|now| now.abs_diff(t) >= APART));
        if old && client.device.is_some() {
            let _ = self.save_devices(state);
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
