//! Groups of inputs that this computer keeps for all its devices, for each
//! mixer. A group is only a list of inputs: whoever moves one is checked for
//! each of its inputs, as with a group that a device keeps for itself.
use super::*;
use crate::protocol::{SharedGroup, SharedGroupChange, SharedGroupsCommand};
use anyhow::{ensure, Context};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write as _};
use std::path::Path;

const FILE: &str = "input_groups.json";
const VERSION: u32 = 1;
/// For one mix of one mixer.
const MOST_GROUPS: usize = 64;

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    mixers: Vec<Kept>,
}

/// The groups of one mixer by the mix they are for.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Kept {
    driver: String,
    model: String,
    name: String,
    address: String,
    /// Made with the first group. A device notes by it what it has shared.
    list: String,
    mixes: BTreeMap<String, Mix>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Mix {
    /// Counts the changes, so that nobody replaces one without having seen it.
    revision: u64,
    groups: Vec<SharedGroup>,
}

impl Kept {
    fn is_like(&self, other: &Self) -> bool {
        self.driver == other.driver && self.model == other.model
    }
}

/// Where `mixer` is in the list. One that has another name now, or did not
/// tell it, is the one that was last at its address.
fn place(mixers: &[Kept], mixer: &Kept) -> Option<usize> {
    let named = mixers
        .iter()
        .rposition(|kept| kept.is_like(mixer) && kept.name == mixer.name)
        .filter(|_| !mixer.name.is_empty());
    named.or_else(|| {
        mixers
            .iter()
            .rposition(|kept| kept.is_like(mixer) && kept.address == mixer.address)
    })
}

fn read(file: &Path) -> anyhow::Result<Vec<Kept>> {
    let raw = match std::fs::read(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        raw => raw?,
    };
    let saved: Option<Value> = serde_json::from_slice(&raw).ok();
    let version = saved.as_ref().and_then(|saved| saved["version"].as_u64());
    ensure!(
        version.is_none_or(|version| version <= u64::from(VERSION)),
        "A newer OpenFader made the shared groups"
    );
    match saved.and_then(|saved| serde_json::from_value::<Document>(saved).ok()) {
        Some(document) => Ok(document.mixers),
        None => {
            // Kept under another name, and nothing is written over it.
            local_library::set_aside(file, "damaged")?;
            Ok(Vec::new())
        }
    }
}

fn write(file: &Path, mixers: Vec<Kept>) -> anyhow::Result<()> {
    let dir = file.parent().context("The groups have no folder")?;
    let raw = serde_json::to_vec(&Document {
        version: VERSION,
        mixers,
    })?;
    std::fs::create_dir_all(dir)?;
    let part = file.with_extension("part");
    let mut written = std::fs::File::create(&part)?;
    written.write_all(&raw)?;
    written.sync_all()?;
    drop(written);
    std::fs::rename(&part, file)?;
    sync_desks_dir(dir)?;
    Ok(())
}

fn check(groups: &[SharedGroup]) -> anyhow::Result<()> {
    let key = |key: &String| !key.is_empty() && key.len() <= 128;
    ensure!(groups.len() <= MOST_GROUPS, "There are too many groups");
    let mut ids = HashSet::new();
    for group in groups {
        let strips: HashSet<_> = group.strips.iter().collect();
        ensure!(
            key(&group.id)
                && ids.insert(&group.id)
                && !group.name.trim().is_empty()
                && group.name.chars().count() <= 48
                && (1..=256).contains(&group.strips.len())
                && strips.len() == group.strips.len()
                && group.strips.iter().all(key)
                && group.pairs.iter().flatten().all(|key| strips.contains(key)),
            "Check the selected inputs"
        );
    }
    Ok(())
}

/// `groups` with one of them changed. One that the client does not see is
/// answered like one that is gone.
fn changed(
    groups: &[SharedGroup],
    change: &SharedGroupChange,
    seen: impl Fn(&SharedGroup) -> bool,
) -> anyhow::Result<Vec<SharedGroup>> {
    const GONE: &str = "Groups changed. Reopen groups";
    let mut groups = groups.to_vec();
    let at = |id: &str| groups.iter().position(|group| group.id == id);
    match change {
        SharedGroupChange::Remove(id) => {
            let at = at(id).filter(|&at| seen(&groups[at])).context(GONE)?;
            groups.remove(at);
        }
        SharedGroupChange::Save(group) => {
            ensure!(seen(group), "Check the selected inputs");
            match at(&group.id) {
                Some(at) => {
                    ensure!(seen(&groups[at]), GONE);
                    groups[at] = group.clone();
                }
                None => groups.push(group.clone()),
            }
        }
    }
    Ok(groups)
}

