//! Snapshot, channel-name, meter, and session control operations.

use super::*;

impl MackieSession {
    // ---- show snapshots (command-level, no address table needed) ----

    /// Recall a show snapshot the way the mixer app does: REQUEST `[1, n]`
    /// then RESPONSE `[1]`, fire-and-forget (no correlated reply). Both legs
    /// share a write lane and a final authority check. No retry.
    pub async fn recall_show_snapshot_guarded(
        &self,
        snapshot_1_based: u32,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(snapshot_1_based <= 99, "Snapshot must be 0..99");
        let mut lane = self.write.lock().await;
        anyhow::ensure!(
            authorize(),
            "Native recall authority changed before dispatch"
        );
        let req = build_snapshot_recall_request(snapshot_1_based);
        for (kind, body) in [
            (MessageType::Request, req),
            (MessageType::Response, 1u32.to_be_bytes().to_vec()),
        ] {
            let msg = Message::new(self.next_seq(), kind, Command::ShowSnapshot, body)?;
            lane.write_all(&msg.encode()).await?;
        }
        lane.flush().await?;
        Ok(())
    }

    /// Native op 5 naming, validated without truncation. ACK is not a
    /// snapshot relay or evidence that any mixer state was stored.
    pub async fn rename_show_snapshot_guarded(
        &self,
        slot: u32,
        name: &str,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=99).contains(&slot),
            "Default snapshot cannot be renamed"
        );
        openfader_core::native_library::validate_name(name)?;
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let dispatch = || {
            if !authorize() {
                return false;
            }
            self.invalidate_snapshot_names();
            true
        };
        self.send_request_guarded(
            Command::ShowSnapshot,
            build_snapshot_save(slot, epoch, name),
            REQUEST_TIMEOUT,
            &dispatch,
        )
        .await?;
        Ok(())
    }

    /// Store current native state or delete a user position. ACK alone is not
    /// persistence proof; the provider must read the stored index back.
    pub async fn mutate_snapshot_guarded(
        &self,
        slot: u32,
        delete: bool,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<()> {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as u32;
        let body = if delete {
            super::super::names::build_snapshot_delete(slot, timestamp)?
        } else {
            super::super::names::build_snapshot_store(slot, timestamp)?
        };
        let dispatch = || {
            if !authorize() {
                return false;
            }
            self.invalidate_snapshot_names();
            true
        };
        self.send_request_guarded(Command::ShowSnapshot, body, REQUEST_TIMEOUT, &dispatch)
            .await?;
        self.caches.snapshot_names.lock().unwrap().clear();
        Ok(())
    }

    // ---- channel names (rename) ----

    pub async fn set_channel_name(&self, slot: u32, name: &str) -> anyhow::Result<()> {
        if slot == 0 {
            anyhow::bail!("slot must be >= 1");
        }
        let text = name.as_bytes();
        // Keep the complete UTF-8 string and its cached readback identical.
        // Byte clipping could split a codepoint; an embedded NUL would make
        // the desk read only a prefix of the value cached below.
        if text.len() > 63 {
            anyhow::bail!("channel name must not exceed 63 UTF-8 bytes");
        }
        if text.contains(&0) {
            anyhow::bail!("channel name must not contain NUL");
        }
        let mut body = [slot, 0x00010500].map(u32::to_be_bytes).concat();
        body.extend_from_slice(&swap_padded(&[text, &[0]].concat()));
        self.send_request(Command::ChannelNames, body, REQUEST_TIMEOUT)
            .await?;
        // Own rename: cached for continuity but marked pending (no desk echo
        // comes back); `name_slot_verified` withholds it until a push covers it.
        // One lock: value insert and pending mark are atomic.
        if let Ok(mut s) = self.caches.names.lock() {
            s.names.insert(slot, name.trim().to_string());
            s.pending.insert(slot);
        }
        Ok(())
    }

    // ---- meters ----

    /// Per-client meter-layout override: replaces this connection's pushed
    /// meter block with `addresses` (one word per address, in order), then
    /// re-enables broadcast reports with the same layout-then-broadcast
    /// pairing as the shared init handshake, sourced from the native
    /// MeterLayout -> ack -> BroadcastControl -> ack activation order. The
    /// DL32S driver uses this to request its 307-entry layout
    /// ([`dl32s_return_comp_meter_addresses`]). Each request error is
    /// propagated; the caller decides whether the override is optional.
    pub async fn request_meter_layout(&self, addresses: &[i32]) -> anyhow::Result<()> {
        self.send_request(
            Command::MeterLayout,
            build_meter_layout(addresses),
            REQUEST_TIMEOUT,
        )
        .await?;
        self.send_request(
            Command::BroadcastControl,
            BROADCAST_CONTROL_BODY.to_vec(),
            REQUEST_TIMEOUT,
        )
        .await?;
        Ok(())
    }
}
