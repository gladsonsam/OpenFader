//! Local drafts, deliberately separate from device-bound reviewed recall.

use super::*;
use anyhow::{ensure, Context};
use openfader_core::{strip_index_for_key, strip_key_for_index, StripFamily};

/// A retained model in this process. Neither the requested model label nor
/// the previous desk address identifies the source of the recorded values.
#[derive(Clone, Debug)]
pub(super) struct Draft {
    editor: Weak<dyn DynDriver>,
    topology: Vec<StripFamily>,
    capabilities: &'static [&'static str],
}

#[derive(Clone, Debug)]
pub(super) struct Review {
    epoch: u64,
    mailbox: mpsc::WeakUnboundedSender<SharedEvent>,
    policy: u64,
}

impl Engine {
    pub(super) fn ensure_offline_empty(&self) -> anyhow::Result<()> {
        ensure!(
            self.offline.read().unwrap().changes.is_empty(),
            "Review or discard pending offline edits first"
        );
        Ok(())
    }

    pub(super) fn start_offline_draft(&self, editor: &Arc<dyn DynDriver>) {
        *self.offline.write().unwrap() = OfflineState {
            active: true,
            draft: Some(Draft {
                editor: Arc::downgrade(editor),
                topology: editor.topology(),
                capabilities: editor.capabilities(),
            }),
            ..Default::default()
        };
    }

    /// Strip keys, rack slots and main are distinct namespaces. The old
    /// strip position is never an alternative if a key goes missing.
    pub(super) async fn offline_note(&self, strip: u16, id: &str, from: Value, to: Value) {
        if !self.offline.read().unwrap().active {
            return;
        }
        let editor = self.active_drv();
        let key = if id == "main_fader" && strip == u16::MAX {
            Some("main".to_owned())
        } else if id.starts_with("fx/") {
            Some(openfader_core::strip_key("fx", strip))
        } else {
            strip_key_for_index(&editor.topology(), usize::from(strip))
        };
        let mut off = self.offline.write().unwrap();
        if !off.active || !off.draft.as_ref().is_some_and(|d| d.owns(&editor)) {
            return;
        }
        match off
            .changes
            .iter_mut()
            .find(|c| c.strip == strip && c.key == key && c.id == id)
        {
            Some(e) => e.to = to,
            None => off.changes.push(OfflineChange {
                strip,
                key,
                id: id.to_string(),
                from,
                to,
            }),
        }
    }

    pub(super) fn offline_diff_message(&self) -> Event {
        let off = self.offline.read().unwrap();
        Event::OfflineDiff {
            count: off.changes.len(),
            changes: off.changes.clone(),
        }
    }

    fn on_editor(&self, editor: &Arc<dyn DynDriver>) -> bool {
        if editor.is_hardware()
            || !editor.retains_offline_edits()
            || self.reads_suspended.load(Ordering::Acquire)
            || self.active_driver() != editor.name()
        {
            return false;
        }
        let link = self.link.read().unwrap();
        link.state == "connected"
            && link.device_id.is_none()
            && link.ip == self.default_addr(editor.name())
    }

    /// Freeze the one local offer. A later connect can still display the
    /// original rows, but cannot inherit a prior client's confirmation.
    pub(super) fn offer_offline_draft(&self, writer: &str, editing: bool) -> bool {
        let editor = self.active_drv();
        let local = self.on_editor(&editor);
        let clients = self.clients.read().unwrap();
        let mut off = self.offline.write().unwrap();
        off.review = None;
        if off.changes.is_empty() {
            off.draft = None;
            return false;
        }
        if editing && local && off.draft.as_ref().is_some_and(|d| d.matches(&editor)) {
            off.review = clients.get(writer).and_then(|client| {
                Some(Review {
                    epoch: self.connection_generation(),
                    mailbox: client.mailbox.downgrade(),
                    policy: *self.policy_revisions.read().unwrap().get(writer)?,
                })
            });
        }
        true
    }

