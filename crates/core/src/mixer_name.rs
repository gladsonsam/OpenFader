//! Optional live console identity. Saved connection aliases belong to the client.
use serde::{Deserialize, Serialize};
use std::{future::Future, time::Duration};

/// An unsolicited console notification is only a hint to verify, never a
/// source of display data. A lost notification or resume has no known name.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub endpoint: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub generation: u64,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Read,
    Rename { expected: Snapshot, name: String },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Rules {
    pub max_utf8_bytes: usize,
    pub allowed_characters: Option<&'static str>,
}

impl Rules {
    pub fn accepts(self, name: &str) -> bool {
        name.len() <= self.max_utf8_bytes
            && !name.trim().is_empty()
            && name.chars().all(|ch| {
                !ch.is_control() && self.allowed_characters.is_none_or(|set| set.contains(ch))
            })
    }
}

/// A rename is verified only after independent readback of the requested name.
/// Once a write may have reached the console, any failure must be Uncertain.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Receipt {
    Unsupported,
    Rejected,
    Uncertain,
    Verified {
        snapshot: Snapshot,
        rules: Rules,
        /// Scope a label change to the matching discovery row. This is not
        /// client-supplied data and never enters a rename request.
        #[serde(skip)]
        model: &'static str,
    },
}

/// The characters every mixer shows.
pub const PRINTABLE: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";

/// A mixer whose name is one plain setting.
pub trait NamedMixer: Sync {
    const RULES: Rules;
    /// Which connection this is, and the model at its other end. `None` while
    /// there is none.
    fn connected(&self) -> Option<(u64, &'static str)>;
    fn read(&self) -> impl Future<Output = anyhow::Result<String>> + Send;
    /// `check` is asked right before the name leaves.
    fn write(
        &self,
        name: &str,
        check: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Read the name, or change it once and read it again.
pub async fn act<M: NamedMixer>(
    mixer: &M,
    action: &Action,
    authorize: &(dyn Fn() -> bool + Send + Sync),
) -> Receipt {
    let Some((generation, model)) = mixer.connected() else {
        return Receipt::Rejected;
    };
    let current = || mixer.connected() == Some((generation, model)) && authorize();
    let verified = |name: String| Receipt::Verified {
        rules: Rules {
            // A longer name than the known limit shows that more is possible.
            max_utf8_bytes: M::RULES.max_utf8_bytes.max(name.len()),
            ..M::RULES
        },
        snapshot: Snapshot { generation, name },
        model,
    };
    if !current() {
        return Receipt::Rejected;
    }
    let before = match mixer.read().await {
        Ok(name) if current() && !name.chars().any(char::is_control) => name,
        _ => return Receipt::Rejected,
    };
    let Action::Rename { expected, name } = action else {
        return verified(before);
    };
    let rules = Rules {
        max_utf8_bytes: M::RULES.max_utf8_bytes.max(before.len()),
        ..M::RULES
    };
    if expected.generation != generation
        || expected.name != before
        || *name == before
        || !rules.accepts(name)
    {
        return Receipt::Rejected;
    }
    let check = || {
        anyhow::ensure!(current(), "The connection changed");
        Ok(())
    };
    if mixer.write(name, &check).await.is_err() {
        return Receipt::Uncertain;
    }
    // It is read again until the mixer has it, and never sent twice.
    for delay in [40, 120, 300] {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        if !current() {
            return Receipt::Uncertain;
        }
        match mixer.read().await {
            Ok(now) if now == *name && current() => return verified(now),
            Ok(now) if now != before => return Receipt::Uncertain,
            _ => {}
        }
    }
    Receipt::Uncertain
}
