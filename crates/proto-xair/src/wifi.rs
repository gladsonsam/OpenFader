//! Stored Wi-Fi settings. A key is only ever written: its leaf and the parent
//! rows that repeat it are never read, so it cannot reach a log or the app.
use super::*;
use anyhow::{bail, ensure, Context, Result};
use openfader_core::setup_action::*;
use std::{
    collections::BTreeMap,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_millis(350);
const CHANNEL: std::ops::RangeInclusive<i32> = 1..=11;
const STORE: &str = "Store only";
const SWITCH: &str = "Store and switch";

pub(super) struct Network {
    root: &'static str,
    label: &'static str,
    security: &'static [&'static str],
    channel: bool,
    /// Value of `/-stat/netmode` while in use, and of `/-action/updnet`.
    active: i32,
    apply: i32,
}
pub(super) static ACCESS_POINT: Network = Network {
    root: "/-prefs/ap",
    label: "access point",
    security: &["Open", "WEP"],
    channel: true,
    active: 2,
    apply: 3,
};
pub(super) static CLIENT: Network = Network {
    root: "/-prefs/is",
    label: "Wi-Fi client",
    security: &["Open", "WEP", "WPA", "WPA2"],
    channel: false,
    active: 1,
    apply: 2,
};

#[derive(Clone, PartialEq)]
struct Stored {
    name: String,
    security: usize,
    channel: Option<i32>,
    active: i32,
}

async fn read(session: &OscSession, network: &Network) -> Result<Stored> {
    let value = |leaf: String| async move {
        let reply = session.query_timeout(&leaf, TIMEOUT).await?;
        match <[OscType; 1]>::try_from(reply.args) {
            Ok([value]) => Ok(value),
            Err(_) => bail!("Unexpected reply for {leaf}"),
        }
    };
    let OscType::String(name) = value(format!("{}/ssid", network.root)).await? else {
        bail!("Unknown network name")
    };
    let OscType::Int(security) = value(format!("{}/security", network.root)).await? else {
        bail!("Unknown security")
    };
    let security = usize::try_from(security)
        .ok()
        .filter(|i| *i < network.security.len())
        .context("Unknown security")?;
    let channel = if network.channel {
        match value(format!("{}/channel", network.root)).await? {
            OscType::Int(channel) if CHANNEL.contains(&channel) => Some(channel),
            _ => bail!("Unknown Wi-Fi channel"),
        }
    } else {
        None
    };
    let OscType::Int(active @ 0..=2) = value("/-stat/netmode".into()).await? else {
        bail!("Unknown active network")
    };
    Ok(Stored {
        name,
        security,
        channel,
        active,
    })
}

fn key_fits(security: &str, length: usize) -> bool {
    match security {
        "WEP" => matches!(length, 5 | 13),
        "WPA" | "WPA2" => (8..=64).contains(&length),
        _ => false,
    }
}

fn key_rule(security: &str) -> &'static str {
    match security {
        "WEP" => "A WEP key has 5 or 13 characters.",
        "Open" => "An open network has no key.",
        _ => "A WPA key has 8 to 64 characters.",
    }
}

pub(super) struct WifiReview {
    driver: Arc<XAirDriver>,
    generation: u64,
    network: &'static Network,
    before: Stored,
    after: Stored,
    key_length: Option<usize>,
    switch: bool,
    review: SetupReview,
}

