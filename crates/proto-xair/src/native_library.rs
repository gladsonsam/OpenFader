//! Native snapshot slots. These are separate from OpenFader scenes.
use super::*;
use openfader_core::native_library::{receipt, Check};
use outcome::{Order, Sent};
use serde_json::{json, Value};
use std::hash::{BuildHasher, RandomState};
use std::sync::{atomic::Ordering, Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) mod current;
mod outcome;
mod save;

// Another app may use the last slot's name as a plaintext password and
// its scope for bus access. Never enumerate it, echo its name, or copy that
// name to the shared working snapshot.
const RESERVED_SLOT: usize = 64;
const SCOPE_ITEMS: usize = 59;
const WRITE_WARNING: &str =
    "This slot may hold bus passwords of another app. Edits can remove protection.";

// Keep only a per-review change detector, never the protected name or
// scope. This is a freshness check, not an authentication mechanism.
struct SlotReview {
    state: RandomState,
    fingerprint: u64,
}

impl SlotReview {
    fn new(name: &str, scope: &str) -> Self {
        let state = RandomState::new();
        let fingerprint = state.hash_one((name, scope));
        Self { state, fingerprint }
    }

    fn matches(&self, name: &str, scope: &str) -> bool {
        self.state.hash_one((name, scope)) == self.fingerprint
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    generation: u64,
    revision: u64,
    names: Option<Vec<String>>,
    scopes: Option<Vec<String>>,
    last_slot: Option<usize>,
    review: Option<SlotReview>,
    changes: Option<Arc<Mutex<save::Changes>>>,
    observed: u64,
}

impl Inventory {
    pub(super) fn observe(&mut self, session: &OscSession) -> anyhow::Result<()> {
        let changes = Arc::<Mutex<save::Changes>>::default();
        let active = changes.clone();
        session.set_update_observer(move |msg| save::Changes::observe(&active, msg))?;
        self.changes = Some(changes);
        Ok(())
    }

    fn invalidate(&mut self) {
        self.revision += 1;
        self.names = None;
        self.scopes = None;
        self.last_slot = None;
        self.review = None;
    }
}

fn scope_fields() -> Vec<Value> {
    let mut fields = Vec::new();
    let mut add = |group: &str, label: String| {
        fields.push(json!({"index": fields.len(), "group": group, "label": label}));
    };
    for i in 1..=16 {
        add("Channels and outputs", format!("Channel {i}"));
    }
    add("Channels and outputs", "Aux input 17–18".into());
    for i in 1..=4 {
        add("FX", format!("FX return {i}"));
    }
    for i in 1..=6 {
        add("Channels and outputs", format!("Bus master {i}"));
    }
    for i in 1..=4 {
        add("FX", format!("FX send master {i}"));
    }
    add("Channels and outputs", "Main LR".into());
    for i in 1..=4 {
        add("Channels and outputs", format!("DCA {i}"));
    }
    for i in 1..=4 {
        add("FX", format!("FX algorithm {i}"));
    }
    for label in ["Source", "Input", "Config", "EQ", "Dynamics"] {
        add("Parameters", label.into());
    }
    for i in 1..=6 {
        add("Parameters", format!("Bus send {i}"));
    }
    for i in 1..=4 {
        add("Parameters", format!("FX send {i}"));
    }
    for label in ["Fader / Pan", "Mute", "Routing", "Console configuration"] {
        add("Globals", label.into());
    }
    fields
}

impl XAirDriver {
    pub(super) fn native_inventory(&self) -> Value {
        let generation = self.connection_generation.load(Ordering::Acquire);
        let connected = self.connected.load(Ordering::Acquire);
        let cache = self.native.lock().unwrap();
        let names = if cache.generation == generation && connected {
            cache.names.as_ref()
        } else {
            None
        };
        let slots: Vec<_> = names
            .into_iter()
            .flat_map(|names| names.iter().enumerate())
            .map(|(i, name)| json!({"slot":i + 1,"name":name,"scope":cache.scopes.as_ref().and_then(|s| s.get(i))}))
            .collect();
        let restricted_slots = if names.is_some() {
            vec![json!({
                "slot": RESERVED_SLOT,
                "write_warning": WRITE_WARNING,
                "review_warning": "Another app may store bus passwords here. Review the scope with the name hidden.",
                "require_replacement_name": true,
            })]
        } else {
            vec![]
        };
        let mut inventory = json!({"authority":"mixer", "provider":"xair", "label":"X AIR snapshots", "connected":connected,
            "generation":generation, "revision":cache.revision, "capacity":RESERVED_SLOT, "last_slot":if names.is_some() {cache.last_slot} else {None},
            "complete":false, "slots":slots, "restricted_slots":restricted_slots, "scope_fields":scope_fields(), "name_max_bytes":31,
            "operations":if names.is_some() {vec!["inspect", "refresh", "review_slot", "recall", "replace", "rename", "delete", "set_scope"]} else {vec!["inspect", "refresh"]},
            "read_only_refresh":true, "save_unnamed_as":true,
            "unnamed_warning":"This slot may already contain a snapshot.",
            "refresh_description":"Read names and recall scopes for slots 1–63. Slot 64 is skipped because another app may keep bus passwords there.",
            "limitations":"A slot without a name can still hold a snapshot."
        });
        if names.is_some() && cache.last_slot == Some(RESERVED_SLOT) {
            inventory["operations"]
                .as_array_mut()
                .unwrap()
                .retain(|op| op != "replace");
            inventory["replace_unavailable"] = json!(save::BLOCKED);
        }
        inventory
    }