    /// The legacy wire carries no target identity, live baseline or reviewed
    /// row set. It can only confirm values ALREADY present in the same local
    /// editor. Never replay these rows into a device or retry a failed row.
    pub(super) async fn offline_receipts(
        &self,
        writer: &str,
        consume: bool,
    ) -> anyhow::Result<Vec<Event>> {
        self.policy_of(writer).allow_shared_change()?;
        tokio::time::timeout(
            Duration::from_secs(1),
            self.verify_offline_draft(writer, consume),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Offline review timed out. Edits kept."))?
    }

    async fn verify_offline_draft(
        &self,
        writer: &str,
        consume: bool,
    ) -> anyhow::Result<Vec<Event>> {
        let off = self.offline.read().unwrap().clone();
        ensure!(
            !off.active && !off.changes.is_empty(),
            "no offline diff pending (connect with offline changes first)"
        );
        let editor = self.active_drv();
        ensure!(
            self.on_editor(&editor),
            "Offline edits need mixer review. Nothing sent."
        );
        let draft = off.draft.context("Offline editor changed")?;
        ensure!(draft.matches(&editor), "Offline editor changed");
        let review = off.review.context("Offline review expired. Edits kept.")?;
        self.check_offline_review(&self.clients.read().unwrap(), writer, &review)?;
        let _routes = self
            .routing_mutation
            .try_lock()
            .context("Routing is busy. Edits kept.")?;
        let mut receipts = Vec::new();
        let mut seen = HashSet::new();
        for row in &off.changes {
            let key = row.key.as_deref().context("Missing offline key")?;
            ensure!(seen.insert((key, &row.id)), "Duplicate offline edit");
            let value = self.offline_readback(&*editor, &draft, row, key).await?;
            ensure!(
                value == json_to_param_value(&row.to)?,
                "Offline value changed. Edits kept."
            );
            // Rack, patch and main already have dedicated frames. Do not
            // echo a slot number or a sentinel as a channel parameter.
            if !row.id.starts_with("fx/") && !is_patch(&row.id) && row.id != "main_fader" {
                receipts.push(Event::Param {
                    ch: row.strip,
                    field: row.id.clone(),
                    value: param_value_json(&value),
                    by: consume.then(|| writer.to_string()),
                    key: row.key.clone(),
                    authority: Some("verified".to_string()),
                });
            }
        }
        // No publication and no work removed until every read matched.
        // The exclusive live-edit lane spans these checks and dispatch.
        ensure!(
            self.on_editor(&editor) && draft.matches(&editor),
            "Offline editor changed"
        );
        let _sync = self.sync_state.lock().unwrap();
        let clients = self.clients.read().unwrap();
        self.check_offline_review(&clients, writer, &review)?;
        let mut current = self.offline.write().unwrap();
        ensure!(
            !current.active
                && current.changes == off.changes
                && current
                    .review
                    .as_ref()
                    .is_some_and(|r| r.epoch == review.epoch),
            "Offline review expired"
        );
        if consume {
            *current = OfflineState::default();
            receipts.push(Event::OfflineDiff {
                count: 0,
                changes: vec![],
            });
        }
        Ok(receipts)
    }

    fn check_offline_review(
        &self,
        clients: &HashMap<String, ClientEntry>,
        writer: &str,
        review: &Review,
    ) -> anyhow::Result<()> {
        let client = clients.get(writer).context("Mixer client disconnected")?;
        ensure!(
            review.epoch == self.connection_generation()
                && review
                    .mailbox
                    .upgrade()
                    .is_some_and(|m| m.same_channel(&client.mailbox))
                && !client.mailbox.is_closed()
                && self.policy_revisions.read().unwrap().get(writer) == Some(&review.policy),
            "Offline review expired. Edits kept."
        );
        client.policy.allow_shared_change()
    }

    async fn offline_readback(
        &self,
        editor: &dyn DynDriver,
        draft: &Draft,
        row: &OfflineChange,
        key: &str,
    ) -> anyhow::Result<ParamValue> {
        ensure!(
            matches!(
                (&row.from, &row.to),
                (Value::Number(_), Value::Number(_))
                    | (Value::Bool(_), Value::Bool(_))
                    | (Value::String(_), Value::String(_))
            ),
            "Invalid offline baseline"
        );
        if let Some(field) = row.id.strip_prefix("fx/") {
            let slot = u8::try_from(row.strip)?;
            ensure!(
                slot != 0
                    && usize::from(slot) <= editor.fx_slot_count()
                    && key == openfader_core::strip_key("fx", row.strip),
                "Unknown offline effect"
            );
            let rack = editor.fx_snapshot();
            let fx = rack
                .get(usize::from(slot) - 1)
                .context("Effect unavailable")?;
            return Ok(match field {
                "type" => ParamValue::Text(fx.fx_type.clone()),
                "on" => ParamValue::Bool(fx.on),
                "bypass" => ParamValue::Bool(fx.bypass),
                id => ParamValue::Float(editor.fx_get_param_by_id(slot, id)?),
            });
        }
        let index = strip_index_for_key(&draft.topology, key).context("Unknown offline key")?;
        ensure!(
            index < editor.strip_count()
                && strip_key_for_index(&draft.topology, index).as_deref() == Some(key),
            "Invalid offline key"
        );
        if row.id == "main_fader" {
            ensure!(
                key == "main" && row.strip == u16::MAX,
                "Invalid offline main"
            );
            return Ok(ParamValue::Float(editor.get_main_fader().await?));
        }
        ensure!(index == usize::from(row.strip), "Offline strip changed");
        let family = draft
            .topology
            .iter()
            .find(|f| f.contains(index))
            .context("Unknown offline strip")?;
        let strip = StripId(row.strip);
        if is_patch(&row.id) {
            let target = row.id.strip_prefix("patch/").unwrap_or("");
            ensure!(
                row.id != "patch/"
                    && editor.routing_strip_kind(family.kind)
                    && !editor.routing_groups().is_empty()
                    && editor.routing_targets().iter().any(|t| t.key == target),
                "Unknown offline route"
            );
            return Ok(ParamValue::Text(
                editor.routing_source(strip, target).await?,
            ));
        }
        let registry = self.registry(editor.name());
        let def = registry.find(&row.id).context("Unknown offline control")?;
        ensure!(
            draft.capabilities.contains(&def.id)
                && !editor.param_read_only(def.id)
                && editor.param_applies_at(def, family, strip),
            "Offline control unavailable"
        );
        registry.validate(def.id, &json_to_param_value(&row.from)?)?;
        registry.validate(def.id, &json_to_param_value(&row.to)?)?;
        editor.get_param(strip, def.id).await
    }

    // ================= R2: driver write helpers =================

    pub(super) async fn drv_set_fader(&self, strip: StripId, value: f32) -> anyhow::Result<()> {
        self.active_drv().set_fader(strip, value).await
    }

    pub(super) async fn drv_get_fader(&self, strip: StripId) -> anyhow::Result<f32> {
        self.active_drv().get_fader(strip).await
    }

    pub(super) async fn drv_set_mute(&self, strip: StripId, muted: bool) -> anyhow::Result<()> {
        self.active_drv().set_mute(strip, muted).await
    }

    pub(super) async fn drv_set_param(
        &self,
        strip: StripId,
        id: &str,
        pv: ParamValue,
    ) -> anyhow::Result<()> {
        self.active_drv().set_param(strip, id, pv).await
    }

    pub(super) async fn drv_set_main(&self, value: f32) -> anyhow::Result<()> {
        self.active_drv().set_main_fader(value).await
    }
}

impl Draft {
    fn owns(&self, editor: &Arc<dyn DynDriver>) -> bool {
        self.editor
            .upgrade()
            .is_some_and(|owner| Arc::ptr_eq(&owner, editor))
    }

    fn matches(&self, editor: &Arc<dyn DynDriver>) -> bool {
        self.owns(editor)
            && self.topology == editor.topology()
            && self.capabilities == editor.capabilities()
    }
}

fn is_patch(id: &str) -> bool {
    id == "patch" || id.starts_with("patch/")
}