impl XAirDriver {
    pub(super) async fn read_wifi(&self, network: &'static Network) -> Result<Vec<SetupField>> {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.lan_operations.lock().await;
        let session = self.session().await?.as_ref().unwrap().clone();
        let stored = read(&session, network).await?;
        self.setup_session(generation, &|| true)?;
        let field = |id: &str, label: &str, kind, value: Option<String>| SetupField {
            id: id.into(),
            label: label.into(),
            kind,
            value,
            choices: Vec::new(),
            hint: None,
        };
        let choice = |id: &str, label: &str, value: String, choices: Vec<String>| SetupField {
            choices,
            ..field(id, label, FieldKind::Choice, Some(value))
        };
        let active = ["Ethernet", "Wi-Fi client", "Access point"][stored.active as usize];
        let mut fields = vec![
            field(
                "active",
                "Active network",
                FieldKind::ReadOnly,
                Some(active.into()),
            ),
            field("name", "Network name", FieldKind::Text, Some(stored.name)),
            choice(
                "security",
                "Security",
                network.security[stored.security].into(),
                network.security.iter().map(|s| (*s).into()).collect(),
            ),
            SetupField {
                hint: Some("Leave empty to keep the stored key.".into()),
                ..field("key", "New key", FieldKind::Secret, None)
            },
        ];
        if let Some(channel) = stored.channel {
            fields.push(choice(
                "channel",
                "Channel",
                channel.to_string(),
                CHANNEL.map(|n| n.to_string()).collect(),
            ));
        }
        fields.push(choice(
            "apply",
            "When confirmed",
            STORE.into(),
            vec![STORE.into(), SWITCH.into()],
        ));
        Ok(fields)
    }

    pub(super) async fn review_wifi(
        self: Arc<Self>,
        network: &'static Network,
        values: &Values,
    ) -> Result<WifiReview> {
        let known = ["name", "security", "channel", "key", "apply"];
        ensure!(
            values.keys().all(|k| known.contains(&k.as_str())),
            "Unknown Wi-Fi setting"
        );
        let get = |id: &str| values.get(id).with_context(|| format!("Missing {id}"));
        let name = get("name")?.clone();
        ensure!(
            (1..=32).contains(&name.len())
                && name.trim() == name
                && name.bytes().all(|b| (0x20..0x7f).contains(&b)),
            "Use 1 to 32 plain characters for the network name"
        );
        let label = get("security")?;
        let security = network
            .security
            .iter()
            .position(|s| s == label)
            .context("Unknown security")?;
        let channel = match values.get("channel") {
            Some(text) if network.channel => Some(
                text.parse::<i32>()
                    .ok()
                    .filter(|n| CHANNEL.contains(n))
                    .context("Choose a channel from 1 to 11")?,
            ),
            None if !network.channel => None,
            _ => bail!("Invalid Wi-Fi channel"),
        };
        let key_length = match values.get("key") {
            Some(text) => Some(text.parse::<usize>().ok().context("Invalid key length")?),
            None => None,
        };
        let switch = match get("apply")?.as_str() {
            STORE => false,
            SWITCH => true,
            _ => bail!("Choose when to switch"),
        };
        let generation = self.connection_generation.load(Ordering::Acquire);
        let before = {
            let _lane = self.lan_operations.lock().await;
            let session = self.session().await?.as_ref().unwrap().clone();
            read(&session, network).await?
        };
        self.setup_session(generation, &|| true)?;
        let secured = label != "Open";
        ensure!(
            key_length.is_none_or(|n| key_fits(label, n)),
            "{}",
            key_rule(label)
        );
        // The stored key is unknown and belongs to the previous security.
        ensure!(
            key_length.is_some() || !secured || security == before.security,
            "Enter a key for {label}"
        );
        let after = Stored {
            name,
            security,
            channel,
            active: before.active,
        };
        let mut changes = Vec::new();
        let mut change = |label: &str, from: String, to: String| {
            if from != to {
                changes.push(SetupChange {
                    target: String::new(),
                    label: label.into(),
                    before: from,
                    after: to,
                });
            }
        };
        change("Network name", before.name.clone(), after.name.clone());
        change(
            "Security",
            network.security[before.security].into(),
            network.security[security].into(),
        );
        if let (Some(from), Some(to)) = (before.channel, channel) {
            change("Channel", from.to_string(), to.to_string());
        }
        if key_length.is_some() {
            change("Key", "Hidden".into(), "New key".into());
        }
        ensure!(!changes.is_empty() || switch, "Nothing to change");
        let mut warnings = Vec::new();
        if switch {
            warnings.push(format!(
                "The mixer switches to the {}. This connection may drop. Keep physical access to the mixer.",
                network.label
            ));
        } else if before.active == network.active {
            warnings.push("This network is in use. The connection may drop.".into());
        }
        if !secured && network.channel {
            warnings.push("Anyone nearby can join an open network.".into());
        }
        let mut notes = Vec::new();
        if secured && key_length.is_none() {
            notes.push("The stored key stays the same.".into());
        }
        if key_length.is_some() {
            notes.push("The key is not shown or checked after it is sent.".into());
        }
        if !switch {
            notes.push("The mixer keeps its current network until you switch.".into());
        }
        Ok(WifiReview {
            driver: self,
            generation,
            network,
            before,
            after,
            key_length,
            switch,
            review: SetupReview {
                changes,
                notes,
                warnings,
                confirm: if switch { "Store and switch" } else { "Store" }.into(),
                destructive: switch,
                ..Default::default()
            },
        })
    }
}