    pub(super) async fn native_action(
        &self,
        action: &Value,
        expected: &Value,
        check: Check<'_>,
    ) -> anyhow::Result<Value> {
        let session = self.session().await?.as_ref().unwrap().clone();
        let generation = self.connection_generation.load(Ordering::Acquire);
        let valid = || {
            check()
                && self.known_model()
                && self.connection_generation.load(Ordering::Acquire) == generation
        };
        anyhow::ensure!(
            valid() && self.native_inventory() == *expected,
            "Native session or inventory changed"
        );
        // A stale row must not be reissued by an inspect after a failed
        // refresh or failed preflight. Do not invalidate a newer session.
        let invalidate = || {
            let mut cache = self.native.lock().unwrap();
            if cache.generation == generation && expected["revision"] == cache.revision {
                cache.invalidate();
            }
        };
        let op = action["op"].as_str().unwrap_or("");
        let (changes, observed) = {
            let cache = self.native.lock().unwrap();
            let changes = cache
                .changes
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Snapshot observer unavailable"))?;
            (changes, cache.observed)
        };
        if op == "refresh" {
            let revision = changes.lock().unwrap().revision;
            let (names, scopes, last_slot) =
                read_visible_slots(&session, &valid, changes, revision)
                    .await
                    .inspect_err(|_| invalidate())?;
            anyhow::ensure!(
                valid() && self.native_inventory() == *expected,
                "Native session or inventory changed during refresh"
            );
            let mut cache = self.native.lock().unwrap();
            cache.generation = generation;
            cache.revision += 1;
            cache.observed = revision;
            cache.names = Some(names);
            cache.scopes = Some(scopes);
            cache.last_slot = Some(last_slot);
            cache.review = None;
            drop(cache);
            return Ok(receipt(
                "confirmed",
                "Read names and scopes for slots 1–63 and the last loaded or saved slot number. Skipped slot 64.",
                self.native_inventory(),
            ));
        }
        let slot = action["slot"]
            .as_u64()
            .filter(|s| (1..=RESERVED_SLOT as u64).contains(s))
            .ok_or_else(|| anyhow::anyhow!("Snapshot slot must be 1–64"))?
            as usize;
        anyhow::ensure!(
            matches!(op, "recall" | "replace" | "rename" | "delete" | "set_scope")
                || (op == "review_slot" && slot == RESERVED_SLOT),
            "Unsupported snapshot operation"
        );
        // Capture and check recall context only after any in-flight local
        // FX proof settles. The desk exposes no preview of stored paths.
        let route = if op == "recall" {
            let lane = self.fx_route_write.lock().await;
            let held = self.session().await?;
            anyhow::ensure!(
                valid()
                    && held
                        .as_ref()
                        .is_some_and(|s| std::sync::Arc::ptr_eq(s, &session)),
                "Native session changed"
            );
            Some(lane)
        } else {
            None
        };
        let restricted = slot == RESERVED_SLOT;
        let last = expected["last_slot"]
            .as_u64()
            .filter(|n| (1..=RESERVED_SLOT as u64).contains(n))
            .ok_or_else(|| anyhow::anyhow!("Snapshot index unavailable"))?
            as usize;
        anyhow::ensure!(op != "replace" || last < RESERVED_SLOT, save::BLOCKED);
        let watch = save::Watch::new(changes, observed, last);
        watch.check().inspect_err(|_| invalidate())?;
        let mut save_review = None;
        let previous = if restricted {
            anyhow::ensure!(
                expected["restricted_slots"][0]["slot"] == slot,
                "Refresh snapshot slots first"
            );
            anyhow::ensure!(
                action["acknowledge_warning"]
                    == json!({
                        "op": op, "slot": slot, "generation": generation, "revision": expected["revision"]
                    }),
                "{WRITE_WARNING} Explicit confirmation is required."
            );
            if op != "review_slot" {
                anyhow::ensure!(
                    self.native.lock().unwrap().review.is_some(),
                    "Review slot 64 first"
                );
            }
            // A failed replacement review must not leave an older approval
            // usable. Discard the cache on a partial or inconsistent read.
            let (name, scope) = watch
                .read_slot(&session, slot, &valid)
                .await
                .inspect_err(|_| invalidate())?;
            anyhow::ensure!(
                valid() && self.native_inventory() == *expected,
                "Snapshot selection changed. Refresh before reviewing this slot."
            );
            let mut cache = self.native.lock().unwrap();
            if op == "review_slot" {
                cache.review = Some(SlotReview::new(&name, &scope));
                cache.revision += 1;
                drop(cache);
                let mut result = receipt(
                    "confirmed",
                    "Slot reviewed. Its name remains hidden. Refresh to close the review.",
                    self.native_inventory(),
                );
                // Only this explicit reply gets the scope. It must never be
                // part of a subsequent inspect, ordinary refresh or guard.
                result["slot_review"] = json!({"slot":slot, "scope":scope});
                return Ok(result);
            }
            let review = cache
                .review
                .take()
                .filter(|review| review.matches(&name, &scope))
                .ok_or_else(|| {
                    anyhow::anyhow!("Slot changed. Review it again before continuing.")
                })?;
            if op == "replace" {
                save_review = Some(review);
            }
            if op == "set_scope" {
                name
            } else {
                String::new()
            }
        } else {
            // Scope can be changed by a second controller without a
            // rename. Revalidate it for recall and every destructive action.
            let row = &expected["slots"][slot - 1];
            let previous = row["name"]
                .as_str()
                .filter(|_| row["slot"] == slot)
                .ok_or_else(|| anyhow::anyhow!("Refresh snapshot slots first"))?;
            let unchanged = async {
                let (name, scope) = watch.read_slot(&session, slot, &valid).await?;
                anyhow::ensure!(
                    name == previous && row["scope"] == scope,
                    "Snapshot list changed. Refresh and review the slot again."
                );
                Ok::<_, anyhow::Error>(())
            };
            unchanged.await.inspect_err(|_| invalidate())?;
            previous.to_owned()
        };
        let name = if op == "rename"
            || (op == "replace" && (restricted || action.get("name").is_some()))
        {
            anyhow::ensure!(
                op == "rename" || restricted || previous.trim().is_empty(),
                "Use Rename to change an existing snapshot name"
            );
            let name = action["name"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("Missing snapshot name"))?;
            openfader_core::native_library::validate_name(name)?;
            anyhow::ensure!(name.len() <= 31, "Snapshot names are limited to 31 bytes");
            Some(name)
        } else {
            None
        };
        let rename = op == "rename" && !restricted;
        if op == "set_scope" || rename {
            // Metadata can be checked independently. Never infer anything
            // about stored audio or the presence of a snapshot from it.
            let (field, next_name, next_scope) = if rename {
                let requested = name.ok_or_else(|| anyhow::anyhow!("Missing snapshot name"))?;
                anyhow::ensure!(requested != previous, "Snapshot name is unchanged");
                let scope = expected["slots"][slot - 1]["scope"]
                    .as_str()
                    .filter(|s| valid_scope(s))
                    .ok_or_else(|| anyhow::anyhow!("Refresh snapshot scopes first"))?;
                ("name", requested, scope)
            } else {
                let scope = action["scope"]
                    .as_str()
                    .filter(|s| valid_scope(s))
                    .ok_or_else(|| anyhow::anyhow!("Invalid snapshot scope"))?;
                ("scope", previous.as_str(), scope)
            };
            let next = if rename { next_name } else { next_scope };
            let address = format!("/-snap/{slot:02}/{field}");
            anyhow::ensure!(
                valid() && self.native_inventory() == *expected,
                "Native session or inventory changed"
            );
            let held_session = self.session().await?;
            anyhow::ensure!(
                valid()
                    && held_session
                        .as_ref()
                        .is_some_and(|current| std::sync::Arc::ptr_eq(current, &session)),
                "Native session changed"
            );
            let sent = session
                .send_checked(&address, vec![OscType::String(next.to_owned())], &|| {
                    anyhow::ensure!(
                        valid() && self.native_inventory() == *expected,
                        "Native session or inventory changed"
                    );
                    watch.allow_echo(&address, next)
                })
                .await;
            drop(held_session);
            if sent.is_err() || !valid() {
                invalidate();
                return Ok(receipt(
                    "uncertain",
                    "Snapshot edit unconfirmed. Refresh before retrying.",
                    self.native_inventory(),
                ));
            }
            let confirmed = watch
                .read_slot(&session, slot, &valid)
                .await
                .is_ok_and(|(name, scope)| name == next_name && scope == next_scope);
            if !confirmed {
                invalidate();
                return Ok(receipt(
                    "uncertain",
                    "Snapshot readback or selection changed. Refresh before retrying.",
                    self.native_inventory(),
                ));
            }
            let mut cache = self.native.lock().unwrap();
            if cache.generation != generation
                || cache.revision != expected["revision"].as_u64().unwrap_or(u64::MAX)
            {
                // A different session or a more recent refresh owns this cache.
                drop(cache);
                return Ok(receipt(
                    "uncertain",
                    "Snapshot inventory changed during readback; refresh first.",
                    self.native_inventory(),
                ));
            }
            if rename {
                cache.names.as_mut().unwrap()[slot - 1] = next_name.to_owned();
            } else if !restricted {
                cache.scopes.as_mut().unwrap()[slot - 1] = next_scope.to_owned();
            }
            cache.review = None;
            cache.revision += 1;
            drop(cache);
            return Ok(receipt(
                "confirmed",
                if rename {
                    "Snapshot name verified."
                } else {
                    "Snapshot scope read back from the mixer."
                },
                self.native_inventory(),
            ));
        }
        anyhow::ensure!(
            valid() && self.native_inventory() == *expected,
            "Native session or inventory changed"
        );
        let stage = if op == "replace" {
            let save_name = match name {
                Some(name) => name,
                None if !restricted => &previous,
                None => anyhow::bail!("Provide a replacement name"),
            };
            Some(save::Stage::new(last, save_name, save_review.as_ref())?)
        } else {
            None
        };
        let check_dispatch = || {
            anyhow::ensure!(
                valid() && self.native_inventory() == *expected,
                "Native session or inventory changed"
            );
            watch.check()
        };
        if let Some(stage) = &stage {
            stage
                .selected(&session, &check_dispatch)
                .await
                .inspect_err(|_| invalidate())?;
            if stage
                .prepare(&session, slot, expected, &watch, &check_dispatch)
                .await
                .is_err()
            {
                // Setup may already have changed the shared working name.
                // Never try to undo it, repeat setup, or replay a save.
                invalidate();
                return Ok(receipt(
                    "uncertain",
                    "Save withheld. The working name may have changed. Refresh first.",
                    self.native_inventory(),
                ));
            }
        }
        let (path, args) = match op {
            "recall" => ("/-snap/load".to_string(), vec![OscType::Int(slot as i32)]),
            "replace" => ("/-snap/save".to_string(), vec![OscType::Int(slot as i32)]),
            "delete" => ("/-snap/delete".to_string(), vec![OscType::Int(slot as i32)]),
            _ => (
                format!("/-snap/{slot:02}/name"),
                vec![OscType::String(name.unwrap().to_string())],
            ),
        };
        let order = match op {
            "recall" => Order::Load,
            "replace" => Order::Save,
            "delete" => Order::Delete,
            _ => Order::Rename,
        };
        // The name that the slot has afterwards. A load leaves it alone.
        let next_name = match order {
            Order::Load => None,
            Order::Delete => Some(""),
            Order::Save | Order::Rename => Some(name.unwrap_or(&previous)),
        };
        watch.expect(order, slot, next_name);
        // Once dispatch is attempted UDP cannot establish whether the desk applied it.
        match order {
            Order::Load => self.snapshot_ear.tell(current::News::Load(Instant::now(), slot)),
            Order::Save => self.snapshot_ear.tell(current::News::Save(Instant::now())),
            _ => {}
        }
        let sent = session.send_checked(&path, args, &check_dispatch).await;
        drop(route);
        if let Err(e) = sent {
            invalidate();
            return Ok(receipt(
                "uncertain",
                format!("Command delivery is uncertain: {e}. Refresh before another operation."),
                self.native_inventory(),
            ));
        }
        let sent = Sent {
            order,
            slot,
            last,
            name: next_name,
            // The old name of the protected slot is not known here.
            renamed: !restricted && next_name.is_some_and(|name| name != previous),
        };
        if !sent.confirmed(&session, &watch, &valid).await {
            let answered = watch.report(|report| report.answered);
            invalidate();
            return Ok(receipt(
                "uncertain",
                if order == Order::Load && answered {
                    "The mixer answered but did not report a loaded snapshot. The slot may be empty. Refresh first."
                } else {
                    "The mixer did not confirm this. Check the mixer, then refresh."
                },
                self.native_inventory(),
            ));
        }
        let current = if matches!(order, Order::Load | Order::Save) {
            slot
        } else {
            last
        };
        let mut cache = self.native.lock().unwrap();
        if cache.generation == generation && expected["revision"] == cache.revision {
            if watch.settle(current) {
                cache.revision += 1;
                cache.review = None;
                cache.last_slot = Some(current);
                if !restricted {
                    if let (Some(names), Some(name)) = (cache.names.as_mut(), next_name) {
                        names[slot - 1] = name.to_owned();
                    }
                    if let (Order::Delete, Some(scopes)) = (order, cache.scopes.as_mut()) {
                        scopes[slot - 1] = outcome::full_scope();
                    }
                }
            } else {
                // Someone else changed the snapshots meanwhile. This order is
                // done, but the list has to be read again.
                cache.invalidate();
            }
        }
        drop(cache);
        Ok(receipt(
            "confirmed",
            match order {
                Order::Load => "The mixer loaded the snapshot.",
                Order::Save => "The mixer saved the snapshot.",
                Order::Delete => "The mixer deleted the snapshot.",
                Order::Rename => "Snapshot name verified.",
            },
            self.native_inventory(),
        ))
    }
}

async fn read_visible_slots(
    session: &OscSession,
    valid: Check<'_>,
    changes: Arc<Mutex<save::Changes>>,
    revision: u64,
) -> anyhow::Result<(Vec<String>, Vec<String>, usize)> {
    let mut names = Vec::with_capacity(RESERVED_SLOT - 1);
    let mut scopes = Vec::with_capacity(RESERVED_SLOT - 1);
    let last_slot = read_index(session).await?;
    let watch = save::Watch::new(changes, revision, last_slot);
    watch.select();
    for slot in 1..RESERVED_SLOT {
        watch.check()?;
        anyhow::ensure!(valid(), "Native session changed during refresh");
        names.push(read_name(session, slot).await?);
        anyhow::ensure!(valid(), "Native session changed during refresh");
        scopes.push(read_scope(session, slot).await?);
    }
    anyhow::ensure!(
        valid() && read_index(session).await? == last_slot,
        "Snapshot selection changed during refresh. Refresh again."
    );
    watch.check()?;
    Ok((names, scopes, last_slot))
}

async fn read_name(session: &OscSession, slot: usize) -> anyhow::Result<String> {
    let address = format!("/-snap/{slot:02}/name");
    let msg = session
        .query_timeout(&address, Duration::from_millis(500))
        .await?;
    match msg.args.as_slice() {
        [OscType::String(name)]
            if msg.addr == address && name.len() <= 31 && !name.chars().any(char::is_control) =>
        {
            Ok(name.clone())
        }
        _ => anyhow::bail!("Snapshot slot {slot} returned an invalid name"),
    }
}

fn valid_scope(scope: &str) -> bool {
    scope.len() == SCOPE_ITEMS && scope.bytes().all(|b| matches!(b, b'+' | b'-'))
}
async fn read_scope(session: &OscSession, slot: usize) -> anyhow::Result<String> {
    let address = format!("/-snap/{slot:02}/scope");
    let msg = session
        .query_timeout(&address, Duration::from_millis(500))
        .await?;
    match msg.args.as_slice() {
        [OscType::String(s)] if msg.addr == address && valid_scope(s) => Ok(s.clone()),
        _ => anyhow::bail!("Snapshot slot {slot} scope invalid"),
    }
}
async fn read_index(session: &OscSession) -> anyhow::Result<usize> {
    let msg = session
        .query_timeout("/-snap/index", Duration::from_millis(500))
        .await?;
    match msg.args.as_slice() {
        [OscType::Int(i @ 1..=64)] if msg.addr == "/-snap/index" => Ok(*i as usize),
        _ => anyhow::bail!("Snapshot index unavailable"),
    }
}