impl Engine {
    fn shared_groups_file(&self) -> anyhow::Result<PathBuf> {
        let dir = self.data_dir.as_ref().context("Groups cannot be shared here")?;
        Ok(dir.join(FILE))
    }

    /// Reads the shared groups of a mix, or changes them when the client has
    /// seen the last change. The other clients are told about a new list.
    pub(super) async fn apply_shared_groups(
        &self,
        request: SharedGroupsCommand,
        writer: &str,
        policy_revision: u64,
    ) -> Event {
        let (list, mix, error) = match self.shared_groups(&request, writer, policy_revision).await {
            Ok((list, mix)) => (list, mix, None),
            Err(error) => (String::new(), Mix::default(), Some(error.to_string())),
        };
        Event::SharedGroups {
            request_id: Some(request.request_id),
            driver: request.driver,
            epoch: request.epoch,
            destination: request.destination,
            list,
            revision: mix.revision,
            groups: mix.groups,
            error,
        }
    }

    async fn shared_groups(
        &self,
        request: &SharedGroupsCommand,
        writer: &str,
        policy_revision: u64,
    ) -> anyhow::Result<(String, Mix)> {
        let destination = &request.destination;
        ensure!(
            !destination.is_empty() && destination.len() <= 128,
            "Reopen groups"
        );
        let file = self.shared_groups_file()?;
        let current = || {
            self.active_driver() == request.driver
                && self.connection_gen.load(Ordering::Acquire) == request.epoch
                && self.client_policy_revision(writer) == Some(policy_revision)
        };
        ensure!(current(), "Mix changed. Reopen groups");
        let info = self.drv(&request.driver).query_info().await?;
        let address = {
            let link = self.link.read().unwrap();
            ensure!(
                link.state == "connected" && !link.offline,
                "Mixer unavailable"
            );
            link.ip.clone()
        };
        let mixer = Kept {
            driver: request.driver.clone(),
            model: info.model,
            name: info.name.trim().to_owned(),
            address,
            ..Kept::default()
        };
        // One at a time, from the read to the write.
        let _turn = self.shared_groups_lock.lock().unwrap();
        ensure!(current(), "Mix changed. Reopen groups");
        let mut mixers = read(&file).context("Shared groups cannot be read")?;
        let at = place(&mixers, &mixer);
        let mut kept = at.map_or_else(|| mixer.clone(), |at| mixers[at].clone());
        let mut mix = kept.mixes.remove(destination).unwrap_or_default();
        if request.groups.is_none() && request.change.is_none() {
            return Ok((kept.list, mix));
        }
        self.policy_of(writer)
            .allow_shared_change()
            .map_err(|_| anyhow::anyhow!("You may not change shared groups"))?;
        let sight = {
            let clients = self.clients.read().unwrap();
            clients.get(writer).map(|client| client.sight())
        };
        let sight = sight.context("You may not change shared groups")?;
        ensure!(
            request.expected_revision == Some(mix.revision),
            "Groups changed. Reopen groups"
        );
        let groups = match (&request.groups, &request.change) {
            (None, Some(change)) => changed(&mix.groups, change, |group| {
                sight.as_ref().is_none_or(|hidden| hidden.shows_group(group))
            })?,
            (Some(groups), None) => {
                // A client that does not see every group would remove the others.
                ensure!(sight.is_none(), "You may not change shared groups");
                groups.clone()
            }
            _ => anyhow::bail!("Reopen groups"),
        };
        check(&groups)?;
        mix.revision += 1;
        mix.groups = groups;
        kept.mixes.insert(destination.clone(), mix.clone());
        if kept.list.is_empty() {
            let made = SystemTime::now().duration_since(UNIX_EPOCH)?;
            kept.list = format!("{:x}", made.as_nanos());
        }
        // A mixer with a new name gets a list of its own. It may be another
        // one that has the address now.
        let same = kept.name.is_empty() || mixer.name.is_empty() || kept.name == mixer.name;
        kept.address = mixer.address;
        if !mixer.name.is_empty() {
            kept.name = mixer.name;
        }
        let list = kept.list.clone();
        match at.filter(|_| same) {
            Some(at) => mixers[at] = kept,
            None => mixers.push(kept),
        }
        write(&file, mixers).context("Could not save groups")?;
        self.broadcast_except(
            Event::SharedGroups {
                request_id: None,
                driver: request.driver.clone(),
                epoch: request.epoch,
                destination: destination.clone(),
                list: list.clone(),
                revision: mix.revision,
                groups: mix.groups.clone(),
                error: None,
            },
            writer,
        );
        Ok((list, mix))
    }
}