impl PreparedSetup for WifiReview {
    fn review(&self) -> &SetupReview {
        &self.review
    }
    fn apply<'a>(
        self: Box<Self>,
        secret: Option<Secret>,
        check: Check<'a>,
        attempted: &'a mut bool,
    ) -> Applying<'a> {
        Box::pin(async move { self.store(secret, check, attempted).await })
    }
}

impl WifiReview {
    async fn store(
        &self,
        secret: Option<Secret>,
        check: Check<'_>,
        attempted: &mut bool,
    ) -> Result<SetupReceipt> {
        // Checked again here: the review only knew the length.
        ensure!(
            secret.as_ref().map(|s| s.expose().len()) == self.key_length
                && secret
                    .iter()
                    .all(|s| s.expose().bytes().all(|b| (0x20..0x7f).contains(&b))),
            "Use plain characters for the key and review again"
        );
        let network = self.network;
        let allowed = || self.driver.setup_session(self.generation, check);
        let _lane = self.driver.lan_operations.lock().await;
        let session = self.driver.session().await?.as_ref().unwrap().clone();
        allowed()?;
        ensure!(
            read(&session, network).await? == self.before,
            "Wi-Fi settings changed. Review again."
        );
        let mut writes = BTreeMap::new();
        if self.after.name != self.before.name {
            writes.insert("ssid", OscType::String(self.after.name.clone()));
        }
        if self.after.security != self.before.security {
            writes.insert("security", OscType::Int(self.after.security as i32));
        }
        if let Some(channel) = self
            .after
            .channel
            .filter(|_| self.after.channel != self.before.channel)
        {
            writes.insert("channel", OscType::Int(channel));
        }
        if let Some(secret) = &secret {
            writes.insert("key", OscType::String(secret.expose().to_owned()));
        }
        for (leaf, value) in writes {
            *attempted = true;
            session
                .send_checked(&format!("{}/{leaf}", network.root), vec![value], &allowed)
                .await
                // The cause could describe the message that held the key.
                .map_err(|_| anyhow::anyhow!("Wi-Fi settings may be incomplete. Check them."))?;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        ensure!(
            read(&session, network).await? == self.after,
            "Wi-Fi settings differ. Check them before switching."
        );
        if self.switch {
            *attempted = true;
            session
                .send_checked(
                    "/-action/updnet",
                    vec![OscType::Int(network.apply)],
                    &allowed,
                )
                .await?;
            return Ok(SetupReceipt {
                message: "Stored. The mixer is switching networks. Reconnect if control stops."
                    .into(),
                ..Default::default()
            });
        }
        Ok(SetupReceipt {
            confirmed: secret.is_none(),
            message: if secret.is_some() {
                "Stored. The mixer does not confirm the key."
            } else {
                "Stored in the mixer."
            }
            .into(),
            ..Default::default()
        })
    }
}
