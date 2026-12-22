//! Rename the mixer. The console preference and both discovery replies must agree.
use super::models::{self, ModelFacts};
use super::{OscSession, OscType, XAirDriver};
use openfader_core::mixer_name::{Action, Change, Receipt, Rules, Snapshot};
use std::{sync::atomic::Ordering, time::Duration};

pub(super) const NAME: &str = "/-prefs/name";
// X AIR Edit 1.8 single-line Rename Mixer alphabet. Reserve the NUL byte
// independently of the editor's character count.
const RULES: Rules = Rules {
    max_utf8_bytes: 24,
    allowed_characters: Some(
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz1234567890.:_-,!#$%&'()*+[]?",
    ),
};

async fn read(
    session: &OscSession,
    facts: &ModelFacts,
    generation: u64,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Option<Snapshot> {
    let peer = session.socket().peer_addr().ok()?.ip();
    let mut name = None;
    let mut firmware = None;
    for address in [NAME, "/info", "/xinfo"] {
        if !current() {
            return None;
        }
        let message = session
            .query_timeout(address, Duration::from_millis(350))
            .await
            .ok()?;
        if !current() {
            return None;
        }
        use OscType::String as Text;
        match (address, message.args.as_slice()) {
            // Preserve an existing name even if the editor would reject its alphabet.
            (NAME, [Text(value)])
                if value.len() <= RULES.max_utf8_bytes && !value.chars().any(char::is_control) =>
            {
                name = Some(value.clone());
            }
            ("/info", [Text(_), Text(value), Text(model), Text(fw)])
                if models::facts(model) == Some(facts)
                    && name.as_ref() == Some(value)
                    && !fw.trim().is_empty() =>
            {
                firmware = Some(fw.clone());
            }
            ("/xinfo", [Text(ip), Text(value), Text(model), Text(fw)])
                if ip.parse().ok() == Some(peer)
                    && models::facts(model) == Some(facts)
                    && name.as_ref() == Some(value)
                    && firmware.as_ref() == Some(fw) => {}
            _ => return None,
        }
    }
    Some(Snapshot {
        generation,
        name: name?,
    })
}

impl XAirDriver {
    pub fn subscribe_mixer_name_changes(&self) -> tokio::sync::watch::Receiver<Change> {
        self.mixer_name_changes.subscribe()
    }

    pub(super) async fn checked_mixer_name(
        &self,
        action: &Action,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> Receipt {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let _lane = self.mixer_name_operations.lock().await;
        let Some(facts) = self.model_facts() else {
            return Receipt::Unsupported;
        };
        let current = || {
            self.connected.load(Ordering::Acquire)
                && self.known_model()
                && self.connection_generation.load(Ordering::Acquire) == generation
                && authorize()
        };
        if !current() {
            return Receipt::Rejected;
        }
        if let Action::Rename { expected, name } = action {
            if expected.generation != generation || expected.name == *name || !RULES.accepts(name) {
                return Receipt::Rejected;
            }
        }
        let Some(session) = self.session().await.ok().and_then(|s| s.clone()) else {
            return Receipt::Rejected;
        };
        let changes = self.mixer_name_changes.subscribe();
        let Some(mut snapshot) = read(&session, facts, generation, &current).await else {
            return Receipt::Rejected;
        };
        if changes.has_changed().unwrap_or(true) {
            return Receipt::Rejected;
        }
        if let Action::Rename { expected, name } = action {
            if expected != &snapshot || !current() {
                return Receipt::Rejected;
            }
            let check = || {
                anyhow::ensure!(
                    current() && !changes.has_changed().unwrap_or(true),
                    "Mixer name session changed"
                );
                Ok(())
            };
            if session
                .send_checked(NAME, vec![OscType::String(name.clone())], &check)
                .await
                .is_err()
            {
                return Receipt::Uncertain;
            }
            // Firmware 1.20 may echo the new preference before discovery
            // reflects it. Only repeat reads. Never send a second rename.
            let mut verified = None;
            for delay in [40, 120, 300] {
                if !current() {
                    return Receipt::Uncertain;
                }
                tokio::time::sleep(Duration::from_millis(delay)).await;
                if let Some(actual) = read(&session, facts, generation, &current).await {
                    if actual.name == *name {
                        verified = Some(actual);
                        break;
                    }
                    if actual.name != expected.name {
                        return Receipt::Uncertain;
                    }
                }
            }
            let Some(actual) = verified else {
                return Receipt::Uncertain;
            };
            snapshot = actual;
        }
        Receipt::Verified {
            snapshot,
            rules: RULES,
            model: facts.name,
        }
    }
}
